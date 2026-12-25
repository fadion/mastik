//! SVG import — markup in, a [`Transaction`] out (§7.1).
//!
//! The inverse of `mastik_export::svg`, kept in core because reading is model
//! construction and testable without a graphics context. The two mappings can drift;
//! the round-trip test in `mastik-export/tests/all/svg_roundtrip.rs` binds them.
//!
//! The entry point is a paste: `import` takes a string and a parent, mints its own ids
//! and hands back one transaction, like every builder in [`crate::build`]. A scale the
//! markup puts in a transform, the `viewBox` fit among them, is baked into geometry,
//! strokes, type and effects before it returns ([`scale_baked`]), so no imported
//! transform carries scale.
//!
//! ## Grammars
//!
//! `kurbo::BezPath::from_svg` reads `d` and `peniko::color::parse_color` reads CSS
//! colours; the XML (`roxmltree`) and the `transform` list ([`parse_transform`]) are
//! ours.
//!
//! ## What it reads
//!
//! Shapes, groups and transforms; the inherited half of the presentation attributes,
//! with an inline `style` beating them and a `<style>` rule beating a presentation
//! attribute; solid paint and both gradient kinds in both `gradientUnits`, with
//! `gradientTransform`, `spreadMethod` and `xlink:href` inheritance;
//! `fill-rule`; opacity, `display` and `visibility`; `mix-blend-mode` and
//! `isolation`; `viewBox`; `<clipPath>` and
//! `<mask>` as **mask nodes**; `<use>` and `<symbol>` as deep copies; `<image>` as a
//! rect with an image fill; `<text>` placed by its baseline; and a `<filter>` as an
//! **effect stack** — a lone `<feGaussianBlur>`, a lone `<feDropShadow>`, this app's
//! sharpen (a blur and the arithmetic composite that sharpens by it), and the
//! silhouette-offset-blur-flood *shadow chain*, drop or inner, in any number and in
//! the order the markup lays them out (see [`FilterRead`]).
//!
//! ## What it does not read, and says so
//!
//! **[`Import::skipped`]** is what is missing: a `<filter>` primitive with no kind here
//! (an arbitrary `feColorMatrix` among them; see [`FilterRead`]), `<foreignObject>` (a
//! decided non-goal: nothing in the model draws HTML), an `<image>` whose href points
//! at a file the paste never had, a reference that resolves to nothing, and a CSS
//! selector needing sibling order, a pseudo-class or an attribute. **[`Import::approximated`]**
//! is what is there and slightly wrong: `objectBoundingBox` clip units, a stretched image, a substituted font, a
//! `<tspan>` whose own gradient or stroke was dropped, an `feGaussianBlur` with two
//! unequal deviations, averaged, and a `mix-blend-mode` the model lacks, drawn normal. Nothing is lost silently.
//!
//! An entry on either list is a claim about the model, which can grow; re-derive an old
//! loss rather than trust it. A property read with `attribute` or `has_attribute`
//! rather than [`property`] claims the SVG never puts it in `style`, which Inkscape
//! does for the whole presentation block.
//!
//! The one structural loss is the paragraph: the writer emits one `<text>` per line, so
//! a two-line layer comes back as two layers; rejoining them would invent a line height.
//!
//! The files: this one holds the entry point, the scale bake and the shared types;
//! `walk` the element recursion and the shapes, `clip` the outlines of clip members,
//! `text` the `<text>` element, `transform` the number and transform lists, `css` the
//! styles and the cascade, `paint` the paints and gradients, `filter` the effect stacks.

mod clip;
mod css;
mod filter;
mod paint;
mod text;
mod transform;
mod walk;

use clip::*;
use css::*;
use filter::*;
use paint::*;
use transform::*;
use walk::*;

use crate::id::{IdSource, NodeId};
use crate::image::Brush;
use crate::node::{Fill, FillRule, MaskMode, NodeKind, Stroke, StrokeAlign, StrokeSides};
use crate::op::{Operation, Transaction};
use crate::typography::CharAttr;
use kurbo::{Affine, BezPath, Point, Size};
use peniko::Color;

/// How deeply nested an SVG's elements may be before the walk gives up; a deeper
/// subtree is skipped and reported.
///
/// Far tighter than [`crate::io::MAX_TREE_DEPTH`] on purpose: a clipped element becomes
/// a wrapper plus a clip node, so SVG nesting multiplies in the document, and a tree
/// past `MAX_TREE_DEPTH` would save but refuse to reopen.
const MAX_SVG_NESTING: usize = 64;

/// How many nodes one import may emit before the rest is skipped and reported.
///
/// [`MAX_SVG_NESTING`] bounds depth, not width: a `<defs>` of groups each
/// instantiating the next twice expands exponentially from a tiny file. 50,000 sits
/// above real artwork.
const MAX_SVG_NODES: usize = 50_000;

/// How many XML nodes one import may walk, every copy counted, before the rest is
/// skipped and reported.
///
/// [`MAX_SVG_NODES`] counts what is built, so a `<use>` of ten thousand `<desc/>`
/// spends one of it and walks them all.
const MAX_SVG_VISITS: usize = 1_000_000;

/// How many bytes of path and text the import's nodes may carry, all copies counted,
/// before the rest is skipped and reported.
///
/// [`MAX_SVG_NODES`] counts nodes, not what each holds: 25,000 `<use>` of one
/// megabyte-long path would ask for hundreds of gigabytes. A path element is
/// counted at its in-memory size, a text at its bytes, an embedded picture at its
/// payload's; 128 MiB sits far above real artwork.
const MAX_SVG_CARRIED: usize = 128 << 20;

/// How many CSS rules one stylesheet may declare before the rest is skipped and
/// reported.
///
/// `Css::ranked_declaration` walks every rule for every element and property, so a huge
/// sheet is cubic in the file. Past the limit the sheet is reported through
/// [`Css::complex`] and shapes take their presentation attributes instead.
const MAX_CSS_RULES: usize = 2_048;

/// What one `import` produced.
#[derive(Debug)]
pub struct Import {
    /// Every operation, in apply order: the root group first, then its subtree.
    pub tx: Transaction,
    /// The group everything was placed under, so the caller can select it.
    pub root: NodeId,
    /// The size the markup declares — its `viewBox`, else its `width`/`height`.
    /// `None` when it declares neither.
    pub size: Option<Size>,
    /// How many shapes were created. `0` is not an error (an `<svg>` holding only a
    /// `<defs>` is valid), but a pasting caller will want to refuse it.
    pub shapes: usize,
    /// Element names met and not understood, deduplicated, in first-met order.
    pub skipped: Vec<String>,
    /// Features read but not exactly; unlike [`Self::skipped`], the thing is there but
    /// slightly wrong.
    pub approximated: Vec<String>,
}

/// The host's picture door, which an `<image>`'s bytes go through; it lives
/// in [`crate::image`], and stays nameable here.
pub use crate::image::ImageSink;

/// The four characters XML (and CSS `white-space: normal`) calls whitespace.
///
/// Not `char::is_whitespace`: that is Unicode's wider `White_Space`, which would
/// collapse the no-break, figure and ideographic spaces an author types on purpose.
const XML_SPACE: [char; 4] = [' ', '\t', '\r', '\n'];

/// Append `text` to `out` with `xml:space="default"` collapsing of [`XML_SPACE`],
/// so the newlines and tabs of pretty-printed markup do not reach the drawing.
fn push_collapsed(out: &mut String, text: &str) {
    let mut space = out.ends_with(' ') || out.is_empty();
    for c in text.chars() {
        if XML_SPACE.contains(&c) {
            if !space {
                out.push(' ');
                space = true;
            }
        } else {
            out.push(c);
            space = false;
        }
    }
}

/// The ink a resolved style fills with, its own `fill-opacity` folded in — and
/// `None` for a gradient, which a character span cannot hold.
///
/// Comparable with the node's own [`crate::typography::TextStyle::color`], which
/// [`Builder::text_node`] builds the same way.
fn solid_fill(s: &Style) -> Option<Color> {
    match &s.fill {
        Some(Paint::Solid(c)) => Some(c.multiply_alpha(s.fill_opacity)),
        _ => None,
    }
}

/// [`solid_fill`] at the `u8` precision a span stores it in.
///
/// `CharAttr::Color` is canonicalized to `to_rgba8` and `Spans::normalize` drops a
/// span equal to the node default, so comparing at `f32` could mint a span that then
/// vanishes.
fn ink(s: &Style) -> Option<[u8; 4]> {
    solid_fill(s).map(|c| c.to_rgba8().to_u8_array())
}

/// The bytes and format inside a `data:` URI, and `None` for anything else.
///
/// Only the base64 form, which is what exporters write. The MIME type decides the
/// format; the bytes are not sniffed.
fn data_uri(href: &str) -> Option<(Vec<u8>, crate::image::ImageFormat)> {
    use base64::Engine as _;
    let rest = href.trim().strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    let mime = meta.split(';').next()?.trim();
    if !meta.split(';').any(|p| p.trim() == "base64") {
        return None;
    }
    let format = match mime {
        "image/png" => crate::image::ImageFormat::Png,
        "image/jpeg" | "image/jpg" => crate::image::ImageFormat::Jpeg,
        "image/webp" => crate::image::ImageFormat::Webp,
        "image/gif" => crate::image::ImageFormat::Gif,
        _ => return None,
    };
    // Whitespace is legal in an XML attribute and not in base64.
    let clean: String = payload.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(clean)
        .ok()?;
    Some((bytes, format))
}

/// Why a string could not be read as SVG at all.
///
/// Anything unreadable inside a well-formed `<svg>` is a skip, not an error.
/// [`SvgError::TooDeep`] refuses the text before a parser that would overflow the
/// stack sees it.
#[derive(Debug, PartialEq, Eq)]
pub enum SvgError {
    /// Not well-formed XML.
    NotXml,
    /// Well-formed XML whose root is not `<svg>` — HTML, a plist, a fragment.
    NotSvg,
    /// Elements nested past [`MAX_XML_DEPTH`], refused before the XML parser runs.
    TooDeep,
    /// Entities expanding past [`MAX_ENTITY_BYTES`] or
    /// [`MAX_ENTITY_EXPANSIONS`], refused before the XML parser runs.
    TooLarge,
}

impl std::fmt::Display for SvgError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            SvgError::NotXml => "not well-formed XML",
            SvgError::NotSvg => "not an SVG document",
            SvgError::TooDeep => "nested too deeply to read",
            SvgError::TooLarge => "its entities expand past what can be read",
        })
    }
}

/// How deeply the markup may nest before [`import`] refuses it unparsed.
///
/// `roxmltree` recurses and has no depth option, so deeply nested `<g>` overflowed
/// the 1 MiB main-thread stack (an uncatchable abort); [`nests_deeper_than`] reads the
/// depth off the text first. The parser survives ~170 levels in debug, so 96 leaves
/// room for a caller's own frames on that stack, and a document 65–96 deep still
/// imports.
pub const MAX_XML_DEPTH: usize = 96;

/// Whether `svg`'s elements nest deeper than `limit`, read from the text without
/// parsing it.
///
/// Conservative in the direction that refuses. Comments, CDATA, processing
/// instructions and quoted attribute values are stepped over. A doctype entity may
/// hold markup that `roxmltree` expands ten deep, so the deepest markup in any entity
/// counts ten times. A doctype [`prolog`] cannot follow answers `true`; other
/// malformed text answers `false`, since the parser stops there before going deeper.
fn nests_deeper_than(svg: &str, limit: usize) -> bool {
    /// `roxmltree`'s own entity-reference depth (its `EntityReferenceLoop`).
    const ENTITY_DEPTH: usize = 10;
    let Some(prolog) = prolog(svg) else {
        return true;
    };
    let entity_depth = prolog
        .entities
        .iter()
        .map(|(_, value)| markup_depth(value))
        .max()
        .unwrap_or(0);
    let b = svg.as_bytes();
    let find = |from: usize, needle: &[u8]| -> Option<usize> {
        b.get(from..)?
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|i| from + i)
    };
    let mut depth = 0usize;
    let mut i = 0usize;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        i += off;
        let rest = &b[i..];
        if i == prolog.doctype.start && !prolog.doctype.is_empty() {
            i = prolog.doctype.end;
        } else if rest.starts_with(b"<!--") {
            let Some(end) = find(i + 4, b"-->") else {
                return false;
            };
            i = end + 3;
        } else if rest.starts_with(b"<![CDATA[") {
            let Some(end) = find(i + 9, b"]]>") else {
                return false;
            };
            i = end + 3;
        } else if rest.starts_with(b"<?") {
            let Some(end) = find(i + 2, b"?>") else {
                return false;
            };
            i = end + 2;
        } else if rest.starts_with(b"<!") {
            // Declaration markup outside the prolog's doctype is malformed, and
            // the parser stops at it.
            let Some(end) = find(i + 2, b">") else {
                return false;
            };
            i = end + 1;
        } else {
            let closing = rest.starts_with(b"</");
            // Step to the tag's `>`, over quoted attribute values.
            let mut j = i + 1;
            let mut quote = None;
            loop {
                match (b.get(j), quote) {
                    (None, _) => return false,
                    (Some(&c), Some(q)) if c == q => quote = None,
                    (Some(_), Some(_)) => {}
                    (Some(&c @ (b'"' | b'\'')), None) => quote = Some(c),
                    (Some(b'>'), None) => break,
                    (Some(_), None) => {}
                }
                j += 1;
            }
            if closing {
                depth = depth.saturating_sub(1);
            } else if b[j - 1] != b'/' {
                depth += 1;
                if depth + ENTITY_DEPTH * entity_depth > limit {
                    return true;
                }
            }
            i = j + 1;
        }
    }
    false
}

/// The most text a document's declared entities may expand to, in bytes, before
/// [`import`] refuses it unparsed.
pub const MAX_ENTITY_BYTES: u64 = 1 << 20;

/// The most entity references a document may expand, counting those inside
/// other entities' values once per expansion.
pub const MAX_ENTITY_EXPANSIONS: u64 = 10_000;

/// Whether `svg`'s declared entities expand past [`MAX_ENTITY_BYTES`] or
/// [`MAX_ENTITY_EXPANSIONS`], read from the text without parsing it.
///
/// `roxmltree` limits only references per top-level reference, so a body that
/// repeats one has no bound overall, and it appends each expansion to the text
/// node by copying it whole: a 10 KB file ran for hours. Conservative in the
/// direction that refuses: a reference loop, or a doctype [`prolog`] cannot follow,
/// counts as past the budget.
fn entities_expand_past(svg: &str) -> bool {
    let Some(prolog) = prolog(svg) else {
        return true;
    };
    // Name → value; the parser binds a reference to a name's first declaration.
    let mut values: rustc_hash::FxHashMap<&str, &str> = rustc_hash::FxHashMap::default();
    for &(name, value) in &prolog.entities {
        values.entry(name).or_insert(value);
    }
    if values.is_empty() {
        return false;
    }

    /// `(bytes, expansions)` an entity's value stands for, saturating.
    fn weigh<'a>(
        name: &'a str,
        values: &rustc_hash::FxHashMap<&'a str, &'a str>,
        memo: &mut rustc_hash::FxHashMap<&'a str, (u64, u64)>,
        open: &mut Vec<&'a str>,
    ) -> (u64, u64) {
        if let Some(&w) = memo.get(name) {
            return w;
        }
        let Some(value) = values.get(name) else {
            return (0, 0);
        };
        if open.contains(&name) {
            return (u64::MAX, u64::MAX);
        }
        open.push(name);
        let (mut bytes, mut expansions) = (value.len() as u64, 0u64);
        for (r, len) in references(value) {
            if values.contains_key(r) {
                let (b, e) = weigh(r, values, memo, open);
                bytes = bytes.saturating_add(b).saturating_sub(len);
                expansions = expansions.saturating_add(e).saturating_add(1);
            }
        }
        open.pop();
        memo.insert(name, (bytes, expansions));
        (bytes, expansions)
    }
    /// Each `&name;` in `text`, with the reference's own length.
    fn references(text: &str) -> impl Iterator<Item = (&str, u64)> {
        text.match_indices('&').filter_map(move |(i, _)| {
            let rest = &text[i + 1..];
            let end = rest.find(';')?;
            let name = &rest[..end];
            (!name.is_empty() && !name.starts_with('#') && !name.contains(char::is_whitespace))
                .then_some((name, end as u64 + 2))
        })
    }

    let mut memo = rustc_hash::FxHashMap::default();
    let (mut bytes, mut expansions) = (0u64, 0u64);
    for (i, _) in svg.match_indices('&') {
        // References inside the doctype count only through the entities that use them.
        if prolog.doctype.contains(&i) {
            continue;
        }
        let Some((name, _)) = references(&svg[i..]).next() else {
            continue;
        };
        if values.contains_key(name) {
            let (b, e) = weigh(name, &values, &mut memo, &mut Vec::new());
            bytes = bytes.saturating_add(b);
            expansions = expansions.saturating_add(e).saturating_add(1);
            if bytes > MAX_ENTITY_BYTES || expansions > MAX_ENTITY_EXPANSIONS {
                return true;
            }
        }
    }
    false
}

/// What precedes a document's root element, as the pre-scans need it.
struct Prolog<'a> {
    /// The doctype's byte range, empty when there is none.
    doctype: std::ops::Range<usize>,
    /// Every internal entity, general or parameter, as `(name, value)` in declaration
    /// order: `roxmltree` binds both kinds to the name and resolves a reference to its
    /// first declaration.
    entities: Vec<(&'a str, &'a str)>,
}

/// `svg`'s prolog, read by `roxmltree`'s own grammar so that the pre-scans see the
/// entities the parser will: comments and PIs are stepped over, and `ELEMENT`,
/// `ATTLIST` and `NOTATION` end at their first `>`. `None` for a doctype this cannot
/// follow; an unreadable comment or PI before it answers no doctype, since the parser
/// stops there.
fn prolog(svg: &str) -> Option<Prolog<'_>> {
    let b = svg.as_bytes();
    let space = |c: &u8| matches!(c, b' ' | b'\t' | b'\n' | b'\r');
    let skip_spaces = |i: &mut usize| {
        while b.get(*i).is_some_and(space) {
            *i += 1;
        }
    };
    let find = |from: usize, needle: &[u8]| -> Option<usize> {
        b.get(from..)?
            .windows(needle.len())
            .position(|w| w == needle)
            .map(|i| from + i)
    };
    let none = Prolog {
        doctype: 0..0,
        entities: Vec::new(),
    };
    let mut i = if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        3
    } else {
        0
    };
    loop {
        skip_spaces(&mut i);
        let (open, close): (&[u8], &[u8]) = if b[i..].starts_with(b"<!--") {
            (b"<!--", b"-->")
        } else if b[i..].starts_with(b"<?") {
            (b"<?", b"?>")
        } else {
            break;
        };
        let Some(end) = find(i + open.len(), close) else {
            return Some(none);
        };
        i = end + close.len();
    }
    if !b[i..].starts_with(b"<!DOCTYPE") {
        return Some(none);
    }
    let start = i;
    // Past `quote`'s closing match, from the byte after the opening one.
    let past_quote = |from: usize, quote: u8| -> Option<usize> {
        b.get(from..)?
            .iter()
            .position(|&c| c == quote)
            .map(|at| from + at + 1)
    };
    // The name and external id, whose literals may hold `[` or `>`.
    i += 9;
    loop {
        match *b.get(i)? {
            b'[' => break,
            b'>' => {
                return Some(Prolog {
                    doctype: start..i + 1,
                    entities: Vec::new(),
                });
            }
            q @ (b'"' | b'\'') => i = past_quote(i + 1, q)?,
            _ => i += 1,
        }
    }
    i += 1;
    let mut entities = Vec::new();
    loop {
        skip_spaces(&mut i);
        let rest = b.get(i..).filter(|r| !r.is_empty())?;
        if rest.starts_with(b"<!ENTITY") {
            i += 8;
            skip_spaces(&mut i);
            if b.get(i) == Some(&b'%') {
                i += 1;
                skip_spaces(&mut i);
            }
            let name_at = i;
            while b
                .get(i)
                .is_some_and(|c| !space(c) && !matches!(c, b'"' | b'\'' | b'>'))
            {
                i += 1;
            }
            let name = &svg[name_at..i];
            skip_spaces(&mut i);
            if let q @ (b'"' | b'\'') = *b.get(i)? {
                let end = past_quote(i + 1, q)?;
                entities.push((name, &svg[i + 1..end - 1]));
                i = end;
            }
            // To the declaration's `>`, over an external id's literals.
            loop {
                match *b.get(i)? {
                    b'>' => break,
                    q @ (b'"' | b'\'') => i = past_quote(i + 1, q)?,
                    _ => i += 1,
                }
            }
            i += 1;
        } else if rest.starts_with(b"<!--") {
            i = find(i + 4, b"-->")? + 3;
        } else if rest.starts_with(b"<?") {
            i = find(i + 2, b"?>")? + 2;
        } else if rest.starts_with(b"<!ELEMENT")
            || rest.starts_with(b"<!ATTLIST")
            || rest.starts_with(b"<!NOTATION")
        {
            i = find(i, b">")? + 1;
        } else if rest.starts_with(b"]") {
            i += 1;
            skip_spaces(&mut i);
            return (b.get(i) == Some(&b'>')).then_some(Prolog {
                doctype: start..i + 1,
                entities,
            });
        } else {
            return None;
        }
    }
}

/// The deepest element nesting in an entity value, stepped as [`nests_deeper_than`]
/// does but without the doctype arm.
fn markup_depth(fragment: &str) -> usize {
    let (mut depth, mut deepest) = (0usize, 0usize);
    let b = fragment.as_bytes();
    let mut i = 0;
    while let Some(off) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'<')) {
        i += off;
        let closing = b.get(i + 1) == Some(&b'/');
        let Some(end) = b.get(i..).and_then(|r| r.iter().position(|&c| c == b'>')) else {
            break;
        };
        let gt = i + end;
        if closing {
            depth = depth.saturating_sub(1);
        } else if b
            .get(i + 1)
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_' || *c == b':')
            && b[gt - 1] != b'/'
        {
            depth += 1;
            deepest = deepest.max(depth);
        }
        i = gt + 1;
    }
    deepest
}

impl std::error::Error for SvgError {}

/// A cheap, non-allocating "is this worth parsing", asked of every clipboard string:
/// does it start (after any prolog) with `<svg` or `<!DOCTYPE svg`. The app's
/// `import::vector::looks_like_svg` is only the byte-to-`str` adapter, so paste and
/// drop share this answer.
pub fn looks_like_svg(s: &str) -> bool {
    let head = before_root(s);
    head.starts_with("<svg") || head.starts_with("<!DOCTYPE svg")
}

/// `s` with everything that may legally precede the root element removed.
///
/// Skips an `<?xml …?>` declaration and any leading comments (Illustrator writes a
/// generator comment before the doctype). A byte-order mark is still refused: the
/// parser would refuse it anyway.
fn before_root(s: &str) -> &str {
    let s = s.trim_start();
    let mut head = s.strip_prefix("<?xml").map_or(s, |rest| {
        rest.find("?>")
            .map_or(rest, |i| &rest[i + 2..])
            .trim_start()
    });
    // A loop: a generator comment and a licence comment in a row is ordinary.
    while let Some(rest) = head.strip_prefix("<!--") {
        // Unterminated: answering `rest` would let `<!--<svg/>` read as a drawing.
        let Some(i) = rest.find("-->") else {
            return "";
        };
        head = rest[i + 3..].trim_start();
    }
    head
}

/// Read `svg` and build the nodes it describes under `parent`.
///
/// The subtree is wrapped in one `Group` whichever way the markup is shaped: a paste
/// is one undo step and one selection, and the root's `viewBox` needs a container.
pub fn import<'s>(
    svg: &str,
    ids: &'s mut IdSource,
    parent: NodeId,
    index: usize,
    // `None` where the caller has nowhere to put pictures; an `<image>` is then skipped.
    images: Option<&'s mut dyn ImageSink>,
) -> Result<Import, SvgError> {
    // SVG 1.1 files open with a `<!DOCTYPE>`; roxmltree never resolves an external
    // entity, `entities_expand_past` bounds the internal ones, and `nodes_limit`
    // is the second belt.
    let opts = roxmltree::ParsingOptions {
        allow_dtd: true,
        nodes_limit: 500_000,
    };
    // Depth first: `nodes_limit` bounds how many nodes, never how deep.
    if nests_deeper_than(svg, MAX_XML_DEPTH) {
        return Err(SvgError::TooDeep);
    }
    if entities_expand_past(svg) {
        return Err(SvgError::TooLarge);
    }
    let doc = roxmltree::Document::parse_with_options(svg, opts).map_err(|_| SvgError::NotXml)?;
    let root = doc.root_element();
    if root.tag_name().name() != "svg" {
        return Err(SvgError::NotSvg);
    }

    let size = declared_size(root);
    // Declared above `out`: the CSS rules inside `out.gradients` borrow these strings.
    let sheets = style_sheets(&doc);
    let mut out = Builder {
        ids,
        root_ns: root.tag_name().namespace(),
        ops: Vec::new(),
        created: 0,
        visited: 0,
        carried: 0,
        clip_outlines: ClipOutlines::default(),
        own_boxes: rustc_hash::FxHashMap::default(),
        heads: rustc_hash::FxHashMap::default(),
        child_counts: rustc_hash::FxHashMap::default(),
        shapes: 0,
        skipped: Vec::new(),
        approximated: Vec::new(),
        gradients: Gradients::collect(&doc, &sheets),
        in_clip: false,
        clip_ink: 0,
        use_depth: 0,
        depth: 0,
        images,
        added: Vec::new(),
    };
    out.gradients.viewport.set(
        view_box(root)
            .map(|r| r.size())
            .or_else(|| declared_pair(root)),
    );

    let group = out.ids.mint();
    // The `viewBox` is a transform only; with no `width`/`height` it is the identity.
    let view = view_transform(root);
    let own = out.root_transform(root, size);
    let transform = out.compose(own, view);
    out.push(Operation::CreateNode {
        id: group,
        parent,
        index,
        kind: NodeKind::Group,
        transform: Some(transform),
        name: element_name(root),
    });
    if view_box(root).is_some() && declared_pair(root).is_some() && aspect_ratio(root).slice {
        // The page is no frame, so what `slice` leaves past the viewport shows.
        out.approximate("preserveAspectRatio slice (not clipped)");
    }
    out.background(
        root,
        group,
        size.map(|s| view.inverse().transform_rect_bbox(s.to_rect())),
    );

    // The root's own presentation attributes count: Figma writes `<svg fill="none">`,
    // and starting from SVG's initial values would fill every child black.
    let inherited = resolve(root, &Style::initial(), &out.gradients);
    if out.gradients.css.complex {
        out.skip("style (complex selector)");
    }
    // A resampled stop list is there and slightly wrong; a pattern is not there.
    if out.gradients.resampled {
        out.approximate("gradient (too many stops)");
    }
    if out.gradients.unread_transform {
        out.skip("gradientTransform (unreadable)");
    }
    if out.gradients.patterns {
        out.skip("pattern (image fill)");
    }
    // The root's own opacity, display, effects, clip and mask, as a `<g>`'s.
    out.chrome(root, group, inherited.current, false, None);
    let mut clipped_away = out.collapsed(root);
    let mut masked = false;
    for (attr, mode) in [
        ("clip-path", MaskMode::Shape),
        ("mask", MaskMode::Luminance),
    ] {
        let Some(value) = property(root, attr, &out.gradients.css).filter(|v| v.trim() != "none")
        else {
            continue;
        };
        match out.gradients.clip(value) {
            // Two mask nodes in one group would be two runs, the second unmasked.
            Some(_) if masked => out.skip(&format!("{attr} (with a clip on the root)")),
            Some(def) => {
                masked = true;
                clipped_away |= out.mask_under(root, def, mode, attr, group, None);
            }
            None => out.skip(attr),
        }
    }
    if clipped_away {
        out.push(Operation::SetVisible {
            id: group,
            visible: false,
        });
    }
    out.children(root, group, &inherited);
    // After the walk: an unreadable `fill` is a fact about an element, hence the `Cell`.
    if out.gradients.unreadable_paint.get() {
        out.skip("fill or stroke (unreadable value)");
    }

    let Builder {
        ops,
        shapes,
        skipped,
        mut approximated,
        ..
    } = out;
    let (ops, stretched, clamped) = scale_baked(ops, parent, group);
    if stretched {
        approximated.push("uneven scale (strokes, corners and type at the mean)".to_string());
    }
    if clamped {
        approximated.push("type outside 1–1000 px (clamped)".to_string());
    }
    Ok(Import {
        tx: Transaction(ops),
        root: group,
        size,
        shapes,
        skipped,
        approximated,
    })
}

/// An icon's ink bound to the colour variable `var`: every solid fill and
/// stroke `tx` paints pure black takes the variable, keeping its own alpha;
/// any other paint is left as drawn. What *Insert icon* with a colour does.
pub fn bind_ink(tx: &mut Transaction, var: crate::variable::VarId) {
    use crate::variable::BrushSource;
    let bind = |brush: &mut BrushSource| {
        if let BrushSource::Literal(Brush::Solid(c)) = brush
            && c.to_rgba8().to_u8_array()[..3] == [0, 0, 0]
        {
            *brush = BrushSource::Bound {
                var,
                alpha: c.components[3],
            };
        }
    };
    for op in &mut tx.0 {
        match op {
            Operation::SetFills { fills, .. } => {
                fills.iter_mut().for_each(|f| bind(&mut f.value.brush));
            }
            Operation::SetStrokes { strokes, .. } => {
                strokes.iter_mut().for_each(|s| bind(&mut s.value.brush));
            }
            _ => {}
        }
    }
}

/// `ops` with every scale the markup put in a transform (the `viewBox` fit, a
/// `transform=` scale) baked into geometry, strokes, type and effects, as the Scale
/// tool draws it (`edit::baked_scale`): layout measures a layer in its own space,
/// so a 22 px icon drawn on a 256 viewBox would otherwise be a 256 box to a flex row.
///
/// The bake is folded into the import's own ops rather than appended, since callers
/// edit those afterwards (the root's placement, a bound colour) and an appended
/// `SetTransform` or `SetStrokes` would undo the edit. A bake that will not apply
/// leaves `ops` as they are. The first flag is true when an uneven scale reached
/// a stroke, a corner radius or type, which the model draws at the mean; the
/// second when the bake pushed a text's size past the model's range.
fn scale_baked(
    mut ops: Vec<Operation>,
    parent: NodeId,
    root: NodeId,
) -> (Vec<Operation>, bool, bool) {
    use crate::document::Document;
    // Most markup scales nothing; it skips the scratch document.
    let scaled = ops.iter().any(|op| match op {
        Operation::CreateNode {
            transform: Some(t), ..
        } => {
            let s = crate::build::Basis::of(*t).scale;
            (s.x - 1.0).abs() > 1e-9 || (s.y - 1.0).abs() > 1e-9
        }
        _ => false,
    });
    if !scaled {
        return (ops, false, false);
    }
    let mut scratch = Document::new(parent);
    let mut probe = ops.clone();
    // The scratch parent is empty, so the root goes in at the bottom.
    if let Some(Operation::CreateNode { index, .. }) = probe.first_mut() {
        *index = 0;
    }
    if scratch.apply(&Transaction(probe)).is_err() {
        return (ops, false, false);
    }
    let res = crate::Resolved::rebuild(&scratch);
    let mut baked = crate::edit::baked_scale(&scratch, &res, root);
    let mut after = scratch.clone();
    if baked.is_empty() || after.apply(&Transaction(baked.clone())).is_err() {
        return (ops, false, false);
    }
    // Each layer's old space maps onto its new one by what the bake took out of
    // its transforms. A line, an arc and a path carry their gradients in the bake
    // itself; a box-sized layer's are carried here, since the import creates the
    // layer and so `paint_box::keep_gradients` would skip it at the commit.
    let res_after = crate::Resolved::rebuild(&after);
    let mut stretched = false;
    let mut clamped = false;
    let created: Vec<NodeId> = ops
        .iter()
        .filter_map(|op| match op {
            Operation::CreateNode { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    for id in created {
        let (Some(node), Some(was), Some(now)) = (
            scratch.get(id),
            res.world_transform(id),
            res_after.world_transform(id),
        ) else {
            continue;
        };
        let by = now.inverse() * was;
        let [a, b, c, d, _, _] = by.as_coeffs();
        let tol = 1e-9 * a.abs().max(d.abs());
        let uneven = (a.abs() - d.abs()).abs() > tol || b.abs() + c.abs() > tol;
        if uneven
            && (!node.paint().strokes.is_empty()
                || matches!(node.kind(), NodeKind::Text { .. })
                || node.kind().corner_radii().is_some_and(|r| {
                    r.top_left > 0.0
                        || r.top_right > 0.0
                        || r.bottom_right > 0.0
                        || r.bottom_left > 0.0
                })
                || matches!(node.kind(), NodeKind::Path { corner_radii, .. } if corner_radii.iter().any(|r| *r > 0.0)))
        {
            stretched = true;
        }
        // The bake moves the scale into the font size, which the model clamps;
        // without the bake the type would have drawn at its true size.
        if let (NodeKind::Text { style, .. }, Some(NodeKind::Text { style: got, .. })) =
            (node.kind(), after.get(id).map(|n| n.kind()))
        {
            use crate::typography::{MAX_FONT_SIZE, MIN_FONT_SIZE};
            let want = style.font_size * (a * d - b * c).abs().sqrt();
            clamped |= (want < MIN_FONT_SIZE - 1e-6 && got.font_size <= MIN_FONT_SIZE)
                || (want > MAX_FONT_SIZE + 1e-6 && got.font_size >= MAX_FONT_SIZE);
        }
        if !matches!(
            node.kind(),
            NodeKind::Line { .. } | NodeKind::Arc { .. } | NodeKind::Path { .. }
        ) && (by.as_coeffs()[..4] != [1.0, 0.0, 0.0, 1.0])
        {
            crate::paint_box::carry_into(&scratch, id, by, &mut baked);
        }
    }
    if scratch.apply(&Transaction(baked.clone())).is_err() {
        return (ops, false, false);
    }
    // What the import's ops already carry is rewritten from the baked layers; a
    // paint list no op set yet, or anything else the bake wrote, is appended.
    let mut carried = rustc_hash::FxHashSet::default();
    for op in &mut ops {
        match op {
            Operation::CreateNode {
                id,
                kind,
                transform,
                ..
            } => {
                if let Some(n) = scratch.get(*id) {
                    *kind = n.kind().clone();
                    *transform = Some(n.transform());
                }
            }
            Operation::SetFills { id, fills } => {
                if let Some(n) = scratch.get(*id) {
                    fills.clone_from(&n.paint().fills);
                    carried.insert((*id, 0));
                }
            }
            Operation::SetStrokes { id, strokes } => {
                if let Some(n) = scratch.get(*id) {
                    strokes.clone_from(&n.paint().strokes);
                    carried.insert((*id, 1));
                }
            }
            Operation::SetEffects { id, effects } => {
                if let Some(n) = scratch.get(*id) {
                    *effects = n.effects().to_vec();
                    carried.insert((*id, 2));
                }
            }
            _ => {}
        }
    }
    for op in baked {
        let kept = match &op {
            // Carried by the `CreateNode` rewritten above.
            Operation::SetTransform { .. }
            | Operation::SetGeometry { .. }
            | Operation::SetTextStyle { .. }
            | Operation::SetTextSpans { .. }
            | Operation::SetParagraphStyle { .. }
            | Operation::SetParagraphSpans { .. } => false,
            Operation::SetFills { id, .. } => !carried.contains(&(*id, 0)),
            Operation::SetStrokes { id, .. } => !carried.contains(&(*id, 1)),
            Operation::SetEffects { id, .. } => !carried.contains(&(*id, 2)),
            _ => true,
        };
        if kept {
            ops.push(op);
        }
    }
    (ops, stretched, clamped)
}

/// The `width`/`height` the markup claims, or its `viewBox`'s: the caller wants the
/// size the drawing will occupy, and [`view_transform`] makes the drawing agree.
fn declared_size(root: roxmltree::Node<'_, '_>) -> Option<Size> {
    if let Some(s) = declared_pair(root) {
        return Some(s);
    }
    view_box(root).map(|r| r.size())
}

/// The layer name an element carries: `data-name` if it has one, else `id`.
///
/// `mastik_export::svg::name_attr` writes `data-name`; `id` is the fallback for
/// Illustrator and Inkscape files. `None` makes `op_create` generate a name.
fn element_name(el: roxmltree::Node<'_, '_>) -> Option<String> {
    el.attribute("data-name")
        .or_else(|| el.attribute("id"))
        .and_then(crate::naming::usable)
}

/// The `width`/`height` pair the root declares, or `None` when it declares nothing
/// positive. Shared by [`declared_size`] and [`view_transform`] so a zero or negative
/// size cannot produce a singular or flipped transform.
fn declared_pair(root: roxmltree::Node<'_, '_>) -> Option<Size> {
    let w = root.attribute("width").and_then(parse_abs_len)?;
    let h = root.attribute("height").and_then(parse_abs_len)?;
    (w > 0.0 && h > 0.0).then(|| Size::new(w, h))
}

/// SVG's XML namespace.
const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// CSS's absolute units in px, at 96 px to the inch.
const ABSOLUTE_UNITS: [(&str, f64); 5] = [
    ("in", 96.0),
    ("cm", 96.0 / 2.54),
    ("mm", 96.0 / 25.4),
    ("pt", 4.0 / 3.0),
    ("pc", 16.0),
];

/// A root length in px, CSS's absolute units converted at 96 px to the inch
/// (Inkscape writes `mm`, matplotlib and dvisvgm `pt`); a relative unit
/// (`%`, `em`) has no box to resolve against and is refused.
fn parse_abs_len(v: &str) -> Option<f64> {
    let v = v.trim();
    for (unit, px) in ABSOLUTE_UNITS {
        if let Some(n) = v.strip_suffix(unit) {
            return parse_len(n).map(|n| n * px).filter(|n| n.is_finite());
        }
    }
    parse_len(v)
}

fn view_box(root: roxmltree::Node<'_, '_>) -> Option<kurbo::Rect> {
    let v = root.attribute("viewBox")?;
    let n: Vec<f64> = numbers(v);
    match n.as_slice() {
        [x, y, w, h] if *w > 0.0 && *h > 0.0 => Some(kurbo::Rect::new(*x, *y, *x + *w, *y + *h)),
        _ => None,
    }
}

/// The `viewBox` → `width`/`height` mapping, as one affine.
fn view_transform(root: roxmltree::Node<'_, '_>) -> Affine {
    fit_view(root, declared_pair(root))
}

/// A `preserveAspectRatio`: how much of the space left over on each axis goes before
/// the `viewBox`, or `None` to stretch it over the viewport; and whether it covers the
/// viewport (`slice`) rather than fits inside.
struct AspectRatio {
    align: Option<(f64, f64)>,
    slice: bool,
}

/// `el`'s `preserveAspectRatio`, `xMidYMid meet` where it is missing or does not read.
fn aspect_ratio(el: roxmltree::Node<'_, '_>) -> AspectRatio {
    let mut words = el
        .attribute("preserveAspectRatio")
        .unwrap_or_default()
        .split_whitespace();
    let word = words.next().unwrap_or_default();
    let share = |v: &str| match v {
        "Min" => Some(0.0),
        "Mid" => Some(0.5),
        "Max" => Some(1.0),
        _ => None,
    };
    let align = word
        .strip_prefix('x')
        .and_then(|w| w.split_once('Y'))
        .and_then(|(x, y)| share(x).zip(share(y)));
    AspectRatio {
        align: (word != "none").then(|| align.unwrap_or((0.5, 0.5))),
        slice: align.is_some() && words.next() == Some("slice"),
    }
}

/// `el`'s `viewBox` fitted into a viewport `size` wide and high as its
/// `preserveAspectRatio` says, as one affine.
fn fit_view(el: roxmltree::Node<'_, '_>, size: Option<Size>) -> Affine {
    let Some(vb) = view_box(el) else {
        return Affine::IDENTITY;
    };
    let Some(size) = size else {
        // No box to fit into (a non-positive size lands here too): the drawing's own
        // units are the space and the viewBox only gives its origin.
        return Affine::translate((-vb.x0, -vb.y0));
    };
    let (w, h) = (size.width, size.height);
    let (sx, sy) = (w / vb.width(), h / vb.height());
    let AspectRatio { align, slice } = aspect_ratio(el);
    let placed = match align {
        None => Affine::scale_non_uniform(sx, sy),
        Some((ax, ay)) => {
            let s = if slice { sx.max(sy) } else { sx.min(sy) };
            let left = ((w - vb.width() * s) * ax, (h - vb.height() * s) * ay);
            Affine::translate(left) * Affine::scale(s)
        }
    };
    let fit = placed * Affine::translate((-vb.x0, -vb.y0));
    // A viewBox too small to divide by fits nothing: its origin only, as above.
    match crate::limits::affine_is_invertible(fit) {
        true => fit,
        false => Affine::translate((-vb.x0, -vb.y0)),
    }
}

/// The inherited half of SVG's presentation attributes; `opacity`, `transform` and
/// `display` do not inherit (a `Group` applies them to its subtree), so they are read
/// per element.
#[derive(Clone)]
struct Style {
    fill: Option<Paint>,
    stroke: Option<Paint>,
    stroke_width: f64,
    stroke_cap: kurbo::Cap,
    stroke_join: kurbo::Join,
    dashes: Vec<f64>,
    dash_offset: f64,
    miter_limit: f64,
    fill_rule: FillRule,
    fill_opacity: f32,
    stroke_opacity: f32,
    /// `currentColor`'s value, which is what the `color` property is for.
    current: Color,
    /// Whether `fill` and `stroke` are `currentColor`, which inherits as the
    /// keyword: a descendant's `color` repaints them.
    fill_current: bool,
    stroke_current: bool,
    /// The font properties inherit like paint. The family is the raw list, unresolved:
    /// picking from it needs the machine's fonts and reporting a miss is not pure.
    font_family: Option<String>,
    font_size: f64,
    weight: u16,
    italic: bool,
    anchor: Anchor,
    /// `letter-spacing` and `word-spacing` in px, `normal` as 0.
    letter_spacing: f64,
    word_spacing: f64,
    /// `text-decoration`'s lines, carried to the runs inside as SVG draws them.
    underline: bool,
    strikethrough: bool,
    /// `visibility: hidden`, inherited and undone by a descendant's `visible`,
    /// so it hides the drawn elements it reaches and never a container.
    hidden: bool,
}

/// One item of a `<text>`'s flattened content — see [`Builder::text_pieces`].
///
/// Pieces are text nodes, each with the innermost element it came from and that
/// element's resolved style, so `<tspan>x<tspan>y</tspan>z</tspan>` is three pieces.
enum TextPiece<'d, 'input> {
    /// Characters, the element they came from, and its resolved style.
    Run(&'d str, roxmltree::Node<'d, 'input>, Style),
    /// A positioned `<tspan>`, which ends the run so far and starts a node of its
    /// own. Emitted before the pieces inside it.
    Break(roxmltree::Node<'d, 'input>, Style),
}

/// `text-anchor`, which is inherited and therefore lives on [`Style`].
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Anchor {
    #[default]
    Start,
    Middle,
    End,
}

/// A paint before its opacity is folded in — a colour, or a reference to a gradient.
#[derive(Clone)]
enum Paint {
    Solid(Color),
    /// A gradient, the space its coordinates are written in, and its
    /// `gradientTransform`.
    ///
    /// The transform is carried, not baked in: it composes inside the
    /// [`GradientUnits`] mapping, unknown until the painted shape is ([`Paint::brush`]).
    /// Boxed so every `Solid` does not pay for the inline stops.
    Gradient(Box<peniko::Gradient>, GradientUnits, Affine),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GradientUnits {
    User,
    /// The default, and the one that needs the shape's own box to resolve.
    ObjectBounding,
}

impl Style {
    /// SVG's initial values: an element with no `fill` anywhere above it is black.
    fn initial() -> Self {
        Self {
            fill: Some(Paint::Solid(Color::BLACK)),
            stroke: None,
            stroke_width: 1.0,
            stroke_cap: kurbo::Cap::Butt,
            stroke_join: kurbo::Join::Miter,
            dashes: Vec::new(),
            dash_offset: 0.0,
            miter_limit: 4.0,
            fill_rule: FillRule::NonZero,
            fill_opacity: 1.0,
            stroke_opacity: 1.0,
            current: Color::BLACK,
            fill_current: false,
            stroke_current: false,
            // SVG's `medium` is 16, which is also the model's default.
            font_family: None,
            font_size: 16.0,
            weight: 400,
            italic: false,
            anchor: Anchor::Start,
            letter_spacing: 0.0,
            word_spacing: 0.0,
            underline: false,
            strikethrough: false,
            hidden: false,
        }
    }
}

struct Builder<'a, 'd, 'input> {
    ids: &'a mut IdSource,
    /// The namespace the root `<svg>` is in, read as SVG's whatever it is.
    root_ns: Option<&'d str>,
    /// Append only through [`Self::push`], which keeps [`Self::child_counts`] true; a
    /// bare `ops.push` of a `CreateNode` makes [`Self::index_in`] answer one low.
    ops: Vec<Operation>,
    /// Nodes emitted, against [`MAX_SVG_NODES`]; unlike [`Self::shapes`] it counts all.
    created: usize,
    /// XML nodes walked, built from or not, against [`MAX_SVG_VISITS`].
    visited: usize,
    /// Bytes of path and text the nodes carry, against [`MAX_SVG_CARRIED`].
    carried: usize,
    /// How each clip member's outline clips, read once however many elements it clips.
    clip_outlines: ClipOutlines,
    /// The boxes [`Self::keep_own_box`] kept, by element.
    own_boxes: rustc_hash::FxHashMap<roxmltree::NodeId, kurbo::Rect>,
    /// Each `<marker>`'s head and drawing span, read once however many strokes name it.
    heads: rustc_hash::FxHashMap<roxmltree::NodeId, Option<(crate::marker::Marker, f64)>>,
    /// Children given to each parent so far, so [`Self::index_in`] is a lookup.
    child_counts: rustc_hash::FxHashMap<NodeId, usize>,
    shapes: usize,
    skipped: Vec<String>,
    approximated: Vec<String>,
    gradients: Gradients<'d, 'input>,
    /// Whether the walk is inside a `<clipPath>`, where the fill rule comes from
    /// `clip-rule`.
    in_clip: bool,
    /// Clip members built so far that enclose any area, shown; a `<clipPath>`
    /// whose walk adds none clips its element away entirely.
    clip_ink: usize,
    /// How deep the walk is inside `<use>` instances, so a reference cycle stops.
    use_depth: usize,
    /// How deep the walk is inside nested elements; see [`MAX_SVG_NESTING`].
    depth: usize,
    /// Where an `<image>`'s bytes go — see [`ImageSink`].
    images: Option<&'a mut dyn ImageSink>,
    /// Which pictures already have an `AddImage` in this transaction.
    added: Vec<crate::image::ImageId>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::effect::EffectKind;

    /// A document with one import applied, and the nodes it made.
    fn imported(svg: &str) -> (Document, Import) {
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let out = import(svg, &mut ids, root, 0, None).expect("valid SVG");
        doc.apply(&out.tx).expect("the transaction applies");
        (doc, out)
    }

    /// `bind_ink` binds a black fill and stroke to the variable, each keeping
    /// its alpha, and leaves a coloured paint as drawn.
    /// flip: `bind_ink` binding every solid paint → fails at "the fill and the
    /// stroke" (three bound).
    #[test]
    fn an_icons_black_ink_binds_and_its_colours_stay() {
        use crate::variable::BrushSource;
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M0 0H10V10Z" fill="#000" fill-opacity="0.5" stroke="#000"/><path d="M0 0H5V5Z" fill="#f00"/></svg>"##;
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut out = import(svg, &mut ids, root, 0, None).expect("valid SVG");
        let var = ids.mint_var();
        bind_ink(&mut out.tx, var);
        let mut brushes = Vec::new();
        for op in &out.tx.0 {
            match op {
                Operation::SetFills { fills, .. } => {
                    brushes.extend(fills.iter().map(|f| f.value.brush.clone()));
                }
                Operation::SetStrokes { strokes, .. } => {
                    brushes.extend(strokes.iter().map(|s| s.value.brush.clone()));
                }
                _ => {}
            }
        }
        let bound: Vec<f32> = (brushes.iter())
            .filter_map(|b| match b {
                BrushSource::Bound { var: v, alpha } if *v == var => Some(*alpha),
                _ => None,
            })
            .collect();
        assert_eq!(bound.len(), 2, "the fill and the stroke: {brushes:?}");
        assert!(bound.iter().any(|a| (a - 0.5).abs() < 1e-3), "alpha kept");
        assert!(
            brushes
                .iter()
                .any(|b| matches!(b, BrushSource::Literal(Brush::Solid(_)))),
            "the red stays"
        );
    }

    /// Arithmetic on finite numbers that overflows, a transform product (within a
    /// list, or an element's with its shape's own placement), a `viewBox` fit, a
    /// radial radius past `f32` and a `NaN%` start offset, is dropped or held
    /// rather than refused by the commit; a nested `<svg>`, a `<use>` and a
    /// `<text>`'s placement too, and a length its unit takes past the range.
    /// flip: `Builder::compose` keeping the element × placement product →
    /// `imported` panics at the commit.
    #[test]
    fn overflowing_arithmetic_does_not_fail_the_import() {
        for svg in [
            r#"<svg xmlns="http://www.w3.org/2000/svg"><svg x="1e308" transform="scale(10)"><rect width="1" height="1"/></svg></svg>"#,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><rect id="r" width="1" height="1"/></defs><use href="#r" x="1e308" transform="scale(10)"/></svg>"##,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text x="1e308" dx="1e308">A</text></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><text x="1e308" transform="scale(10)">A</text></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><g transform="scale(1e200) scale(1e200)"><rect width="10" height="10"/></g></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect transform="scale(10)" x="1e308" width="10" height="10"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10" viewBox="0 0 1e-310 1e-310"><rect width="10" height="10"/></svg>"#,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><radialGradient id="g" r="1e39"><stop offset="0" stop-color="#f00"/></radialGradient></defs><rect width="10" height="10" fill="url(#g)"/></svg>"##,
            r##"<svg xmlns="http://www.w3.org/2000/svg"><defs><path id="p" d="M0 0 L100 0"/></defs><text><textPath href="#p" startOffset="NaN%">Hi</textPath></text></svg>"##,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><rect width="1e308in" height="5"/><circle r="1e308"/><line x1="-1e308" x2="1e308" stroke="black"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 200 200"><rect width="1e308%" height="5"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><path d="M0 0H9" stroke="black" stroke-width="1e308in" stroke-dasharray="1e308in" stroke-dashoffset="1e308em"/></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg"><g font-size="1e307"><text font-size="9999%" letter-spacing="1e308em">A</text></g></svg>"#,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="1e308in" height="1e308in" viewBox="0 0 9 9"><svg width="1e308%" height="9"/></svg>"#,
        ] {
            let (doc, _) = imported(svg);
            let bytes = crate::io::save(&doc).expect("it saves");
            crate::io::load(&bytes).unwrap_or_else(|e| panic!("{svg}: {e}"));
        }
    }

    /// A huge finite dash offset scaled by the `viewBox` fit stays finite, so
    /// the import saves a document that reopens.
    /// flip: `scale_scalars` keeping an overflowed offset, with
    /// `Stroke::is_finite` blind to the offset → fails at "it reopens".
    #[test]
    fn a_huge_dash_offset_scaled_by_the_viewbox_still_reopens() {
        let (doc, _) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="200" viewBox="0 0 100 100">
                  <path d="M0 0H100" stroke="#000" stroke-dasharray="4 4" stroke-dashoffset="1e308"/>
                  <path d="M0 9H100" stroke="#000" stroke-dashoffset="1e308"/>
                </svg>"##,
        );
        let bytes = crate::io::save_checked(&doc).expect("it reopens");
        assert!(crate::io::load(&bytes).is_ok());
    }

    /// An `id` that is not a usable name falls through to the generated name; the
    /// fourth rect is the control that an ordinary `id` survives.
    ///
    /// flip: `element_name` back to `.map(str::to_string)` → fails at the first rect.
    #[test]
    fn an_unusable_id_falls_through_to_the_generated_name() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect id="" width="10" height="10"/>
                  <rect id="   " width="10" height="10"/>
                  <rect data-name="a&#10;b" width="10" height="10"/>
                  <rect id="Roof" width="10" height="10"/>
                </svg>"##,
        );
        let names: Vec<String> = shapes(&doc, &out)
            .iter()
            .map(|id| doc.get(*id).unwrap().name().to_string())
            .collect();
        assert_eq!(names.len(), 4, "the fixture is four rects");

        for (i, n) in names.iter().take(2).enumerate() {
            let stem = n.split(' ').next().unwrap_or_default();
            assert!(
                crate::naming::is_generated(stem),
                "rect {i} kept an unusable id: {n:?}"
            );
        }
        assert_eq!(names[2], "a b", "the line break should have become a space");
        assert_eq!(names[3], "Roof", "an ordinary id is untouched");
    }

    /// Every node under the import's root group, in document order.
    fn shapes(doc: &Document, out: &Import) -> Vec<NodeId> {
        fn walk(doc: &Document, id: NodeId, into: &mut Vec<NodeId>) {
            for c in doc
                .get(id)
                .map(|n| n.children().to_vec())
                .unwrap_or_default()
            {
                into.push(c);
                walk(doc, c, into);
            }
        }
        let mut v = Vec::new();
        walk(doc, out.root, &mut v);
        v
    }

    fn world_box(doc: &Document, id: NodeId) -> kurbo::Rect {
        let res = crate::Resolved::rebuild(doc);
        res.world_bounds(id).expect("a live node has bounds")
    }

    /// A transform list composes left to right and its angles are degrees.
    ///
    /// flip: `out *= t` to `out = t * out` → fails at the translate-then-rotate point.
    #[test]
    fn a_transform_list_composes_left_to_right_in_degrees() {
        let parse_transform = |v| parse_transform(v, 16.0, None).affine;
        let t = parse_transform("translate(10,0) rotate(90)");
        let p = t * Point::new(1.0, 0.0);
        assert!(
            (p - Point::new(10.0, 1.0)).hypot() < 1e-9,
            "rotate happens inside the translate: {p:?}"
        );
        // A rotation about a point fixes that point.
        let about = parse_transform("rotate(180 5 5)");
        let q = about * Point::new(5.0, 5.0);
        assert!((q - Point::new(5.0, 5.0)).hypot() < 1e-9, "{q:?}");
        assert!(((about * Point::new(6.0, 5.0)) - Point::new(4.0, 5.0)).hypot() < 1e-9);
    }

    /// The primitives land where the markup says; boxes are off the origin so a
    /// forgotten translate would show.
    #[test]
    fn the_primitives_land_where_the_markup_says() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect x="10" y="20" width="30" height="40"/>
                 <circle cx="100" cy="50" r="25"/>
                 <ellipse cx="200" cy="60" rx="40" ry="10"/>
               </svg>"#,
        );
        let ids = shapes(&doc, &out);
        assert_eq!(ids.len(), 3, "three shapes, and no group per shape");
        assert_eq!(out.shapes, 3);
        let boxes: Vec<kurbo::Rect> = ids.iter().map(|id| world_box(&doc, *id)).collect();
        assert_eq!(
            boxes[0],
            kurbo::Rect::new(10.0, 20.0, 40.0, 60.0),
            "the rect"
        );
        assert_eq!(
            boxes[1],
            kurbo::Rect::new(75.0, 25.0, 125.0, 75.0),
            "the circle"
        );
        assert_eq!(
            boxes[2],
            kurbo::Rect::new(160.0, 50.0, 240.0, 70.0),
            "the ellipse"
        );
    }

    /// A `viewBox` scales the drawing onto the declared size, which is what `size` reports.
    #[test]
    fn a_view_box_scales_the_drawing_onto_the_declared_size() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 48 48">
                 <rect x="0" y="0" width="48" height="48"/>
               </svg>"#,
        );
        assert_eq!(out.size, Some(Size::new(24.0, 24.0)));
        let id = shapes(&doc, &out)[0];
        assert_eq!(world_box(&doc, id), kurbo::Rect::new(0.0, 0.0, 24.0, 24.0));
    }

    /// An icon drawn small on a large `viewBox`, with a `transform=` scale inside,
    /// lands with no scale in any transform: the root's own box, the one layout
    /// measures, is the declared 22, and the strokes and type are drawn as before.
    ///
    /// flip: `import` returning its ops unbaked (no `scale_baked`) → fails at "no
    /// scale left".
    #[test]
    fn an_imported_scale_is_baked_into_geometry() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22" viewBox="0 0 256 256">
                 <g transform="scale(2)">
                   <path d="M0 0 L64 0 L64 64 Z" stroke="black" stroke-width="8"/>
                 </g>
                 <rect x="128" y="128" width="128" height="128" stroke="black" stroke-width="16"/>
                 <text x="0" y="200" font-size="32">A</text>
               </svg>"#,
        );
        let k = 22.0 / 256.0;
        for id in std::iter::once(out.root).chain(shapes(&doc, &out)) {
            let s = crate::build::Basis::of(doc.get(id).unwrap().transform()).scale;
            assert!(
                (s.x - 1.0).abs() < 1e-9 && (s.y - 1.0).abs() < 1e-9,
                "no scale left on {id:?}: {s:?}"
            );
        }
        let res = crate::Resolved::rebuild(&doc);
        let own = crate::query::local_box(&doc, &res, out.root).expect("a box");
        assert!(
            (own.width() - 22.0).abs() < 1.0 && (own.height() - 22.0).abs() < 1.5,
            "the root's own box is the icon's: {own:?}"
        );
        let nodes = shapes(&doc, &out);
        let width_of = |kind: fn(&NodeKind) -> bool| {
            let id = *nodes
                .iter()
                .find(|id| kind(doc.get(**id).unwrap().kind()))
                .unwrap();
            (id, doc.get(id).unwrap().paint().strokes[0].width)
        };
        let (path, w) = width_of(|k| matches!(k, NodeKind::Path { .. }));
        assert!(
            (w - 16.0 * k).abs() < 1e-6,
            "the scaled group's stroke: {w}"
        );
        // World bounds take in the centred stroke, half its width each side.
        let b = world_box(&doc, path);
        assert!(
            (b.width() - 128.0 * k - w).abs() < 1e-6,
            "the path's points: {b:?}"
        );
        let (rect, w) = width_of(|k| matches!(k, NodeKind::Rect { .. }));
        assert!((w - 16.0 * k).abs() < 1e-6, "the rect's stroke: {w}");
        let b = world_box(&doc, rect);
        assert!(
            (b.x0 - 128.0 * k + w / 2.0).abs() < 1e-6 && (b.width() - 128.0 * k - w).abs() < 1e-6,
            "the rect: {b:?}"
        );
        let text = *nodes
            .iter()
            .find(|id| matches!(doc.get(**id).unwrap().kind(), NodeKind::Text { .. }))
            .unwrap();
        let NodeKind::Text { style, .. } = doc.get(text).unwrap().kind() else {
            unreachable!()
        };
        let size = style.font_size;
        assert!((size - 32.0 * k).abs() < 1e-6, "the type: {size}");
    }

    /// A baked scale carries a box-sized layer's gradient with its box, so a rect
    /// drawn 200 wide on a viewBox and landed 20 wide still shows the whole ramp, and
    /// a path's control rides the scale once, not twice. flip: `scale_baked`'s
    /// sized-kind carry removed → fails at the rect's gradient end.
    #[test]
    fn an_imported_scale_carries_the_gradients() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" viewBox="0 0 200 100">
                 <defs><linearGradient id="g" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="200" y2="0">
                   <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                 </linearGradient></defs>
                 <rect width="200" height="100" fill="url(#g)"/>
                 <ellipse cx="100" cy="50" rx="100" ry="50" fill="url(#g)"/>
                 <path d="M0 0 L200 0 L200 100 Z" fill="url(#g)"/>
               </svg>"##,
        );
        for id in shapes(&doc, &out) {
            let node = doc.get(id).unwrap();
            let Some(crate::image::Brush::Gradient(g)) = node.paint().fills[0].brush.literal()
            else {
                panic!("a gradient fill on {:?}", node.kind())
            };
            let peniko::GradientKind::Linear(line) = g.gradient.kind else {
                panic!("linear")
            };
            let end = g.transform * line.end;
            // An ellipse's and a rect's box sit at their origin; the path's points
            // and its gradient share its own space.
            let world = crate::Resolved::rebuild(&doc).world_transform(id).unwrap();
            let end = world * end;
            assert!(
                (end.x - 20.0).abs() < 1e-6,
                "{:?}: the gradient ends at the shape's right edge, {end:?}",
                node.kind()
            );
        }
        assert!(
            out.approximated.is_empty(),
            "a uniform scale is exact: {:?}",
            out.approximated
        );
    }

    /// A non-uniform scale baked into a stroke, a corner or type is drawn at the
    /// mean, which the import reports. flip: the report removed → fails here.
    #[test]
    fn a_stretched_scale_baked_into_a_stroke_is_reported() {
        let (_, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
                 <g transform="scale(4,1)">
                   <rect x="5" y="10" width="40" height="80" rx="10" fill="none" stroke="black" stroke-width="2"/>
                 </g>
               </svg>"#,
        );
        assert_eq!(out.approximated.len(), 1, "{:?}", out.approximated);
        // The control: a stretched shape with no stroke, corner or type is exact.
        let (_, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200" height="100">
                 <g transform="scale(4,1)"><rect x="5" y="10" width="40" height="80"/></g>
               </svg>"#,
        );
        assert!(out.approximated.is_empty(), "{:?}", out.approximated);
    }

    /// A root sized in an absolute unit lands at its CSS pixel size, as a
    /// browser draws it: Inkscape's A4 in `mm`, matplotlib's figure in `pt`.
    /// flip: `declared_pair` reading through `parse_len` → fails at "mm".
    #[test]
    fn a_root_in_absolute_units_lands_at_its_pixel_size() {
        for (w, h, vb, want, why) in [
            ("210mm", "297mm", "0 0 210 297", (793.7, 1122.5), "mm"),
            (
                "460.8pt",
                "345.6pt",
                "0 0 460.8 345.6",
                (614.4, 460.8),
                "pt",
            ),
            ("2in", "1in", "0 0 2 1", (192.0, 96.0), "in"),
        ] {
            let (doc, out) = imported(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="{vb}">
                     <rect x="0" y="0" width="{}" height="{}"/>
                   </svg>"#,
                vb.split(' ').nth(2).unwrap(),
                vb.split(' ').nth(3).unwrap(),
            ));
            let size = out.size.expect("a size");
            assert!(
                (size.width - want.0).abs() < 0.1 && (size.height - want.1).abs() < 0.1,
                "{why}: {size:?}"
            );
            let id = *shapes(&doc, &out).last().unwrap();
            let b = world_box(&doc, id);
            assert!(
                (b.width() - want.0).abs() < 0.1,
                "{why}: the drawing fills it: {b:?}"
            );
        }
    }

    /// A non-positive `width`/`height` is no declaration to either reader, so the
    /// drawing pastes at its own units instead of collapsing or flipping.
    ///
    /// flip: `declared_pair`'s `w > 0.0 && h > 0.0` dropped → fails at the size assertion for `24×0`.
    #[test]
    fn a_declared_size_that_is_not_a_size_leaves_the_drawing_at_its_own_units() {
        let at = |w: &str, h: &str| {
            let (doc, out) = imported(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 48 48">
                     <rect x="0" y="0" width="48" height="48"/>
                   </svg>"#
            ));
            let id = shapes(&doc, &out)[0];
            (out.size, world_box(&doc, id))
        };

        for (w, h, why) in [
            ("24", "0", "a zero height is no declaration"),
            ("-24", "-24", "and neither is a negative pair"),
            ("0", "0", "nor two zeroes"),
        ] {
            let (size, box_) = at(w, h);
            assert_eq!(
                size,
                Some(Size::new(48.0, 48.0)),
                "{why}: the size falls through to the viewBox"
            );
            assert_eq!(
                box_,
                kurbo::Rect::new(0.0, 0.0, 48.0, 48.0),
                "{why}: and so does the geometry, rather than collapsing or flipping"
            );
        }

        assert_eq!(
            at("24", "24"),
            (
                Some(Size::new(24.0, 24.0)),
                kurbo::Rect::new(0.0, 0.0, 24.0, 24.0)
            ),
            "control: a positive pair is still fitted onto"
        );
    }

    /// Paint inherits down groups, and an inline `style` beats a presentation attribute.
    #[test]
    fn paint_inherits_and_an_inline_style_wins() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <g fill="#ff0000">
                   <rect width="10" height="10" fill="#0000ff" style="fill:#00ff00"/>
                   <rect width="10" height="10"/>
                 </g>
               </svg>"##,
        );
        let ids = shapes(&doc, &out);
        // Four channels, not a packed integer: `Rgba8::to_u32` packs little-endian.
        let fill = |id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
            Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
            other => panic!("a solid fill, got {other:?}"),
        };
        assert_eq!(fill(ids[1]), [0, 255, 0, 255], "style beats the attribute");
        assert_eq!(
            fill(ids[2]),
            [255, 0, 0, 255],
            "and the group's red inherits"
        );
    }

    /// A repeated declaration takes its last value, and `inherit` on a cap keeps
    /// the parent's, as a browser reads them.
    /// flip: `css::declaration` keeping the first match → fails at "the last".
    #[test]
    fn the_last_declaration_wins_and_inherit_keeps_the_parents() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="10" height="10" style="fill:#ff0000;fill:#00ff00"/>
                 <g stroke-linecap="round">
                   <path stroke="#000" stroke-linecap="inherit" d="M0 0 L10 0"/>
                 </g>
               </svg>"##,
        );
        let ids = shapes(&doc, &out);
        let rect = ids
            .iter()
            .filter_map(|id| doc.get(*id))
            .find(|n| matches!(n.kind(), crate::node::NodeKind::Rect { .. }))
            .expect("the rect");
        assert!(
            matches!(rect.paint().fills[0].brush.literal(), Some(Brush::Solid(c))
                if c.to_rgba8().to_u8_array() == [0, 255, 0, 255]),
            "the last fill wins"
        );
        let path = ids
            .iter()
            .filter_map(|id| doc.get(*id))
            .find(|n| !n.paint().strokes.is_empty())
            .expect("the stroked path");
        assert_eq!(path.paint().strokes[0].value.cap, kurbo::Cap::Round);
    }

    /// `fill="none"` is unpainted, while the default with no `fill` is black.
    #[test]
    fn none_is_unpainted_and_the_default_is_black() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="10" height="10" fill="none" stroke="black"/>
                 <rect width="10" height="10"/>
               </svg>"#,
        );
        let ids = shapes(&doc, &out);
        assert!(
            doc.get(ids[0]).unwrap().paint().fills.is_empty(),
            "no fill at all, rather than a transparent one"
        );
        assert_eq!(doc.get(ids[0]).unwrap().paint().strokes.len(), 1);
        assert_eq!(
            doc.get(ids[1]).unwrap().paint().fills.len(),
            1,
            "and an unpainted rect is black, which is SVG's initial value"
        );
    }

    /// `fill-rule="evenodd"` is carried, so a compound path keeps its holes.
    #[test]
    fn the_even_odd_rule_is_carried() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <path d="M0 0h100v100h-100z M30 30h40v40h-40z" fill-rule="evenodd"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        assert_eq!(doc.get(id).unwrap().fill_rule(), FillRule::EvenOdd);
        let NodeKind::Path { path, .. } = doc.get(id).unwrap().kind() else {
            panic!("a Path")
        };
        assert!(!FillRule::EvenOdd.contains(path, Point::new(50.0, 50.0)));
        assert!(FillRule::EvenOdd.contains(path, Point::new(10.0, 50.0)));
    }

    /// What it cannot read is reported once per kind, not dropped.
    #[test]
    fn unsupported_elements_are_counted_once_each() {
        let (_doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="10" height="10"/>
                 <image href="a.png" width="10" height="10"/>
                 <image href="b.png" width="10" height="10"/>
                 <foreignObject width="10" height="10"/>
               </svg>"#,
        );
        assert_eq!(
            out.skipped,
            vec!["image (external)", "foreignObject"],
            "one entry per *kind* of loss, however many times it occurs — and an \
             image says why it was skipped, a file this paste never had"
        );
        assert_eq!(out.shapes, 1, "and what it could read still arrived");
    }

    /// A sink that accepts anything; the id is the byte length, so one payload twice
    /// is the same picture.
    struct FakeImages(usize);

    impl ImageSink for FakeImages {
        fn place(
            &mut self,
            bytes: Vec<u8>,
            format: crate::image::ImageFormat,
        ) -> Option<(crate::image::ImageId, crate::image::ImageEntry)> {
            self.0 += 1;
            let id = crate::image::ImageId(format!("test:{}", bytes.len()));
            Some((
                id,
                crate::image::ImageEntry {
                    source: crate::image::ImageSource::Embedded(bytes.into()),
                    format,
                    width: 10,
                    height: 5,
                },
            ))
        }
    }

    fn imported_with(svg: &str, sink: &mut FakeImages) -> (Document, Import) {
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let out = import(svg, &mut ids, root, 0, Some(sink)).expect("valid SVG");
        doc.apply(&out.tx).expect("the transaction applies");
        (doc, out)
    }

    /// An `<image>` becomes a `Rect` with an image fill, fitted `Fit` because SVG's
    /// default `meet` is contain, not the field's own default.
    #[test]
    fn an_image_becomes_a_rect_with_an_image_fill() {
        let mut sink = FakeImages(0);
        let (doc, out) = imported_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <image x="5" y="7" width="40" height="20"
                         href="data:image/png;base64,AAECAwQ="/>
                </svg>"##,
            &mut sink,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        assert_eq!(sink.0, 1, "the bytes reached the host once");
        let id = shapes(&doc, &out)[0];
        assert_eq!(
            world_box(&doc, id),
            kurbo::Rect::new(5.0, 7.0, 45.0, 27.0),
            "at its own x and y, at its own size"
        );
        let Some(Brush::Image(b)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("an image fill")
        };
        assert_eq!(
            b.image.fit,
            crate::image::ImageFit::Fit,
            "SVG's default is contain, which is not this field's default"
        );
    }

    /// The same picture twice is one table entry and two fills.
    #[test]
    fn one_picture_used_twice_is_added_to_the_table_once() {
        let mut sink = FakeImages(0);
        let (_doc, out) = imported_with(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <image width="10" height="10" href="data:image/png;base64,AAECAwQ="/>
                  <image x="20" width="10" height="10" href="data:image/png;base64,AAECAwQ="/>
                </svg>"##,
            &mut sink,
        );
        assert_eq!(out.shapes, 2, "two layers");
        let adds = out
            .tx
            .0
            .iter()
            .filter(|op| matches!(op, Operation::AddImage { .. }))
            .count();
        assert_eq!(adds, 1, "and one entry in the table");
    }

    /// Without a sink an `<image>` is skipped and counted.
    #[test]
    fn an_image_with_nowhere_to_go_is_skipped() {
        let (_doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <image width="10" height="10" href="data:image/png;base64,AAECAwQ="/>
                </svg>"##,
        );
        assert_eq!(out.skipped, vec!["image"]);
        assert_eq!(out.shapes, 0);
    }

    /// A `<defs>` is read by lookup and never walked.
    #[test]
    fn defs_contribute_no_shapes() {
        let (_doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><rect id="tpl" width="99" height="99"/></defs>
                 <rect width="10" height="10"/>
               </svg>"#,
        );
        assert_eq!(out.shapes, 1, "the template is not a shape");
    }

    /// `stop-opacity` is clamped into `0..=1`; both ends are asserted so a bare `min` fails.
    #[test]
    fn a_stop_opacity_outside_zero_to_one_is_clamped_on_import() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g">
                     <stop offset="0" stop-color="red" stop-opacity="5"/>
                     <stop offset="0.5" stop-color="lime" stop-opacity="-1"/>
                     <stop offset="1" stop-color="blue" stop-opacity="0.25"/>
                   </linearGradient>
                 </defs>
                 <rect width="50" height="20" fill="url(#g)"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a gradient fill")
        };
        let alphas: Vec<f32> = g
            .gradient
            .stops
            .iter()
            .map(|s| s.color.to_alpha_color::<peniko::color::Srgb>().components[3])
            .collect();
        assert_eq!(
            alphas.len(),
            3,
            "the fixture must reach the state: three stops"
        );
        assert_eq!(alphas[0], 1.0, "5 clamps to the ceiling");
        assert_eq!(alphas[1], 0.0, "-1 clamps to the floor");
        assert!(
            (alphas[2] - 0.25).abs() < 1e-6,
            "and an in-range value is untouched, got {}",
            alphas[2]
        );
    }

    /// A bounding-box gradient (SVG's default units) resolves against the shape it is on.
    #[test]
    fn a_bounding_box_gradient_is_mapped_onto_the_shape() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g"><stop offset="0" stop-color="red"/>
                     <stop offset="1" stop-color="blue"/></linearGradient>
                 </defs>
                 <rect x="100" y="0" width="50" height="20" fill="url(#g)"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a gradient fill")
        };
        let peniko::GradientKind::Linear(l) = g.gradient.kind else {
            panic!("linear")
        };
        assert!((l.start.x - 0.0).abs() < 1e-9, "{:?}", l.start);
        assert!((l.end.x - 50.0).abs() < 1e-9, "{:?}", l.end);
        assert_eq!(g.gradient.stops.len(), 2);
        assert_eq!(
            g.transform,
            Affine::IDENTITY,
            "a linear mapping is baked into the two points, so nothing rides along"
        );
    }

    /// A duplicate id is first-wins in every id map, so the `href` path and the fill
    /// path agree (Chrome paints red).
    ///
    /// flip: `by_id.entry(id).or_insert(…)` back to `by_id.insert(id, …)` → fails at the `seen` assertion.
    #[test]
    fn a_duplicate_gradient_id_resolves_to_the_first_definition() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <defs>
                   <linearGradient id="g"><stop offset="0" stop-color="red"/>
                     <stop offset="1" stop-color="red"/></linearGradient>
                   <linearGradient id="g"><stop offset="0" stop-color="blue"/>
                     <stop offset="1" stop-color="blue"/></linearGradient>
                   <linearGradient id="h" xlink:href="#g"/>
                 </defs>
                 <rect width="50" height="20" fill="url(#g)"/>
                 <rect width="50" height="20" fill="url(#h)"/>
               </svg>"##,
        );
        let ids = shapes(&doc, &out);
        assert_eq!(ids.len(), 2, "the fixture is two rects");

        let seen: Vec<&str> = ids
            .iter()
            .enumerate()
            .map(|(i, id)| {
                let Some(Brush::Gradient(g)) =
                    doc.get(*id).unwrap().paint().fills[0].brush.literal()
                else {
                    panic!("rect {i}: a gradient fill")
                };
                let c = g.gradient.stops[0].color;
                match (c.components[0], c.components[2]) {
                    (1.0, 0.0) => "red",
                    (0.0, 1.0) => "blue",
                    _ => panic!("rect {i}: neither fixture colour: {c:?}"),
                }
            })
            .collect();
        assert_eq!(
            seen,
            ["red", "red"],
            "url(#g) and url(#h) must resolve to the same first definition"
        );
    }

    /// The linear gradient on the first shape under the import's root.
    fn first_linear(
        doc: &Document,
        out: &Import,
    ) -> (peniko::Gradient, peniko::LinearGradientPosition) {
        let id = shapes(doc, out)[0];
        let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a gradient fill")
        };
        let peniko::GradientKind::Linear(l) = g.gradient.kind else {
            panic!("linear")
        };
        (g.gradient.clone(), l)
    }

    /// A gradient inherits stops and position through `xlink:href`.
    #[test]
    fn a_gradient_inherits_stops_and_position_through_xlink_href() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <defs>
                   <linearGradient id="base" gradientUnits="userSpaceOnUse" x1="0" y1="0" x2="40" y2="0">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </linearGradient>
                   <linearGradient id="g" xlink:href="#base"/>
                 </defs>
                 <rect width="50" height="20" fill="url(#g)"/>
               </svg>"##,
        );
        let (g, l) = first_linear(&doc, &out);
        assert_eq!(g.stops.len(), 2, "the stops came from behind the href");
        assert!(
            (l.end.x - 40.0).abs() < 1e-9,
            "and so did x2, rather than defaulting to 1: {l:?}"
        );
    }

    /// A gradient `href` cycle ends rather than looping.
    #[test]
    fn a_gradient_href_cycle_stops_rather_than_recursing_forever() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink">
                 <defs>
                   <linearGradient id="a" xlink:href="#b"/>
                   <linearGradient id="b" xlink:href="#a"><stop offset="0" stop-color="red"/>
                     <stop offset="1" stop-color="blue"/></linearGradient>
                 </defs>
                 <rect width="50" height="20" fill="url(#a)"/>
               </svg>"##,
        );
        assert_eq!(first_linear(&doc, &out).0.stops.len(), 2);
    }

    /// A `userSpaceOnUse` gradient has the shape's placement mapped back out of it.
    #[test]
    fn a_user_space_gradient_lands_in_the_shapes_own_space() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g" gradientUnits="userSpaceOnUse" x1="100" y1="0" x2="150" y2="0">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </linearGradient>
                 </defs>
                 <rect x="100" y="0" width="50" height="20" fill="url(#g)"/>
               </svg>"##,
        );
        let (_, l) = first_linear(&doc, &out);
        assert!((l.start.x - 0.0).abs() < 1e-9, "{:?}", l.start);
        assert!((l.end.x - 50.0).abs() < 1e-9, "{:?}", l.end);
    }

    /// `gradientTransform` composes inside the `gradientUnits` mapping.
    #[test]
    fn a_gradient_transform_applies_inside_the_units_mapping() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g" gradientUnits="userSpaceOnUse"
                                   gradientTransform="scale(2,1)" x1="0" y1="0" x2="25" y2="0">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </linearGradient>
                 </defs>
                 <rect width="50" height="20" fill="url(#g)"/>
               </svg>"##,
        );
        let (_, l) = first_linear(&doc, &out);
        assert!((l.end.x - 50.0).abs() < 1e-9, "{:?}", l.end);
    }

    /// A non-uniform transform keeps a linear gradient's bands square to its own space.
    ///
    /// flip: the covector replaced with `p(l.end)` → fails at the `l.end` assertion (the only test that bites).
    #[test]
    fn a_squashed_transform_keeps_a_linear_gradients_bands_square_to_its_own_space() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g" gradientUnits="userSpaceOnUse"
                                   gradientTransform="scale(1,0.25)" x1="0" y1="0" x2="40" y2="40">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </linearGradient>
                 </defs>
                 <rect width="40" height="40" fill="url(#g)"/>
               </svg>"##,
        );
        let (_, l) = first_linear(&doc, &out);
        assert!((l.start.to_vec2()).hypot() < 1e-9, "{:?}", l.start);
        assert!(
            (l.end.x - 4.705_882_35).abs() < 1e-6 && (l.end.y - 18.823_529_4).abs() < 1e-6,
            "the bands stay at 45° in gradient space, so the vector tilts: {:?}",
            l.end
        );
    }

    /// A radius scales by `sqrt(|det|)`, so a quarter-turn rotation keeps it.
    ///
    /// flip: `(|a| + |d|) / 2` → radius 0, fails at the `end_radius` assertion.
    #[test]
    fn a_rotated_gradient_transform_keeps_a_radial_gradients_radius() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <radialGradient id="g" gradientUnits="userSpaceOnUse"
                                   gradientTransform="matrix(0, 2, -2, 0, 0, 0)"
                                   cx="0" cy="0" r="10">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </radialGradient>
                 </defs>
                 <rect width="50" height="50" fill="url(#g)"/>
               </svg>"##,
        );
        let id = shapes(&doc, &out)[0];
        let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a gradient fill")
        };
        let peniko::GradientKind::Radial(r) = g.gradient.kind else {
            panic!("radial")
        };
        assert!(
            (r.end_radius - 20.0).abs() < 1e-4,
            "a quarter turn at 2× is still 2×: {}",
            r.end_radius
        );
        assert!(
            out.approximated.is_empty(),
            "and a rotation is exact, so nothing is approximated: {:?}",
            out.approximated
        );
    }

    /// A squashed radial gradient is exact: the circle is unmapped (radius 10) and the
    /// squash rides on the brush's transform.
    #[test]
    fn a_squashed_radial_gradient_is_exact_rather_than_drawn_round() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <radialGradient id="g" gradientUnits="userSpaceOnUse"
                                   gradientTransform="scale(1, 6)" cx="0" cy="0" r="10">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </radialGradient>
                 </defs>
                 <rect width="50" height="50" fill="url(#g)"/>
               </svg>"##,
        );
        assert!(
            out.approximated.is_empty(),
            "nothing is approximated any more: {:?}",
            out.approximated
        );
        let id = shapes(&doc, &out)[0];
        let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a gradient fill")
        };
        let peniko::GradientKind::Radial(r) = g.gradient.kind else {
            panic!("radial")
        };
        assert!(
            (r.end_radius - 10.0).abs() < 1e-4,
            "the circle is the file's own, unmapped: {}",
            r.end_radius
        );
        let [a, b, c, d, _, _] = g.transform.as_coeffs();
        assert!(
            (a - 1.0).abs() < 1e-9 && b.abs() < 1e-9 && c.abs() < 1e-9 && (d - 6.0).abs() < 1e-9,
            "and the squash is on the brush: {:?}",
            g.transform.as_coeffs()
        );
    }

    /// A 2% squash is carried on the brush transform and a similarity is baked.
    ///
    /// flip: threshold `1.000_001` back to `1.05` → fails at the first assertion; `1.0` does not bite the second.
    #[test]
    fn a_squash_under_the_old_deadband_is_carried_and_a_similarity_is_not() {
        let of = |xform: &str| {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                     <defs>
                       <radialGradient id="g" gradientUnits="userSpaceOnUse"
                                       gradientTransform="{xform}" cx="0" cy="0" r="10">
                         <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                       </radialGradient>
                     </defs>
                     <rect width="50" height="50" fill="url(#g)"/>
                   </svg>"##
            ));
            let id = shapes(&doc, &out)[0];
            let Some(Brush::Gradient(g)) = doc.get(id).unwrap().paint().fills[0].brush.literal()
            else {
                panic!("a gradient fill")
            };
            g.transform
        };
        assert_ne!(
            of("scale(1, 1.02)"),
            Affine::IDENTITY,
            "a squash too small to see is still a squash"
        );
        assert_eq!(
            of("rotate(37) scale(3)"),
            Affine::IDENTITY,
            "a similarity is baked, or every rotated gradient grows a field it does \
             not need and rewrites its document on the next save"
        );
    }

    /// `spreadMethod` becomes the gradient's `extend`.
    #[test]
    fn spread_method_becomes_the_gradients_extend() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g" spreadMethod="reflect">
                     <stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/>
                   </linearGradient>
                 </defs>
                 <rect width="50" height="20" fill="url(#g)"/>
               </svg>"##,
        );
        assert_eq!(first_linear(&doc, &out).0.extend, peniko::Extend::Reflect);
    }

    /// A paint's `url()` closes at its first paren: the first rect resolves despite a
    /// fallback, the second falls back, the third has a paren-free fallback.
    #[test]
    fn a_url_paint_reads_past_its_fallback_colour() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <linearGradient id="g"><stop offset="0" stop-color="red"/>
                     <stop offset="1" stop-color="blue"/></linearGradient>
                 </defs>
                 <rect width="50" height="20" style="fill: url(#g) rgb(0, 0, 0);"/>
                 <rect width="50" height="20" style="fill: url(#gone) rgb(0, 128, 0);"/>
                 <rect width="50" height="20" fill="url(#gone) #00ff00"/>
               </svg>"##,
        );
        let ids = shapes(&doc, &out);
        let brush = |i: usize| doc.get(ids[i]).unwrap().paint().fills[0].brush.clone();
        assert!(
            matches!(brush(0).literal(), Some(Brush::Gradient(_))),
            "the reference resolves despite the fallback beside it"
        );
        assert_eq!(
            brush(1),
            Brush::Solid(Color::from_rgb8(0, 128, 0)).into(),
            "and an unresolvable one falls back to the colour, parens and all"
        );
        assert_eq!(brush(2), Brush::Solid(Color::from_rgb8(0, 255, 0)).into());
    }

    /// An unequal `rx`/`ry` picks a rect, an ellipse or a path; the kind is asserted
    /// because a stadium and an ellipse share a bounding box.
    #[test]
    fn an_unequal_rx_and_ry_pick_the_shape_that_is_exact() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="15" height="130" rx="7.5" ry="65"/>
                 <rect width="40" height="130" rx="2.5" ry="65"/>
                 <rect width="40" height="130" rx="6" ry="6"/>
               </svg>"##,
        );
        let ids = shapes(&doc, &out);
        let kind = |i: usize| doc.get(ids[i]).unwrap().kind().clone();
        assert!(
            matches!(kind(0), NodeKind::Ellipse { size, .. } if size == Size::new(15.0, 130.0)),
            "both radii reach half their side: {:?}",
            kind(0)
        );
        assert!(
            matches!(kind(1), NodeKind::Path { .. }),
            "only one does, so nothing else is exact: {:?}",
            kind(1)
        );
        assert!(
            matches!(kind(2), NodeKind::Rect { .. }),
            "and an equal pair is still a rect: {:?}",
            kind(2)
        );
        assert_eq!(
            world_box(&doc, ids[1]),
            kurbo::Rect::new(0.0, 0.0, 40.0, 130.0)
        );
    }

    /// The first node's effect stack.
    fn stack_of(doc: &Document, out: &Import) -> Vec<crate::effect::Effect> {
        crate::item::values(doc.get(shapes(doc, out)[0]).unwrap().effects())
    }

    /// A lone `<feGaussianBlur>` is a `LayerBlur` (`stdDeviation="3"` is radius 6), in
    /// the attribute and both `style` spellings.
    #[test]
    fn a_lone_gaussian_blur_becomes_a_layer_blur_in_either_spelling() {
        for paint in [
            r#"filter="url(#f)""#,
            r#"style="filter:url(#f)""#,
            r#"style="fill:red;filter:url(#f);stroke:none""#,
        ] {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                     <defs><filter id="f"><feGaussianBlur stdDeviation="3"/></filter></defs>
                     <rect width="50" height="20" {paint}/>
                   </svg>"##
            ));
            let fx = stack_of(&doc, &out);
            assert!(
                matches!(
                    fx.as_slice(),
                    [crate::effect::Effect {
                        kind: EffectKind::LayerBlur { radius, .. },
                        visible: true,
                        vars: [None, None, None, None],
                    }] if (radius - 6.0).abs() < 1e-9
                ),
                "{paint} → {fx:?}"
            );
            assert!(out.skipped.is_empty(), "{paint} → {:?}", out.skipped);
        }
    }

    /// An absurd finite `stdDeviation` imports clamped to `effect::MAX_BLUR`.
    ///
    /// flip: `deviation_of` without its `min` → `apply` refuses with `BlurTooLarge` and this panics.
    #[test]
    fn an_absurd_deviation_imports_clamped_to_the_blur_cap() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f"><feGaussianBlur stdDeviation="1e30"/></filter></defs>
                 <rect width="50" height="20" filter="url(#f)"/>
               </svg>"##,
        );
        let fx = stack_of(&doc, &out);
        assert!(
            matches!(
                fx.as_slice(),
                [crate::effect::Effect { kind: EffectKind::LayerBlur { radius, .. }, .. }]
                    if *radius == crate::effect::MAX_BLUR
            ),
            "{fx:?}"
        );
    }

    /// `clip-path` is read as a property too; `clip-path: none` is not reported as a
    /// lost clip.
    #[test]
    fn a_clip_spelled_in_a_style_is_read_like_one_spelled_as_an_attribute() {
        let clipped = |paint: &str| {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                     <defs><clipPath id="c"><rect width="40" height="40"/></clipPath></defs>
                     <rect width="100" height="100" {paint}/>
                   </svg>"##
            ));
            let ids = shapes(&doc, &out);
            let masks = ids
                .iter()
                .filter(|id| doc.get(**id).unwrap().mask())
                .count();
            (masks, out.skipped.clone())
        };
        assert_eq!(clipped(r#"clip-path="url(#c)""#).0, 1, "the attribute");
        assert_eq!(clipped(r#"style="clip-path:url(#c)""#).0, 1, "the style");
        assert_eq!(
            clipped(r#"style="clip-path:none""#),
            (0, Vec::new()),
            "and `none` is not a clip that went missing"
        );
    }

    /// A blur on a `<g>` lands on the group, not its children.
    #[test]
    fn a_blur_on_a_group_lands_on_the_group() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f"><feGaussianBlur stdDeviation="2"/></filter></defs>
                 <g filter="url(#f)"><rect width="10" height="10"/><rect width="10" height="10"/></g>
               </svg>"##,
        );
        let group = doc.get(out.root).unwrap().children()[0];
        assert_eq!(doc.get(group).unwrap().effects().len(), 1, "on the group");
        for child in doc.get(group).unwrap().children() {
            assert!(
                doc.get(*child).unwrap().effects().is_empty(),
                "and not pushed down onto the children"
            );
        }
    }

    /// A filter this cannot hold is skipped whole and reported, never half read.
    ///
    /// flip: `effects_of`'s final `return None` to `i += 1` → fails at the first def's emptiness assertion.
    #[test]
    fn a_filter_this_cannot_hold_is_skipped_rather_than_half_read() {
        for def in [
            r#"<filter id="f"><feGaussianBlur stdDeviation="2"/><feOffset dx="3"/></filter>"#,
            r#"<filter id="f"><feColorMatrix in="SourceGraphic" type="matrix"
                 values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 1 0"/></filter>"#,
            r#"<filter id="f">
                 <feColorMatrix in="SourceGraphic" type="matrix"
                                values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a"/>
                 <feOffset in="a" dx="2" dy="2" result="o"/>
                 <feFlood flood-color="black" result="f"/>
                 <feComposite in="f" in2="o" operator="in" result="c"/>
                 <feTurbulence baseFrequency="0.1"/>
               </filter>"#,
            r#"<filter id="f"><feTurbulence baseFrequency="0.1"/></filter>"#,
            r#"<filter id="f"/>"#,
            r#"<filter id="f" primitiveUnits="objectBoundingBox"><feGaussianBlur stdDeviation="0.1"/></filter>"#,
            r#"<linearGradient id="f"><stop offset="0" stop-color="red"/></linearGradient>"#,
        ] {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                     <defs>{def}</defs>
                     <rect width="50" height="20" filter="url(#f)"/>
                   </svg>"##
            ));
            assert!(stack_of(&doc, &out).is_empty(), "{def}");
            assert_eq!(out.skipped, vec!["filter"], "{def}");
        }
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="50" height="20" filter="url(#gone)"/>
               </svg>"##,
        );
        assert!(stack_of(&doc, &out).is_empty());
        assert_eq!(out.skipped, vec!["filter"]);
    }

    /// A glow (a blur merged under the unblurred source) and the neon form (two
    /// blurs and the source) are skipped and reported, not read as a blurred
    /// layer.
    /// flip: the `feMerge` arm of `effects_of` accepting any merge → fails at the
    /// glow's emptiness assertion.
    #[test]
    fn a_glow_is_skipped_rather_than_read_as_a_blur() {
        for def in [
            r#"<filter id="f"><feGaussianBlur stdDeviation="2.5" result="b"/>
                 <feMerge><feMergeNode in="b"/><feMergeNode in="SourceGraphic"/></feMerge>
               </filter>"#,
            r#"<filter id="f"><feGaussianBlur stdDeviation="2" result="a"/>
                 <feGaussianBlur stdDeviation="6" result="b"/>
                 <feMerge><feMergeNode in="b"/><feMergeNode in="a"/>
                   <feMergeNode in="SourceGraphic"/></feMerge>
               </filter>"#,
        ] {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                     <defs>{def}</defs>
                     <rect width="50" height="20" filter="url(#f)"/>
                   </svg>"##
            ));
            assert!(stack_of(&doc, &out).is_empty(), "{def}");
            assert_eq!(out.skipped, vec!["filter"], "{def}");
        }
    }

    /// An unequal `stdDeviation` pair is averaged and reported; an equal pair is silent.
    #[test]
    fn an_uneven_gaussian_blur_is_averaged_and_reported() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f"><feGaussianBlur stdDeviation="2 6"/></filter></defs>
                 <rect width="50" height="20" filter="url(#f)"/>
               </svg>"##,
        );
        assert!(
            matches!(stack_of(&doc, &out)[0].kind, EffectKind::LayerBlur { radius, .. } if (radius - 8.0).abs() < 1e-9),
            "the mean of 2 and 6 is 4, and the radius is twice that"
        );
        assert_eq!(out.approximated, vec!["uneven feGaussianBlur (averaged)"]);

        let (_doc, even) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f"><feGaussianBlur stdDeviation="2 2"/></filter></defs>
                 <rect width="50" height="20" filter="url(#f)"/>
               </svg>"##,
        );
        assert!(even.approximated.is_empty(), "{:?}", even.approximated);
    }

    /// One `<filter>` around a `<rect>`, for the shadow tests below.
    fn filtered(def: &str) -> (Document, Import) {
        imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f">{def}</filter></defs>
                 <rect width="50" height="20" filter="url(#f)"/>
               </svg>"##
        ))
    }

    /// The export's sharpen (a blur, then `k2 = 1 + a`, `k3 = −a` over it) reads
    /// back as a `Sharpen`; other coefficients or wiring are no sharpen.
    /// flip: `effects_of` without its `sharpen_amount` arm → fails at "the export's pair".
    #[test]
    fn the_exports_sharpen_pair_reads_back_and_nothing_else_does() {
        let pair = |k2: &str, k3: &str, in2: &str| {
            filtered(&format!(
                r#"<feGaussianBlur in="SourceGraphic" stdDeviation="2" result="fx0b"/>
                   <feComposite in="SourceGraphic" in2="{in2}" operator="arithmetic" k1="0" k2="{k2}" k3="{k3}" k4="0" result="fx0"/>"#
            ))
        };
        let (doc, out) = pair("1.6", "-0.6", "fx0b");
        let fx = stack_of(&doc, &out);
        let radius = 2.0 / crate::effect::BLUR_DEVIATION;
        assert!(
            matches!(
                fx.as_slice(),
                [crate::effect::Effect { kind: EffectKind::Sharpen { amount, radius: r }, .. }]
                    if (amount - 0.6).abs() < 1e-12 && (r - radius).abs() < 1e-12
            ),
            "the export's pair: {fx:?}"
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        for (k2, k3, in2, why) in [
            ("1.5", "-0.4", "fx0b", "coefficients not summing to one"),
            ("0", "1", "fx0b", "a negative amount"),
            ("4", "-3", "fx0b", "past the largest amount"),
            (
                "1.6",
                "-0.6",
                "SourceGraphic",
                "a composite not over the blur",
            ),
        ] {
            let (doc, out) = pair(k2, k3, in2);
            assert!(
                !stack_of(&doc, &out)
                    .iter()
                    .any(|e| matches!(e.kind, EffectKind::Sharpen { .. })),
                "{why}"
            );
        }
    }

    /// The stack's `n`th shadow, drop or inner, with which it is.
    fn shadow(fx: &[crate::effect::Effect], n: usize) -> (crate::effect::Shadow, bool) {
        match &fx[n].kind {
            EffectKind::DropShadow(s) => (s.clone(), false),
            EffectKind::InnerShadow(s) => (s.clone(), true),
            other => panic!("a shadow, not {other:?}"),
        }
    }

    /// A shadow chain (silhouette, offset, blur, flood cut back) is a `DropShadow`;
    /// the alpha comes from `flood-opacity`, not the `feFlood`.
    ///
    /// flip: `with_alpha` dropped in `flood_color` → fails at the alpha assertion (and the `feDropShadow`, `style` and round-trip tests).
    #[test]
    fn a_shadow_chain_becomes_a_drop_shadow_with_its_offset_blur_and_colour() {
        let (doc, out) = filtered(
            r#"<feColorMatrix in="SourceGraphic" type="matrix"
                              values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a"/>
               <feOffset in="a" dx="4" dy="6" result="o"/>
               <feGaussianBlur in="o" stdDeviation="4" result="b"/>
               <feFlood flood-color="rebeccapurple" flood-opacity="0.5" result="fl"/>
               <feComposite in="fl" in2="b" operator="in" result="c"/>
               <feMerge><feMergeNode in="c"/><feMergeNode in="SourceGraphic"/></feMerge>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let fx = stack_of(&doc, &out);
        assert_eq!(fx.len(), 1, "{fx:?}");
        let (s, inner) = shadow(&fx, 0);
        assert!(
            !inner,
            "the silhouette was not inverted, so it casts outward"
        );
        assert_eq!(s.offset, kurbo::Vec2::new(4.0, 6.0));
        assert!(
            (s.blur - 8.0).abs() < 1e-9,
            "deviation 4 is a radius of 8: {}",
            s.blur
        );
        assert_eq!(s.spread, 0.0, "no feMorphology means no spread");
        assert!(
            (s.color.components[3] - 0.5).abs() < 1e-6,
            "and `flood-opacity` is the alpha, not the `feFlood`'s own: {:?}",
            s.color
        );
    }

    /// An inverted silhouette is an inner shadow and the dilation's sign flips with it.
    ///
    /// flip: `if dilate != inner` to `if dilate` → fails at the `true dilate` case (`3.0` against `-3.0`).
    #[test]
    fn an_inverted_silhouette_is_an_inner_shadow_and_the_spread_keeps_its_sign() {
        let chain = |invert: bool, op: &str| {
            let inversion = if invert {
                r#"<feComponentTransfer in="a" result="t">
                     <feFuncA type="table" tableValues="1 0"/>
                   </feComponentTransfer>"#
            } else {
                ""
            };
            let src = if invert { "t" } else { "a" };
            let confine = if invert {
                r#"<feComposite in="c" in2="a" operator="in" result="k"/>"#
            } else {
                ""
            };
            filtered(&format!(
                r#"<feColorMatrix in="SourceGraphic" type="matrix"
                                  values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a"/>
                   {inversion}
                   <feMorphology in="{src}" operator="{op}" radius="3" result="m"/>
                   <feOffset in="m" dx="1" dy="1" result="o"/>
                   <feFlood flood-color="black" flood-opacity="1" result="fl"/>
                   <feComposite in="fl" in2="o" operator="in" result="c"/>
                   {confine}"#
            ))
        };
        for (invert, op, want) in [
            (false, "dilate", 3.0),
            (false, "erode", -3.0),
            (true, "dilate", -3.0),
            (true, "erode", 3.0),
        ] {
            let (doc, out) = chain(invert, op);
            assert!(out.skipped.is_empty(), "{invert} {op} → {:?}", out.skipped);
            let fx = stack_of(&doc, &out);
            let (s, inner) = shadow(&fx, 0);
            assert_eq!(inner, invert, "{invert} {op}: which shadow it is");
            assert_eq!(s.spread, want, "{invert} {op}: the spread's sign");
        }
    }

    /// `<feDropShadow>` is one primitive, with the spec's defaults for omitted attributes.
    #[test]
    fn a_lone_fe_drop_shadow_is_one_primitive_saying_the_whole_thing() {
        let (doc, out) = filtered(
            r#"<feDropShadow dx="3" dy="5" stdDeviation="2"
                             flood-color="red" flood-opacity="0.25"/>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let (s, inner) = shadow(&stack_of(&doc, &out), 0);
        assert!(!inner);
        assert_eq!(s.offset, kurbo::Vec2::new(3.0, 5.0));
        assert!((s.blur - 4.0).abs() < 1e-9, "{}", s.blur);
        assert_eq!(s.spread, 0.0);
        assert_eq!(s.color.components[0], 1.0, "red: {:?}", s.color);
        assert!((s.color.components[3] - 0.25).abs() < 1e-6, "{:?}", s.color);

        let (doc, out) = filtered(r#"<feDropShadow/>"#);
        let (s, _) = shadow(&stack_of(&doc, &out), 0);
        assert_eq!(
            s.offset,
            kurbo::Vec2::new(2.0, 2.0),
            "the spec's defaults, not zero"
        );
        assert!((s.blur - 4.0).abs() < 1e-9, "{}", s.blur);
        assert_eq!(s.color, Color::BLACK);
    }

    /// A shadow drawn under a `viewBox` scale keeps the size it is drawn at once
    /// the scale is baked: its offset, blur and spread are multiplied too.
    ///
    /// flip: `scale_scalars` leaving effects alone → fails at "the offset".
    #[test]
    fn a_shadow_under_a_baked_scale_is_scaled_with_it() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="25" height="25" viewBox="0 0 100 100">
                 <defs><filter id="f"><feDropShadow dx="8" dy="12" stdDeviation="4"/></filter></defs>
                 <rect width="50" height="20" filter="url(#f)"/>
               </svg>"##,
        );
        let (s, _) = shadow(&stack_of(&doc, &out), 0);
        assert_eq!(s.offset, kurbo::Vec2::new(2.0, 3.0), "the offset");
        assert!((s.blur - 2.0).abs() < 1e-9, "the blur: {}", s.blur);
    }

    /// A `stdDeviation` of zero is a hard-edged shadow or a disabled blur (nothing
    /// skipped), and a negative one is still refused.
    ///
    /// flip: `>= 0.0` back to `> 0.0` in `deviation_of` → fails at the first `skipped.is_empty()`.
    #[test]
    fn a_zero_deviation_is_a_hard_edge_rather_than_an_unreadable_filter() {
        let (doc, out) = filtered(r#"<feDropShadow dx="1" dy="1" stdDeviation="0"/>"#);
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let fx = stack_of(&doc, &out);
        assert_eq!(fx.len(), 1, "a hard-edged shadow is a shadow");
        let (s, inner) = shadow(&fx, 0);
        assert!(!inner);
        assert_eq!(s.offset, kurbo::Vec2::new(1.0, 1.0));
        assert_eq!(s.blur, 0.0, "and its blur is the zero the file stated");

        let (doc, out) = filtered(r#"<feDropShadow dx="1" dy="1" stdDeviation="2"/>"#);
        assert_eq!(shadow(&stack_of(&doc, &out), 0).0.blur, 4.0);

        let (doc, out) = filtered(r#"<feGaussianBlur stdDeviation="0"/>"#);
        assert!(
            out.skipped.is_empty(),
            "a disabled primitive is not a skipped filter: {:?}",
            out.skipped
        );
        assert!(stack_of(&doc, &out).is_empty(), "and it adds nothing");
        let (doc, out) = filtered(r#"<feGaussianBlur stdDeviation="2"/>"#);
        assert_eq!(stack_of(&doc, &out).len(), 1);

        let (_, out) = filtered(r#"<feGaussianBlur stdDeviation="-2"/>"#);
        assert_eq!(out.skipped, vec!["filter".to_string()]);
    }

    /// A chain that neither moves nor softens is a recolour and is refused, even with
    /// both primitives present.
    ///
    /// flip: the guard back to `!seen_offset && !seen_blur` → fails at "a chain that neither moves nor softens is not a shadow".
    #[test]
    fn a_chain_that_neither_moves_nor_softens_is_still_refused() {
        let chain = |dx: &str, dev: &str| {
            filtered(&format!(
                r#"<feColorMatrix in="SourceGraphic" type="matrix"
                                  values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a"/>
                   <feOffset in="a" dx="{dx}" dy="0" result="o"/>
                   <feGaussianBlur in="o" stdDeviation="{dev}" result="b"/>
                   <feFlood flood-color="black" result="fl"/>
                   <feComposite in="fl" in2="b" operator="in" result="c"/>"#
            ))
        };
        let (doc, out) = chain("0", "0");
        assert!(
            stack_of(&doc, &out).is_empty(),
            "a chain that neither moves nor softens is not a shadow"
        );
        assert_eq!(
            out.skipped,
            vec!["filter".to_string()],
            "and refusing it is a loss worth reporting"
        );

        let (doc, out) = chain("4", "0");
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let (s, inner) = shadow(&stack_of(&doc, &out), 0);
        assert!(!inner);
        assert_eq!(s.offset, kurbo::Vec2::new(4.0, 0.0));
        assert_eq!(s.blur, 0.0, "hard-edged, read out of a hand-written chain");

        let (doc, out) = chain("0", "2");
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let (s, _) = shadow(&stack_of(&doc, &out), 0);
        assert_eq!(s.offset, kurbo::Vec2::ZERO);
        assert_eq!(s.blur, 4.0);
    }

    /// `flood-color="currentColor"` resolves against the referencing element's `color`.
    ///
    /// flip: the `Some("currentColor")` arm removed → fails at the `skipped` assertion with `["filter"]`.
    #[test]
    fn a_current_color_flood_resolves_against_the_referencing_elements_color() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><filter id="f">
                   <feDropShadow dx="1" dy="1" stdDeviation="2" flood-color="currentColor"/>
                 </filter></defs>
                 <rect width="50" height="20" color="#00ff00" filter="url(#f)"/>
               </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let fx = stack_of(&doc, &out);
        assert_eq!(fx.len(), 1, "a currentColor flood is readable");
        let (s, _) = shadow(&fx, 0);
        assert_eq!(
            s.color.components[..3],
            [0.0, 1.0, 0.0],
            "the element's own colour, not black: {:?}",
            s.color
        );
    }

    /// The hand-written idiom blurs before it offsets (`SourceAlpha` marks the chain)
    /// and reads the same as offset-first.
    ///
    /// flip: requiring the offset first (`&& seen_offset` on the blur arm) → fails at `out.skipped`.
    #[test]
    fn the_hand_written_idiom_blurs_before_it_offsets_and_reads_the_same() {
        let (doc, out) = filtered(
            r#"<feGaussianBlur in="SourceAlpha" stdDeviation="3" result="b"/>
               <feOffset in="b" dx="2" dy="2" result="o"/>
               <feFlood flood-color="black" flood-opacity="0.4" result="fl"/>
               <feComposite in="fl" in2="o" operator="in" result="c"/>
               <feMerge><feMergeNode in="c"/><feMergeNode in="SourceGraphic"/></feMerge>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let (s, inner) = shadow(&stack_of(&doc, &out), 0);
        assert!(!inner);
        assert_eq!(s.offset, kurbo::Vec2::new(2.0, 2.0));
        assert!((s.blur - 6.0).abs() < 1e-9, "{}", s.blur);
    }

    /// A bare `<feOffset/>` (the writer's "unchanged") is an empty stack, not a skip.
    #[test]
    fn a_filter_that_resolves_to_unchanged_is_an_empty_stack_rather_than_a_skip() {
        let (doc, out) = filtered(r#"<feOffset/>"#);
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        assert!(
            stack_of(&doc, &out).is_empty(),
            "{:?}",
            stack_of(&doc, &out)
        );
    }

    /// Document order is stack order, not the trailing `feMerge`'s.
    #[test]
    fn a_stack_of_several_effects_comes_back_in_the_order_it_was_written() {
        let (doc, out) = filtered(
            r#"<feGaussianBlur in="SourceGraphic" stdDeviation="1" result="g"/>
               <feColorMatrix in="g" type="matrix"
                              values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a0"/>
               <feComponentTransfer in="a0" result="t0">
                 <feFuncA type="table" tableValues="1 0"/>
               </feComponentTransfer>
               <feOffset in="t0" dx="1" dy="1" result="o0"/>
               <feFlood flood-color="black" result="f0"/>
               <feComposite in="f0" in2="o0" operator="in" result="c0"/>
               <feComposite in="c0" in2="a0" operator="in" result="k0"/>
               <feColorMatrix in="g" type="matrix"
                              values="0 0 0 0 0  0 0 0 0 0  0 0 0 0 0  0 0 0 1 0" result="a1"/>
               <feOffset in="a1" dx="9" dy="9" result="o1"/>
               <feFlood flood-color="black" result="f1"/>
               <feComposite in="f1" in2="o1" operator="in" result="c1"/>
               <feMerge>
                 <feMergeNode in="c1"/><feMergeNode in="g"/><feMergeNode in="k0"/>
               </feMerge>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let fx = stack_of(&doc, &out);
        assert_eq!(fx.len(), 3, "{fx:?}");
        assert!(
            matches!(fx[0].kind, EffectKind::LayerBlur { .. }),
            "stage one first: {:?}",
            fx[0].kind
        );
        assert!(shadow(&fx, 1).1, "then the inner shadow, as written");
        assert!(!shadow(&fx, 2).1, "then the drop shadow, as written");
        assert_eq!(shadow(&fx, 2).0.offset, kurbo::Vec2::new(9.0, 9.0));
    }

    /// A flood's colour and opacity are read through `style=""` too.
    #[test]
    fn a_floods_colour_is_read_through_style_like_every_other_presentation_attribute() {
        let (doc, out) = filtered(
            r#"<feDropShadow dx="1" dy="1" stdDeviation="1"
                             style="flood-color:red;flood-opacity:0.3"/>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let (s, _) = shadow(&stack_of(&doc, &out), 0);
        assert_eq!(s.color.components[0], 1.0, "{:?}", s.color);
        assert!((s.color.components[3] - 0.3).abs() < 1e-6, "{:?}", s.color);
    }

    /// `display="none"` becomes a hidden layer rather than nothing.
    #[test]
    fn a_hidden_element_arrives_hidden_rather_than_missing() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <rect width="10" height="10" display="none"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        assert!(!doc.get(id).unwrap().visible());
        assert_eq!(out.shapes, 1);
    }

    /// `visibility` inherits and a child's `visible` shows it again, so a hidden
    /// group hides only the shapes that do not; `display="none"` on a group still
    /// hides it whole.
    /// flip: `chrome` given `style.hidden` for a `<g>` → fails at "the group
    /// itself is not hidden".
    #[test]
    fn a_visible_child_of_a_hidden_group_is_drawn() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <g visibility="hidden"><rect width="10" height="10"/><rect x="20" width="10" height="10" visibility="visible"/></g>
                 <g display="none"><rect width="10" height="10"/></g>
               </svg>"#,
        );
        let ids = shapes(&doc, &out);
        let visible = |i: usize| doc.get(ids[i]).unwrap().visible();
        assert_eq!(ids.len(), 5, "the fixture: two groups, three rects");
        assert!(visible(0), "the group itself is not hidden");
        assert!(!visible(1), "the first rect inherits hidden");
        assert!(visible(2), "the second is shown again");
        assert!(!visible(3), "the control: `display` hides the group");
    }

    /// A nested `<svg>` sits at its `x`/`y` and fits its `viewBox` into its
    /// size, and its unheld clip is reported.
    /// flip: the nested arm reading only `transform` → fails at the box.
    #[test]
    fn a_nested_svg_places_and_fits_its_viewport() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
                 <svg x="50" y="50" width="20" height="20" viewBox="0 0 10 10"><rect width="10" height="10"/></svg>
               </svg>"#,
        );
        let rect = *shapes(&doc, &out).last().unwrap();
        let b = world_box(&doc, rect);
        assert!(
            (b.x0 - 50.0).abs() < 1e-6
                && (b.y0 - 50.0).abs() < 1e-6
                && (b.x1 - 70.0).abs() < 1e-6
                && (b.y1 - 70.0).abs() < 1e-6,
            "{b:?}"
        );
        assert!(
            out.approximated
                .iter()
                .any(|a| a == "nested svg (not clipped)"),
            "{:?}",
            out.approximated
        );
    }

    /// Type the scale bake pushes below the model's smallest size is reported as
    /// clamped; type the bake keeps in range is not.
    /// flip: `clamped` never set in `scale_baked` → fails at the icon's report.
    #[test]
    fn type_the_bake_pushes_out_of_range_is_reported() {
        let clamped = |size: &str| {
            let (_, out) = imported(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 1000 1000">
                     <text x="0" y="900" font-size="{size}">A</text>
                   </svg>"#
            ));
            out.approximated
                .iter()
                .any(|a| a == "type outside 1–1000 px (clamped)")
        };
        assert!(clamped("30"), "0.72 px is clamped to 1");
        assert!(!clamped("300"), "the control: 7.2 px is in range");
    }

    /// Bad XML and a non-`<svg>` root are the only refusals.
    #[test]
    fn only_bad_xml_and_a_non_svg_root_are_refused() {
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        assert_eq!(
            import("<svg><rect", &mut ids, root, 0, None).unwrap_err(),
            SvgError::NotXml
        );
        assert_eq!(
            import("<html><body/></html>", &mut ids, root, 0, None).unwrap_err(),
            SvgError::NotSvg
        );
        assert!(
            import(
                r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#,
                &mut ids,
                root,
                0,
                None
            )
            .is_ok()
        );
    }

    /// `looks_like_svg` refuses ordinary text and admits markup behind an XML declaration.
    #[test]
    fn the_clipboard_gate_admits_declarations_and_refuses_prose() {
        assert!(looks_like_svg(r#"<svg viewBox="0 0 1 1"/>"#));
        assert!(looks_like_svg(
            "<?xml version=\"1.0\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\"/>"
        ));
        assert!(looks_like_svg("   \n <svg/>"));
        assert!(!looks_like_svg("an <svg> in a sentence"));
        assert!(!looks_like_svg("<html><svg/></html>"));
        assert!(!looks_like_svg(""));
    }

    /// A doctype or generator comment before the root element still passes the gate.
    ///
    /// flip: dropping the `<!--` strip loop in `looks_like_svg` → fails at the second assertion.
    #[test]
    fn a_doctype_or_a_generator_comment_is_still_a_drawing() {
        assert!(looks_like_svg(
            r#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd">
<svg/>"#
        ));
        assert!(looks_like_svg(
            "<!-- Generator: Adobe Illustrator -->\n<svg/>"
        ));
        assert!(looks_like_svg(
            "<?xml version=\"1.0\"?>\n<!-- Generator -->\n<!-- and a licence -->\n<svg/>"
        ));
        assert!(!looks_like_svg("<!--<svg/> and never closed"));
        assert!(!looks_like_svg("<!-- <svg/> -->"));
    }

    /// A `<polygon>` imports as a `Path`: `NodeKind::Polygon` is a regular n-gon, and an arbitrary point list is not.
    #[test]
    fn a_point_list_is_a_path_and_not_a_regular_polygon() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <polygon points="0,0 10,0 3,7"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        assert!(matches!(doc.get(id).unwrap().kind(), NodeKind::Path { .. }));
        assert_eq!(world_box(&doc, id), kurbo::Rect::new(0.0, 0.0, 10.0, 7.0));
    }

    /// The root `<svg>`'s own `fill="none"` is inherited by children that state no paint.
    #[test]
    fn the_root_element_is_styled_too() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg" fill="none">
                 <rect width="10" height="10" stroke="black"/>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        assert!(
            doc.get(id).unwrap().paint().fills.is_empty(),
            "the root's fill=\"none\" inherits; SVG's initial black must not win"
        );
        assert_eq!(doc.get(id).unwrap().paint().strokes.len(), 1);
    }

    /// A skipped `filter` attribute is reported like a skipped element, and its shape still arrives.
    #[test]
    fn a_skipped_attribute_is_reported_like_a_skipped_element() {
        let (_doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <g filter="url(#f)"><rect width="10" height="10"/></g>
                </svg>"##,
        );
        assert_eq!(out.skipped, vec!["filter"]);
        assert_eq!(out.shapes, 1, "and the shape under it still arrived");
    }

    /// A `clip-path` becomes a wrapper group holding `[mask, content]`; a mask clips the siblings above it.
    #[test]
    fn a_clip_path_becomes_a_mask_node_beneath_its_content() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect width="100" height="100" clip-path="url(#c)"/>
                  <defs><clipPath id="c"><rect width="40" height="40"/></clipPath></defs>
                </svg>"##,
        );
        assert!(
            out.skipped.is_empty(),
            "read, not skipped: {:?}",
            out.skipped
        );
        let kids = doc.get(out.root).unwrap().children().to_vec();
        assert_eq!(kids.len(), 1, "one wrapper");
        let wrapper = kids[0];
        let inside = doc.get(wrapper).unwrap().children().to_vec();
        assert_eq!(inside.len(), 2, "the clip and the thing it clips");

        let clip = doc.get(inside[0]).unwrap();
        assert!(clip.mask(), "the *first* child is the mask");
        assert_eq!(clip.mask_mode(), MaskMode::Shape, "a clip is hard-edged");
        assert_eq!(clip.name(), "Clip");
        assert!(
            !doc.get(inside[1]).unwrap().mask(),
            "and the content above it is not"
        );
        assert_eq!(
            world_box(&doc, inside[0]),
            kurbo::Rect::new(0.0, 0.0, 40.0, 40.0)
        );
    }

    /// A duplicate `<clipPath>` id resolves to the first definition (the same map serves `<mask>`).
    ///
    /// flip: `Gradients::collect`'s `clips.entry(id).or_insert(el)` → `clips.insert(id, el)` → fails at the box assertion.
    #[test]
    fn a_duplicate_clip_path_id_resolves_to_the_first_definition() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect width="100" height="100" clip-path="url(#c)"/>
                  <defs>
                    <clipPath id="c"><rect width="40" height="40"/></clipPath>
                    <clipPath id="c"><rect width="90" height="90"/></clipPath>
                  </defs>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let wrapper = doc.get(out.root).unwrap().children()[0];
        let inside = doc.get(wrapper).unwrap().children().to_vec();
        assert!(
            doc.get(inside[0]).unwrap().mask(),
            "the first child is the mask"
        );
        assert_eq!(
            world_box(&doc, inside[0]),
            kurbo::Rect::new(0.0, 0.0, 40.0, 40.0),
            "the second <clipPath id=\"c\"> won"
        );
    }

    /// The clip moves with the element it clips, whether wrapped (a shape) or hoisted (a container).
    ///
    /// flip: moving the transform from the clip to the wrapper → fails at the content assertion (it is applied twice).
    #[test]
    fn the_clip_carries_the_referencing_elements_transform() {
        let clip_and_content = |markup: &str| {
            let (doc, out) = imported(markup);
            let holder = doc.get(out.root).unwrap().children()[0];
            let inside = doc.get(holder).unwrap().children().to_vec();
            (
                world_box(&doc, inside[0]),
                world_box(&doc, inside[1]),
                doc.get(inside[0]).unwrap().mask(),
            )
        };
        let hoisted = clip_and_content(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <g transform="translate(50,0)" clip-path="url(#c)">
                    <rect width="100" height="100"/>
                  </g>
                  <defs><clipPath id="c"><rect width="40" height="40"/></clipPath></defs>
                </svg>"##,
        );
        let wrapped = clip_and_content(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect transform="translate(50,0)" width="100" height="100" clip-path="url(#c)"/>
                  <defs><clipPath id="c"><rect width="40" height="40"/></clipPath></defs>
                </svg>"##,
        );
        for (what, (clip, content, is_mask)) in [("hoisted", hoisted), ("wrapped", wrapped)] {
            assert!(is_mask, "{what}: the first child is the mask");
            assert_eq!(
                clip,
                kurbo::Rect::new(50.0, 0.0, 90.0, 40.0),
                "{what}: the clip moved with what it clips"
            );
            assert_eq!(
                content,
                kurbo::Rect::new(50.0, 0.0, 150.0, 100.0),
                "{what}: and so did the content, which is the point of them agreeing"
            );
        }
    }

    /// A clipped container clips itself; only a clipped shape gets a wrapper.
    #[test]
    fn a_clipped_container_clips_itself_rather_than_gaining_a_wrapper() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <g clip-path="url(#c)">
                    <rect width="100" height="100"/>
                    <rect width="10" height="10"/>
                  </g>
                  <defs><clipPath id="c"><rect width="40" height="40"/></clipPath></defs>
                </svg>"##,
        );
        let kids = doc.get(out.root).unwrap().children().to_vec();
        assert_eq!(kids.len(), 1, "the group, and no wrapper over it");
        let inside = doc.get(kids[0]).unwrap().children().to_vec();
        assert_eq!(inside.len(), 3, "the clip and the group's own two shapes");
        assert!(doc.get(inside[0]).unwrap().mask(), "the clip is first");
        assert!(
            !doc.get(inside[1]).unwrap().mask() && !doc.get(inside[2]).unwrap().mask(),
            "and both shapes are above it, so both are clipped"
        );
        assert_eq!(
            doc.get(inside[0]).unwrap().transform(),
            Affine::IDENTITY,
            "and it carries no transform, being in the group's space already"
        );
    }

    /// A `<switch>` draws its first child whose conditions pass: Illustrator's
    /// artwork after its private-data branch, and the first of several
    /// languages, said as approximated.
    /// flip: `node_ignoring` without its `switch` arm → fails at "the artwork".
    #[test]
    fn a_switch_draws_its_first_passing_branch() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <switch>
                    <foreignObject requiredExtensions="http://ns.adobe.com/AdobeIllustrator/10.0/" x="0" y="0" width="1" height="1"/>
                    <g><rect width="30" height="20"/><rect width="5" height="5"/></g>
                  </switch>
                </svg>"##,
        );
        // The switch's group, the artwork's group and its two rects.
        assert_eq!(shapes(&doc, &out).len(), 4, "the artwork");
        assert!(out.approximated.is_empty(), "{:?}", out.approximated);

        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <switch>
                    <rect systemLanguage="de" width="10" height="10"/>
                    <rect systemLanguage="en" width="20" height="20"/>
                  </switch>
                </svg>"##,
        );
        let drawn = shapes(&doc, &out);
        assert_eq!(drawn.len(), 2, "the switch's group and one branch");
        assert_eq!(world_box(&doc, drawn[1]).width(), 10.0, "the first");
        assert_eq!(out.approximated, vec!["switch (first branch only)"]);
    }

    /// A container with a clip and a filter takes a wrapper: SVG filters before
    /// it clips, so the blur stays on the group inside the clipped wrapper.
    /// flip: `masked` hoisting a filtered container → fails at "the wrapper
    /// carries no effect".
    #[test]
    fn a_filtered_container_is_clipped_from_outside() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <defs><clipPath id="c"><rect width="50" height="50"/></clipPath>
                        <filter id="f"><feGaussianBlur stdDeviation="8"/></filter></defs>
                  <g clip-path="url(#c)" filter="url(#f)"><rect width="50" height="50" fill="red"/></g>
                </svg>"##,
        );
        let wrapper = doc.get(out.root).unwrap().children()[0];
        let w = doc.get(wrapper).unwrap();
        assert!(w.effects().is_empty(), "the wrapper carries no effect");
        let inside = w.children().to_vec();
        assert_eq!(inside.len(), 2, "the clip and the group");
        assert!(doc.get(inside[0]).unwrap().mask(), "the clip is first");
        assert!(
            !doc.get(inside[1]).unwrap().effects().is_empty(),
            "the group inside keeps its blur"
        );
    }

    /// An element with both a clip and a mask nests them (wrapper plus hoist).
    ///
    /// flip: dropping the "other attribute still pending" half of the hoist test → fails at the first count.
    #[test]
    fn both_a_clip_and_a_mask_nest_rather_than_sharing_a_parent() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <g clip-path="url(#c)" mask="url(#m)">
                    <rect width="100" height="100"/>
                  </g>
                  <defs>
                    <clipPath id="c"><rect width="40" height="40"/></clipPath>
                    <mask id="m"><rect width="20" height="20" fill="white"/></mask>
                  </defs>
                </svg>"##,
        );
        let wrapper = doc.get(out.root).unwrap().children()[0];
        let outer = doc.get(wrapper).unwrap().children().to_vec();
        assert_eq!(outer.len(), 2, "the clip and the group it clips");
        assert!(doc.get(outer[0]).unwrap().mask());
        assert_eq!(doc.get(outer[0]).unwrap().mask_mode(), MaskMode::Shape);

        let inner = doc.get(outer[1]).unwrap().children().to_vec();
        assert_eq!(inner.len(), 2, "the mask and the rect, one level down");
        assert!(doc.get(inner[0]).unwrap().mask());
        assert_eq!(
            doc.get(inner[0]).unwrap().mask_mode(),
            MaskMode::Luminance,
            "the second one hoisted into the group rather than joining the first"
        );
    }

    /// A `<mask>` imports as the luminance mask it is, unreported, and as an alpha
    /// mask under `mask-type: alpha`, as an attribute or in `style`.
    ///
    /// flip: `masked` ignoring `mask-type` → fails at "alpha by its mask-type".
    #[test]
    fn a_mask_reads_its_mask_type() {
        let mode_of = |mask: &str| {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect width="100" height="100" mask="url(#m)"/>
                  <defs>{mask}<rect width="40" height="40" fill="#808080"/></mask></defs>
                </svg>"##
            ));
            assert!(out.approximated.is_empty(), "{:?}", out.approximated);
            let wrapper = doc.get(out.root).unwrap().children()[0];
            let clip = doc.get(wrapper).unwrap().children()[0];
            assert!(doc.get(clip).unwrap().mask());
            doc.get(clip).unwrap().mask_mode()
        };
        assert_eq!(mode_of(r#"<mask id="m">"#), MaskMode::Luminance);
        assert_eq!(
            mode_of(r#"<mask id="m" mask-type="alpha">"#),
            MaskMode::Alpha,
            "alpha by its mask-type"
        );
        assert_eq!(
            mode_of(r#"<mask id="m" style="mask-type:alpha">"#),
            MaskMode::Alpha
        );
    }

    /// A clip reference that resolves to nothing draws unclipped and is reported (SVG would render nothing).
    #[test]
    fn an_unresolvable_clip_reference_still_draws_and_is_reported() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect width="100" height="100" clip-path="url(#missing)"/>
                </svg>"##,
        );
        assert_eq!(out.skipped, vec!["clip-path"]);
        assert_eq!(out.shapes, 1);
        assert!(
            !doc.get(doc.get(out.root).unwrap().children()[0])
                .unwrap()
                .mask(),
            "no wrapper, no mask — just the rect"
        );
    }

    /// Inside a `<clipPath>` the fill rule comes from `clip-rule`, not `fill-rule`.
    #[test]
    fn a_clip_reads_clip_rule_and_not_fill_rule() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <rect width="100" height="100" clip-path="url(#c)"/>
                  <defs><clipPath id="c">
                    <path clip-rule="evenodd" fill-rule="nonzero"
                          d="M0 0h100v100h-100z M30 30h40v40h-40z"/>
                  </clipPath></defs>
                </svg>"##,
        );
        let wrapper = doc.get(out.root).unwrap().children()[0];
        let clip_group = doc.get(wrapper).unwrap().children()[0];
        let shape = doc.get(clip_group).unwrap().children()[0];
        assert_eq!(
            doc.get(shape).unwrap().fill_rule(),
            FillRule::EvenOdd,
            "clip-rule wins inside a clip; fill-rule is noise there"
        );
    }

    /// A Figma-style export in miniature (root `fill="none"`, outer clipped `<g>`, compound icon, stroked line) imports with empty `skipped` and `approximated`.
    #[test]
    fn a_real_export_arrives_whole() {
        let (doc, out) = imported(
            r##"<svg width="120" height="80" viewBox="0 0 120 80" fill="none" xmlns="http://www.w3.org/2000/svg">
                  <g clip-path="url(#clip0_1_2)">
                    <rect width="120" height="80" rx="8" fill="#F4F4F5"/>
                    <path fill-rule="evenodd" clip-rule="evenodd"
                          d="M75 25H105V55H75V25ZM82 32H98V48H82V32Z" fill="#18181B"/>
                    <line x1="20" y1="70" x2="100" y2="70" stroke="#A1A1AA" stroke-width="2"/>
                  </g>
                  <defs>
                    <clipPath id="clip0_1_2"><rect width="120" height="80" rx="8" fill="white"/></clipPath>
                  </defs>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "nothing skipped: {:?}", out.skipped);
        assert!(
            out.approximated.is_empty(),
            "and nothing approximated: {:?}",
            out.approximated
        );
        assert_eq!(out.size, Some(Size::new(120.0, 80.0)));
        assert_eq!(out.shapes, 4, "three shapes and the clip's own rect");

        let g = doc.get(out.root).unwrap().children()[0];
        let inside = doc.get(g).unwrap().children().to_vec();
        assert_eq!(inside.len(), 4);
        assert!(doc.get(inside[0]).unwrap().mask());
        assert_eq!(
            doc.get(inside[2]).unwrap().fill_rule(),
            FillRule::EvenOdd,
            "the compound icon keeps its holes"
        );
        assert_eq!(
            doc.get(inside[3]).unwrap().paint().strokes.len(),
            1,
            "and the line is stroked, not filled — the root's fill=\"none\" inherited"
        );
        assert!(doc.get(inside[3]).unwrap().paint().fills.is_empty());
    }

    /// `<use>` is a deep copy placed by `x`/`y`; the definition in `<defs>` is not drawn where it stands.
    #[test]
    fn a_use_copies_the_element_it_references_to_its_own_place() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <defs><rect id="tick" width="10" height="10"/></defs>
                  <use href="#tick" x="0" y="0"/>
                  <use href="#tick" x="50" y="20"/>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        assert_eq!(out.shapes, 2, "two copies, and the original is not drawn");
        let kids = doc.get(out.root).unwrap().children().to_vec();
        assert_eq!(kids.len(), 2, "one group per instance");
        let copy = |i: usize| {
            let inner = doc.get(kids[i]).unwrap().children()[0];
            world_box(&doc, inner)
        };
        assert_eq!(copy(0), kurbo::Rect::new(0.0, 0.0, 10.0, 10.0));
        assert_eq!(
            copy(1),
            kurbo::Rect::new(50.0, 20.0, 60.0, 30.0),
            "the second instance is placed by its own x and y"
        );
    }

    /// A `<symbol>` contributes its contents flat (no extra level per instance) and is never drawn in place.
    #[test]
    fn a_symbol_is_instantiated_rather_than_drawn() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <symbol id="s"><rect width="10" height="10"/><rect width="4" height="4"/></symbol>
                  <use href="#s" x="30"/>
                </svg>"##,
        );
        assert_eq!(out.shapes, 2, "the symbol's two rects, once");
        let kids = doc.get(out.root).unwrap().children().to_vec();
        assert_eq!(kids.len(), 1, "the symbol itself drew nothing");
        assert_eq!(
            doc.get(kids[0]).unwrap().children().len(),
            2,
            "and its contents came through flat rather than nested again"
        );
    }

    /// A `<use>` referencing its own ancestor terminates and is reported; the partial expansion is not pinned.
    #[test]
    fn a_recursive_use_stops_rather_than_recursing_forever() {
        let (_doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <g id="loop"><rect width="10" height="10"/><use href="#loop"/></g>
                </svg>"##,
        );
        assert!(
            out.skipped.iter().any(|s| s == "use (recursive)"),
            "it stopped, and said why: {:?}",
            out.skipped
        );
    }

    /// An unresolvable `<use>` is reported rather than silently empty.
    #[test]
    fn an_unresolvable_use_is_reported() {
        let (_doc, out) =
            imported(r##"<svg xmlns="http://www.w3.org/2000/svg"><use href="#gone"/></svg>"##);
        assert_eq!(out.skipped, vec!["use (unresolved)"]);
        assert_eq!(out.shapes, 0);
    }

    /// An Illustrator-style `<style>` class rule beats a presentation attribute and loses to an inline style.
    #[test]
    fn a_class_rule_beats_a_presentation_attribute_and_loses_to_inline() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>.cls-1{fill:#00ff00;}.cls-2{fill:#0000ff;}</style>
                  <rect class="cls-1" width="10" height="10" fill="#ff0000"/>
                  <rect class="cls-2" width="10" height="10" style="fill:#ffffff"/>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let ids = shapes(&doc, &out);
        let fill = |id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
            Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
            other => panic!("a solid fill, got {other:?}"),
        };
        assert_eq!(
            fill(ids[0]),
            [0, 255, 0, 255],
            "the class wins over the fill attribute"
        );
        assert_eq!(
            fill(ids[1]),
            [255, 255, 255, 255],
            "and an inline style wins over the class"
        );
    }

    /// An XML comment inside `<style>` does not truncate the sheet.
    ///
    /// flip: reading the sheet with `el.text()` → fails at the first row's `.b` (black against green).
    #[test]
    fn a_comment_inside_a_style_block_does_not_truncate_the_sheet() {
        let case = |sheet: &str| {
            let (doc, out) = imported(&format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg">
                      <style>{sheet}</style>
                      <rect class="a" width="10" height="10"/>
                      <rect class="b" width="10" height="10"/>
                    </svg>"##
            ));
            assert!(out.skipped.is_empty(), "skipped: {:?}", out.skipped);
            assert!(
                out.approximated.is_empty(),
                "approximated: {:?}",
                out.approximated
            );
            let ids = shapes(&doc, &out);
            let fill = |id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
                Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
                other => panic!("a solid fill, got {other:?}"),
            };
            (fill(ids[0]), fill(ids[1]))
        };
        const RED: [u8; 4] = [255, 0, 0, 255];
        const GREEN: [u8; 4] = [0, 255, 0, 255];
        const BLACK: [u8; 4] = [0, 0, 0, 255];

        assert_eq!(
            case(".a{fill:#ff0000}<!--c-->.b{fill:#00ff00}"),
            (RED, GREEN),
            "a comment between two rules must not end the sheet at it"
        );
        assert_eq!(
            case("<!--c-->.a{fill:#ff0000}").0,
            RED,
            "nor a leading one lose the whole sheet — this is the legacy \
             `<style><!-- … --></style>` idiom"
        );
        assert_eq!(
            case("\n<!--c-->\n.a{fill:#ff0000}").0,
            RED,
            "nor whitespace and then a comment, which fails through the other \
             branch: `text()` finds the newline and returns it"
        );

        assert_eq!(case(".a{fill:#ff0000}<!--c-->").0, RED, "control: trailing");
        assert_eq!(
            case(".a{fill:#ff0000}.b{fill:#00ff00}"),
            (RED, GREEN),
            "control: no comment at all"
        );
        assert_eq!(
            case(".a{fill:#ff0000}<![CDATA[.b{fill:#00ff00}]]>"),
            (RED, GREEN),
            "control: roxmltree merges CDATA with text, so this was never broken"
        );
        assert_eq!(
            case(".a{fill:#ff0000}").1,
            BLACK,
            "an unmatched class is black"
        );
    }

    /// An id beats a class beats a type; equal specificity is settled by document order, later wins.
    #[test]
    fn specificity_and_document_order_decide_between_rules() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>
                    rect{fill:#ff0000}
                    .c{fill:#00ff00}
                    #only{fill:#0000ff}
                    .c{fill:#00ffff}
                  </style>
                  <rect id="only" class="c" width="10" height="10"/>
                  <rect class="c" width="10" height="10"/>
                  <rect width="10" height="10"/>
                </svg>"##,
        );
        let ids = shapes(&doc, &out);
        let fill = |id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
            Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
            other => panic!("a solid fill, got {other:?}"),
        };
        assert_eq!(fill(ids[0]), [0, 0, 255, 255], "the id wins");
        assert_eq!(
            fill(ids[1]),
            [0, 255, 255, 255],
            "of two classes, the later one"
        );
        assert_eq!(
            fill(ids[2]),
            [255, 0, 0, 255],
            "and the type rule is the floor"
        );
    }

    /// Descendant and child combinators and compound selectors; the higher-specificity
    /// rule is written first so document order cannot explain the result.
    ///
    /// flip: `Combinator::Child` walking all ancestors, or `Sel::matches` skipping `chain` → fails at the grandchild assertion.
    #[test]
    fn a_selector_reads_combinators_and_compounds() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>
                    .outer .a{fill:#00ff00}
                    .a{fill:#0000ff}
                    .outer > .kid{fill:#00ffff}
                    rect.both{fill:#ff00ff}
                  </style>
                  <g class="outer">
                    <rect class="a" width="10" height="10"/>
                    <rect class="kid" width="10" height="10"/>
                    <g><rect class="kid" width="10" height="10"/></g>
                    <rect class="both" width="10" height="10"/>
                  </g>
                </svg>"##,
        );
        assert!(
            out.skipped.is_empty(),
            "every selector here is one this reads: {:?}",
            out.skipped
        );
        // The two `<g>`s are in this list: the rects are 1, 2, 4 and 5.
        let ids = shapes(&doc, &out);
        let fill = |id| {
            let Some(Brush::Solid(c)) = doc.get(id).unwrap().paint().fills[0].brush.literal()
            else {
                panic!("a solid fill")
            };
            c.to_rgba8().to_u8_array()
        };

        assert_eq!(
            fill(ids[1]),
            [0, 255, 0, 255],
            "the descendant rule matched, and its two classes outrank the bare \
             `.a` written after it — specificity, not document order"
        );
        assert_eq!(
            fill(ids[2]),
            [0, 255, 255, 255],
            "a direct child matches the child combinator"
        );
        assert_eq!(
            fill(ids[4]),
            [0, 0, 0, 255],
            "and a grandchild does not — this is the assertion that separates \
             `>` from a descendant walk, and the only one that can. Black is \
             SVG's own default fill, which is what a shape no rule reached gets"
        );
        assert_eq!(
            fill(ids[5]),
            [255, 0, 255, 255],
            "a compound of a type and a class matches the element that is both"
        );
    }

    /// A long descendant selector over deep nesting returns; a recursive matcher would be exponential.
    ///
    /// No wall-clock assertion, only the suite's timeout. The leading compound is `nope` so
    /// the rule reaches the matcher and loses there.
    #[test]
    fn a_long_selector_over_deep_nesting_returns() {
        const LEVELS: usize = 60;
        let chain = "g ".repeat(10);
        let opens = "<g>".repeat(LEVELS);
        let closes = "</g>".repeat(LEVELS);
        let (doc, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>nope {chain}rect{{fill:#ff0000}}</style>
                  {opens}<rect width="10" height="10"/>{closes}
                </svg>"##
        ));
        let ids = shapes(&doc, &out);
        let rect = *ids.last().expect("the rect is the innermost shape");
        let Some(Brush::Solid(c)) = doc.get(rect).unwrap().paint().fills[0].brush.literal() else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [0, 0, 0, 255],
            "the rule is reached and loses on `nope`, which is what makes this \
             fixture exercise the matcher rather than the presence check"
        );
    }

    /// A stylesheet past `MAX_CSS_RULES` is reported, and the rules read before the cap still paint.
    ///
    /// flip: disabling the cap's branch → fails at the report assertion (the fill stays green).
    #[test]
    fn a_stylesheet_past_the_rule_cap_is_reported_and_what_it_read_still_paints() {
        let mut sheet = String::from("rect{fill:#00ff00}");
        for i in 0..MAX_CSS_RULES + 10 {
            sheet.push_str(&format!(".pad{i}{{stroke-width:1}}"));
        }
        let (doc, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>{sheet}</style>
                  <rect width="10" height="10"/>
                </svg>"##
        ));
        assert!(
            out.skipped
                .contains(&"style (complex selector)".to_string()),
            "a sheet past the cap must be reported, not silently truncated: {:?}",
            out.skipped
        );
        let ids = shapes(&doc, &out);
        let Some(Brush::Solid(c)) = doc.get(ids[0]).unwrap().paint().fills[0].brush.literal()
        else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [0, 255, 0, 255],
            "and the rules read before the cap still apply — the first one is \
             written first for exactly this assertion"
        );
    }

    /// `.a > .b .c` matches through the second `.b` up the tree: greedy and backtracking
    /// walks differ only when a `>` sits left of a descendant.
    ///
    /// flip: the descendant arm taking the first matching ancestor without reconsidering → fails at the fill (black against green).
    #[test]
    fn a_descendant_chain_reconsiders_an_ancestor_that_fails_further_left() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>.a > .b .c{fill:#00ff00}</style>
                  <g class="a">
                    <g class="b">
                      <g>
                        <g class="b">
                          <rect class="c" width="10" height="10"/>
                        </g>
                      </g>
                    </g>
                  </g>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let ids = shapes(&doc, &out);
        let rect = *ids.last().expect("the rect is the innermost shape");
        let Some(Brush::Solid(c)) = doc.get(rect).unwrap().paint().fills[0].brush.literal() else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [0, 255, 0, 255],
            "the nearest `.b` has no `.a` for a parent, so the match has to keep \
             looking further up — this is the only shape where greedy and \
             backtracking disagree"
        );
    }

    /// A selector list keeps its readable members when another is valid CSS this importer
    /// cannot read, as a browser does; the unreadable member is reported. A list with a
    /// syntactically invalid member is applied the same way, where a browser would drop it.
    ///
    /// flip: dropping the whole rule when any member is unreadable → fails at the fill (black).
    #[test]
    fn a_selector_list_keeps_its_readable_members_as_a_browser_does() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>.a, rect:hover{fill:#ff0000}</style>
                  <rect class="a" width="10" height="10"/>
                </svg>"##,
        );
        let rect = shapes(&doc, &out)[0];
        let Some(Brush::Solid(c)) = doc.get(rect).unwrap().paint().fills[0].brush.literal() else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [255, 0, 0, 255],
            "`.a` still applies, as it does in a browser — `rect:hover` is valid \
             CSS this importer merely cannot read"
        );
        assert_eq!(
            out.skipped,
            vec!["style (complex selector)"],
            "and the member it could not read is reported"
        );
    }

    /// Every rule inside `@media` is left out with the block, so a dark-mode
    /// variant does not override the default colours; an `@font-face`
    /// beside it is left out and not reported.
    /// flip: `top_level_rules` reading an at-rule's body as plain rules →
    /// fails at "the light fill".
    #[test]
    fn a_rule_inside_an_at_rule_does_not_apply() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>@font-face{font-family:X;src:url(x.woff)}
                  .bg{fill:#ffffff}.fg{fill:#111111}
                  @media (prefers-color-scheme: dark){.bg{fill:#000000}.fg{fill:#eeeeee}}
                  .after{fill:#00ff00}</style>
                  <rect class="bg" width="10" height="10"/>
                  <rect class="fg" width="5" height="5"/>
                  <rect class="after" width="2" height="2"/>
                </svg>"##,
        );
        let fill = |i: usize| {
            let id = shapes(&doc, &out)[i];
            match doc.get(id).unwrap().paint().fills[0].brush.literal() {
                Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
                other => panic!("a solid fill: {other:?}"),
            }
        };
        assert_eq!(fill(0), [255, 255, 255, 255], "the light fill");
        assert_eq!(fill(1), [17, 17, 17, 255], "the light fill");
        assert_eq!(fill(2), [0, 255, 0, 255], "a rule after the block applies");
        assert_eq!(
            out.skipped,
            vec!["style (complex selector)"],
            "@media is said once"
        );

        let (_, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>@charset "utf-8";@font-face{font-family:X}.a{fill:red}</style>
                  <rect class="a" width="10" height="10"/>
                </svg>"##,
        );
        assert!(
            out.skipped.is_empty(),
            "nothing styling was lost: {:?}",
            out.skipped
        );
    }

    /// `*` matches any element.
    ///
    /// flip: treating `*` as a literal tag name → fails at the fill assertion.
    #[test]
    fn a_universal_compound_matches_any_element() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>.a * rect{fill:#00ff00}</style>
                  <g class="a"><g><rect width="10" height="10"/></g></g>
                </svg>"##,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let ids = shapes(&doc, &out);
        let rect = *ids.last().expect("the rect is the innermost shape");
        let Some(Brush::Solid(c)) = doc.get(rect).unwrap().paint().fills[0].brush.literal() else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [0, 255, 0, 255],
            "`*` stands for the intermediate `<g>`, so the chain matches"
        );
    }

    /// `parse_selector` refuses unsupported and malformed selectors rather than half-matching them
    /// (`.a > > .b` repaired leniently would widen to `.a > .b`).
    #[test]
    fn a_selector_this_cannot_read_is_refused_rather_than_guessed() {
        for sel in [
            "rect + rect", // sibling order
            "rect ~ rect", // sibling order
            "rect:first",  // a pseudo-class needs state
            "rect[fill]",  // attribute matching
            ".a > > .b",   // malformed: would widen to `.a > .b`
            ".a >",        // a combinator with nothing on its right
            "> .a",        // and nothing on its left
            ".a##b",       // two ids on one compound match nothing
            ".a.",         // an empty class name
        ] {
            assert!(
                parse_selector(sel).is_none(),
                "{sel:?} must be refused and reported, not half-matched"
            );
        }
        for sel in [
            "*", "rect", ".a", "#b", "rect.a#b", ".a .b", ".a>.b", "* > .a",
        ] {
            assert!(
                parse_selector(sel).is_some(),
                "{sel:?} is one this reader does handle"
            );
        }
    }

    /// A selector this cannot read is ignored and reported once for the sheet; the readable rules still apply.
    #[test]
    fn a_selector_that_needs_a_cascade_is_reported_once() {
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                  <style>rect + rect{fill:#ff0000}.ok{fill:#00ff00}</style>
                  <rect class="ok" width="10" height="10"/>
                </svg>"##,
        );
        assert_eq!(out.skipped, vec!["style (complex selector)"]);
        let id = shapes(&doc, &out)[0];
        let Some(Brush::Solid(c)) = doc.get(id).unwrap().paint().fills[0].brush.literal() else {
            panic!("a solid fill")
        };
        assert_eq!(
            c.to_rgba8().to_u8_array(),
            [0, 255, 0, 255],
            "and the rules it *could* read still applied"
        );
    }

    /// The text box sits above the file's baseline by about the ascent (a band, not Inter's exact metrics).
    ///
    /// flip: dropping the `- ascent` in `text_node` → fails at the band assertion (y0 = 100).
    #[test]
    fn text_is_placed_by_its_baseline_and_not_by_its_box() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="20" y="100" font-size="40">Hg</text>
               </svg>"#,
        );
        assert_eq!(out.shapes, 1);
        let id = shapes(&doc, &out)[0];
        let b = world_box(&doc, id);
        assert!(
            (b.x0 - 20.0).abs() < 2.0,
            "x is the left edge for the default anchor: {b:?}"
        );
        assert!(
            b.y0 < 100.0 && b.y0 > 100.0 - 40.0 * 1.2,
            "the box is above the baseline by about the ascent, not on it: {b:?}"
        );
        assert!(
            b.y1 > 100.0,
            "and the descender hangs below it, which is what a baseline means: {b:?}"
        );
    }

    /// `text-anchor` is folded into the box position, since the model stores no anchor.
    #[test]
    fn a_text_anchor_shifts_the_box_rather_than_being_stored() {
        let boxes = |anchor: &str| {
            let (doc, out) = imported(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg">
                     <text x="100" y="50" text-anchor="{anchor}">Hello</text>
                   </svg>"#
            ));
            world_box(&doc, shapes(&doc, &out)[0])
        };
        let start = boxes("start");
        let middle = boxes("middle");
        let end = boxes("end");
        assert!((start.x0 - 100.0).abs() < 1.0, "{start:?}");
        assert!(
            (end.x1 - 100.0).abs() < 1.0,
            "the end anchor ends at x: {end:?}"
        );
        assert!(
            (middle.center().x - 100.0).abs() < 1.0,
            "and the middle one is centred on it: {middle:?}"
        );
    }

    /// A `<text>`'s opacity and visibility reach every run it splits into, and a `<tspan>`'s own opacity multiplies.
    ///
    /// flip: `Some(text_el)` in `text_node` back to `None` → fails at "the `<text>`'s opacity reaches the second run".
    #[test]
    fn a_texts_own_chrome_reaches_every_run_it_splits_into() {
        let opacity = |doc: &Document, id: NodeId| doc.get(id).map(|n| n.opacity());
        let visible = |doc: &Document, id: NodeId| doc.get(id).map(|n| n.visible());

        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" opacity="0.3" display="none">A<tspan x="0" y="60">B</tspan></text>
               </svg>"#,
        );
        let ids = shapes(&doc, &out);
        assert_eq!(ids.len(), 2, "the fixture: two runs, two nodes");
        assert_eq!(opacity(&doc, ids[0]), Some(0.3), "the control: run one");
        assert_eq!(
            opacity(&doc, ids[1]),
            Some(0.3),
            "the `<text>`'s opacity reaches the second run"
        );
        assert_eq!(visible(&doc, ids[0]), Some(false), "the control: run one");
        assert_eq!(
            visible(&doc, ids[1]),
            Some(false),
            "and so does `display=\"none\"` — a hidden layer is hidden whole"
        );

        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" opacity="0.3">A<tspan x="0" y="60" opacity="0.5">B</tspan></text>
               </svg>"#,
        );
        let ids = shapes(&doc, &out);
        let got = opacity(&doc, ids[1]).expect("a second run");
        assert!(
            (got - 0.15).abs() < 1e-6,
            "0.3 × 0.5, the way SVG nests it: {got}"
        );
        assert_eq!(
            opacity(&doc, ids[0]),
            Some(0.3),
            "and the first run, which is the `<text>` itself, is not squared"
        );
    }

    /// A nested `<tspan>` carries its style like a flat one, at any depth, and a nested positioned one still breaks a run.
    ///
    /// flip: `text_pieces` emitting one piece per element with text from `descendants()` → fails at "a nested tspan carries its own style".
    #[test]
    fn a_nested_tspan_carries_its_style_like_a_flat_one() {
        let spans_of = |svg: &str| {
            let (doc, out) = imported(svg);
            let ids = shapes(&doc, &out);
            assert!(out.skipped.is_empty(), "{:?}", out.skipped);
            let NodeKind::Text { spans, content, .. } =
                doc.get(ids[0]).expect("a text node").kind()
            else {
                panic!("a text node");
            };
            (content.clone(), spans.clone(), ids.len())
        };

        let flat = r##"<svg xmlns="http://www.w3.org/2000/svg">
             <text x="0" y="20" fill="black">a<tspan fill="#ff0000" font-size="40"
                   font-weight="700">b</tspan></text>
           </svg>"##;
        let nested = r##"<svg xmlns="http://www.w3.org/2000/svg">
             <text x="0" y="20" fill="black">a<tspan><tspan fill="#ff0000"
                   font-size="40" font-weight="700">b</tspan></tspan></text>
           </svg>"##;

        let (flat_text, flat_spans, _) = spans_of(flat);
        assert_eq!(flat_text, "ab", "the control's content");
        assert!(
            !flat_spans.is_empty(),
            "the control: the flat spelling has always carried its style"
        );

        let (text, spans, _) = spans_of(nested);
        assert_eq!(text, "ab", "the content was never the half that was lost");
        assert_eq!(
            spans, flat_spans,
            "a nested tspan carries its own style, and the same style the flat \
             spelling carries"
        );

        let (_, _, made) = spans_of(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20">a<tspan><tspan x="0" y="60">b</tspan></tspan></text>
               </svg>"#,
        );
        assert_eq!(made, 2, "a nested positioned tspan is still a break");
    }

    /// Text after a nested `<tspan>` takes the enclosing tspan's style.
    ///
    /// flip: `text_pieces` yielding one piece per element → fails at "y reads the inner one's" (the tail assertion stays green).
    #[test]
    fn text_after_a_nested_tspan_reads_the_outer_ones_style() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-size="8">
                   <tspan font-size="12">x<tspan font-size="40">y</tspan>z</tspan>
                 </text>
               </svg>"#,
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        let ids = shapes(&doc, &out);
        let node = doc.get(ids[0]).expect("a text node");
        let NodeKind::Text { content, spans, .. } = node.kind() else {
            panic!("a text node");
        };
        assert_eq!(content.trim(), "xyz", "the fixture: {content:?}");

        let NodeKind::Text { style, .. } = node.kind() else {
            panic!("a text node");
        };
        let i = content
            .find(|c: char| !c.is_whitespace())
            .expect("some ink");
        let size_at = |b: usize| spans.resolve(style, b).font_size;
        assert_eq!(size_at(i), 12.0, "x reads the outer tspan's size");
        assert_eq!(
            size_at(i + 1),
            40.0,
            "y reads the inner one's — the control"
        );
        assert_eq!(
            size_at(i + 2),
            12.0,
            "and the tail reads the outer tspan's size, not the inner one's"
        );
    }

    /// A text starts at the first of an `x` list, moved by a `dx`/`dy` in px
    /// or em, and an `<a>` inside it is a run of its text.
    /// flip: `start_of` ignoring `dy` → fails at "dy"; `text_pieces` skipping
    /// `<a>` → fails at "the link's text".
    #[test]
    fn a_text_reads_position_lists_shifts_and_links() {
        let first = |svg: &str| {
            let (doc, out) = imported(&format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg">{svg}</svg>"#
            ));
            let id = shapes(&doc, &out)[0];
            let content = match doc.get(id).unwrap().kind() {
                NodeKind::Text { content, .. } => content.clone(),
                other => panic!("a Text node: {other:?}"),
            };
            (world_box(&doc, id), content, out.approximated)
        };
        let (plain, ..) = first(r#"<text x="10" y="50">abc</text>"#);
        let (listed, _, said) = first(r#"<text x="10 20 30" y="50">abc</text>"#);
        assert_eq!(listed.origin(), plain.origin(), "the first x");
        assert_eq!(said, vec!["text (per-glyph positions)"]);
        let (moved, ..) = first(r#"<text x="0" y="9" dy="0.71em" font-size="10">abc</text>"#);
        let (there, ..) = first(r#"<text x="0" y="16.1" font-size="10">abc</text>"#);
        assert!(
            (moved.y0 - there.y0).abs() < 1e-6,
            "dy: {moved:?} vs {there:?}"
        );
        let (shifted, ..) = first(r#"<text x="5" dx="5" y="50">abc</text>"#);
        assert!((shifted.x0 - plain.x0).abs() < 1e-6, "dx");
        let (_, content, _) = first(r#"<text y="20">Read <a href="x">more</a></text>"#);
        assert_eq!(content, "Read more", "the link's text");
    }

    /// Letter and word spacing and decoration lines come in on the text, a
    /// run's own as spans; a marker the stroke cannot hold is reported.
    /// flip: `text_node` without `spacing_and_lines` → fails at "letter
    /// spacing"; `line_ends` without its stroke check → fails at "marker".
    #[test]
    fn text_spacing_decoration_and_markers_come_in_or_are_said() {
        use crate::typography::{CharAttrKind, Length};
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text y="20" letter-spacing="4" style="word-spacing:0.5em" font-size="10" text-decoration="underline">ab <tspan text-decoration="line-through">cd</tspan></text>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        let NodeKind::Text { style, spans, .. } = doc.get(id).unwrap().kind() else {
            panic!("a Text node")
        };
        assert_eq!(style.letter_spacing, Length::Px(4.0), "letter spacing");
        assert_eq!(style.word_spacing, Length::Px(5.0), "word spacing in em");
        assert!(style.underline.is_some(), "underline");
        assert!(style.strikethrough.is_none());
        assert!(
            spans
                .as_slice()
                .iter()
                .any(|s| s.attr.kind() == CharAttrKind::Strikethrough),
            "the run's own line: {spans:?}"
        );
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);

        let (_, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs><marker id="a"><path d="M0 0L5 5"/></marker></defs>
                 <path d="M0 0L50 0" fill="none" marker-end="url(#a)"/>
               </svg>"##,
        );
        assert_eq!(out.skipped, vec!["marker"], "marker");
    }

    /// A `<marker>` on a stroke's end comes in as the nearest head, sized from its
    /// drawing, and is reported as approximated; a `marker-mid` is reported.
    /// flip: `shape` without `line_ends`' heads on its stroke → fails at "end head".
    #[test]
    fn a_line_end_marker_comes_in_as_the_nearest_head() {
        use crate::marker::Marker;
        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <defs>
                   <marker id="tri" viewBox="0 0 10 10" markerWidth="6" markerHeight="6" orient="auto"><path d="M0 0L10 5L0 10z"/></marker>
                   <marker id="dot" markerUnits="userSpaceOnUse"><circle r="4"/></marker>
                   <marker id="v"><polyline points="0,0 3,1.5 0,3"/></marker>
                 </defs>
                 <path d="M0 0L50 0L50 50" stroke="black" stroke-width="2" fill="none"
                       marker-start="url(#dot)" marker-end="url(#tri)" marker-mid="url(#v)"/>
               </svg>"##,
        );
        let id = shapes(&doc, &out)[0];
        let stroke = &doc.get(id).unwrap().paint().strokes[0];
        assert_eq!(stroke.end, Marker::Arrow, "end head");
        assert_eq!(stroke.start, Marker::Circle, "start head");
        // The triangle spans 6 widths and the 8-unit dot 4; the larger sets the size.
        assert!(
            (stroke.marker_size - 2.0).abs() < 1e-9,
            "{}",
            stroke.marker_size
        );
        assert_eq!(out.approximated, vec!["marker"]);
        assert_eq!(out.skipped, vec!["marker (mid)"]);
    }

    /// A `<tspan>` with its own position starts a new layer; one without joins the text.
    #[test]
    fn a_positioned_tspan_starts_a_new_layer_and_a_bare_one_does_not() {
        let (doc, split) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20"><tspan x="0" y="20">one</tspan><tspan x="0" y="60">two</tspan></text>
               </svg>"#,
        );
        assert_eq!(split.shapes, 2, "two positioned runs, two layers");
        let ids = shapes(&doc, &split);
        assert!(
            world_box(&doc, ids[1]).y0 - world_box(&doc, ids[0]).y0 > 30.0,
            "and the second is where its own y put it"
        );

        let (doc2, joined) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20"><tspan>one </tspan><tspan>two</tspan></text>
               </svg>"#,
        );
        assert_eq!(joined.shapes, 1, "two style runs, one layer");
        let NodeKind::Text { content, .. } = doc2.get(shapes(&doc2, &joined)[0]).unwrap().kind()
        else {
            panic!("a Text node")
        };
        assert_eq!(content, "one two");
    }

    /// An unpositioned `<tspan fill>` becomes a colour span over exactly its own bytes,
    /// clamped to the trimmed content; one repeating the node's colour mints nothing.
    ///
    /// flip: dropping the `min` in `text_node` → fails at the trimmed-space case;
    /// reverting `TextStyle::set` to a raw assignment → fails only at the quantized-alpha assertion.
    #[test]
    fn a_tspans_own_colour_becomes_a_span_over_the_bytes_it_contributed() {
        use crate::typography::CharAttr;

        let spans_of = |doc: &crate::document::Document, id| {
            let NodeKind::Text { spans, style, .. } = doc.get(id).unwrap().kind() else {
                panic!("a Text node")
            };
            (spans.as_slice().to_vec(), style.color)
        };

        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" fill="#0000ff">one <tspan fill="#ff0000">two</tspan> three</text>
               </svg>"##,
        );
        assert_eq!(out.shapes, 1, "one layer, not one per run");
        let id = shapes(&doc, &out)[0];
        let NodeKind::Text { content, .. } = doc.get(id).unwrap().kind() else {
            panic!("a Text node")
        };
        assert_eq!(content, "one two three");
        let (list, default) = spans_of(&doc, id);
        assert_eq!(
            default.map(|c| c.to_rgba8().to_u8_array()),
            Some([0, 0, 255, 255]),
            "the node's own ink is the <text>'s"
        );
        assert_eq!(list.len(), 1, "one run states a colour: {list:?}");
        assert_eq!((list[0].start, list[0].end), (4, 7), "exactly \"two\"");
        let CharAttr::Color(Some(c)) = &list[0].attr else {
            panic!("a colour span, got {:?}", list[0].attr)
        };
        assert_eq!(c.to_rgba8().to_u8_array(), [255, 0, 0, 255]);

        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" fill="#0000ff">one <tspan fill="#ff0000">two </tspan></text>
               </svg>"##,
        );
        let id = shapes(&doc, &out)[0];
        let NodeKind::Text { content, .. } = doc.get(id).unwrap().kind() else {
            panic!("a Text node")
        };
        assert_eq!(content, "one two", "the trailing space is trimmed");
        let (list, _) = spans_of(&doc, id);
        assert_eq!(list.len(), 1, "{list:?}");
        assert_eq!(
            (list[0].start, list[0].end),
            (4, 7),
            "clamped to the trimmed content, not the 8 it was collected at"
        );

        let (doc, out) = imported(
            r##"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" fill="#0000ff" fill-opacity="0.5">one <tspan fill="#0000ff" fill-opacity="0.5">two</tspan></text>
               </svg>"##,
        );
        let (list, default) = spans_of(&doc, shapes(&doc, &out)[0]);
        assert!(
            list.is_empty(),
            "a run repeating the node's ink mints nothing: {list:?}"
        );
        assert!(
            out.approximated.is_empty(),
            "and nothing is reported lost: {:?}",
            out.approximated
        );
        let alpha = default.expect("an ink").components[3];
        assert!(
            (f64::from(alpha) - 128.0 / 255.0).abs() < 1e-6,
            "fill-opacity quantized to 1/255, got {alpha}"
        );
    }

    /// A `<tspan>`'s size, weight, italic and family become spans, each compared independently;
    /// a run naming only missing families gets a report and no span.
    ///
    /// flip: dropping the `Weight` push → fails the first case; `pick_family` taking the list's head regardless of availability → fails the third.
    #[test]
    fn a_tspans_font_scope_becomes_spans_rather_than_being_dropped_in_silence() {
        use crate::typography::CharAttrKind;

        let kinds = |doc: &crate::document::Document, id| -> Vec<(usize, usize, CharAttrKind)> {
            let NodeKind::Text { spans, .. } = doc.get(id).unwrap().kind() else {
                panic!("a Text node")
            };
            spans
                .as_slice()
                .iter()
                .map(|s| (s.start, s.end, s.attr.kind()))
                .collect()
        };

        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-size="20">one <tspan font-size="32" font-weight="700">two</tspan></text>
               </svg>"#,
        );
        let id = shapes(&doc, &out)[0];
        let NodeKind::Text { content, style, .. } = doc.get(id).unwrap().kind() else {
            panic!("a Text node")
        };
        assert_eq!(content, "one two", "one node, both runs");
        assert_eq!(style.font_size, 20.0, "the node keeps the <text>'s size");
        let mut list = kinds(&doc, id);
        list.sort_by_key(|e| format!("{:?}", e.2));
        assert_eq!(
            list,
            [(4, 7, CharAttrKind::Size), (4, 7, CharAttrKind::Weight),],
            "exactly the two the run stated, over exactly its bytes"
        );

        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20">one <tspan font-style="italic">two</tspan></text>
               </svg>"#,
        );
        assert_eq!(
            kinds(&doc, shapes(&doc, &out)[0]),
            [(4, 7, CharAttrKind::Italic)],
            "italic alone"
        );

        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20">one <tspan font-family="Nonexistent Face XYZ">two</tspan></text>
               </svg>"#,
        );
        assert!(
            out.approximated
                .contains(&"text (font substituted)".to_string()),
            "the substitution is reported: {:?}",
            out.approximated
        );
        assert!(
            kinds(&doc, shapes(&doc, &out)[0]).is_empty(),
            "and nothing was written that would re-point the run"
        );
    }

    /// A span covering every byte is hoisted onto the node; a run covering part of the content keeps its span.
    ///
    /// flip: dropping the `clear` → fails at `spans.is_empty()`; dropping the whole block → fails at the node's weight reading 400.
    #[test]
    fn a_span_over_the_whole_content_becomes_the_nodes_own_default() {
        let node = |markup: &str| {
            let (doc, out) = imported(markup);
            let id = shapes(&doc, &out)[0];
            let NodeKind::Text { style, spans, .. } = doc.get(id).unwrap().kind() else {
                panic!("a Text node")
            };
            (style.weight, spans.as_slice().to_vec())
        };

        let (weight, spans) = node(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-weight="400"><tspan font-weight="700">ab</tspan></text>
               </svg>"#,
        );
        assert_eq!(weight, 700, "the run's weight became the node's");
        assert!(spans.is_empty(), "and left nothing behind: {spans:?}");

        let (weight, spans) = node(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-weight="400"><tspan font-weight="700">a</tspan><tspan font-weight="700">b</tspan></text>
               </svg>"#,
        );
        assert_eq!(weight, 700, "two runs agreeing are still one default");
        assert!(spans.is_empty(), "{spans:?}");

        let (weight, spans) = node(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-weight="400">a<tspan font-weight="700">b</tspan></text>
               </svg>"#,
        );
        assert_eq!(weight, 400, "the node keeps its own weight");
        assert_eq!(spans.len(), 1, "and the run keeps its span: {spans:?}");
        assert_eq!((spans[0].start, spans[0].end), (1, 2));
    }

    /// A size below `MIN_FONT_SIZE` clamps on both the node and the span, so no override span is minted.
    ///
    /// flip: building `ts` with a raw `font_size: style.font_size` literal → fails at the node-size assertion (0.1 against 1.0).
    #[test]
    fn a_size_outside_the_models_range_clamps_on_both_sides_and_mints_no_span() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="20" font-size="0.1">one <tspan font-size="0.2">two</tspan></text>
               </svg>"#,
        );
        let NodeKind::Text { style, spans, .. } = doc.get(shapes(&doc, &out)[0]).unwrap().kind()
        else {
            panic!("a Text node")
        };
        assert_eq!(
            style.font_size,
            crate::typography::MIN_FONT_SIZE,
            "the node's own size is clamped rather than stored as written"
        );
        assert!(
            spans.is_empty(),
            "and the run clamps to the same number, so there is nothing to override: {:?}",
            spans.as_slice()
        );
    }

    /// A per-run gradient (which `CharAttr::Color` cannot hold) is reported; one the run merely inherits is not.
    #[test]
    fn a_per_run_gradient_is_reported_where_a_per_run_colour_is_carried() {
        let defs = r##"<defs><linearGradient id="g"><stop offset="0" stop-color="#f00"/>
                       <stop offset="1" stop-color="#00f"/></linearGradient></defs>"##;
        let (_, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{defs}
                 <text x="0" y="20" fill="#0000ff">one <tspan fill="url(#g)">two</tspan></text>
               </svg>"##
        ));
        assert_eq!(
            out.approximated,
            vec!["text (per-run style)"],
            "a gradient on a run has nowhere to go"
        );

        let (doc, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{defs}
                 <text x="0" y="20" fill="url(#g)">one <tspan>two</tspan></text>
               </svg>"##
        ));
        assert_eq!(
            out.approximated,
            vec!["text (gradient fill)"],
            "the node cannot hold a paint server, and the run is not blamed for it"
        );
        let NodeKind::Text { spans, .. } = doc.get(shapes(&doc, &out)[0]).unwrap().kind() else {
            panic!("a Text node")
        };
        assert!(spans.is_empty(), "and mints no span either");

        // A positioned `<tspan>` is its own node; the `child == run_el` check in `text` stops a second report.
        let (doc, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{defs}
                 <text x="0" y="20" fill="#0000ff">one <tspan x="50" y="40" fill="url(#g)">two</tspan></text>
               </svg>"##
        ));
        assert_eq!(
            shapes(&doc, &out).len(),
            2,
            "a positioned run is its own layer"
        );
        assert_eq!(
            out.approximated,
            vec!["text (gradient fill)"],
            "one gradient, one report — not one per direction it was noticed from"
        );

        // The `style=""` spelling (Inkscape's) must be read through `property`.
        let (_, out) = imported(&format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg">{defs}
                 <text x="0" y="20" fill="#0000ff">one <tspan style="fill:url(#g)">two</tspan></text>
               </svg>"##
        ));
        assert_eq!(
            out.approximated,
            vec!["text (per-run style)"],
            "a gradient spelled in style= is the same loss"
        );
    }

    /// XML whitespace in a pretty-printed `<text>` collapses to single spaces.
    #[test]
    fn whitespace_in_the_markup_is_collapsed_rather_than_typed() {
        let (doc, out) = imported(
            "<svg xmlns=\"http://www.w3.org/2000/svg\">\n  <text x=\"0\" y=\"0\">\n    Hello\n    world\n  </text>\n</svg>",
        );
        let NodeKind::Text { content, .. } = doc.get(shapes(&doc, &out)[0]).unwrap().kind() else {
            panic!("a Text node")
        };
        assert_eq!(content, "Hello world");
    }

    /// Only XML's four whitespace characters collapse: no-break, figure and ideographic spaces
    /// survive, including a leading one that `text_node`'s trims must not eat.
    ///
    /// flip: `c.is_whitespace()` back in `push_collapsed` → fails at the NBSP assertion;
    /// the wide `trim()`/`trim_start()` back in `text_node` → fails at the ideographic one.
    #[test]
    fn a_no_break_space_is_not_collapsed_into_an_ordinary_one() {
        let text_of = |content: &str| -> String {
            let (doc, out) = imported(&format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\"><text x=\"0\" y=\"0\">{content}</text></svg>"
            ));
            let NodeKind::Text { content, .. } = doc.get(shapes(&doc, &out)[0]).unwrap().kind()
            else {
                panic!("a Text node")
            };
            content.clone()
        };

        assert_eq!(text_of("10\u{00a0}km"), "10\u{00a0}km", "no-break space");
        assert_eq!(text_of("1\u{2007}5"), "1\u{2007}5", "figure space");
        assert_eq!(text_of("1\u{202f}2"), "1\u{202f}2", "narrow no-break space");
        assert_eq!(
            text_of("\u{3000}a"),
            "\u{3000}a",
            "a leading ideographic space is content, and `trim` used to eat it"
        );

        assert_eq!(
            text_of("a\u{feff}b"),
            "a\u{feff}b",
            "control: a zero-width no-break space has no White_Space property and \
             was preserved before this change too"
        );
        assert_eq!(
            text_of("\n    Hello\n    world\n  "),
            "Hello world",
            "control: the four XML separators still collapse, or the fix is \
             'stop collapsing'"
        );
    }

    /// A `font-family` list picks the first available family; an unavailable one is substituted and reported.
    #[test]
    fn an_unavailable_family_is_substituted_and_said_out_loud() {
        let (_doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <text x="0" y="0" font-family="Nonesuch Grotesk, Fantasy">hi</text>
               </svg>"#,
        );
        assert_eq!(out.approximated, vec!["text (font substituted)"]);
        assert_eq!(out.shapes, 1, "and the text still arrived");
    }

    /// Font size reaches a run three ways: stated on the `<text>`, on a positioned `<tspan>`, or inherited from a `<g>`.
    ///
    /// flip: `ts.font_size` back to `property(el, "font-size", …)` → fails only at the inherited box (the third `<text>`).
    #[test]
    fn font_properties_inherit_and_reach_a_positioned_tspan() {
        let (doc, out) = imported(
            r#"<svg xmlns="http://www.w3.org/2000/svg">
                 <g font-family="Nonesuch, Arial" font-size="90">
                   <text x="90" y="184" font-size="180">TEST</text>
                   <text x="80" y="174"><tspan x="80" y="174" font-size="180">TEST</tspan></text>
                   <text x="0" y="400">TEST</text>
                 </g>
               </svg>"#,
        );
        assert_eq!(out.shapes, 3);
        let ids = shapes(&doc, &out);
        let (a, b, c) = (
            world_box(&doc, ids[1]),
            world_box(&doc, ids[2]),
            world_box(&doc, ids[3]),
        );
        assert!(a.height() > 100.0, "the size on the <text>: {a:?}");
        assert!(
            b.height() > 100.0,
            "the size on the <tspan> — the test card's second TEST: {b:?}"
        );
        assert!(
            (a.width() - b.width()).abs() < 1.0,
            "the same word at the same size is the same width: {a:?} {b:?}"
        );
        assert!(
            (a.x0 - b.x0 - 10.0).abs() < 0.5 && (a.y0 - b.y0 - 10.0).abs() < 0.5,
            "ten units apart on both axes: {a:?} {b:?}"
        );
        assert!(
            (c.width() - a.width() * 0.5).abs() < 2.0,
            "and the third inherited 90 from the <g>, half of the other two: {c:?}"
        );
        assert_eq!(
            out.approximated,
            vec!["text (font substituted)"],
            "and the family on the <g> was seen — it is reported, so it was read"
        );
    }

    /// A `<!DOCTYPE>` is not a parse error; refusing it would fail the whole file as `SvgError::NotXml`.
    ///
    /// flip: `allow_dtd: false` → `Err(NotXml)`.
    #[test]
    fn a_doctype_is_not_a_parse_error() {
        let (doc, out) = imported(concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" ",
            "\"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n",
            "<svg width=\"20\" height=\"20\" xmlns=\"http://www.w3.org/2000/svg\">",
            "<rect width=\"10\" height=\"10\"/></svg>"
        ));
        assert_eq!(out.shapes, 1, "the doctype is a preamble, not a refusal");
        assert_eq!(
            world_box(&doc, shapes(&doc, &out)[0]),
            kurbo::Rect::new(0.0, 0.0, 10.0, 10.0)
        );
    }

    /// A bomb of nested `<g>`s is reported and the built tree stays within `crate::io::MAX_TREE_DEPTH`;
    /// 30 levels is the control and comes through whole.
    ///
    /// flip: raising `MAX_SVG_NESTING` far above the fixture → the harness dies with `STATUS_STACK_OVERFLOW`, not an assertion.
    #[test]
    fn a_deeply_nested_svg_is_reported_rather_than_overflowing_the_stack() {
        fn bomb(levels: usize) -> String {
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"20\" height=\"20\">{}\
                 <rect width=\"10\" height=\"10\"/>{}</svg>",
                "<g>".repeat(levels),
                "</g>".repeat(levels)
            )
        }

        /// The deepest node under `from`, counted without recursing.
        fn max_depth(doc: &Document, from: NodeId) -> usize {
            let mut deepest = 0;
            let mut stack = vec![(from, 0usize)];
            while let Some((id, d)) = stack.pop() {
                deepest = deepest.max(d);
                for c in doc
                    .get(id)
                    .map(|n| n.children().to_vec())
                    .unwrap_or_default()
                {
                    stack.push((c, d + 1));
                }
            }
            deepest
        }

        let (doc, out) = imported(&bomb(30));
        assert_eq!(out.shapes, 1, "30 levels is an ordinary export");
        assert!(out.skipped.is_empty(), "{:?}", out.skipped);
        assert_eq!(max_depth(&doc, out.root), 31, "the group chain is kept");

        // Only between the two bounds is the builder's own skip visible.
        const { assert!(MAX_SVG_NESTING < 90 && 90 < MAX_XML_DEPTH) };
        let (doc, out) = imported(&bomb(90));
        assert!(
            out.skipped.iter().any(|s| s == "deeply nested elements"),
            "the user is told what was dropped: {:?}",
            out.skipped
        );
        assert_eq!(
            out.shapes, 0,
            "the rect is below the bound, so it is not there"
        );
        assert!(
            max_depth(&doc, out.root) <= crate::io::MAX_TREE_DEPTH,
            "whatever it built has to load again: {}",
            max_depth(&doc, out.root)
        );
    }

    /// `<use>`'s depth cap bounds nesting, not branching: the node budget stops a doubling `<use>` bomb,
    /// and the 1,024-shape control comes through whole.
    ///
    /// flip: `MAX_SVG_NODES` = `usize::MAX` → fails at the `skipped` assertion; the control stays green.
    #[test]
    fn a_branching_use_bomb_stops_and_says_so_while_real_artwork_does_not() {
        fn bomb(l: usize) -> String {
            let defs: String = (0..l)
                .map(|i| {
                    format!(
                        "<g id='g{i}'><use href='#g{}'/><use href='#g{}'/></g>",
                        i + 1,
                        i + 1
                    )
                })
                .collect();
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='20' height='20'>\
                 <defs>{defs}<g id='g{l}'><rect width='2' height='2'/></g></defs>\
                 <use href='#g0'/></svg>"
            )
        }
        let (_, out) = imported(&bomb(10));
        assert_eq!(out.shapes, 1024, "1,024 shapes is not a bomb");
        assert!(
            out.skipped.is_empty(),
            "and nothing was refused: {:?}",
            out.skipped
        );

        let (_, out) = imported(&bomb(14));
        assert!(
            out.skipped.iter().any(|s| s == "too many elements"),
            "the user is told the paste was cut short: {:?}",
            out.skipped
        );
        assert!(
            out.shapes < 16_384,
            "and it stopped before the 2^14 the file asks for: {}",
            out.shapes
        );
    }

    /// One long path copied by `<use>` or by a reused `clip-path` stops at
    /// `MAX_SVG_CARRIED` and says so, and a single copy imports whole.
    /// flip: `Builder::carry` always answering `true` → fails at "the user is told".
    #[test]
    fn copies_of_one_long_path_stop_at_the_carried_budget() {
        let d = format!("M0 0{}", " L1 1".repeat(4_000));
        let path_bytes = |out: &Import| -> usize {
            out.tx
                .0
                .iter()
                .map(|op| match op {
                    Operation::CreateNode {
                        kind: NodeKind::Path { path, .. },
                        ..
                    } => std::mem::size_of_val(path.elements()),
                    _ => 0,
                })
                .sum()
        };
        let read = |svg: &str| {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            import(svg, &mut ids, root, 0, None).expect("valid SVG")
        };
        let uses = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><defs><path id='p' d='{d}'/></defs>{}</svg>",
            "<use href='#p'/>".repeat(5_000)
        );
        let clips = format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><clipPath id='c'><path d='{d}'/></clipPath>{}</svg>",
            "<rect width='1' height='1' clip-path='url(#c)'/>".repeat(5_000)
        );
        for svg in [uses, clips] {
            let out = read(&svg);
            assert!(
                out.skipped.iter().any(|s| s == "too many elements"),
                "the user is told: {:?}",
                out.skipped
            );
            assert!(path_bytes(&out) <= MAX_SVG_CARRIED, "{}", path_bytes(&out));
        }
        let one = read(&format!(
            "<svg xmlns='http://www.w3.org/2000/svg'><defs><path id='p' d='{d}'/></defs><use href='#p'/></svg>"
        ));
        assert!(one.skipped.is_empty(), "control: {:?}", one.skipped);
        assert_eq!(one.shapes, 1);
    }

    /// Copies of one large embedded picture are charged its payload each, so
    /// many `<use>` of it stop at the carried budget rather than decoding it
    /// once per copy.
    ///
    /// flip: the `image` arm charging nothing → fails at "the user is told".
    #[test]
    fn copies_of_one_large_picture_stop_at_the_carried_budget() {
        let payload = "A".repeat(1 << 20);
        let read = |uses: usize| {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            let svg = format!(
                "<svg xmlns='http://www.w3.org/2000/svg'><defs><image id='p' width='1' \
                 height='1' href='data:image/png;base64,{payload}'/></defs>{}</svg>",
                "<use href='#p'/>".repeat(uses)
            );
            import(&svg, &mut ids, root, 0, None).expect("valid SVG")
        };
        let many = read(200);
        assert!(
            many.skipped.iter().any(|s| s == "too many elements"),
            "the user is told: {:?}",
            many.skipped
        );
        let one = read(1);
        assert!(
            !one.skipped.iter().any(|s| s == "too many elements"),
            "control: {:?}",
            one.skipped
        );
    }

    /// A `<marker>` read once for many strokes is still sized by each stroke's own
    /// width under `userSpaceOnUse`.
    /// flip: `line_ends` reading the memo's size without the per-stroke division →
    /// fails at "a stroke twice as wide draws the head half as large".
    #[test]
    fn a_marker_is_read_once_and_sized_per_stroke() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg">
            <marker id="m" markerUnits="userSpaceOnUse"><circle r="6"/></marker>
            <path d="M0 0H10" stroke="#000" stroke-width="2" marker-end="url(#m)"/>
            <path d="M0 5H10" stroke="#000" stroke-width="4" marker-end="url(#m)"/>
            </svg>"##;
        let (doc, out) = imported(svg);
        let sizes: Vec<f64> = shapes(&doc, &out)
            .into_iter()
            .map(|id| doc.get(id).unwrap().paint().strokes[0].marker_size)
            .collect();
        assert_eq!(sizes.len(), 2, "{sizes:?}");
        assert!(
            (sizes[0] - 2.0 * sizes[1]).abs() < 1e-9,
            "a stroke twice as wide draws the head half as large: {sizes:?}"
        );
    }

    /// A nested `<svg>` with no `width`/`height`, or percentages, fills the
    /// enclosing viewport, as a browser draws it.
    /// flip: the nested arm fitting into `declared_pair` again → fails at "48 wide".
    #[test]
    fn a_nested_svg_without_a_size_fills_its_viewport() {
        for nested in [
            r#"<svg viewBox="0 0 24 24">"#,
            r#"<svg width="100%" height="100%" viewBox="0 0 24 24">"#,
        ] {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48" viewBox="0 0 48 48">{nested}<rect width="24" height="24"/></svg></svg>"#
            );
            let (doc, out) = imported(&svg);
            let world = world_box(&doc, shapes(&doc, &out)[0]);
            assert!(
                (world.width() - 48.0).abs() < 1e-6,
                "48 wide: {nested} {world:?}"
            );
        }
    }

    /// A gradient stop offset of `nan` still saves and reloads; the infinities are controls (they clamp).
    ///
    /// flip: removing `.filter(|f| !f.is_nan())` from `stop_of` → fails at the `io::load` assertion.
    #[test]
    fn a_gradient_stop_offset_of_nan_does_not_cost_the_document() {
        let svg = |off: &str| {
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>\
                 <defs><linearGradient id='g'>\
                 <stop offset='{off}' stop-color='#f00'/>\
                 <stop offset='1' stop-color='#00f'/>\
                 </linearGradient></defs>\
                 <rect width='9' height='9' fill='url(#g)'/></svg>"
            )
        };

        let (doc, _) = imported(&svg("nan"));
        let saved = crate::io::save(&doc).expect("a document with a gradient saves");
        crate::io::load(&saved).expect("and opens again — this is the whole finding");

        for (off, want) in [("1e999", 1.0f32), ("-1e999", 0.0)] {
            let (doc, _) = imported(&svg(off));
            let saved = crate::io::save(&doc).expect("saves");
            crate::io::load(&saved).expect("and reloads");
            let got = first_stop_offset(&doc);
            assert_eq!(
                got, want,
                "offset={off} must clamp to {want}, not be dropped"
            );
        }
    }

    /// A descending stop list is clamped up on import (`[0, 0.8, 0.2, 1]` means `[0, 0.8, 0.8, 1]`), not sorted.
    ///
    /// flip: removing the `make_stops_monotonic` call in `Gradients::collect` → fails at stop 2 (`0.2` against `0.8`).
    #[test]
    fn a_descending_stop_list_is_clamped_up_on_import() {
        let svg = "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>\
             <defs><linearGradient id='g'>\
             <stop offset='0' stop-color='#f00'/>\
             <stop offset='0.8' stop-color='#0f0'/>\
             <stop offset='0.2' stop-color='#00f'/>\
             <stop offset='1' stop-color='#fff'/>\
             </linearGradient></defs>\
             <rect width='9' height='9' fill='url(#g)'/></svg>";
        let (doc, _) = imported(svg);
        assert_eq!(
            all_stop_offsets(&doc),
            vec![0.0, 0.8, 0.8, 1.0],
            "the third stop collapses onto the second — SVG's clamp, not a sort"
        );

        let ok = svg.replace("offset='0.2'", "offset='0.9'");
        assert_eq!(all_stop_offsets(&imported(&ok).0), vec![0.0, 0.8, 0.9, 1.0]);
    }

    /// `!important` is stripped before `parse_paint`, and an unreadable `fill` leaves the inherited paint
    /// standing and is reported; `fill='none'` still means unpainted.
    ///
    /// flip: removing the `!important` strip → fails at the first assertion (black against red);
    /// returning the `fill` arm to a plain assignment → fails at "the green survived".
    #[test]
    fn a_paint_this_reader_cannot_parse_leaves_the_inherited_one_and_says_so() {
        let red = |doc: &Document, id: NodeId| match &doc.get(id).unwrap().paint().fills[..] {
            [f] => match f.brush.literal() {
                Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
                other => panic!("expected a solid, got {other:?}"),
            },
            other => panic!("expected exactly one fill, got {}", other.len()),
        };

        let (doc, out) = imported(
            "<svg xmlns='http://www.w3.org/2000/svg'><style>.a{fill:#ff0000 !important;}</style>\
             <rect class='a' width='10' height='10'/></svg>",
        );
        let ids = shapes(&doc, &out);
        assert_eq!(red(&doc, ids[0])[0..3], [0xFF, 0x00, 0x00]);
        assert!(
            out.skipped.is_empty(),
            "nothing was lost, so nothing may be reported: {:?}",
            out.skipped
        );

        let (doc, out) = imported(
            "<svg xmlns='http://www.w3.org/2000/svg'><g fill='#00ff00'>\
             <rect style='fill:var(--brand)' width='10' height='10'/></g></svg>",
        );
        let ids = shapes(&doc, &out);
        let inherited = ids
            .iter()
            .copied()
            .find(|id| !doc.get(*id).unwrap().paint().fills.is_empty())
            .expect("the green survived");
        assert_eq!(red(&doc, inherited)[0..3], [0x00, 0xFF, 0x00]);
        assert!(
            out.skipped.iter().any(|s| s.contains("unreadable")),
            "an unreadable paint has to reach a report list: {:?}",
            out.skipped
        );

        let (doc, out) = imported(
            "<svg xmlns='http://www.w3.org/2000/svg'><g fill='#00ff00'>\
             <rect fill='none' width='10' height='10'/></g></svg>",
        );
        let ids = shapes(&doc, &out);
        assert!(
            ids.iter()
                .all(|id| doc.get(*id).unwrap().paint().fills.is_empty()),
            "`fill='none'` still means no fill, not an unreadable one"
        );
        assert!(
            out.skipped.is_empty(),
            "and it is not a loss to report: {:?}",
            out.skipped
        );
    }

    /// A gradient's stop list is resampled to `MAX_GRADIENT_STOPS` and reported once as approximated;
    /// a gradient under the cap is kept exactly with nothing reported.
    ///
    /// flip: deleting the resample block in `Gradients::collect` → fails at the stop-count assertion (600 against 256).
    #[test]
    fn a_gradients_stop_list_is_bounded_and_says_so() {
        let file = |n: usize| {
            let stops: String = (0..n)
                .map(|i| {
                    format!(
                        "<stop offset='{}' stop-color='#{:02x}0000'/>",
                        i as f64 / (n - 1) as f64,
                        (i * 255 / n) as u8
                    )
                })
                .collect();
            format!(
                "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>\
                 <defs><linearGradient id='g'>{stops}</linearGradient></defs>\
                 <rect width='9' height='9' fill='url(#g)'/></svg>"
            )
        };

        let (doc, out) = imported(&file(600));
        assert_eq!(
            all_stop_offsets(&doc).len(),
            MAX_GRADIENT_STOPS,
            "600 stops must come down to the cap — this is the quantity that is \
             quadratic in the number of shapes"
        );
        assert!(
            out.approximated.iter().any(|s| s.contains("gradient")),
            "and the file must say so: {:?} / {:?}",
            out.approximated,
            out.skipped
        );
        let offs = all_stop_offsets(&doc);
        assert!(
            offs[0] == 0.0 && (offs[MAX_GRADIENT_STOPS - 1] - 1.0).abs() < 1e-6,
            "the resample must span the whole ramp, got {}..{}",
            offs[0],
            offs[MAX_GRADIENT_STOPS - 1]
        );

        let (doc, out) = imported(&file(64));
        assert_eq!(all_stop_offsets(&doc).len(), 64);
        assert!(
            out.approximated.is_empty() && out.skipped.is_empty(),
            "an ordinary gradient must cost nothing to say: {:?} / {:?}",
            out.approximated,
            out.skipped
        );
    }

    /// Every stop offset of the first gradient fill in `doc`, in order.
    fn all_stop_offsets(doc: &Document) -> Vec<f32> {
        fn walk(doc: &Document, id: NodeId, out: &mut Vec<Vec<f32>>) {
            if let Some(n) = doc.get(id) {
                for f in &n.paint().fills {
                    if let Some(crate::Brush::Gradient(g)) = f.brush.literal() {
                        out.push(g.gradient.stops.iter().map(|s| s.offset).collect());
                    }
                }
                for c in n.children() {
                    walk(doc, *c, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(doc, doc.first_page(), &mut out);
        out.into_iter()
            .next()
            .expect("a gradient fill was imported")
    }

    /// The offset of the first stop of the first gradient fill in `doc`.
    fn first_stop_offset(doc: &Document) -> f32 {
        fn walk(doc: &Document, id: NodeId, out: &mut Vec<f32>) {
            if let Some(n) = doc.get(id) {
                for f in &n.paint().fills {
                    if let Some(crate::Brush::Gradient(g)) = f.brush.literal()
                        && let Some(s) = g.gradient.stops.first()
                    {
                        out.push(s.offset);
                    }
                }
                for c in n.children() {
                    walk(doc, *c, out);
                }
            }
        }
        let mut out = Vec::new();
        walk(doc, doc.first_page(), &mut out);
        *out.first().expect("a gradient fill was imported")
    }

    /// A `mask` referencing its own `<mask>` (directly or mutually) terminates through
    /// `MAX_SVG_NESTING` and is reported. A clip member's `clip-path` is never followed.
    ///
    /// flip: raising `MAX_SVG_NESTING` far above the fixture → the test binary dies with `STATUS_STACK_OVERFLOW`, with no assertion message.
    #[test]
    fn a_mask_cycle_stops_rather_than_recursing_forever() {
        let (_, out) = imported(
            "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>\
             <defs><mask id='a'><rect mask='url(#a)' width='9' height='9'/></mask></defs>\
             <rect mask='url(#a)' width='9' height='9' fill='#000'/></svg>",
        );
        assert!(
            out.skipped.iter().any(|s| s == "deeply nested elements"),
            "the cycle is reported, not silently truncated: {:?}",
            out.skipped
        );

        let (_, out) = imported(
            "<svg xmlns='http://www.w3.org/2000/svg' width='10' height='10'>\
             <defs>\
             <mask id='a'><rect mask='url(#b)' width='9' height='9'/></mask>\
             <mask id='b'><rect mask='url(#a)' width='9' height='9'/></mask>\
             </defs>\
             <rect mask='url(#a)' width='9' height='9' fill='#000'/></svg>",
        );
        assert!(
            out.skipped.iter().any(|s| s == "deeply nested elements"),
            "the mutual form too: {:?}",
            out.skipped
        );
    }

    /// `depth` nested `<g>` in an `<svg>`, with one rect at the bottom.
    fn nested(depth: usize) -> String {
        let mut s = String::from(r#"<svg xmlns="http://www.w3.org/2000/svg">"#);
        s.push_str(&"<g>".repeat(depth));
        s.push_str(r#"<rect width="1" height="1"/>"#);
        s.push_str(&"</g>".repeat(depth));
        s.push_str("</svg>");
        s
    }

    /// Runs `f` on a thread with the 1 MiB stack the shipped binary's main thread has, the smallest an import may run on.
    fn on_the_main_threads_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        std::thread::Builder::new()
            .stack_size(1 << 20)
            .spawn(f)
            .expect("spawn")
            .join()
            .expect("the import returned rather than overflowing")
    }

    /// Nesting the parser cannot survive (2,000 `<g>`) is refused with `SvgError::TooDeep` before `roxmltree` sees it.
    ///
    /// flip: removing the `nests_deeper_than` refusal → the test binary dies with `STATUS_STACK_OVERFLOW`.
    #[test]
    fn markup_nested_past_the_parsers_depth_is_refused_before_the_parser() {
        let answer = on_the_main_threads_stack(|| {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            import(&nested(2_000), &mut ids, root, 0, None).map(|_| ())
        });
        assert_eq!(answer, Err(SvgError::TooDeep));
    }

    /// A body repeating an entity that expands 254-fold is refused before the
    /// parser, which would copy the growing text node on every expansion; three
    /// repeats still import, as do Illustrator's namespace entities.
    /// flip: `entities_expand_past`'s body-reference loop counting nothing →
    /// fails at "past the budget" (skipping the check in `import` instead runs
    /// for hours). The byte and expansion caps each refuse this fixture alone.
    #[test]
    fn entities_expanding_past_the_budget_are_refused_before_the_parser() {
        let svg = |repeats: usize| {
            format!(
                "<!DOCTYPE svg [<!ENTITY a \"{}\"><!ENTITY b \"{}\">]>\
                 <svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/>\
                 <text>{}</text></svg>",
                "x".repeat(1_000),
                "&a;".repeat(254),
                "&b;".repeat(repeats)
            )
        };
        let read = |text: &str| {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            import(text, &mut ids, root, 0, None).map(|_| ())
        };
        assert!(entities_expand_past(&svg(3_000)), "past the budget");
        let started = std::time::Instant::now();
        assert_eq!(read(&svg(3_000)), Err(SvgError::TooLarge));
        assert!(started.elapsed().as_secs() < 2, "refused at once");
        assert_eq!(read(&svg(3)), Ok(()), "a small expansion still imports");
        let illustrator = "<!DOCTYPE svg [<!ENTITY ns_svg \"http://www.w3.org/2000/svg\">]>\
                           <svg xmlns=\"&ns_svg;\"><rect width=\"1\" height=\"1\"/></svg>";
        assert_eq!(read(illustrator), Ok(()));
    }

    /// The entity budget weighs the declarations the parser binds: the first of a
    /// redeclared name, a parameter entity, and a doctype behind a comment holding a
    /// lone quote.
    /// flip: `entities_expand_past` keeping the last declaration of a name → fails at
    /// "the first declaration binds".
    #[test]
    fn entity_declarations_are_weighed_as_the_parser_binds_them() {
        let body = "&b;".repeat(3_000);
        let a = "x".repeat(1_000);
        let b = "&a;".repeat(254);
        // The pre-scan first, so a flip fails rather than running the parser for hours.
        let refused = |text: &str| {
            if !entities_expand_past(text) {
                return false;
            }
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            let started = std::time::Instant::now();
            let answer = import(text, &mut ids, root, 0, None).map(|_| ());
            assert!(started.elapsed().as_secs() < 2, "refused at once");
            answer == Err(SvgError::TooLarge)
        };
        let svg = |prefix: &str, subset: &str| {
            format!(
                "{prefix}<!DOCTYPE svg [{subset}]><svg xmlns=\"http://www.w3.org/2000/svg\">\
                 <text>{body}</text></svg>"
            )
        };
        let decls = format!("<!ENTITY a \"{a}\"><!ENTITY b \"{b}\">");
        assert!(
            refused(&svg("", &format!("{decls}<!ENTITY b \"\">"))),
            "the first declaration binds"
        );
        assert!(
            refused(&svg(
                "",
                &format!("<!ENTITY a \"{a}\"><!ENTITY % b \"{b}\">")
            )),
            "a parameter entity binds its name too"
        );
        assert!(
            refused(&svg("", &format!("<!-- <!ENTITY z ' -->{decls}"))),
            "a lone quote in a comment inside the subset"
        );
        assert!(
            refused(&svg("<!-- <!ENTITY b \"\"> ' -->", &decls)),
            "a comment before the doctype declares nothing"
        );
        assert!(
            entities_expand_past(&format!("<!DOCTYPE svg [{decls} %p;]><svg/>")),
            "a subset the prolog reader cannot follow is refused"
        );
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let control = "<!-- it's --><!DOCTYPE svg [<!-- don't --><!ENTITY e \"x\">]>\
                       <svg xmlns=\"http://www.w3.org/2000/svg\"><rect width=\"1\" height=\"1\"/>\
                       <text>&e;</text></svg>";
        assert!(
            import(control, &mut ids, root, 0, None).is_ok(),
            "control: apostrophes in comments and a small entity still import"
        );
    }

    /// A doctype whose comment holds a lone quote no longer hides the nesting after it.
    /// flip: `prolog` without its subset comment arm, with `nests_deeper_than`
    /// answering `false` where `prolog` cannot read → fails at `Err(TooDeep)`.
    #[test]
    fn a_quote_in_a_doctype_comment_does_not_hide_the_nesting() {
        let deep = format!(
            "<!DOCTYPE svg [<!-- ' -->]><svg xmlns=\"http://www.w3.org/2000/svg\">{}{}</svg>",
            "<g>".repeat(2_000),
            "</g>".repeat(2_000)
        );
        let answer = on_the_main_threads_stack(move || {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            import(&deep, &mut ids, root, 0, None).map(|_| ())
        });
        assert_eq!(answer, Err(SvgError::TooDeep));
        assert!(
            !nests_deeper_than(
                r#"<!DOCTYPE svg [<!-- it's -->]><svg><g><g></g></g></svg>"#,
                8
            ),
            "control: shallow content behind the same comment"
        );
    }

    /// At `MAX_XML_DEPTH` the document still imports on the main thread's stack, with what lies past `MAX_SVG_NESTING` skipped and reported.
    ///
    /// flip: `MAX_XML_DEPTH` lowered below the fixture → fails at "at the bound it imports" (`Err(TooDeep)`).
    #[test]
    fn nesting_at_the_bound_still_imports_on_the_main_threads_stack() {
        let skipped = on_the_main_threads_stack(|| {
            let mut ids = IdSource::new(1);
            let root = ids.mint();
            import(&nested(MAX_XML_DEPTH - 1), &mut ids, root, 0, None).map(|out| out.skipped)
        });
        let skipped = skipped.expect("at the bound it imports");
        assert!(
            !skipped.is_empty(),
            "and the builder's own depth bound still reports what it cut"
        );
    }

    /// The depth scan steps over comments, CDATA, PIs, quoted attribute values and self-closed tags,
    /// measures depth not size, and counts an entity holding markup ten times.
    ///
    /// flip: dropping the `ENTITY_DEPTH * entity_depth` term → fails at "an entity holding markup counts ten times".
    #[test]
    fn the_depth_scan_counts_tags_and_nothing_else() {
        let deep = |s: &str| nests_deeper_than(s, 8);
        let noise = r#"<svg><!-- <g><g><g><g><g><g><g><g><g> --><![CDATA[<g><g><g><g><g><g><g><g><g>]]><?pi <g><g><g><g><g><g><g><g><g> ?><rect title="<g><g><g><g><g><g><g><g><g>" data-x='>'/><g/><g/><g/></svg>"#;
        assert!(
            !deep(noise),
            "comments, CDATA, PIs, attribute values and self-closing tags do not nest"
        );
        assert!(deep(&nested(9)), "nine real levels inside an svg do");
        assert!(!deep(&nested(6)), "and six do not");
        let siblings = format!("<svg>{}</svg>", "<g></g>".repeat(20_000));
        assert!(
            !nests_deeper_than(&siblings, 8),
            "control: twenty thousand siblings are shallow"
        );
        let entity = r#"<!DOCTYPE svg [<!ENTITY e "<g><g><g></g></g></g>">]><svg>&e;</svg>"#;
        assert!(
            nests_deeper_than(entity, 8),
            "an entity holding markup counts ten times — three levels read as thirty"
        );
        assert!(
            !nests_deeper_than(r#"<!DOCTYPE svg [<!ENTITY e "plain">]><svg>&e;</svg>"#, 8),
            "an entity holding only text adds nothing"
        );
    }
}
