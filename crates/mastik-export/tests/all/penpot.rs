//! Penpot export (`mastik_export::penpot`): a file whose shapes, assets and
//! components all name each other, and which `mastik_core::penpot_in` reads back
//! as the document it was written from.

use crate::rich;
use mastik_core::{IdSource, NodeId, NodeKind};
use rich::{Pictures, Zip, fixture, named, s, same_place, unzip};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Every shape names a parent that lists it and a frame that is a board, and
/// every asset a shape names is in the file: what Penpot's import checks.
#[test]
fn every_reference_in_the_file_resolves() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").expect("written");
    let z = unzip(&out.bytes);
    let manifest = &z.json["manifest.json"];
    let file = s(&manifest["files"][0], "id").to_owned();
    assert_eq!(s(manifest, "type"), "penpot/export-files");
    assert!(z.json.contains_key(&format!("files/{file}.json")));

    let mut shapes: BTreeMap<String, Value> = BTreeMap::new();
    for (name, v) in &z.json {
        if name.starts_with(&format!("files/{file}/pages/")) && name.matches('/').count() == 4 {
            shapes.insert(s(v, "id").to_owned(), v.clone());
        }
    }
    let colours: BTreeSet<String> = z
        .json
        .keys()
        .filter(|n| n.contains("/colors/"))
        .map(|n| {
            n.rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".json")
                .to_owned()
        })
        .collect();
    let typographies: BTreeSet<String> = z
        .json
        .keys()
        .filter(|n| n.contains("/typographies/"))
        .map(|n| {
            n.rsplit('/')
                .next()
                .unwrap()
                .trim_end_matches(".json")
                .to_owned()
        })
        .collect();
    let mut refs = (0, 0, 0, 0);
    for (id, shape) in &shapes {
        let parent = &shapes[s(shape, "parentId")];
        let listed = parent["shapes"]
            .as_array()
            .is_some_and(|l| l.iter().any(|c| c.as_str() == Some(id)));
        assert!(
            listed || id == s(shape, "parentId"),
            "{id} not in its parent"
        );
        assert_eq!(s(&shapes[s(shape, "frameId")], "type"), "frame", "{id}");
        for child in shape["shapes"].as_array().into_iter().flatten() {
            let child = child.as_str().unwrap();
            assert_eq!(s(&shapes[child], "parentId"), id, "{child}'s parent");
        }
        for fill in shape["fills"].as_array().into_iter().flatten() {
            if let Some(c) = fill.get("fillColorRefId") {
                assert!(colours.contains(c.as_str().unwrap()));
                refs.0 += 1;
            }
            if let Some(img) = fill.get("fillImage") {
                let media = format!("files/{file}/media/{}.json", s(img, "id"));
                let object = s(&z.json[&media], "mediaId").to_owned();
                let meta = &z.json[&format!("objects/{object}.json")];
                let bytes = &z.raw[&format!("objects/{object}.png")];
                assert_eq!(meta["size"].as_u64(), Some(bytes.len() as u64));
                refs.1 += 1;
            }
        }
        if let Some(t) = shape["content"].get("children") {
            for p in t[0]["children"].as_array().unwrap() {
                for leaf in p["children"].as_array().unwrap() {
                    if let Some(r) = leaf.get("typographyRefId") {
                        assert!(typographies.contains(r.as_str().unwrap()));
                        refs.2 += 1;
                    }
                }
            }
        }
        if let Some(r) = shape.get("shapeRef") {
            assert!(
                shapes.contains_key(r.as_str().unwrap()),
                "{id}'s main layer"
            );
            refs.3 += 1;
        }
        if shape.get("mainInstance").is_some() {
            let c = format!("files/{file}/components/{}.json", s(shape, "componentId"));
            assert_eq!(s(&z.json[&c], "mainInstanceId"), id);
        }
    }
    // The fixture reached each kind of reference.
    assert_eq!(refs.0, 1, "the swatch names its library colour");
    assert_eq!(refs.1, 1, "the photo names its picture");
    assert!(refs.2 >= 2, "the title's runs name their typography");
    assert_eq!(refs.3, 4, "each copy and its label name the main's layers");
}

/// The masked group holds the mask first, then the picture it clips.
#[test]
fn a_mask_and_its_run_become_a_masked_group() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let clip = z
        .json
        .values()
        .find(|v| s(v, "name") == "Clip" && s(v, "type") == "circle")
        .expect("the mask");
    let group = z
        .json
        .values()
        .find(|v| v.get("maskedGroup") == Some(&Value::Bool(true)))
        .expect("a masked group");
    let kids = group["shapes"].as_array().unwrap();
    assert_eq!(kids[0].as_str(), Some(s(clip, "id")));
    assert_eq!(kids.len(), 2);
}

/// A pinned group's layers are written as scaling with it on both axes, since
/// Penpot reads a group child's own constraints, and the group by its insets.
/// flip: `item` writing each layer's own insets inside the group, or
/// `scales_with_group` asking only the layer's parent → fails at the layers'
/// constraints.
#[test]
fn a_pinned_groups_layers_scale_with_it() {
    let f = rich::pinned_icon();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Icon").unwrap();
    let z = unzip(&out.bytes);
    let constraints = |name: &str| {
        let v = z
            .json
            .values()
            .find(|v| s(v, "name") == name)
            .unwrap_or_else(|| panic!("{name}"));
        (
            s(v, "constraintsH").to_owned(),
            s(v, "constraintsV").to_owned(),
        )
    };
    let scale = ("scale".to_owned(), "scale".to_owned());
    assert_eq!(
        (constraints("Bar"), constraints("Dot"), constraints("Nib")),
        (scale.clone(), scale.clone(), scale.clone()),
        "the layers' constraints, through a nested group and a boolean"
    );
    assert_eq!(constraints("Art"), scale, "the group, by its percentages");
}

/// The copy names the layers it copies and lists its overridden text as touched.
#[test]
fn a_copy_names_its_main_and_what_it_overrides() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let copies: Vec<&Value> = z
        .json
        .values()
        .filter(|v| v.get("shapeRef").is_some())
        .collect();
    let root = copies
        .iter()
        .find(|v| v.get("componentRoot").is_some() && s(v, "name") == "Button")
        .expect("the copy's root");
    let label = copies
        .iter()
        .find(|v| s(v, "type") == "text" && s(v, "parentId") == s(root, "id"))
        .unwrap();
    let touched: Vec<&str> = label["touched"]
        .as_array()
        .expect("the label's overrides")
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(touched.contains(&"content-group"), "{touched:?}");
    assert!(
        root.get("touched")
            .is_none_or(|t| { !t.as_array().unwrap().iter().any(|g| g == "content-group") })
    );
}

/// The row is Penpot's flex board at its own width; its growing item fills the
/// row, the other keeps its width, and both stretch across it.
/// flip: a frame hugging under an `auto` width → fails at the row's sizing.
#[test]
fn a_flex_row_keeps_its_sizes() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let shape = |name: &str, kind: &str| {
        z.json
            .values()
            .find(|v| s(v, "name") == name && s(v, "type") == kind)
            .unwrap_or_else(|| panic!("{name}"))
            .clone()
    };
    let row = shape("Row", "frame");
    assert_eq!(s(&row, "layout"), "flex");
    assert_eq!(row["layoutGap"]["columnGap"].as_f64(), Some(12.0));
    assert_eq!(s(&row, "layoutItemHSizing"), "fix");
    let items: Vec<&Value> = z
        .json
        .values()
        .filter(|v| s(v, "parentId") == s(&row, "id"))
        .collect();
    let sizing: BTreeSet<(&str, &str)> = items
        .iter()
        .map(|v| (s(v, "layoutItemHSizing"), s(v, "layoutItemVSizing")))
        .collect();
    assert_eq!(sizing, BTreeSet::from([("fix", "fill"), ("fill", "fill")]));
}

/// A rect turned 30° is its unturned box about the same centre, turned.
#[test]
fn a_turned_rect_keeps_its_box_and_turns_about_its_centre() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let turned = z
        .json
        .values()
        .find(|v| (v["rotation"].as_f64().unwrap_or(0.0) - 30.0).abs() < 1e-6)
        .expect("the turned rect");
    assert!((turned["width"].as_f64().unwrap() - 60.0).abs() < 1e-9);
    assert!((turned["height"].as_f64().unwrap() - 30.0).abs() < 1e-9);
    let t = &turned["transform"];
    let (a, b) = (t["a"].as_f64().unwrap(), t["b"].as_f64().unwrap());
    assert!(
        (a - 30f64.to_radians().cos()).abs() < 1e-9 && (b - 30f64.to_radians().sin()).abs() < 1e-9
    );
}

/// What Penpot cannot hold of the fixture, each once, in the order met.
/// flip: `paints` dropping a hidden fill unreported → fails at the list.
#[test]
fn the_report_names_what_penpot_cannot_hold() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    assert_eq!(
        out.approximated,
        [
            "Guides, left out",
            "Hidden fills, left out",
            "Layout grids, left out",
            "Slices, left out",
        ]
    );
}

/// A fill style, a click reaction, a paragraph's spacing and a line limit,
/// none of which the writer carries, are each reported.
///
/// flip: `Writer::text` without its paragraph row → fails at that row.
#[test]
fn the_report_names_styles_links_and_paragraph_settings() {
    use mastik_core::item::keyed_by_position;
    use mastik_core::prototype::{Action, Reaction, Trigger};
    use mastik_core::{Operation, Transaction};
    let mut f = fixture();
    let (button, title) = (named(&f.doc, "Button"), named(&f.doc, "Title"));
    let mut ids = IdSource::new(0x9F);
    f.doc
        .apply(&Transaction(vec![
            Operation::AddStyle {
                style: mastik_core::style::Style {
                    id: ids.mint_style(),
                    name: "Surface".into(),
                    value: mastik_core::style::StyleValue::Fills(keyed_by_position([
                        mastik_core::Fill {
                            brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::WHITE)
                                .into(),
                            visible: true,
                        },
                    ])),
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetReactions {
                id: button,
                reactions: keyed_by_position([Reaction {
                    trigger: Trigger::Click,
                    actions: keyed_by_position([Action::Back]),
                }]),
            },
            Operation::SetParagraphStyle {
                id: title,
                paragraph: mastik_core::ParagraphStyle {
                    spacing: mastik_core::Length::Px(8.0),
                    ..Default::default()
                },
                spans: None,
            },
            Operation::SetBlockStyle {
                id: title,
                block: mastik_core::BlockStyle {
                    max_lines: 2,
                    ..Default::default()
                },
            },
        ]))
        .expect("the additions");
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    for row in [
        "Fill, stroke and effect styles, written as their values",
        "Prototype links and flows, left out",
        "Paragraph spacing, indents, lists and direction, left out",
        "Line limits, truncation and box trims, left out",
    ] {
        assert!(
            out.approximated.iter().any(|r| r == row),
            "{row}: {:?}",
            out.approximated
        );
    }
}

/// A line's ends go out as Penpot's stroke caps and read back as the markers
/// they were, cap butt; a bar has no cap and a size other than 100% is Penpot's
/// own, both reported.
/// flip: `markers` writing an arrow as `line-arrow` → fails at "Arrows".
#[test]
fn line_ends_go_out_as_caps_and_read_back() {
    use mastik_core::Marker;
    let f = rich::line_ends();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Lines").unwrap();
    let z = unzip(&out.bytes);
    let stroke = |name: &str| {
        let shape = z
            .json
            .values()
            .find(|v| s(v, "name") == name)
            .unwrap_or_else(|| panic!("{name}"));
        shape["strokes"][0].clone()
    };
    let arrows = stroke("Arrows");
    assert_eq!(
        (s(&arrows, "strokeCapStart"), s(&arrows, "strokeCapEnd")),
        ("line-arrow", "triangle-arrow"),
        "Arrows"
    );
    let bars = stroke("Bars");
    assert!(bars.get("strokeCapStart").is_none(), "the bar is left out");
    assert_eq!(s(&bars, "strokeCapEnd"), "circle-marker");
    for line in [
        "Bar line ends, left out",
        "Line end sizes, drawn at Penpot's own",
    ] {
        assert!(out.approximated.iter().any(|s| s == line), "{line}");
    }
    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::penpot_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let ends = |name: &str| {
        let st = &back
            .doc
            .get(named(&back.doc, name))
            .unwrap()
            .paint()
            .strokes[0]
            .value;
        (st.start, st.end, st.cap)
    };
    assert_eq!(
        ends("Arrows"),
        (
            Marker::OpenArrow,
            Marker::Arrow,
            mastik_core::kurbo::Cap::Butt
        )
    );
    assert_eq!(ends("Bars").1, Marker::Circle);
}

/// Two different caps go out as Penpot's two cap slots and read back as they
/// were.
/// flip: the writer setting both slots from the start cap → fails at the read.
#[test]
fn two_caps_go_out_and_read_back() {
    use mastik_core::kurbo::Cap;
    use mastik_core::{Operation, Transaction};
    let mut f = rich::line_ends();
    let id = named(&f.doc, "Arrows");
    let mut strokes = f.doc.get(id).unwrap().paint().strokes.clone();
    let st = &mut strokes[0].value;
    (st.start, st.end) = Default::default();
    (st.cap, st.end_cap) = (Cap::Round, Some(Cap::Square));
    f.doc
        .apply(&Transaction(vec![Operation::SetStrokes { id, strokes }]))
        .expect("the caps");
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Lines").unwrap();
    let mut ids = IdSource::new(0x9F);
    let back = mastik_core::penpot_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let st = &back
        .doc
        .get(named(&back.doc, "Arrows"))
        .unwrap()
        .paint()
        .strokes[0]
        .value;
    assert_eq!(st.caps(), (Cap::Round, Cap::Square));
}

/// An Oklab ramp, which Penpot mixes in sRGB, goes as the dense stops that draw
/// it.
/// flip: `gradient` writing the ramp's own stops → fails.
#[test]
fn an_oklab_ramp_goes_as_the_stops_that_draw_it() {
    let f = rich::oklab_board();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Ramp").unwrap();
    let n = rich::most_stops(&unzip(&out.bytes));
    assert!(n > 2, "{n} stops");
}

/// A mesh goes out as its picture, a PNG media entry the fill names, and is
/// reported.
/// flip: `colour` answering `None` for a mesh → fails at "the fill's picture".
#[test]
fn a_mesh_goes_out_as_its_picture() {
    let f = rich::mesh_board();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Mesh").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Mesh gradients, as pictures"),
        "{:?}",
        out.approximated
    );
    let z = unzip(&out.bytes);
    let pngs = z.raw.keys().filter(|k| k.ends_with(".png")).count();
    let named = z
        .json
        .values()
        .any(|v| v.to_string().contains("\"fillImage\""));
    assert!(pngs == 1 && named, "the fill's picture: {pngs} pictures");
}

/// A moving picture goes as a PNG of its poster frame, reported: a GIF past its
/// first frame (one at its first frame goes as itself, unreported) and a video.
/// flip: `picture` shipping a GIF's own bytes whatever its poster → fails at
/// "the GIF's poster"; `png::poster` decoding a video at 0 s → fails at "the
/// video's poster".
#[test]
fn a_moving_picture_is_written_as_its_poster_frame() {
    let out = |f: rich::Fixture| {
        let out = mastik_export::penpot::export(&f.doc, &f.res, "Moving").unwrap();
        let stilled = out
            .approximated
            .iter()
            .any(|s| s == mastik_export::svg::STILLED);
        let z = unzip(&out.bytes);
        let files: Vec<(String, Vec<u8>)> = z
            .raw
            .into_iter()
            .filter(|(k, _)| k.starts_with("objects/") && !k.ends_with(".json"))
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

/// An inverted mask, which Penpot draws the right way out, is reported; the
/// plain one above is not.
/// flip: the mask run's `mask_inverted` report removed → fails.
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
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Inverted masks, as masks the right way out"),
        "{:?}",
        out.approximated
    );
}

/// A layer's export settings go out as Penpot's `exports`: the format as its
/// keyword, the multiplier, and the suffix Mastik would name the file with.
/// flip: `exports` writing `spec.suffix` for the suffix → fails at the 2× row.
#[test]
fn export_settings_go_out_as_penpots_exports() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let with: Vec<&serde_json::Value> = z
        .json
        .values()
        .filter(|v| v.get("exports").is_some())
        .collect();
    assert_eq!(with.len(), 1, "only the screen carries a setting");
    assert_eq!(
        with[0]["exports"],
        serde_json::json!([{ "type": "png", "scale": 2.0, "suffix": "@2x" }])
    );
}

/// Export settings come back through `penpot_in` as they went out: the `@2x` the
/// writer spelled out is the scale's own marker again, not a typed suffix.
/// flip: `penpot_in`'s `exports` keeping a suffix equal to the marker → fails at
/// the spec.
#[test]
fn export_settings_read_back_as_they_were() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let mut ids = IdSource::new(0x9F);
    let back = mastik_core::penpot_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let theirs: Vec<_> = f
        .doc
        .get(named(&f.doc, "Screen"))
        .unwrap()
        .exports()
        .to_vec();
    let ours: Vec<_> = back
        .doc
        .get(named(&back.doc, "Screen"))
        .unwrap()
        .exports()
        .to_vec();
    assert_eq!(ours.len(), 1, "the screen's one row came back");
    assert_eq!(ours[0].value, theirs[0].value);
}

/// A row Penpot cannot hold exactly is still written, and named in the report:
/// a width becomes the multiplier Mastik's own export renders at, measured on the
/// ink a shadow widens.
/// flip: `exports` measuring the layer's extent instead of `plan::framed_box` →
/// fails at the scale.
#[test]
fn an_export_by_width_goes_out_as_a_multiplier_and_is_reported() {
    let mut f = fixture();
    let screen = named(&f.doc, "Screen");
    let mut spec = mastik_core::ExportSpec::new(
        mastik_core::ExportFormat::Jpeg,
        mastik_core::ExportScale::Width(1440),
    );
    spec.prefix = "web/".into();
    spec.quality = 60;
    let shadow =
        mastik_core::Effect::new(mastik_core::EffectKind::DropShadow(mastik_core::Shadow {
            offset: mastik_core::kurbo::Vec2::ZERO,
            blur: 0.0,
            spread: 20.0,
            color: mastik_core::peniko::Color::from_rgba8(0, 0, 0, 80),
            blend: mastik_core::BlendMode::Normal,
        }));
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetExports {
                id: screen,
                exports: mastik_core::item::keyed_by_position([spec]),
            },
            mastik_core::Operation::SetEffects {
                id: screen,
                effects: mastik_core::item::keyed_by_position([shadow]),
            },
        ]))
        .expect("set the screen's export and shadow");
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let ink = f.res.ink_bounds(screen).expect("the screen's ink").width();
    assert!(ink > 480.0 + 1.0, "the shadow widens the ink: {ink}");
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let row = z
        .json
        .values()
        .find_map(|v| v.get("exports"))
        .expect("the screen's exports");
    assert_eq!(row[0]["type"], "jpeg");
    let scale = row[0]["scale"].as_f64().unwrap();
    assert!((scale - 1440.0 / ink).abs() < 1e-6, "{scale} against {ink}");
    for line in [
        "Export sizes by width or height, as a multiplier",
        "Export prefixes, left out",
        "Export quality, trimming, square padding and outlined text, left out",
    ] {
        assert!(out.approximated.iter().any(|s| s == line), "{line}");
    }
}

/// A progressive background blur goes out as an even one at its larger radius,
/// reported.
/// flip: the blur written at `radius` (the start) → fails at the value.
#[test]
fn a_progressive_blur_goes_out_even_at_its_larger_radius() {
    let mut f = fixture();
    let avatar = named(&f.doc, "Avatar");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetEffects {
                id: avatar,
                effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                    mastik_core::EffectKind::BackgroundBlur {
                        radius: 4.0,
                        ramp: Some(mastik_core::BlurRamp::down(24.0)),
                    },
                )]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated
            .iter()
            .any(|s| s == "Progressive blurs, written even at the larger radius"),
        "{:?}",
        out.approximated
    );
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Object(m) if m.get("name").and_then(Value::as_str) == Some("Avatar") => {
                m.get("backgroundBlur")
            }
            Value::Object(m) => m.values().find_map(find),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let z = unzip(&out.bytes);
    let blur = z.json.values().find_map(find).expect("the avatar's blur");
    assert_eq!(blur["value"], 24.0, "{blur}");
}

/// A one-entry dash pattern goes out dashed, on and off alike, as the canvas
/// draws it. flip: `[_]` written solid in `Writer::stroke` → fails at the style.
#[test]
fn a_one_entry_dash_goes_out_dashed() {
    let mut f = fixture();
    let glow = named(&f.doc, "Glow");
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetStrokes {
                id: glow,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                    width: 2.0,
                    dashes: vec![4.0],
                    visible: true,
                    ..Default::default()
                }]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Object(m) if m.get("name").and_then(Value::as_str) == Some("Glow") => {
                m.get("strokes").and_then(|s| s.get(0))
            }
            Value::Object(m) => m.values().find_map(find),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let z = unzip(&out.bytes);
    let stroke = z.json.values().find_map(find).expect("the glow's stroke");
    assert_eq!(stroke["strokeStyle"], "dashed", "the style: {stroke}");
    assert_eq!(
        (&stroke["strokeDash"], &stroke["strokeGap"]),
        (&Value::from(4.0), &Value::from(4.0)),
        "{stroke}"
    );
}

/// A horizontal line's gradient stroke goes out, though its box has no height.
/// flip: `PaintSpace::to_fraction` refusing a box flat on one axis → fails at
/// "the gradient".
#[test]
fn a_flat_lines_gradient_stroke_goes_out() {
    let mut f = fixture();
    let glow = named(&f.doc, "Glow");
    let parent = f.doc.get(glow).unwrap().parent().unwrap();
    let mut ids = IdSource::new(0x9F);
    let rule = ids.mint();
    let gradient = mastik_core::GradientBrush {
        gradient: mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (100.0, 0.0)).with_stops(
            [
                mastik_core::peniko::color::palette::css::RED,
                mastik_core::peniko::color::palette::css::BLUE,
            ]
            .as_slice(),
        ),
        transform: mastik_core::kurbo::Affine::IDENTITY,
        opacity: 1.0,
    };
    f.doc
        .apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::CreateNode {
                id: rule,
                parent,
                index: 0,
                kind: NodeKind::Line {
                    end: mastik_core::kurbo::Point::new(100.0, 0.0),
                },
                transform: None,
                name: Some("Rule".into()),
            },
            mastik_core::Operation::SetStrokes {
                id: rule,
                strokes: mastik_core::item::keyed_by_position([mastik_core::Stroke {
                    brush: mastik_core::Brush::Gradient(gradient).into(),
                    width: 2.0,
                    ..Default::default()
                }]),
            },
        ]))
        .unwrap();
    f.res = mastik_core::Resolved::rebuild(&f.doc);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    fn find(v: &Value) -> Option<&Value> {
        match v {
            Value::Object(m) if m.get("name").and_then(Value::as_str) == Some("Rule") => {
                m.get("strokes").and_then(|s| s.get(0))
            }
            Value::Object(m) => m.values().find_map(find),
            Value::Array(a) => a.iter().find_map(find),
            _ => None,
        }
    }
    let z = unzip(&out.bytes);
    let stroke = z.json.values().find_map(find).expect("the rule's stroke");
    assert!(
        stroke.get("strokeColorGradient").is_some(),
        "the gradient: {stroke}"
    );
}

/// Writing the same document twice gives the same bytes.
#[test]
fn the_same_document_writes_the_same_file() {
    let f = fixture();
    let a = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let b = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(a.bytes == b.bytes);
}

/// Penpot's reader takes the file back: the layers in their places, the swatch
/// still bound, the title in its style, the copy linked with its own label.
#[test]
fn penpot_import_reads_the_export_back() {
    let f = fixture();
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let mut ids = IdSource::new(0x9E);
    let back = mastik_core::penpot_in::read(&mut Zip::of(out.bytes), &mut ids, &mut Pictures)
        .expect("read back");
    let doc = back.doc;
    for name in [
        "Screen", "Row", "Button", "Title", "Clip", "Glow", "Turned", "Flipped",
    ] {
        same_place(&f, &doc, name);
    }
    let swatch = doc
        .page_ids()
        .flat_map(|p| mastik_core::build::subtree_nodes(&doc, &[p]))
        .find(|&id| {
            doc.get(id)
                .is_some_and(|n| n.paint().fills.iter().any(|fl| fl.brush.is_bound()))
        })
        .expect("a bound fill");
    let var = doc.get(swatch).unwrap().paint().fills[0]
        .brush
        .var()
        .unwrap();
    assert_eq!(doc.variables().get(var).unwrap().name, "Brand/Primary");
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
            .any(|&id| doc.get(id).unwrap().link().is_some()),
        "the copy's label is linked to the main's"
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

/// A glass goes out as a background blur of its blur radius alone, and the
/// report says so.
/// flip: the `Glass` arm in `penpot`'s effects writing nothing → fails at the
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
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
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
            m.get("type") == Some(&Value::from("background-blur"))
                && m.get("value").and_then(Value::as_f64) == Some(16.0)
        })),
        "the glass's blur as Penpot's background blur"
    );
}

/// A texture has no Penpot form: it is left out and the report says so.
/// flip: the `Texture` arm in `penpot`'s effects reporting nothing → fails at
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
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    assert!(
        out.approximated.iter().any(|s| s == "Texture, left out"),
        "{:?}",
        out.approximated
    );
}

/// A layer whose opacity is bound goes out at the opacity it draws, not at the
/// binding's literal 0.
/// flip: `common` reading `Node::opacity` → fails at the written opacity.
#[test]
fn a_bound_opacity_goes_out_as_drawn() {
    let f = rich::opacity_bound("Glow", 60.0);
    let out = mastik_export::penpot::export(&f.doc, &f.res, "Fixture").unwrap();
    let z = unzip(&out.bytes);
    let glow = z
        .json
        .values()
        .find(|v| s(v, "name") == "Glow")
        .expect("the glow");
    let opacity = glow["opacity"].as_f64().unwrap_or(1.0);
    assert!(
        (opacity - 0.6).abs() < 1e-6,
        "the written opacity: {opacity}"
    );
}
