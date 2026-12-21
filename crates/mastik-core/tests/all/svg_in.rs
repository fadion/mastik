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
/// flip: `shape` skipping `even_odd_outline` → fails at the centre.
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
    ] {
        let (doc, out) = imported(&format!(
            "<symbol id=\"s\">{r}</symbol><defs><g id=\"g\">{r}</g></defs>\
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
