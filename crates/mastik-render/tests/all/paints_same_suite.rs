//! The edits that promise to change nothing on the canvas — *Group*, *Ungroup*,
//! *Frame selection*, *Move into* (`reparent`), and the conversions to paths:
//! *Outline shape*, *Flatten*, *Outline text*, *Outline stroke* — each run through
//! the verb registry on a document of transformed, nested and styled layers, and
//! the page rendered on the CPU before and after. The two renders must agree
//! pixel for pixel, but for antialiasing along an edge: a pixel may differ by a
//! little anywhere, and by more only where an edge passes within it.

use mastik_core::kurbo::Rect;
use mastik_core::verbs::{self, Ctx};
use mastik_core::{Document, IdSource, NodeId, Resolved};
use mastik_render::{ImageStore, VelloCpuRenderer, Viewport};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::OnceLock;

/// A channel may differ by this much anywhere: rounding in a premultiplied blend.
const SLACK: i32 = 3;
/// Pixels may differ past `SLACK` along edges, as a share of the pixels drawn.
const EDGE_SHARE: f64 = 0.004;
/// The render scale: past 1, so a sub-pixel shift shows.
const SCALE: f64 = 2.0;
/// How far, in units, a converted edge may sit from the drawn one: *Outline
/// stroke* flattens within 0.05 and refits within 0.1, and the renderer flattens
/// the live stroke too. An edge that far off moves a pixel's coverage by this
/// share of its range at `SCALE`.
const REACH: f64 = 0.25;

struct Fixture {
    doc: Document,
    named: HashMap<String, NodeId>,
    next_seq: u64,
}

impl Fixture {
    fn wire(&self, name: &str) -> String {
        self.named
            .get(name)
            .unwrap_or_else(|| panic!("the fixture has no layer `{name}`"))
            .to_wire()
    }
}

/// Run `name` with `args` on `doc` and apply its edit, with what the components
/// owe it; answers why it was refused.
fn run(doc: &mut Document, ids: &mut IdSource, name: &str, args: &Value) -> Result<(), String> {
    let res = Resolved::rebuild(doc);
    let mut done = verbs::call(
        &mut Ctx {
            doc,
            res: &res,
            ids,
            images: None,
            contrast: None,
        },
        name,
        args,
    )
    .map_err(|e| e.to_string())?;
    mastik_core::propagate::owed(doc, &mut done.tx, ids);
    doc.apply(&done.tx).map(|_| ()).map_err(|e| e.to_string())
}

fn text(name: &str, content: &str, at: [f64; 6]) -> Value {
    json!({
        "kind": { "Text": { "content": content, "sizing": "Auto",
            "style": { "font_family": "Inter", "font_size": 18, "weight": 600 } } },
        "name": name, "fills": ["#1d2b4f"], "transform": at,
    })
}

fn rect(name: &str, w: f64, h: f64, fill: &str, at: [f64; 6]) -> Value {
    json!({ "kind": { "Rect": { "size": { "width": w, "height": h } } },
            "name": name, "fills": [fill], "transform": at })
}

/// A page of layers under every kind of transform and parent the edits meet:
/// a rotated group of every shape kind with strokes of each alignment, a skewed
/// group, a mirrored group, a group at half opacity, a group that multiplies,
/// nested groups, a frame that clips, and text plain, turned and in a frame.
fn fixture() -> &'static Fixture {
    static FIXTURE: OnceLock<Fixture> = OnceLock::new();
    FIXTURE.get_or_init(|| {
        let mut ids = IdSource::new(0x5A3E);
        let page = ids.mint();
        let doc = Document::new(page);
        let p = page.to_wire();
        let shapes = json!({
            "kind": "Group", "name": "Turned",
            "transform": [0.94, 0.342, -0.342, 0.94, 60.0, 20.0],
            "children": [
                { "kind": { "Rect": { "size": { "width": 70, "height": 44 }, "corner_radii": 10,
                    "corner_smoothing": 0.6 } },
                  "name": "Box", "fills": ["#cc3344"],
                  "strokes": [{ "brush": "#112233", "width": 3, "align": "Inside" }] },
                { "kind": { "Ellipse": { "size": { "width": 56, "height": 36 } } },
                  "name": "Dot", "fills": ["#33aa66"], "transform": [1, 0, 0, 1, 90, 4],
                  "strokes": [{ "brush": "#0b3d1f", "width": 4, "align": "Outside" }] },
                { "kind": { "Star": { "size": { "width": 50, "height": 50 }, "points": 5,
                    "inner_ratio": 0.45, "corner_radius": 3 } },
                  "name": "Star", "fills": ["#f2b400"], "transform": [-1, 0, 0, 1, 220, 0],
                  "strokes": [{ "brush": "#5a3d00", "width": 2 }] },
                { "kind": { "Polygon": { "size": { "width": 48, "height": 48 }, "sides": 6,
                    "corner_radius": 6 } },
                  "name": "Hex", "fills": ["#7a44cc"], "transform": [1, 0, 0, 1, 0, 64] },
                { "kind": { "Path": { "path": "M0 0L44 0C66 0 66 44 44 44L0 44Z" } },
                  "name": "Blob", "fills": ["#2a9fd8"], "transform": [1, 0, 0, 1, 70, 66] },
                { "kind": { "Path": { "path": "M0 0C20 -24 44 24 66 0" } },
                  "name": "Curve", "strokes": [{ "brush": "#202020", "width": 5, "cap": "Round" }],
                  "transform": [1, 0, 0, 1, 140, 76] },
                { "kind": { "Line": { "end": [70, 20] } },
                  "name": "Rule", "strokes": [{ "brush": "#202020", "width": 3, "cap": "Square",
                    "dashes": [8, 4] }],
                  "transform": [1, 0, 0, 1, 0, 130] },
                { "kind": { "Ellipse": { "size": { "width": 40, "height": 40 },
                    "arc": { "start": 20, "sweep": 250, "ratio": 0.5 } } },
                  "name": "Donut", "fills": ["#e0607e"], "transform": [1, 0, 0, 1, 90, 120] },
            ],
        });
        let skewed = json!({
            "kind": "Group", "name": "Skewed",
            "transform": [1, 0, 0.35, 1, 330, 40],
            "children": [
                rect("Slab", 60.0, 40.0, "#5566dd", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                { "kind": { "Ellipse": { "size": { "width": 40, "height": 40 } } },
                  "name": "Coin", "fills": ["#ddaa22"], "transform": [1, 0, 0, 1, 50, 30] },
            ],
        });
        let mirrored = json!({
            "kind": "Group", "name": "Mirrored",
            "transform": [-1.2, 0, 0, 0.8, 560, 40],
            "children": [
                rect("Tile", 50.0, 50.0, "#22bbaa", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                text("Mirror text", "Ab", [1.0, 0.0, 0.0, 1.0, 60.0, 10.0]),
            ],
        });
        // Over a backdrop, so a carried opacity and blend have something to show
        // against; each pair once apart and once overlapping.
        let backdrop = rect("Backdrop", 280.0, 200.0, "#f0d040", [1.0, 0.0, 0.0, 1.0, 30.0, 220.0]);
        let pair = |name: &str, look: (&str, Value), a: (&str, &str), b: (&str, &str), x: f64, y: f64, gap: f64| {
            let mut g = json!({
                "kind": "Group", "name": name,
                "transform": [1, 0, 0, 1, x, y],
                "children": [
                    rect(a.0, 50.0, 50.0, a.1, [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                    rect(b.0, 50.0, 50.0, b.1, [1.0, 0.0, 0.0, 1.0, gap, gap / 2.0]),
                ],
            });
            g[look.0] = look.1;
            g
        };
        let half = || ("opacity", json!(0.5));
        let multiply = || ("blend", json!("Multiply"));
        let faded = pair("Faded", half(), ("Under", "#ff2200"), ("Over", "#0022ff"), 40.0, 230.0, 60.0);
        let faded_overlap = pair(
            "Faded overlap", half(), ("Under 2", "#ff2200"), ("Over 2", "#0022ff"), 40.0, 320.0, 25.0,
        );
        let multiplied = pair(
            "Multiplied", multiply(), ("Cyan", "#00ffff"), ("Magenta", "#ff00ff"), 180.0, 230.0, 60.0,
        );
        let multiplied_overlap = pair(
            "Multiplied overlap", multiply(), ("Cyan 2", "#00ffff"), ("Magenta 2", "#ff00ff"), 180.0, 320.0,
            25.0,
        );
        let nested = json!({
            "kind": "Group", "name": "Outer",
            "transform": [0.8, 0, 0, 0.8, 330, 230],
            "children": [{
                "kind": "Group", "name": "Inner",
                "transform": [0.966, -0.259, 0.259, 0.966, 20, 20],
                "children": [
                    rect("Deep", 50.0, 30.0, "#884422", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                    text("Deep text", "Hi", [1.0, 0.0, 0.0, 1.0, 0.0, 36.0]),
                ],
            }],
        });
        let clip = json!({
            "kind": { "Artboard": { "size": { "width": 160, "height": 100 } } },
            "name": "Window", "clip": true, "fills": ["#f4f1ea"],
            "transform": [1, 0, 0, 1, 480, 230],
            "children": [
                rect("Spill", 200.0, 30.0, "#334455", [1.0, 0.0, 0.0, 1.0, -20.0, 10.0]),
                text("Framed text", "Clip me", [1.0, 0.0, 0.0, 1.0, 10.0, 56.0]),
            ],
        });
        // A half-opaque group of a mask and the picture it cuts, in a group of its
        // own, since only the topmost in its parent ungroups; a mode each.
        let masked = |name: &str, mode: &str, inverted: bool, x: f64| {
            let mut m = rect(&format!("{name} mask"), 30.0, 50.0, "#000000a0", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);
            m["mask"] = json!(true);
            m["mask_mode"] = json!(mode);
            m["mask_inverted"] = json!(inverted);
            json!({
                "kind": "Group", "name": format!("{name} holder"),
                "transform": [1, 0, 0, 1, x, 560],
                "children": [{
                    "kind": "Group", "name": name, "opacity": 0.5,
                    "children": [m, rect(&format!("{name} picture"), 50.0, 40.0, "#2266aa", [1.0, 0.0, 0.0, 1.0, 0.0, 5.0])],
                }],
            })
        };
        // Children with an opacity and a blend of their own under a group with both.
        let mut dressed = pair("Dressed", half(), ("Sheer", "#118844"), ("Lit", "#884411"), 40.0, 640.0, 60.0);
        dressed["blend"] = json!("Multiply");
        dressed["children"][0]["opacity"] = json!(0.6);
        dressed["children"][1]["blend"] = json!("Screen");
        let mut ids_doc = (doc, ids);
        for tree in [
            masked("Shaped", "shape", false, 40.0),
            masked("Alpha", "alpha", false, 140.0),
            masked("Alpha out", "alpha", true, 240.0),
            masked("Bright", "luminance", false, 340.0),
            dressed,
            shapes,
            skewed,
            mirrored,
            backdrop,
            faded,
            faded_overlap,
            multiplied,
            multiplied_overlap,
            nested,
            clip,
            text("Plain text", "Plain", [1.0, 0.0, 0.0, 1.0, 40.0, 450.0]),
            text("Turned text", "Turned", [0.866, -0.5, 0.5, 0.866, 180.0, 480.0]),
            json!({ "kind": "Group", "name": "Twins", "transform": [1, 0, 0, 1, 330, 380],
                "children": [
                    rect("Twin A", 50.0, 40.0, "#557733", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                    { "kind": { "Ellipse": { "size": { "width": 50, "height": 50 } } },
                      "name": "Twin B", "fills": ["#557733"], "transform": [0.9, 0.3, -0.3, 0.9, 30, 10] },
                ] }),
            json!({ "kind": "Group", "name": "Pair", "transform": [1, 0, 0, 1, 470, 380],
                "children": [
                    rect("Pair A", 50.0, 40.0, "#335577", [1.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
                    { "kind": { "Star": { "size": { "width": 50, "height": 50 }, "points": 6,
                        "inner_ratio": 0.6 } },
                      "name": "Pair B", "fills": ["#335577"], "transform": [1, 0, 0, 1, 25, 5] },
                ] }),
        ] {
            let (doc, ids) = &mut ids_doc;
            run(doc, ids, "insert_subtree", &json!({ "parent": p, "tree": tree }))
                .unwrap_or_else(|e| panic!("fixture: {e}"));
        }
        let (mut doc, mut ids) = ids_doc;
        let mut named = HashMap::new();
        let name_all = |doc: &Document, named: &mut HashMap<String, NodeId>| {
            for id in doc.node_ids() {
                named.insert(doc.get(id).unwrap().name().to_string(), id);
            }
        };
        name_all(&doc, &mut named);
        let pair = json!([named["Pair A"].to_wire(), named["Pair B"].to_wire()]);
        run(&mut doc, &mut ids, "boolean", &json!({ "nodes": pair, "op": "subtract" }))
            .unwrap_or_else(|e| panic!("fixture boolean: {e}"));
        let merged = doc.get(named["Pair A"]).unwrap().parent().unwrap();
        run(&mut doc, &mut ids, "set_name", &json!({ "node": merged.to_wire(), "name": "Merged" }))
            .unwrap_or_else(|e| panic!("fixture set_name: {e}"));
        name_all(&doc, &mut named);
        Fixture {
            named,
            next_seq: ids.next_seq(),
            doc,
        }
    })
}

/// The page rendered over `view` at `SCALE`.
fn render(doc: &Document, view: Rect) -> Vec<u8> {
    let res = Resolved::rebuild(doc);
    let vp = Viewport {
        view,
        pixel_size: (
            (view.width() * SCALE).round() as u32,
            (view.height() * SCALE).round() as u32,
        ),
    };
    VelloCpuRenderer::new()
        .render_to_rgba(doc, &res, &vp, &ImageStore::new(), doc.first_page())
        .0
}

/// The world box everything on the fixture's page covers, with a margin.
fn view(doc: &Document) -> Rect {
    let res = Resolved::rebuild(doc);
    let page = doc.get(doc.first_page()).unwrap();
    page.children()
        .iter()
        .filter_map(|c| res.ink_bounds(*c))
        .reduce(|a, b| a.union(b))
        .unwrap()
        .inflate(8.0, 8.0)
        .expand()
}

/// A straight-alpha pixel premultiplied, so a nearly clear pixel's colour, which
/// shows as nothing, counts as nothing.
fn premul(p: &[u8]) -> [i32; 4] {
    let a = p[3] as i32;
    [
        p[0] as i32 * a / 255,
        p[1] as i32 * a / 255,
        p[2] as i32 * a / 255,
        a,
    ]
}

/// Whether every pixel round the `i`th of a `w`-wide render is the same as it,
/// within `SLACK`: no edge passes there.
fn flat(px: &[u8], w: usize, i: usize) -> bool {
    let all = px.as_chunks::<4>().0;
    let here = premul(&all[i]);
    let (x, y) = (i % w, i / w);
    (y.saturating_sub(1)..=y + 1)
        .flat_map(|ny| (x.saturating_sub(1)..=(x + 1).min(w - 1)).map(move |nx| ny * w + nx))
        .filter_map(|j| all.get(j))
        .all(|p| {
            premul(p)
                .iter()
                .zip(here)
                .all(|(p, h)| (p - h).abs() <= SLACK)
        })
}

/// Where two renders of `w`-wide pixels disagree: pixels past `SLACK`, beyond
/// `EDGE_SHARE` of those either render draws, any one past what an edge `REACH`
/// off would change, or any one where neither render has an edge, which a small
/// layer painted at another strength is.
fn differ(a: &[u8], b: &[u8], w: usize) -> Option<String> {
    let mut inside = None;
    let mut past = 0usize;
    let mut drawn = 0usize;
    let mut worst = (0i32, 0usize);
    for (i, (pa, pb)) in a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .enumerate()
    {
        if pa[3] > 0 || pb[3] > 0 {
            drawn += 1;
        }
        let d = premul(pa)
            .iter()
            .zip(premul(pb))
            .map(|(x, y)| (x - y).abs())
            .max()
            .unwrap();
        if d > SLACK {
            past += 1;
            if inside.is_none() && flat(a, w, i) && flat(b, w, i) {
                inside = Some((d, i));
            }
        }
        if d > worst.0 {
            worst = (d, i);
        }
    }
    let at = |i: usize| (i % w, i / w);
    let share = past as f64 / drawn.max(1) as f64;
    if let Some((d, i)) = inside {
        let (x, y) = at(i);
        return Some(format!(
            "{past} of {drawn} pixels differ, one by {d} at ({x}, {y}) with no edge near"
        ));
    }
    let edge = (REACH * SCALE * 255.0) as i32;
    if share > EDGE_SHARE || worst.0 > edge {
        let (x, y) = at(worst.1);
        return Some(format!(
            "{past} of {drawn} pixels differ ({:.2}%), worst by {} at ({x}, {y})",
            share * 100.0,
            worst.0
        ));
    }
    None
}

/// Every edit the suite makes: a verb, the layers it names, and its arguments.
fn cases(fx: &Fixture) -> Vec<(String, &'static str, Value)> {
    let w = |n: &str| fx.wire(n);
    let mut v: Vec<(String, &'static str, Value)> = Vec::new();
    let leaves = [
        "Box", "Dot", "Star", "Hex", "Blob", "Curve", "Rule", "Donut", "Slab", "Coin", "Tile",
        "Under", "Cyan", "Deep", "Spill",
    ];
    let texts = [
        "Mirror text",
        "Deep text",
        "Framed text",
        "Plain text",
        "Turned text",
    ];
    let groups = [
        "Turned",
        "Skewed",
        "Mirrored",
        "Faded",
        "Faded overlap",
        "Multiplied",
        "Multiplied overlap",
        "Outer",
        "Inner",
        "Shaped",
        "Alpha",
        "Alpha out",
        "Bright",
        "Dressed",
    ];
    for n in leaves.iter().chain(&texts) {
        v.push((format!("group {n}"), "group", json!({ "nodes": [w(n)] })));
        v.push((format!("frame {n}"), "frame", json!({ "nodes": [w(n)] })));
    }
    for pair in [
        ["Box", "Dot"],
        ["Slab", "Coin"],
        ["Under", "Over"],
        ["Cyan", "Magenta"],
        ["Deep", "Deep text"],
    ] {
        let nodes = json!([w(pair[0]), w(pair[1])]);
        v.push((
            format!("group {}+{}", pair[0], pair[1]),
            "group",
            json!({ "nodes": nodes }),
        ));
        v.push((
            format!("frame {}+{}", pair[0], pair[1]),
            "frame",
            json!({ "nodes": nodes }),
        ));
    }
    for g in groups {
        v.push((
            format!("ungroup {g}"),
            "ungroup",
            json!({ "nodes": [w(g)] }),
        ));
    }
    for (n, into) in [
        ("Dot", "Skewed"),
        ("Slab", "Turned"),
        ("Tile", "Outer"),
        ("Deep", "Mirrored"),
        ("Plain text", "Skewed"),
        ("Box", "page"),
        ("Deep text", "page"),
    ] {
        let parent = if into == "page" {
            fx.doc.first_page().to_wire()
        } else {
            w(into)
        };
        v.push((
            format!("reparent {n} into {into}"),
            "reparent",
            json!({ "node": w(n), "parent": parent }),
        ));
    }
    for n in [
        "Box", "Dot", "Star", "Hex", "Donut", "Slab", "Coin", "Tile", "Deep", "Rule",
    ] {
        v.push((
            format!("outline shape {n}"),
            "outline_shape",
            json!({ "node": w(n) }),
        ));
    }
    for n in ["Box", "Dot", "Star", "Curve", "Rule"] {
        v.push((
            format!("outline stroke {n}"),
            "outline_stroke",
            json!({ "node": w(n) }),
        ));
    }
    for n in texts {
        v.push((
            format!("outline text {n}"),
            "outline_text",
            json!({ "node": w(n) }),
        ));
    }
    v.push((
        "flatten twins".into(),
        "flatten",
        json!({ "nodes": [w("Twin A"), w("Twin B")] }),
    ));
    v.push((
        "flatten merged".into(),
        "flatten",
        json!({ "nodes": [w("Merged")] }),
    ));
    v
}

/// What `name` with `args` changes in the render of the fixture's page, or why it
/// could not run.
fn case(fx: &Fixture, name: &str, args: &Value) -> Option<String> {
    let mut doc = fx.doc.clone();
    let mut ids = IdSource::new(0x5A3E);
    ids.skip_to(fx.next_seq);
    let view = view(&doc);
    let before = render(&doc, view);
    if let Err(e) = run(&mut doc, &mut ids, name, args) {
        return Some(format!("refused: {e}"));
    }
    let after = render(&doc, view);
    let wpx = (view.width() * SCALE).round() as u32;
    let found = differ(&before, &after, wpx as usize);
    if let (Some(_), Ok(dir)) = (&found, std::env::var("PAINTS_DUMP")) {
        let node = args["node"].as_str().unwrap_or("many").replace(':', "_");
        dump(&format!("{dir}/{name}-{node}"), wpx, &before, &after);
    }
    found
}

/// The two renders and where they differ past `SLACK`, in red, as PNGs named from
/// `stem`: what a failing case is read by, with `PAINTS_DUMP` naming a folder.
fn dump(stem: &str, wpx: u32, before: &[u8], after: &[u8]) {
    let hpx = (before.len() / 4) as u32 / wpx;
    let diff: Vec<u8> = before
        .as_chunks::<4>()
        .0
        .iter()
        .zip(after.as_chunks::<4>().0)
        .flat_map(|(a, b)| {
            let d = premul(a)
                .iter()
                .zip(premul(b))
                .map(|(x, y)| (x - y).abs())
                .max();
            [if d > Some(SLACK) { 255 } else { 0 }, 0, 0, 255]
        })
        .collect();
    for (tag, px) in [("before", before), ("after", after), ("diff", &diff[..])] {
        let f = std::fs::File::create(format!("{stem}-{tag}.png")).unwrap();
        let mut e = png::Encoder::new(std::io::BufWriter::new(f), wpx, hpx);
        e.set_color(png::ColorType::Rgba);
        e.write_header().unwrap().write_image_data(px).unwrap();
    }
}

/// Failures known and left, each a case's name and a phrase of its failure; one
/// that stops failing is reported, so it is struck off.
const KNOWN: &[(&str, &str)] = &[
    // A group's opacity and blend apply to its children composited together;
    // carried to each child, overlapping children show or blend through each
    // other, which no per-layer value can undo.
    ("ungroup Faded overlap", "pixels differ"),
    ("ungroup Multiplied overlap", "pixels differ"),
];

/// Every edit that promises to change nothing on the canvas paints the page as it
/// was.
#[test]
fn structure_and_conversions_paint_the_same() {
    let fx = fixture();
    let all = cases(fx);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let mut failures: Vec<(usize, String)> = std::thread::scope(|s| {
        let pool: Vec<_> = (0..workers)
            .map(|_| {
                s.spawn(|| {
                    let mut found = Vec::new();
                    loop {
                        let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let Some((label, verb, args)) = all.get(i) else {
                            return found;
                        };
                        if let Some(f) = case(fx, verb, args) {
                            found.push((i, format!("{label}: {f}")));
                        }
                    }
                })
            })
            .collect();
        pool.into_iter().flat_map(|h| h.join().unwrap()).collect()
    });
    failures.sort();
    let excused = |f: &str| {
        KNOWN
            .iter()
            .any(|(n, p)| f.starts_with(&format!("{n}: ")) && f.contains(p))
    };
    let stale: Vec<String> = KNOWN
        .iter()
        .filter(|(n, p)| {
            !failures
                .iter()
                .any(|(_, f)| f.starts_with(&format!("{n}: ")) && f.contains(p))
        })
        .map(|(n, p)| format!("{n}: \"{p}\" no longer fails; strike it off"))
        .collect();
    let left: Vec<String> = failures
        .into_iter()
        .map(|(_, f)| f)
        .filter(|f| !excused(f))
        .chain(stale)
        .collect();
    assert!(
        left.is_empty(),
        "{} failures over {} cases:\n{}",
        left.len(),
        all.len(),
        left.join("\n")
    );
}
