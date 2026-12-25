//! Figma import (`mastik_core::figma_in`): a link's file key, nodes placed in
//! their parent, geometry, export settings, text overrides, components linked
//! through instance ids with their overrides kept, styles, pictures, and a
//! result the loader accepts.

use crate::common::json_schema::{Rules, Schema};
use mastik_core::figma_in::{Read, file_key, read};
use mastik_core::foreign::Archive;
use mastik_core::image::ImageSink;
use mastik_core::image::{ImageEntry, ImageFormat, ImageId, ImageSource};
use mastik_core::kurbo::{Affine, Point};
use mastik_core::peniko::{self, Color};
use mastik_core::{
    BrushSource, Document, ExportFormat, ExportScale, ExportSpec, IdSource, NodeId, NodeKind,
    TextSizing,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::LazyLock;

#[derive(Default)]
struct Fetched(BTreeMap<String, Vec<u8>>);

impl Archive for Fetched {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.get(name).cloned()
    }
}

struct Pictures;

impl ImageSink for Pictures {
    fn place(&mut self, bytes: Vec<u8>, format: ImageFormat) -> Option<(ImageId, ImageEntry)> {
        Some((
            ImageId(format!("test:{}", bytes.len())),
            ImageEntry {
                source: ImageSource::Embedded(bytes.into()),
                format,
                width: 4,
                height: 4,
            },
        ))
    }
}

fn rgb(r: f64, g: f64, b: f64) -> Value {
    json!({ "r": r, "g": g, "b": b, "a": 1 })
}

fn solid(c: Value) -> Value {
    json!({ "type": "SOLID", "color": c })
}

/// A node at `(x, y)` in its parent, `w` by `h`.
fn node(id: &str, kind: &str, (x, y, w, h): (f64, f64, f64, f64), extra: Value) -> Value {
    let mut n = json!({
        "id": id, "name": id, "type": kind,
        "relativeTransform": [[1, 0, x], [0, 1, y]],
        "size": { "x": w, "y": h },
    });
    if let (Some(n), Some(e)) = (n.as_object_mut(), extra.as_object()) {
        n.extend(e.clone());
    }
    n
}

fn fetched(children: Vec<Value>, extra: Value, images: &[(&str, Vec<u8>)]) -> Fetched {
    let mut file = json!({
        "name": "Checkout flow",
        "document": { "id": "0:0", "type": "DOCUMENT", "children": [{
            "id": "0:1", "name": "Flows", "type": "CANVAS",
            "backgroundColor": rgb(0.9, 0.9, 0.9), "children": children,
        }]},
    });
    if let (Some(f), Some(e)) = (file.as_object_mut(), extra.as_object()) {
        f.extend(e.clone());
    }
    let mut out = Fetched::default();
    out.0
        .insert("file.json".into(), file.to_string().into_bytes());
    for (r, bytes) in images {
        out.0.insert(format!("images/{r}"), bytes.clone());
    }
    out
}

/// Figma's published REST API spec (`tests/schemas/README.md`).
static SPEC: LazyLock<Schema> =
    LazyLock::new(|| Schema::parse(include_str!("../schemas/figma-rest-api.json")));

/// What the reader handles that the spec does not list, each with why a fixture
/// may carry it: the part of a refusal that names it, and the reason.
const AHEAD_OF_SPEC: &[(&str, &str)] = &[
    (
        "unknown key \"vectorNetwork\"",
        "the spec has no vector networks, but the API sends them with `geometry=paths`; the reader draws an open path's centre line from one",
    ),
    (
        "type=\"GLASS\"",
        "Figma's glass effect is newer than the spec's list of effects",
    ),
];

/// Every key and value of a hand-written `file.json` is one the API can send,
/// or one `AHEAD_OF_SPEC` names. The fixtures name only what their test reads,
/// so `required` is not held.
fn check_against_spec(f: &Fetched) {
    let file: Value = serde_json::from_slice(&f.0["file.json"]).expect("file.json is JSON");
    let errs: Vec<String> = SPEC
        .check(
            "/components/responses/GetFileResponse/content/application~1json/schema",
            &file,
            Rules {
                required: false,
                closed: true,
            },
        )
        .into_iter()
        .filter(|e| !AHEAD_OF_SPEC.iter().any(|(what, _)| e.contains(what)))
        .collect();
    assert!(
        errs.is_empty(),
        "file.json breaks Figma's spec:\n{}",
        errs.join("\n")
    );
}

fn import(f: Fetched) -> Read {
    check_against_spec(&f);
    import_off_spec(f)
}

/// An import of a file the API would not send, for a test of how the reader
/// copes with one.
fn import_off_spec(mut f: Fetched) -> Read {
    let mut ids = IdSource::new(0xF1);
    read(&mut f, &mut ids, &mut Pictures).expect("the file reads")
}

fn one(doc: &Document, name: &str) -> NodeId {
    let found: Vec<NodeId> = doc
        .page_ids()
        .flat_map(|p| mastik_core::build::subtree_nodes(doc, &[p]))
        .filter(|&id| doc.get(id).is_some_and(|n| n.name() == name))
        .collect();
    assert_eq!(found.len(), 1, "one layer named {name:?}");
    found[0]
}

fn fill(doc: &Document, id: NodeId) -> BrushSource {
    doc.get(id).unwrap().paint().fills[0].brush.clone()
}

/// The file key comes out of every shape of link Figma hands out.
#[test]
fn a_links_file_key_is_found() {
    for (link, key) in [
        (
            "https://www.figma.com/design/AbC123/Checkout-flow?node-id=1-2",
            Some("AbC123"),
        ),
        ("figma.com/file/XyZ9/Old-style", Some("XyZ9")),
        (
            "https://www.figma.com/design/AbC123/branch/Br4nch/Name",
            Some("Br4nch"),
        ),
        ("https://www.figma.com/proto/P1/Prototype", Some("P1")),
        ("https://example.com/design/AbC123", None),
        ("https://www.figma.com/community/file/123", None),
    ] {
        assert_eq!(file_key(link).as_deref(), key, "{link}");
    }
}

/// A frame holds a rect and a group; the REST API places the group's child in
/// the group, not in the frame as the Plugin API does.
#[test]
fn nodes_are_placed_in_their_parent() {
    let rect = node(
        "1:3",
        "RECTANGLE",
        (10.0, 20.0, 40.0, 30.0),
        json!({
            "fills": [solid(rgb(1.0, 0.0, 0.0))], "rectangleCornerRadii": [4, 4, 0, 0],
        }),
    );
    let inner = node("1:5", "RECTANGLE", (10.0, 10.0, 10.0, 10.0), json!({}));
    let group = node(
        "1:4",
        "GROUP",
        (50.0, 60.0, 30.0, 30.0),
        json!({ "children": [inner] }),
    );
    let frame = node(
        "1:2",
        "FRAME",
        (100.0, 100.0, 300.0, 200.0),
        json!({
            "clipsContent": true, "fills": [solid(rgb(1.0, 1.0, 1.0))], "children": [rect, group],
        }),
    );
    let r = import(fetched(vec![frame], json!({}), &[]));
    let doc = &r.doc;
    assert_eq!(r.name, "Checkout flow");
    let f = one(doc, "1:2");
    assert!(doc.get(f).unwrap().clip());
    let rect = doc.get(one(doc, "1:3")).unwrap();
    assert_eq!(rect.transform(), Affine::translate((10.0, 20.0)));
    assert!(
        matches!(rect.kind(), NodeKind::Rect { corner_radii, .. } if corner_radii.top_left == 4.0)
    );
    let group = doc.get(one(doc, "1:4")).unwrap();
    assert_eq!(group.transform(), Affine::translate((50.0, 60.0)));
    let inner = doc.get(one(doc, "1:5")).unwrap();
    assert_eq!(inner.transform(), Affine::translate((10.0, 10.0)));
    let page = doc.first_page();
    assert_eq!(doc.get(page).unwrap().name(), "Flows");
}

/// A mask keeps its `maskType`: `VECTOR` (or none) an outline, `ALPHA` and
/// `LUMINANCE` the ink modes of the same names.
#[test]
fn a_mask_keeps_its_mask_type() {
    use mastik_core::MaskMode;
    let mask = |id: &str, kind: Value| {
        let mut extra = json!({ "isMask": true });
        if !kind.is_null() {
            extra["maskType"] = kind;
        }
        node(id, "RECTANGLE", (0.0, 0.0, 10.0, 10.0), extra)
    };
    let groups = [
        ("1:1", json!(null)),
        ("1:2", json!("VECTOR")),
        ("1:3", json!("ALPHA")),
        ("1:4", json!("LUMINANCE")),
    ]
    .into_iter()
    .map(|(id, kind)| {
        node(
            &format!("g{id}"),
            "GROUP",
            (0.0, 0.0, 10.0, 10.0),
            json!({ "children": [mask(id, kind)] }),
        )
    })
    .collect();
    let r = import(fetched(groups, json!({}), &[]));
    let mode = |name: &str| {
        let n = r.doc.get(one(&r.doc, name)).unwrap();
        assert!(n.mask(), "{name} is a mask");
        n.mask_mode()
    };
    assert_eq!(mode("1:1"), MaskMode::Shape);
    assert_eq!(mode("1:2"), MaskMode::Shape);
    assert_eq!(mode("1:3"), MaskMode::Alpha);
    assert_eq!(mode("1:4"), MaskMode::Luminance);
}

/// A frame inside a boolean or inside a group that is a mask is left out and
/// counted, and the rest of the file reads; the boolean keeps its shapes.
/// flip: drop the `self.barred` arm in `Builder::node` → the read fails at
/// `import`.
#[test]
fn a_frame_under_a_boolean_or_a_mask_is_left_out_and_the_file_reads() {
    let rect = |id: &str| node(id, "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({}));
    let frame = |id: &str| node(id, "INSTANCE", (0.0, 0.0, 10.0, 10.0), json!({}));
    let boolean = node(
        "b",
        "BOOLEAN_OPERATION",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "booleanOperation": "UNION", "children": [rect("r1"), frame("f1")] }),
    );
    let masked = node(
        "m",
        "GROUP",
        (20.0, 0.0, 10.0, 10.0),
        json!({ "isMask": true, "children": [rect("r2"), frame("f2")] }),
    );
    let r = import(fetched(vec![boolean, masked, rect("free")], json!({}), &[]));
    let row = r
        .report
        .iter()
        .find(|u| u.what == "Frames inside booleans or masks")
        .expect("the frames are reported");
    assert_eq!(row.count, "2");
    let b = one(&r.doc, "b");
    assert_eq!(r.doc.get(b).unwrap().children(), [one(&r.doc, "r1")]);
    assert!(r.doc.get(one(&r.doc, "m")).unwrap().mask());
    one(&r.doc, "free");
}

/// A vector is its fill geometry; one with nothing to fill is its network's
/// centre line, stroked and unfilled, its segments chained however Figma lists
/// them, when the file carries a `vectorNetwork` (a Plugin API field the REST
/// fetch is not documented to send); without one, its stroke geometry filled
/// with the stroke's paint.
#[test]
fn vectors_come_from_their_geometry() {
    let closed = node(
        "2:1",
        "VECTOR",
        (0.0, 0.0, 10.0, 10.0),
        json!({
            "fills": [solid(rgb(0.0, 0.0, 1.0))],
            "fillGeometry": [{ "path": "M0 0L10 0L10 10Z", "windingRule": "NONZERO" }],
        }),
    );
    let open = node(
        "2:2",
        "VECTOR",
        (0.0, 0.0, 10.0, 0.0),
        json!({
            "strokes": [solid(rgb(0.0, 1.0, 0.0))], "strokeWeight": 2,
            "fillGeometry": [], "strokeGeometry": [{ "path": "M0 -1L10 -1L10 1L0 1Z" }],
        }),
    );
    let v = |x: f64, y: f64| json!({ "position": { "x": x, "y": y }, "meta": 0 });
    let t = |x: f64, y: f64| json!({ "x": x, "y": y });
    let seg = |a: usize, t0: Value, t1: Value, b: usize| json!({ "start": a, "startTangent": t0, "endTangent": t1, "end": b });
    let networked = node(
        "2:3",
        "VECTOR",
        (0.0, 0.0, 30.0, 10.0),
        json!({
            "fills": [solid(rgb(1.0, 0.0, 0.0))],
            "strokes": [solid(rgb(0.0, 1.0, 0.0))], "strokeWeight": 2,
            "fillGeometry": [], "strokeGeometry": [{ "path": "M0 -1L10 -1L10 1L0 1Z" }],
            "vectorNetwork": {
                "vertices": [v(0.0, 0.0), v(10.0, 0.0), v(30.0, 10.0), v(20.0, 0.0)],
                "segments": [
                    seg(1, t(0.0, 0.0), t(0.0, 0.0), 3),
                    seg(3, t(5.0, 0.0), t(0.0, -5.0), 2),
                    seg(0, t(0.0, 0.0), t(0.0, 0.0), 1),
                ],
            },
        }),
    );
    let r = import(fetched(vec![closed, open, networked], json!({}), &[]));
    let doc = &r.doc;
    let networked = doc.get(one(doc, "2:3")).unwrap();
    let NodeKind::Path { path, .. } = networked.kind() else {
        panic!("a path");
    };
    assert_eq!(path.to_svg(), "M0,0 L10,0 L20,0 C25,0 30,5 30,10");
    assert!(networked.paint().fills.is_empty());
    assert_eq!(networked.paint().strokes.len(), 1);
    let NodeKind::Path { path, .. } = doc.get(one(doc, "2:1")).unwrap().kind() else {
        panic!("a path");
    };
    assert_eq!(path.to_svg(), "M0,0 L10,0 L10,10 Z");
    let open = doc.get(one(doc, "2:2")).unwrap();
    assert!(matches!(open.kind(), NodeKind::Path { .. }));
    assert!(open.paint().strokes.is_empty());
    assert_eq!(
        fill(doc, one(doc, "2:2")),
        BrushSource::Literal(mastik_core::Brush::Solid(Color::new([0.0, 1.0, 0.0, 1.0])))
    );
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Open paths"]);
}

/// A filled open "V" is split into its fill, unstroked, and above it its
/// outlined stroke, so no stroke runs along the closing edge Figma does not
/// draw; a closed triangle stays one stroked path. flip: always take the
/// `fillGeometry` path in `node` → fails at the V's kind.
#[test]
fn a_filled_open_path_is_not_stroked_along_its_closing_edge() {
    let stroked = |id: &str, stroke: &str| {
        node(
            id,
            "VECTOR",
            (0.0, 0.0, 10.0, 10.0),
            json!({
                "fills": [solid(rgb(1.0, 0.0, 0.0))],
                "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 2,
                "fillGeometry": [{ "path": "M0 0L5 10L10 0Z", "windingRule": "NONZERO" }],
                "strokeGeometry": [{ "path": stroke }],
            }),
        )
    };
    // One contour around the drawn line; a closed outline strokes into two.
    let v = stroked("V", "M-1 0L5 12L11 0L9 0L5 8L1 0Z");
    let tri = stroked("T", "M-1 -1L5 11L11 -1Z M1 1L5 9L9 1Z");
    let r = import(fetched(vec![v, tri], json!({}), &[]));
    let doc = &r.doc;
    let group = doc.get(one(doc, "V")).unwrap();
    assert!(
        matches!(group.kind(), NodeKind::Group),
        "{:?}",
        group.kind()
    );
    let (f, s) = (one(doc, "Fill"), one(doc, "Stroke"));
    assert_eq!(group.children(), [f, s]);
    let f = doc.get(f).unwrap();
    assert!(f.paint().strokes.is_empty(), "the fill draws no stroke");
    assert_eq!(
        fill(doc, f.id()),
        BrushSource::Literal(mastik_core::Brush::Solid(Color::new([1.0, 0.0, 0.0, 1.0])))
    );
    assert_eq!(
        fill(doc, s),
        BrushSource::Literal(mastik_core::Brush::Solid(Color::new([0.0, 0.0, 0.0, 1.0]))),
        "the stroke, outlined"
    );
    let t = doc.get(one(doc, "T")).unwrap();
    assert!(matches!(t.kind(), NodeKind::Path { .. }));
    assert_eq!(t.paint().strokes.len(), 1);
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Filled open paths"]);
}

/// A layer made by another path keeps its links: a split filled open path's
/// click lands on its group and an outlined stroke's on its path; a layer left
/// out counts its links as left out.
///
/// flip: `Builder::split` not reading the node's links → fails at "the split
/// group's click"; the unknown-kind arm not counting them → fails at "the left
/// out layer's link".
#[test]
fn a_layer_made_another_way_keeps_its_links() {
    use mastik_core::prototype::{Action, Trigger};
    let back = json!({ "interactions": [
        { "trigger": { "type": "ON_CLICK" }, "actions": [{ "type": "BACK" }] },
    ] });
    let with_back = |mut extra: Value| {
        extra
            .as_object_mut()
            .unwrap()
            .extend(back.as_object().unwrap().clone());
        extra
    };
    let split = node(
        "V",
        "VECTOR",
        (0.0, 0.0, 10.0, 10.0),
        with_back(json!({
            "fills": [solid(rgb(1.0, 0.0, 0.0))],
            "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 2,
            "fillGeometry": [{ "path": "M0 0L5 10L10 0Z", "windingRule": "NONZERO" }],
            "strokeGeometry": [{ "path": "M-1 0L5 12L11 0L9 0L5 8L1 0Z" }],
        })),
    );
    let outlined = node(
        "O",
        "VECTOR",
        (20.0, 0.0, 10.0, 10.0),
        with_back(json!({
            "strokes": [solid(rgb(0.0, 0.0, 0.0))],
            "fillGeometry": [], "strokeGeometry": [{ "path": "M0 -1L10 -1L10 1L0 1Z" }],
        })),
    );
    let unknown = node("W", "WASHI_TAPE", (40.0, 0.0, 10.0, 10.0), back.clone());
    let r = import(fetched(vec![split, outlined, unknown], json!({}), &[]));
    let doc = &r.doc;
    let clicks_back = |name: &str| {
        let reactions = doc.get(one(doc, name)).unwrap().reactions();
        reactions.len() == 1
            && reactions[0].value.trigger == Trigger::Click
            && reactions[0].value.actions[0].value == Action::Back
    };
    assert!(clicks_back("V"), "the split group's click");
    assert!(clicks_back("O"), "the outlined path's click");
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert!(
        rows.contains(&("Prototype interactions", "1")),
        "the left out layer's link: {rows:?}"
    );
}

/// A filled path whose stroke is split into an outlined part of its own does
/// not count its stroke's rows once per part: the fill and the group parts
/// carry no stroke, and the outline is Figma's own geometry, per-side weights
/// drawn in. The spec gives a vector no per-side weights, so the file is read
/// off spec: the row stands for any stroke row a split would count.
/// flip: `strokes` counting before it looks for a stroke → fails at "not per
/// part", with 2.
#[test]
fn a_split_paths_stroke_rows_count_once() {
    let split = node(
        "V",
        "VECTOR",
        (0.0, 0.0, 10.0, 10.0),
        json!({
            "fills": [solid(rgb(1.0, 0.0, 0.0))],
            "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 2,
            "individualStrokeWeights": { "top": 1, "right": 2, "bottom": 3, "left": 4 },
            "fillGeometry": [{ "path": "M0 0L5 10L10 0Z", "windingRule": "NONZERO" }],
            "strokeGeometry": [{ "path": "M-1 0L5 12L11 0L9 0L5 8L1 0Z" }],
        }),
    );
    let r = import_off_spec(fetched(vec![split], json!({}), &[]));
    let counts: Vec<&str> = r
        .report
        .iter()
        .filter(|u| u.what == "Per-side stroke weights")
        .map(|u| u.count.as_str())
        .collect();
    assert!(counts.is_empty(), "not per part: {counts:?}");
}

/// A shadow and a layer blur past the model's cap import lowered to it, rather
/// than refusing the whole file. flip: drop the clamp in `foreign::commit` →
/// fails at `read` with a blur past 1000.
#[test]
fn a_blur_past_the_cap_is_lowered_to_it() {
    let rect = node(
        "R",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "effects": [
            { "type": "DROP_SHADOW", "radius": 1500, "visible": true,
              "color": rgb(0.0, 0.0, 0.0), "offset": { "x": 0, "y": 4 } },
            { "type": "LAYER_BLUR", "radius": 1200, "visible": true },
        ] }),
    );
    let r = import(fetched(vec![rect], json!({}), &[]));
    let blurs: Vec<f64> = r
        .doc
        .get(one(&r.doc, "R"))
        .unwrap()
        .effects()
        .iter()
        .map(|e| match &e.value.kind {
            mastik_core::EffectKind::DropShadow(s) => s.blur,
            mastik_core::EffectKind::LayerBlur { radius, .. } => *radius,
            k => panic!("{k:?}"),
        })
        .collect();
    assert_eq!(
        blurs,
        [mastik_core::effect::MAX_BLUR, mastik_core::effect::MAX_BLUR]
    );
}

/// A layer left out ahead of its siblings, on a page and in a frame, takes no
/// index, so the import still builds. flip: advance `at` for every child in
/// `Builder::node` → fails at `read` with index out of range.
#[test]
fn a_layer_left_out_takes_no_index() {
    let sticky = node("W", "STICKY", (0.0, 0.0, 10.0, 10.0), json!({}));
    let rect = node("R", "RECTANGLE", (20.0, 0.0, 10.0, 10.0), json!({}));
    let bare = node(
        "V",
        "VECTOR",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fillGeometry": [], "strokeGeometry": [] }),
    );
    let label = node(
        "T",
        "TEXT",
        (0.0, 20.0, 40.0, 12.0),
        json!({ "characters": "Hi", "style": { "fontFamily": "Inter", "fontSize": 12 } }),
    );
    let frame = node(
        "F",
        "FRAME",
        (0.0, 40.0, 100.0, 100.0),
        json!({ "children": [bare, label] }),
    );
    let r = import(fetched(vec![sticky, rect, frame], json!({}), &[]));
    let doc = &r.doc;
    let page = doc.get(doc.first_page()).unwrap();
    assert_eq!(page.children()[0], one(doc, "R"), "the rect takes index 0");
    let f = doc.get(one(doc, "F")).unwrap();
    assert_eq!(f.children(), &[one(doc, "T")], "the text takes index 0");
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert!(
        rows.contains(&"Layers of a kind Mastik does not have")
            && rows.contains(&"Shapes without geometry"),
        "{rows:?}"
    );
}

/// A filled open path split in its main but not in an instance whose copy has
/// its fill turned off is left out of the instance's links, a plain layer
/// there, while the instance stays linked. flip: drop the split comparison in
/// `matched` → fails at the copy's link.
#[test]
fn a_copy_split_unlike_its_source_is_not_linked_to_it() {
    // Figma sends no fill geometry for a vector with no fill.
    let v = |id: &str, fills: Value| {
        let geometry = if fills.as_array().is_some_and(|f| f.is_empty()) {
            json!([])
        } else {
            json!([{ "path": "M0 0L5 10L10 0Z", "windingRule": "NONZERO" }])
        };
        node(
            id,
            "VECTOR",
            (0.0, 0.0, 10.0, 10.0),
            json!({
                "fills": fills,
                "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 2,
                "fillGeometry": geometry,
                "strokeGeometry": [{ "path": "M-1 0L5 12L11 0L9 0L5 8L1 0Z" }],
            }),
        )
    };
    let main = node(
        "1:1",
        "COMPONENT",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "children": [v("1:2", json!([solid(rgb(1.0, 0.0, 0.0))]))] }),
    );
    let inst = node(
        "2:1",
        "INSTANCE",
        (50.0, 0.0, 10.0, 10.0),
        json!({ "componentId": "1:1", "children": [v("I2:1;1:2", json!([]))] }),
    );
    let doc = import(fetched(vec![main, inst], json!({}), &[])).doc;
    let at = |name: &str| doc.get(one(&doc, name)).unwrap();
    assert!(
        matches!(at("1:2").kind(), NodeKind::Group),
        "the main's is split"
    );
    assert!(
        matches!(at("I2:1;1:2").kind(), NodeKind::Path { .. }),
        "the copy's is not"
    );
    assert_eq!(
        at("2:1").link(),
        Some(one(&doc, "1:1")),
        "the instance stays linked"
    );
    assert_eq!(at("I2:1;1:2").link(), None, "its copy links to nothing");
}

/// An ellipse's arc: a full turn (Figma's `f32` 2π) is the whole ellipse, a
/// ring when it has an inner radius; a quarter is 90°; an arc crossing 0° and
/// one stored backwards keep their span. flip: wrap the sweep by
/// `rem_euclid(360)` in `arc` → fails at the ring, a hair-wide wedge.
#[test]
fn an_arc_reads_its_sweep_and_ring() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let full = 6.2831854820251465;
    let cases = [
        ((0.0, full, 0.0), (0.0, 360.0, 0.0)),
        ((0.0, full, 0.6), (0.0, 360.0, 0.6)),
        ((0.0, FRAC_PI_2, 0.0), (0.0, 90.0, 0.0)),
        ((-FRAC_PI_2, FRAC_PI_2, 0.5), (270.0, 180.0, 0.5)),
        ((PI, FRAC_PI_2, 0.0), (90.0, 90.0, 0.0)),
    ];
    let ellipses = cases
        .iter()
        .enumerate()
        .map(|(i, ((s, e, r), _))| {
            node(
                &format!("e{i}"),
                "ELLIPSE",
                (0.0, 0.0, 10.0, 10.0),
                json!({ "arcData": { "startingAngle": s, "endingAngle": e, "innerRadius": r } }),
            )
        })
        .collect();
    let r = import(fetched(ellipses, json!({}), &[]));
    for (i, (_, (start, sweep, ratio))) in cases.iter().enumerate() {
        let NodeKind::Ellipse { arc, .. } =
            r.doc.get(one(&r.doc, &format!("e{i}"))).unwrap().kind()
        else {
            panic!("an ellipse");
        };
        let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
        assert!(
            near(arc.start, *start) && near(arc.sweep, *sweep) && near(arc.ratio, *ratio),
            "case {i}: {arc:?}"
        );
    }
}

/// Gradient handles are fractions of the box: a linear one runs between its
/// first two, a radial one is the unit circle carried onto the ellipse whose
/// axes end at the second and third. flip: scale the handles by the width on
/// both axes in `gradient` → fails at the linear's end.
#[test]
fn gradient_handles_map_onto_the_box() {
    let paint = |kind: &str, handles: Value| {
        json!({ "type": kind, "gradientHandlePositions": handles, "gradientStops": [
            { "position": 0, "color": rgb(0.0, 0.0, 0.0) },
            { "position": 1, "color": rgb(1.0, 1.0, 1.0) },
        ]})
    };
    let h = |x: f64, y: f64| json!({ "x": x, "y": y });
    let linear = node(
        "L",
        "RECTANGLE",
        (0.0, 0.0, 200.0, 100.0),
        json!({ "fills": [paint("GRADIENT_LINEAR", json!([h(0.0, 0.5), h(1.0, 0.5), h(0.0, 1.0)]))] }),
    );
    let radial = node(
        "R",
        "RECTANGLE",
        (0.0, 0.0, 200.0, 100.0),
        json!({ "fills": [paint("GRADIENT_RADIAL", json!([h(0.5, 0.5), h(1.0, 0.5), h(0.5, 1.0)]))] }),
    );
    let r = import(fetched(vec![linear, radial], json!({}), &[]));
    let gradient = |name: &str| match fill(&r.doc, one(&r.doc, name)) {
        BrushSource::Literal(mastik_core::Brush::Gradient(g)) => g,
        other => panic!("{other:?}"),
    };
    let g = gradient("L");
    let peniko::GradientKind::Linear(line) = g.gradient.kind else {
        panic!("linear");
    };
    assert_eq!(
        (g.transform * line.start, g.transform * line.end),
        (Point::new(0.0, 50.0), Point::new(200.0, 50.0))
    );
    let g = gradient("R");
    assert!(matches!(g.gradient.kind, peniko::GradientKind::Radial(_)));
    assert_eq!(g.transform * Point::new(0.0, 0.0), Point::new(100.0, 50.0));
    assert_eq!(g.transform * Point::new(1.0, 0.0), Point::new(200.0, 50.0));
    assert_eq!(g.transform * Point::new(0.0, 1.0), Point::new(100.0, 100.0));
}

/// Icon A (3:1) inside Button (4:1), and an instance of Button (5:1) whose
/// icon is swapped to Icon B (7:1); Icon B's main is left out unless `icon_b`,
/// as a team library's is.
fn swap_fixture(icon_b: bool) -> Vec<Value> {
    let icon = |id: &str, child: &str, kind: &str| {
        node(
            id,
            "COMPONENT",
            (0.0, 0.0, 10.0, 10.0),
            json!({ "children": [node(child, kind, (0.0, 0.0, 10.0, 10.0), json!({}))] }),
        )
    };
    let button = node(
        "4:1",
        "COMPONENT",
        (50.0, 0.0, 40.0, 20.0),
        json!({ "children": [
            node("4:3", "INSTANCE", (2.0, 2.0, 10.0, 10.0), json!({ "componentId": "3:1", "children": [
                node("I4:3;3:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({})),
            ]})),
        ]}),
    );
    let swapped = node(
        "5:1",
        "INSTANCE",
        (200.0, 0.0, 40.0, 20.0),
        json!({ "componentId": "4:1", "children": [
            node("I5:1;4:3", "INSTANCE", (2.0, 2.0, 10.0, 10.0), json!({ "componentId": "7:1", "children": [
                node("I5:1;4:3;7:2", "ELLIPSE", (0.0, 0.0, 10.0, 10.0), json!({})),
            ]})),
        ]}),
    );
    let mut nodes = vec![icon("3:1", "3:2", "RECTANGLE"), button, swapped];
    if icon_b {
        nodes.push(icon("7:1", "7:2", "ELLIPSE"));
    }
    nodes
}

/// A layer added to Icon A, propagated and applied.
fn add_to_icon_a(doc: &mut Document) {
    let mut ids = IdSource::new(0xF2);
    let mut tx = mastik_core::Transaction(vec![mastik_core::Operation::CreateNode {
        id: ids.mint(),
        parent: one(doc, "3:1"),
        index: 1,
        kind: NodeKind::Group,
        transform: None,
        name: Some("added".into()),
    }]);
    mastik_core::propagate::owed(doc, &mut tx, &mut ids);
    doc.apply(&tx).expect("the edit applies");
}

/// A nested instance swapped to another component keeps its slot in the
/// outer instance but shows its own component: its layers link to that
/// component's, and an edit to the component it replaced does not reach it.
/// flip: drop the swap test in `components` → fails at the swapped root.
#[test]
fn a_swapped_nested_instance_shows_its_own_component() {
    let mut doc = import(fetched(swap_fixture(true), json!({}), &[])).doc;
    let at = |doc: &Document, name: &str| doc.get(one(doc, name)).unwrap().clone();
    let root = at(&doc, "I5:1;4:3");
    assert_eq!(root.link(), Some(one(&doc, "4:3")), "keeps its slot");
    assert_eq!(root.swap(), Some(one(&doc, "7:1")), "shows Icon B");
    assert_eq!(
        at(&doc, "I5:1;4:3;7:2").link(),
        Some(one(&doc, "7:2")),
        "its ellipse copies Icon B's"
    );
    assert_eq!(at(&doc, "5:1").link(), Some(one(&doc, "4:1")));
    // A layer added to Icon A reaches Button's icon but not the swapped one.
    add_to_icon_a(&mut doc);
    assert_eq!(
        at(&doc, "4:3").children().len(),
        2,
        "Icon A's instance takes it"
    );
    assert_eq!(
        at(&doc, "I5:1;4:3").children(),
        [one(&doc, "I5:1;4:3;7:2")],
        "the swapped instance does not"
    );
}

/// A nested instance swapped to a component not in the file (a team library's)
/// is left out of its outer instance's links rather than linked to the slot it
/// replaced, so an edit to the replaced component never reaches it, while the
/// outer instance stays linked. flip: link every copy in `components`, the
/// unswapped root included → fails at the root's link.
#[test]
fn a_swap_to_a_component_not_in_the_file_is_not_linked_to_its_slot() {
    let mut doc = import(fetched(swap_fixture(false), json!({}), &[])).doc;
    let at = |doc: &Document, name: &str| doc.get(one(doc, name)).unwrap().clone();
    assert_eq!(
        at(&doc, "5:1").link(),
        Some(one(&doc, "4:1")),
        "Button's instance stays linked"
    );
    let root = at(&doc, "I5:1;4:3");
    assert_eq!(
        (root.link(), root.swap()),
        (None, None),
        "linked to nothing"
    );
    assert_eq!(at(&doc, "I5:1;4:3;7:2").link(), None);
    add_to_icon_a(&mut doc);
    assert_eq!(
        at(&doc, "4:3").children().len(),
        2,
        "Icon A's instance takes it"
    );
    assert_eq!(
        at(&doc, "I5:1;4:3").children(),
        [one(&doc, "I5:1;4:3;7:2")],
        "the swapped instance does not"
    );
    assert_eq!(
        at(&doc, "5:1").children(),
        [one(&doc, "I5:1;4:3")],
        "nor is Icon A copied back in"
    );
}

/// A text run's own fill keeps its opacity, and a run whose only fill is hidden
/// is drawn clear. flip: take the run's first fill's colour without its
/// opacity in `text` → fails at the half-clear run; read a hidden-only run's
/// fills through `text_ink` alone → fails at the clear run.
#[test]
fn a_runs_fill_keeps_its_opacity() {
    let red = |opacity: f64, visible: bool| {
        json!({ "fills": [{ "type": "SOLID", "color": rgb(1.0, 0.0, 0.0),
                            "opacity": opacity, "visible": visible }] })
    };
    let text = node(
        "3:1",
        "TEXT",
        (0.0, 0.0, 200.0, 40.0),
        json!({
            "characters": "ab cd ef",
            "fills": [solid(rgb(0.0, 0.0, 0.0))],
            "style": { "fontFamily": "Inter", "fontSize": 16 },
            "characterStyleOverrides": [0, 0, 0, 1, 1, 0, 2, 2],
            "styleOverrideTable": { "1": red(0.5, true), "2": red(1.0, false) },
        }),
    );
    let r = import(fetched(vec![text], json!({}), &[]));
    let NodeKind::Text { spans, .. } = r.doc.get(one(&r.doc, "3:1")).unwrap().kind() else {
        panic!("a text");
    };
    let colours: Vec<_> = spans
        .as_slice()
        .iter()
        .filter_map(|s| match &s.attr {
            mastik_core::CharAttr::Color(Some(c)) => Some((s.range(), c.to_rgba8().a)),
            _ => None,
        })
        .collect();
    assert_eq!(
        colours,
        [(3..5, 128), (6..8, 0)],
        "the half-clear run and the hidden one"
    );
}

/// An image paint's framing: a `STRETCH` with an `imageTransform` shows the
/// crop that transform names, a `TILE` repeats at its `scalingFactor`, and a
/// turned crop is drawn filling its shape and reported. flip: map `STRETCH`
/// to `Fill` in `framing` → fails at the crop's fit.
#[test]
fn an_image_paints_crop_and_tile_scale_come_over() {
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let rect = |id: &str, paint: Value| {
        let mut p = json!({ "type": "IMAGE", "imageRef": "abc" });
        if let (Some(p), Some(e)) = (p.as_object_mut(), paint.as_object()) {
            p.extend(e.clone());
        }
        node(
            id,
            "RECTANGLE",
            (0.0, 0.0, 10.0, 10.0),
            json!({ "fills": [p] }),
        )
    };
    let cropped = rect(
        "C",
        json!({ "scaleMode": "STRETCH", "imageTransform": [[0.5, 0, 0.25], [0, 0.5, 0.1]] }),
    );
    let tiled = rect("T", json!({ "scaleMode": "TILE", "scalingFactor": 0.25 }));
    let turned = rect(
        "R",
        json!({ "scaleMode": "STRETCH", "imageTransform": [[0, 1, 0], [-1, 0, 1]] }),
    );
    let r = import(fetched(
        vec![cropped, tiled, turned],
        json!({}),
        &[("abc", png)],
    ));
    let image = |name: &str| match fill(&r.doc, one(&r.doc, name)) {
        BrushSource::Literal(mastik_core::Brush::Image(b)) => b.image,
        other => panic!("{other:?}"),
    };
    let c = image("C");
    assert_eq!(c.fit, mastik_core::ImageFit::Crop);
    assert_eq!(c.crop, mastik_core::kurbo::Rect::new(0.25, 0.1, 0.75, 0.6));
    let t = image("T");
    assert_eq!((t.fit, t.tile_scale), (mastik_core::ImageFit::Tile, 0.25));
    assert_eq!(image("R").fit, mastik_core::ImageFit::Fill);
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Turned or skewed picture crops"]);
}

/// The rows about a picture's framing are about the pictures, and the row about
/// bound variables is about the variables, so an import leaving either part out
/// drops its row.
/// flip: the *Turned pictures* row filed under `Part::Layers` → fails at the rows.
#[test]
fn picture_and_variable_rows_name_their_part() {
    use mastik_core::foreign::Part;
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let picture = |id: &str, paint: Value| {
        let mut p = json!({ "type": "IMAGE", "imageRef": "abc" });
        if let (Some(p), Some(e)) = (p.as_object_mut(), paint.as_object()) {
            p.extend(e.clone());
        }
        node(
            id,
            "RECTANGLE",
            (0.0, 0.0, 10.0, 10.0),
            json!({ "fills": [p] }),
        )
    };
    let turned = picture("T", json!({ "scaleMode": "FIT", "rotation": 90 }));
    let skewed = picture(
        "S",
        json!({ "scaleMode": "STRETCH", "imageTransform": [[0, 1, 0], [-1, 0, 1]] }),
    );
    let bound = node(
        "B",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "boundVariables": { "size": { "x": { "type": "VARIABLE_ALIAS", "id": "V:1" } } } }),
    );
    let r = import(fetched(
        vec![turned, skewed, bound],
        json!({}),
        &[("abc", png)],
    ));
    let mut rows: Vec<(&str, Part)> = r.report.iter().map(|u| (u.what, u.part)).collect();
    rows.sort_by_key(|(what, _)| *what);
    assert_eq!(
        rows,
        [
            ("Turned or skewed picture crops", Part::Pictures),
            ("Turned pictures", Part::Pictures),
            ("Variables", Part::Variables),
        ]
    );
}

/// Export settings come over with their format, scale and suffix; a suffix that
/// only repeats the scale's marker is left for Mastik to derive.
#[test]
fn export_settings_come_over() {
    let setting = |format: &str, kind: &str, value: f64, suffix: &str| {
        json!({ "format": format, "suffix": suffix,
                "constraint": { "type": kind, "value": value } })
    };
    let rect = node(
        "3:1",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "exportSettings": [
            setting("PNG", "SCALE", 2.0, "@2x"),
            setting("JPG", "WIDTH", 512.0, "-wide"),
            setting("SVG", "SCALE", 1.0, ""),
        ]}),
    );
    let r = import(fetched(vec![rect], json!({}), &[]));
    let doc = &r.doc;
    let specs: Vec<_> = doc
        .get(one(doc, "3:1"))
        .unwrap()
        .exports()
        .iter()
        .map(|k| &k.value)
        .collect();
    let png = ExportSpec::new(ExportFormat::Png, ExportScale::Times(2.0));
    let mut jpg = ExportSpec::new(ExportFormat::Jpeg, ExportScale::Width(512));
    jpg.suffix = "-wide".into();
    let svg = ExportSpec::new(ExportFormat::Svg, ExportScale::Times(1.0));
    assert_eq!(specs, [&png, &jpg, &svg]);
    assert!(r.report.is_empty(), "{:?}", r.report);
}

/// Wild but finite numbers a reader turns into values the operations refuse,
/// a paint's opacity, a colour's alpha, a node's opacity and an arc's angle,
/// are held in range, so the import still lands. The spec refuses such numbers,
/// so the file is read off spec.
/// flip: `colour` without its alpha clamp → `import` panics.
#[test]
fn wild_numbers_are_held_in_range_rather_than_failing_the_import() {
    let paint = json!({ "type": "SOLID", "opacity": 1e39,
                        "color": { "r": 1.0, "g": 0.0, "b": 0.0, "a": 1e39 } });
    let rect = node(
        "3:1",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fills": [paint], "opacity": -1.0 }),
    );
    let arc = node(
        "3:2",
        "ELLIPSE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "arcData": { "startingAngle": 1e308, "endingAngle": 1.0, "innerRadius": 0.0 } }),
    );
    let r = import_off_spec(fetched(vec![rect, arc], json!({}), &[]));
    assert!(r.doc.get(one(&r.doc, "3:1")).is_some());
    assert!(r.doc.get(one(&r.doc, "3:2")).is_some());
}

/// A scale past what `f32` holds, or too small for it, reads as 1× rather than
/// failing the whole import at the operation.
/// flip: `figma_in`'s `exports` testing the scale before narrowing it → `import` panics.
#[test]
fn an_extreme_export_scale_reads_as_one_times() {
    let setting = |value: f64| {
        json!({ "format": "PNG", "suffix": "",
                "constraint": { "type": "SCALE", "value": value } })
    };
    let rect = node(
        "3:1",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "exportSettings": [setting(1e39), setting(1e-50)] }),
    );
    let r = import(fetched(vec![rect], json!({}), &[]));
    let one_x = ExportSpec::new(ExportFormat::Png, ExportScale::Times(1.0));
    let specs: Vec<_> = r
        .doc
        .get(one(&r.doc, "3:1"))
        .unwrap()
        .exports()
        .iter()
        .map(|k| k.value.clone())
        .collect();
    assert_eq!(specs, [one_x.clone(), one_x]);
}

/// A text's style is its default and each run of overrides a span, at bytes
/// though Figma counts UTF-16 units.
#[test]
fn text_overrides_become_spans() {
    let text = node(
        "3:1",
        "TEXT",
        (0.0, 0.0, 200.0, 40.0),
        json!({
            "characters": "😀 Pay now",
            "fills": [solid(rgb(0.0, 0.0, 0.0))],
            "style": { "fontFamily": "Inter", "fontWeight": 400, "fontSize": 16,
                       "textAutoResize": "HEIGHT", "textAlignHorizontal": "CENTER",
                       "lineHeightUnit": "PIXELS", "lineHeightPx": 24 },
            "characterStyleOverrides": [0, 0, 0, 7, 7, 7],
            "styleOverrideTable": { "7": { "fontWeight": 700 } },
        }),
    );
    let r = import(fetched(vec![text], json!({}), &[]));
    let NodeKind::Text {
        content,
        style,
        spans,
        sizing,
        ..
    } = r.doc.get(one(&r.doc, "3:1")).unwrap().kind()
    else {
        panic!("a text");
    };
    assert_eq!(content, "😀 Pay now");
    assert_eq!(style.weight, 400);
    assert_eq!(style.line_height, Some(mastik_core::Length::Px(24.0)));
    assert_eq!(*sizing, TextSizing::AutoHeight(200.0));
    let bold: Vec<_> = spans
        .as_slice()
        .iter()
        .filter(|s| matches!(s.attr, mastik_core::CharAttr::Weight(700)))
        .map(|s| s.range())
        .collect();
    // The emoji is two UTF-16 units and four bytes: units 3..6 are bytes 5..8.
    assert_eq!(bold, vec![5..8]);
}

/// A component is a main and its instance a linked copy, node by node, keeping a
/// fill it overrides; an instance of a component the file lacks stays plain.
/// flip: skip the copies' links in `components` → fails at the copy's link.
#[test]
fn an_instance_is_linked_through_its_ids() {
    let main = node(
        "4:1",
        "COMPONENT",
        (0.0, 0.0, 100.0, 40.0),
        json!({ "children": [
            node("4:2", "RECTANGLE", (10.0, 10.0, 20.0, 20.0), json!({ "fills": [solid(rgb(0.0, 1.0, 0.0))] })),
        ]}),
    );
    let inst = node(
        "5:1",
        "INSTANCE",
        (200.0, 0.0, 100.0, 40.0),
        json!({
            "componentId": "4:1", "children": [
                node("I5:1;4:2", "RECTANGLE", (10.0, 10.0, 20.0, 20.0), json!({ "fills": [solid(rgb(0.0, 0.0, 1.0))] })),
            ],
        }),
    );
    let remote = node(
        "6:1",
        "INSTANCE",
        (0.0, 100.0, 10.0, 10.0),
        json!({ "componentId": "99:9" }),
    );
    let r = import(fetched(vec![main, inst, remote], json!({}), &[]));
    let doc = &r.doc;
    let (m, i) = (one(doc, "4:1"), one(doc, "5:1"));
    assert!(doc.get(m).unwrap().component());
    assert_eq!(doc.get(i).unwrap().link(), Some(m));
    assert_eq!(
        doc.get(one(doc, "I5:1;4:2")).unwrap().link(),
        Some(one(doc, "4:2"))
    );
    assert_eq!(
        fill(doc, one(doc, "I5:1;4:2")),
        BrushSource::Literal(mastik_core::Brush::Solid(Color::new([0.0, 0.0, 1.0, 1.0]))),
        "the override survives the link"
    );
    assert_eq!(doc.get(one(doc, "6:1")).unwrap().link(), None);
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Instances whose main is not in the file"]);
}

/// An instance whose layer names a source outside its main is linked as a whole
/// or not at all: the links the commit refuses are dropped, the instances kept
/// plain and reported, and the import goes on with its mains.
///
/// flip: `Builder::components` committing its links with `?` → the import fails
/// at `import`.
#[test]
fn an_instance_the_link_rules_refuse_is_kept_plain() {
    let c = node(
        "1:1",
        "COMPONENT",
        (0.0, 0.0, 40.0, 40.0),
        json!({ "children": [node("1:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({}))] }),
    );
    let d = node(
        "2:1",
        "COMPONENT",
        (100.0, 0.0, 40.0, 40.0),
        json!({ "children": [node("2:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({}))] }),
    );
    let inst = node(
        "5:1",
        "INSTANCE",
        (200.0, 0.0, 40.0, 40.0),
        json!({
            "componentId": "1:1",
            "children": [node("I5:1;2:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({}))],
        }),
    );
    let r = import(fetched(vec![c, d, inst], json!({}), &[]));
    let doc = &r.doc;
    assert!(doc.get(one(doc, "1:1")).unwrap().component(), "C is a main");
    assert_eq!(doc.get(one(doc, "5:1")).unwrap().link(), None, "kept plain");
    assert!(
        r.report
            .iter()
            .any(|u| u.what == "Instances that did not match their main"),
        "{:?}",
        r.report.iter().map(|u| u.what).collect::<Vec<_>>()
    );
}

/// A component holding another's instance, and an instance of it: every copy
/// links to what it copies, the nested copy to the nested instance in the
/// component, not straight to its main. flip: link a nested root to its main in
/// `components` too → the commit refuses and fails at the outer link.
#[test]
fn a_nested_instance_links_to_the_instance_it_copies() {
    let icon = node(
        "3:1",
        "COMPONENT",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "children": [
            node("3:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({})),
        ]}),
    );
    let button = node(
        "4:1",
        "COMPONENT",
        (50.0, 0.0, 40.0, 20.0),
        json!({ "children": [
            node("4:3", "INSTANCE", (2.0, 2.0, 10.0, 10.0), json!({ "componentId": "3:1", "children": [
                node("I4:3;3:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({})),
            ]})),
        ]}),
    );
    let outer = node(
        "5:1",
        "INSTANCE",
        (200.0, 0.0, 40.0, 20.0),
        json!({ "componentId": "4:1", "children": [
            node("I5:1;4:3", "INSTANCE", (2.0, 2.0, 10.0, 10.0), json!({ "componentId": "3:1", "children": [
                node("I5:1;4:3;3:2", "RECTANGLE", (0.0, 0.0, 10.0, 10.0), json!({})),
            ]})),
        ]}),
    );
    let r = import(fetched(vec![icon, button, outer], json!({}), &[]));
    let doc = &r.doc;
    let link = |name: &str| doc.get(one(doc, name)).unwrap().link();
    assert_eq!(link("5:1"), Some(one(doc, "4:1")));
    assert_eq!(link("I5:1;4:3"), Some(one(doc, "4:3")));
    assert_eq!(link("I5:1;4:3;3:2"), Some(one(doc, "I4:3;3:2")));
    assert_eq!(link("4:3"), Some(one(doc, "3:1")));
    assert!(r.report.is_empty(), "{:?}", r.report);
}

/// A fill style is made from its first user, named from the file's styles, and
/// a later user is bound only while it shows the same fill.
#[test]
fn styles_are_made_from_their_first_user() {
    let style = json!({ "fill": "S:1" });
    let a = node(
        "7:1",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fills": [solid(rgb(1.0, 0.0, 0.0))], "styles": style }),
    );
    let b = node(
        "7:2",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fills": [solid(rgb(1.0, 0.0, 0.0))], "styles": style }),
    );
    let c = node(
        "7:3",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fills": [solid(rgb(0.0, 0.0, 1.0))], "styles": style }),
    );
    let styles = json!({ "styles": { "S:1": { "name": "Brand/Red", "styleType": "FILL" } } });
    let r = import(fetched(vec![a, b, c], styles, &[]));
    let doc = &r.doc;
    let made = doc.styles().iter().next().expect("the style");
    assert_eq!(made.name, "Brand/Red");
    assert_eq!(
        doc.get(one(doc, "7:2")).unwrap().styles().fills,
        Some(made.id)
    );
    assert_eq!(doc.get(one(doc, "7:3")).unwrap().styles().fills, None);
}

/// An image fill reads the picture Figma sent for its reference.
#[test]
fn an_image_fill_shows_its_fetched_picture() {
    let png = b"\x89PNG\r\n\x1a\nrest".to_vec();
    let photo = node(
        "8:1",
        "RECTANGLE",
        (0.0, 0.0, 10.0, 10.0),
        json!({ "fills": [{ "type": "IMAGE", "imageRef": "abc", "scaleMode": "FIT" }] }),
    );
    let r = import(fetched(vec![photo], json!({}), &[("abc", png)]));
    assert_eq!(r.doc.image_count(), 1);
    assert!(matches!(
        fill(&r.doc, one(&r.doc, "8:1")).literal(),
        Some(mastik_core::Brush::Image(b)) if b.image.fit == mastik_core::ImageFit::Fit
    ));
}

/// A background blur lands as one at Figma's radius, hidden as Figma hid it,
/// and is not reported.
#[test]
fn a_background_blur_lands_as_one() {
    let glass = node(
        "10:1",
        "RECTANGLE",
        (0.0, 0.0, 20.0, 10.0),
        json!({
            "effects": [{ "type": "BACKGROUND_BLUR", "radius": 16, "visible": false }],
        }),
    );
    let r = import(fetched(vec![glass], json!({}), &[]));
    assert!(r.report.is_empty(), "{:?}", r.report);
    let fx = r.doc.get(one(&r.doc, "10:1")).unwrap().effects().to_vec();
    assert!(
        matches!(
            fx[..],
            [ref e] if !e.visible
                && matches!(e.kind, mastik_core::EffectKind::BackgroundBlur { radius, .. } if radius == 16.0)
        ),
        "{fx:?}"
    );
}

/// Figma's texture lands as a texture, its grain size on both axes and its
/// radius as the amount, and is not reported.
#[test]
fn a_texture_lands_as_one() {
    let rough = node(
        "11:1",
        "RECTANGLE",
        (0.0, 0.0, 20.0, 10.0),
        json!({
            "effects": [{ "type": "TEXTURE", "noiseSize": 3, "radius": 5, "clipToShape": false }],
        }),
    );
    let r = import(fetched(vec![rough], json!({}), &[]));
    assert!(r.report.is_empty(), "{:?}", r.report);
    let fx = r.doc.get(one(&r.doc, "11:1")).unwrap().effects().to_vec();
    assert!(
        matches!(
            fx[..],
            [ref e] if matches!(e.kind, mastik_core::EffectKind::Texture(t)
                if t.size == [3.0, 3.0] && t.amount == 5.0)
        ),
        "{fx:?}"
    );
}

/// Figma's glass lands as a Glass: its frost radius the blur, its refraction
/// the bend, its depth, dispersion and light angle as they are, its light's
/// strength the white rim's alpha, and no white veil. Not reported.
///
/// flip: the `GLASS` arm in `figma_in`'s effects removed → fails at the report
/// (the glass is left out).
#[test]
fn a_glass_lands_as_one() {
    let pane = node(
        "10:2",
        "RECTANGLE",
        (0.0, 0.0, 20.0, 10.0),
        json!({
            "effects": [{ "type": "GLASS", "radius": 8, "refraction": 0.5, "depth": 20,
                          "dispersion": 0.25, "lightAngle": 45, "lightIntensity": 0.8 }],
        }),
    );
    let r = import(fetched(vec![pane], json!({}), &[]));
    assert!(r.report.is_empty(), "{:?}", r.report);
    let fx = r.doc.get(one(&r.doc, "10:2")).unwrap().effects().to_vec();
    let [ref e] = fx[..] else {
        panic!("one effect: {fx:?}");
    };
    let mastik_core::EffectKind::Glass(g) = &e.kind else {
        panic!("not a glass: {fx:?}");
    };
    assert_eq!((g.blur, g.frost, g.bend, g.depth), (8.0, 0.0, 0.5, 20.0));
    assert_eq!((g.dispersion, g.rim.angle), (0.25, 45.0));
    assert!((g.rim.color.components[3] - 0.8).abs() < 1e-6);
}

/// Figma's progressive blur lands as a ramp: `startRadius` at `startOffset` to
/// `radius` at `endOffset`, both on the normalised box, linear.
/// flip: `blur_of` ignoring `blurType` → fails at the ramp.
#[test]
fn a_progressive_blur_lands_as_a_ramp() {
    let glass = node(
        "10:2",
        "RECTANGLE",
        (0.0, 0.0, 20.0, 10.0),
        json!({
            "effects": [{
                "type": "LAYER_BLUR",
                "blurType": "PROGRESSIVE",
                "radius": 4,
                "startRadius": 20,
                "startOffset": { "x": 0.5, "y": 0.0 },
                "endOffset": { "x": 0.5, "y": 0.8 },
            }],
        }),
    );
    let r = import(fetched(vec![glass], json!({}), &[]));
    let fx = r.doc.get(one(&r.doc, "10:2")).unwrap().effects().to_vec();
    let want = mastik_core::EffectKind::LayerBlur {
        radius: 20.0,
        ramp: Some(mastik_core::BlurRamp {
            end: 4.0,
            from: mastik_core::kurbo::Point::new(0.5, 0.0),
            to: mastik_core::kurbo::Point::new(0.5, 0.8),
            ease: mastik_core::RampEase::Linear,
        }),
    };
    assert_eq!(fx[0].kind, want);
}

/// What the reader builds is a document the loader accepts.
#[test]
fn an_imported_file_saves_and_loads() {
    let turned = node(
        "9:1",
        "ELLIPSE",
        (0.0, 0.0, 20.0, 10.0),
        json!({
            "relativeTransform": [[0, -1, 5], [1, 0, 5]],
            "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 1,
            "effects": [{ "type": "DROP_SHADOW", "radius": 4, "offset": { "x": 0, "y": 2 },
                          "color": { "r": 0, "g": 0, "b": 0, "a": 0.25 } }],
        }),
    );
    let r = import(fetched(vec![turned], json!({}), &[]));
    let t = r.doc.get(one(&r.doc, "9:1")).unwrap().transform();
    assert_eq!(
        t * Point::new(1.0, 0.0),
        Point::new(5.0, 6.0),
        "turned a quarter"
    );
    let bytes = mastik_core::io::save(&r.doc).unwrap();
    mastik_core::io::load(&bytes).expect("the document loads");
}

/// An arrow `strokeCap` marks both ends of a line with its marker and a butt
/// cap, and the one cap put on both ends is reported.
/// flip: `markers` reading `LINE_ARROW` as `Arrow` → fails at the open arrow.
#[test]
fn an_arrow_cap_marks_both_ends() {
    use mastik_core::Marker;
    let line = |id: &str, cap: &str| {
        node(
            id,
            "LINE",
            (0.0, 0.0, 40.0, 0.0),
            json!({ "strokes": [solid(rgb(0.0, 0.0, 0.0))], "strokeWeight": 2, "strokeCap": cap }),
        )
    };
    let r = import(fetched(
        vec![line("4:1", "LINE_ARROW"), line("4:2", "TRIANGLE_FILLED")],
        json!({}),
        &[],
    ));
    let ends = |id: &str| {
        let s = &r.doc.get(one(&r.doc, id)).unwrap().paint().strokes[0].value;
        (s.start, s.end, s.cap)
    };
    let butt = mastik_core::kurbo::Cap::Butt;
    assert_eq!(ends("4:1"), (Marker::OpenArrow, Marker::OpenArrow, butt));
    assert_eq!(ends("4:2"), (Marker::Arrow, Marker::Arrow, butt));
    let row = r
        .report
        .iter()
        .find(|u| u.what == "Arrow caps")
        .expect("the caps are reported");
    assert!(row.count.starts_with("2 "), "{}", row.count);
}

/// A node's interactions come in as reactions: a click navigating by smart
/// animate with its duration and easing and no side, as Figma's carries none, a
/// Shift-arrow key named as the players name it, a link to a frame not brought
/// in and a trigger with no counterpart counted; the canvas's starting point is
/// a flow.
///
/// flip: `figma_curve` not reading `EASE_IN_AND_OUT` → fails at the timing;
/// `figma_transition` giving every kind the left side → fails at "no side";
/// `key_name` naming 39 `ArrowRight` → fails at "the player's name".
#[test]
fn interactions_come_in_as_reactions_and_starting_points_as_flows() {
    use mastik_core::prototype::{Action, Direction, Easing, Timing, TransitionKind, Trigger};
    let go = json!({ "type": "NODE", "destinationId": "2:1", "navigation": "NAVIGATE",
        "transition": { "type": "SMART_ANIMATE", "duration": 0.3,
                        "easing": { "type": "EASE_IN_AND_OUT" } } });
    let button = node(
        "1:2",
        "RECTANGLE",
        (10.0, 10.0, 40.0, 20.0),
        json!({ "interactions": [
            { "trigger": { "type": "ON_CLICK" }, "actions": [go, { "type": "BACK" }] },
            { "trigger": { "type": "MOUSE_UP" }, "actions": [{ "type": "BACK" }] },
            { "trigger": { "type": "ON_HOVER" }, "actions": [
                { "type": "NODE", "destinationId": "9:9", "navigation": "OVERLAY" }
            ] },
            { "trigger": { "type": "ON_KEY_DOWN", "keyCodes": [16, 39] },
              "actions": [{ "type": "BACK" }] },
        ] }),
    );
    let home = node(
        "1:1",
        "FRAME",
        (0.0, 0.0, 200.0, 100.0),
        json!({ "children": [button] }),
    );
    let cart = node("2:1", "FRAME", (300.0, 0.0, 200.0, 100.0), json!({}));
    let file = json!({
        "name": "Shop",
        "document": { "id": "0:0", "type": "DOCUMENT", "children": [{
            "id": "0:1", "name": "Flows", "type": "CANVAS", "children": [home, cart],
            "flowStartingPoints": [{ "nodeId": "1:1", "name": "Checkout" }],
        }]},
    });
    let mut f = Fetched::default();
    f.0.insert("file.json".into(), file.to_string().into_bytes());
    let r = import(f);
    let doc = &r.doc;
    let reactions = doc.get(one(doc, "1:2")).unwrap().reactions();
    assert_eq!(reactions.len(), 2, "the hover's one link went nowhere");
    assert_eq!(reactions[0].value.trigger, Trigger::Click);
    assert_eq!(
        reactions[1].value.trigger,
        Trigger::Key {
            key: "Right".into(),
            shift: true
        },
        "the player's name"
    );
    let actions: Vec<&Action> = reactions[0]
        .value
        .actions
        .iter()
        .map(|k| &k.value)
        .collect();
    match actions[..] {
        [Action::Navigate { to, transition, .. }, Action::Back] => {
            assert_eq!(*to, one(doc, "2:1"), "goes to Cart");
            assert_eq!(transition.kind, TransitionKind::SmartAnimate);
            assert_eq!(transition.direction, Direction::None, "no side");
            assert_eq!(
                transition.timing,
                Timing::Ease {
                    curve: Easing::EaseInOut,
                    ms: 300
                }
            );
        }
        _ => panic!("{actions:?}"),
    }
    let page = doc.page_of(one(doc, "1:1")).unwrap();
    let flows = &doc.page(page).unwrap().flows;
    assert_eq!(flows.len(), 1);
    assert_eq!(
        (flows[0].value.name.as_str(), flows[0].value.start),
        ("Checkout", one(doc, "1:1"))
    );
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert!(rows.contains(&("Prototype interactions", "1")), "{rows:?}");
    assert!(
        rows.contains(&("Prototype links to layers not brought in", "1")),
        "{rows:?}"
    );
}

/// A group whose `relativeTransform` is all zeros, a placement no child's can be
/// read inside, stands at its box's corner and the file reads.
/// flip: `world_of` returning the singular placement → fails at "the file reads".
#[test]
fn a_group_with_a_singular_placement_stands_at_its_box() {
    let inner = node("1:3", "RECTANGLE", (10.0, 10.0, 10.0, 10.0), json!({}));
    let mut group = node(
        "1:2",
        "GROUP",
        (0.0, 0.0, 30.0, 30.0),
        json!({ "children": [inner],
                "absoluteBoundingBox": { "x": 40, "y": 50, "width": 30, "height": 30 } }),
    );
    group["relativeTransform"] = json!([[0, 0, 0], [0, 0, 0]]);
    let r = import(fetched(vec![group], json!({}), &[]));
    let g = r.doc.get(one(&r.doc, "1:2")).unwrap();
    assert_eq!(g.transform(), Affine::translate((40.0, 50.0)));
    assert!(
        r.doc
            .get(one(&r.doc, "1:3"))
            .unwrap()
            .transform()
            .is_finite()
    );
}

/// A run in another family than its node keeps its own face's optical size, and
/// one in a family nothing knows none, whatever the node's is.
/// flip: `Builder::text` writing no `CharAttr::Variations` → fails at "Inter in
/// another family's node".
#[test]
fn a_run_keeps_its_own_familys_optical_size() {
    let text = |id: &str, family: &str, run: &str| {
        node(
            id,
            "TEXT",
            (0.0, 0.0, 200.0, 40.0),
            json!({ "characters": "Pay now",
                    "style": { "fontFamily": family, "fontSize": 40, "fontWeight": 400,
                               "textAutoResize": "WIDTH_AND_HEIGHT" },
                    "characterStyleOverrides": [7, 7, 7],
                    "styleOverrideTable": { "7": { "fontFamily": run } } }),
        )
    };
    let children = vec![
        text("T", "No Such Family", "Inter"),
        text("U", "Inter", "No Such Family"),
        text("V", "Inter", "DM Sans"),
    ];
    let mut f = fetched(children, json!({}), &[]);
    f.0.insert(
        mastik_core::figma_in::OPTICAL_SIZES.into(),
        br#"{ "dm sans": 14.5 }"#.to_vec(),
    );
    let r = import(f);
    // The first run's optical size and the rest's.
    let opsz = |name: &str| {
        let kind = r.doc.get(one(&r.doc, name)).unwrap().kind();
        let NodeKind::Text {
            style,
            spans,
            content,
            ..
        } = kind
        else {
            panic!("{name} is text");
        };
        let of = |style: &mastik_core::TextStyle| {
            let mut axes = style.variations.iter();
            axes.find(|a| a.tag == mastik_core::OPSZ).map(|a| a.value)
        };
        let runs = spans.runs(style, content.len());
        assert_eq!(runs.len(), 2, "the fixture: {name} has two runs");
        [of(&runs[0].1), of(&runs[1].1)]
    };
    let [inter, none] = opsz("T");
    assert!(
        inter.is_some() && none.is_none(),
        "Inter in another family's node"
    );
    assert_eq!(opsz("U"), [None, inter], "and the other way round");
    assert_eq!(opsz("V"), [Some(14.5), inter], "a family the app named");
}

/// Text in a variable face keeps `opsz` at the face's default, as Figma draws it,
/// so large Inter sets as wide as in Figma rather than in its narrower display
/// cut; a family core cannot find keeps optical size on auto.
/// flip: `type_style` without `pinned_optical_size` → fails at "pinned to Inter's
/// default".
#[test]
fn text_keeps_the_faces_default_optical_size() {
    use mastik_core::{OPSZ, TextRef};
    let text = |id: &str, family: &str| {
        node(
            id,
            "TEXT",
            (0.0, 0.0, 151.0, 41.0),
            json!({ "characters": "Database",
                    "style": { "fontFamily": family, "fontSize": 34, "fontWeight": 400,
                               "textAutoResize": "WIDTH_AND_HEIGHT" } }),
        )
    };
    let r = import(fetched(
        vec![text("T", "Inter"), text("U", "No Such Family")],
        json!({}),
        &[],
    ));
    let style = |name: &str| match r.doc.get(one(&r.doc, name)).unwrap().kind() {
        NodeKind::Text { style, .. } => style.clone(),
        other => panic!("{name} is text: {other:?}"),
    };
    let default = mastik_core::text::family_axes("Inter")
        .into_iter()
        .find(|a| a.tag == OPSZ)
        .expect("bundled Inter has an optical size axis")
        .default;
    let opsz = |name: &str| {
        style(name)
            .variations
            .iter()
            .find(|a| a.tag == OPSZ)
            .map(|a| a.value)
    };
    assert_eq!(opsz("T"), Some(default), "pinned to Inter's default");
    assert_eq!(opsz("U"), None, "an unknown family keeps auto");
    // Figma lays the word out 151 units wide at this size; the display cut is
    // some 9% narrower.
    let kind = r.doc.get(one(&r.doc, "T")).unwrap().kind().clone();
    let width = mastik_core::text::measure(TextRef::of(&kind).unwrap()).width();
    assert!(
        (width - 151.0).abs() < 3.0,
        "as wide as Figma sets it: {width}"
    );
}
