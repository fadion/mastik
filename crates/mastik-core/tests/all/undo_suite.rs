//! Undo and redo over every verb in the registry (`verbs::VERBS`), each run with
//! arguments drawn from its parameters on a document that holds a little of
//! everything. Each edit a verb answers is checked against what `History` promises
//! rather than a stored answer: undo puts back the document it was given, redo the
//! edit, and a second undo the document again; and the resolve updated by each
//! step's dirty set (`Resolved::update`) agrees with one rebuilt from scratch.
//! A run of edits from every verb, undone to the start and redone to the end, does
//! the same as a whole.

use std::collections::{BTreeSet, HashMap};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::OnceLock;

use crate::common;
use mastik_core::image::ImageSink;
use mastik_core::kurbo::Rect;
use mastik_core::verbs::{self, Ctx, Done, ParamKind, Verb};
use mastik_core::{
    DirtySet, Document, Fill, History, IdSource, ImageEntry, ImageFormat, ImageId, ImageSource,
    NodeId, OpError, Resolved, Transaction,
};
use serde_json::{Map, Value, json};

/// The id source's actor, as the examples' `[Node]` ids are written.
const ACTOR: u64 = 0x7E5B;
/// How many argument sets each verb is tried with, before its own (`own_cases`).
const TRIES: usize = 24;

/// The document every case starts from, its layers by name, the pages and layers
/// node parameters draw on, the ids id parameters draw on, and where its id
/// source stopped.
struct Fixture {
    doc: Document,
    named: HashMap<String, NodeId>,
    layers: Vec<NodeId>,
    pages: Vec<NodeId>,
    ids: HashMap<&'static str, String>,
    next_seq: u64,
}

impl Fixture {
    fn at(&self, name: &str) -> NodeId {
        *self
            .named
            .get(name)
            .unwrap_or_else(|| panic!("the fixture has no layer `{name}`"))
    }

    fn wire(&self, name: &str) -> String {
        self.at(name).to_wire()
    }
}

/// What [`call`] puts before a builder's refusal that names no argument.
const UNNAMED: &str = "names no argument: ";

/// Whether `e` says only that something did not fit, never which layer: a verb
/// checks for it first and names the argument.
fn plain(e: &OpError) -> bool {
    matches!(
        e,
        OpError::WrongKindForOp
            | OpError::IndexOutOfRange
            | OpError::WouldCycle
            | OpError::InvalidParent
    )
}

/// Run `name` with `args` and commit its edit with what the components owe it,
/// as a script does; answers what it made, or why it was refused or panicked.
fn call(doc: &mut Document, ids: &mut IdSource, name: &str, args: &Value) -> Result<Done, String> {
    let res = Resolved::rebuild(doc);
    let mut pictures = Pictures;
    let mut done = catch_unwind(AssertUnwindSafe(|| {
        verbs::call(
            &mut Ctx {
                doc,
                res: &res,
                ids,
                images: Some(&mut pictures),
                contrast: None,
            },
            name,
            args,
        )
    }))
    .map_err(|p| format!("panicked: {}", panic_text(&p)))?
    .map_err(|e| match &e {
        verbs::VerbError::Refused(op) if plain(op) => format!("{UNNAMED}{op}"),
        _ => e.to_string(),
    })?;
    catch_unwind(AssertUnwindSafe(|| {
        mastik_core::propagate::owed(doc, &mut done.tx, ids);
    }))
    .map_err(|p| format!("owed panicked: {}", panic_text(&p)))?;
    Ok(done)
}

/// Places a picture's bytes as they are, one pixel square, keyed by their length.
struct Pictures;

impl ImageSink for Pictures {
    fn place(&mut self, bytes: Vec<u8>, format: ImageFormat) -> Option<(ImageId, ImageEntry)> {
        Some((
            ImageId(format!("test:{}", bytes.len())),
            ImageEntry {
                source: ImageSource::Embedded(bytes.into()),
                format,
                width: 1,
                height: 1,
            },
        ))
    }
}

/// A one-pixel PNG, base64, and the same with `pad` bytes after it so its id differs.
fn png(pad: usize) -> String {
    use base64::Engine as _;
    let engine = base64::engine::general_purpose::STANDARD;
    let mut bytes = engine
        .decode("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==")
        .unwrap();
    bytes.extend(std::iter::repeat_n(0, pad));
    engine.encode(bytes)
}

fn panic_text(p: &Box<dyn std::any::Any + Send>) -> String {
    p.downcast_ref::<String>()
        .cloned()
        .or_else(|| p.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

/// `call`, committed; panics on a refusal, for the fixture.
fn build(doc: &mut Document, ids: &mut IdSource, name: &str, args: Value) -> Done {
    let done = call(doc, ids, name, &args).unwrap_or_else(|e| panic!("fixture {name}: {e}"));
    doc.apply(&done.tx)
        .unwrap_or_else(|e| panic!("fixture {name} commits: {e}"));
    done
}

/// A frame tree of `w` × `h` named `name` at (`x`, `y`) holding `children`.
fn frame(name: &str, x: f64, y: f64, w: f64, h: f64, children: Value) -> Value {
    json!({
        "kind": { "Artboard": { "size": { "width": w, "height": h } } },
        "name": name,
        "transform": [1, 0, 0, 1, x, y],
        "fills": ["#eeeeee"],
        "children": children,
    })
}

/// A text tree reading `content`, named `name`, at (`x`, `y`).
fn text(name: &str, content: &str, x: f64, y: f64) -> Value {
    json!({
        "kind": { "Text": { "content": content, "sizing": "Auto",
            "style": { "font_family": "Inter", "font_size": 12 } } },
        "name": name,
        "fills": ["#000000"],
        "transform": [1, 0, 0, 1, x, y],
    })
}

/// A document with two pages, a flex card, a transformed group of every kind of
/// shape with a live brush, a clipped frame holding a hidden layer and an empty
/// group, a main component with a text property and an instance of it, a
/// component set of two variants and an instance of it, a table and a list made
/// from it, a chart, reactions and a flow, a collection picked by width with a
/// second mode, a variable, a style and a script.
fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut ids = IdSource::new(ACTOR);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let p = page.to_wire();
        let insert = |doc: &mut Document, ids: &mut IdSource, tree: Value| {
            build(doc, ids, "insert_subtree", json!({ "parent": p, "tree": tree })).created[0]
        };
        insert(&mut doc, &mut ids, verbs::example("Tree").expect("a tree example"));
        let shapes = json!({
            "kind": "Group",
            "name": "Shapes",
            "transform": [0.866, 0.5, -0.5, 0.866, 420.0, 60.0],
            "children": [
                { "kind": { "Rect": { "size": { "width": 60, "height": 40 }, "corner_radii": 6 } },
                  "name": "Box", "fills": ["#cc3344"],
                  "strokes": [{ "brush": "#112233", "width": 2 }] },
                { "kind": { "Ellipse": { "size": { "width": 50, "height": 30 } } },
                  "name": "Dot", "fills": ["#33cc44"], "transform": [1, 0, 0, 1, 30, 10] },
                { "kind": { "Star": { "size": { "width": 40, "height": 40 }, "points": 5, "inner_ratio": 0.5 } },
                  "name": "Star", "fills": ["#ffcc00"], "transform": [-1, 0, 0, 1, 180, 0] },
                { "kind": { "Polygon": { "size": { "width": 40, "height": 40 }, "sides": 6 } },
                  "name": "Hex", "fills": ["#8844cc"], "transform": [1, 0, 0, 1, 0, 60] },
                { "kind": { "Path": { "path": "M0 0L40 0C60 0 60 40 40 40L0 40Z" } },
                  "name": "Blob", "fills": ["#22aaee"], "transform": [1, 0, 0, 1, 20, 70] },
                { "kind": { "Path": { "path": "M0 0C20 -20 40 20 60 0" } },
                  "name": "Curve", "strokes": [{ "brush": "#000000", "width": 3 }],
                  "transform": [1, 0, 0, 1, 120, 60] },
                { "kind": { "Path": { "path": "M0 0L30 10L60 0" } },
                  "name": "Zag", "strokes": [{ "brush": "#000000", "width": 2 }],
                  "transform": [1, 0, 0, 1, 190, 60] },
                { "kind": { "Path": { "path": "M0 0L80 0" } },
                  "name": "Lined", "strokes": [{ "brush": "#000000", "width": 4 }],
                  "transform": [1, 0, 0, 1, 120, 100] },
                { "kind": { "Line": { "end": [50, 20] } },
                  "name": "Rule", "strokes": [{ "brush": "#000000", "width": 1 }],
                  "transform": [1, 0, 0, 1, 0, 120] },
            ],
        });
        insert(&mut doc, &mut ids, shapes);
        let mut clipped = frame(
            "Clipped",
            0.0,
            300.0,
            200.0,
            120.0,
            json!([
                { "kind": { "Rect": { "size": { "width": 260, "height": 40 } } },
                  "name": "Overflow", "fills": ["#334455"], "opacity": 0.5 },
                text("Caption", "Caption", 10.0, 60.0),
                { "kind": { "Rect": { "size": { "width": 20, "height": 20 } } },
                  "name": "Hidden", "fills": ["#334455"], "visible": false },
                { "kind": { "Rect": { "size": { "width": 12.4, "height": 7.7 } } },
                  "name": "Blurry", "fills": ["#556677"], "transform": [1, 0, 0, 1, 100.3, 20.6] },
                { "kind": "Group", "name": "Lonely", "children": [
                    { "kind": { "Rect": { "size": { "width": 10, "height": 10 } } },
                      "name": "Alone", "fills": ["#ff0000"], "transform": [1, 0, 0, 1, 150, 90] },
                ] },
            ]),
        );
        clipped["clip"] = json!(true);
        insert(&mut doc, &mut ids, clipped);
        let button = frame(
            "Button",
            300.0,
            300.0,
            120.0,
            40.0,
            json!([
                { "kind": { "Rect": { "size": { "width": 20, "height": 20 } } },
                  "name": "Icon", "fills": ["#ffffff"], "transform": [1, 0, 0, 1, 10, 10] },
                text("Label", "Buy", 40.0, 12.0),
            ]),
        );
        let main = insert(&mut doc, &mut ids, button);
        build(&mut doc, &mut ids, "make_component", json!({ "nodes": [main.to_wire()] }));
        let label = doc
            .get(main)
            .unwrap()
            .children()
            .iter()
            .copied()
            .find(|c| doc.get(*c).unwrap().name() == "Label")
            .unwrap();
        build(
            &mut doc,
            &mut ids,
            "define_property",
            json!({ "node": label.to_wire(), "kind": "text", "name": "Label" }),
        );
        let instance = build(
            &mut doc,
            &mut ids,
            "create_instance",
            json!({ "main": main.to_wire(), "parent": p, "x": 300, "y": 400 }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": instance.to_wire(), "name": "Buy now" }));

        let small = insert(&mut doc, &mut ids, frame("Size=Small", 600.0, 0.0, 80.0, 30.0, json!([])));
        let large = insert(&mut doc, &mut ids, frame("Size=Large", 700.0, 0.0, 120.0, 40.0, json!([])));
        build(&mut doc, &mut ids, "make_component", json!({ "nodes": [small.to_wire()] }));
        build(&mut doc, &mut ids, "make_component", json!({ "nodes": [large.to_wire()] }));
        let set = build(
            &mut doc,
            &mut ids,
            "combine_as_variants",
            json!({ "nodes": [small.to_wire(), large.to_wire()] }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": set.to_wire(), "name": "Sizes" }));
        build(
            &mut doc,
            &mut ids,
            "add_variant_property",
            json!({ "node": set.to_wire(), "name": "Tone", "value": "Light" }),
        );
        build(
            &mut doc,
            &mut ids,
            "add_variant_value",
            json!({ "node": set.to_wire(), "property": "Tone", "value": "Dark" }),
        );
        let chip = build(
            &mut doc,
            &mut ids,
            "create_instance",
            json!({ "main": set.to_wire(), "parent": p, "x": 600, "y": 120 }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": chip.to_wire(), "name": "Chip" }));
        let badge = insert(&mut doc, &mut ids, frame("Badge", 900.0, 0.0, 100.0, 50.0, json!([])));
        build(&mut doc, &mut ids, "make_component", json!({ "nodes": [badge.to_wire()] }));
        let nested = build(
            &mut doc,
            &mut ids,
            "create_instance",
            json!({ "main": set.to_wire(), "parent": badge.to_wire(), "x": 0, "y": 0 }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": nested.to_wire(), "name": "Nested chip" }));
        let picture = build(&mut doc, &mut ids, "add_image", json!({ "bytes": png(0) }))
            .made
            .expect("add_image answers its id");
        build(&mut doc, &mut ids, "add_image", json!({ "bytes": png(3) }));
        let photo_fill = serde_json::to_value(Fill {
            brush: mastik_core::image::image_brush(ImageId(picture)).into(),
            visible: true,
        })
        .unwrap();
        insert(
            &mut doc,
            &mut ids,
            json!({ "kind": { "Rect": { "size": { "width": 40, "height": 40 } } },
                    "name": "Photo", "fills": [photo_fill], "transform": [1, 0, 0, 1, 900, 100] }),
        );

        build(
            &mut doc,
            &mut ids,
            "add_table",
            json!({ "name": "Prices", "columns": ["Name", "Price"], "rows": [["Linen", "12"], ["Wool", "18"]] }),
        );
        let row = build(
            &mut doc,
            &mut ids,
            "create_instance",
            json!({ "main": main.to_wire(), "parent": p, "x": 0, "y": 500 }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": row.to_wire(), "name": "Row" }));
        build(
            &mut doc,
            &mut ids,
            "add_table",
            json!({ "name": "Spare", "columns": ["Name"], "rows": [["One"]] }),
        );
        let list = build(
            &mut doc,
            &mut ids,
            "make_list",
            json!({ "node": row.to_wire(), "table": "Prices", "fill": { "Label": "Name" } }),
        );
        if let Some(frame) = list.created.first() {
            build(&mut doc, &mut ids, "set_name", json!({ "node": frame.to_wire(), "name": "Price list" }));
        }
        let chart = build(
            &mut doc,
            &mut ids,
            "insert_chart",
            json!({ "parent": p, "kind": "column", "x": 600, "y": 300, "width": 200, "height": 120 }),
        )
        .created[0];
        build(&mut doc, &mut ids, "set_name", json!({ "node": chart.to_wire(), "name": "Sales" }));

        let pages: Vec<NodeId> = vec![page];
        let named_now = |doc: &Document| -> HashMap<String, NodeId> {
            let mut m = HashMap::new();
            for id in doc.node_ids() {
                m.entry(doc.get(id).unwrap().name().to_string()).or_insert(id);
            }
            m
        };
        let named = named_now(&doc);
        let w = |n: &str| named[n].to_wire();
        build(
            &mut doc,
            &mut ids,
            "set_brush",
            json!({ "node": w("Zag"), "brush": w("Star"), "mode": "scatter" }),
        );
        build(
            &mut doc,
            &mut ids,
            "set_reactions",
            json!({ "nodes": [w("Box")], "reactions": [
                { "actions": [{ "Navigate": { "to": w("Clipped") } }], "trigger": "Click" },
            ] }),
        );
        build(
            &mut doc,
            &mut ids,
            "set_flows",
            json!({ "page": p, "flows": [{ "name": "Main", "start": w("Card") }] }),
        );
        build(&mut doc, &mut ids, "set_element", json!({ "node": w("Caption"), "element": "a" }));
        build(&mut doc, &mut ids, "add_page", json!({ "name": "Second" }));

        let mut fixed = HashMap::new();
        let made = |d: &Done, what: &str| d.made.clone().unwrap_or_else(|| panic!("{what} answers its id"));
        let collection = build(&mut doc, &mut ids, "add_collection", json!({ "name": "Theme" }));
        fixed.insert("collection", made(&collection, "add_collection"));
        let mode = build(
            &mut doc,
            &mut ids,
            "add_mode",
            json!({ "name": "Wide", "collection": fixed["collection"] }),
        );
        fixed.insert("mode", made(&mode, "add_mode"));
        let density = build(&mut doc, &mut ids, "add_collection", json!({ "name": "Density" }));
        let density = made(&density, "add_collection");
        fixed.insert("density", density.clone());
        let compact = build(
            &mut doc,
            &mut ids,
            "add_mode",
            json!({ "name": "Compact", "collection": density }),
        );
        fixed.insert("density mode", made(&compact, "add_mode"));
        build(
            &mut doc,
            &mut ids,
            "set_by_width",
            json!({ "collection": fixed["collection"], "on": true }),
        );
        let var = build(
            &mut doc,
            &mut ids,
            "add_variable",
            json!({ "kind": "color", "name": "Brand/Primary", "collection": fixed["collection"] }),
        );
        fixed.insert("variable", made(&var, "add_variable"));
        let style = build(
            &mut doc,
            &mut ids,
            "add_style",
            json!({ "value": verbs::example("StyleValue").unwrap(), "name": "Brand fill" }),
        );
        fixed.insert("style", made(&style, "add_style"));
        let script = build(
            &mut doc,
            &mut ids,
            "add_script",
            json!({ "name": "Tick", "source": "-- nothing yet" }),
        );
        fixed.insert("script", made(&script, "add_script"));

        let pages: Vec<NodeId> = doc
            .pages()
            .iter()
            .map(|pg| pg.id)
            .chain(pages)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let layers: Vec<NodeId> = doc
            .node_ids()
            .filter(|id| !pages.contains(id))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut named = named_now(&doc);
        // A set renames the variants it takes; `Size=Large` names the second.
        named.insert("Size=Large".into(), doc.get(set).unwrap().children()[1]);
        Fixture {
            named,
            next_seq: ids.next_seq(),
            doc,
            layers,
            pages,
            ids: fixed,
        }
    })
}

/// A fresh id source that mints past everything in the fixture.
fn id_source(fx: &Fixture) -> IdSource {
    let mut ids = IdSource::new(ACTOR);
    ids.skip_to(fx.next_seq);
    ids
}

/// The value for the parameter `name` the fixture is built to answer, `k`
/// picking among them: a table, a variant property, a colour the document uses.
fn named_value(fx: &Fixture, name: &str, kind: ParamKind, k: usize) -> Option<Value> {
    let pick = |vs: &[Value]| vs[k % vs.len()].clone();
    Some(match (name, kind) {
        ("table", ParamKind::Text) => json!("Prices"),
        ("property", ParamKind::Text) => pick(&[json!("Size"), json!("Label")]),
        ("value", ParamKind::Text) => pick(&[json!("Small"), json!("Large"), json!("Medium")]),
        ("into", ParamKind::Text) => json!("#112233"),
        ("from", ParamKind::Text) => json!("Inter"),
        ("to", ParamKind::Text) => json!("Georgia"),
        ("href", ParamKind::Text) => json!("https://example.com"),
        ("data", ParamKind::Text) => json!("Month,Sales\nJan,4\nFeb,7"),
        ("svg", ParamKind::Text) => json!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="40" height="20"><rect width="20" height="10" fill="#c34"/><circle cx="30" cy="10" r="8" fill="#3c4"/></svg>"##
        ),
        ("colours", ParamKind::Model(_)) => json!(["#cc3344ff", "#33cc44ff"]),
        ("steps", ParamKind::Index) => json!(5),
        ("anchor", ParamKind::Index) => json!(500),
        ("main", ParamKind::Node) => pick(&[
            json!(fx.wire("Button")),
            json!(fx.wire("Sizes")),
            json!(fx.wire("Size=Large")),
        ]),
        ("brush", ParamKind::Node) => json!(fx.wire("Star")),
        ("path" | "spine", ParamKind::Node) => json!(fx.wire("Curve")),
        ("other", ParamKind::Node) => pick(&[json!(fx.wire("Zag")), json!(fx.wire("Lined"))]),
        ("from", ParamKind::Node) => json!(fx.wire("Box")),
        ("page", ParamKind::Node) => json!(fx.pages[k % fx.pages.len()].to_wire()),
        _ => return None,
    })
}

/// The layers a `Nodes` parameter takes on its `k`th try: one layer, closed
/// siblings to combine, two that overlap, or two from anywhere.
fn nodes_for(fx: &Fixture, k: usize, pick: usize) -> Value {
    let wires = |names: &[&str]| json!(names.iter().map(|n| fx.wire(n)).collect::<Vec<_>>());
    let any = |j: usize| fx.layers[j % fx.layers.len()].to_wire();
    match k % 6 {
        0 | 3 => json!([any(pick)]),
        1 => wires(&["Box", "Dot", "Star", "Hex", "Blob"]),
        2 => wires(&["Box", "Dot"]),
        4 => wires(&["Box", "Lined"]),
        _ => json!([any(pick), any(pick + 5)]),
    }
}

/// The `k`th argument set for `verb`: every required parameter, and about half
/// the optional ones, each value picked by `k` and the parameter's place.
fn args_for(verb: &Verb, k: usize, fx: &Fixture) -> Value {
    let mut out = Map::new();
    for (i, p) in verb.params.iter().enumerate() {
        if !p.required && (k + i) % 2 == 1 {
            continue;
        }
        let pick = k * 7 + i * 3;
        if let Some(v) = named_value(fx, p.name, p.kind, k) {
            out.insert(p.name.to_string(), v);
            continue;
        }
        let containers = matches!(p.name, "parent" | "into" | "target");
        let pool: Vec<NodeId> = if containers {
            fx.pages.iter().chain(&fx.layers).copied().collect()
        } else {
            fx.layers.clone()
        };
        let value = match p.kind {
            ParamKind::Node => json!(pool[pick % pool.len()].to_wire()),
            ParamKind::Nodes => nodes_for(fx, k, pick),
            ParamKind::Number => json!([24.0, 0.0, 1.0, 0.5, 90.0, -8.0, 3.0][k % 7]),
            ParamKind::Index => json!(k % 3),
            ParamKind::Bool => json!(k.is_multiple_of(2)),
            ParamKind::Text => json!(["Hello", "Card", "Brand/Primary", "Renamed"][k % 4]),
            ParamKind::Choice(words) => json!(words[k % words.len()]),
            ParamKind::Model(m) => {
                let mut all: Vec<Value> = verbs::example(m).into_iter().collect();
                all.extend(verbs::more_examples(m));
                match all.len() {
                    0 => continue,
                    n => all[k % n].clone(),
                }
            }
            ParamKind::Id(what) => match fx.ids.get(what) {
                Some(id) => json!(id),
                None => continue,
            },
        };
        out.insert(p.name.to_string(), value);
    }
    Value::Object(out)
}

/// The argument sets a verb is tried with beyond the generated ones, where the
/// generated ones cannot find what it acts on.
fn own_cases(fx: &Fixture, verb: &str) -> Vec<Value> {
    let w = |n: &str| fx.wire(n);
    match verb {
        "boolean" => vec![
            json!({ "nodes": [w("Box"), w("Dot")], "op": "union" }),
            json!({ "nodes": [w("Box"), w("Dot")], "op": "subtract" }),
        ],
        "join_paths" => vec![json!({ "node": w("Curve"), "other": w("Zag") })],
        "swap_instance" => vec![json!({ "node": w("Chip"), "main": w("Size=Large") })],
        "switch_variant" => {
            vec![json!({ "node": w("Chip"), "property": "Size", "value": "Large" })]
        }
        "set_instance_property" => {
            vec![json!({ "node": w("Buy now"), "property": "Label", "value": "Pay" })]
        }
        "reset_overrides" | "push_to_main" => {
            vec![
                json!({ "nodes": [w("Buy now")] }),
                json!({ "node": w("Buy now") }),
            ]
        }
        "bake_brush" | "remove_brush" => vec![json!({ "nodes": [w("Zag")] })],
        "blend_shapes" => vec![json!({ "nodes": [w("Box"), w("Hex")], "steps": 3 })],
        "divide" => vec![json!({ "nodes": [w("Box"), w("Dot")] })],
        "flatten" => vec![json!({ "nodes": [w("Box"), w("Star")] })],
        "edit_property" => {
            vec![json!({ "node": w("Button"), "property": "Label", "name": "Caption" })]
        }
        "delete_property" => vec![json!({ "node": w("Button"), "property": "Label" })],
        "copy_reactions" => vec![json!({ "nodes": [w("Dot")], "from": w("Box") })],
        "set_frame_mode" => vec![json!({ "node": w("Card"), "mode": fx.ids["mode"] })],
        "set_breakpoint" => vec![json!({ "mode": fx.ids["mode"], "width": 640 })],
        "set_play_export" => vec![
            json!({ "settings": { "device_frame": false, "scaling": "Fit",
            "flows": [{ "page": fx.pages[0].to_wire(), "flow": "Main" }] } }),
        ],
        "pixel_fit" => vec![json!({ "nodes": [w("Blurry")] })],
        "set_timeline" => {
            vec![json!({ "node": w("Card"), "timeline": verbs::example("Timeline") })]
        }
        "set_instance_motion" => {
            vec![json!({ "node": w("Buy now"), "clock": verbs::example("InstanceClock") })]
        }
        "clean_up" => vec![json!({ "nodes": [w("Clipped")] }), json!({})],
        "flatten_chart" => vec![json!({ "nodes": [w("Sales")] })],
        "set_chart" => vec![json!({ "node": w("Sales"), "kind": "line" })],
        "set_chart_data" => vec![
            json!({ "node": w("Sales"), "data": "Prices" }),
            json!({ "node": w("Sales"), "table": verbs::example("ChartTable") }),
        ],
        "set_list" => vec![json!({ "node": w("Price list"), "rows": { "first": 1 } })],
        "detach_list" => vec![json!({ "nodes": [w("Price list")] })],
        "set_text_style" | "set_paragraph_style" | "set_block_style" => {
            let mut a = args_for(verbs::find(verb).unwrap(), 0, fx);
            a["nodes"] = json!([w("Caption"), w("Label")]);
            vec![a]
        }
        "set_reactions" => vec![json!({ "nodes": [w("Dot")], "reactions": [
            { "actions": [{ "Navigate": { "to": w("Card") } }], "trigger": "Click" },
        ] })],
        "ungroup" => vec![
            json!({ "nodes": [w("Shapes")] }),
            json!({ "nodes": [w("Lonely")] }),
        ],
        "show_nested_properties" => vec![json!({ "node": w("Nested chip"), "shown": true })],
        "combine_as_variants" => vec![json!({ "nodes": [w("Button"), w("Badge")] })],
        "define_property" => vec![
            json!({ "node": w("Icon"), "kind": "boolean", "name": "Show icon" }),
            json!({ "node": w("Nested chip"), "kind": "swap", "name": "Chip" }),
        ],
        "set_variant_value" => {
            vec![json!({ "node": w("Size=Large"), "property": "Tone", "value": "Dark" })]
        }
        "rename_variant_property" => {
            vec![json!({ "node": w("Sizes"), "property": "Size", "name": "Scale" })]
        }
        "rename_variant_value" => vec![json!({ "node": w("Sizes"), "property": "Size",
            "value": "Large", "name": "Big" })],
        "add_variant_value" => {
            vec![json!({ "node": w("Sizes"), "property": "Size", "value": "Medium" })]
        }
        "delete_variant_property" => vec![json!({ "node": w("Sizes"), "property": "Tone" })],
        "move_variant_value" => vec![json!({ "node": w("Sizes"), "property": "Size",
            "value": "Large", "index": 0 })],
        "delete_variant_value" => {
            vec![json!({ "node": w("Sizes"), "property": "Size", "value": "Small" })]
        }
        "tie_state" => vec![
            json!({ "node": w("Sizes"), "property": "Size", "value": "Large",
            "state": "hover" }),
        ],
        "move_mode" => vec![json!({ "mode": fx.ids["density mode"], "index": 0 })],
        "set_by_width" => vec![
            json!({ "collection": fx.ids["collection"], "on": false }),
            json!({ "collection": fx.ids["density"], "on": true }),
        ],
        "set_width_query" => vec![json!({ "node": w("Button"), "on": true })],
        "replace_text" => vec![json!({ "find": "Caption", "replace": "Title" })],
        "replace_image" => vec![json!({ "node": w("Photo"), "image": "test:73" })],
        "trace_image" => vec![json!({ "node": w("Photo") })],
        "add_image" => vec![json!({ "bytes": png(7) })],
        "edit_table" => vec![
            json!({ "table": "Prices", "set": [{ "row": 1, "column": "Price", "value": "14" }] }),
            json!({ "table": "Prices", "add": [{ "Name": "Silk", "Price": "30" }] }),
            json!({ "table": "Prices", "delete": [1] }),
        ],
        "delete_table" => vec![json!({ "table": "Spare" })],
        "make_list" => {
            vec![json!({ "node": w("Buy now"), "table": "Prices", "fill": { "Label": "Name" } })]
        }
        _ => vec![],
    }
}

/// Where the resolve `res` disagrees with one rebuilt from `doc`.
fn drift(doc: &Document, res: &Resolved) -> Option<String> {
    let fresh = Resolved::rebuild(doc);
    let near = |a: Option<Rect>, b: Option<Rect>| match (a, b) {
        (Some(a), Some(b)) => {
            (a.x0 - b.x0).abs() + (a.y0 - b.y0).abs() + (a.x1 - b.x1).abs() + (a.y1 - b.y1).abs()
                < 1e-6
        }
        (a, b) => a.is_none() && b.is_none(),
    };
    for id in doc.node_ids() {
        let (a, b) = (res.world_transform(id), fresh.world_transform(id));
        let same = match (a, b) {
            (Some(a), Some(b)) => a
                .as_coeffs()
                .iter()
                .zip(b.as_coeffs())
                .all(|(x, y)| (x - y).abs() < 1e-6),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !same {
            return Some(format!(
                "{} world transform {a:?}, rebuilt {b:?}",
                id.to_wire()
            ));
        }
        for (what, a, b) in [
            ("world bounds", res.world_bounds(id), fresh.world_bounds(id)),
            ("ink bounds", res.ink_bounds(id), fresh.ink_bounds(id)),
        ] {
            if !near(a, b) {
                return Some(format!("{} {what} {a:?}, rebuilt {b:?}", id.to_wire()));
            }
        }
    }
    None
}

/// Commit `tx` to `doc` through a history, then undo, redo and undo again, and
/// say what any step broke: the document it lands on, or the resolve each step's
/// dirty set updates. A transaction the document refuses is no case of undo's.
fn round_trip(doc: &mut Document, tx: Transaction) -> Vec<String> {
    let mut out = Vec::new();
    let before = doc.clone();
    let mut res = Resolved::rebuild(doc);
    let mut h = History::new();
    match catch_unwind(AssertUnwindSafe(|| h.commit(doc, tx))) {
        Err(p) => return vec![format!("commit panicked: {}", panic_text(&p))],
        Ok(Err(_)) => return out,
        Ok(Ok(dirty)) => {
            res.update(doc, &dirty);
            if let Some(d) = drift(doc, &res) {
                out.push(format!("after the commit, the updated resolve drifts: {d}"));
            }
        }
    }
    let after = doc.clone();
    let mut go =
        |what: &str, undo: bool, want: &Document, doc: &mut Document, res: &mut Resolved| {
            let r: Result<Option<DirtySet>, OpError> = match catch_unwind(AssertUnwindSafe(|| {
                if undo { h.undo(doc) } else { h.redo(doc) }
            })) {
                Ok(r) => r,
                Err(p) => {
                    out.push(format!("{what} panicked: {}", panic_text(&p)));
                    return false;
                }
            };
            match r {
                Ok(Some(dirty)) => res.update(doc, &dirty),
                Ok(None) => {
                    out.push(format!("{what} found nothing to do"));
                    return false;
                }
                Err(e) => {
                    out.push(format!("{what} refused: {e}"));
                    return false;
                }
            }
            if doc != want {
                out.push(format!("{what} lands on another document"));
                return false;
            }
            if let Some(d) = drift(doc, res) {
                out.push(format!("after {what}, the updated resolve drifts: {d}"));
            }
            true
        };
    let _ = go("undo", true, &before, doc, &mut res)
        && go("redo", false, &after, doc, &mut res)
        && go("a second undo", true, &before, doc, &mut res);
    out
}

/// Every verb's argument sets: the generated ones, then its own.
fn tries(fx: &Fixture, verb: &Verb) -> Vec<Value> {
    (0..TRIES)
        .map(|k| args_for(verb, k, fx))
        .chain(own_cases(fx, verb.name))
        .collect()
}

/// Every case: a verb and one of its argument sets.
fn cases(fx: &Fixture) -> Vec<(String, (&'static str, Value))> {
    let mut v = Vec::new();
    for verb in verbs::VERBS {
        for (k, args) in tries(fx, verb).into_iter().enumerate() {
            v.push((format!("{} #{k}", verb.name), (verb.name, args)));
        }
    }
    v
}

/// The verbs no argument set gets an edit out of, each with why: the suite
/// cannot reach them, so a regression in their undo would pass unseen.
const UNREACHED: &[(&str, &str)] = &[
    (
        "fix_contrast",
        "measures against a rendered backdrop, a probe only the app has",
    ),
    (
        "unlink_table",
        "unlinks a table read from a file on disk, which a fixture cannot hold",
    ),
    (
        "trace_image",
        "renders the picture to trace it, which only the app can",
    ),
];

/// Every verb's edit undoes to the document it was given, redoes to the edit and
/// undoes again, and the resolve each step updates agrees with a rebuilt one.
#[test]
fn every_verbs_edit_undoes_and_redoes_exactly() {
    let fx = fixture();
    common::run_all(&cases(fx), |(name, args)| {
        let mut doc = fx.doc.clone();
        let mut ids = id_source(fx);
        match call(&mut doc, &mut ids, name, args) {
            Ok(done) if done.tx.0.is_empty() => Vec::new(),
            Ok(done) => round_trip(&mut doc, done.tx),
            Err(e) if e.contains("panicked") => vec![format!("{e}\n  args: {args}")],
            Err(_) => Vec::new(),
        }
    });
}

/// No verb leaves a wrong kind, an index out of range, a cycle or a parent that
/// cannot hold the layer to its builder or to the document: those a verb checks
/// first, so its refusal names the argument. The document's own rules (a chart's,
/// a list's) say why themselves.
///
/// flip: `reorder` without its index check → fails at "index out of range";
/// `ungroup` without its `ungroups` check → fails at "names no argument".
#[test]
fn no_verb_leaves_a_plain_refusal_to_the_document() {
    let fx = fixture();
    common::run_all(&cases(fx), |(name, args)| {
        let mut doc = fx.doc.clone();
        let mut ids = id_source(fx);
        let done = match call(&mut doc, &mut ids, name, args) {
            Ok(done) => done,
            Err(e) if e.starts_with(UNNAMED) => return vec![format!("{e}\n  args: {args}")],
            Err(_) => return Vec::new(),
        };
        match doc.apply(&done.tx) {
            Err(e) if plain(&e) => {
                vec![format!(
                    "the document refuses its edit: {e}\n  args: {args}"
                )]
            }
            _ => Vec::new(),
        }
    });
}

/// Every verb but those in `UNREACHED` gets an edit out of some argument set, so
/// the round trip above covers it.
#[test]
fn every_verb_is_reached() {
    let fx = fixture();
    let excused: Vec<&str> = UNREACHED.iter().map(|(n, _)| *n).collect();
    let mut unreached = Vec::new();
    let mut fresh = Vec::new();
    for verb in verbs::VERBS {
        let mut why = BTreeSet::new();
        let reached = tries(fx, verb).iter().any(|args| {
            let mut doc = fx.doc.clone();
            let mut ids = id_source(fx);
            match call(&mut doc, &mut ids, verb.name, args) {
                Ok(d) if !d.tx.0.is_empty() => match doc.apply(&d.tx) {
                    Ok(_) => true,
                    Err(e) => {
                        why.insert(format!("the document refuses its edit: {e}"));
                        false
                    }
                },
                Ok(_) => {
                    why.insert("no change".to_string());
                    false
                }
                Err(e) => {
                    why.insert(e.chars().take(120).collect::<String>());
                    false
                }
            }
        });
        if reached {
            continue;
        }
        unreached.push(verb.name);
        if !excused.contains(&verb.name) {
            let params: Vec<String> = verb
                .params
                .iter()
                .map(|p| {
                    format!(
                        "{}{}: {:?}",
                        p.name,
                        if p.required { "" } else { "?" },
                        p.kind
                    )
                })
                .collect();
            let why: Vec<String> = why.into_iter().take(3).collect();
            fresh.push(format!(
                "{}({})\n    {}",
                verb.name,
                params.join(", "),
                why.join("\n    ")
            ));
        }
    }
    let stale: Vec<_> = excused.iter().filter(|n| !unreached.contains(n)).collect();
    assert!(
        fresh.is_empty() && stale.is_empty(),
        "unreached and not excused:\n{}\nexcused but reached, strike off: {stale:?}",
        fresh.join("\n")
    );
}

/// A run of one edit from each verb that has one, committed in turn on one
/// document: undone to the start it lands on the fixture, redone to the end on
/// the document the run made.
#[test]
fn a_run_of_every_verb_undoes_to_the_start_and_redoes_to_the_end() {
    let fx = fixture();
    let mut doc = fx.doc.clone();
    let mut ids = id_source(fx);
    let mut h = History::new();
    let mut steps = 0;
    for verb in verbs::VERBS {
        for args in tries(fx, verb) {
            let Ok(done) = call(&mut doc, &mut ids, verb.name, &args) else {
                continue;
            };
            if done.tx.0.is_empty() || h.commit(&mut doc, done.tx).is_err() {
                continue;
            }
            steps += 1;
            break;
        }
    }
    assert!(steps > 100, "only {steps} verbs made an edit");
    let end = doc.clone();
    for i in 0..steps {
        h.undo(&mut doc)
            .unwrap_or_else(|e| panic!("undo {i} of {steps}: {e}"))
            .expect("a step to undo");
    }
    assert!(doc == fx.doc, "undone to the start, the fixture");
    for i in 0..steps {
        h.redo(&mut doc)
            .unwrap_or_else(|e| panic!("redo {i} of {steps}: {e}"))
            .expect("a step to redo");
    }
    assert!(doc == end, "redone to the end, the run's document");
}
