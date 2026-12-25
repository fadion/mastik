//! `svg_in` against SVG's rules where resvg's suite found the reader drawing
//! differently without a word: each test pins one rule the import now follows.

use mastik_core::kurbo::Point;
use mastik_core::svg_in::{Import, import};
use mastik_core::{Document, FillRule, IdSource, NodeId, Resolved};

/// `body` inside a 200-unit `viewBox`, imported into a fresh document.
fn imported(body: &str) -> (Document, Import) {
    let svg =
        format!("<svg viewBox=\"0 0 200 200\" xmlns=\"http://www.w3.org/2000/svg\">{body}</svg>");
    imported_whole(&svg)
}

/// A whole SVG document, imported into a fresh document.
fn imported_whole(svg: &str) -> (Document, Import) {
    let mut ids = IdSource::new(0x5u64);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let out = import(svg, &mut ids, page, 0, None).expect("the SVG imports");
    doc.apply(&out.tx).expect("the import applies");
    (doc, out)
}

/// Every node under `id`, `id` first, depth first.
fn subtree(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let mut out = vec![id];
    for c in doc.get(id).expect("a node").children() {
        out.extend(subtree(doc, *c));
    }
    out
}

/// The import's one mask node and the outline it clips with.
fn clip_outline(doc: &Document, out: &Import) -> mastik_core::kurbo::BezPath {
    let res = Resolved::rebuild(doc);
    let masks: Vec<NodeId> = subtree(doc, out.root)
        .into_iter()
        .filter(|id| doc.get(*id).is_some_and(|n| n.mask()))
        .collect();
    assert_eq!(masks.len(), 1, "one clip");
    res.mask_path(doc, masks[0])
        .expect("the clip has an outline")
}

/// A five-pointed star whose pentagon is a hole under even-odd.
const STAR: &str = "M 100 15 l 50 160 l -130 -100 l 160 0 l -130 100 z";

/// The star's centre, inside the pentagon, and a point in its top tip.
const CENTRE: Point = Point::new(100.0, 100.0);
const TIP: Point = Point::new(100.0, 40.0);

/// A `clip-rule="evenodd"` clip member clips to the faces even-odd fills: the
/// shape mask reads outlines non-zero, so the star's pentagon must come out a hole.
///
/// flip: `shape` not taking the outline `ClipOutlines::read` gives → fails at the centre.
#[test]
fn an_even_odd_clip_member_clips_its_holes() {
    let (doc, out) = imported(&format!(
        "<clipPath id=\"c\"><path d=\"{STAR}\" clip-rule=\"evenodd\"/></clipPath>\
         <rect width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>"
    ));
    let clip = clip_outline(&doc, &out);
    assert!(FillRule::NonZero.contains(&clip, TIP), "the tip is kept");
    assert!(
        !FillRule::NonZero.contains(&clip, CENTRE),
        "the pentagon is clipped away"
    );
}

/// `n` bars crossing `n` others, as one path's subpaths.
fn bars(n: usize) -> String {
    (0..n)
        .map(|i| i * 10 + 3)
        .map(|at| format!("M0 {at}h1000v4h-1000zM{at} 0v1000h4v-1000z"))
        .collect()
}

/// An even-odd clip past the work its faces may take keeps its own outline and is
/// reported; one inside it is worked out once however many elements name it, and
/// subpaths that do not overlap cost nothing worth counting.
///
/// flip: `ClipOutlines::spend` always answering `true` → the hundred bars never finish.
/// flip: `ClipOutlines::read` not keeping what it read → fails at "once for all".
#[test]
fn an_even_odd_clip_has_a_bound() {
    let clipped = |d: &str, uses: usize| {
        let rect = "<rect width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>".repeat(uses);
        imported(&format!(
            "<clipPath id=\"c\"><path clip-rule=\"evenodd\" d=\"{d}\"/></clipPath>{rect}"
        ))
        .1
        .approximated
    };
    assert_eq!(
        clipped(&bars(100), 50),
        vec!["clip-rule (too many crossings)"]
    );
    assert!(clipped(&bars(12), 50).is_empty(), "once for all");
    let squares: String = (0..2_000)
        .map(|i| format!("M{} {}h5v5h-5z", i % 50 * 10, i / 50 * 10))
        .collect();
    assert!(clipped(&squares, 1).is_empty(), "disjoint squares");
}

/// A clip whose signed areas cancel still encloses something: subpaths wound
/// against each other, and one crossing itself into two halves.
///
/// flip: `ClipOutlines::outline` not splitting a cancelling subpath → fails at the
/// bow-tie, which has no outline.
#[test]
fn a_clip_whose_areas_cancel_still_clips() {
    for (d, inside, outside) in [
        ("M0 0h10v10h-10zM20 0v10h10v-10z", (25.0, 5.0), (15.0, 5.0)),
        ("M0 0L10 10L10 0L0 10Z", (8.0, 5.0), (5.0, 8.0)),
    ] {
        let (doc, out) = imported(&format!(
            "<clipPath id=\"c\"><path d=\"{d}\"/></clipPath>\
             <rect id=\"target\" width=\"30\" height=\"10\" clip-path=\"url(#c)\"/>"
        ));
        let target = named(&doc, &out, "target");
        assert!(doc.shown_through(target), "{d}: the rect is drawn");
        let clip = clip_outline(&doc, &out);
        let has = |p: (f64, f64)| FillRule::NonZero.contains(&clip, Point::new(p.0, p.1));
        assert!(has(inside) && !has(outside), "{d}: clipped to its shape");
    }
}

/// A walk that builds nothing is bounded as one that builds is: ten thousand
/// `<desc/>` copied through doubling `<use>`s stop, and say so.
///
/// flip: `Builder::visit` charging nothing → fails at the note.
#[test]
fn a_walk_over_nothing_has_a_bound() {
    let levels: String = (0..9)
        .map(|i| {
            format!(
                "<g id=\"g{i}\">{}</g>",
                format!("<use href=\"#g{}\"/>", i + 1).repeat(2)
            )
        })
        .collect();
    let (_, out) = imported(&format!(
        "<defs>{levels}<g id=\"g9\">{}</g></defs><use href=\"#g0\"/>",
        "<desc/>".repeat(10_000)
    ));
    assert_eq!(out.skipped, vec!["too many elements"]);
}

/// `clip-rule` inherits through the document tree, from the `<clipPath>` or a
/// group round it; `fill-rule` inside a clip counts for nothing.
///
/// flip: the clip-rule lookup reading `el` alone → fails at the inherited case.
#[test]
fn a_clip_rule_inherits_and_a_fill_rule_does_not_count() {
    for (body, hole) in [
        (
            format!(
                "<g clip-rule=\"evenodd\"><clipPath id=\"c\"><path d=\"{STAR}\"/></clipPath></g>"
            ),
            true,
        ),
        (
            format!("<clipPath id=\"c\" clip-rule=\"evenodd\"><path d=\"{STAR}\"/></clipPath>"),
            true,
        ),
        (
            format!("<clipPath id=\"c\"><path d=\"{STAR}\" fill-rule=\"evenodd\"/></clipPath>"),
            false,
        ),
    ] {
        let (doc, out) = imported(&format!(
            "{body}<rect width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>"
        ));
        let clip = clip_outline(&doc, &out);
        assert_eq!(
            !FillRule::NonZero.contains(&clip, CENTRE),
            hole,
            "{body}: the centre is a hole"
        );
    }
}

/// A clip that encloses nothing — no members, hidden ones, a line, an empty
/// path, members SVG does not allow (`<g>`, a `<use>` of a group or symbol) —
/// clips its element away, so the element is hidden rather than drawn unclipped.
///
/// flip: `masked` not hiding an empty clip's element → fails at every case.
#[test]
fn a_clip_enclosing_nothing_hides_its_element() {
    let r = "<rect x=\"20\" y=\"20\" width=\"160\" height=\"160\"/>";
    for members in [
        String::new(),
        format!("<path d=\"{STAR}\" visibility=\"hidden\"/>"),
        format!("<path d=\"{STAR}\" display=\"none\"/>"),
        "<line x1=\"10\" y1=\"10\" x2=\"20\" y2=\"20\"/>".to_string(),
        "<path d=\"\"/>".to_string(),
        format!("<g>{r}</g>"),
        "<use href=\"#s\"/>".to_string(),
        "<use href=\"#g\"/>".to_string(),
        "<use href=\"#shape\" display=\"none\"/>".to_string(),
        "<path clip-rule=\"evenodd\" d=\"M0 0h9v9h-9zM0 0h9v9h-9z\"/>".to_string(),
    ] {
        let (doc, out) = imported(&format!(
            "<symbol id=\"s\">{r}</symbol><defs><g id=\"g\">{r}</g>\
             <path id=\"shape\" d=\"{STAR}\"/></defs>\
             <clipPath id=\"c\">{members}</clipPath>\
             <rect id=\"target\" width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>"
        ));
        let shown: Vec<NodeId> = subtree(&doc, out.root)
            .into_iter()
            .filter(|id| doc.shown_through(*id))
            .filter(|id| doc.get(*id).is_some_and(|n| n.name() == "target"))
            .collect();
        assert!(shown.is_empty(), "{members:?}: the clipped rect is hidden");
    }
    // The fixture shows the rect when the clip does enclose something.
    let (doc, out) = imported(&format!(
        "<clipPath id=\"c\">{r}</clipPath>\
         <rect id=\"target\" width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>"
    ));
    assert!(
        subtree(&doc, out.root)
            .into_iter()
            .any(|id| doc.shown_through(id) && doc.get(id).is_some_and(|n| n.name() == "target")),
        "a clip with a member shows its element"
    );
}

/// A clip on a clip member, or on the `<clipPath>` itself, is reported: the
/// model's shape mask holds one union of outlines.
#[test]
fn a_clip_inside_a_clip_is_reported() {
    let circle = "<clipPath id=\"o\"><circle cx=\"100\" cy=\"100\" r=\"60\"/></clipPath>";
    for (clip, note) in [
        (
            format!("<clipPath id=\"c\"><path d=\"{STAR}\" clip-path=\"url(#o)\"/></clipPath>"),
            "clip-path inside a clipPath",
        ),
        (
            format!("<clipPath id=\"c\" clip-path=\"url(#o)\"><path d=\"{STAR}\"/></clipPath>"),
            "clip-path on a clipPath",
        ),
    ] {
        let (_, out) = imported(&format!(
            "{circle}{clip}<rect width=\"200\" height=\"200\" clip-path=\"url(#c)\"/>"
        ));
        assert!(
            out.skipped.iter().any(|s| s == note),
            "{clip}: {:?}",
            out.skipped
        );
    }
}

/// The node the import named `name` (its element's `id`).
fn named(doc: &Document, out: &Import, name: &str) -> NodeId {
    subtree(doc, out.root)
        .into_iter()
        .find(|id| doc.get(*id).is_some_and(|n| n.name() == name))
        .unwrap_or_else(|| panic!("a node named {name}"))
}

/// Geometry lengths read CSS's units: absolute ones at 96 px to the inch, `em`
/// and `ex` of the element's font size, and a percentage of the nearest
/// viewport along the attribute's own axis.
///
/// flip: `length` not reading `em` → fails at the `em` rect, which is not built.
#[test]
fn geometry_reads_css_units() {
    let (doc, out) = imported(
        "<g font-size=\"20\">\
         <rect id=\"em\" x=\"1em\" y=\"2ex\" width=\"2em\" height=\"1ex\"/></g>\
         <rect id=\"mm\" x=\"25.4mm\" y=\"1in\" width=\"12pt\" height=\"1pc\"/>\
         <svg viewBox=\"0 0 100 50\" width=\"100\" height=\"50\">\
         <rect id=\"pc\" x=\"10%\" y=\"10%\" width=\"50%\" height=\"50%\"/></svg>\
         <ellipse id=\"auto\" cx=\"100\" cy=\"100\" ry=\"30\"/>",
    );
    let res = Resolved::rebuild(&doc);
    let bounds = |name: &str| {
        let b = res.world_bounds(named(&doc, &out, name)).expect("bounds");
        [b.x0, b.y0, b.width(), b.height()].map(|v| (v * 1000.0).round() / 1000.0)
    };
    assert_eq!(bounds("em"), [20.0, 20.0, 40.0, 10.0], "em and ex");
    assert_eq!(bounds("mm"), [96.0, 96.0, 16.0, 16.0], "absolute units");
    assert_eq!(
        bounds("pc"),
        [10.0, 5.0, 50.0, 25.0],
        "percentages per axis"
    );
    assert_eq!(
        bounds("auto"),
        [70.0, 70.0, 60.0, 60.0],
        "a missing rx is ry"
    );
}

/// Stroke lengths read the same units, and a dash list with a negative value or
/// a zero total is `none`.
///
/// flip: `dash_lengths` clamping a negative entry to zero → fails at the negative list.
#[test]
fn stroke_lengths_read_css_units() {
    let (doc, out) = imported(
        "<g font-size=\"10\" stroke=\"black\">\
         <path id=\"a\" d=\"M0 0H100\" stroke-width=\"10%\" stroke-dasharray=\"2em 1em\" \
          stroke-dashoffset=\"1in\"/>\
         <path id=\"b\" d=\"M0 0H100\" stroke-dasharray=\"20 40 -20\"/>\
         <path id=\"c\" d=\"M0 0H100\" stroke-dasharray=\"0 0\"/></g>",
    );
    let stroke = |name: &str| {
        let n = doc.get(named(&doc, &out, name)).expect("the path");
        n.paint().strokes[0].value.clone()
    };
    let a = stroke("a");
    assert!(
        (a.width - 20.0).abs() < 1e-9,
        "10% of a 200 square: {}",
        a.width
    );
    assert_eq!(a.dashes, vec![20.0, 10.0]);
    assert!((a.dash_offset - 96.0).abs() < 1e-9);
    assert!(stroke("b").dashes.is_empty(), "a negative dash");
    assert!(stroke("c").dashes.is_empty(), "a zero total");
}

/// The colour a node's first fill paints, as 8-bit RGBA.
fn fill_rgba(doc: &Document, out: &Import, name: &str) -> [u8; 4] {
    let n = doc.get(named(doc, out, name)).expect("the node");
    match n.paint().fills[0].value.brush.literal() {
        Some(mastik_core::Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
        other => panic!("{name}: a solid fill, not {other:?}"),
    }
}

/// The cascade's details: `!important` outranks specificity and an inline
/// declaration, comments round a `style` declaration are not part of it, and a
/// `<style>` of another `type` is not CSS.
///
/// flip: `Css::ranked_declaration` ranking by specificity alone → fails at the
/// important rule.
#[test]
fn the_cascade_reads_important_comments_and_type() {
    let (doc, out) = imported(
        "<style>#a { fill: #008000 !important } #a { fill: red } \
         .b { fill: #008000 !important }</style>\
         <style type=\"text/x-other\">#d { fill: red }</style>\
         <rect id=\"a\" width=\"9\" height=\"9\"/>\
         <rect id=\"b\" class=\"b\" width=\"9\" height=\"9\" style=\"fill: red\"/>\
         <rect id=\"c\" width=\"9\" height=\"9\" style=\"/*x*/fill:#008000/*y*/\"/>\
         <rect id=\"d\" width=\"9\" height=\"9\" fill=\"#008000\"/>",
    );
    for name in ["a", "b", "c", "d"] {
        assert_eq!(fill_rgba(&doc, &out, name), [0, 128, 0, 255], "{name}");
    }
}

/// `currentColor` inherits as the keyword, so a descendant's `color` repaints
/// it, and it reaches a `url()` fallback and a stop.
///
/// flip: `resolve` not repainting a `currentColor` fill on a new `color` → fails
/// at the nested rect.
#[test]
fn current_color_inherits_as_a_keyword() {
    let (doc, out) = imported(
        "<g fill=\"currentColor\"><g color=\"#008000\">\
         <rect id=\"nested\" width=\"9\" height=\"9\"/></g></g>\
         <rect id=\"fallback\" width=\"9\" height=\"9\" color=\"#008000\" \
          fill=\"url(#missing) currentColor\"/>\
         <rect id=\"lower\" width=\"9\" height=\"9\" color=\"#008000\" fill=\"currentcolor\"/>",
    );
    assert_eq!(fill_rgba(&doc, &out, "lower"), [0, 128, 0, 255]);
    assert_eq!(fill_rgba(&doc, &out, "nested"), [0, 128, 0, 255]);
    assert_eq!(fill_rgba(&doc, &out, "fallback"), [0, 128, 0, 255]);
}

/// Opacities read percentages, and the legacy comma colours follow CSS Color 4:
/// a percentage alpha, a clamped saturation, and no mixing of numbers and
/// percentages among the channels.
///
/// flip: `parse_opacity` reading the number alone → fails at the opacity.
#[test]
fn opacities_and_legacy_colours_read_css_color_4() {
    let (doc, out) = imported(
        "<rect id=\"o\" width=\"9\" height=\"9\" opacity=\"50%\" fill-opacity=\"50%\"/>\
         <rect id=\"rgba\" width=\"9\" height=\"9\" fill=\"rgba(0, 128, 0, 50%)\"/>\
         <rect id=\"hsl\" width=\"9\" height=\"9\" fill=\"hsl(120, 200%, 25%)\"/>\
         <rect id=\"mixed\" width=\"9\" height=\"9\" fill=\"rgba(0, 50%, 0, 0.5)\"/>",
    );
    let o = doc.get(named(&doc, &out, "o")).expect("the rect");
    assert!((o.opacity() - 0.5).abs() < 1e-6, "opacity 50%");
    assert_eq!(fill_rgba(&doc, &out, "o")[3], 128, "fill-opacity 50%");
    assert_eq!(fill_rgba(&doc, &out, "rgba"), [0, 128, 0, 128]);
    assert_eq!(
        fill_rgba(&doc, &out, "hsl"),
        [0, 128, 0, 255],
        "saturation clamps"
    );
    assert_eq!(
        fill_rgba(&doc, &out, "mixed"),
        [0, 0, 0, 255],
        "a mixed rgba does not read, leaving black"
    );
}

/// A legacy comma `hsl()` reads its hue in any of CSS's angle units.
///
/// flip: `legacy_color` reading `deg` alone → fails at the `turn` hue.
#[test]
fn a_legacy_hsl_hue_reads_every_angle_unit() {
    let (doc, out) = imported(
        "<rect id=\"deg\" width=\"9\" height=\"9\" fill=\"hsl(120deg, 100%, 25%)\"/>\
         <rect id=\"turn\" width=\"9\" height=\"9\" fill=\"hsl(0.3333333turn, 100%, 25%)\"/>\
         <rect id=\"grad\" width=\"9\" height=\"9\" fill=\"hsl(133.33333grad, 100%, 25%)\"/>\
         <rect id=\"rad\" width=\"9\" height=\"9\" fill=\"hsl(2.0943951rad, 100%, 25%)\"/>",
    );
    for unit in ["deg", "turn", "grad", "rad"] {
        assert_eq!(fill_rgba(&doc, &out, unit), [0, 128, 0, 255], "{unit}");
    }
}

/// A `<symbol>`'s `viewBox` fits into the `<use>`'s size, its own opacity
/// applies, and a viewport set apart from the enclosing one clips.
///
/// flip: `symbol` leaving out the `viewBox` fit → fails at the fitted bounds.
#[test]
fn a_symbol_fits_its_view_box_and_clips_its_viewport() {
    let (doc, out) = imported(
        "<symbol id=\"s\" viewBox=\"0 0 10 10\" opacity=\"0.5\">\
         <rect id=\"r\" x=\"-5\" y=\"0\" width=\"10\" height=\"10\"/></symbol>\
         <use href=\"#s\" x=\"20\" y=\"30\" width=\"100\" height=\"100\"/>",
    );
    let res = Resolved::rebuild(&doc);
    let r = res.world_bounds(named(&doc, &out, "r")).expect("bounds");
    assert_eq!(
        [r.x0, r.y0, r.width(), r.height()],
        [-30.0, 30.0, 100.0, 100.0],
        "the viewBox scaled by ten into the use's box"
    );
    let symbol = doc.get(named(&doc, &out, "s")).expect("the symbol's group");
    assert!(
        (symbol.opacity() - 0.5).abs() < 1e-6,
        "the symbol's opacity"
    );
    // In the use's own space, past its `x`/`y`.
    let clip = clip_outline(&doc, &out);
    assert!(FillRule::NonZero.contains(&clip, Point::new(5.0, 5.0)));
    assert!(
        !FillRule::NonZero.contains(&clip, Point::new(-5.0, 5.0)),
        "the viewport clips the rect's left half"
    );
}

/// A picture aligned off centre, or asked to scale pixelated, is reported: the
/// model centres every fit and smooths every picture.
#[test]
fn image_alignment_and_rendering_are_reported() {
    let png = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNkYAAAAAYAAjCB0C8AAAAASUVORK5CYII=";
    let mut ids = IdSource::new(0x5u64);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let svg = format!(
        "<svg viewBox=\"0 0 200 200\" xmlns=\"http://www.w3.org/2000/svg\">\
         <image href=\"{png}\" width=\"20\" height=\"10\" preserveAspectRatio=\"xMinYMin\" \
          image-rendering=\"optimizeSpeed\"/></svg>"
    );
    let mut sink = OnePicture;
    let out = import(&svg, &mut ids, page, 0, Some(&mut sink)).expect("the SVG imports");
    doc.apply(&out.tx).expect("the import applies");
    for note in [
        "image (aligned off centre)",
        "image-rendering (drawn smooth)",
    ] {
        assert!(
            out.approximated.iter().any(|s| s == note),
            "{note}: {:?}",
            out.approximated
        );
    }
}

/// A sink that places any picture as one 1 × 1 embedded PNG.
struct OnePicture;

impl mastik_core::image::ImageSink for OnePicture {
    fn place(
        &mut self,
        bytes: Vec<u8>,
        format: mastik_core::image::ImageFormat,
    ) -> Option<(mastik_core::image::ImageId, mastik_core::image::ImageEntry)> {
        Some((
            mastik_core::image::ImageId("one".to_string()),
            mastik_core::image::ImageEntry {
                source: mastik_core::image::ImageSource::Embedded(bytes.into()),
                format,
                width: 1,
                height: 1,
            },
        ))
    }
}

/// An element of another XML namespace is not drawn, and a `systemLanguage`
/// outside a `<switch>`, drawn whatever it names, is reported.
///
/// flip: `node_ignoring` not refusing a foreign namespace → fails at the red rect.
#[test]
fn foreign_elements_and_languages() {
    let (doc, out) = imported(
        "<g xmlns:x=\"http://www.example.org/notsvg\">\
         <x:rect id=\"red\" width=\"9\" height=\"9\"/></g>\
         <rect id=\"ru\" width=\"9\" height=\"9\" systemLanguage=\"ru-RU\"/>",
    );
    assert!(
        subtree(&doc, out.root)
            .into_iter()
            .all(|id| doc.get(id).is_some_and(|n| n.name() != "red")),
        "the foreign rect is not built"
    );
    assert_eq!(
        out.approximated,
        vec!["systemLanguage (drawn for every language)"]
    );
}

/// The box of the node named `name`, to a thousandth.
fn boxed(doc: &Document, out: &Import, name: &str) -> [f64; 4] {
    let b = Resolved::rebuild(doc)
        .world_bounds(named(doc, out, name))
        .expect("bounds");
    [b.x0, b.y0, b.width(), b.height()].map(|v| (v * 1000.0).round() / 1000.0)
}

/// Numbers joined by their sign or a second decimal point are split, in a transform
/// and in a point list; an exponent's sign stays in its number.
///
/// flip: `transform::values` splitting at spaces and commas alone → fails at "sign".
#[test]
fn joined_numbers_are_split() {
    let r = "width=\"10\" height=\"10\"";
    let (doc, out) = imported(&format!(
        "<rect id=\"sign\" {r} transform=\"translate(10-5)\"/>\
         <rect id=\"matrix\" {r} transform=\"matrix(1 0 0-1 0 24)\"/>\
         <rect id=\"dot\" {r} transform=\"translate(1.5.5)\"/>\
         <rect id=\"exp\" {r} transform=\"translate(1e1,5e-1)\"/>\
         <polygon id=\"points\" points=\"0,0 10-5 20,0\"/>"
    ));
    assert_eq!(boxed(&doc, &out, "sign"), [10.0, -5.0, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "matrix"), [0.0, 14.0, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "dot"), [1.5, 0.5, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "exp"), [10.0, 0.5, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "points"), [0.0, -5.0, 20.0, 5.0]);
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
}

/// A transform's percentages and `em` read, as do the 3D functions that stay in the
/// plane; one with an argument that does not read is dropped whole and reported,
/// never applied with the next argument in its place.
///
/// flip: `parse_transform` keeping the factors before the unread one → fails at the
/// second bad list.
#[test]
fn a_transform_reads_whole_or_not_at_all() {
    let r = "width=\"10\" height=\"10\"";
    let (doc, out) = imported(&format!(
        "<rect id=\"pc\" {r} style=\"transform: translate(-50%, 10px)\"/>\
         <g font-size=\"20\"><rect id=\"em\" {r} style=\"transform: translate(1em, 5px)\"/></g>\
         <rect id=\"flat\" {r} style=\"transform: translate3d(10px, 0, 0) rotateZ(90deg) scale(50%)\"/>"
    ));
    assert_eq!(boxed(&doc, &out, "pc"), [-100.0, 10.0, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "em"), [20.0, 5.0, 10.0, 10.0]);
    assert_eq!(boxed(&doc, &out, "flat"), [5.0, 0.0, 5.0, 5.0]);
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
    for bad in [
        "translate(1rem, 5px)",
        "translate(5px) rotateX(9deg)",
        "scale(2",
    ] {
        let (doc, out) = imported(&format!(
            "<rect id=\"bad\" {r} style=\"transform: {bad}\"/>"
        ));
        assert_eq!(boxed(&doc, &out, "bad"), [0.0, 0.0, 10.0, 10.0], "{bad}");
        assert_eq!(out.skipped, vec!["transform (unreadable)"], "{bad}");
    }
}

/// `transform-box: fill-box` turns a shape about its own box, a mask on it with it; a
/// group's box is not known, so that is reported.
///
/// flip: `transform_of` reading every origin against the viewport → fails at "turned".
#[test]
fn a_transform_box_is_the_shapes_own() {
    let turn = "transform-box:fill-box;transform-origin:center;transform:rotate(90deg)";
    let (doc, out) = imported(&format!(
        "<clipPath id=\"c\"><rect id=\"clip\" x=\"10\" y=\"10\" width=\"40\" height=\"5\"/></clipPath>\
         <rect id=\"turned\" x=\"10\" y=\"10\" width=\"40\" height=\"20\" style=\"{turn}\"/>\
         <rect x=\"10\" y=\"10\" width=\"40\" height=\"20\" style=\"{turn}\" clip-path=\"url(#c)\"/>"
    ));
    assert_eq!(boxed(&doc, &out, "turned"), [20.0, 0.0, 20.0, 40.0]);
    assert_eq!(
        boxed(&doc, &out, "clip"),
        [35.0, 0.0, 5.0, 40.0],
        "its clip"
    );
    assert!(out.approximated.is_empty(), "{:?}", out.approximated);
    let (_, out) = imported(&format!(
        "<g style=\"{turn}\"><rect width=\"9\" height=\"9\"/></g>"
    ));
    assert_eq!(out.approximated, vec!["transform-box"]);
}

/// `preserveAspectRatio` places, covers or stretches a `viewBox`, on a `<symbol>` and
/// on the root alike, and a `<use>` with a side of zero draws nothing.
///
/// flip: `fit_view` centring whatever `aspect_ratio` answers → fails at "xMinYMin".
#[test]
fn a_view_box_fits_as_its_aspect_ratio_says() {
    for (aspect, want) in [
        ("", [50.0, 0.0, 100.0, 100.0]),
        ("xMinYMin meet", [0.0, 0.0, 100.0, 100.0]),
        ("xMaxYMid", [100.0, 0.0, 100.0, 100.0]),
        ("xMidYMax slice", [0.0, -100.0, 200.0, 200.0]),
        ("none", [0.0, 0.0, 200.0, 100.0]),
        ("nonsense slice", [50.0, 0.0, 100.0, 100.0]),
    ] {
        let view = format!("viewBox=\"0 0 10 10\" preserveAspectRatio=\"{aspect}\"");
        let r = "<rect id=\"r\" width=\"10\" height=\"10\"/>";
        let (doc, out) = imported(&format!(
            "<symbol id=\"s\" {view}>{r}</symbol><use href=\"#s\" width=\"200\" height=\"100\"/>"
        ));
        assert_eq!(boxed(&doc, &out, "r"), want, "{aspect:?} on a symbol");
        let (doc, out) = imported_whole(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"200\" height=\"100\" {view}>{r}</svg>"
        ));
        assert_eq!(boxed(&doc, &out, "r"), want, "{aspect:?} on the root");
        let cut = aspect == "xMidYMax slice";
        assert_eq!(out.approximated.len(), usize::from(cut), "{aspect:?}");
    }
    let (_, out) = imported(
        "<symbol id=\"s\"><rect width=\"9\" height=\"9\"/></symbol><use href=\"#s\" width=\"0\"/>",
    );
    assert_eq!(out.shapes, 0, "a zero width");
}

/// The root's `transform` turns the drawing about the centre of its viewport, or
/// about its `transform-origin`.
///
/// flip: `root_transform` defaulting the origin to the corner → fails at the centre.
#[test]
fn the_root_svg_turns_about_its_centre() {
    let root = |style: &str| {
        let (doc, out) = imported_whole(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"48\" height=\"48\" \
             viewBox=\"0 0 24 24\" transform=\"rotate(90)\" style=\"{style}\">\
             <rect id=\"r\" width=\"12\" height=\"6\"/></svg>"
        ));
        boxed(&doc, &out, "r")
    };
    assert_eq!(root(""), [36.0, 0.0, 12.0, 24.0], "the centre");
    assert_eq!(root("transform-origin: 0 0"), [-12.0, 0.0, 12.0, 24.0]);
}

/// The root's CSS background is a rect over its viewport, beneath everything; one that
/// is no plain colour is reported, and an attribute of that name is not CSS.
///
/// flip: `background` reading `property` → fails at the attribute.
#[test]
fn the_root_svgs_background_is_drawn() {
    let root = |attrs: &str| {
        imported_whole(&format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"40\" height=\"20\" \
             viewBox=\"-10 -10 20 10\" {attrs}><rect id=\"r\" width=\"9\" height=\"9\"/></svg>"
        ))
    };
    let (doc, out) = root("style=\"background-color: rgb(0, 128, 0)\"");
    assert_eq!(boxed(&doc, &out, "Background"), [0.0, 0.0, 40.0, 20.0]);
    assert_eq!(fill_rgba(&doc, &out, "Background"), [0, 128, 0, 255]);
    let bottom = doc.get(out.root).expect("the root").children()[0];
    assert_eq!(bottom, named(&doc, &out, "Background"));
    assert_eq!(out.shapes, 1, "a ground is no shape of the drawing's");
    assert_eq!(
        root("style=\"background: url(a.png)\"").1.skipped,
        vec!["background"]
    );
    let (doc, out) = root("background=\"red\"");
    assert_eq!(doc.get(out.root).expect("the root").children().len(), 1);
}

/// A `<symbol>`'s own `display: none` does not hide what a `<use>` copies of it.
///
/// flip: `chrome` reading a symbol's `display` → fails at the opacity one.
#[test]
fn a_used_symbol_is_displayed() {
    for style in ["display:none", "display:none;opacity:0.5"] {
        let (doc, out) = imported(&format!(
            "<symbol id=\"s\" style=\"{style}\"><rect id=\"r\" width=\"9\" height=\"9\"/></symbol>\
             <use href=\"#s\"/>"
        ));
        assert!(doc.shown_through(named(&doc, &out, "r")), "{style}");
    }
}

/// A group clipped and masked is wrapped for one of them wherever they are named: two
/// masks in one group would be two runs, the first unmasking nothing.
///
/// flip: `masked` asking `has_attribute` for the other → fails at the style.
#[test]
fn a_clip_and_a_mask_in_css_both_apply() {
    for both in [
        "clip-path=\"url(#c)\" mask=\"url(#m)\"",
        "style=\"clip-path:url(#c);mask:url(#m)\"",
    ] {
        let (doc, out) = imported(&format!(
            "<clipPath id=\"c\"><rect width=\"9\" height=\"9\"/></clipPath>\
             <mask id=\"m\"><rect width=\"9\" height=\"9\" fill=\"white\"/></mask>\
             <g {both}><rect width=\"20\" height=\"20\"/></g>"
        ));
        for id in subtree(&doc, out.root) {
            let children = doc.get(id).expect("a node").children();
            let masks = children
                .iter()
                .filter(|c| doc.get(**c).is_some_and(|n| n.mask()));
            assert!(masks.count() <= 1, "{both}: one mask a group");
        }
    }
}

/// `!important` wins inside its own block too, however it is spaced or cased.
///
/// flip: `ranked_declaration` answering the last declaration → fails at "own".
#[test]
fn important_wins_inside_its_own_block() {
    let (doc, out) = imported(
        "<rect id=\"own\" width=\"9\" height=\"9\" style=\"fill:#008000 !important; fill:red\"/>\
         <rect id=\"spaced\" width=\"9\" height=\"9\" style=\"fill: #008000 ! Important\"/>\
         <rect id=\"last\" width=\"9\" height=\"9\" style=\"fill:red; fill:#008000\"/>",
    );
    for name in ["own", "spaced", "last"] {
        assert_eq!(fill_rgba(&doc, &out, name), [0, 128, 0, 255], "{name}");
    }
}

/// A subpath of no length draws the dot its round or square caps make, whichever
/// element spells it; under butt caps it draws nothing and is left alone.
///
/// flip: `shape` not calling `with_dots` → fails at the first.
#[test]
fn a_line_of_no_length_draws_its_caps() {
    let width = |shape: &str, cap: &str| {
        let (doc, out) = imported(&format!(
            "<g stroke=\"black\" stroke-width=\"2\" stroke-linecap=\"{cap}\">{shape}</g>"
        ));
        let dot = subtree(&doc, out.root)
            .into_iter()
            .last()
            .expect("the shape");
        let path = mastik_core::geometry::local_path(doc.get(dot).expect("a node").kind());
        path.map_or(0.0, |p| p.control_box().width())
    };
    for shape in [
        "<path d=\"M12 17L12 17\"/>",
        "<path d=\"M12 17h0z\"/>",
        "<polyline points=\"12,17 12,17\"/>",
        "<line x1=\"12\" y1=\"17\" x2=\"12\" y2=\"17\"/>",
    ] {
        assert!((width(shape, "round") - 0.02).abs() < 1e-9, "{shape}");
        assert!((width(shape, "square") - 0.02).abs() < 1e-9, "{shape}");
        assert_eq!(width(shape, "butt"), 0.0, "{shape}");
    }
}

/// A `<mask>`'s own region clips its contents when it cuts any, and adds nothing when
/// it holds them; a share of a group's box, which is not known, is reported.
///
/// flip: `mask_region` never clipping → fails at the user-space half.
#[test]
fn a_mask_is_cut_to_its_region() {
    let clip = |region: &str, el: &str| {
        let (doc, out) = imported(&format!(
            "<mask id=\"m\" {region}><rect width=\"100\" height=\"100\" fill=\"white\"/></mask>{el}"
        ));
        let clip = subtree(&doc, out.root)
            .into_iter()
            .find(|id| doc.get(*id).is_some_and(|n| n.name() == "Clip"))
            .map(|_| boxed(&doc, &out, "Clip"));
        (clip, out.approximated)
    };
    let user = "maskUnits=\"userSpaceOnUse\" x=\"0\" y=\"0\" height=\"100\"";
    let rect = "<rect width=\"100\" height=\"50\" mask=\"url(#m)\"/>";
    let half = clip(&format!("{user} width=\"50\""), rect);
    assert_eq!(half, (Some([0.0, 0.0, 50.0, 100.0]), vec![]), "user space");
    let whole = clip(&format!("{user} width=\"100\""), rect);
    assert_eq!(whole, (None, vec![]), "a region that holds the contents");
    let share = clip("x=\"25%\" width=\"0.5\"", rect);
    assert_eq!(share.0, Some([25.0, -5.0, 50.0, 60.0]), "of the box");
    let inside = "<g mask=\"url(#m)\"><rect width=\"100\" height=\"50\"/></g>";
    let group = clip("width=\"0.5\"", inside);
    assert_eq!(group, (None, vec!["mask (region)".to_string()]));
}

/// A ramp whose stops change colour and opacity together mixes the two apart, as SVG
/// does; one that changes either alone keeps the model's own mix.
///
/// flip: `Gradients::collect` never setting the alpha space → fails at the middle.
#[test]
fn a_ramp_of_colour_and_opacity_mixes_as_svg_does() {
    use mastik_core::peniko::InterpolationAlphaSpace;
    let ramp = |stops: &str| {
        let (doc, out) = imported(&format!(
            "<linearGradient id=\"g\">{stops}</linearGradient>\
             <rect id=\"r\" width=\"9\" height=\"9\" fill=\"url(#g)\"/>"
        ));
        let n = doc.get(named(&doc, &out, "r")).expect("the rect");
        match n.paint().fills[0].value.brush.literal() {
            Some(mastik_core::Brush::Gradient(g)) => g.gradient.clone(),
            other => panic!("a gradient, not {other:?}"),
        }
    };
    let both =
        ramp("<stop offset=\"0\" stop-color=\"white\" stop-opacity=\"0\"/><stop offset=\"1\"/>");
    let mid = mastik_core::image::ramp_at(&both, 0.5).to_rgba8();
    assert_eq!(mid.to_u8_array(), [128, 128, 128, 128]);
    let fade = ramp("<stop offset=\"0\" stop-opacity=\"0\"/><stop offset=\"1\"/>");
    assert_eq!(
        fade.interpolation_alpha_space,
        InterpolationAlphaSpace::Premultiplied
    );
}

/// Definitions written beside the shapes using them, outside `<defs>`, are read by id
/// and not reported as skipped.
///
/// flip: `node_ignoring`'s `defines` without `linearGradient` → fails at the skips.
#[test]
fn definitions_outside_defs_are_not_skips() {
    let (doc, out) = imported(
        "<linearGradient id=\"l\"><stop offset=\"1\" stop-color=\"red\"/></linearGradient>\
         <radialGradient id=\"r\"><stop offset=\"1\" stop-color=\"red\"/></radialGradient>\
         <filter id=\"f\"><feGaussianBlur stdDeviation=\"2\"/></filter>\
         <marker id=\"m\"><path d=\"M0 0L9 9\"/></marker>\
         <rect id=\"a\" width=\"9\" height=\"9\" fill=\"url(#l)\" stroke=\"url(#r)\" filter=\"url(#f)\"/>",
    );
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
    let a = doc.get(named(&doc, &out, "a")).expect("the rect");
    let painted = (a.paint().fills.len(), a.paint().strokes.len());
    assert_eq!((painted, a.effects().len()), ((1, 1), 1), "all three used");
}

/// A root whose namespace is mistyped draws its children, as HTML draws an inline
/// `<svg>` whatever its `xmlns` says.
///
/// flip: `node_ignoring` holding every element to SVG's namespace → fails at the count.
#[test]
fn a_mistyped_root_namespace_still_draws() {
    let (_, out) = imported_whole(
        "<svg xmlns=\"https://www.w3.org/2000/svg\"><rect width=\"9\" height=\"9\"/></svg>",
    );
    assert_eq!(out.shapes, 1);
    assert!(out.skipped.is_empty(), "{:?}", out.skipped);
}

/// A gradient's percentages are of the shape's box, or under `userSpaceOnUse` of the
/// viewport round the shape, whose defaults are percentages too; its units are CSS's.
///
/// flip: `Coords::resolve` reading with `parse_len` → fails at the vertical ramp.
#[test]
fn gradient_coordinates_read_percentages_and_units() {
    let stops = "<stop offset=\"0\"/><stop offset=\"1\" stop-color=\"red\"/>";
    let (doc, out) = imported(&format!(
        "<linearGradient id=\"v\" x1=\"0%\" y1=\"0%\" x2=\"0%\" y2=\"100%\">{stops}</linearGradient>\
         <linearGradient id=\"u\" gradientUnits=\"userSpaceOnUse\" x1=\"10%\" y2=\"0.5in\">{stops}</linearGradient>\
         <radialGradient id=\"r\" gradientUnits=\"userSpaceOnUse\" cy=\"25%\" r=\"10%\">{stops}</radialGradient>\
         <rect id=\"a\" width=\"40\" height=\"20\" fill=\"url(#v)\"/>\
         <rect id=\"b\" width=\"40\" height=\"20\" fill=\"url(#u)\"/>\
         <rect id=\"c\" width=\"40\" height=\"20\" fill=\"url(#r)\"/>"
    ));
    use mastik_core::peniko::GradientKind;
    let kind = |name: &str| {
        let n = doc.get(named(&doc, &out, name)).expect("the rect");
        match n.paint().fills[0].value.brush.literal() {
            Some(mastik_core::Brush::Gradient(g)) => g.gradient.kind,
            other => panic!("{name}: a gradient, not {other:?}"),
        }
    };
    let line = |name: &str| match kind(name) {
        GradientKind::Linear(l) => {
            [l.start.x, l.start.y, l.end.x, l.end.y].map(|v| (v * 1000.0).round() / 1000.0)
        }
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(line("a"), [0.0, 0.0, 0.0, 20.0], "down the box");
    assert_eq!(line("b"), [20.0, 0.0, 200.0, 48.0], "across the viewport");
    let GradientKind::Radial(r) = kind("c") else {
        panic!("a radial gradient")
    };
    assert_eq!((r.end_center.x, r.end_center.y), (100.0, 50.0));
    assert!((r.end_radius - 20.0).abs() < 1e-4, "{}", r.end_radius);
}

/// The root `<svg>`'s own `clip-path` and `opacity` apply, as a group's do.
///
/// flip: `import` not building the root's mask → fails at the clip.
#[test]
fn the_root_svg_clips_and_fades() {
    let (doc, out) = imported_whole(&format!(
        "<svg viewBox=\"0 0 200 200\" xmlns=\"http://www.w3.org/2000/svg\" \
         clip-path=\"url(#c)\" opacity=\"0.5\">\
         <clipPath id=\"c\"><path d=\"{STAR}\"/></clipPath>\
         <rect width=\"200\" height=\"200\"/></svg>"
    ));
    let clip = clip_outline(&doc, &out);
    assert!(FillRule::NonZero.contains(&clip, TIP));
    assert!(!FillRule::NonZero.contains(&clip, Point::new(5.0, 5.0)));
    let root = doc.get(out.root).expect("the import's group");
    assert!((root.opacity() - 0.5).abs() < 1e-6, "the root's opacity");
    assert!(out.skipped.is_empty() && out.approximated.is_empty());
}

/// A transform turns about its `transform-origin`, whose keywords and
/// percentages are of the viewport; it may be set in CSS with CSS's units; and
/// one that scales by zero draws nothing.
///
/// flip: `transform_of` leaving out the origin → fails at the centred turn.
#[test]
fn transforms_read_origin_css_and_collapse() {
    let (doc, out) = imported(
        "<rect id=\"turned\" x=\"0\" y=\"0\" width=\"20\" height=\"10\" \
          transform=\"rotate(180)\" transform-origin=\"center\"/>\
         <rect id=\"left\" x=\"0\" y=\"0\" width=\"20\" height=\"10\" \
          transform=\"rotate(180)\" transform-origin=\"25% top\"/>\
         <rect id=\"css\" x=\"10\" y=\"10\" width=\"10\" height=\"10\" \
          style=\"transform: translate(5px, 0) rotate(0.25turn)\"/>\
         <g transform=\"matrix(0 0 0 0 0 0)\"><rect id=\"gone\" width=\"9\" height=\"9\"/></g>",
    );
    let res = Resolved::rebuild(&doc);
    let bounds = |name: &str| {
        let b = res.world_bounds(named(&doc, &out, name)).expect("bounds");
        [b.x0, b.y0, b.width(), b.height()].map(|v| (v * 1000.0).round() / 1000.0)
    };
    assert_eq!(
        bounds("turned"),
        [180.0, 190.0, 20.0, 10.0],
        "about (100, 100)"
    );
    assert_eq!(bounds("left"), [80.0, -10.0, 20.0, 10.0], "about (50, 0)");
    assert_eq!(
        bounds("css"),
        [-15.0, 10.0, 10.0, 10.0],
        "CSS's px and turn"
    );
    assert!(
        subtree(&doc, out.root)
            .into_iter()
            .all(|id| doc.get(id).is_some_and(|n| n.name() != "gone")),
        "a collapsed group draws nothing"
    );
}
