//! Penpot import (`mastik_core::penpot_in`): shapes placed from page space into
//! their parents', paints, text, library colours, components linked by
//! `shapeRef` with their overrides kept, and what has no counterpart reported.

use mastik_core::foreign::Archive;
use mastik_core::image::ImageSink;
use mastik_core::image::{ImageEntry, ImageFit, ImageFormat, ImageId, ImageSource};
use mastik_core::kurbo::{Affine, Cap};
use mastik_core::peniko::{self, Color};
use mastik_core::penpot_in::{Read, read};
use mastik_core::{BrushSource, Document, IdSource, NodeId, NodeKind, TextSizing};
use serde_json::{Value, json};
use std::collections::BTreeMap;

const ROOT: &str = "00000000-0000-0000-0000-000000000000";
const FILE: &str = "f1";
const PAGE: &str = "p1";

#[derive(Default)]
struct Files(BTreeMap<String, Vec<u8>>);

impl Archive for Files {
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        self.0.get(name).cloned()
    }
    fn names(&mut self) -> Vec<String> {
        self.0.keys().cloned().collect()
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

fn shape(id: &str, kind: &str, parent: &str, (x, y, w, h): (f64, f64, f64, f64)) -> Value {
    json!({
        "id": id, "name": id, "type": kind, "parentId": parent,
        "x": x, "y": y, "width": w, "height": h,
        "selrect": { "x": x, "y": y, "width": w, "height": h },
        "transform": { "a": 1, "b": 0, "c": 0, "d": 1, "e": 0, "f": 0 },
    })
}

/// An export of one file and one page whose root holds `top`, every shape in
/// `shapes`, with `extra` entries beside them.
fn export(top: &[&str], shapes: Vec<Value>, extra: &[(&str, Value)]) -> Files {
    let mut files = Files::default();
    let mut put = |name: String, v: Value| {
        files.0.insert(name, v.to_string().into_bytes());
    };
    put(
        "manifest.json".into(),
        json!({ "type": "penpot/export-files", "version": 1,
                "files": [{ "id": FILE, "name": "Brand kit" }] }),
    );
    put(
        format!("files/{FILE}.json"),
        json!({ "id": FILE, "name": "Brand kit" }),
    );
    put(
        format!("files/{FILE}/pages/{PAGE}.json"),
        json!({ "id": PAGE, "name": "Main", "index": 0 }),
    );
    let mut root = shape(ROOT, "frame", ROOT, (0.0, 0.0, 0.01, 0.01));
    root["shapes"] = json!(top);
    put(format!("files/{FILE}/pages/{PAGE}/{ROOT}.json"), root);
    for s in shapes {
        let id = s["id"].as_str().unwrap().to_owned();
        put(format!("files/{FILE}/pages/{PAGE}/{id}.json"), s);
    }
    for (name, v) in extra {
        put((*name).to_owned(), v.clone());
    }
    files
}

fn import(mut files: Files) -> Read {
    let mut ids = IdSource::new(0x9E);
    read(&mut files, &mut ids, &mut Pictures).expect("the export reads")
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

fn solid(doc: &Document, id: NodeId) -> BrushSource {
    doc.get(id).unwrap().paint().fills[0].brush.clone()
}

/// A shape's `exports` land as its export settings: a typed suffix kept, the
/// scale's own marker left for Mastik to add, a format Mastik lacks counted.
/// A vector's `@2x` is typed, since Mastik derives none for it; a 2× PNG named
/// plainly gains Mastik's marker, which is counted.
/// flip: `exports` not reading `exports` → fails at the rows' count;
/// `take_foreign_suffix` comparing with the scale's marker alone → fails at the
/// SVG row.
#[test]
fn export_settings_land_with_their_format_scale_and_suffix() {
    let mut icon = shape("I", "rect", ROOT, (0.0, 0.0, 24.0, 24.0));
    icon["exports"] = json!([
        { "type": "png", "scale": 2, "suffix": "@2x" },
        { "type": "jpeg", "scale": 1, "suffix": "-dark" },
        { "type": "avif", "scale": 1, "suffix": "" },
        { "type": "svg", "scale": 2, "suffix": "@2x" },
        { "type": "png", "scale": 3, "suffix": "" },
    ]);
    let r = import(export(&["I"], vec![icon], &[]));
    let rows: Vec<mastik_core::ExportSpec> = r
        .doc
        .get(one(&r.doc, "I"))
        .unwrap()
        .exports()
        .iter()
        .map(|k| k.value.clone())
        .collect();
    assert_eq!(rows.len(), 4, "{rows:?}");
    assert_eq!(rows[0].format, mastik_core::ExportFormat::Png);
    assert_eq!(rows[0].scale, mastik_core::ExportScale::Times(2.0));
    assert_eq!(rows[0].suffix, "", "the marker is Mastik's to add");
    assert_eq!(rows[1].format, mastik_core::ExportFormat::Jpeg);
    assert_eq!(rows[1].suffix, "-dark");
    assert_eq!(rows[2].format, mastik_core::ExportFormat::Svg);
    assert_eq!(rows[2].suffix, "@2x", "a vector derives no marker");
    assert_eq!(rows[3].effective_suffix(), "@3x");
    let what: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(
        what,
        [
            "Export formats Mastik lacks",
            "Export names without their scale"
        ]
    );
}

/// A board on the page and a rect in it, both stored in page space, land with
/// the rect placed in the board's space; a turned rect turns about its centre.
#[test]
fn shapes_are_placed_in_their_parents_space() {
    let mut board = shape("B", "frame", ROOT, (100.0, 50.0, 300.0, 200.0));
    board["shapes"] = json!(["R", "T"]);
    board["fills"] = json!([{ "fillColor": "#0000ff", "fillOpacity": 1 }]);
    let mut rect = shape("R", "rect", "B", (110.0, 70.0, 40.0, 20.0));
    rect["r1"] = json!(6);
    rect["fills"] = json!([{ "fillColor": "#ff0000", "fillOpacity": 0.5 }]);
    let mut turned = shape("T", "rect", "B", (200.0, 100.0, 20.0, 20.0));
    turned["transform"] = json!({ "a": 0, "b": 1, "c": -1, "d": 0, "e": 0, "f": 0 });
    let r = import(export(&["B"], vec![board, rect, turned], &[]));
    let doc = &r.doc;
    assert_eq!(r.name, "Brand kit");
    let b = one(doc, "B");
    assert!(matches!(
        doc.get(b).unwrap().kind(),
        NodeKind::Artboard { .. }
    ));
    assert!(
        doc.get(b).unwrap().clip(),
        "a board hides what passes its edge"
    );
    let rn = doc.get(one(doc, "R")).unwrap();
    assert_eq!(rn.parent(), Some(b));
    assert_eq!(rn.transform(), Affine::translate((10.0, 20.0)));
    assert!(
        matches!(rn.kind(), NodeKind::Rect { corner_radii, .. } if corner_radii.top_left == 6.0)
    );
    assert_eq!(
        solid(doc, one(doc, "R")),
        BrushSource::Literal(mastik_core::Brush::Solid(
            Color::from_rgba8(255, 0, 0, 255).multiply_alpha(0.5)
        ))
    );
    // Turned a quarter about (210, 110), its corner lands at (220, 100) on the page.
    let t = doc.get(one(doc, "T")).unwrap().transform();
    let corner = Affine::translate((100.0, 50.0)) * t * mastik_core::kurbo::Point::ZERO;
    assert!(
        (corner.x - 220.0).abs() < 1e-9 && (corner.y - 100.0).abs() < 1e-9,
        "{corner:?}"
    );
}

/// A path's page-space outline is moved into its own space at its box's corner.
#[test]
fn a_path_is_read_from_page_space() {
    let mut path = shape("P", "path", ROOT, (0.0, 0.0, 0.0, 0.0));
    path["selrect"] = json!({ "x": 10, "y": 20, "width": 30, "height": 40 });
    path["content"] = json!("M10,20L40,60ZZ");
    let r = import(export(&["P"], vec![path], &[]));
    let node = r.doc.get(one(&r.doc, "P")).unwrap();
    assert_eq!(node.transform(), Affine::translate((10.0, 20.0)));
    let NodeKind::Path { path, .. } = node.kind() else {
        panic!("a path");
    };
    assert_eq!(path.to_svg(), "M0,0 L30,40 Z");
}

/// A text's paragraphs are joined by line breaks; its first leaf is the default
/// and a bolder leaf a span; its box grows as Penpot's says.
#[test]
fn text_leaves_become_a_default_and_spans() {
    let mut t = shape("T", "text", ROOT, (0.0, 0.0, 200.0, 40.0));
    t["growType"] = json!("auto-height");
    let leaf = |text: &str, weight: &str| {
        json!({ "text": text, "fontFamily": "Work Sans", "fontSize": "16", "fontWeight": weight,
                "fills": [{ "fillColor": "#112233", "fillOpacity": 1 }] })
    };
    t["content"] = json!({ "type": "root", "children": [{ "type": "paragraph-set", "children": [
        { "type": "paragraph", "textAlign": "center", "children": [leaf("Hello ", "400"), leaf("world", "700")] },
        { "type": "paragraph", "children": [leaf("Second", "400")] },
    ]}]});
    let r = import(export(&["T"], vec![t], &[]));
    let NodeKind::Text {
        content,
        style,
        spans,
        sizing,
        paragraph,
        ..
    } = r.doc.get(one(&r.doc, "T")).unwrap().kind()
    else {
        panic!("a text");
    };
    assert_eq!(content, "Hello world\nSecond");
    assert_eq!(
        (style.font_family.as_str(), style.font_size),
        ("Work Sans", 16.0)
    );
    assert_eq!(*sizing, TextSizing::AutoHeight(200.0));
    assert_eq!(paragraph.align, mastik_core::TextAlign::Center);
    let bold: Vec<_> = spans
        .as_slice()
        .iter()
        .filter(|s| matches!(s.attr, mastik_core::CharAttr::Weight(700)))
        .map(|s| s.range())
        .collect();
    assert_eq!(bold, vec![6..11]);
    assert_eq!(r.families.get("Work Sans"), Some(&3));
}

/// A text whose first run is filled with a gradient comes in filled with it,
/// not black; a later run's gradient, which has no span to go in, is counted.
/// flip: `text_kind` reading only `fillColor` for the ink → fails at "a gradient".
#[test]
fn a_texts_gradient_fill_comes_in() {
    let mut t = shape("T", "text", ROOT, (0.0, 0.0, 200.0, 40.0));
    let gradient = json!({ "fillColorGradient": {
        "type": "linear", "startX": 0.0, "startY": 0.0, "endX": 1.0, "endY": 0.0, "width": 1.0,
        "stops": [{ "offset": 0, "color": "#ff0000" }, { "offset": 1, "color": "#0000ff" }],
    }});
    let leaf = |text: &str| json!({ "text": text, "fontFamily": "Work Sans", "fontSize": "16", "fills": [gradient] });
    t["content"] = json!({ "type": "root", "children": [{ "type": "paragraph-set", "children": [
        { "type": "paragraph", "children": [leaf("Hello "), leaf("world")] },
    ]}]});
    let r = import(export(&["T"], vec![t], &[]));
    let fill = solid(&r.doc, one(&r.doc, "T"));
    assert!(
        matches!(fill, BrushSource::Literal(mastik_core::Brush::Gradient(_))),
        "a gradient: {fill:?}"
    );
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(
        rows,
        ["Gradient and picture fills on later text runs"],
        "counted"
    );
}

/// A library colour is a colour variable a fill naming it is bound to.
#[test]
fn a_library_colour_is_a_variable_its_fills_are_bound_to() {
    let mut rect = shape("R", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    rect["fills"] = json!([{ "fillColor": "#ff0000", "fillOpacity": 1, "fillColorRefId": "C1" }]);
    let colour = json!({ "id": "C1", "name": "Red", "path": "Brand", "color": "#ff0000" });
    let r = import(export(
        &["R"],
        vec![rect],
        &[(&format!("files/{FILE}/colors/C1.json"), colour)],
    ));
    let var = r.doc.variables().iter().next().expect("the colour");
    assert_eq!(var.name, "Brand/Red");
    assert_eq!(
        solid(&r.doc, one(&r.doc, "R")),
        BrushSource::Bound {
            var: var.id,
            alpha: 1.0
        }
    );
}

/// A half-clear library colour, whose opacity Penpot copies into the fill, is
/// drawn half clear once, by the variable. flip: bind with the fill's own
/// opacity in `brush` → fails at the alpha.
#[test]
fn a_library_colours_opacity_is_not_applied_twice() {
    let mut rect = shape("R", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    rect["fills"] = json!([{ "fillColor": "#ff0000", "fillOpacity": 0.5, "fillColorRefId": "C1" }]);
    let colour = json!({ "id": "C1", "name": "Veil", "color": "#ff0000", "opacity": 0.5 });
    let r = import(export(
        &["R"],
        vec![rect],
        &[(&format!("files/{FILE}/colors/C1.json"), colour)],
    ));
    let BrushSource::Bound { alpha, .. } = solid(&r.doc, one(&r.doc, "R")) else {
        panic!("bound to the colour");
    };
    assert_eq!(alpha, 1.0);
}

/// A main is a component, and its instance — each shape naming the main shape
/// it copies — is linked to it node by node, keeping a fill it overrides.
/// flip: skip the links in `components` → fails at the root's link.
#[test]
fn an_instance_is_linked_to_its_main_and_keeps_its_overrides() {
    let mut main = shape("M", "frame", ROOT, (0.0, 0.0, 100.0, 40.0));
    main["mainInstance"] = json!(true);
    main["componentRoot"] = json!(true);
    main["shapes"] = json!(["MR"]);
    let mut mr = shape("MR", "rect", "M", (10.0, 10.0, 20.0, 20.0));
    mr["fills"] = json!([{ "fillColor": "#00ff00", "fillOpacity": 1 }]);
    let mut inst = shape("I", "frame", ROOT, (200.0, 0.0, 100.0, 40.0));
    inst["componentRoot"] = json!(true);
    inst["shapeRef"] = json!("M");
    inst["shapes"] = json!(["IR"]);
    let mut ir = shape("IR", "rect", "I", (210.0, 10.0, 20.0, 20.0));
    ir["shapeRef"] = json!("MR");
    ir["fills"] = json!([{ "fillColor": "#0000ff", "fillOpacity": 1 }]);
    let r = import(export(&["M", "I"], vec![main, mr, inst, ir], &[]));
    let doc = &r.doc;
    let (m, i) = (one(doc, "M"), one(doc, "I"));
    assert!(doc.get(m).unwrap().component());
    assert_eq!(doc.get(i).unwrap().link(), Some(m));
    assert_eq!(
        doc.get(one(doc, "IR")).unwrap().link(),
        Some(one(doc, "MR"))
    );
    assert_eq!(
        solid(doc, one(doc, "IR")),
        BrushSource::Literal(mastik_core::Brush::Solid(Color::from_rgba8(0, 0, 255, 255))),
        "the override survives the link"
    );
    assert!(r.report.is_empty(), "{:?}", r.report);
}

/// An instance whose main is not in the export is kept as plain layers.
#[test]
fn an_instance_of_a_missing_main_is_kept_plain() {
    let mut inst = shape("I", "frame", ROOT, (0.0, 0.0, 10.0, 10.0));
    inst["componentRoot"] = json!(true);
    inst["shapeRef"] = json!("elsewhere");
    let r = import(export(&["I"], vec![inst], &[]));
    assert_eq!(r.doc.get(one(&r.doc, "I")).unwrap().link(), None);
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Instances whose main is not in the file"]);
    let bytes = mastik_core::io::save(&r.doc).unwrap();
    mastik_core::io::load(&bytes).expect("the document loads");
}

/// An instance whose layer's `shapeRef` names a layer of another main is kept
/// plain and reported, the commit refusing its links, and the mains still come in.
///
/// flip: `Builder::components` committing its links with `?` → the import fails
/// at `import`.
#[test]
fn an_instance_the_link_rules_refuse_is_kept_plain() {
    let main = |id: &str, child: &str, x: f64| {
        let mut m = shape(id, "frame", ROOT, (x, 0.0, 40.0, 40.0));
        m["mainInstance"] = json!(true);
        m["componentRoot"] = json!(true);
        m["shapes"] = json!([child]);
        [m, shape(child, "rect", id, (x, 0.0, 10.0, 10.0))]
    };
    let [c, cr] = main("C", "CR", 0.0);
    let [d, dr] = main("D", "DR", 100.0);
    let mut inst = shape("I", "frame", ROOT, (200.0, 0.0, 40.0, 40.0));
    inst["componentRoot"] = json!(true);
    inst["shapeRef"] = json!("C");
    inst["shapes"] = json!(["IR"]);
    let mut ir = shape("IR", "rect", "I", (200.0, 0.0, 10.0, 10.0));
    ir["shapeRef"] = json!("DR");
    let r = import(export(&["C", "D", "I"], vec![c, cr, d, dr, inst, ir], &[]));
    let doc = &r.doc;
    assert!(doc.get(one(doc, "C")).unwrap().component(), "C is a main");
    assert_eq!(doc.get(one(doc, "I")).unwrap().link(), None, "kept plain");
    assert!(
        r.report
            .iter()
            .any(|u| u.what == "Instances that did not match their main"),
        "{:?}",
        r.report.iter().map(|u| u.what).collect::<Vec<_>>()
    );
}

/// A layer left out (an SVG layer, a shape missing from the export) does not
/// leave a gap its later siblings are placed past, on the page or in a group.
/// flip: place each child at its position in `shapes` → the read fails.
#[test]
fn a_left_out_layer_does_not_push_its_siblings_out_of_range() {
    let mut board = shape("B", "frame", ROOT, (0.0, 0.0, 100.0, 100.0));
    board["shapes"] = json!(["S", "gone", "R"]);
    let svg = shape("S", "svg-raw", "B", (0.0, 0.0, 10.0, 10.0));
    let rect = shape("R", "rect", "B", (0.0, 0.0, 10.0, 10.0));
    let after = shape("A", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    let r = import(export(
        &["S2", "B", "A"],
        vec![board, svg.clone(), rect, after, {
            let mut s = svg;
            s["id"] = json!("S2");
            s
        }],
        &[],
    ));
    let doc = &r.doc;
    let b = one(doc, "B");
    assert_eq!(doc.get(b).unwrap().children(), [one(doc, "R")]);
    let page = doc.page_ids().next().unwrap();
    assert_eq!(doc.get(page).unwrap().children(), [b, one(doc, "A")]);
}

/// A masked group whose first shape is a board keeps its shapes unmasked, a
/// board inside a boolean is left out, each counted, and the export reads.
/// flip: drop the `holds_board` check before `SetMask` → the read fails at
/// `import`; drop the `barred` refusal in `shape` → the same.
#[test]
fn a_board_as_a_mask_or_in_a_boolean_does_not_fail_the_export() {
    let mut group = shape("G", "group", ROOT, (0.0, 0.0, 10.0, 10.0));
    group["maskedGroup"] = json!(true);
    group["shapes"] = json!(["MB", "GR"]);
    let mut boolean = shape("O", "bool", ROOT, (0.0, 0.0, 10.0, 10.0));
    boolean["shapes"] = json!(["OR", "OB"]);
    let r = import(export(
        &["G", "O"],
        vec![
            group,
            shape("MB", "frame", "G", (0.0, 0.0, 10.0, 10.0)),
            shape("GR", "rect", "G", (0.0, 0.0, 10.0, 10.0)),
            boolean,
            shape("OR", "rect", "O", (0.0, 0.0, 10.0, 10.0)),
            shape("OB", "frame", "O", (0.0, 0.0, 10.0, 10.0)),
        ],
        &[],
    ));
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert!(rows.contains(&("Boards used as masks", "1")), "{rows:?}");
    assert!(
        rows.contains(&("Frames inside booleans or masks", "1")),
        "{rows:?}"
    );
    assert!(!r.doc.get(one(&r.doc, "MB")).unwrap().mask());
    let o = one(&r.doc, "O");
    assert_eq!(r.doc.get(o).unwrap().children(), [one(&r.doc, "OR")]);
}

/// A masked group whose mask lists each child twice at every level is asked
/// whether it holds a board in time linear in its shapes, and comes in masked.
/// flip: `holds_board` walking every listing again with no seen set → the
/// test does not return.
#[test]
fn a_mask_listing_its_children_twice_is_read_at_once() {
    let mut group = shape("G", "group", ROOT, (0.0, 0.0, 10.0, 10.0));
    group["maskedGroup"] = json!(true);
    group["shapes"] = json!(["s1", "GR"]);
    let mut shapes = vec![group, shape("GR", "rect", "G", (0.0, 0.0, 10.0, 10.0))];
    for i in 1..60 {
        let parent = if i == 1 {
            "G".to_string()
        } else {
            format!("s{}", i - 1)
        };
        let mut s = shape(&format!("s{i}"), "group", &parent, (0.0, 0.0, 10.0, 10.0));
        let next = format!("s{}", i + 1);
        s["shapes"] = json!([next.clone(), next]);
        shapes.push(s);
    }
    shapes.push(shape("s60", "rect", "s59", (0.0, 0.0, 10.0, 10.0)));
    let started = std::time::Instant::now();
    let r = import(export(&["G"], shapes, &[]));
    assert!(started.elapsed().as_secs() < 5, "read at once");
    assert!(r.doc.get(one(&r.doc, "s1")).unwrap().mask(), "masked");
}

/// Penpot lists fills and strokes topmost first, so they come in reversed, and
/// a dashed or dotted stroke takes Penpot's pattern for its width.
/// flip: drop the `.rev()` on the fills in `style` → fails at the fill order.
#[test]
fn paints_stack_as_penpot_draws_them() {
    let mut rect = shape("R", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    rect["fills"] = json!([
        { "fillColor": "#ff0000", "fillOpacity": 1 },
        { "fillColor": "#0000ff", "fillOpacity": 1 },
    ]);
    rect["strokes"] = json!([
        { "strokeColor": "#000000", "strokeWidth": 2, "strokeStyle": "dotted" },
        { "strokeColor": "#ffffff", "strokeWidth": 2, "strokeStyle": "dashed" },
    ]);
    let r = import(export(&["R"], vec![rect], &[]));
    let paint = r.doc.get(one(&r.doc, "R")).unwrap().paint();
    let colour = |b: &BrushSource| match b {
        BrushSource::Literal(mastik_core::Brush::Solid(c)) => {
            let c = c.to_rgba8();
            [c.r, c.g, c.b]
        }
        other => panic!("{other:?}"),
    };
    let fills: Vec<[u8; 3]> = paint.fills.iter().map(|f| colour(&f.brush)).collect();
    assert_eq!(
        fills,
        [[0, 0, 255], [255, 0, 0]],
        "the first listed is on top"
    );
    let strokes: Vec<([u8; 3], Vec<f64>, Cap)> = paint
        .strokes
        .iter()
        .map(|s| (colour(&s.brush), s.dashes.clone(), s.cap))
        .collect();
    assert_eq!(
        strokes,
        [
            ([255, 255, 255], vec![12.0, 12.0], Cap::Butt),
            ([0, 0, 0], vec![0.0, 7.0], Cap::Round)
        ],
        "Penpot's dots are round"
    );
    assert!(r.report.is_empty(), "{:?}", r.report);
}

/// A background blur lands as one, hidden as Penpot hid it, and a layer blur
/// beside it stays a layer blur at twice its value, Penpot's value being the
/// deviation itself. flip: the `"background-blur"` arm in `penpot_in` back to
/// a report → fails at the length of `G`'s stack.
#[test]
fn a_background_blur_lands_as_one() {
    let mut glass = shape("G", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    glass["blur"] = json!({ "type": "background-blur", "value": 8, "hidden": true });
    let mut soft = shape("S", "rect", ROOT, (20.0, 0.0, 10.0, 10.0));
    soft["blur"] = json!({ "type": "layer-blur", "value": 4, "hidden": false });
    let r = import(export(&["G", "S"], vec![glass, soft], &[]));
    assert!(r.report.is_empty(), "{:?}", r.report);
    let kind = |name| {
        let fx = r.doc.get(one(&r.doc, name)).unwrap().effects().to_vec();
        assert_eq!(fx.len(), 1, "{fx:?}");
        (fx[0].kind.clone(), fx[0].visible)
    };
    assert!(matches!(
        kind("G"),
        (mastik_core::EffectKind::BackgroundBlur { radius, .. }, false) if radius == 8.0
    ));
    assert!(matches!(
        kind("S"),
        (mastik_core::EffectKind::LayerBlur { radius, .. }, true) if radius == 8.0
    ));
}

/// A background blur under its own `backgroundBlur` key, as current Penpot
/// writes it, lands beside a layer blur on the same shape.
/// flip: `penpot_in` reading only `blur` → fails at the stack's length.
#[test]
fn a_background_blur_under_its_own_key_lands_beside_a_layer_blur() {
    let mut glass = shape("G", "rect", ROOT, (0.0, 0.0, 10.0, 10.0));
    glass["blur"] = json!({ "type": "layer-blur", "value": 2, "hidden": false });
    glass["backgroundBlur"] = json!({ "type": "background-blur", "value": 6, "hidden": false });
    let r = import(export(&["G"], vec![glass], &[]));
    let fx = r.doc.get(one(&r.doc, "G")).unwrap().effects().to_vec();
    assert_eq!(fx.len(), 2, "{fx:?}");
    assert!(
        matches!(fx[0].kind, mastik_core::EffectKind::LayerBlur { radius, .. } if radius == 4.0)
    );
    assert!(matches!(
        fx[1].kind,
        mastik_core::EffectKind::BackgroundBlur { radius, .. } if radius == 6.0
    ));
}

/// A group that lists itself, and two groups that list each other, read with
/// each shape placed once and the repeat reported. flip: drop the
/// `nodes.contains_key` test in `shape` → fails at `one(doc, "G")`, the group
/// placed again at every level down to the depth limit.
#[test]
fn a_shape_listed_inside_itself_is_placed_once() {
    let mut own = shape("G", "group", ROOT, (0.0, 0.0, 10.0, 10.0));
    own["shapes"] = json!(["G"]);
    let mut a = shape("A", "group", ROOT, (0.0, 0.0, 10.0, 10.0));
    a["shapes"] = json!(["B"]);
    let mut b = shape("B", "group", "A", (0.0, 0.0, 10.0, 10.0));
    b["shapes"] = json!(["A"]);
    let r = import(export(&["G", "A"], vec![own, a, b], &[]));
    let doc = &r.doc;
    let (g, a, b) = (one(doc, "G"), one(doc, "A"), one(doc, "B"));
    assert!(doc.get(g).unwrap().children().is_empty());
    assert_eq!(doc.get(a).unwrap().children(), [b]);
    assert!(doc.get(b).unwrap().children().is_empty());
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert_eq!(rows, [("Layers listed inside themselves or twice", "2")]);
}

/// A chain of groups thousands deep is cut off and reported, and what came in
/// saves and loads. flip: pass `depth` unchanged to the children in `shape` →
/// the test binary aborts with a stack overflow.
#[test]
fn a_chain_nested_past_the_limit_is_cut_off() {
    let n = 5_000;
    let shapes: Vec<Value> = (0..n)
        .map(|i| {
            let parent = if i == 0 {
                ROOT.to_owned()
            } else {
                format!("G{}", i - 1)
            };
            let mut g = shape(&format!("G{i}"), "group", &parent, (0.0, 0.0, 1.0, 1.0));
            g["shapes"] = json!([format!("G{}", i + 1)]);
            g
        })
        .collect();
    let r = import(export(&["G0"], shapes, &[]));
    let rows: Vec<&str> = r.report.iter().map(|u| u.what).collect();
    assert_eq!(rows, ["Layers nested too deeply"]);
    let bytes = mastik_core::io::save(&r.doc).unwrap();
    mastik_core::io::load(&bytes).expect("the document loads");
}

/// Shapes under a board turned a quarter, or mirrored, land where Penpot puts
/// them on the page: each child is divided by its parent's whole placement.
/// flip: divide by only the parent's translation in `shape` → fails at the
/// rect's corner under the turned board.
#[test]
fn children_of_a_turned_or_mirrored_board_keep_their_place() {
    for (name, m) in [
        (
            "turned",
            json!({ "a": 0, "b": 1, "c": -1, "d": 0, "e": 0, "f": 0 }),
        ),
        (
            "mirrored",
            json!({ "a": -1, "b": 0, "c": 0, "d": 1, "e": 0, "f": 0 }),
        ),
    ] {
        let mut board = shape("B", "frame", ROOT, (100.0, 100.0, 100.0, 100.0));
        board["transform"] = m.clone();
        board["shapes"] = json!(["R", "P"]);
        // Both stored in page space, the rect turned with its board.
        let mut rect = shape("R", "rect", "B", (110.0, 120.0, 20.0, 10.0));
        rect["transform"] = m.clone();
        let mut path = shape("P", "path", "B", (0.0, 0.0, 0.0, 0.0));
        path["selrect"] = json!({ "x": 150, "y": 160, "width": 10, "height": 10 });
        path["content"] = json!("M150,160L160,170");
        let r = import(export(&["B"], vec![board, rect, path], &[]));
        let doc = &r.doc;
        let world = |id| {
            let mut t = Affine::IDENTITY;
            let mut at = Some(id);
            while let Some(n) = at.and_then(|i: NodeId| doc.get(i)) {
                t = n.transform() * t;
                at = n.parent();
            }
            t
        };
        let near = |a: mastik_core::kurbo::Point, b: (f64, f64)| {
            (a.x - b.0).abs() < 1e-9 && (a.y - b.1).abs() < 1e-9
        };
        // Penpot's box turns about its centre (120, 125), as the board's does.
        let c = mastik_core::kurbo::Vec2::new(120.0, 125.0);
        let mm = match &m {
            v if v["a"] == 0 => Affine::new([0.0, 1.0, -1.0, 0.0, 0.0, 0.0]),
            _ => Affine::new([-1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        };
        let expect = Affine::translate(c)
            * mm
            * Affine::translate(-c)
            * mastik_core::kurbo::Point::new(110.0, 120.0);
        let corner = world(one(doc, "R")) * mastik_core::kurbo::Point::ZERO;
        assert!(near(corner, (expect.x, expect.y)), "{name}: {corner:?}");
        let NodeKind::Path { path, .. } = doc.get(one(doc, "P")).unwrap().kind() else {
            panic!("a path");
        };
        let start = match path.elements()[0] {
            mastik_core::kurbo::PathEl::MoveTo(p) => p,
            _ => panic!("starts with a move"),
        };
        assert!(
            near(world(one(doc, "P")) * start, (150.0, 160.0)),
            "{name}: the path stays where the page has it"
        );
    }
}

/// An image layer stretches its picture onto its box, a picture fill keeps its
/// aspect when Penpot says so, a masked group's first shape is its mask, and a
/// board that shows what passes its edge does not clip and keeps its fill out of
/// an export when it says so. flip: give the image
/// layer `image_brush`'s own fit in `shape` → fails at the image layer's fit.
#[test]
fn pictures_masks_and_unclipped_boards_land() {
    let mut board = shape("B", "frame", ROOT, (0.0, 0.0, 400.0, 400.0));
    board["showContent"] = json!(true);
    board["hideFillOnExport"] = json!(true);
    board["shapes"] = json!(["I", "F", "M"]);
    let mut image = shape("I", "image", "B", (0.0, 0.0, 200.0, 100.0));
    image["metadata"] = json!({ "id": "m1", "width": 100, "height": 100 });
    let mut filled = shape("F", "rect", "B", (0.0, 0.0, 50.0, 50.0));
    filled["fills"] = json!([{ "fillImage": { "id": "m1", "keepAspectRatio": true } }]);
    let mut group = shape("M", "group", "B", (0.0, 0.0, 50.0, 50.0));
    group["maskedGroup"] = json!(true);
    group["shapes"] = json!(["MK", "MC"]);
    let mask = shape("MK", "rect", "M", (0.0, 0.0, 50.0, 50.0));
    let masked = shape("MC", "rect", "M", (0.0, 0.0, 80.0, 80.0));
    let mut files = export(&["B"], vec![board, image, filled, group, mask, masked], &[]);
    files.0.insert(
        format!("files/{FILE}/media/m1.json"),
        json!({ "id": "m1", "mediaId": "o1" })
            .to_string()
            .into_bytes(),
    );
    files
        .0
        .insert("objects/o1.png".into(), b"\x89PNG\r\n\x1a\nrest".to_vec());
    let r = import(files);
    let doc = &r.doc;
    assert!(r.report.is_empty(), "{:?}", r.report);
    let picture = |name| match solid(doc, one(doc, name)) {
        BrushSource::Literal(mastik_core::Brush::Image(b)) => (b.image.id.0.clone(), b.image.fit),
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(picture("I"), ("test:12".to_owned(), ImageFit::Crop));
    assert_eq!(picture("F"), ("test:12".to_owned(), ImageFit::Fill));
    assert_eq!(doc.images().count(), 1, "one picture, placed once");
    assert!(doc.get(one(doc, "MK")).unwrap().mask());
    assert!(!doc.get(one(doc, "MC")).unwrap().mask());
    assert!(!doc.get(one(doc, "B")).unwrap().clip());
    assert!(
        doc.get(one(doc, "B")).unwrap().fill_hidden_in_export(),
        "a board that hides its fill on export still does"
    );
}

/// A radial gradient is a circle in the box's fractions, so on a 200×100 box
/// it reaches the box's sides and its top and bottom alike. flip: build it as
/// a circle of the scaled points' distance in `gradient` → fails at the right
/// edge, which a circle of radius 50 never reaches.
#[test]
fn a_radial_gradient_is_an_ellipse_of_the_box() {
    let mut rect = shape("R", "rect", ROOT, (0.0, 0.0, 200.0, 100.0));
    rect["fills"] = json!([{ "fillColorGradient": {
        "type": "radial", "startX": 0.5, "startY": 0.5, "endX": 0.5, "endY": 1.0, "width": 1.0,
        "stops": [{ "offset": 0, "color": "#000000" }, { "offset": 1, "color": "#ffffff" }],
    }}]);
    let r = import(export(&["R"], vec![rect], &[]));
    let BrushSource::Literal(mastik_core::Brush::Gradient(g)) = solid(&r.doc, one(&r.doc, "R"))
    else {
        panic!("a gradient");
    };
    let peniko::GradientKind::Radial(radial) = g.gradient.kind else {
        panic!("radial");
    };
    // The gradient's own unit circle, wherever `transform` places it.
    let (c, radius) = (radial.end_center, f64::from(radial.end_radius));
    let at = |angle: f64| {
        g.transform
            * mastik_core::kurbo::Point::new(c.x + radius * angle.cos(), c.y + radius * angle.sin())
    };
    let near = |p: mastik_core::kurbo::Point, x: f64, y: f64| {
        (p.x - x).abs() < 1e-6 && (p.y - y).abs() < 1e-6
    };
    let edge = [0.0, 0.5, 1.0, 1.5].map(|q| at(q * std::f64::consts::PI));
    let hits = |x: f64, y: f64| edge.iter().any(|&p| near(p, x, y));
    assert!(hits(200.0, 50.0) && hits(0.0, 50.0), "{edge:?}");
    assert!(hits(100.0, 0.0) && hits(100.0, 100.0), "{edge:?}");
}

/// Penpot 1's binary export is told apart from a zip, and an archive with no
/// manifest is refused.
#[test]
fn an_old_or_foreign_archive_is_refused() {
    assert!(mastik_core::penpot_in::is_old_format(&[
        0x01, 0x0b, 0x32, 0x06
    ]));
    assert!(!mastik_core::penpot_in::is_old_format(b"PK\x03\x04rest"));
    let mut ids = IdSource::new(1);
    assert!(read(&mut Files::default(), &mut ids, &mut Pictures).is_err());
}

/// A shape's interactions come in as reactions — a click navigating by a push
/// with its duration, direction and easing, an overlay after a delay with its
/// position, shade and outside click — one with no counterpart counted; the
/// page's flow comes in as one.
///
/// flip: `penpot_transition` reading the animation's type in kebab-case alone →
/// fails at "the push".
#[test]
fn interactions_come_in_as_reactions_and_flows_as_flows() {
    use mastik_core::prototype::{Action, Direction, Easing, Timing, TransitionKind, Trigger};
    let mut button = shape("button", "rect", "home", (10.0, 10.0, 40.0, 20.0));
    button["interactions"] = json!([
        { "eventType": "click", "actionType": "navigate", "destination": "cart",
          "animation": { "animationType": "push", "duration": 250, "easing": "ease-in",
                         "direction": "right" } },
        { "eventType": "after-delay", "delay": 600, "actionType": "open-overlay",
          "destination": "sheet", "overlayPosType": "top-left", "closeClickOutside": false,
          "backgroundOverlay": true },
        { "eventType": "mouse-leave", "actionType": "prev-screen" },
        { "eventType": "mouse-up", "actionType": "prev-screen" },
    ]);
    let mut home = shape("home", "frame", ROOT, (0.0, 0.0, 200.0, 100.0));
    home["shapes"] = json!(["button"]);
    let cart = shape("cart", "frame", ROOT, (300.0, 0.0, 200.0, 100.0));
    let sheet = shape("sheet", "frame", ROOT, (600.0, 0.0, 100.0, 50.0));
    let page = json!({ "id": PAGE, "name": "Main", "index": 0,
        "flows": [{ "id": "fl", "name": "Checkout", "startingFrame": "home" }] });
    let r = import(export(
        &["home", "cart", "sheet"],
        vec![home, button, cart, sheet],
        &[(&format!("files/{FILE}/pages/{PAGE}.json"), page)],
    ));
    let doc = &r.doc;
    let reactions = doc.get(one(doc, "button")).unwrap().reactions();
    assert_eq!(reactions.len(), 3);
    assert_eq!(
        reactions[2].value.trigger,
        Trigger::HoverLeave,
        "mouse leave"
    );
    match &reactions[0].value.actions[0].value {
        Action::Navigate { to, transition, .. } => {
            assert_eq!(*to, one(doc, "cart"));
            assert_eq!(
                (transition.kind, transition.direction, transition.timing),
                (
                    TransitionKind::Push,
                    Direction::Right,
                    Timing::Ease {
                        curve: Easing::EaseIn,
                        ms: 250
                    }
                ),
                "the push"
            );
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(reactions[1].value.trigger, Trigger::After { ms: 600 });
    let Action::OpenOverlay {
        overlay, settings, ..
    } = &reactions[1].value.actions[0].value
    else {
        panic!("an overlay");
    };
    assert_eq!(*overlay, one(doc, "sheet"));
    assert_eq!(
        (settings.position, settings.close_outside),
        (mastik_core::prototype::OverlayPosition::TopLeft, false),
        "the overlay's own settings"
    );
    assert!(settings.backdrop.is_some(), "its shade");
    let page = doc.page_of(one(doc, "home")).unwrap();
    let flows = &doc.page(page).unwrap().flows;
    assert_eq!(flows.len(), 1);
    assert_eq!(flows[0].value.start, one(doc, "home"));
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert_eq!(rows, [("Prototype interactions", "1")]);
}

/// A shape left out (an SVG layer) counts its interactions as left out.
///
/// flip: the `svg-raw` arm of `Builder::shape` not counting its links →
/// fails at the rows.
#[test]
fn a_left_out_shape_counts_its_interactions() {
    let mut raw = shape("raw", "svg-raw", "home", (10.0, 10.0, 40.0, 20.0));
    raw["interactions"] = json!([
        { "eventType": "click", "actionType": "prev-screen" },
    ]);
    let mut home = shape("home", "frame", ROOT, (0.0, 0.0, 200.0, 100.0));
    home["shapes"] = json!(["raw"]);
    let r = import(export(&["home"], vec![home, raw], &[]));
    let rows: Vec<(&str, &str)> = r
        .report
        .iter()
        .map(|u| (u.what, u.count.as_str()))
        .collect();
    assert!(rows.contains(&("Prototype interactions", "1")), "{rows:?}");
}

/// A library exported beside the file has its pages brought in, and the row
/// saying so is about the components they hold.
/// flip: the *Library pages* row filed under `Part::Layers` → fails at the part.
#[test]
fn library_pages_are_reported_under_components() {
    const LIB: &str = "lib";
    let mut lib_root = shape(ROOT, "frame", ROOT, (0.0, 0.0, 0.01, 0.01));
    lib_root["shapes"] = json!([]);
    let extra = [
        (
            "manifest.json",
            json!({ "type": "penpot/export-files", "version": 1,
                    "files": [{ "id": FILE, "name": "Brand kit" }, { "id": LIB, "name": "Library" }],
                    "relations": [[FILE, LIB]] }),
        ),
        ("files/lib.json", json!({ "id": LIB, "name": "Library" })),
        (
            "files/lib/pages/lp.json",
            json!({ "id": "lp", "name": "Parts", "index": 0 }),
        ),
        (
            "files/lib/pages/lp/00000000-0000-0000-0000-000000000000.json",
            lib_root,
        ),
    ];
    let r = import(export(&[], vec![], &extra));
    let rows: Vec<(&str, mastik_core::foreign::Part)> =
        r.report.iter().map(|u| (u.what, u.part)).collect();
    assert_eq!(
        rows,
        [("Library pages", mastik_core::foreign::Part::Components)]
    );
}

/// A typography whose numbers are written as `inf` or `NaN`, which Rust's float
/// parse takes, comes in at the defaults rather than at a clamp of infinity.
/// flip: `num_or` without its finiteness filter → fails at "the default size"
/// (1000, the size's cap).
#[test]
fn a_typography_of_inf_and_nan_reads_at_the_defaults() {
    let typography = json!({ "id": "t1", "name": "Body", "font-family": "Work Sans",
        "font-size": "inf", "letter-spacing": "NaN", "font-weight": "-inf" });
    let r = import(export(
        &[],
        vec![],
        &[(&format!("files/{FILE}/typographies/t1.json"), typography)],
    ));
    let sizes: Vec<f64> = r
        .doc
        .styles()
        .iter()
        .filter_map(|s| match &s.value {
            mastik_core::style::StyleValue::Text(t) => Some(t.font_size),
            _ => None,
        })
        .collect();
    assert_eq!(sizes, [14.0], "the default size");
}
