//! Sketch export (`mastik_export::sketch`): a file whose layers, symbols and
//! assets all name each other, in the structure Sketch insists on, and which
//! `mastik_core::sketch_in` reads back as the document it was written from.

use crate::rich;
use mastik_core::{IdSource, NodeId, NodeKind};
use rich::{Pictures, Zip, fixture, named, s, same_place, unzip};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Every layer of every page, depth first, with the class of the layer it sits in.
fn layers(z: &rich::Unzipped) -> Vec<(String, Value)> {
    fn walk(v: &Value, parent: &str, out: &mut Vec<(String, Value)>) {
        for l in v["layers"].as_array().into_iter().flatten() {
            out.push((parent.to_owned(), l.clone()));
            walk(l, s(l, "_class"), out);
        }
    }
    let mut out = Vec::new();
    for (name, v) in &z.json {
        if name.starts_with("pages/") {
            walk(v, "page", &mut out);
        }
    }
    out
}

fn written() -> (rich::Fixture, rich::Unzipped) {
    let f = fixture();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").expect("written");
    let z = unzip(&out.bytes);
    (f, z)
}

/// Every reference resolves: pages, symbols, overrides, swatches, text styles
/// and pictures; ids are Sketch's upper-case UUIDs, each used once; and an
/// artboard or a master sits only at the top of a page.
#[test]
fn every_reference_in_the_file_resolves() {
    let (_, z) = written();
    let document = &z.json["document.json"];
    for page in document["pages"].as_array().unwrap() {
        assert!(z.json.contains_key(&format!("{}.json", s(page, "_ref"))));
    }
    assert!(z.json.contains_key("meta.json") && z.json.contains_key("user.json"));
    let all = layers(&z);
    let mut ids = BTreeSet::new();
    let is_uuid = |id: &str| {
        id.len() == 36
            && id
                .chars()
                .all(|c| c == '-' || c.is_ascii_digit() || c.is_ascii_uppercase())
    };
    for (parent, l) in &all {
        let id = s(l, "do_objectID");
        assert!(is_uuid(id), "{id}");
        assert!(ids.insert(id.to_owned()), "{id} twice");
        if matches!(s(l, "_class"), "artboard" | "symbolMaster") {
            assert_eq!(parent, "page", "{} below the top", s(l, "name"));
        }
    }
    let masters: BTreeMap<&str, &Value> = all
        .iter()
        .filter(|(_, l)| s(l, "_class") == "symbolMaster")
        .map(|(_, l)| (s(l, "symbolID"), l))
        .collect();
    let swatches: BTreeSet<&str> = document["sharedSwatches"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| s(w, "do_objectID"))
        .collect();
    let text_styles: BTreeSet<&str> = document["layerTextStyles"]["objects"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| s(t, "do_objectID"))
        .collect();
    let mut reached = (0, 0, 0, 0);
    for (_, l) in &all {
        if s(l, "_class") == "symbolInstance" {
            let master = masters[s(l, "symbolID")];
            let inside: BTreeSet<String> = {
                let mut v = Vec::new();
                fn ids(l: &Value, out: &mut Vec<String>) {
                    for c in l["layers"].as_array().into_iter().flatten() {
                        out.push(s(c, "do_objectID").to_owned());
                        ids(c, out);
                    }
                }
                ids(master, &mut v);
                v.into_iter().collect()
            };
            for o in l["overrideValues"].as_array().unwrap() {
                let name = s(o, "overrideName");
                let first = name.split(['/', '_']).next().unwrap();
                assert!(
                    inside.contains(first),
                    "{name} names no layer of its symbol"
                );
                reached.0 += 1;
            }
        }
        for fill in l["style"]["fills"].as_array().into_iter().flatten() {
            if let Some(w) = fill["color"].get("swatchID") {
                assert!(swatches.contains(w.as_str().unwrap()));
                reached.1 += 1;
            }
            if let Some(img) = fill.get("image") {
                assert!(z.raw.contains_key(s(img, "_ref")), "{img}");
                reached.2 += 1;
            }
        }
        if let Some(st) = l.get("sharedStyleID") {
            assert!(text_styles.contains(st.as_str().unwrap()));
            reached.3 += 1;
        }
    }
    assert_eq!(reached.0, 1, "the copy overrides its label");
    assert_eq!(reached.1, 1, "the swatch fill names its swatch");
    assert_eq!(reached.2, 1, "the photo names its picture");
    assert_eq!(reached.3, 1, "the title names its text style");
}

/// The main moves to a Symbols page as a master, and an instance of it stands
/// where it was; the copy is another instance, its label overridden.
#[test]
fn a_main_becomes_a_master_with_an_instance_in_its_place() {
    let (_, z) = written();
    let all = layers(&z);
    let master = all
        .iter()
        .find(|(_, l)| s(l, "_class") == "symbolMaster")
        .map(|(_, l)| l)
        .expect("a master");
    assert_eq!(s(master, "name"), "Button");
    // Its corners round, which a background colour cannot: its paint is a
    // rounded rect at its bottom.
    assert_eq!(master["hasBackgroundColor"], Value::Bool(false));
    let paint = &master["layers"][0];
    assert_eq!(s(paint, "_class"), "rectangle");
    assert_eq!(paint["points"][0]["cornerRadius"].as_f64(), Some(8.0));
    // The screen's one solid fill is the artboard's own background.
    let screen = all
        .iter()
        .find(|(_, l)| s(l, "name") == "Screen")
        .map(|(_, l)| l)
        .unwrap();
    assert_eq!(s(screen, "_class"), "artboard");
    assert_eq!(screen["hasBackgroundColor"], Value::Bool(true));
    let instances: Vec<&Value> = all
        .iter()
        .filter(|(_, l)| s(l, "_class") == "symbolInstance")
        .map(|(_, l)| l)
        .collect();
    assert_eq!(instances.len(), 2, "the main's place and the copy");
    let overrides: Vec<&str> = instances
        .iter()
        .flat_map(|i| i["overrideValues"].as_array().unwrap())
        .map(|o| s(o, "value"))
        .collect();
    assert_eq!(overrides, ["Go"]);
}

/// A frame below a page's top is a group whose first layer carries its paint
/// and clips it.
#[test]
fn a_nested_frame_is_a_group_led_by_its_paint() {
    let (_, z) = written();
    let row = layers(&z)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| s(l, "name") == "Row" && s(l, "_class") == "group")
        .expect("the row, as a group");
    let first = &row["layers"][0];
    assert_eq!(s(first, "_class"), "rectangle");
    assert_eq!(first["hasClippingMask"], Value::Bool(true));
}

/// The mask clips the picture above it, and paints nothing of its own: no
/// fill, no border.
/// flip: `flags` turning off the fills only → fails at the borders.
#[test]
fn a_mask_clips_and_does_not_paint() {
    let (_, z) = written();
    let clip = layers(&z)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| s(l, "name") == "Clip")
        .expect("the mask");
    assert_eq!(clip["hasClippingMask"], Value::Bool(true));
    for key in ["fills", "borders"] {
        let paints = clip["style"][key].as_array().unwrap();
        assert!(!paints.is_empty(), "the fixture: the mask has {key}");
        assert!(paints.iter().all(|f| f["isEnabled"] == false), "{key}");
    }
}

/// A frame's opacity and shadow are drawn once: by the group a nested frame
/// becomes, and by each instance of a main, never again by the paint layer
/// that leads it.
/// flip: `frame_paint` styling its rect with `style_of` → fails at the row's
/// paint layer.
#[test]
fn a_frames_paint_layer_carries_no_effects() {
    let (_, z) = written();
    let all = layers(&z);
    let opacity = |l: &Value| l["style"]["contextSettings"]["opacity"].as_f64();
    let shadows = |l: &Value| l["style"]["shadows"].as_array().map_or(0, Vec::len);
    let row = all
        .iter()
        .map(|(_, l)| l)
        .find(|l| s(l, "name") == "Row" && s(l, "_class") == "group")
        .expect("the row, as a group");
    assert_eq!((opacity(row), shadows(row)), (Some(0.5), 1), "on the group");
    let paint = &row["layers"][0];
    assert_eq!(s(paint, "_class"), "rectangle");
    assert_eq!(
        (opacity(paint), shadows(paint)),
        (Some(1.0), 0),
        "row's paint"
    );
    let master = all
        .iter()
        .map(|(_, l)| l)
        .find(|l| s(l, "_class") == "symbolMaster")
        .expect("the button's master");
    let paint = &master["layers"][0];
    assert_eq!(s(paint, "_class"), "rectangle");
    assert_eq!(shadows(paint), 0, "the master's paint");
    let instances: Vec<&Value> = all
        .iter()
        .map(|(_, l)| l)
        .filter(|l| s(l, "_class") == "symbolInstance")
        .collect();
    assert!(!instances.is_empty() && instances.iter().all(|i| shadows(i) == 1));
}

/// A copy whose label differs from its main's in its runs is written as plain
/// layers, since a string override carries no runs, and the report says so.
/// flip: `text_overrides` taking a `SetText` by its content alone → fails at
/// "plain".
#[test]
fn a_copy_whose_runs_differ_is_written_plain() {
    let f = fixture();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let flipped: Vec<String> = layers(&z)
        .into_iter()
        .filter(|(_, l)| s(l, "name") == "Flipped")
        .map(|(_, l)| s(&l, "_class").to_owned())
        .collect();
    // The group and the rect leading it with its paint.
    assert_eq!(flipped, ["group", "rectangle"], "plain");
    assert!(
        out.approximated
            .iter()
            .any(|a| a.starts_with("Instances that differ"))
    );
}

/// What Sketch cannot hold of the fixture, each once, in the order met.
/// flip: `text_overrides` taking a `SetText` by its content alone → fails at
/// the list, the plain-layers line gone.
#[test]
fn the_report_names_what_sketch_cannot_hold() {
    let f = fixture();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert_eq!(
        out.approximated,
        [
            "Guides, left out",
            "Auto layout, kept at drawn positions",
            "Frames inside frames or groups, as groups",
            "Instances that differ from their main past text, as plain layers",
            "Layout grids, left out",
        ]
    );
}

/// A line's ends go out as the style's marker types and read back as the
/// markers they were; a size other than 100% is Sketch's own, reported.
/// flip: `marker_type` writing an open arrow as 2 → fails at "Arrows".
#[test]
fn line_ends_go_out_as_marker_types_and_read_back() {
    use mastik_core::Marker;
    let f = rich::line_ends();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Lines").unwrap();
    let z = unzip(&out.bytes);
    let style = |name: &str| {
        layers(&z)
            .into_iter()
            .map(|(_, l)| l)
            .find(|l| s(l, "name") == name)
            .unwrap_or_else(|| panic!("{name}"))["style"]
            .clone()
    };
    let codes = |name: &str| {
        let st = style(name);
        (st["startMarkerType"].as_i64(), st["endMarkerType"].as_i64())
    };
    assert_eq!(codes("Arrows"), (Some(1), Some(2)), "Arrows");
    assert_eq!(codes("Bars"), (Some(3), Some(5)), "Bars");
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Line end sizes, drawn at Sketch's own"),
        "{:?}",
        out.approximated
    );
    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let ends = |name: &str| {
        let st = &back
            .doc
            .get(named(&back.doc, name))
            .unwrap()
            .paint()
            .strokes[0]
            .value;
        (st.start, st.end)
    };
    assert_eq!(ends("Arrows"), (Marker::OpenArrow, Marker::Arrow));
    assert_eq!(ends("Bars"), (Marker::Bar, Marker::Circle));
}

/// A stroke of no width is no border, which the format refuses at 0, on a layer
/// and on a frame's border layer; the layer's other stroke gives the options.
/// flip: `paint_into` writing every stroke → the schema refuses it.
#[test]
fn a_stroke_of_no_width_is_no_border() {
    use mastik_core::{Operation, Stroke, Transaction, item::keyed_by_position};
    let mut f = rich::line_ends();
    let stroke = |width, dashes: &[f64]| Stroke {
        width,
        dashes: dashes.to_vec(),
        ..Default::default()
    };
    let [board, arrows] = ["Board", "Arrows"].map(|n| named(&f.doc, n));
    let set = |id, strokes: Vec<Stroke>| Operation::SetStrokes {
        id,
        strokes: keyed_by_position(strokes),
    };
    let edit = Transaction(vec![
        set(board, vec![stroke(0.0, &[])]),
        set(arrows, vec![stroke(0.0, &[]), stroke(3.0, &[4.0, 2.0])]),
    ]);
    f.doc.apply(&edit).unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Bare").unwrap();
    let all = layers(&unzip(&out.bytes));
    let style = |name: &str| {
        let found = all.iter().find(|(_, l)| s(l, "name") == name);
        found.map(|(_, l)| l["style"].clone())
    };
    let line = style("Arrows").expect("the line");
    let borders = line["borders"].as_array().unwrap();
    assert_eq!(borders.len(), 1);
    assert_eq!(borders[0]["thickness"].as_f64(), Some(3.0));
    let dashes = line["borderOptions"]["dashPattern"].as_array().unwrap();
    assert_eq!(dashes.len(), 2, "its own dashes");
    assert!(style("Border").is_none(), "the board draws no border");
    assert!(
        !out.approximated.iter().any(|a| a.contains("different")),
        "{:?}",
        out.approximated
    );
}

/// An Oklab ramp, which Sketch mixes in sRGB, goes as the dense stops that draw
/// it.
/// flip: `gradient` writing the ramp's own stops → fails.
#[test]
fn an_oklab_ramp_goes_as_the_stops_that_draw_it() {
    let f = rich::oklab_board();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Ramp").unwrap();
    let n = rich::most_stops(&unzip(&out.bytes));
    assert!(n > 2, "{n} stops");
}

/// A mesh goes out as its picture, a PNG in `images/` the fill names, and is
/// reported.
/// flip: `paint` answering `None` for a mesh → fails at "the fill's picture".
#[test]
fn a_mesh_goes_out_as_its_picture() {
    let f = rich::mesh_board();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Mesh").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Mesh gradients, as pictures"),
        "{:?}",
        out.approximated
    );
    let z = unzip(&out.bytes);
    let picture = z.raw.keys().find(|k| k.starts_with("images/")).cloned();
    let named = picture
        .as_ref()
        .is_some_and(|p| z.json.values().any(|v| v.to_string().contains(p.as_str())));
    assert!(named, "the fill's picture: {picture:?}");
}

/// A moving picture goes as a PNG of its poster frame, reported: a GIF past its
/// first frame (one at its first frame goes as itself, unreported) and a video.
/// flip: `picture` shipping a GIF's own bytes whatever its poster → fails at
/// "the GIF's poster"; `png::poster` decoding a video at 0 s → fails at "the
/// video's poster".
#[test]
fn a_moving_picture_is_written_as_its_poster_frame() {
    let out = |f: rich::Fixture| {
        let out = crate::sketch_schema::export(&f.doc, &f.res, "Moving").unwrap();
        let stilled = out
            .approximated
            .iter()
            .any(|s| s == mastik_export::svg::STILLED);
        let z = unzip(&out.bytes);
        let files: Vec<(String, Vec<u8>)> = z
            .raw
            .into_iter()
            .filter(|(k, _)| k.starts_with("images/"))
            .collect();
        (stilled, files)
    };
    let (stilled, files) = out(rich::gif_board(0.15));
    let [(name, png)] = &files[..] else {
        panic!("one picture: {files:?}");
    };
    assert!(
        name.ends_with(".png") && rich::centre_is(png, [0, 0, 255]),
        "the GIF's poster: {name}"
    );
    assert!(stilled, "reported");
    let (stilled, files) = out(rich::gif_board(0.0));
    assert!(files.iter().all(|(k, _)| k.ends_with(".gif")), "{files:?}");
    assert!(!stilled, "the first frame is the GIF itself");
    let (stilled, files) = out(rich::video_board(2.0));
    let [(_, png)] = &files[..] else {
        panic!("one picture: {files:?}");
    };
    assert!(
        rich::centre_is(png, rich::VIDEO_SECONDS[2]),
        "the video's poster"
    );
    assert!(stilled, "a video reported");
}

/// An inverted mask, which Sketch draws the right way out, is reported; the
/// plain one above is not.
/// flip: the `mask_inverted` report removed → fails.
#[test]
fn an_inverted_mask_is_reported() {
    let mut f = fixture();
    let clip = named(&f.doc, "Clip");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetMaskInverted {
                id: clip,
                inverted: true,
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Inverted masks, as masks the right way out"),
        "{:?}",
        out.approximated
    );
}

/// A progressive blur goes out as an even blur at its larger radius, reported.
/// flip: the blur written at `radius` (the start) → fails at the radius.
#[test]
fn a_progressive_blur_goes_out_even_at_its_larger_radius() {
    let mut f = fixture();
    let avatar = named(&f.doc, "Avatar");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetEffects {
                id: avatar,
                effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::LayerBlur {
                        radius: 4.0,
                        ramp: Some(mastik_core::BlurRamp::down(24.0)),
                    },
                )]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Progressive blurs, written even at the larger radius"),
        "{:?}",
        out.approximated
    );
    let z = unzip(&out.bytes);
    let (_, layer) = layers(&z)
        .into_iter()
        .find(|(_, l)| s(l, "name") == "Avatar")
        .expect("the avatar");
    assert_eq!(layer["style"]["blur"]["radius"], 24.0, "{}", layer["style"]);
}

/// A text override inside a nested copy that its master writes as plain layers
/// names the text by its own id there; every path resolves segment by segment,
/// through symbol instances only, to a text layer.
/// flip: `override_path` prefixing the nearest copy whether or not it is
/// written as an instance → fails at the resolution.
#[test]
fn an_override_through_a_plain_nested_copy_resolves() {
    use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
    use mastik_core::{
        Document, Fill, Operation, Resolved, TextSizing, TextStyle, Transaction, build::Placement,
        item::keyed_by_position, peniko::Color,
    };
    let mut ids = IdSource::new(0x5E);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let [n, t, m] = [(); 3].map(|_| ids.mint());
    let frame = |id, w, x| Operation::CreateNode {
        id,
        parent: root,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(w, 60.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate((x, 0.0))),
        name: None,
    };
    doc.apply(&Transaction(vec![
        frame(n, 100.0, 0.0),
        Operation::CreateNode {
            id: t,
            parent: n,
            index: 0,
            kind: NodeKind::Text {
                content: "Hi".into(),
                style: Box::new(TextStyle::default()),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::SetComponent {
            id: n,
            component: true,
        },
        frame(m, 200.0, 200.0),
    ]))
    .unwrap();
    let copy_into = |doc: &mut Document, ids: &mut IdSource, main, parent| {
        let (tx, made) = mastik_core::build::insert_subtrees(
            doc,
            ids,
            &[Placement {
                nodes: doc.capture_subtree(main).unwrap(),
                parent,
                index: None,
            }],
            Default::default(),
        );
        doc.apply(&tx).unwrap();
        made[0]
    };
    // M holds a copy of N with a fill of its own, which M's master writes plain.
    let r = copy_into(&mut doc, &mut ids, n, m);
    doc.apply(&Transaction(vec![
        Operation::SetFills {
            id: r,
            fills: keyed_by_position([Fill {
                brush: mastik_core::Brush::Solid(Color::from_rgb8(9, 9, 9)).into(),
                visible: true,
            }]),
        },
        Operation::SetComponent {
            id: m,
            component: true,
        },
    ]))
    .unwrap();
    let i = copy_into(&mut doc, &mut ids, m, root);
    let text = doc
        .get(doc.get(i).unwrap().children()[0])
        .unwrap()
        .children()[0];
    doc.apply(&Transaction(vec![Operation::SetText {
        id: text,
        content: "Yo".into(),
        spans: Default::default(),
        para_spans: Default::default(),
    }]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let out = crate::sketch_schema::export(&doc, &res, "Nested").unwrap();
    let z = unzip(&out.bytes);
    let all = layers(&z);
    let masters: BTreeMap<&str, &Value> = all
        .iter()
        .filter(|(_, l)| s(l, "_class") == "symbolMaster")
        .map(|(_, l)| (s(l, "symbolID"), l))
        .collect();
    fn find<'a>(l: &'a Value, id: &str) -> Option<&'a Value> {
        l["layers"].as_array()?.iter().find_map(|c| {
            (s(c, "do_objectID") == id)
                .then_some(c)
                .or_else(|| find(c, id))
        })
    }
    let mut reached = 0;
    for (_, inst) in all
        .iter()
        .filter(|(_, l)| s(l, "_class") == "symbolInstance")
    {
        for o in inst["overrideValues"].as_array().unwrap() {
            let name = s(o, "overrideName");
            let path = name
                .strip_suffix("_stringValue")
                .expect("a string override");
            let mut master = masters[s(inst, "symbolID")];
            let segments: Vec<&str> = path.split('/').collect();
            for (k, seg) in segments.iter().enumerate() {
                let layer = find(master, seg).unwrap_or_else(|| panic!("{name}: {seg}"));
                if k + 1 == segments.len() {
                    assert_eq!(s(layer, "_class"), "text", "{name}");
                } else {
                    assert_eq!(s(layer, "_class"), "symbolInstance", "{name}: {seg}");
                    master = masters[s(layer, "symbolID")];
                }
            }
            reached += 1;
        }
    }
    assert_eq!(reached, 1, "the copy of M overrides its text");
}

/// A rect turned 30° clockwise is its unturned frame about the same centre,
/// turned 30° counter-clockwise in Sketch's sense.
#[test]
fn a_turned_rect_keeps_its_frame() {
    let (_, z) = written();
    let turned = layers(&z)
        .into_iter()
        .map(|(_, l)| l)
        .find(|l| (l["rotation"].as_f64().unwrap_or(0.0) + 30.0).abs() < 1e-6)
        .expect("the turned rect");
    assert!((turned["frame"]["width"].as_f64().unwrap() - 60.0).abs() < 1e-9);
    assert!((turned["frame"]["height"].as_f64().unwrap() - 30.0).abs() < 1e-9);
}

/// Writing the same document twice gives the same bytes.
#[test]
fn the_same_document_writes_the_same_file() {
    let f = fixture();
    let a = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let b = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(a.bytes == b.bytes);
}

/// Export settings go out named as Mastik names their files and come back through
/// `sketch_in` as they went out, a prefix and a typed suffix included.
/// flip: `Writer::exports` writing every row's `namingScheme` as 0 → fails at
/// the read-back's prefixed row; writing the raw suffix → fails at the names.
#[test]
fn export_settings_read_back_as_they_were() {
    let mut f = fixture();
    let screen = named(&f.doc, "Screen");
    let mut prefixed = mastik_core::ExportSpec::new(
        mastik_core::ExportFormat::Svg,
        mastik_core::ExportScale::Times(1.0),
    );
    prefixed.prefix = "icons/".into();
    let mut suffixed = mastik_core::ExportSpec::new(
        mastik_core::ExportFormat::Jpeg,
        mastik_core::ExportScale::Width(960),
    );
    suffixed.suffix = "-big".into();
    let rows = [
        mastik_core::ExportSpec::new(
            mastik_core::ExportFormat::Png,
            mastik_core::ExportScale::Times(2.0),
        ),
        prefixed,
        suffixed,
    ];
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetExports {
                id: screen,
                exports: mastik_core::item::keyed_by_position(rows.clone()),
            },
        ]))
        .expect("set the screen's exports");
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    fn preset_names(v: &Value, out: &mut Vec<String>) {
        match v {
            Value::Object(o) => {
                if o.get("_class").and_then(Value::as_str) == Some("exportFormat") {
                    out.push(s(v, "name").to_owned());
                }
                o.values().for_each(|c| preset_names(c, out));
            }
            Value::Array(a) => a.iter().for_each(|c| preset_names(c, out)),
            _ => {}
        }
    }
    let mut names = Vec::new();
    unzip(&out.bytes)
        .json
        .values()
        .for_each(|v| preset_names(v, &mut names));
    assert_eq!(
        names,
        ["@2x", "icons/", "-big"],
        "named as Mastik names them"
    );
    let mut ids = IdSource::new(0x9F);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let ours: Vec<mastik_core::ExportSpec> = back
        .doc
        .get(named(&back.doc, "Screen"))
        .unwrap()
        .exports()
        .iter()
        .map(|k| k.value.clone())
        .collect();
    assert_eq!(ours, rows);
}

/// Sketch's reader takes the file back: the layers in their places, the swatch
/// still bound, the title in its style, and the copy an instance of the
/// button with its own label.
/// flip: `place` writing the rotation unnegated → fails at the turned rect's
/// corners, whose bounds alone agree.
#[test]
fn sketch_import_reads_the_export_back() {
    let f = fixture();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let doc = back.doc;
    for name in ["Screen", "Title", "Clip", "Glow", "Turned"] {
        same_place(&f, &doc, name);
    }
    let bound = doc
        .page_ids()
        .flat_map(|p| mastik_core::build::subtree_nodes(&doc, &[p]))
        .find_map(|id| {
            doc.get(id)?
                .paint()
                .fills
                .iter()
                .find_map(|fl| fl.brush.var())
        })
        .expect("a bound fill");
    assert_eq!(doc.variables().get(bound).unwrap().name, "Brand/Primary");
    assert!(
        doc.get(named(&doc, "Title"))
            .unwrap()
            .styles()
            .text
            .is_some()
    );
    let labels: Vec<NodeId> = doc
        .page_ids()
        .flat_map(|p| mastik_core::build::subtree_nodes(&doc, &[p]))
        .filter(|&id| doc.get(id).is_some_and(|n| n.name() == "Label"))
        .collect();
    let contents: BTreeSet<String> = labels
        .iter()
        .filter_map(|&id| match doc.get(id).unwrap().kind() {
            NodeKind::Text { content, .. } => Some(content.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        contents,
        BTreeSet::from(["Go".to_owned(), "Press".to_owned()])
    );
    assert!(
        labels
            .iter()
            .any(|&id| doc.get(id).unwrap().link().is_some())
    );
}

/// A pinned group's layers are written as scaling with it (nothing pinned, 63),
/// so Sketch resizes them as Mastik does, and the reader pins the group again.
/// flip: `flags` writing each layer's own insets inside the group, or
/// `scales_with_group` asking only the layer's parent (*Dot* → 9) → fails at
/// the layers' constraints.
#[test]
fn a_pinned_groups_layers_scale_with_it() {
    let f = rich::pinned_icon();
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Icon").unwrap();
    let all = layers(&unzip(&out.bytes));
    let constraint = |name: &str| {
        let (_, l) = all.iter().find(|(_, l)| s(l, "name") == name).unwrap();
        l["resizingConstraint"].as_i64()
    };
    assert_eq!(
        // Sketch's boolean holds *Nib* as an operand path.
        (constraint("Bar"), constraint("Dot"), constraint("Operand")),
        (Some(63), Some(63), Some(63)),
        "the layers' constraints, through a nested group and a boolean"
    );
    let mut ids = IdSource::new(0x9D);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    assert_eq!(
        back.doc.get(named(&back.doc, "Art")).unwrap().insets(),
        f.doc.get(named(&f.doc, "Art")).unwrap().insets(),
        "the group pinned again"
    );
}

/// Whether some object in `v` answers `pred`.
fn any_object(v: &Value, pred: &dyn Fn(&serde_json::Map<String, Value>) -> bool) -> bool {
    match v {
        Value::Object(m) => pred(m) || m.values().any(|c| any_object(c, pred)),
        Value::Array(a) => a.iter().any(|c| any_object(c, pred)),
        _ => false,
    }
}

/// A glass goes out as a background blur (Sketch's blur type 3) of its blur
/// radius alone, and the report says so.
/// flip: the `Glass` arm in `sketch`'s effects writing nothing → fails at the
/// written blur.
#[test]
fn a_glass_goes_out_as_its_background_blur_and_is_reported() {
    let mut f = fixture();
    let glow = named(&f.doc, "Glow");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetEffects {
                id: glow,
                effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::Glass(mastik_core::Glass::default()),
                )]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Glass, as a background blur"),
        "{:?}",
        out.approximated
    );
    let z = unzip(&out.bytes);
    assert!(
        z.json.values().any(|v| any_object(v, &|m| {
            m.get("_class") == Some(&Value::from("blur"))
                && m.get("type").and_then(Value::as_i64) == Some(3)
                && m.get("radius").and_then(Value::as_f64) == Some(16.0)
        })),
        "the glass's blur as Sketch's background blur"
    );
}

/// A texture has no Sketch form: it is left out and the report says so.
/// flip: the `Texture` arm in `sketch`'s effects reporting nothing → fails at
/// the assert.
#[test]
fn a_texture_is_left_out_and_reported() {
    let mut f = fixture();
    let glow = named(&f.doc, "Glow");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetEffects {
                id: glow,
                effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::Texture(mastik_core::noise::Texture::default()),
                )]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated.iter().any(|s| s == "Texture, left out"),
        "{:?}",
        out.approximated
    );
}

/// A layer whose opacity is bound goes out at the opacity it draws, not at the
/// binding's literal 0, and reads back so.
/// flip: `effects_style` reading `Node::opacity` → fails at the written opacity.
#[test]
fn a_bound_opacity_goes_out_as_drawn() {
    let f = rich::opacity_bound("Glow", 60.0);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let (_, glow) = layers(&unzip(&out.bytes))
        .into_iter()
        .find(|(_, l)| s(l, "name") == "Glow")
        .expect("the glow");
    let opacity = glow["style"]["contextSettings"]["opacity"]
        .as_f64()
        .unwrap();
    assert!(
        (opacity - 0.6).abs() < 1e-6,
        "the written opacity: {opacity}"
    );
    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let drawn = back.doc.drawn_opacity(named(&back.doc, "Glow"));
    assert!((drawn - 0.6).abs() < 1e-6, "read back: {drawn}");
}

/// A horizontal line's gradient stroke goes out as a gradient border, its ramp
/// along the line, though its frame has no height.
/// flip: `Paint::to_fraction` refusing a frame flat on one axis → fails at "one
/// border".
#[test]
fn a_gradient_on_a_flat_line_goes_out() {
    use mastik_core::kurbo::Point;
    use mastik_core::peniko::{Color, Gradient};
    let mut f = fixture();
    let screen = named(&f.doc, "Screen");
    let line = IdSource::new(0x11E).mint();
    let ramp = Gradient::new_linear(Point::new(0.0, 0.0), Point::new(300.0, 0.0)).with_stops([
        (0.0_f32, Color::from_rgba8(0, 0, 0, 255)),
        (1.0_f32, Color::from_rgba8(0, 0, 0, 0)),
    ]);
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::CreateNode {
                id: line,
                parent: screen,
                index: 0,
                kind: NodeKind::Line {
                    end: Point::new(300.0, 0.0),
                },
                transform: Some(mastik_core::kurbo::Affine::translate((20.0, 50.0))),
                name: Some("Divider".into()),
            },
            mastik_core::Operation::SetStrokes {
                id: line,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    brush: mastik_core::Brush::Gradient(ramp.into()).into(),
                    width: 2.0,
                    ..Default::default()
                }]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let (_, divider) = layers(&unzip(&out.bytes))
        .into_iter()
        .find(|(_, l)| s(l, "name") == "Divider")
        .expect("the divider");
    let borders = divider["style"]["borders"].as_array().unwrap();
    assert_eq!(borders.len(), 1, "one border: {divider}");
    assert_eq!(borders[0]["fillType"], 1, "a gradient: {divider}");
    let g = &borders[0]["gradient"];
    assert_eq!(g["stops"].as_array().map(Vec::len), Some(2), "{g}");
}

/// A bulleted text's paragraph spacing goes out as Sketch's space after a
/// paragraph: a paragraph takes the next one's, so a spacing of the second's
/// own sits after the first. The bullets, the gutter, the end indent and the
/// right-to-left direction, which Sketch's closed paragraph style cannot hold,
/// are each reported and left out.
/// flip: `text` giving a paragraph its own spacing → fails at "after the first";
/// `text` not reporting a marker → fails at "the list".
#[test]
fn a_lists_spacing_goes_out_and_its_bullets_and_gutter_are_reported() {
    use mastik_core::{Length, ListMarker, ParaAttr, ParagraphStyle};
    let mut f = fixture();
    let title = named(&f.doc, "Title");
    let paragraph = ParagraphStyle {
        indent_start: Length::Px(16.0),
        indent_end: Length::Px(4.0),
        direction: mastik_core::TextDirection::Rtl,
        marker: Some(ListMarker::Disc),
        ..ParagraphStyle::default()
    };
    // "B" alone has a spacing of its own.
    let para_spans = mastik_core::ParaSpans::from_parts(
        vec![mastik_core::Span {
            start: 2,
            end: 4,
            attr: ParaAttr::Spacing(Length::Px(24.0)),
        }],
        &paragraph,
    );
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetParagraphStyle {
                id: title,
                paragraph: paragraph.clone(),
                spans: None,
            },
            mastik_core::Operation::SetText {
                id: title,
                content: "A\nB\nC".into(),
                spans: Default::default(),
                para_spans,
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    for said in [
        "Lists, written as plain paragraphs",
        "Paragraph indents, left out",
        "Paragraph end indents, left out",
        "Right-to-left paragraphs, set left to right",
    ] {
        assert!(
            out.approximated.iter().any(|s| s == said),
            "the list: {said} in {:?}",
            out.approximated
        );
    }
    let (_, text) = layers(&unzip(&out.bytes))
        .into_iter()
        .find(|(_, l)| s(l, "name") == "Title")
        .expect("the title");
    let attrs = text["attributedString"]["attributes"].as_array().unwrap();
    let spacing: Vec<&Value> = attrs
        .iter()
        .map(|a| &a["attributes"]["paragraphStyle"]["paragraphSpacing"])
        .collect();
    assert_eq!(
        spacing,
        [&serde_json::json!(24.0), &Value::Null, &Value::Null],
        "after the first"
    );
    // Only the keys Sketch's schema gives a paragraph style.
    for a in attrs {
        let keys = a["attributes"]["paragraphStyle"].as_object().unwrap();
        assert!(
            keys.keys().all(|k| [
                "_class",
                "alignment",
                "maximumLineHeight",
                "minimumLineHeight",
                "paragraphSpacing",
                "allowsDefaultTighteningForTruncation"
            ]
            .contains(&k.as_str())),
            "{keys:?}"
        );
    }
}

/// A star turned a quarter, which goes out with its turn in its points, keeps
/// its shadow falling where the canvas puts it, and its picture fill, which
/// Sketch lays upright, is reported.
/// flip: `effects_style` writing a baked layer's offset as stored → fails at
/// "the turned offset".
#[test]
fn a_turned_stars_shadow_turns_with_it() {
    use mastik_core::kurbo::{Affine, Size, Vec2};
    let mut f = fixture();
    let screen = named(&f.doc, "Screen");
    let star = IdSource::new(0x57A).mint();
    let shadow =
        mastik_core::Effect::new(mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
            offset: Vec2::new(0.0, 8.0),
            blur: 4.0,
            spread: 0.0,
            color: mastik_core::peniko::Color::from_rgba8(0, 0, 0, 80),
            blend: mastik_core::BlendMode::Normal,
        }));
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::CreateNode {
                id: star,
                parent: screen,
                index: 0,
                kind: NodeKind::Star {
                    size: Size::new(40.0, 40.0),
                    points: 5,
                    inner_ratio: 0.5,
                    corner_radius: 0.0,
                    corner_smoothing: 0.0,
                },
                transform: Some(
                    Affine::translate((100.0, 100.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2),
                ),
                name: Some("Star".into()),
            },
            mastik_core::Operation::SetEffects {
                id: star,
                effects: mastik_core::item::keyed_by_position([shadow]),
            },
            mastik_core::Operation::SetFills {
                id: star,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(mastik_core::ImageId(
                        "test:photo".into(),
                    ))
                    .into(),
                    visible: true,
                }]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let (_, written) = layers(&unzip(&out.bytes))
        .into_iter()
        .find(|(_, l)| s(l, "name") == "Star")
        .expect("the star");
    let sh = &written["style"]["shadows"][0];
    let (x, y) = (
        sh["offsetX"].as_f64().unwrap(),
        sh["offsetY"].as_f64().unwrap(),
    );
    assert!(
        (x + 8.0).abs() < 1e-6 && y.abs() < 1e-6,
        "the turned offset: ({x}, {y})"
    );
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Pictures in turned shapes, upright"),
        "{:?}",
        out.approximated
    );
}

/// A frame's border is its last layer, over its children and outside a nested
/// frame's clip; a mask inside a nested clipping frame keeps the frame's clip
/// over the layers above it, in a group the clip rect masks whole.
/// flip: `frame_paint` writing the borders on the clip rect → fails at "the
/// board's border last"; the nested frame's children left unwrapped → fails at
/// "the content group".
#[test]
fn a_frames_border_is_over_its_children_and_a_mask_keeps_its_clip() {
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Operation, Stroke, Transaction, item::keyed_by_position};
    let mut f = fixture();
    let (screen, row) = (named(&f.doc, "Screen"), named(&f.doc, "Row"));
    let mut ids = IdSource::new(0xB0D);
    let (cut, above) = (ids.mint(), ids.mint());
    let at = f.doc.get(row).unwrap().children().len();
    let border = || {
        keyed_by_position([Stroke {
            width: 2.0,
            ..Stroke::default()
        }])
    };
    f.doc
        .apply(&Transaction(vec![
            Operation::SetStrokes {
                id: screen,
                strokes: border(),
            },
            Operation::SetStrokes {
                id: row,
                strokes: border(),
            },
            Operation::SetClip {
                id: row,
                clip: true,
            },
            Operation::CreateNode {
                id: cut,
                parent: row,
                index: at,
                kind: NodeKind::Ellipse {
                    size: Size::new(20.0, 20.0),
                    arc: Default::default(),
                },
                transform: Some(Affine::translate((-5.0, -5.0))),
                name: Some("Cut".into()),
            },
            Operation::SetMask {
                id: cut,
                mask: true,
            },
            Operation::CreateNode {
                id: above,
                parent: row,
                index: at + 1,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((-5.0, -5.0))),
                name: Some("Above".into()),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = crate::sketch_schema::export(&f.doc, &f.res, "Fixture").unwrap();
    let all = layers(&unzip(&out.bytes));
    let board = &all
        .iter()
        .find(|(_, l)| s(l, "name") == "Screen" && s(l, "_class") == "artboard")
        .expect("the screen")
        .1;
    let last = board["layers"].as_array().unwrap().last().unwrap();
    assert_eq!(s(last, "name"), "Border", "the board's border last: {last}");
    assert_eq!(last["style"]["fills"], serde_json::json!([]));
    assert!(!last["style"]["borders"].as_array().unwrap().is_empty());
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Board borders, cut at the board's edge"),
        "{:?}",
        out.approximated
    );
    let group = &all
        .iter()
        .find(|(_, l)| s(l, "name") == "Row" && s(l, "_class") == "group")
        .expect("the row")
        .1;
    let kids = group["layers"].as_array().unwrap();
    assert_eq!(
        kids.iter().map(|k| s(k, "name")).collect::<Vec<_>>(),
        ["Clip", "Border"],
        "the border past the clip"
    );
    let clipped = kids[0]["layers"].as_array().unwrap();
    assert_eq!(clipped[0]["hasClippingMask"], Value::Bool(true));
    assert_eq!(clipped[0]["style"]["borders"], serde_json::json!([]));
    assert_eq!(s(&clipped[1], "name"), "Content", "the content group");

    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let doc = back.doc;
    let content = named(&doc, "Content");
    assert!(doc.governing_mask(content).is_some(), "the row's clip");
    assert_eq!(
        doc.governing_mask(named(&doc, "Above")),
        Some(named(&doc, "Cut"))
    );
}

/// The Sketch round trip draws what it was written from: a flipped outline, a
/// half-transparent layer, one faded by a bound opacity, a stroked frame with a
/// child over its edge and a clipping frame holding a mask, rendered through
/// the CPU backend before and after, compared pixel by pixel within a few levels.
/// flip: `Placed::write` dropping `isFlippedVertical` → fails at the
/// comparison, the mirrored rect's rounded corner on the wrong side; the
/// layer's `contextSettings` opacity held at 1 → fails there too.
#[test]
fn the_sketch_round_trip_renders_as_the_original() {
    use mastik_core::kurbo::{Affine, BezPath, RoundedRectRadii, Size};
    use mastik_core::peniko::Color;
    use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
    use mastik_core::{
        Brush, Document, Fill, Operation, Resolved, Stroke, StrokeAlign, Transaction,
        item::keyed_by_position,
    };
    use mastik_export::png::{RasterOpts, raster_of};

    let mut ids = IdSource::new(0x5E7);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let [
        screen,
        arrow,
        corner,
        ghost,
        framed,
        over,
        window,
        mask,
        under,
        faint,
    ] = [(); 10].map(|_| ids.mint());
    let (mode, fade) = (ids.mint_mode(), ids.mint_var());
    let frame = |w: f64, h: f64| NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let rect = |w: f64, h: f64| NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let mut path = BezPath::new();
    // Lopsided both ways, so a lost mirror on either axis shows.
    path.move_to((0.0, 0.0));
    path.line_to((40.0, 8.0));
    path.line_to((0.0, 30.0));
    path.line_to((10.0, 12.0));
    path.close_path();
    let fill = |id, c: Color| Operation::SetFills {
        id,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(c).into(),
            visible: true,
        }]),
    };
    let create = |id, parent, index, kind, at: Affine, name: &str| Operation::CreateNode {
        id,
        parent,
        index,
        kind,
        transform: Some(at),
        name: Some(name.into()),
    };
    let ops = vec![
        create(
            screen,
            page,
            0,
            frame(220.0, 160.0),
            Affine::IDENTITY,
            "Screen",
        ),
        fill(screen, Color::WHITE),
        create(
            arrow,
            screen,
            0,
            NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
            Affine::new([-1.0, 0.0, 0.0, 1.0, 60.0, 10.0]),
            "Arrow",
        ),
        fill(arrow, Color::from_rgba8(200, 30, 40, 255)),
        // Sketch holds a rect's mirror as a turn and a vertical flip: one
        // rounded corner says where it went.
        create(
            corner,
            screen,
            1,
            NodeKind::Rect {
                size: Size::new(40.0, 30.0),
                corner_radii: RoundedRectRadii::new(14.0, 0.0, 0.0, 0.0),
                corner_smoothing: 0.0,
            },
            Affine::new([-1.0, 0.0, 0.0, 1.0, 170.0, 10.0]),
            "Corner",
        ),
        fill(corner, Color::from_rgba8(120, 40, 160, 255)),
        create(
            ghost,
            screen,
            1,
            rect(40.0, 30.0),
            Affine::translate((80.0, 10.0)),
            "Ghost",
        ),
        fill(ghost, Color::from_rgba8(20, 60, 200, 255)),
        Operation::SetOpacity {
            id: ghost,
            opacity: 0.5,
        },
        create(
            framed,
            screen,
            2,
            frame(60.0, 50.0),
            Affine::translate((10.0, 60.0)),
            "Framed",
        ),
        fill(framed, Color::from_rgba8(240, 220, 120, 255)),
        Operation::SetClip {
            id: framed,
            clip: false,
        },
        Operation::SetStrokes {
            id: framed,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Solid(Color::BLACK).into(),
                width: 4.0,
                align: StrokeAlign::Inside,
                ..Stroke::default()
            }]),
        },
        create(
            over,
            framed,
            0,
            rect(40.0, 30.0),
            Affine::translate((40.0, 30.0)),
            "Over",
        ),
        fill(over, Color::from_rgba8(30, 160, 70, 255)),
        create(
            window,
            screen,
            3,
            frame(80.0, 80.0),
            Affine::translate((120.0, 60.0)),
            "Window",
        ),
        Operation::SetClip {
            id: window,
            clip: true,
        },
        create(
            mask,
            window,
            0,
            NodeKind::Ellipse {
                size: Size::new(70.0, 50.0),
                arc: Default::default(),
            },
            Affine::translate((20.0, 20.0)),
            "Lens",
        ),
        fill(mask, Color::BLACK),
        Operation::SetMask {
            id: mask,
            mask: true,
        },
        create(
            under,
            window,
            1,
            rect(100.0, 100.0),
            Affine::translate((-10.0, -10.0)),
            "Under",
        ),
        fill(under, Color::from_rgba8(250, 140, 20, 255)),
        // Its own opacity stays 1; the variable's 30 is what draws.
        Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id: mode,
                name: "A".into(),
            },
            index: 0,
            cells: vec![],
        },
        Operation::AddVariable {
            var: Variable {
                id: fade,
                name: "fade".into(),
                kind: VarKind::Number,
                cells: [(mode, Cell::Number(30.0))].into_iter().collect(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        },
        create(
            faint,
            screen,
            4,
            rect(30.0, 25.0),
            Affine::translate((10.0, 125.0)),
            "Faint",
        ),
        fill(faint, Color::from_rgba8(20, 120, 120, 255)),
        Operation::SetOpacityVar {
            id: faint,
            var: Some(fade),
        },
    ];
    doc.apply(&Transaction(ops)).expect("the fixture");
    let res = Resolved::rebuild(&doc);
    let drawn = doc.drawn_opacity_of(doc.get(faint).expect("made"));
    assert!(
        (drawn - 0.3).abs() < 1e-4,
        "the bound opacity draws: {drawn}"
    );

    let out = crate::sketch_schema::export(&doc, &res, "Round").expect("written");
    let mut back_ids = IdSource::new(0x9E);
    let back = mastik_core::sketch_in::read(&mut Zip::of(out.bytes), &mut back_ids, &mut Pictures)
        .expect("read back")
        .doc;
    let back_res = Resolved::rebuild(&back);
    let opts = RasterOpts::default();
    let before = raster_of(&doc, &res, &[screen], &opts).expect("the original draws");
    let after = raster_of(&back, &back_res, &[named(&back, "Screen")], &opts).expect("it draws");
    assert_eq!(
        (after.width, after.height),
        (before.width, before.height),
        "the same frame"
    );
    let worst = before
        .rgba
        .chunks(4)
        .zip(after.rgba.chunks(4))
        .enumerate()
        .map(|(i, (a, b))| {
            let d = a
                .iter()
                .zip(b)
                .map(|(x, y)| x.abs_diff(*y))
                .max()
                .unwrap_or(0);
            (d, i % before.width as usize, i / before.width as usize)
        })
        .max()
        .unwrap();
    // Anti-aliased edges may land a few levels apart; a moved or missing layer
    // differs by most of the range.
    assert!(
        worst.0 <= 48,
        "the comparison: off by {} at {:?}",
        worst.0,
        (worst.1, worst.2)
    );
}
