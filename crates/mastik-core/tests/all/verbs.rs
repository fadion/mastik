//! The verb registry (`verbs`): every verb is well formed, arguments are checked
//! against its parameters before it runs, and a run of verbs edits a document as
//! the canvas would.

use mastik_core::image::ImageSink;
use mastik_core::kurbo::{Affine, Size};
use mastik_core::peniko::Color;
use mastik_core::verbs::{self, Ctx, Done, Lent, ParamKind, VerbError};
use mastik_core::{
    Brush, Document, Fill, Guide, GuideAxis, GuideId, IdSource, ImageEntry, ImageFormat, ImageId,
    ImageSource, NodeId, NodeKind, Operation, Resolved, Transaction, image::image_brush,
};
use serde_json::{Value, json};

/// A document with one page and nothing on it, the id source that made it, and the page.
fn blank() -> (Document, IdSource, NodeId) {
    let mut ids = IdSource::new(0x7E5B);
    let page = ids.mint();
    (Document::new(page), ids, page)
}

/// Run `name` with `args` on `doc` and commit its edit, with what the components owe
/// it, as a script does; answers what it created. Every call also undoes and redoes
/// the edit as `History` does, and checks each lands on the document it should.
/// flip: dropping the last op of a verb's inverse → fails at "undo restores".
fn run(doc: &mut Document, ids: &mut IdSource, name: &str, args: Value) -> Vec<NodeId> {
    let res = Resolved::rebuild(doc);
    let Done {
        mut tx, created, ..
    } = verbs::call(
        &mut Ctx {
            doc,
            res: &res,
            ids,
            images: None,
            contrast: None,
        },
        name,
        &args,
    )
    .unwrap_or_else(|e| panic!("{name}: {e}"));
    mastik_core::propagate::owed(doc, &mut tx, ids);
    round_trip(doc, &tx, name);
    created
}

/// Apply `tx` to `doc`, then its inverse and the inverse's, as undo and redo do,
/// asserting each lands on the document before and after.
fn round_trip(doc: &mut Document, tx: &Transaction, name: &str) {
    let before = doc.clone();
    let undo = doc
        .apply(tx)
        .unwrap_or_else(|e| panic!("{name} commits: {e}"))
        .inverse;
    let after = doc.clone();
    let redo = doc
        .apply_restoring(&undo)
        .unwrap_or_else(|e| panic!("{name} undoes: {e}"))
        .inverse;
    assert!(*doc == before, "{name}: undo restores the document");
    doc.apply_restoring(&redo)
        .unwrap_or_else(|e| panic!("{name} redoes: {e}"));
    assert!(*doc == after, "{name}: redo restores the edit");
}

/// What `name` with `args` answers on `doc`, committing nothing.
fn answer(doc: &Document, ids: &mut IdSource, name: &str, args: Value) -> Result<Done, VerbError> {
    let res = Resolved::rebuild(doc);
    verbs::call(
        &mut Ctx {
            doc,
            res: &res,
            ids,
            images: None,
            contrast: None,
        },
        name,
        &args,
    )
}

/// The parameter `name` with `args` is refused under, panicking when it is not
/// refused as an invalid argument.
fn refused_param(doc: &Document, ids: &mut IdSource, name: &str, args: Value) -> &'static str {
    match answer(doc, ids, name, args) {
        Err(VerbError::Invalid { param, .. }) => param,
        other => panic!("{name}: {other:?}"),
    }
}

/// The JSON a `kind` argument takes for a frame of `w` × `h`.
fn frame(w: f64, h: f64) -> Value {
    serde_json::to_value(NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    })
    .unwrap()
}

/// A frame of `w` × `h` named `name` holding one rectangle, made a main component
/// through `make_component`; answers the main and its rectangle.
fn main_component(
    doc: &mut Document,
    ids: &mut IdSource,
    page: NodeId,
    name: &str,
    w: f64,
) -> (NodeId, NodeId) {
    let f = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(w, 40.0), "name": name }),
    )[0];
    let r = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": f.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let made = run(
        doc,
        ids,
        "make_component",
        json!({ "nodes": [f.to_wire()] }),
    );
    assert_eq!(made, [f], "a frame is made a main where it stands");
    (f, r)
}

/// The JSON a `kind` argument takes for a rectangle of `w` × `h`.
fn rect(w: f64, h: f64) -> Value {
    serde_json::to_value(NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    })
    .unwrap()
}

/// Every verb has a snake_case name of its own, a doc line, and parameters with
/// distinct names, each documented, each choice offering words.
#[test]
fn every_verb_is_well_formed() {
    let mut seen = std::collections::HashSet::new();
    for v in verbs::VERBS {
        assert!(seen.insert(v.name), "{} twice", v.name);
        assert!(
            v.name.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
            "{} is not snake_case",
            v.name
        );
        assert!(!v.doc.is_empty(), "{} has no doc", v.name);
        let mut names = std::collections::HashSet::new();
        for p in v.params {
            assert!(names.insert(p.name), "{}: `{}` twice", v.name, p.name);
            assert!(!p.doc.is_empty(), "{}: `{}` has no doc", v.name, p.name);
            if let ParamKind::Choice(words) = p.kind {
                assert!(!words.is_empty(), "{}: `{}` offers nothing", v.name, p.name);
            }
        }
        assert_eq!(verbs::find(v.name).map(|f| f.name), Some(v.name));
    }
}

/// Every model type a parameter takes has an example, and the example reads as
/// that type, so a caller shown it can send it back as it is.
///
/// flip: `check_model` reading `NodeKind` as another type → fails at "reads as `NodeKind`".
#[test]
fn every_model_parameter_has_an_example_that_reads() {
    let mut models: Vec<&str> = verbs::VERBS
        .iter()
        .flat_map(|v| v.params)
        .filter_map(|p| match p.kind {
            ParamKind::Model(m) => Some(m),
            _ => None,
        })
        .collect();
    models.sort_unstable();
    models.dedup();
    assert!(models.len() > 10, "{models:?}");
    for m in models {
        let example = verbs::example(m).unwrap_or_else(|| panic!("`{m}` has no example"));
        verbs::check_model(m, &example)
            .unwrap_or_else(|e| panic!("`{m}`'s example reads as `{m}`: {e}\n{example}"));
    }
    assert!(verbs::check_model("Colour", &json!("#fff")).is_err());

    let (mut doc, mut ids, page) = blank();
    let tree = verbs::example("Tree").unwrap();
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    );
    assert_eq!(made.len(), 3, "the tree example commits whole");
}

/// Create two rectangles, fill one, group them, align their left edges, then
/// delete the group: each verb's edit commits, and the document reads as the
/// canvas would leave it.
#[test]
fn a_run_of_verbs_edits_the_document() {
    let (mut doc, mut ids, page) = blank();
    let page_wire = page.to_wire();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page_wire, "kind": rect(40.0, 20.0), "name": "A" }),
    )[0];
    let b = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({
            "parent": page_wire,
            "kind": rect(10.0, 10.0),
            "transform": serde_json::to_value(Affine::translate((100.0, 50.0))).unwrap(),
        }),
    )[0];
    assert_eq!(doc.get(page).unwrap().children(), [a, b], "b on top");
    assert_eq!(doc.get(a).unwrap().name(), "A");

    let red = Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 30, 40)).into(),
        visible: true,
    };
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [a.to_wire()], "fills": [serde_json::to_value(&red).unwrap()] }),
    );
    assert_eq!(doc.get(a).unwrap().paint().fills.len(), 1);

    run(
        &mut doc,
        &mut ids,
        "align",
        json!({ "nodes": [a.to_wire(), b.to_wire()], "edge": "left" }),
    );
    let res = Resolved::rebuild(&doc);
    assert_eq!(
        res.world_bounds(b).unwrap().x0,
        res.world_bounds(a).unwrap().x0,
        "left edges lined up"
    );

    let group = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    assert_eq!(doc.get(group).unwrap().children(), [a, b]);
    run(
        &mut doc,
        &mut ids,
        "delete_node",
        json!({ "nodes": [group.to_wire(), a.to_wire()] }),
    );
    assert!(doc.get(group).is_none() && doc.get(a).is_none());
    assert!(doc.get(page).unwrap().children().is_empty());
}

/// Arguments are refused before a verb runs, each refusal naming the parameter:
/// missing, unknown, of the wrong kind, a word not offered, a malformed id.
#[test]
fn arguments_are_checked_against_the_parameters() {
    let (doc, mut ids, page) = blank();
    let res = Resolved::rebuild(&doc);
    let mut ctx = Ctx {
        doc: &doc,
        res: &res,
        ids: &mut ids,
        images: None,
        contrast: None,
    };
    let p = page.to_wire();
    let mut refused = |name: &str, args: Value| match verbs::call(&mut ctx, name, &args) {
        Err(e) => e,
        Ok(_) => panic!("{name} {args} was not refused"),
    };
    assert!(matches!(
        refused("set_name", json!({ "node": p })),
        VerbError::Missing { param: "name", .. }
    ));
    assert!(matches!(
        refused("set_name", json!({ "node": p, "name": "x", "colour": 1 })),
        VerbError::Unexpected { .. }
    ));
    assert!(matches!(
        refused("set_visible", json!({ "nodes": [p], "visible": "yes" })),
        VerbError::Invalid {
            param: "visible",
            ..
        }
    ));
    assert!(matches!(
        refused("boolean", json!({ "nodes": [p], "op": "merge" })),
        VerbError::Invalid { param: "op", .. }
    ));
    assert!(matches!(
        refused("set_name", json!({ "node": "page one", "name": "x" })),
        VerbError::Invalid { param: "node", .. }
    ));
    assert!(matches!(
        refused("set_visible", json!({ "nodes": [], "visible": true })),
        VerbError::Invalid { param: "nodes", .. }
    ));
    assert!(matches!(
        refused("set_name", json!(["not", "an", "object"])),
        VerbError::NotAnObject("set_name")
    ));
    assert!(matches!(
        refused("make_it_pop", json!({})),
        VerbError::Unknown(_)
    ));
}

/// A fill list written whole keeps the item ids the layer's list holds at each
/// position, so an instance still reads the edit as overrides of its main's items.
///
/// flip: `set_fills` keying by position from scratch (`keyed_by_position`) → fails at
/// "the first fill keeps its id".
#[test]
fn a_fill_list_written_whole_keeps_its_ids_by_position() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let fill = |r| Fill {
        brush: Brush::Solid(Color::from_rgb8(r, 0, 0)).into(),
        visible: true,
    };
    // Ids as an edit in the inspector mints them, not positional ones.
    let own: Vec<_> = (0..2)
        .map(|i| mastik_core::Keyed::new(ids.mint_item(), fill(10 + i)))
        .collect();
    let first: Vec<_> = own.iter().map(|k| k.id).collect();
    doc.apply(&Transaction(vec![Operation::SetFills {
        id: a,
        fills: own,
    }]))
    .unwrap();
    let fills: Vec<Value> = [30, 40, 50]
        .map(|r| serde_json::to_value(fill(r)).unwrap())
        .into();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [a.to_wire()], "fills": fills }),
    );
    let again: Vec<_> = doc
        .get(a)
        .unwrap()
        .paint()
        .fills
        .iter()
        .map(|k| k.id)
        .collect();
    assert_eq!(again[0], first[0], "the first fill keeps its id");
    assert_eq!(again[1], first[1]);
    assert!(!first.contains(&again[2]), "a new position gets a new id");
}

/// Deleting a frame takes the guides scoped to it, ahead of the frame, so the
/// inverse puts the frame back before its guide and the undo applies.
///
/// flip: `build::delete` emitting the `DeleteNode`s before `guides_of` → fails at
/// "the undo applies".
#[test]
fn deleting_a_frame_takes_its_guides_and_undoes() {
    let (mut doc, mut ids, page) = blank();
    let frame = ids.mint();
    let guide = GuideId(ids.mint());
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::AddGuide {
            guide: Guide {
                id: guide,
                axis: GuideAxis::Vertical,
                position: 20.0,
                color: None,
                owner: frame,
            },
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let Done { tx, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "delete_node",
        &json!({ "nodes": [frame.to_wire()] }),
    )
    .unwrap();
    let undo = doc.apply(&tx).expect("the delete commits").inverse;
    assert!(doc.guide(guide).is_none(), "the guide went with its frame");
    doc.apply(&undo).expect("the undo applies");
    assert!(doc.get(frame).is_some() && doc.guide(guide).is_some());
}

/// `clean_up` with no layers named cleans every page with the box's defaults, and
/// a rule switched off by name is left.
#[test]
fn clean_up_takes_what_draws_nothing_and_obeys_its_switches() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let empty = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": f.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "clean_up",
        json!({ "empty_layers": false }),
    );
    assert!(doc.get(empty).is_some(), "switched off by name");
    run(&mut doc, &mut ids, "clean_up", json!({}));
    assert!(
        doc.get(empty).is_none() && doc.get(f).is_none(),
        "both drew nothing"
    );
}

/// `duplicate` copies the outermost layers given, each copy one step above its
/// original with a copy's name, moved by the offset; a child named beside its group
/// is copied once, inside the group's copy.
///
/// flip: `duplicate_placements` skipping `outermost` → fails at "one copy per outermost layer".
#[test]
fn duplicate_copies_each_outermost_layer_above_it() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let b = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let c = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let group = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [b.to_wire(), c.to_wire()] }),
    )[0];
    let copies = run(
        &mut doc,
        &mut ids,
        "duplicate",
        json!({ "nodes": [a.to_wire(), group.to_wire(), b.to_wire()], "dx": 30, "dy": -5 }),
    );
    assert_eq!(copies.len(), 2, "one copy per outermost layer");
    assert_eq!(
        doc.get(page).unwrap().children(),
        [a, copies[0], group, copies[1]],
        "each copy one step above its original"
    );
    assert_eq!(doc.get(copies[1]).unwrap().children().len(), 2);
    assert_ne!(
        doc.get(copies[0]).unwrap().name(),
        doc.get(a).unwrap().name()
    );
    let res = Resolved::rebuild(&doc);
    let (from, to) = (
        res.world_bounds(a).unwrap(),
        res.world_bounds(copies[0]).unwrap(),
    );
    assert_eq!((to.x0 - from.x0, to.y0 - from.y0), (30.0, -5.0));
}

/// `insert_subtree` creates a nested tree in one edit, each layer with the
/// properties given and its children bottom first, answers its layers root first,
/// and undoes as one step; a field no layer takes is refused before anything runs.
///
/// flip: `tree_ops` creating each child at index 0 → fails at "children bottom first".
#[test]
fn insert_subtree_creates_a_tree_in_one_edit() {
    let (mut doc, mut ids, page) = blank();
    let fill = serde_json::to_value(Fill {
        brush: Brush::Solid(Color::from_rgb8(10, 20, 30)).into(),
        visible: true,
    })
    .unwrap();
    let frame = serde_json::to_value(NodeKind::Artboard {
        size: Size::new(200.0, 100.0),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    })
    .unwrap();
    let tree = json!({
        "kind": frame,
        "name": "Card",
        "clip": true,
        "children": [
            { "kind": rect(10.0, 10.0), "name": "Back", "fills": [fill], "opacity": 0.5 },
            { "kind": "Group", "name": "Front", "children": [
                { "kind": rect(5.0, 5.0), "blend": "Multiply", "visible": false },
            ] },
        ],
    });
    let res = Resolved::rebuild(&doc);
    let Done { tx, created, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "insert_subtree",
        &json!({ "parent": page.to_wire(), "tree": tree }),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let undo = doc.apply(&tx).expect("the tree commits").inverse;
    let [card, back, front, inner] = created[..] else {
        panic!("four layers, root first: {created:?}");
    };
    assert_eq!(doc.get(page).unwrap().children(), [card]);
    assert_eq!(
        doc.get(card).unwrap().children(),
        [back, front],
        "children bottom first"
    );
    assert_eq!(doc.get(front).unwrap().children(), [inner]);
    assert_eq!(doc.get(card).unwrap().name(), "Card");
    let b = doc.get(back).unwrap();
    assert_eq!((b.paint().fills.len(), b.opacity()), (1, 0.5));
    let i = doc.get(inner).unwrap();
    assert!(!i.visible());
    assert_eq!(i.blend(), mastik_core::BlendMode::Multiply);
    doc.apply(&undo).expect("the undo applies");
    assert!(doc.get(page).unwrap().children().is_empty());

    let res = Resolved::rebuild(&doc);
    let refused = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "insert_subtree",
        &json!({ "parent": page.to_wire(), "tree": { "kind": rect(1.0, 1.0), "colour": "red" } }),
    );
    assert!(
        matches!(refused, Err(VerbError::Invalid { param: "tree", .. })),
        "{refused:?}"
    );
}

/// A tree carrying a layer's `note`, as `get_tree` reads it, inserts with the
/// annotation on its layer.
/// flip: `tree_ops` not writing the note → fails at the note's assertion.
#[test]
fn an_inserted_tree_carries_its_note() {
    let (doc, mut ids, page) = blank();
    let res = Resolved::rebuild(&doc);
    let Done { tx, created, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "insert_subtree",
        &json!({ "parent": page.to_wire(), "tree": { "kind": rect(10.0, 10.0), "note": "48 px touch target" } }),
    )
    .unwrap_or_else(|e| panic!("the tree commits: {e}"));
    let mut doc = doc;
    doc.apply(&tx).expect("the tree commits");
    assert_eq!(doc.get(created[0]).unwrap().note(), "48 px touch target");
}

/// Why a model argument is refused, panicking when it is not refused so.
fn refused_why(doc: &Document, ids: &mut IdSource, name: &str, args: Value) -> String {
    match answer(doc, ids, name, args) {
        Err(VerbError::Invalid { why, .. }) => why,
        other => panic!("{name}: {other:?}"),
    }
}

/// `set_page_play` refuses a device no preset has, naming the ones offered; a
/// retired device a file may name is still taken.
/// flip: `set_page_play` without its device check → `refused_why` panics.
#[test]
fn set_page_play_refuses_an_unknown_device() {
    let (mut doc, mut ids, page) = blank();
    let args = json!({ "page": page.to_wire(), "play": { "device": "iPhone 15" } });
    let why = refused_why(&doc, &mut ids, "set_page_play", args);
    assert!(why.contains("no device is called `iPhone 15`"), "{why}");
    assert!(
        why.contains("iPhone 18 Pro"),
        "names the offered ones: {why}"
    );
    let args = json!({ "page": page.to_wire(), "play": { "device": "iPhone 16" } });
    run(&mut doc, &mut ids, "set_page_play", args);
}

/// A model argument is refused naming where it went wrong, and a field the model
/// has no place for is refused rather than dropped.
///
/// flip: `read_model` leaving out the `serde_ignored` check → the misspelt tree
/// is taken, and `refused_why` panics.
#[test]
fn a_model_argument_is_refused_with_its_path() {
    let (doc, mut ids, page) = blank();
    let typo = json!({ "kind": frame(10.0, 10.0), "display": { "Flex": { "gapp": 4 } } });
    let why = refused_why(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": typo }),
    );
    assert!(
        why.starts_with("at `display.Flex.gapp`: no such field; the fields there are")
            && why.contains("`gap`")
            && why.contains("`wrap`"),
        "a field it does not have, with every one there is: {why}"
    );
    let text = json!({ "Text": { "content": "Hi", "sizing": { "AutoHeight": { "w": 1 } } } });
    let bad =
        json!({ "kind": "Group", "children": [{ "kind": rect(1.0, 1.0) }, { "kind": text }] });
    let why = refused_why(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": bad }),
    );
    assert!(
        why.starts_with("at `children[1].kind.Text.sizing"),
        "the path of the refused value: {why}"
    );
}

/// A field a stroke, a paragraph or a chart's options have no place for is
/// refused with every field there, which no example shows whole, and a tree's
/// corners point to its `kind`.
///
/// flip: `model_fields` answering `None` for a stroke → fails at "a stroke's
/// `dashes`", whose example leaves them out; for chart options → fails at "a
/// chart option's fields".
#[test]
fn an_unknown_field_is_refused_with_every_field_there_is() {
    let (doc, mut ids, page) = blank();
    let dashed = json!({ "kind": rect(10.0, 10.0),
        "strokes": [{ "brush": "#000000", "width": 2, "dash": [4, 4] }] });
    let why = refused_why(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": dashed }),
    );
    assert!(
        why.contains("the fields there are") && why.contains("`dashes`"),
        "a stroke's `dashes`: {why}"
    );
    let spaced = json!({ "kind": { "Text": { "content": "Hi", "sizing": "Auto",
        "paragraph": { "paragraph_spacing": "8px" } } } });
    let why = refused_why(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": spaced }),
    );
    assert!(why.contains("`spacing`"), "a paragraph's `spacing`: {why}");
    // Checked before the chart is looked for, so any layer reaches it.
    let colours = json!({ "node": page.to_wire(), "options": { "series_colors": {} } });
    let why = refused_why(&doc, &mut ids, "set_chart", colours);
    assert!(why.contains("`legend`"), "a chart option's fields: {why}");
    // An ellipse has no corners to take it; a frame's or rectangle's moves in.
    let ellipse = json!({ "Ellipse": { "size": { "width": 10, "height": 10 } } });
    let rounded = json!({ "kind": ellipse, "corner_radius": 8 });
    let why = refused_why(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": rounded }),
    );
    assert!(why.contains("part of its `kind`"), "{why}");
}

/// `insert_subtree` takes the forms `get_node` and CSS write: lengths as `"22px"`,
/// a sizing as `{type, width}`, an effect and a fill flat with their opacity, a
/// shadow's offset as CSS's `x` and `y` with no spread, a rectangle with no corners, one-number padding and `gap`, a path as SVG data;
/// and `verbs::tree` answers a length and the path in those forms, which read back.
///
/// flip: `loosen_effect` keeping a flat effect's `opacity` out of its colour →
/// fails at "the opacity is the shadow's alpha".
#[test]
fn insert_subtree_takes_what_get_node_and_css_write() {
    use mastik_core::container::Display;
    use mastik_core::{EffectKind, Length, TextSizing};
    let (mut doc, mut ids, page) = blank();
    let tree = json!({
        "kind": frame(300.0, 200.0),
        "display": { "Flex": { "gap": 12, "padding": 8 } },
        "children": [
            { "kind": { "Rect": { "size": { "width": 40, "height": 40 } } },
              "fills": [{ "id": "0:0", "index": 0, "paint": { "type": "Solid", "color": "#ff7a1a", "alpha": 0.5 } }],
              "effects": [{ "kind": "DropShadow", "blur": 14, "color": "#12352a", "opacity": 0.3, "offset": [0, 6], "spread": 0 },
                          { "type": "InnerShadow", "color": "#00000066", "y": 12, "blur": 24 }] },
            { "kind": { "Text": { "content": "Hi", "sizing": { "type": "AutoHeight", "width": 120 },
                                   "style": { "line_height": "22px", "letter_spacing": "-0.5px" } } } },
            { "kind": { "Path": { "svg": "M0,0 L10,10 L20,0" } } },
        ],
    });
    let created = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    );
    let [card, rect, text, path] = created[..] else {
        panic!("four layers: {created:?}");
    };
    let Some(Display::Flex(flex)) = doc.get(card).unwrap().display() else {
        panic!("a flex frame");
    };
    assert_eq!(
        (flex.row_gap, flex.column_gap, flex.padding),
        (12.0, 12.0, [8.0; 4])
    );
    let r = doc.get(rect).unwrap();
    let NodeKind::Rect { corner_radii, .. } = r.kind() else {
        panic!("a rect");
    };
    assert_eq!(corner_radii.top_left, 0.0, "square unless given");
    let fill = &r.paint().fills[0];
    assert_eq!(
        fill.brush,
        Brush::Solid(Color::from_rgb8(255, 122, 26).multiply_alpha(0.5)).into(),
        "the paint's alpha is the fill's"
    );
    let effect = &r.effects()[0];
    let EffectKind::DropShadow(shadow) = &effect.kind else {
        panic!("a drop shadow");
    };
    assert!(effect.visible);
    assert!(
        (shadow.color.components[3] - 0.3).abs() < 1e-6,
        "the opacity is the shadow's alpha"
    );
    // CSS's `x` and `y` beside a shadow's other numbers are its offset.
    let EffectKind::InnerShadow(inner) = &r.effects()[1].kind else {
        panic!("an inner shadow");
    };
    assert_eq!((inner.offset.x, inner.offset.y), (0.0, 12.0));
    let NodeKind::Text { style, sizing, .. } = doc.get(text).unwrap().kind() else {
        panic!("a text");
    };
    assert_eq!(style.line_height, Some(Length::Px(22.0)));
    assert_eq!(style.letter_spacing, Length::Px(-0.5));
    assert_eq!(*sizing, TextSizing::AutoHeight(120.0));
    let read_text = verbs::tree(&doc, text).expect("the text's tree");
    assert_eq!(
        read_text["kind"]["Text"]["style"]["line_height"],
        json!("22px"),
        "a length reads back as written"
    );
    let read = verbs::tree(&doc, path).expect("the path's tree");
    assert_eq!(read["kind"]["Path"]["path"], json!("M0,0 L10,10 L20,0"));
    let again = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    );
    assert_eq!(
        doc.get(again[0]).unwrap().kind(),
        doc.get(path).unwrap().kind(),
        "the tree read back writes the same path"
    );
}

/// `style_text` sets a range of characters as runs, counted in characters, not
/// bytes, and the whole text as its defaults with that attribute's runs dropped;
/// `style_paragraphs` reaches the whole paragraph a range touches; a range past the
/// text is refused.
///
/// flip: `char_range` taking the arguments as byte offsets → fails at "the run
/// covers `world`".
#[test]
fn style_text_sets_runs_over_a_range_and_defaults_over_all() {
    use mastik_core::{CharAttr, Length, ParaAttr};
    let (mut doc, mut ids, page) = blank();
    let content = "Héllo world\nSecond";
    let kind = serde_json::to_value(NodeKind::Text {
        content: content.into(),
        style: Box::default(),
        spans: Default::default(),
        para_spans: Default::default(),
        paragraph: Default::default(),
        block: Default::default(),
        sizing: mastik_core::TextSizing::Auto,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    })
    .unwrap();
    let t = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": kind }),
    )[0];
    let w = t.to_wire();
    let bold = serde_json::to_value(vec![CharAttr::Weight(700)]).unwrap();
    run(
        &mut doc,
        &mut ids,
        "style_text",
        json!({ "node": w, "attrs": bold, "start": 6, "end": 11 }),
    );
    let text = |doc: &Document| match doc.get(t).unwrap().kind().clone() {
        NodeKind::Text {
            style,
            spans,
            para_spans,
            ..
        } => (style, spans, para_spans),
        _ => unreachable!(),
    };
    let (style, spans, _) = text(&doc);
    let world = content.find("world").unwrap();
    assert_eq!(
        spans.values_in(&style, mastik_core::CharAttrKind::Weight, world..world + 5),
        [CharAttr::Weight(700)],
        "the run covers `world`"
    );
    assert_eq!(
        style.get(mastik_core::CharAttrKind::Weight),
        CharAttr::Weight(400)
    );

    run(
        &mut doc,
        &mut ids,
        "style_text",
        json!({ "node": w, "attrs": serde_json::to_value(vec![CharAttr::Weight(300)]).unwrap() }),
    );
    let (style, spans, _) = text(&doc);
    assert_eq!(
        style.get(mastik_core::CharAttrKind::Weight),
        CharAttr::Weight(300)
    );
    assert!(
        spans.is_empty(),
        "the whole-text write drops the weight's runs"
    );

    let spacing = serde_json::to_value(vec![ParaAttr::Spacing(Length::Px(12.0))]).unwrap();
    run(
        &mut doc,
        &mut ids,
        "style_paragraphs",
        json!({ "node": w, "attrs": spacing, "start": 14, "end": 15 }),
    );
    let (_, _, para) = text(&doc);
    let second = content.find("Second").unwrap();
    assert_eq!(para.as_slice().len(), 1);
    assert_eq!(
        (para.as_slice()[0].start, para.as_slice()[0].end),
        (second, content.len())
    );

    let res = Resolved::rebuild(&doc);
    let past = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "style_text",
        &json!({ "node": w, "attrs": [], "end": 99 }),
    );
    assert!(
        matches!(past, Err(VerbError::Invalid { param: "end", .. })),
        "{past:?}"
    );

    // `set_block_style` writes the block whole, on text layers only.
    let block = mastik_core::BlockStyle {
        vertical_align: mastik_core::VerticalAlign::Bottom,
        max_lines: 2,
        ..Default::default()
    };
    run(
        &mut doc,
        &mut ids,
        "set_block_style",
        json!({ "nodes": [w], "block": block }),
    );
    let NodeKind::Text { block: now, .. } = doc.get(t).unwrap().kind() else {
        panic!("a text");
    };
    assert_eq!(*now, block, "the block as given");
}

/// A range style on a text whose content is bound counts the characters it
/// draws, and the edit detaches the content to that string carrying the run,
/// as the editor's styling does; `set_text_style`'s `spans` too.
///
/// flip: `text_of` reading the stored literal → refused, "the text has 0
/// characters"; `set_text_style` putting the runs in its `SetTextStyle` → fails
/// at "detached to what it drew" for that door.
#[test]
fn style_text_counts_a_bound_texts_drawn_characters() {
    use mastik_core::CharAttr;
    let bold = serde_json::to_value(vec![CharAttr::Weight(700)]).unwrap();
    let run = json!([{ "start": 1, "end": 3, "attr": { "Weight": 700 } }]);
    for (verb, args) in [
        ("style_text", json!({ "attrs": bold, "start": 1, "end": 3 })),
        (
            "set_text_style",
            json!({ "style": { "italic": true }, "spans": run }),
        ),
    ] {
        styles_a_bound_texts_run(verb, args);
    }
}

/// `verb` with `args` (and the text named) on a text bound to "Hello", committed
/// as the app commits, styles `el` bold and detaches the content to "Hello".
fn styles_a_bound_texts_run(verb: &str, mut args: Value) {
    use mastik_core::CharAttr;
    let (mut doc, mut ids, _) = blank();
    let hello = serde_json::to_value(mastik_core::Cell::String("Hello".into())).unwrap();
    let kind = serde_json::to_value(NodeKind::Text {
        content: "x".into(),
        style: Box::default(),
        spans: Default::default(),
        para_spans: Default::default(),
        paragraph: Default::default(),
        block: Default::default(),
        sizing: mastik_core::TextSizing::Auto,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    })
    .unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "string", "name": "greeting", "value": hello }, "as": "v" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": kind }, "as": "t" },
        { "verb": "bind_variable", "args": { "nodes": ["@t"], "field": "content", "variable": "@v" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let t = NodeId::from_wire(&made[1][0]).unwrap();
    args["node"] = json!(t.to_wire());
    args["nodes"] = json!([t.to_wire()]);
    if verb == "style_text" {
        args.as_object_mut().unwrap().remove("nodes");
    } else {
        args.as_object_mut().unwrap().remove("node");
    }
    let res = Resolved::rebuild(&doc);
    let Done { tx, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        verb,
        &args,
    )
    .unwrap_or_else(|e| panic!("{verb}: {e}"));
    // Committed as the app commits: its settle detaches what a range writes.
    let tx = mastik_core::build::settle_edit(&doc, &res, &mut ids, tx).tx;
    doc.apply(&tx).expect("the style lands");
    let node = doc.get(t).unwrap();
    let NodeKind::Text {
        content,
        style,
        spans,
        ..
    } = node.kind()
    else {
        panic!("a text");
    };
    assert_eq!(content, "Hello", "{verb}: detached to what it drew");
    assert_eq!(
        spans.values_in(style, mastik_core::CharAttrKind::Weight, 1..3),
        [CharAttr::Weight(700)],
        "{verb}: the run covers `el`"
    );
}

/// `set_text_style` changes only the fields it is given: each text keeps its own
/// family and the rest, and a length may be written `"28px"`.
///
/// flip: `set_text_style` completing the style from the default rather than from
/// the text's own → fails at "the family is the text's own".
#[test]
fn set_text_style_changes_only_what_it_is_given() {
    use mastik_core::{Length, TextStyle};
    let (mut doc, mut ids, page) = blank();
    let style = TextStyle {
        font_family: "Inter Tight".into(),
        italic: true,
        ..TextStyle::default()
    };
    let kind = json!({ "Text": { "content": "Hi", "sizing": "Auto", "style": style } });
    let t = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": kind }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_text_style",
        json!({ "nodes": [t.to_wire()], "style": { "font_size": 20, "line_height": "28px" } }),
    );
    let NodeKind::Text { style, .. } = doc.get(t).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!(
        style.font_family, "Inter Tight",
        "the family is the text's own"
    );
    assert!(style.italic);
    assert_eq!(
        (style.font_size, style.line_height),
        (20.0, Some(Length::Px(28.0)))
    );
}

/// The JSON a `kind` argument takes for an open path from `a` to `b`.
fn segment(a: (f64, f64), b: (f64, f64)) -> Value {
    let mut path = mastik_core::kurbo::BezPath::new();
    path.move_to(a);
    path.line_to(b);
    serde_json::to_value(NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: mastik_core::symmetry::PathMirror::NONE,
    })
    .unwrap()
}

/// `join_paths` splices two open paths at their nearest ends into the first, and
/// the second goes; a path with no open end is refused.
///
/// flip: `edit::path_join_ends` keeping the farthest pair → fails at "joined at
/// the near ends".
#[test]
fn join_paths_splices_the_nearest_ends() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": segment((0.0, 0.0), (10.0, 0.0)) }),
    )[0];
    let b = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": segment((12.0, 0.0), (30.0, 5.0)) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "join_paths",
        json!({ "node": a.to_wire(), "other": b.to_wire() }),
    );
    assert!(doc.get(b).is_none(), "the second path went");
    let res = Resolved::rebuild(&doc);
    let (_, subs) = mastik_core::edit::path_subpaths(&doc, &res, a).unwrap();
    let at: Vec<(f64, f64)> = subs[0].anchors.iter().map(|x| (x.at.x, x.at.y)).collect();
    assert_eq!(subs.len(), 1);
    assert_eq!(
        at,
        [(0.0, 0.0), (10.0, 0.0), (12.0, 0.0), (30.0, 5.0)],
        "joined at the near ends"
    );
}

/// A path layer of `path` at `at`, made through `create_node`.
fn path_at(doc: &mut Document, ids: &mut IdSource, page: NodeId, path: &str, at: Affine) -> NodeId {
    let kind = serde_json::to_value(NodeKind::Path {
        path: mastik_core::kurbo::BezPath::from_svg(path).unwrap(),
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: mastik_core::symmetry::PathMirror::NONE,
    })
    .unwrap();
    let transform = serde_json::to_value(at).unwrap();
    run(
        doc,
        ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": kind, "transform": transform }),
    )[0]
}

/// The anchors of path `id` in its own space: each point and its arriving and
/// leaving control points.
fn local_anchors(doc: &Document, id: NodeId) -> Vec<[(f64, f64); 3]> {
    let NodeKind::Path {
        path, corner_radii, ..
    } = doc.get(id).unwrap().kind()
    else {
        panic!("not a path");
    };
    let xy = |p: mastik_core::kurbo::Point| ((p.x * 1e6).round() / 1e6, (p.y * 1e6).round() / 1e6);
    mastik_core::edit::pen_anchors(path, corner_radii)
        .iter()
        .flat_map(|s| s.anchors.clone())
        .map(|a| [xy(a.at), xy(a.arriving()), xy(a.leaving())])
        .collect()
}

/// `set_point` reads and writes a point in the layer's own space, keeps a
/// coordinate it was not given, and leaves the other points where they were.
///
/// flip: `set_point` placing `x` and `y` in world space → fails at "moved in
/// the layer's space".
#[test]
fn set_point_moves_a_point_in_the_layers_space() {
    let (mut doc, mut ids, page) = blank();
    let at = Affine::translate((100.0, 50.0));
    let p = path_at(&mut doc, &mut ids, page, "M0,0 L10,0 L10,10", at);
    run(
        &mut doc,
        &mut ids,
        "set_point",
        json!({ "node": p.to_wire(), "point": 1, "x": 20 }),
    );
    let points: Vec<(f64, f64)> = local_anchors(&doc, p).iter().map(|a| a[0]).collect();
    assert_eq!(
        points,
        [(0.0, 0.0), (20.0, 0.0), (10.0, 10.0)],
        "moved in the layer's space"
    );
}

/// One handle given on a smooth point mirrors the other; both given set both,
/// breaking the pair; then one given on the broken point leaves the other.
///
/// flip: `set_point` always breaking the pair → fails at "a smooth point stays
/// smooth".
#[test]
fn set_point_mirrors_a_handle_only_on_a_smooth_point() {
    let (mut doc, mut ids, page) = blank();
    let p = path_at(
        &mut doc,
        &mut ids,
        page,
        "M0,0 C0,0 5,0 10,0 C15,0 20,0 20,0",
        Affine::IDENTITY,
    );
    let set = |doc: &mut Document, ids: &mut IdSource, args: Value| {
        let mut call = json!({ "node": p.to_wire(), "point": 1 });
        call.as_object_mut()
            .unwrap()
            .extend(args.as_object().unwrap().clone());
        run(doc, ids, "set_point", call);
    };
    set(&mut doc, &mut ids, json!({ "out_x": 10, "out_y": 5 }));
    assert_eq!(
        local_anchors(&doc, p)[1],
        [(10.0, 0.0), (10.0, -5.0), (10.0, 5.0)],
        "a smooth point stays smooth"
    );
    set(
        &mut doc,
        &mut ids,
        json!({ "in_x": 5, "in_y": 0, "out_x": 10, "out_y": 5 }),
    );
    assert_eq!(
        local_anchors(&doc, p)[1],
        [(10.0, 0.0), (5.0, 0.0), (10.0, 5.0)],
        "both handles set as given"
    );
    set(&mut doc, &mut ids, json!({ "out_y": 8 }));
    assert_eq!(
        local_anchors(&doc, p)[1],
        [(10.0, 0.0), (5.0, 0.0), (10.0, 8.0)],
        "a broken point stays broken"
    );
}

/// `set_point` rounds the corner at a point, and refuses a layer that is not a
/// path, a point or subpath past the end, a negative radius and a call that
/// changes nothing.
#[test]
fn set_point_rounds_a_corner_and_refuses_what_is_not_there() {
    let (mut doc, mut ids, page) = blank();
    let p = path_at(
        &mut doc,
        &mut ids,
        page,
        "M0,0 L10,0 L10,10",
        Affine::IDENTITY,
    );
    run(
        &mut doc,
        &mut ids,
        "set_point",
        json!({ "node": p.to_wire(), "point": 1, "radius": 4 }),
    );
    let NodeKind::Path { corner_radii, .. } = doc.get(p).unwrap().kind() else {
        panic!("not a path");
    };
    assert_eq!(corner_radii, &[0.0, 4.0]);
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let wire = p.to_wire();
    for (args, param) in [
        (json!({ "node": r.to_wire(), "point": 0, "x": 1 }), "node"),
        (json!({ "node": wire, "point": 3, "x": 1 }), "point"),
        (
            json!({ "node": wire, "point": 0, "subpath": 1, "x": 1 }),
            "subpath",
        ),
        (json!({ "node": wire, "point": 0, "radius": -1 }), "radius"),
    ] {
        assert_eq!(refused_param(&doc, &mut ids, "set_point", args), param);
    }
    let idle = answer(
        &doc,
        &mut ids,
        "set_point",
        json!({ "node": wire, "point": 0 }),
    );
    assert!(matches!(idle, Err(VerbError::Nothing(_))), "{idle:?}");
}

/// `set_geometry` refuses a rounded path's drawn outline written back as its
/// points, whole or with a point moved, and takes its anchors moved.
///
/// flip: `bakes_rounding` answering `false` → the drawn outline commits, and
/// `refused_param` panics on it.
#[test]
fn set_geometry_refuses_a_rounded_paths_drawn_outline() {
    use mastik_core::kurbo::BezPath;
    let (mut doc, mut ids, page) = blank();
    let p = path_at(
        &mut doc,
        &mut ids,
        page,
        "M0,0 L40,0 L40,40",
        Affine::IDENTITY,
    );
    run(
        &mut doc,
        &mut ids,
        "set_point",
        json!({ "node": p.to_wire(), "point": 1, "radius": 8 }),
    );
    let drawn = mastik_core::geometry::local_path(doc.get(p).unwrap().kind()).unwrap();
    let mut nudged = drawn.clone();
    if let Some(mastik_core::kurbo::PathEl::LineTo(end)) = nudged.elements_mut().last_mut() {
        end.y += 5.0;
    }
    let patch = |path: BezPath, radii: Vec<f64>| {
        json!({
            "node": p.to_wire(),
            "geometry": serde_json::to_value(mastik_core::GeometryPatch::Path {
                path,
                corner_radii: radii,
                mirror: None,
            })
            .unwrap(),
        })
    };
    assert_eq!(
        refused_param(&doc, &mut ids, "set_geometry", patch(drawn, vec![])),
        "geometry",
        "the outline as drawn"
    );
    assert_eq!(
        refused_param(&doc, &mut ids, "set_geometry", patch(nudged, vec![])),
        "geometry",
        "the outline with its last point moved"
    );
    let moved = BezPath::from_svg("M0,0 L50,0 L40,40").unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_geometry",
        patch(moved, vec![0.0, 8.0]),
    );
    let points: Vec<(f64, f64)> = local_anchors(&doc, p).iter().map(|a| a[0]).collect();
    assert_eq!(points, [(0.0, 0.0), (50.0, 0.0), (40.0, 40.0)]);
}

/// `set_geometry` refuses a negative size for any kind, as `set_size` does.
/// flip: `set_geometry`'s negative test asking text sizing alone → the size
/// commits and `refused_param` panics on it.
#[test]
fn set_geometry_refuses_a_negative_size() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(120.0, 80.0) }),
    )[0];
    let args = json!({
        "node": r.to_wire(),
        "geometry": { "Size": { "width": -120.0, "height": 80.0 } },
    });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_geometry", args),
        "geometry"
    );
}

/// What the document would refuse as the wrong kind, an index past the end or a
/// cycle is refused first, naming the argument at fault.
///
/// flip: `set_text` without its text-layer check → `refused_param` panics on the
/// edit it answers.
#[test]
fn a_kind_index_or_cycle_the_document_refuses_names_its_argument() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(200.0, 100.0) }),
    )[0];
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": f.to_wire(), "kind": rect(20.0, 20.0) }),
    )[0];
    let (f, r) = (f.to_wire(), r.to_wire());
    for (verb, args, param) in [
        ("set_text", json!({ "node": r, "text": "Hi" }), "node"),
        ("set_mask", json!({ "nodes": [f], "mask": true }), "nodes"),
        (
            "set_geometry",
            json!({ "node": r, "geometry": { "Sides": 5 } }),
            "geometry",
        ),
        ("reorder", json!({ "node": r, "index": 1 }), "index"),
        ("reparent", json!({ "node": f, "parent": r }), "parent"),
        ("reparent", json!({ "node": f, "parent": f }), "parent"),
    ] {
        assert_eq!(refused_param(&doc, &mut ids, verb, args), param, "{verb}");
    }
}

/// `repeat` makes a group of the original and its copies round the point, named
/// for the count.
#[test]
fn repeat_makes_a_ring_in_a_group() {
    let (mut doc, mut ids, page) = blank();
    let at = serde_json::to_value(Affine::translate((100.0, 0.0))).unwrap();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "name": "Tick", "transform": at }),
    )[0];
    let g = run(
        &mut doc,
        &mut ids,
        "repeat",
        json!({ "nodes": [r.to_wire()], "count": 4, "x": 0, "y": 0 }),
    )[0];
    let group = doc.get(g).unwrap();
    assert_eq!(group.children().len(), 4);
    assert_eq!(group.name(), "Tick × 4");
    let res = Resolved::rebuild(&doc);
    let b = res.world_bounds(g).unwrap();
    assert!(
        (b.x0 + 110.0).abs() < 1e-6 && (b.x1 - 110.0).abs() < 1e-6,
        "{b:?}"
    );
}

/// A ring's `x`, `y` are read in the frame round the layers, as their own are, and
/// one left out is the layers' own centre there.
/// flip: `repeat` reading `x`, `y` on the page → fails at "in the frame".
#[test]
fn a_rings_centre_is_read_in_the_frame_round_it() {
    let (mut doc, mut ids, page) = blank();
    let at = |x: f64, y: f64| serde_json::to_value(Affine::translate((x, y))).unwrap();
    let frame = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "transform": at(1000.0, 500.0), "name": "Dial",
            "kind": { "Artboard": { "size": { "width": 400, "height": 400 } } } }),
    )[0];
    let dot = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": frame.to_wire(), "kind": rect(10.0, 10.0), "transform": at(195.0, 95.0) }),
    )[0];
    let ring = |args: serde_json::Value| {
        let (mut doc, mut ids) = (doc.clone(), IdSource::new(0x52));
        let g = run(&mut doc, &mut ids, "repeat", args)[0];
        Resolved::rebuild(&doc).world_bounds(g).unwrap().center()
    };
    let asked = ring(json!({ "nodes": [dot.to_wire()], "count": 4, "x": 200, "y": 200 }));
    assert!(
        (asked.x - 1200.0).abs() < 1e-6 && (asked.y - 700.0).abs() < 1e-6,
        "in the frame: {asked:?}"
    );
    let down = ring(json!({ "nodes": [dot.to_wire()], "count": 4, "y": 200 }));
    assert!(
        (down - asked).hypot() < 1e-6,
        "across from the layer: {down:?}"
    );
}

/// A linked `repeat` makes its rectangle a component inside a group named for it,
/// its copies instances of that main; a main is refused, its copies being linked
/// already.
///
/// flip: `repeat::linked` repeating the layer rather than the main it made →
/// fails at "one main among": the wrapper made the main is left out of the ring.
#[test]
fn a_linked_repeat_makes_instances() {
    let (mut doc, mut ids, page) = blank();
    let at = serde_json::to_value(Affine::translate((100.0, 0.0))).unwrap();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "name": "Tick", "transform": at }),
    )[0];
    let ring = run(
        &mut doc,
        &mut ids,
        "repeat",
        json!({ "nodes": [r.to_wire()], "count": 3, "x": 0, "y": 0, "linked": true }),
    )[0];
    let kids = doc.get(ring).unwrap().children().to_vec();
    assert_eq!(kids.len(), 3);
    let mains: Vec<NodeId> = kids
        .iter()
        .copied()
        .filter(|k| doc.get(*k).unwrap().component())
        .collect();
    let [main] = mains[..] else {
        panic!("one main among {kids:?}");
    };
    assert_eq!(doc.get(main).unwrap().name(), "Tick");
    assert!(
        kids.iter()
            .filter(|k| **k != main)
            .all(|k| mastik_core::component::main_of(&doc, *k) == Some(main)),
        "the copies are instances"
    );

    let res = Resolved::rebuild(&doc);
    let again = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "repeat",
        &json!({ "nodes": [main.to_wire()], "count": 2, "linked": true }),
    );
    assert!(
        matches!(
            again,
            Err(VerbError::Invalid {
                param: "linked",
                ..
            })
        ),
        "{again:?}"
    );

    let loose: Vec<String> = (0..2)
        .map(|_| {
            run(
                &mut doc,
                &mut ids,
                "create_node",
                json!({ "parent": page.to_wire(), "kind": rect(5.0, 5.0) }),
            )[0]
            .to_wire()
        })
        .collect();
    let inside = doc.get(main).unwrap().children()[0];
    for (nodes, says) in [
        (json!(loose), "one layer at a time"),
        (json!([inside.to_wire()]), "inside"),
    ] {
        match answer(
            &doc,
            &mut ids,
            "repeat",
            json!({ "nodes": nodes, "count": 2, "linked": true }),
        ) {
            Err(VerbError::Invalid {
                param: "linked",
                why,
                ..
            }) => assert!(why.contains(says), "{why}"),
            other => panic!("{says}: {other:?}"),
        }
    }
}

/// `repeat` takes a `line` or a `grid` in place of a ring's `count`: a line of
/// three across 5 apart box to box, a 2 × 2 grid named for its size; both at
/// once is refused.
#[test]
fn a_repeat_steps_a_line_or_tiles_a_grid() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "name": "Tile" }),
    )[0];
    let line = run(
        &mut doc,
        &mut ids,
        "repeat",
        json!({ "nodes": [r.to_wire()], "line": { "count": 3, "gap": 5 } }),
    )[0];
    assert_eq!(doc.get(line).unwrap().name(), "Tile × 3");
    let res = Resolved::rebuild(&doc);
    assert_eq!(res.world_bounds(line).unwrap().width(), 40.0);

    let grid = run(
        &mut doc,
        &mut ids,
        "repeat",
        json!({ "nodes": [r.to_wire()], "grid": { "cols": 2, "rows": 2, "gap": [4, 6] } }),
    )[0];
    assert_eq!(doc.get(grid).unwrap().name(), "Tile 2 × 2");
    let res = Resolved::rebuild(&doc);
    let b = res.world_bounds(grid).unwrap();
    assert_eq!((b.width(), b.height()), (24.0, 26.0));

    let both = answer(
        &doc,
        &mut ids,
        "repeat",
        json!({ "nodes": [r.to_wire()], "count": 3, "grid": { "cols": 2, "rows": 2 } }),
    );
    assert!(
        matches!(both, Err(VerbError::Invalid { param: "count", .. })),
        "{both:?}"
    );
}

/// `set_size` sizes any kind: a rectangle's size, a group by its box (its child
/// scaled with it).
///
/// flip: `edit::resize_to` writing `GeometryPatch::Size` for every kind → fails at
/// the group's commit, which refuses a size on a group.
#[test]
fn set_size_sizes_any_kind() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_size",
        json!({ "node": r.to_wire(), "width": 40, "height": 20 }),
    );
    let res = Resolved::rebuild(&doc);
    assert_eq!(res.world_bounds(r).unwrap().size(), Size::new(40.0, 20.0));
    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [r.to_wire()] }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_size",
        json!({ "node": g.to_wire(), "width": 80, "height": 20 }),
    );
    let res = Resolved::rebuild(&doc);
    assert_eq!(res.world_bounds(r).unwrap().size(), Size::new(80.0, 20.0));
}

/// `pixel_fit` puts a rectangle's box on whole units, through the group it is in,
/// and leaves a layer that is already there as it is.
///
/// flip: `pixel_fit::fit_layer` not descending into a group → fails at "the box
/// lands on whole units".
#[test]
fn pixel_fit_puts_a_box_on_whole_units() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let at = serde_json::to_value(Affine::translate((10.3, 4.6))).unwrap();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(20.4, 9.7), "transform": at }),
    )[0];
    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [r.to_wire()] }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "pixel_fit",
        json!({ "nodes": [g.to_wire()] }),
    );
    let res = Resolved::rebuild(&doc);
    let b = res.world_bounds(r).unwrap();
    assert_eq!(
        (b.x0, b.y0, b.x1, b.y1),
        (10.0, 5.0, 31.0, 14.0),
        "the box lands on whole units"
    );
    let again = Resolved::rebuild(&doc);
    let Done { tx, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &again,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "pixel_fit",
        &json!({ "nodes": [g.to_wire()] }),
    )
    .unwrap();
    assert!(tx.0.is_empty(), "already on the grid: {tx:?}");
}

/// `set_blend` takes the modes as the snapshot labels them and writes as the panel
/// does: the outermost layers only, and Pass through as Normal on a layer that is
/// not a frame or group, in a tree's layers too.
///
/// flip: `set_blend` writing a `SetBlend` per node given → fails at "the child is left
/// to its group".
#[test]
fn set_blend_writes_the_outermost_layers_by_label() {
    let labels: Vec<&str> = mastik_core::BlendMode::ALL
        .iter()
        .map(|m| m.label())
        .collect();
    assert_eq!(verbs::BLENDS, labels, "the choice is the snapshot's labels");

    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let b = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let group = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [a.to_wire()] }),
    )[0];
    let wire = [group.to_wire(), a.to_wire()];
    run(
        &mut doc,
        &mut ids,
        "set_blend",
        json!({ "nodes": wire, "blend": "Color burn" }),
    );
    assert_eq!(
        doc.get(group).unwrap().blend(),
        mastik_core::BlendMode::ColorBurn
    );
    assert_eq!(
        doc.get(a).unwrap().blend(),
        mastik_core::BlendMode::Normal,
        "the child is left to its group"
    );

    run(
        &mut doc,
        &mut ids,
        "set_blend",
        json!({ "nodes": [group.to_wire(), b.to_wire()], "blend": "Pass through" }),
    );
    assert_eq!(
        doc.get(group).unwrap().blend(),
        mastik_core::BlendMode::PassThrough
    );
    assert_eq!(doc.get(b).unwrap().blend(), mastik_core::BlendMode::Normal);

    let leaf = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": p, "tree": { "kind": rect(1.0, 1.0), "blend": "Pass through" } }),
    )[0];
    assert_eq!(
        doc.get(leaf).unwrap().blend(),
        mastik_core::BlendMode::Normal
    );
}

/// The page verbs: a page added where asked, duplicated with its layers below it as
/// `… copy`, moved, marked a draft, and deleted with its layers in an edit that
/// undoes; the last page is never deleted.
///
/// flip: `page::duplicate` placing the copy at the original's own index → fails at
/// "the copy sits below its page".
#[test]
fn pages_are_added_copied_moved_and_deleted() {
    let (mut doc, mut ids, first) = blank();
    let landing = run(&mut doc, &mut ids, "add_page", json!({ "name": "Landing" }))[0];
    let p = landing.to_wire();
    run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    );
    let copy = run(&mut doc, &mut ids, "duplicate_page", json!({ "page": p }))[0];
    let order = |doc: &Document| doc.page_ids().collect::<Vec<_>>();
    assert_eq!(
        order(&doc),
        [first, landing, copy],
        "the copy sits below its page"
    );
    assert_eq!(doc.get(copy).unwrap().name(), "Landing copy");
    assert_eq!(doc.get(copy).unwrap().children().len(), 1);

    run(
        &mut doc,
        &mut ids,
        "move_page",
        json!({ "page": copy.to_wire(), "index": 0 }),
    );
    assert_eq!(order(&doc), [copy, first, landing]);
    run(
        &mut doc,
        &mut ids,
        "set_page_draft",
        json!({ "page": p, "draft": true }),
    );
    assert!(doc.page(landing).unwrap().draft);

    let res = Resolved::rebuild(&doc);
    let Done { tx, .. } = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "delete_page",
        &json!({ "page": p }),
    )
    .unwrap();
    let undo = doc.apply(&tx).expect("the delete commits").inverse;
    assert_eq!(order(&doc), [copy, first]);
    doc.apply(&undo).expect("the undo applies");
    assert_eq!(doc.get(landing).unwrap().children().len(), 1);

    run(&mut doc, &mut ids, "delete_page", json!({ "page": p }));
    run(
        &mut doc,
        &mut ids,
        "delete_page",
        json!({ "page": copy.to_wire() }),
    );
    let res = Resolved::rebuild(&doc);
    let last = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "delete_page",
        &json!({ "page": first.to_wire() }),
    );
    assert!(matches!(last, Err(VerbError::Nothing(_))), "{last:?}");
}

/// The component verbs: a rectangle wrapped and made a main, an instance placed
/// with its box's corner on a point that follows its main's edit, swapped to another main, and
/// detached; a frame already a main is refused.
///
/// flip: the test's commit without `propagate::owed` → fails at "the instance
/// follows its main".
#[test]
fn components_are_made_placed_swapped_and_detached() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let (card, inner) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let (other, _) = main_component(&mut doc, &mut ids, page, "Other", 100.0);

    let loose = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(5.0, 5.0) }),
    )[0];
    let wrapped = run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [loose.to_wire()] }),
    )[0];
    assert_ne!(wrapped, loose, "a rectangle is wrapped in a frame first");
    assert!(doc.get(wrapped).unwrap().component());

    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": p, "x": 500, "y": 300 }),
    )[0];
    let res = Resolved::rebuild(&doc);
    assert_eq!(
        res.world_bounds(inst).unwrap().origin(),
        mastik_core::kurbo::Point::new(500.0, 300.0)
    );
    assert_eq!(mastik_core::component::main_of(&doc, inst), Some(card));

    let red = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [inner.to_wire()], "fills": red }),
    );
    let copy = doc.get(inst).unwrap().children()[0];
    assert_eq!(
        doc.get(copy).unwrap().paint().fills.len(),
        1,
        "the instance follows its main"
    );

    run(
        &mut doc,
        &mut ids,
        "swap_instance",
        json!({ "node": inst.to_wire(), "main": other.to_wire() }),
    );
    assert_eq!(mastik_core::component::main_of(&doc, inst), Some(other));

    run(
        &mut doc,
        &mut ids,
        "detach_instance",
        json!({ "nodes": [inst.to_wire()] }),
    );
    assert_eq!(mastik_core::component::main_of(&doc, inst), None);
    // flip: `component::detach` without its `SetDetachedFrom` → fails here.
    assert_eq!(
        doc.get(inst).unwrap().detached_from(),
        Some(other),
        "the detached layer records the main it showed, its swap"
    );
    let bytes = mastik_core::io::save(&doc).unwrap();
    let back = mastik_core::io::load(&bytes).unwrap();
    assert_eq!(
        back.get(inst).unwrap().detached_from(),
        Some(other),
        "the record is saved"
    );
    let copy = run(
        &mut doc,
        &mut ids,
        "duplicate",
        json!({ "nodes": [inst.to_wire()] }),
    )[0];
    assert_eq!(
        doc.get(copy).unwrap().detached_from(),
        Some(other),
        "a copy of a detached layer was detached from the same main"
    );

    let res = Resolved::rebuild(&doc);
    let again = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "make_component",
        &json!({ "nodes": [card.to_wire()] }),
    );
    assert!(
        matches!(again, Err(VerbError::Nothing(why)) if why.contains("already")),
        "{again:?}"
    );
}

/// `create_instance` reads `x`/`y` as its box's left and top in its parent's space,
/// an edge not given left at the main's place, and `swap_instance` to the main an
/// instance shows already answers an empty edit.
///
/// flip: `create_instance` taking `x`/`y` as world coordinates → fails at "its
/// box's corner in the frame's space"; `cornered_at` moving an edge not given to
/// 0 → fails at "an edge not given".
#[test]
fn an_instance_is_placed_in_its_parents_space_and_swapped_to_its_own_main() {
    let (mut doc, mut ids, page) = blank();
    let (card, _) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let holder = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(400.0, 400.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_transform",
        json!({ "node": holder.to_wire(), "transform": Affine::translate((200.0, 100.0)) }),
    );
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": holder.to_wire(), "x": 50, "y": 20 }),
    )[0];
    let res = Resolved::rebuild(&doc);
    assert_eq!(
        res.world_bounds(inst).unwrap().origin(),
        mastik_core::kurbo::Point::new(250.0, 120.0),
        "its box's corner in the frame's space"
    );
    run(
        &mut doc,
        &mut ids,
        "set_transform",
        json!({ "node": card.to_wire(), "transform": Affine::translate((0.0, 30.0)) }),
    );
    let only_x = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": holder.to_wire(), "x": 50 }),
    )[0];
    let res = Resolved::rebuild(&doc);
    assert_eq!(res.world_bounds(card).unwrap().y0, 30.0);
    assert_eq!(
        res.world_bounds(only_x).unwrap().origin(),
        mastik_core::kurbo::Point::new(250.0, 130.0),
        "an edge not given stays at the main's own place, in the frame"
    );
    let same = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "swap_instance",
        &json!({ "node": inst.to_wire(), "main": card.to_wire() }),
    )
    .unwrap_or_else(|e| panic!("the main it shows: {e}"));
    assert!(same.tx.0.is_empty());
}

/// A script commits each step with what the components owe it, so an instance
/// follows an edit its main took in a later step.
///
/// flip: `run_script` committing without `propagate::owed` → fails at "the
/// instance follows its main".
#[test]
fn a_script_keeps_instances_in_step_with_their_mains() {
    let (mut doc, mut ids, page) = blank();
    let red = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": frame(50.0, 50.0) }, "as": "f" },
        { "verb": "create_node", "args": { "parent": "@f", "kind": rect(10.0, 10.0) }, "as": "r" },
        { "verb": "make_component", "args": { "nodes": ["@f"] } },
        { "verb": "create_instance", "args": { "main": "@f", "parent": "@page" }, "as": "i" },
        { "verb": "set_fills", "args": { "nodes": ["@r"], "fills": red } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let inst = NodeId::from_wire(&made[3][0]).unwrap();
    let copy = doc.get(inst).unwrap().children()[0];
    assert_eq!(
        doc.get(copy).unwrap().paint().fills.len(),
        1,
        "the instance follows its main"
    );
    assert!(doc.get(page).is_some());
}

/// The variable and mode verbs, run as a script whose labels carry their ids: a
/// colour variable added and renamed, a mode added and named, its value set there,
/// a frame made to show it, then the mode and the variable removed. A taken name
/// and a value of another kind are refused.
///
/// flip: `variable::set_cell_ops` taking a value of any kind → fails at "a number
/// is refused".
#[test]
fn variables_and_modes_are_added_set_and_removed() {
    let (mut doc, mut ids, page) = blank();
    let blue = serde_json::to_value(mastik_core::Cell::Color(Color::from_rgb8(0, 0, 255))).unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "color", "name": "brand/primary" }, "as": "v" },
        { "verb": "add_mode", "args": { "name": "Dark" }, "as": "dark" },
        { "verb": "set_variable_value", "args": { "variable": "@v", "mode": "@dark", "value": blue } },
        { "verb": "rename_variable", "args": { "variable": "@v", "name": "brand/accent" } },
        { "verb": "rename_mode", "args": { "mode": "@dark", "name": "Night" } },
        { "verb": "create_node", "args": { "parent": "@page", "kind": frame(10.0, 10.0) }, "as": "f" },
        { "verb": "set_frame_mode", "args": { "node": "@f", "mode": "@dark" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let table = doc.variables();
    let var: mastik_core::VarId = serde_json::from_value(json!(made[0][0])).unwrap();
    let dark: mastik_core::ModeId = serde_json::from_value(json!(made[1][0])).unwrap();
    let v = table.get(var).unwrap();
    assert_eq!(v.name, "brand/accent");
    assert_eq!(
        v.cells.get(&dark),
        Some(&mastik_core::Cell::Color(Color::from_rgb8(0, 0, 255)))
    );
    assert_eq!(table.mode(dark).unwrap().name, "Night");
    let f = NodeId::from_wire(&made[5][0]).unwrap();
    assert_eq!(doc.get(f).unwrap().modes(), [dark]);

    let refused = |doc: &mut Document, ids: &mut IdSource, step: Value| {
        verbs::run_script(doc, ids, Lent::default(), &json!([step]))
            .expect_err("refused")
            .why
    };
    let taken = refused(
        &mut doc,
        &mut ids,
        json!({ "verb": "add_variable", "args": { "kind": "color", "name": "brand/accent" } }),
    );
    assert!(taken.contains("already exists"), "{taken}");
    let number = serde_json::to_value(mastik_core::Cell::Number(3.0)).unwrap();
    let wrong = refused(
        &mut doc,
        &mut ids,
        json!({ "verb": "set_variable_value", "args": { "variable": made[0][0], "mode": made[1][0], "value": number } }),
    );
    assert!(
        wrong.contains("another kind"),
        "a number is refused: {wrong}"
    );

    let tidy = json!([
        { "verb": "remove_mode", "args": { "mode": made[1][0] } },
        { "verb": "remove_variable", "args": { "variable": made[0][0] } },
    ]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &tidy).unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.variables().get(var).is_none());
    assert!(doc.variables().mode(dark).is_none());
    assert!(
        doc.get(f).unwrap().modes().is_empty(),
        "the frame inherits again"
    );
    assert!(doc.get(page).is_some());
}

/// `set_variable_value` without a `mode` sets the only mode of the variable's
/// collection, and is refused once the collection has two.
///
/// flip: `set_variable_value` taking the first mode whatever the count → fails at
/// "two modes need a name".
#[test]
fn a_variable_value_takes_the_only_mode_unnamed() {
    let (mut doc, mut ids, _) = blank();
    let blue = serde_json::to_value(mastik_core::Cell::Color(Color::from_rgb8(0, 0, 255))).unwrap();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "color", "name": "brand" }, "as": "v" },
            { "verb": "set_variable_value", "args": { "variable": "@v", "value": blue } },
        ]),
    );
    let var: mastik_core::VarId = serde_json::from_value(json!(made[0][0])).unwrap();
    let table = doc.variables();
    let modes = &table.collection_of(var).unwrap().modes;
    assert_eq!(modes.len(), 1, "the fixture has one mode");
    assert_eq!(
        table.get(var).unwrap().cells.get(&modes[0].id),
        Some(&mastik_core::Cell::Color(Color::from_rgb8(0, 0, 255)))
    );
    script(
        &mut doc,
        &mut ids,
        json!([{ "verb": "add_mode", "args": {} }]),
    );
    let two = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent::default(),
        &json!([{ "verb": "set_variable_value", "args": { "variable": made[0][0], "value": blue } }]),
    )
    .expect_err("two modes need a name")
    .why;
    assert!(two.contains("more than one mode"), "{two}");
}

/// `generate_scale` from `blue/500` makes `blue/50` to `blue/950` beside it from
/// its default mode's value, the same ramp in every mode, and the source's own
/// name is left as it is rather than refused. A run again updates the other
/// ten and never the source; an anchor off the source's own step, or the
/// source not kept exact there, is refused, since the ramp would put another
/// colour where the source stays; a name held by a number is refused, and so
/// is a step that is none.
///
/// flip: `variable::scale_names` answering no holder → fails at the first
/// script, on "blue/500 already exists"; `scale_ops` updating its source →
/// fails at "the source kept"; `generate_scale` without its `scale_pinned`
/// check → `exact: false` is not refused.
#[test]
fn a_scale_is_generated_from_a_variable_in_every_mode() {
    let (mut doc, mut ids, _) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "color", "name": "blue/500", "value": { "color": "#2f6bff" } }, "as": "v" },
            { "verb": "add_mode", "args": { "name": "Dark" }, "as": "dark" },
            { "verb": "set_variable_value", "args": { "variable": "@v", "mode": "@dark", "value": { "color": "#cc3366" } } },
            { "verb": "generate_scale", "args": { "variable": "@v", "anchor": 500 } },
        ]),
    );
    let dark: mastik_core::ModeId = serde_json::from_value(json!(made[1][0])).unwrap();
    let table = doc.variables();
    let scale: Vec<_> = mastik_core::oklch::SCALE_STEPS
        .iter()
        .map(|s| {
            table
                .by_name(&format!("blue/{s}"))
                .unwrap_or_else(|| panic!("blue/{s} is made"))
        })
        .collect();
    assert_eq!(table.iter().count(), 11, "the source is one of the eleven");
    let colour = |c: &mastik_core::Cell| match c {
        mastik_core::Cell::Color(c) => *c,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        colour(&scale[5].cells[&dark]),
        Color::from_rgb8(0xcc, 0x33, 0x66),
        "the source keeps its own value in every mode"
    );
    let first = *scale[4].cells.keys().find(|m| **m != dark).unwrap();
    assert_eq!(
        scale[4].cells[&dark], scale[4].cells[&first],
        "every mode takes the default mode's ramp"
    );
    let l = |v: &mastik_core::Variable| mastik_core::oklch::Oklch::of(colour(&v.cells[&first])).l;
    assert_eq!(
        colour(&scale[5].cells[&first]),
        Color::from_rgb8(0x2f, 0x6b, 0xff),
        "exact keeps the source on its step"
    );
    for w in scale.windows(2) {
        assert!(l(w[0]) > l(w[1]));
    }

    for (key, value) in [("exact", json!(false)), ("anchor", json!(300))] {
        let off = refused_step(
            &mut doc,
            &mut ids,
            json!({ "verb": "generate_scale", "args": { "variable": made[0][0], key: value } }),
        );
        assert!(
            off.contains("blue/500 is this scale's 500"),
            "{key} off the source's own step: {off}"
        );
    }
    script(
        &mut doc,
        &mut ids,
        json!([{ "verb": "generate_scale", "args": { "variable": made[0][0], "exact": true } }]),
    );
    assert_eq!(doc.variables().iter().count(), 11, "updated, none added");
    let source = doc.variables().by_name("blue/500").unwrap();
    assert_eq!(
        colour(&source.cells[&first]),
        Color::from_rgb8(0x2f, 0x6b, 0xff),
        "the source kept"
    );
    let bad_step = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "generate_scale", "args": { "variable": made[0][0], "anchor": 450 } }),
    );
    assert!(bad_step.contains("950"), "{bad_step}");
    script(
        &mut doc,
        &mut ids,
        json!([{ "verb": "add_variable", "args": { "kind": "number", "name": "red/50" } }]),
    );
    let number = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "generate_scale", "args": { "variable": made[0][0], "name": "red" } }),
    );
    assert!(
        number.contains("red/50 is not a colour variable"),
        "{number}"
    );
}

/// `generate_scale` from `amber/500`, lighter than a 500 by its lightness, keeps
/// it at 500 by its name and leaves it as it is, and says which variables it
/// updated by name.
///
/// flip: the verb's default anchor by lightness alone → fails at "anchored by
/// its name".
#[test]
fn a_scale_anchors_on_its_sources_named_step() {
    let (mut doc, mut ids, _) = blank();
    let amber = Color::from_rgb8(0xf5, 0x9e, 0x0b);
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "color", "name": "amber/500", "value": { "color": "#f59e0b" } }, "as": "v" },
            { "verb": "add_variable", "args": { "kind": "color", "name": "amber/300", "value": { "color": "#000000" } } },
        ]),
    );
    assert_ne!(
        mastik_core::oklch::nearest_step(amber),
        5,
        "the fixture: by lightness it is no 500"
    );
    let res = Resolved::rebuild(&doc);
    let done = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "generate_scale",
        &json!({ "variable": made[0][0] }),
    )
    .unwrap();
    let said = done.said.clone().unwrap_or_default();
    assert!(
        said.contains("updated amber/300"),
        "names what it updated: {said}"
    );
    doc.apply(&done.tx).unwrap();
    let table = doc.variables();
    let value = |name: &str| match table.by_name(name).unwrap().cells.values().next() {
        Some(mastik_core::Cell::Color(c)) => *c,
        other => panic!("{other:?}"),
    };
    assert_eq!(value("amber/500"), amber, "the source kept");
    assert_ne!(value("amber/300"), amber, "anchored by its name");
    let l = |n: &str| mastik_core::oklch::Oklch::of(value(n)).l;
    assert!(l("amber/300") > l("amber/500") && l("amber/500") > l("amber/700"));
}

/// `generate_scale` with `steps` makes only the kept steps, refuses an anchor
/// the scale does not keep, and a count out of range.
///
/// flip: the verb ignoring `steps` → fails at "three made".
#[test]
fn a_scale_of_fewer_steps_makes_only_those() {
    let (mut doc, mut ids, _) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "color", "name": "brand", "value": { "color": "#2f6bff" } }, "as": "v" },
            { "verb": "generate_scale", "args": { "variable": "@v", "steps": 3 } },
        ]),
    );
    let mut names: Vec<String> = doc.variables().iter().map(|v| v.name.clone()).collect();
    names.sort();
    assert_eq!(
        names,
        ["brand", "brand/100", "brand/500", "brand/900"],
        "three made"
    );
    let off = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "generate_scale", "args": { "variable": made[0][0], "steps": 3, "anchor": 300 } }),
    );
    assert!(off.contains("100, 500, 900"), "{off}");
    let many = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "generate_scale", "args": { "variable": made[0][0], "steps": 12 } }),
    );
    assert!(many.contains("3 to 11"), "{many}");
}

/// `script` run on `doc`, panicking on a refusal; answers what each step made.
fn script(doc: &mut Document, ids: &mut IdSource, steps: Value) -> Vec<Vec<String>> {
    verbs::run_script(doc, ids, Lent::default(), &steps).unwrap_or_else(|e| panic!("{e}"))
}

/// Why the one step `step` is refused on `doc`.
fn refused_step(doc: &mut Document, ids: &mut IdSource, step: Value) -> String {
    verbs::run_script(doc, ids, Lent::default(), &json!([step]))
        .expect_err("refused")
        .why
}

/// Collections are added, renamed, copied with their variables and deleted; a
/// taken name and the last collection are refused.
///
/// flip: `duplicate_collection` answering no id → fails at "answers the copy".
/// `delete_collection` without its emptiness check is no flip: the core answers
/// no ops for the last collection, which the verb then says.
#[test]
fn collections_are_added_renamed_copied_and_deleted() {
    let (mut doc, mut ids, _) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_collection", "args": { "name": "Theme" }, "as": "c" },
            { "verb": "rename_collection", "args": { "collection": "@c", "name": "Brand" } },
            { "verb": "add_variable", "args": { "kind": "number", "name": "gap", "collection": "@c" } },
            { "verb": "duplicate_collection", "args": { "collection": "@c" } },
        ]),
    );
    let names = |doc: &Document| -> Vec<String> {
        doc.variables()
            .collections()
            .iter()
            .map(|c| c.name.clone())
            .collect()
    };
    let first = names(&doc)[0].clone();
    assert_eq!(names(&doc)[1..], ["Brand", "Brand copy"]);
    let copy = made[3].first().expect("answers the copy").clone();
    let copy: mastik_core::variable::CollectionId = serde_json::from_value(json!(copy)).unwrap();
    assert_eq!(
        doc.variables().of_collection(copy).count(),
        1,
        "the copy holds a copy of the variable"
    );
    let taken = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "add_collection", "args": { "name": first } }),
    );
    assert!(taken.contains("already exists"), "{taken}");
    let all: Vec<String> = doc
        .variables()
        .collections()
        .iter()
        .map(|c| c.id.0.to_wire())
        .collect();
    for c in &all[1..] {
        script(
            &mut doc,
            &mut ids,
            json!([{ "verb": "delete_collection", "args": { "collection": c } }]),
        );
    }
    assert_eq!(names(&doc), [first]);
    let last = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "delete_collection", "args": { "collection": all[0] } }),
    );
    assert!(last.contains("last collection"), "{last}");
}

/// A mode moves in its collection; picked by width, the modes take widths, a
/// mode's breakpoint is set, and a move is refused, since widths order them.
///
/// flip: `move_mode` skipping its by-width refusal → fails at the by-width move,
/// which the core answers with no ops rather than refusing; `set_breakpoint`
/// skipping its by-width check → fails at "not picked by width yet" the same way.
#[test]
fn modes_move_and_take_breakpoints_by_width() {
    let (mut doc, mut ids, _) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_collection", "args": { "name": "Screens" }, "as": "c" },
            { "verb": "add_mode", "args": { "name": "Tablet", "collection": "@c" }, "as": "t" },
            { "verb": "add_mode", "args": { "name": "Desktop", "collection": "@c" }, "as": "d" },
            { "verb": "move_mode", "args": { "mode": "@d", "index": 1 } },
        ]),
    );
    let c: mastik_core::variable::CollectionId = serde_json::from_value(json!(made[0][0])).unwrap();
    let modes = |doc: &Document| -> Vec<String> {
        doc.variables()
            .collection(c)
            .unwrap()
            .modes
            .iter()
            .map(|m| m.name.clone())
            .collect()
    };
    assert_eq!(modes(&doc)[1..], ["Desktop", "Tablet"]);
    let (tablet, desktop) = (made[1][0].clone(), made[2][0].clone());
    let index = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "move_mode", "args": { "mode": tablet, "index": 3 } }),
    );
    assert!(index.contains("3 modes"), "{index}");
    let early = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "set_breakpoint", "args": { "mode": desktop, "width": 900 } }),
    );
    assert!(
        early.contains("set_by_width"),
        "not picked by width yet: {early}"
    );
    script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "set_by_width", "args": { "collection": made[0][0], "on": true } },
            { "verb": "set_breakpoint", "args": { "mode": desktop, "width": 900 } },
        ]),
    );
    let col = doc.variables().collection(c).unwrap();
    assert!(col.by_width());
    let d: mastik_core::ModeId = serde_json::from_value(json!(desktop)).unwrap();
    assert_eq!(col.breakpoints.as_ref().unwrap()[&d], 900.0);
    let first = col.modes[0].id.0.to_wire();
    let moved = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "move_mode", "args": { "mode": tablet, "index": 0 } }),
    );
    assert!(moved.contains("by width"), "refused by width: {moved}");
    let fixed = refused_step(
        &mut doc,
        &mut ids,
        json!({ "verb": "set_breakpoint", "args": { "mode": first, "width": 10 } }),
    );
    assert!(fixed.contains("width"), "{fixed}");
}

/// A main picks a collection's mode by its own width and stops; a plain frame
/// and a rectangle are refused, as the mode rows offer *By width* on a main only.
///
/// flip: `set_width_query` passing `true` to `query_ops` always → fails at
/// "stops"; without its main check → fails at "a plain frame is refused".
#[test]
fn set_width_query_lets_a_main_pick_by_its_width() {
    let (mut doc, mut ids, page) = blank();
    let (f, _) = main_component(&mut doc, &mut ids, page, "Card", 300.0);
    let plain = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(300.0, 200.0) }),
    )[0];
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let args = json!({ "node": f.to_wire(), "on": true });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_width_query", args),
        "collection",
        "no modes are nothing to pick between"
    );
    run(&mut doc, &mut ids, "add_mode", json!({ "name": "Narrow" }));
    run(&mut doc, &mut ids, "add_mode", json!({ "name": "Wide" }));
    assert_eq!(doc.variables().first_collection().modes.len(), 2);
    run(
        &mut doc,
        &mut ids,
        "set_width_query",
        json!({ "node": f.to_wire(), "on": true }),
    );
    assert_eq!(doc.get(f).unwrap().queries().len(), 1);
    run(
        &mut doc,
        &mut ids,
        "set_width_query",
        json!({ "node": f.to_wire(), "on": false }),
    );
    assert!(doc.get(f).unwrap().queries().is_empty(), "stops");
    let args = json!({ "node": plain.to_wire(), "on": true });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_width_query", args),
        "node",
        "a plain frame is refused"
    );
    let args = json!({ "node": r.to_wire(), "on": true });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_width_query", args),
        "node"
    );
}

/// A variable's scope narrows to fields of its kind, detaching a user it leaves
/// and saying so, and widens again; a field of another kind is refused.
///
/// flip: `set_scope` ignoring `scope` (always every field) → fails at the scope.
#[test]
fn set_scope_narrows_a_variable_and_detaches_its_users() {
    let (mut doc, mut ids, _) = blank();
    let eight = serde_json::to_value(mastik_core::Cell::Number(8.0)).unwrap();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "number", "name": "r", "value": eight }, "as": "n" },
            { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "x" },
            { "verb": "bind_variable", "args": { "nodes": ["@x"], "field": "radius", "variable": "@n" } },
        ]),
    );
    let var: mastik_core::VarId = serde_json::from_value(json!(made[0][0])).unwrap();
    let set = answer(
        &doc,
        &mut ids,
        "set_scope",
        json!({ "variable": made[0][0], "scope": ["spacing"] }),
    )
    .unwrap();
    assert_eq!(set.said.as_deref(), Some("1 layer was detached"));
    run(
        &mut doc,
        &mut ids,
        "set_scope",
        json!({ "variable": made[0][0], "scope": ["spacing"] }),
    );
    let scope = |doc: &Document| doc.variables().get(var).unwrap().scope;
    assert_eq!(
        scope(&doc),
        Some(mastik_core::variable::Scope::of([
            mastik_core::variable::Field::Spacing
        ]))
    );
    let x = NodeId::from_wire(&made[1][0]).unwrap();
    assert!(
        doc.get(x)
            .unwrap()
            .corner_vars()
            .iter()
            .all(Option::is_none)
    );
    let args = json!({ "variable": made[0][0], "scope": ["fill"] });
    assert_eq!(refused_param(&doc, &mut ids, "set_scope", args), "scope");
    run(
        &mut doc,
        &mut ids,
        "set_scope",
        json!({ "variable": made[0][0] }),
    );
    assert_eq!(scope(&doc), None);
}

/// A boolean's scope is refused at the verb, as the panel disables it, not by
/// the commit's table check.
/// flip: `set_scope` without its boolean arm → the verb answers, `refused_param` panics.
#[test]
fn set_scope_refuses_a_boolean() {
    let (mut doc, mut ids, _) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_variable", "args": { "kind": "boolean", "name": "shown" }, "as": "b" },
        ]),
    );
    let args = json!({ "variable": made[0][0], "scope": ["visible"] });
    assert_eq!(refused_param(&doc, &mut ids, "set_scope", args), "scope");
}

/// A document holding a kit's number variable `kit/radius` in the kit's mode
/// `Light`; answers the variable and the mode.
fn kit_variable(
    doc: &mut Document,
    ids: &mut IdSource,
) -> (mastik_core::VarId, mastik_core::ModeId) {
    use mastik_core::variable::{KitMode, KitModes, VarKind, VarOrigin, Variable};
    const KIT: &str = "5eed0000000000000000000000000011";
    let (light, var) = (ids.mint_mode(), ids.mint_var());
    doc.apply(&Transaction(vec![
        Operation::SetKitModes {
            kit: KIT.into(),
            modes: Some(KitModes {
                name: None,
                modes: vec![KitMode {
                    id: light,
                    name: "Light".into(),
                    from: light,
                    collection: String::new(),
                }],
                map: Default::default(),
            }),
        },
        Operation::AddVariable {
            var: Variable {
                id: var,
                name: "kit/radius".into(),
                kind: VarKind::Number,
                cells: [(light, mastik_core::Cell::Number(3.0))].into(),
                scope: None,
                origin: Some(VarOrigin {
                    kit: KIT.into(),
                    var,
                    version: 1,
                }),
                forked: None,
                description: String::new(),
            },
        },
    ]))
    .unwrap();
    (var, light)
}

/// A kit's variable and mode are read-only to the verbs: renaming, rewriting or
/// removing the variable and renaming the mode are refused under the parameter
/// that names them, and a variable of the document's own may still alias it.
///
/// flip: `own_variable` not refusing a kit's variable → fails at "rename is
/// refused".
#[test]
fn a_kits_variable_is_read_only_to_the_verbs() {
    let (mut doc, mut ids, _) = blank();
    let (kit, light) = kit_variable(&mut doc, &mut ids);
    let res = Resolved::rebuild(&doc);
    let mut call = |name: &str, args: Value| {
        verbs::call(
            &mut Ctx {
                doc: &doc,
                res: &res,
                ids: &mut ids,
                images: None,
                contrast: None,
            },
            name,
            &args,
        )
    };
    let read_only = |r: Result<Done, VerbError>, param: &str| match r {
        Err(VerbError::Invalid { param: p, why, .. }) => p == param && why.contains("read-only"),
        _ => false,
    };
    let number = serde_json::to_value(mastik_core::Cell::Number(42.0)).unwrap();
    assert!(
        read_only(
            call(
                "rename_variable",
                json!({ "variable": kit.0.to_wire(), "name": "hacked" })
            ),
            "variable"
        ),
        "rename is refused"
    );
    assert!(
        read_only(
            call(
                "set_variable_value",
                json!({ "variable": kit.0.to_wire(), "mode": light.0.to_wire(), "value": number })
            ),
            "variable"
        ),
        "a new value is refused"
    );
    assert!(
        read_only(
            call("remove_variable", json!({ "variable": kit.0.to_wire() })),
            "variable"
        ),
        "removal is refused"
    );
    assert!(
        read_only(
            call(
                "rename_mode",
                json!({ "mode": light.0.to_wire(), "name": "Day" })
            ),
            "mode"
        ),
        "the kit's mode keeps its name"
    );

    let script = json!([
        { "verb": "add_variable", "args": { "kind": "number", "name": "radius" }, "as": "v" },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let first = doc.variables().default_mode().expect("a mode");
    let alias = serde_json::to_value(mastik_core::Cell::Alias(kit)).unwrap();
    let step = json!([{ "verb": "set_variable_value", "args": { "variable": made[0][0], "mode": first.0.to_wire(), "value": alias } }]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &step)
        .unwrap_or_else(|e| panic!("an alias of the kit's variable: {e}"));
    let v = doc.variables().get(kit).unwrap();
    assert_eq!(
        (v.name.as_str(), v.cells.get(&light)),
        ("kit/radius", Some(&mastik_core::Cell::Number(3.0))),
        "the kit's variable is as it was"
    );
}

/// A mode or collection id that names nothing is refused under its own
/// parameter, never answered as done.
///
/// flip: `rename_mode` reading its mode without `own_mode` → fails at "an
/// unknown mode".
#[test]
fn an_unknown_mode_or_collection_is_refused_by_name() {
    let (mut doc, mut ids, page) = blank();
    let nothing = ids.mint().to_wire();
    let frame_id = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(10.0, 10.0) }),
    )[0]
    .to_wire();
    let res = Resolved::rebuild(&doc);
    let mut refused_at = |name: &str, args: Value| match verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        name,
        &args,
    ) {
        Err(VerbError::Invalid { param, .. }) => param,
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(
        refused_at("rename_mode", json!({ "mode": nothing, "name": "X" })),
        "mode",
        "an unknown mode"
    );
    assert_eq!(
        refused_at(
            "set_frame_mode",
            json!({ "node": frame_id, "collection": nothing })
        ),
        "collection"
    );
    assert_eq!(
        refused_at(
            "add_variable",
            json!({ "kind": "color", "collection": nothing })
        ),
        "collection"
    );
    assert_eq!(
        refused_at("add_mode", json!({ "collection": nothing })),
        "collection"
    );
    assert!(doc.get(page).is_some());
}

/// `bind_variable` binds a fill's colour and the corners to variables, the layer
/// drawing their values, then detaches the corners to the radius they drew; a
/// corner past the fourth is refused.
///
/// flip: `bind_field_ops`' `Radius` arm detaching instead of binding → fails at
/// "the corners are bound".
#[test]
fn bind_variable_binds_and_detaches_fields() {
    let (mut doc, mut ids, _) = blank();
    let red = serde_json::to_value(mastik_core::Cell::Color(Color::from_rgb8(200, 0, 0))).unwrap();
    let eight = serde_json::to_value(mastik_core::Cell::Number(8.0)).unwrap();
    let fill = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(1, 1, 1)).into(),
        visible: true,
    }])
    .unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "color", "name": "red", "value": red }, "as": "c" },
        { "verb": "add_variable", "args": { "kind": "number", "name": "r", "value": eight }, "as": "n" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "x" },
        { "verb": "set_fills", "args": { "nodes": ["@x"], "fills": fill } },
        { "verb": "bind_variable", "args": { "nodes": ["@x"], "field": { "fill": 0 }, "variable": "@c" } },
        { "verb": "bind_variable", "args": { "nodes": ["@x"], "field": "radius", "variable": "@n" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let x = NodeId::from_wire(&made[2][0]).unwrap();
    let node = doc.get(x).unwrap();
    assert!(
        node.paint().fills[0].brush.var().is_some(),
        "the fill is bound"
    );
    assert!(
        node.corner_vars().iter().all(Option::is_some),
        "the corners are bound"
    );

    let detach =
        json!([{ "verb": "bind_variable", "args": { "nodes": [x.to_wire()], "field": "radius" } }]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &detach)
        .unwrap_or_else(|e| panic!("{e}"));
    let node = doc.get(x).unwrap();
    assert!(node.corner_vars().iter().all(Option::is_none));
    let NodeKind::Rect { corner_radii, .. } = node.kind() else {
        unreachable!()
    };
    assert_eq!(corner_radii.top_left, 8.0, "detached to what it drew");

    let past = json!([{ "verb": "bind_variable", "args": { "nodes": [x.to_wire()], "field": { "corner": 4 } } }]);
    let err =
        verbs::run_script(&mut doc, &mut ids, Lent::default(), &past).expect_err("no fifth corner");
    assert!(err.why.contains("no such place"), "{err}");
}

/// A corner is named as well as numbered: `bottom_right` is corner 2.
///
/// flip: `corner_index` listing the corners clockwise from bottom-left → fails at
/// "bottom-right is bound".
#[test]
fn bind_variable_names_a_corner() {
    let (mut doc, mut ids, _) = blank();
    let eight = serde_json::to_value(mastik_core::Cell::Number(8.0)).unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "number", "name": "r", "value": eight }, "as": "n" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "x" },
        { "verb": "bind_variable", "args": { "nodes": ["@x"], "field": { "corner": "bottom_right" }, "variable": "@n" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let x = NodeId::from_wire(&made[1][0]).unwrap();
    let node = doc.get(x).unwrap();
    let bound: Vec<bool> = node.corner_vars().iter().map(Option::is_some).collect();
    assert_eq!(bound, [false, false, true, false], "bottom-right is bound");
}

/// `bind_variable` binds a polygon's one radius whichever corner it is given, so
/// the shape draws the variable; a paint index no layer has and a layer that does
/// not exist are refused, not answered as done.
///
/// flip: `bind_field_ops` binding a polygon's `Corner(k)` slot alone → fails at
/// "the polygon draws the variable".
#[test]
fn bind_variable_binds_a_polygons_radius_and_refuses_what_is_not_there() {
    let (mut doc, mut ids, _) = blank();
    let twelve = serde_json::to_value(mastik_core::Cell::Number(12.0)).unwrap();
    let pentagon = serde_json::to_value(NodeKind::Polygon {
        size: Size::new(40.0, 40.0),
        sides: 5,
        corner_radius: 4.0,
        corner_smoothing: 0.0,
    })
    .unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "number", "name": "r", "value": twelve }, "as": "n" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": pentagon }, "as": "p" },
        { "verb": "bind_variable", "args": { "nodes": ["@p"], "field": { "corner": 2 }, "variable": "@n" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let p = NodeId::from_wire(&made[1][0]).unwrap();
    let res = Resolved::rebuild(&doc);
    let drawn = match res.used_kind(&doc, p) {
        Some(NodeKind::Polygon { corner_radius, .. }) => *corner_radius,
        other => panic!("{other:?}"),
    };
    assert_eq!(drawn, 12.0, "the polygon draws the variable");

    let refused = |doc: &mut Document, ids: &mut IdSource, args: Value| {
        verbs::run_script(
            doc,
            ids,
            Lent::default(),
            &json!([{ "verb": "bind_variable", "args": args }]),
        )
        .expect_err("refused")
        .why
    };
    let past = refused(
        &mut doc,
        &mut ids,
        json!({ "nodes": [p.to_wire()], "field": { "fill": 7 }, "variable": made[0][0] }),
    );
    assert!(past.contains("fill there"), "{past}");
    let nothing = ids.mint().to_wire();
    let gone = refused(
        &mut doc,
        &mut ids,
        json!({ "nodes": [nothing], "field": "visible" }),
    );
    assert!(!gone.is_empty());
}

/// The style verbs, as a script: a fill style added from a value and applied, its
/// value changed and its users following, renamed, detached from a layer that
/// keeps its look, one made from a layer, and removed. A taken name is refused.
///
/// flip: `style_value` keying a changed list from scratch → fails at "the fill
/// keeps its item id".
#[test]
fn styles_are_added_changed_applied_and_removed() {
    let (mut doc, mut ids, page) = blank();
    let fills = |r: u8| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(Color::from_rgb8(r, 0, 0)).into(),
            visible: true,
        }])
        .unwrap()
    };
    let colour =
        |doc: &Document, id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
            Some(Brush::Solid(c)) => c.to_rgba8().r,
            other => panic!("{other:?}"),
        };
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "a" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "b" },
        { "verb": "add_style", "args": { "value": { "fills": fills(100) }, "name": "Brand", "nodes": ["@a", "@b"] }, "as": "s" },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let (a, b) = (
        NodeId::from_wire(&made[0][0]).unwrap(),
        NodeId::from_wire(&made[1][0]).unwrap(),
    );
    let s = made[2][0].clone();
    assert_eq!((colour(&doc, a), colour(&doc, b)), (100, 100), "applied");
    let style: mastik_core::style::StyleId = serde_json::from_value(json!(s)).unwrap();
    let item = match &doc.styles().get(style).unwrap().value {
        mastik_core::style::StyleValue::Fills(f) => f[0].id,
        _ => unreachable!(),
    };

    let more = json!([
        { "verb": "set_style_value", "args": { "style": s, "value": { "fills": fills(200) } } },
        { "verb": "rename_style", "args": { "style": s, "name": "Accent" } },
        { "verb": "apply_style", "args": { "nodes": [b.to_wire()], "slot": "fills" } },
        { "verb": "add_style", "args": { "from": a.to_wire(), "slot": "fills", "name": "Copy" }, "as": "c" },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &more)
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        (colour(&doc, a), colour(&doc, b)),
        (200, 200),
        "users follow"
    );
    let st = doc.styles().get(style).unwrap();
    assert_eq!(st.name, "Accent");
    match &st.value {
        mastik_core::style::StyleValue::Fills(f) => {
            assert_eq!(f[0].id, item, "the fill keeps its item id")
        }
        _ => unreachable!(),
    }
    assert!(
        doc.get(b)
            .unwrap()
            .styles()
            .get(mastik_core::style::StyleSlot::Fills)
            .is_none(),
        "b detached"
    );
    assert!(!made[3].is_empty());

    let taken = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent::default(),
        &json!([{ "verb": "add_style", "args": { "value": { "fills": fills(1) }, "name": "Accent" } }]),
    )
    .expect_err("a taken name");
    assert!(taken.why.contains("already exists"), "{taken}");

    verbs::run_script(
        &mut doc,
        &mut ids,
        Lent::default(),
        &json!([{ "verb": "remove_style", "args": { "style": s } }]),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(doc.styles().get(style).is_none());
    assert_eq!(colour(&doc, a), 200, "a keeps the look it drew");
    assert!(doc.get(page).is_some());
}

/// A variable read only by a style no layer takes is in use, as a library file
/// defines styles before any layer takes them; the untaken style itself is
/// unused, and a variable only an alias reads is in use.
///
/// flip: `unused_variables` reading styles only through the layers that take
/// them → fails at "a style's read"; dropping its alias loop → fails at "an
/// alias's read".
#[test]
fn unused_variables_keep_a_style_and_an_alias_read() {
    let (mut doc, mut ids, _) = blank();
    let fill = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(0x33, 0x66, 0xcc)).into(),
        visible: true,
    }])
    .unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "color", "name": "Brand",
            "value": { "color": "#3366cc" } }, "as": "brand" },
        { "verb": "add_variable", "args": { "kind": "color", "name": "Base",
            "value": { "color": "#112233" } }, "as": "base" },
        { "verb": "add_variable", "args": { "kind": "color", "name": "Ink",
            "value": { "color": "#000000" } }, "as": "ink" },
        { "verb": "set_variable_value", "args": { "variable": "@ink",
            "value": { "alias": "@base" } } },
        { "verb": "add_variable", "args": { "kind": "number", "name": "Idle",
            "value": { "number": 3 } } },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "a" },
        { "verb": "set_fills", "args": { "nodes": ["@a"], "fills": fill } },
        { "verb": "bind_variable", "args": { "nodes": ["@a"], "field": { "Fill": 0 },
            "variable": "@brand" } },
        { "verb": "add_style", "args": { "from": "@a", "slot": "fills", "name": "Primary" }, "as": "s" },
        { "verb": "delete_node", "args": { "nodes": ["@a"] } },
    ]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let named = |name: &str| doc.variables().iter().find(|v| v.name == name).unwrap().id;
    let primary = doc.styles().iter().find(|s| s.name == "Primary").unwrap();
    assert!(
        primary.value.vars().contains(&named("Brand")),
        "the style reads Brand"
    );
    let unused = mastik_core::kit_tokens::unused_variables(&doc);
    assert!(
        !unused.contains(&named("Brand")),
        "a style's read: {unused:?}"
    );
    assert!(
        !unused.contains(&named("Base")),
        "an alias's read: {unused:?}"
    );
    assert!(unused.contains(&named("Ink")) && unused.contains(&named("Idle")));
    assert_eq!(mastik_core::style::unused(&doc), vec![primary.id]);
}

/// A fill style given a group styles the group's shapes, as the Fill card's
/// picker does, by `add_style` and by `apply_style`; detaching the group
/// detaches them.
///
/// flip: `style::targets` answering the ids as given → fails at the script's
/// `add_style` step, `op_set_fills` refusing the group.
#[test]
fn a_paint_style_given_a_group_styles_its_shapes() {
    let (mut doc, mut ids, _) = blank();
    let fills = |r: u8| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(Color::from_rgb8(r, 0, 0)).into(),
            visible: true,
        }])
        .unwrap()
    };
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "a" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "b" },
        { "verb": "group", "args": { "nodes": ["@a", "@b"] }, "as": "g" },
        { "verb": "add_style", "args": { "value": { "fills": fills(100) }, "nodes": ["@g"] }, "as": "s" },
        { "verb": "add_style", "args": { "value": { "fills": fills(50) } }, "as": "t" },
        { "verb": "apply_style", "args": { "nodes": ["@g"], "style": "@t" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let shapes = [made[0][0].clone(), made[1][0].clone()].map(|w| NodeId::from_wire(&w).unwrap());
    let t: mastik_core::style::StyleId = serde_json::from_value(json!(made[4][0])).unwrap();
    for s in shapes {
        let node = doc.get(s).unwrap();
        assert_eq!(
            node.styles().get(mastik_core::style::StyleSlot::Fills),
            Some(t),
            "each shape applies the last style"
        );
        assert_eq!(
            node.paint().fills[0].brush.literal(),
            Some(&Brush::Solid(Color::from_rgb8(50, 0, 0)))
        );
    }

    let detach =
        json!([{ "verb": "apply_style", "args": { "nodes": [made[2][0]], "slot": "fills" } }]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &detach)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(shapes.iter().all(|s| {
        doc.get(*s)
            .unwrap()
            .styles()
            .get(mastik_core::style::StyleSlot::Fills)
            .is_none()
    }));
}

/// A fill style given a layer that does not exist is refused by `apply_style`
/// and `add_style`, as an effects style is, rather than answered as done.
/// flip: `style_nodes` not checking each layer exists → fails at "a missing
/// layer is refused".
#[test]
fn a_paint_style_given_a_missing_layer_is_refused() {
    let (mut doc, mut ids, _) = blank();
    let fills = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(9, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "a" },
        { "verb": "add_style", "args": { "value": { "fills": fills.clone() } }, "as": "s" },
        { "verb": "delete_node", "args": { "nodes": ["@a"] } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let (gone, style) = (made[0][0].clone(), made[1][0].clone());
    assert!(
        doc.get(NodeId::from_wire(&gone).unwrap()).is_none(),
        "the fixture: a is gone"
    );
    let styles = doc.styles().iter().count();
    let steps = [
        json!({ "verb": "apply_style", "args": { "nodes": [gone.clone()], "style": style } }),
        json!({ "verb": "add_style", "args": { "value": { "fills": fills }, "nodes": [gone] } }),
    ];
    for step in steps {
        let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &json!([step]))
            .expect_err(&format!("{step}: a missing layer is refused"));
        assert!(err.why.contains("no such node"), "{err}");
    }
    assert_eq!(
        doc.styles().iter().count(),
        styles,
        "the refused add_style adds no style"
    );
}

/// `define_property` binds a main's text and rectangle to a text and a boolean
/// property, a named one and one named for its layer, and `set_instance_property`
/// sets each on an instance by name; a value of the wrong kind is refused.
///
/// flip: `rebind` not taking a layer off the kind's other properties → fails at
/// "the badge is hidden": `variant::settle` prunes the double binding, keeping the
/// first, so "bound once" holds either way and the new property loses its layer.
#[test]
fn properties_are_defined_and_set_on_instances() {
    let (mut doc, mut ids, page) = blank();
    let (card, rect_in) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let title = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": card.to_wire(), "text": "Title" }),
    )[0];
    let res = Resolved::rebuild(&doc);
    let call = |doc: &Document, ids: &mut IdSource, name: &str, args: Value| {
        verbs::call(
            &mut Ctx {
                doc,
                res: &res,
                ids,
                images: None,
                contrast: None,
            },
            name,
            &args,
        )
    };
    let defined = call(
        &doc,
        &mut ids,
        "define_property",
        json!({ "node": title.to_wire(), "kind": "text", "name": "Heading" }),
    )
    .unwrap();
    assert!(defined.made.is_some(), "a new property answers its id");
    let mut tx = defined.tx;
    mastik_core::propagate::owed(&doc, &mut tx, &mut ids);
    doc.apply(&tx).unwrap();
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": rect_in.to_wire(), "kind": "boolean" }),
    );
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": rect_in.to_wire(), "kind": "boolean", "name": "Badge" }),
    );
    let props = doc.get(card).unwrap().props().to_vec();
    let names: Vec<&str> = props.iter().map(|p| p.name.as_str()).collect();
    assert!(
        names.contains(&"Heading") && names.contains(&"Badge"),
        "{names:?}"
    );
    let binding = props.iter().filter(|p| p.bound.contains(&rect_in)).count();
    assert_eq!(binding, 1, "bound once");

    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": page.to_wire() }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_instance_property",
        json!({ "node": inst.to_wire(), "property": "Heading", "value": "Hello" }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_instance_property",
        json!({ "node": inst.to_wire(), "property": "Badge", "value": false }),
    );
    let kids = doc.get(inst).unwrap().children().to_vec();
    let text = kids.iter().find_map(|k| match doc.get(*k).unwrap().kind() {
        NodeKind::Text { content, .. } => Some(content.clone()),
        _ => None,
    });
    assert_eq!(text.as_deref(), Some("Hello"));
    assert!(
        kids.iter().any(|k| !doc.get(*k).unwrap().visible()),
        "the badge is hidden"
    );

    let res = Resolved::rebuild(&doc);
    let wrong = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "set_instance_property",
        &json!({ "node": inst.to_wire(), "property": "Badge", "value": "yes" }),
    );
    assert!(
        matches!(wrong, Err(VerbError::Invalid { param: "value", .. })),
        "{wrong:?}"
    );
}

/// A swap property: `define_property` makes one on a nested instance and binds a
/// second to it by `property`, refusing a swap on a plain layer and a name that
/// is empty, taken or a set's variant property; `set_instance_property` swaps the
/// slot, refusing an id that is no main and a main of another kind.
///
/// flip: `set_instance_property` not checking `swap::can_swap_to` → fails at "a
/// group main is refused".
#[test]
fn swap_properties_are_defined_bound_and_set() {
    let (mut doc, mut ids, page) = blank();
    let (icon_a, _) = main_component(&mut doc, &mut ids, page, "Icon A", 20.0);
    let (icon_b, _) = main_component(&mut doc, &mut ids, page, "Icon B", 20.0);
    let button = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(120.0, 40.0), "name": "Button" }),
    )[0];
    let slots: Vec<NodeId> = (0..2)
        .map(|_| {
            run(
                &mut doc,
                &mut ids,
                "create_instance",
                json!({ "main": icon_a.to_wire(), "parent": button.to_wire() }),
            )[0]
        })
        .collect();
    let label = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": button.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [button.to_wire()] }),
    );

    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "define_property",
            json!({ "node": label.to_wire(), "kind": "swap" })
        ),
        "kind",
        "a swap needs a nested instance"
    );
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": slots[0].to_wire(), "kind": "swap", "name": "Icon" }),
    );
    for name in ["", "Icon"] {
        assert_eq!(
            refused_param(
                &doc,
                &mut ids,
                "define_property",
                json!({ "node": label.to_wire(), "kind": "boolean", "name": name })
            ),
            "name",
            "{name:?} is refused"
        );
    }
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": slots[1].to_wire(), "kind": "swap", "property": "Icon" }),
    );
    let props = doc.get(button).unwrap().props().to_vec();
    assert_eq!(props.len(), 1, "bound to the one property");
    assert_eq!(props[0].bound.len(), 2);

    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": button.to_wire(), "parent": page.to_wire() }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_instance_property",
        json!({ "node": inst.to_wire(), "property": "Icon", "value": icon_b.to_wire() }),
    );
    let copies: Vec<NodeId> = doc.get(inst).unwrap().children()[..2].to_vec();
    assert!(
        copies
            .iter()
            .all(|c| mastik_core::component::main_of(&doc, *c) == Some(icon_b)),
        "both slots show Icon B"
    );

    let loose = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(5.0, 5.0) }),
    )[0];
    let grouped = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(5.0, 5.0) }),
    )[0];
    let group = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [grouped.to_wire()] }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [group.to_wire()] }),
    );
    assert!(doc.get(group).unwrap().component(), "fixture: a group main");
    let set = |value: Value| json!({ "node": inst.to_wire(), "property": "Icon", "value": value });
    for (value, why) in [
        (json!(loose.to_wire()), "a layer that is no main"),
        (json!("not an id"), "a word"),
        (json!(group.to_wire()), "a group main is refused"),
    ] {
        assert_eq!(
            refused_param(&doc, &mut ids, "set_instance_property", set(value)),
            "value",
            "{why}"
        );
    }

    let (small, small_rect) = main_component(&mut doc, &mut ids, page, "Size=Small", 60.0);
    let (large, _) = main_component(&mut doc, &mut ids, page, "Size=Large", 120.0);
    run(
        &mut doc,
        &mut ids,
        "combine_as_variants",
        json!({ "nodes": [small.to_wire(), large.to_wire()] }),
    );
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "define_property",
            json!({ "node": small_rect.to_wire(), "kind": "boolean", "name": "Size" })
        ),
        "name",
        "a set's variant property reserves its name"
    );
}

/// `reset_overrides` puts an instance's overridden fill back as its main has it,
/// and refuses layers in no instance.
///
/// flip: `reset_overrides` keeping the layers that sit in no instance and
/// resetting those → fails at "a loose layer is refused".
#[test]
fn reset_overrides_puts_an_instance_back() {
    let (mut doc, mut ids, page) = blank();
    let (card, _) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": page.to_wire() }),
    )[0];
    let copy = doc.get(inst).unwrap().children()[0];
    let red = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [copy.to_wire()], "fills": red }),
    );
    assert_eq!(
        doc.get(copy).unwrap().paint().fills.len(),
        1,
        "fixture: overridden"
    );
    run(
        &mut doc,
        &mut ids,
        "reset_overrides",
        json!({ "nodes": [inst.to_wire()] }),
    );
    assert!(
        doc.get(copy).unwrap().paint().fills.is_empty(),
        "the main has no fill"
    );

    let res = Resolved::rebuild(&doc);
    let loose = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: None,
        },
        "reset_overrides",
        &json!({ "nodes": [card.to_wire()] }),
    );
    assert!(
        matches!(loose, Err(VerbError::Nothing(_))),
        "a loose layer is refused: {loose:?}"
    );
}

/// `reset_overrides`' scope: `fields` puts an overridden fill back and leaves a
/// removed child gone, and `children` then restores it.
///
/// flip: `reset_overrides` reading every scope as `all` → fails at "fields
/// restore no child".
#[test]
fn reset_overrides_resets_only_its_scope() {
    let (mut doc, mut ids, page) = blank();
    let (card, _) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": card.to_wire(), "kind": rect(5.0, 5.0) }),
    );
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": page.to_wire() }),
    )[0];
    let copies = doc.get(inst).unwrap().children().to_vec();
    assert_eq!(copies.len(), 2, "fixture: two copies");
    let red = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [copies[0].to_wire()], "fills": red }),
    );
    run(
        &mut doc,
        &mut ids,
        "delete_node",
        json!({ "nodes": [copies[1].to_wire()] }),
    );
    let reset = |doc: &mut Document, ids: &mut IdSource, scope: &str| {
        run(
            doc,
            ids,
            "reset_overrides",
            json!({ "nodes": [inst.to_wire()], "scope": scope }),
        );
    };
    reset(&mut doc, &mut ids, "fields");
    assert!(doc.get(copies[0]).unwrap().paint().fills.is_empty());
    assert_eq!(
        doc.get(inst).unwrap().children().len(),
        1,
        "fields restore no child"
    );
    reset(&mut doc, &mut ids, "children");
    assert_eq!(doc.get(inst).unwrap().children().len(), 2);
}

/// `combine_as_variants` makes a set of two mains, and `switch_variant` shows the
/// other variant in an instance by its property's value.
#[test]
fn variants_are_combined_and_switched() {
    let (mut doc, mut ids, page) = blank();
    let (a, _) = main_component(&mut doc, &mut ids, page, "Size=Small", 60.0);
    let (b, _) = main_component(&mut doc, &mut ids, page, "Size=Large", 120.0);
    let set = run(
        &mut doc,
        &mut ids,
        "combine_as_variants",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    let vs = doc.get(set).unwrap().set().cloned().expect("a set");
    let prop = vs.props[0].clone();
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": set.to_wire(), "parent": page.to_wire() }),
    )[0];
    let shown = mastik_core::component::main_of(&doc, inst).unwrap();
    let want = if shown == a { b } else { a };
    let value = doc.get(want).unwrap().variant()[0].clone();
    run(
        &mut doc,
        &mut ids,
        "switch_variant",
        json!({ "node": inst.to_wire(), "property": prop.name, "value": value }),
    );
    assert_eq!(mastik_core::component::main_of(&doc, inst), Some(want));
}

/// A set combined from `Size=Small` and `Size=Large`: the set, then the two variants.
fn size_set(doc: &mut Document, ids: &mut IdSource, page: NodeId) -> (NodeId, NodeId, NodeId) {
    let (small, _) = main_component(doc, ids, page, "Size=Small", 60.0);
    let (large, _) = main_component(doc, ids, page, "Size=Large", 120.0);
    let set = run(
        doc,
        ids,
        "combine_as_variants",
        json!({ "nodes": [small.to_wire(), large.to_wire()] }),
    )[0];
    assert_eq!(
        variant_props(doc, set),
        [("Size".into(), vec!["Small".into(), "Large".into()])]
    );
    (set, small, large)
}

/// `set`'s variant properties, each its name and values.
fn variant_props(doc: &Document, set: NodeId) -> Vec<(String, Vec<String>)> {
    doc.get(set)
        .and_then(|s| s.set())
        .map(|s| {
            s.props
                .iter()
                .map(|p| (p.name.clone(), p.values.clone()))
                .collect()
        })
        .unwrap_or_default()
}

/// A set's variant properties are added, renamed and deleted, a variant naming its
/// set as the set does, and a taken name or the last property refused.
///
/// flip: `add_variant_property` passing its name as the value → fails at the set's
/// new property and its one value.
#[test]
fn variant_properties_are_added_renamed_and_deleted() {
    let (mut doc, mut ids, page) = blank();
    let (set, small, large) = size_set(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "add_variant_property",
        json!({ "node": small.to_wire(), "name": "State" }),
    );
    assert_eq!(
        variant_props(&doc, set)[1],
        ("State".into(), vec!["Default".into()])
    );
    for v in [small, large] {
        assert_eq!(
            doc.get(v).unwrap().variant()[1],
            "Default",
            "every variant takes the new property's value"
        );
    }
    run(
        &mut doc,
        &mut ids,
        "rename_variant_property",
        json!({ "node": set.to_wire(), "property": "Size", "name": "Scale" }),
    );
    assert_eq!(variant_props(&doc, set)[0].0, "Scale");
    for (name, param) in [("State", "name"), ("", "name")] {
        let args = json!({ "node": set.to_wire(), "property": "Scale", "name": name });
        assert_eq!(
            refused_param(&doc, &mut ids, "rename_variant_property", args),
            param
        );
    }
    let args = json!({ "node": set.to_wire(), "property": "Size", "name": "X" });
    assert_eq!(
        refused_param(&doc, &mut ids, "rename_variant_property", args),
        "property",
        "a property is named as it is now"
    );
    run(
        &mut doc,
        &mut ids,
        "delete_variant_property",
        json!({ "node": set.to_wire(), "property": "State" }),
    );
    assert_eq!(variant_props(&doc, set).len(), 1);
    assert_eq!(
        doc.get(small).unwrap().variant(),
        ["Small"],
        "variants drop it too"
    );
    let last = answer(
        &doc,
        &mut ids,
        "delete_variant_property",
        json!({ "node": set.to_wire(), "property": "Scale" }),
    );
    assert!(
        matches!(last, Err(VerbError::Nothing(_))),
        "the last stays: {last:?}"
    );
    let plain = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(10.0, 10.0) }),
    )[0];
    let args = json!({ "node": plain.to_wire(), "name": "X" });
    assert_eq!(
        refused_param(&doc, &mut ids, "add_variant_property", args),
        "node"
    );
}

/// A property's values are added, moved, renamed in every variant holding them,
/// set on a variant, and deleted with the variants holding them, which it says.
///
/// flip: `delete_variant_value` dropping its `saying` → fails at "says what went";
/// `add_variant_value` dropping its `saying` → fails at "points to add_variant";
/// `move_variant_value` ignoring `index` (moving to 0) → fails at "Value 2 moves
/// to the middle".
#[test]
fn variant_values_are_added_moved_renamed_set_and_deleted() {
    let (mut doc, mut ids, page) = blank();
    let (set, small, large) = size_set(&mut doc, &mut ids, page);
    let on = |extra: Value| {
        let mut args = json!({ "node": set.to_wire(), "property": "Size" });
        args.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        args
    };
    let said = answer(&doc, &mut ids, "add_variant_value", on(json!({})))
        .unwrap()
        .said
        .unwrap_or_default();
    assert!(
        said.contains("add_variant"),
        "points to add_variant: {said}"
    );
    run(&mut doc, &mut ids, "add_variant_value", on(json!({})));
    let values = |doc: &Document| variant_props(doc, set)[0].1.clone();
    assert_eq!(values(&doc), ["Small", "Large", "Value 2"]);
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "add_variant_value",
            on(json!({ "value": "Small" }))
        ),
        "value"
    );
    run(
        &mut doc,
        &mut ids,
        "move_variant_value",
        on(json!({ "value": "Value 2", "index": 1 })),
    );
    assert_eq!(
        values(&doc),
        ["Small", "Value 2", "Large"],
        "Value 2 moves to the middle"
    );
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "move_variant_value",
            on(json!({ "value": "Small", "index": 3 }))
        ),
        "index"
    );
    run(
        &mut doc,
        &mut ids,
        "rename_variant_value",
        on(json!({ "value": "Small", "name": "Tiny" })),
    );
    assert_eq!(values(&doc)[0], "Tiny");
    assert_eq!(
        doc.get(small).unwrap().variant(),
        ["Tiny"],
        "its variant follows"
    );
    run(
        &mut doc,
        &mut ids,
        "set_variant_value",
        json!({ "node": small.to_wire(), "property": "Size", "value": "Value 2" }),
    );
    assert_eq!(doc.get(small).unwrap().variant(), ["Value 2"]);
    let args = json!({ "node": set.to_wire(), "property": "Size", "value": "Tiny" });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_variant_value", args),
        "node",
        "a set has no values of its own"
    );
    let unused = answer(
        &doc,
        &mut ids,
        "delete_variant_value",
        on(json!({ "value": "Tiny" })),
    )
    .unwrap();
    assert_eq!(
        unused.said, None,
        "a value no variant holds takes none with it"
    );
    let used = answer(
        &doc,
        &mut ids,
        "delete_variant_value",
        on(json!({ "value": "Large" })),
    )
    .unwrap();
    assert_eq!(
        used.said.as_deref(),
        Some("deleted 1 variant"),
        "says what went"
    );
    run(
        &mut doc,
        &mut ids,
        "delete_variant_value",
        on(json!({ "value": "Large" })),
    );
    assert!(
        doc.get(large).is_none(),
        "the variant holding it goes with it"
    );
    assert_eq!(values(&doc), ["Tiny", "Value 2"]);
}

/// A value tied to a state makes its property the interaction state; rest's value
/// is refused with why, and untying the last makes the property plain again.
///
/// flip: `tie_state` skipping `why_not_tie` → fails at "rest is refused", the core
/// refusing it under `state` without the reason.
#[test]
fn tie_state_ties_and_unties_a_value() {
    let (mut doc, mut ids, page) = blank();
    let (set, ..) = size_set(&mut doc, &mut ids, page);
    let rest = mastik_core::variant::rest_value(&doc, set, 0).expect("a default variant");
    let other = if rest == "Small" { "Large" } else { "Small" };
    let tie = |value: &str, state: Value| json!({ "node": set.to_wire(), "property": "Size", "value": value, "state": state });
    assert_eq!(
        refused_param(&doc, &mut ids, "tie_state", tie(&rest, json!("hover"))),
        "value",
        "rest is refused"
    );
    run(&mut doc, &mut ids, "tie_state", tie(other, json!("hover")));
    let states = |doc: &Document| doc.get(set).unwrap().set().unwrap().props[0].states.clone();
    assert_eq!(
        states(&doc).get(other),
        Some(&mastik_core::variant::Interaction::Hover)
    );
    run(&mut doc, &mut ids, "tie_state", tie(other, Value::Null));
    assert!(
        states(&doc).is_empty(),
        "untied, the property is plain again"
    );
}

/// A component property is renamed and deleted by name on its main; a filter is
/// refused on one that is not a swap.
///
/// flip: `edit_property` keeping the old name → fails at "renamed".
#[test]
fn component_properties_are_renamed_and_deleted() {
    let (mut doc, mut ids, page) = blank();
    let (card, rect_in) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": rect_in.to_wire(), "kind": "boolean", "name": "Show box" }),
    );
    let names = |doc: &Document| -> Vec<String> {
        doc.get(card)
            .unwrap()
            .props()
            .iter()
            .map(|p| p.name.clone())
            .collect()
    };
    run(
        &mut doc,
        &mut ids,
        "edit_property",
        json!({ "node": card.to_wire(), "property": "Show box", "name": "Box" }),
    );
    assert_eq!(names(&doc), ["Box"], "renamed");
    let args = json!({ "node": card.to_wire(), "property": "Box", "filter": "Icon" });
    assert_eq!(
        refused_param(&doc, &mut ids, "edit_property", args),
        "filter"
    );
    let args = json!({ "node": rect_in.to_wire(), "property": "Box" });
    assert_eq!(
        refused_param(&doc, &mut ids, "delete_property", args),
        "node",
        "a layer inside the main owns none"
    );
    run(
        &mut doc,
        &mut ids,
        "delete_property",
        json!({ "node": card.to_wire(), "property": "Box" }),
    );
    assert!(names(&doc).is_empty());
}

/// A swap property's preferred mains are those its slot can show, each once: the
/// main holding the slot is refused, as the card's picker never offers it.
///
/// flip: `edit_property` taking any main → fails at "the owner is refused";
/// without dropping repeats → fails at "each once".
#[test]
fn preferred_mains_are_what_the_slot_can_show() {
    let (mut doc, mut ids, page) = blank();
    let (icon_a, _) = main_component(&mut doc, &mut ids, page, "Icon A", 20.0);
    let (icon_b, _) = main_component(&mut doc, &mut ids, page, "Icon B", 20.0);
    let button = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(120.0, 40.0), "name": "Button" }),
    )[0];
    let slot = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": icon_a.to_wire(), "parent": button.to_wire() }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [button.to_wire()] }),
    );
    run(
        &mut doc,
        &mut ids,
        "define_property",
        json!({ "node": slot.to_wire(), "kind": "swap", "name": "Icon" }),
    );
    let prefer =
        |list: Value| json!({ "node": button.to_wire(), "property": "Icon", "preferred": list });
    run(
        &mut doc,
        &mut ids,
        "edit_property",
        prefer(json!([
            icon_b.to_wire(),
            icon_b.to_wire(),
            icon_a.to_wire()
        ])),
    );
    assert_eq!(
        doc.get(button).unwrap().props()[0].preferred,
        [icon_b, icon_a],
        "each once"
    );
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "edit_property",
            prefer(json!([button.to_wire()]))
        ),
        "preferred",
        "the owner is refused"
    );
}

/// A nested instance's properties are shown on the main holding it, and stop;
/// a layer that is no nested instance is refused.
///
/// flip: `show_nested_properties` always passing `true` → fails at "shown no more".
#[test]
fn show_nested_properties_shows_and_hides_a_slot() {
    let (mut doc, mut ids, page) = blank();
    let (icon, _) = main_component(&mut doc, &mut ids, page, "Icon", 20.0);
    let (button, rect_in) = main_component(&mut doc, &mut ids, page, "Button", 120.0);
    let slot = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": icon.to_wire(), "parent": button.to_wire() }),
    )[0];
    let shown = |doc: &Document| mastik_core::variant::slot_is_shown(doc, slot);
    run(
        &mut doc,
        &mut ids,
        "show_nested_properties",
        json!({ "node": slot.to_wire(), "shown": true }),
    );
    assert!(shown(&doc));
    run(
        &mut doc,
        &mut ids,
        "show_nested_properties",
        json!({ "node": slot.to_wire(), "shown": false }),
    );
    assert!(!shown(&doc), "shown no more");
    let args = json!({ "node": rect_in.to_wire(), "shown": true });
    assert_eq!(
        refused_param(&doc, &mut ids, "show_nested_properties", args),
        "node"
    );
}

/// A probe that answers one finding for every layer asked with a solid first
/// fill: its colour on white, held to `needs`. Any other literal paint is skipped
/// as a gradient; a layer with no fill or a bound one is not considered.
struct OnWhite {
    needs: f64,
}

impl mastik_core::contrast::Probe for OnWhite {
    fn measure(
        &mut self,
        doc: &Document,
        ids: &[NodeId],
        level: mastik_core::contrast::Level,
    ) -> mastik_core::contrast::Measured {
        use mastik_core::contrast::{Finding, Measured, Sample};
        let mut skipped = Vec::new();
        let findings = ids
            .iter()
            .filter_map(|id| {
                let ink = match doc.get(*id)?.paint().fills.first()?.brush.literal()? {
                    Brush::Solid(c) => *c,
                    _ => {
                        skipped.push((*id, "gradient fill"));
                        return None;
                    }
                };
                let sample = Sample {
                    mode: None,
                    name: None,
                    score: 0.0,
                    needs: self.needs,
                    ink,
                    opacity: 1.0,
                    under: Color::WHITE,
                    backdrop: Color::WHITE,
                };
                let mut f = Finding {
                    id: *id,
                    trail: Vec::new(),
                    ratio: 0.0,
                    needs: self.needs,
                    large: false,
                    non_text: true,
                    mode: None,
                    samples: vec![sample.clone()],
                };
                f.samples[0].score = sample.score_of(level, ink);
                f.settle(level);
                Some(f)
            })
            .collect();
        Measured { findings, skipped }
    }
}

/// `fix_contrast` gives a failing layer the nearest colour that passes, as the
/// probe it borrows measured it, and leaves a passing one; a caller with no probe
/// is refused.
///
/// flip: `fix_contrast` writing the ink back rather than `contrast::nearest`'s
/// colour → fails at "the pale layer passes now". Fixing passing findings too
/// does not bite: `fix_transaction` leaves a paint that passes as it is.
#[test]
fn fix_contrast_gives_a_failing_layer_the_nearest_passing_colour() {
    let (mut doc, mut ids, page) = blank();
    let fill = |c: Color| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(c).into(),
            visible: true,
        }])
        .unwrap()
    };
    let p = page.to_wire();
    let pale = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    let dark = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": p, "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [pale.to_wire()], "fills": fill(Color::from_rgb8(0xcc, 0xcc, 0xcc)) }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [dark.to_wire()], "fills": fill(Color::BLACK) }),
    );

    let mut probe = OnWhite { needs: 3.0 };
    let script =
        json!([{ "verb": "fix_contrast", "args": { "nodes": [pale.to_wire(), dark.to_wire()] } }]);
    let lent = Lent {
        contrast: Some(&mut probe),
        ..Lent::default()
    };
    verbs::run_script(&mut doc, &mut ids, lent, &script).unwrap_or_else(|e| panic!("{e}"));
    let colour = |id: NodeId| match doc.get(id).unwrap().paint().fills[0].brush.literal() {
        Some(Brush::Solid(c)) => *c,
        other => panic!("{other:?}"),
    };
    let fixed = mastik_core::contrast::Probe::measure(
        &mut OnWhite { needs: 3.0 },
        &doc,
        &[pale],
        mastik_core::contrast::Level::Aa,
    );
    assert!(
        fixed.findings[0].passes(),
        "the pale layer passes now: {:?}",
        colour(pale)
    );
    assert_eq!(colour(dark), Color::BLACK, "the passing layer is left");

    let err =
        verbs::run_script(&mut doc, &mut ids, Lent::default(), &script).expect_err("no probe");
    assert!(err.why.contains("cannot measure"), "{err}");
}

/// A probe for a busy ground: an ink's worst pixel is black under a dark ink
/// and white under a light one, as on a photograph of light and dark parts;
/// held to 7 : 1, which no ink passes on both.
struct Busy;

impl mastik_core::contrast::Probe for Busy {
    fn measure(
        &mut self,
        doc: &Document,
        ids: &[NodeId],
        level: mastik_core::contrast::Level,
    ) -> mastik_core::contrast::Measured {
        use mastik_core::contrast::{Finding, Measured, Sample, luminance, rgb};
        let findings = ids
            .iter()
            .filter_map(|id| {
                let Brush::Solid(ink) = doc.get(*id)?.paint().fills.first()?.brush.literal()?
                else {
                    return None;
                };
                let ground = match luminance(rgb(*ink)) < 0.18 {
                    true => Color::BLACK,
                    false => Color::WHITE,
                };
                let mut f = Finding {
                    id: *id,
                    trail: Vec::new(),
                    ratio: 0.0,
                    needs: 7.0,
                    large: false,
                    non_text: false,
                    mode: None,
                    samples: vec![Sample {
                        mode: None,
                        name: None,
                        score: 0.0,
                        needs: 7.0,
                        ink: *ink,
                        opacity: 1.0,
                        under: ground,
                        backdrop: ground,
                    }],
                };
                f.samples[0].score = f.samples[0].score_of(level, *ink);
                f.settle(level);
                Some(f)
            })
            .collect();
        Measured {
            findings,
            skipped: Vec::new(),
        }
    }
}

/// On a ground no one ink passes everywhere, `fix_contrast` says so and leaves
/// the layer, rather than writing the colour that passed its first worst pixel.
/// flip: `contrast::nearest_everywhere` taking `nearest`'s first colour
/// unmeasured → fails at "refused on a busy ground".
#[test]
fn fix_contrast_on_a_busy_ground_says_no_ink_passes() {
    let (mut doc, mut ids, page) = blank();
    let mid = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [mid.to_wire()], "fills": ["#8a8a8a"] }),
    );
    let script = json!([{ "verb": "fix_contrast", "args": { "nodes": [mid.to_wire()] } }]);
    let lent = Lent {
        contrast: Some(&mut Busy),
        ..Lent::default()
    };
    let err = verbs::run_script(&mut doc, &mut ids, lent, &script).expect_err("refused");
    assert!(
        err.why.contains("ground"),
        "refused on a busy ground: {err}"
    );
}

/// `fix_contrast` binds a failing layer to a colour variable it is given, and
/// refuses a colour and a variable both, a variable that is not a colour, and
/// layers it could not measure, naming why, rather than answering as though they
/// passed.
///
/// flip: `fix_contrast` answering an empty edit when nothing was measured → fails
/// at `expect_err("a gradient")`.
#[test]
fn fix_contrast_binds_a_variable_and_refuses_what_it_cannot_fix() {
    let (mut doc, mut ids, page) = blank();
    let black = serde_json::to_value(mastik_core::Cell::Color(Color::BLACK)).unwrap();
    let two = serde_json::to_value(mastik_core::Cell::Number(2.0)).unwrap();
    let pale = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(0xcc, 0xcc, 0xcc)).into(),
        visible: true,
    }])
    .unwrap();
    let gradient = serde_json::to_value(vec![Fill {
        brush: Brush::Gradient(
            mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (1.0, 0.0)).into(),
        )
        .into(),
        visible: true,
    }])
    .unwrap();
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "color", "name": "ink", "value": black }, "as": "ink" },
        { "verb": "add_variable", "args": { "kind": "number", "name": "two", "value": two }, "as": "two" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0), "name": "Pale" }, "as": "p" },
        { "verb": "set_fills", "args": { "nodes": ["@p"], "fills": pale } },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0), "name": "Sky" }, "as": "g" },
        { "verb": "set_fills", "args": { "nodes": ["@g"], "fills": gradient } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let (ink, two, p, g) = (
        made[0][0].clone(),
        made[1][0].clone(),
        made[2][0].clone(),
        made[4][0].clone(),
    );
    let mut probe = OnWhite { needs: 3.0 };
    let mut fix = |doc: &mut Document, ids: &mut IdSource, args: Value| {
        let lent = Lent {
            contrast: Some(&mut probe),
            ..Lent::default()
        };
        verbs::run_script(
            doc,
            ids,
            lent,
            &json!([{ "verb": "fix_contrast", "args": args }]),
        )
    };
    let colour = serde_json::to_value(Color::BLACK).unwrap();
    let both = fix(
        &mut doc,
        &mut ids,
        json!({ "nodes": [p], "colour": colour, "variable": ink }),
    )
    .expect_err("a colour and a variable");
    assert!(both.why.contains("not both"), "{both}");
    let number = fix(&mut doc, &mut ids, json!({ "nodes": [p], "variable": two }))
        .expect_err("a number variable");
    assert!(number.why.contains("not a colour"), "{number}");
    let skipped = fix(&mut doc, &mut ids, json!({ "nodes": [g] })).expect_err("a gradient");
    assert!(
        skipped.why.contains("Sky (gradient fill)"),
        "a gradient is named: {skipped}"
    );

    fix(&mut doc, &mut ids, json!({ "nodes": [p], "variable": ink }))
        .unwrap_or_else(|e| panic!("{e}"));
    let var: mastik_core::VarId = serde_json::from_value(json!(ink)).unwrap();
    let node = doc.get(NodeId::from_wire(&p).unwrap()).unwrap();
    assert_eq!(
        node.paint().fills[0].brush.var(),
        Some(var),
        "the fill is bound to the variable"
    );
    assert!(doc.get(page).is_some());
}

/// A `fix_contrast` that fixes one layer and not another says which it left.
/// flip: `fix_contrast` answering `Done::ops` without `saying` → fails at `said`.
#[test]
fn fix_contrast_names_what_it_left_beside_what_it_fixed() {
    let (mut doc, mut ids, _) = blank();
    let fills = |brush: Brush| {
        serde_json::to_value(vec![Fill {
            brush: brush.into(),
            visible: true,
        }])
        .unwrap()
    };
    let pale = fills(Brush::Solid(Color::from_rgb8(0xcc, 0xcc, 0xcc)));
    let gradient = fills(Brush::Gradient(
        mastik_core::peniko::Gradient::new_linear((0.0, 0.0), (1.0, 0.0)).into(),
    ));
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0), "name": "Pale" }, "as": "p" },
        { "verb": "set_fills", "args": { "nodes": ["@p"], "fills": pale } },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0), "name": "Sky" }, "as": "g" },
        { "verb": "set_fills", "args": { "nodes": ["@g"], "fills": gradient } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let res = Resolved::rebuild(&doc);
    let mut probe = OnWhite { needs: 3.0 };
    let done = verbs::call(
        &mut Ctx {
            doc: &doc,
            res: &res,
            ids: &mut ids,
            images: None,
            contrast: Some(&mut probe),
        },
        "fix_contrast",
        &json!({ "nodes": [made[0][0], made[2][0]] }),
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert!(!done.tx.0.is_empty(), "the pale layer is fixed");
    let said = done.said.unwrap_or_default();
    assert!(
        said.starts_with("Set ") && said.ends_with("could not fix Sky (gradient fill)"),
        "what it set, then what it left: {said}"
    );
}

/// A sink that takes any picture; its id is the byte length.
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

/// A picture fill written as `get_node` reads it, under `paint` or bare, is
/// written back as an image brush keeping its fit and alpha.
///
/// flip: `loosen_paint` without its image read arm → fails at the script.
#[test]
fn an_image_fill_takes_the_form_get_node_reads() {
    use base64::Engine as _;
    let (mut doc, mut ids, page) = blank();
    let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n-pixels-");
    let script = json!([
        { "verb": "add_image", "args": { "bytes": png }, "as": "logo" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "r" },
        { "verb": "set_fills", "args": { "nodes": ["@r"], "fills": [
            { "id": "1:1", "index": 0, "paint": { "type": "Image", "id": "@logo", "fit": "tile", "alpha": 0.5, "pixel_size": [1, 1] } },
            { "type": "Image", "id": "@logo", "fit": "fit" },
        ] } },
    ]);
    verbs::run_script(
        &mut doc,
        &mut ids,
        Lent {
            images: Some(&mut Pictures),
            ..Lent::default()
        },
        &script,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let r = doc.get(page).unwrap().children()[0];
    let fills = &doc.get(r).unwrap().paint().fills;
    let Some(Brush::Image(tiled)) = fills[0].brush.literal() else {
        panic!("{fills:?}")
    };
    assert_eq!(tiled.image.fit, mastik_core::ImageFit::Tile, "its fit");
    assert!((tiled.sampler.alpha - 0.5).abs() < 1e-6, "its alpha");
    assert!(
        matches!(fills[1].brush.literal(), Some(Brush::Image(b)) if b.image.fit == mastik_core::ImageFit::Fit),
        "the bare form"
    );
    // A turn, a tile scale and a stored crop the read gives come back.
    // flip: `loosen_paint` leaving `orient` out of the image → fails at "its turn".
    let logo = tiled.image.id.0.clone();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [r.to_wire()], "fills": [{ "paint": {
            "type": "Image", "id": logo, "fit": "crop",
            "orient": { "quarters": 1, "mirrored": true },
            "tile_scale": 0.5, "crop": [0.1, 0.2, 0.6, 0.9],
        } }] }),
    );
    let Some(Brush::Image(img)) = doc.get(r).unwrap().paint().fills[0]
        .brush
        .literal()
        .cloned()
    else {
        panic!("an image")
    };
    assert_eq!(img.image.fit, mastik_core::ImageFit::Crop);
    assert_eq!(
        (img.image.orient.quarters, img.image.orient.mirrored),
        (1, true),
        "its turn"
    );
    assert_eq!(img.image.tile_scale, 0.5, "its tile scale");
    assert_eq!(
        img.image.crop,
        mastik_core::kurbo::Rect::new(0.1, 0.2, 0.6, 0.9),
        "its crop"
    );
    // What the form cannot carry is refused, never dropped.
    for paint in [
        json!({ "type": "Image", "id": "x", "adjust": { "exposure": 0.2 } }),
        json!({ "type": "Image", "id": "x", "crop": [0, 0, 1] }),
        json!({ "type": "Image", "id": "x", "fit": "stretch" }),
        json!({ "type": "Image", "id": "x", "alpha": 3 }),
    ] {
        let fills = json!([{ "paint": paint }]);
        assert!(
            verbs::check_model("[Fill]", &fills).is_err(),
            "refused: {paint}"
        );
    }
}

/// `add_image` puts a picture in the table and answers its id, which a script's
/// label carries into a fill; the same bytes again add nothing. A caller with no
/// sink, or bytes no picture format starts with, is refused.
///
/// flip: `add_image` emitting `AddImage` when the table already holds the id →
/// fails at the second script's commit, with `DuplicateImage`.
#[test]
fn add_image_answers_an_id_a_fill_can_show() {
    use base64::Engine as _;
    let (mut doc, mut ids, page) = blank();
    let png = base64::engine::general_purpose::STANDARD.encode(b"\x89PNG\r\n\x1a\n-pixels-");
    let fill = serde_json::to_value(Fill {
        brush: image_brush(ImageId("@logo".into())).into(),
        visible: true,
    })
    .unwrap();
    let script = json!([
        { "verb": "add_image", "args": { "bytes": png }, "as": "logo" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "r" },
        { "verb": "set_fills", "args": { "nodes": ["@r"], "fills": [fill] } },
    ]);
    let made = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent {
            images: Some(&mut Pictures),
            ..Lent::default()
        },
        &script,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let id = ImageId(made[0][0].clone());
    assert!(doc.has_image(&id), "{made:?}");
    let r = doc.get(page).unwrap().children()[0];
    assert!(
        matches!(doc.get(r).unwrap().paint().fills[0].brush.literal(),
            Some(Brush::Image(b)) if b.image.id == id),
        "the fill shows the picture"
    );

    let again = json!([{ "verb": "add_image", "args": { "bytes": png } }]);
    let made = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent {
            images: Some(&mut Pictures),
            ..Lent::default()
        },
        &again,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(made[0], std::slice::from_ref(&id.0));
    assert_eq!(doc.images().count(), 1);

    let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &again).expect_err("no sink");
    assert!(err.why.contains("cannot read pictures"), "{err}");
    let text = base64::engine::general_purpose::STANDARD.encode(b"hello");
    let err = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent {
            images: Some(&mut Pictures),
            ..Lent::default()
        },
        &json!([{ "verb": "add_image", "args": { "bytes": text } }]),
    )
    .expect_err("not a picture");
    assert!(err.why.contains("not a PNG"), "{err}");
}

/// `create_text` makes a text layer whose box's top-left is where it was asked
/// for, wrapping a line longer than the width given.
///
/// The verb's default style has no box trim, so its box's offset is zero and
/// dropping the offset from the placement does not bite here; the offset matters
/// only once the verb takes a trimmed style.
#[test]
fn create_text_places_its_box() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": p, "text": "Hello there", "x": 20, "y": 30 }),
    )[0];
    let res = Resolved::rebuild(&doc);
    let b = res.world_bounds(t).unwrap();
    assert!(
        (b.x0 - 20.0).abs() < 1e-6 && (b.y0 - 30.0).abs() < 1e-6,
        "the box's corner is at x, y: {b:?}"
    );
    let narrow = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": p, "text": "a much longer line of words", "width": 40 }),
    )[0];
    let NodeKind::Text { sizing, .. } = doc.get(narrow).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!(*sizing, mastik_core::TextSizing::AutoHeight(40.0));
}

/// `replace_image` swaps the picture a fill shows and keeps its framing; a picture
/// the document does not hold is refused.
///
/// flip: `build::replace_image_fill` rebuilding every brush from `image_brush` →
/// fails at "the framing stays".
#[test]
fn replace_image_keeps_the_framing() {
    use base64::Engine as _;
    let (mut doc, mut ids, page) = blank();
    let enc = |b: &[u8]| base64::engine::general_purpose::STANDARD.encode(b);
    let first = enc(b"\x89PNG\r\n\x1a\n-one-");
    let second = enc(b"\x89PNG\r\n\x1a\n-second-");
    let mut brush = image_brush(ImageId("@a".into()));
    if let Brush::Image(b) = &mut brush {
        b.image.fit = mastik_core::ImageFit::Tile;
    }
    let fill = serde_json::to_value(Fill {
        brush: brush.into(),
        visible: true,
    })
    .unwrap();
    let script = json!([
        { "verb": "add_image", "args": { "bytes": first }, "as": "a" },
        { "verb": "add_image", "args": { "bytes": second }, "as": "b" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "r" },
        { "verb": "set_fills", "args": { "nodes": ["@r"], "fills": [fill] } },
        { "verb": "replace_image", "args": { "node": "@r", "image": "@b" } },
    ]);
    let made = verbs::run_script(
        &mut doc,
        &mut ids,
        Lent {
            images: Some(&mut Pictures),
            ..Lent::default()
        },
        &script,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let r = doc.get(page).unwrap().children()[0];
    let Some(Brush::Image(b)) = doc.get(r).unwrap().paint().fills[0]
        .brush
        .literal()
        .cloned()
    else {
        panic!("a picture fill");
    };
    assert_eq!(b.image.id.0, made[1][0], "the second picture shows");
    assert_eq!(
        b.image.fit,
        mastik_core::ImageFit::Tile,
        "the framing stays"
    );

    let missing = json!([{ "verb": "replace_image", "args": { "node": r.to_wire(), "image": "sha256:none" } }]);
    let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &missing)
        .expect_err("no such picture");
    assert!(err.why.contains("no such picture"), "{err}");
}

/// A script's later steps name an earlier step's node by its label, and `@page` is
/// the page; a refusal names its step, counted from 1, and keeps the steps before it.
///
/// flip: `run_script` skipping `substitute` → fails at the first `run_script`, step 1:
/// "`@page` is not a node id".
#[test]
fn a_script_refers_to_what_its_earlier_steps_made() {
    let (mut doc, mut ids, page) = blank();
    let script = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(10.0, 10.0) }, "as": "a" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(30.0, 5.0) }, "as": "b" },
        { "verb": "group", "args": { "nodes": ["@a", "@b"] }, "as": "pair" },
        { "verb": "set_name", "args": { "node": "@pair", "name": "Pair" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let pair = NodeId::from_wire(&made[2][0]).expect("a node's wire form");
    assert_eq!(doc.get(pair).unwrap().name(), "Pair");
    assert_eq!(doc.get(page).unwrap().children(), [pair]);

    // Labels belong to one script: this one knows `page` and its own, not `pair`.
    let broken = json!([
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(1.0, 1.0) }, "as": "c" },
        { "verb": "set_name", "args": { "node": "@pair", "name": "x" } },
    ]);
    let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &broken)
        .expect_err("an unknown label");
    assert_eq!(err.step, 2, "{err}");
    assert!(err.why.contains("pair"), "{err}");
    assert_eq!(
        doc.get(page).unwrap().children().len(),
        2,
        "the step before the refusal stands"
    );
}

/// *Duplicate page* copies a page holding several top-level layers, in order.
/// flip: `page::duplicate` giving each template its own index → fails at the
/// commit ("index out of range").
#[test]
fn a_page_of_several_layers_duplicates_in_order() {
    let (mut doc, mut ids, page) = blank();
    for name in ["a", "b", "c"] {
        run(
            &mut doc,
            &mut ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "name": name }),
        );
    }
    let copy = run(
        &mut doc,
        &mut ids,
        "duplicate_page",
        json!({ "page": page.to_wire() }),
    )[0];
    let names: Vec<&str> = doc
        .get(copy)
        .unwrap()
        .children()
        .iter()
        .map(|c| doc.get(*c).unwrap().name())
        .collect();
    assert_eq!(names, ["a", "b", "c"]);
}

/// A text made from a kind whose run ends inside a character, or past the
/// content, is stored with its runs on character boundaries, so it shapes.
/// flip: drop the clamp in `Document::op_create` → panics in the rebuild.
#[test]
fn a_created_text_keeps_its_runs_on_character_boundaries() {
    let (mut doc, mut ids, page) = blank();
    let mut kind = serde_json::to_value(NodeKind::Text {
        content: "héllo".into(),
        style: Box::new(mastik_core::TextStyle {
            font_family: "Inter".into(),
            font_size: 12.0,
            ..Default::default()
        }),
        spans: Default::default(),
        para_spans: Default::default(),
        paragraph: Default::default(),
        block: Default::default(),
        sizing: mastik_core::TextSizing::Auto,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    })
    .unwrap();
    kind["Text"]["spans"] = json!([
        { "start": 0, "end": 2, "attr": { "Weight": 700 } },
        { "start": 4, "end": 999, "attr": { "Weight": 300 } },
    ]);
    let t = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": kind }),
    )[0];
    Resolved::rebuild(&doc);
    let NodeKind::Text { content, spans, .. } = doc.get(t).unwrap().kind() else {
        unreachable!()
    };
    let json = serde_json::to_value(spans).unwrap();
    let runs = json.as_array().expect("runs are a list");
    assert!(!runs.is_empty(), "the fixture: runs are stored");
    for run in runs {
        for end in ["start", "end"] {
            let at = run[end].as_u64().unwrap() as usize;
            assert!(content.is_char_boundary(at), "{run}");
        }
    }
}

/// The layer verbs refuse a page, which has no control for what they write;
/// `set_name` still renames one, trimmed, and an empty page name is refused.
/// flip: `Args::layer` or `Args::layers` not asking `is_page` → fails at that
/// verb's refusal.
#[test]
fn layer_verbs_refuse_a_page_and_a_page_name_is_trimmed() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let steps = [
        json!({ "verb": "set_transform", "args": { "node": p, "transform": [2, 0, 0, 2, 5, 5] } }),
        json!({ "verb": "set_pivot", "args": { "node": p } }),
        json!({ "verb": "set_opacity", "args": { "nodes": [p], "opacity": 0.5 } }),
        json!({ "verb": "set_visible", "args": { "nodes": [p], "visible": false } }),
        json!({ "verb": "set_locked", "args": { "nodes": [p], "locked": true } }),
        json!({ "verb": "set_blend", "args": { "nodes": [p], "blend": "Multiply" } }),
        json!({ "verb": "set_exports", "args": { "nodes": [p], "exports": [] } }),
        json!({ "verb": "set_name", "args": { "node": p, "name": "  " } }),
        json!({ "verb": "add_page", "args": { "name": "" } }),
    ];
    for step in steps {
        let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &json!([step]))
            .expect_err(&format!("{step} is refused"));
        assert!(
            err.why.contains("a page is not a layer") || err.why.contains("not empty"),
            "{err}"
        );
    }
    run(
        &mut doc,
        &mut ids,
        "set_name",
        json!({ "node": p, "name": "  Pricing " }),
    );
    assert_eq!(doc.get(page).unwrap().name(), "Pricing");
}

/// `bind_variable` refuses a page for the eye and the opacity, as `set_visible`
/// and `set_opacity` do, and the page stays shown and unbound.
/// flip: `bind_variable` reading `nodes` with `Args::nodes` for every field →
/// fails at "is refused".
#[test]
fn bind_variable_refuses_a_page_for_its_eye_and_opacity() {
    let (mut doc, mut ids, page) = blank();
    let no = serde_json::to_value(mastik_core::Cell::Boolean(false)).unwrap();
    let half = serde_json::to_value(mastik_core::Cell::Number(0.5)).unwrap();
    let vars = json!([
        { "verb": "add_variable", "args": { "kind": "boolean", "name": "shown", "value": no } },
        { "verb": "add_variable", "args": { "kind": "number", "name": "fade", "value": half } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &vars)
        .unwrap_or_else(|e| panic!("{e}"));
    let (b, n) = (made[0][0].clone(), made[1][0].clone());
    let p = page.to_wire();
    for (field, var) in [("visible", b), ("opacity", n)] {
        let step = json!([{ "verb": "bind_variable",
            "args": { "nodes": [p.clone()], "field": field, "variable": var } }]);
        let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &step)
            .expect_err(&format!("{field} on a page is refused"));
        assert!(err.why.contains("a page is not a layer"), "{err}");
    }
    let root = doc.get(page).unwrap();
    assert!(doc.shown(page), "the page stays shown");
    assert!(root.visible_var().is_none() && root.opacity_var().is_none());
}

/// A step with a key other than `verb`, `args` and `as` is refused before it
/// runs, and `@@` writes a literal `@`.
/// flip: `run_script` not checking a step's keys → fails at "a misspelled
/// `args` is refused"; `substitute` without its `@@` arm → fails at the text.
#[test]
fn a_script_refuses_a_stray_key_and_escapes_an_at_sign() {
    let (mut doc, mut ids, page) = blank();
    let stray = json!([{ "verb": "add_page", "arg": { "name": "Other" } }]);
    let err = verbs::run_script(&mut doc, &mut ids, Lent::default(), &stray)
        .expect_err("a misspelled `args` is refused");
    assert!(err.why.contains("`arg`"), "{err}");
    assert_eq!(doc.pages().len(), 1, "nothing ran");

    let script = json!([
        { "verb": "create_text", "args": { "parent": "@page", "text": "@@home is here" }, "as": "t" },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let t = NodeId::from_wire(&made[0][0]).unwrap();
    let NodeKind::Text { content, .. } = doc.get(t).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!(content, "@home is here");
    assert_eq!(doc.get(t).unwrap().parent(), Some(page));
}

/// The description of chart `id` in `doc`.
fn chart_of(doc: &Document, id: NodeId) -> mastik_core::chart::Chart {
    doc.get(id).unwrap().chart().expect("a chart").clone()
}

/// `insert_chart` makes a 480 × 280 frame named *Chart* at its place on the
/// kind's sample, or on a table given with its mapping read off the column
/// types, and its parts follow once settled; a mapping naming no column of the
/// table is refused as the mapping's fault.
#[test]
fn insert_chart_makes_a_chart_on_a_sample_or_a_table() {
    use mastik_core::chart::{Chart, ChartKind, ColumnId};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "line", "x": 40, "y": 24 }),
    )[0];
    let n = doc.get(c).unwrap();
    assert_eq!(n.name(), "Chart");
    assert!(
        matches!(n.kind(), NodeKind::Artboard { size, .. } if *size == Size::new(480.0, 280.0))
    );
    assert_eq!(n.transform(), Affine::translate((40.0, 24.0)));
    let sample = Chart::sample(ChartKind::Line);
    assert!(chart_of(&doc, c).same_description(&sample));
    Resolved::settled(&mut doc);
    assert!(chart_of(&doc, c).parts.len() > 10, "its parts follow");

    let table = json!({
        "columns": [{ "id": 0, "name": "City" }, { "id": 1, "name": "Sales" }],
        "rows": [["Oslo", "4"], ["Rome", "7"]],
    });
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "pie", "table": table,
                "width": 300, "height": 300, "name": "Cities" }),
    )[0];
    let got = chart_of(&doc, c);
    assert_eq!(got.kind, ChartKind::Pie);
    assert_eq!(got.table.rows.len(), 2);
    assert_eq!(
        (got.mapping.category, got.mapping.series.as_slice()),
        (Some(ColumnId(0)), &[ColumnId(1)][..]),
        "the mapping is read off the column types"
    );

    let bad = json!({ "parent": page.to_wire(), "kind": "column", "mapping": { "category": 9 } });
    assert_eq!(
        refused_param(&doc, &mut ids, "insert_chart", bad),
        "mapping"
    );
    let flat = json!({ "parent": page.to_wire(), "kind": "column", "width": 0 });
    assert_eq!(refused_param(&doc, &mut ids, "insert_chart", flat), "width");
}

/// `set_chart` changes the kind and patches the mapping and the options, leaving
/// what the patch does not name; a null clears or resets what it names. It asks
/// for something to change, and a chart. Its options' `text` and `padding` are
/// the chart's own, not the layer short forms of those names.
///
/// flip: `patched` replacing the whole value with the patch → fails at "the
/// category is kept"; `settled_model` loosening a chart's `text` as a style →
/// fails at the `text` and `padding` step's run.
#[test]
fn set_chart_patches_the_kind_mapping_and_options() {
    use mastik_core::chart::{ChartKind, ColumnId, Stacking};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let gap = chart_of(&doc, c).options.bars.bar_gap;
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({
            "node": c.to_wire(),
            "kind": "bar",
            "mapping": { "series": [1, 3] },
            "options": { "bars": { "stacking": "Stacked" }, "legend": null },
        }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(got.kind, ChartKind::Bar);
    assert_eq!(got.mapping.series, [ColumnId(1), ColumnId(3)]);
    assert_eq!(
        got.mapping.category,
        Some(ColumnId(0)),
        "the category is kept"
    );
    assert_eq!(got.options.bars.stacking, Stacking::Stacked);
    assert_eq!(got.options.bars.bar_gap, gap, "the bar gap is kept");
    assert_eq!(got.options.legend, Default::default());

    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "mapping": { "category": null } }),
    );
    assert_eq!(chart_of(&doc, c).mapping.category, None, "a null clears");

    // A chart's own `text` and `padding`, not a text style's or a frame's.
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": { "text": { "weight": 600, "tick_size": 10 },
                "padding": 24 } }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(
        (got.options.text.weight, got.options.text.tick_size),
        (600, 10.0)
    );
    assert_eq!(got.options.padding, 24.0, "the chart's padding");

    let none = json!({ "node": c.to_wire() });
    assert!(matches!(
        answer(&doc, &mut ids, "set_chart", none),
        Err(VerbError::Nothing(_))
    ));
    let range = json!({ "node": c.to_wire(), "options": { "bars": { "group_gap": 500 } } });
    assert_eq!(refused_param(&doc, &mut ids, "set_chart", range), "options");
    let unknown = json!({ "node": c.to_wire(), "mapping": { "series": [42] } });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_chart", unknown),
        "mapping"
    );
    let plain = json!({ "node": page.to_wire(), "kind": "pie" });
    assert_eq!(refused_param(&doc, &mut ids, "set_chart", plain), "node");
}

/// `set_chart` blames the argument that broke the rule: a reference out of range
/// or past the limit `references`, a highlight name past the cell limit
/// `highlight`, lollipops on a stacked chart `options`.
/// flip: `chart_valid` mapping every rule past `BadOption` to the table → fails
/// at "a wide reference".
#[test]
fn set_chart_blames_the_argument_that_broke_the_rule() {
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let blamed = |ids: &mut IdSource, args: Value| {
        let mut args = args;
        args["node"] = json!(c.to_wire());
        refused_param(&doc, ids, "set_chart", args)
    };
    let wide = json!({ "references": [{ "at": { "Value": 10 }, "width": 100 }] });
    assert_eq!(blamed(&mut ids, wide), "references", "a wide reference");
    let same_id = json!({ "references": [{ "at": { "Value": 10 } }, { "at": { "Value": 20 } }] });
    assert_eq!(blamed(&mut ids, same_id), "references", "two ids alike");
    let many: Vec<Value> = (0..17)
        .map(|i| json!({ "id": i, "at": { "Value": i } }))
        .collect();
    assert_eq!(
        blamed(&mut ids, json!({ "references": many })),
        "references",
        "past the limit"
    );
    let long = json!({ "highlight": { "target": { "Categories": ["x".repeat(300)] } } });
    assert_eq!(blamed(&mut ids, long), "highlight", "a long name");
    let stacked = json!({ "options": { "bars": { "stacking": "Stacked", "shape": "Lollipops" } } });
    assert_eq!(blamed(&mut ids, stacked), "options", "stacked lollipops");
}

/// `set_chart`'s `colours` draws a series by its column's name in a hex colour
/// or bound to a colour variable, a pie's slice by its name, and refuses a name
/// the chart draws nothing under.
///
/// flip: `chart_colour` writing every name as a node's style → fails at "the
/// series' hex".
#[test]
fn set_chart_colours_series_and_slices() {
    use mastik_core::BrushSource;
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let chart = chart_of(&doc, c);
    let [first, second, ..] = chart.mapping.series[..] else {
        panic!("the sample has two series")
    };
    let name = |col| chart.table.column(col).unwrap().name.clone();
    let made = script(
        &mut doc,
        &mut ids,
        json!([{ "verb": "add_variable", "args": { "kind": "color", "name": "brand",
            "value": { "color": "#0e9f6e" } } }]),
    );
    let brand = made[0][0].clone();
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "colours": { name(first): "#ff0000", name(second): "brand" } }),
    );
    let got = chart_of(&doc, c);
    let fill = |col| {
        got.series
            .iter()
            .find(|s| s.column == col)
            .and_then(|s| s.fill.clone())
    };
    let red = BrushSource::Literal(Brush::Solid(Color::from_rgb8(255, 0, 0)));
    assert_eq!(fill(first), Some(red), "the series' hex");
    assert!(
        matches!(fill(second), Some(BrushSource::Bound { var, .. }) if serde_json::to_value(var).unwrap() == json!(brand)),
        "the series bound: {:?}",
        fill(second)
    );
    let typo = json!({ "node": c.to_wire(), "colours": { "Nope": "#ff0000" } });
    assert_eq!(refused_param(&doc, &mut ids, "set_chart", typo), "colours");

    let pie = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "pie" }),
    )[0];
    let slice = mastik_core::chart::named_marks(&chart_of(&doc, pie)).unwrap()[0]
        .0
        .clone();
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": pie.to_wire(), "colours": { slice.clone(): "#00ff00" } }),
    );
    let got = chart_of(&doc, pie);
    assert!(
        got.nodes.iter().any(|n| n.name == slice),
        "the slice's style"
    );
}

/// A stroke's `width` written per side, as CSS's `border-width`, is its `sides`,
/// a side left out drawing none.
///
/// flip: `loosen_paint` without its per-side width → the stroke is refused.
#[test]
fn a_stroke_width_per_side_is_its_sides() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 40.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({ "nodes": [r.to_wire()], "strokes": [{ "brush": "#000000", "width": { "bottom": 2 } }] }),
    );
    let stroke = &doc.get(r).unwrap().paint().strokes[0].value;
    assert_eq!(
        stroke.sides,
        mastik_core::StrokeSides::Custom {
            top: 0.0,
            right: 0.0,
            bottom: 2.0,
            left: 0.0
        }
    );
    assert_eq!(stroke.width, 2.0);
}

/// `create_instance` places the instance at `index` among the parent's
/// children, and at the top without one.
///
/// flip: `create_instance` ignoring `index` → fails at "second from the bottom".
#[test]
fn create_instance_takes_an_index() {
    let (mut doc, mut ids, page) = blank();
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "kind": frame(300.0, 100.0), "children": [
            { "kind": rect(10.0, 10.0) }, { "kind": rect(10.0, 10.0) },
            { "kind": frame(20.0, 20.0), "component": true },
        ] } }),
    );
    let (row, main) = (made[0], made[3]);
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": row.to_wire(), "index": 1 }),
    )[0];
    assert_eq!(
        doc.get(row).unwrap().children()[1],
        inst,
        "second from the bottom"
    );
    let top = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": row.to_wire() }),
    )[0];
    assert_eq!(doc.get(row).unwrap().children().last(), Some(&top));
}

/// `set_chart` still reads `dark` as the theme it names, the ink following it
/// unset, and a palette patch puts a stored series colour back on the palette
/// as the card's pick does.
/// flip: `set_chart` dropping the `dark` alias → fails at "dark is the Dark
/// theme"; skipping `with_palette` → fails at "the palette pick recolours".
#[test]
fn set_chart_dark_and_palette_move_the_colours() {
    use mastik_core::Brush;
    use mastik_core::chart::{Palette, Theme, chrome, palette, series_fill};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": { "dark": true } }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(got.options.theme, Theme::Dark, "dark is the Dark theme");
    assert_eq!(
        got.ink(),
        Brush::Solid(chrome(true).ink).into(),
        "the ink follows"
    );
    let first = got.mapping.series[0];
    let painted = mastik_core::chart::with_series_fill(
        &got,
        first,
        Some(Brush::Solid(Color::from_rgb8(1, 2, 3)).into()),
    );
    assert!(
        doc.apply(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetChart {
                id: c,
                chart: Some(Box::new(painted)),
            }
        ]))
        .is_ok()
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": { "palette": "Warm" } }),
    );
    let [r, g, b] = palette(Palette::Warm, true)[0];
    assert_eq!(
        series_fill(&chart_of(&doc, c), first),
        Some(Brush::Solid(Color::from_rgb8(r, g, b)).into()),
        "the palette pick recolours, in the dark set"
    );
}

/// `set_chart` takes a highlight by name and a whole references list; a name
/// the chart lacks is refused, and a null clears the highlight.
/// flip: `chart_names_known` answering `Ok` always → fails at the refusal.
#[test]
fn set_chart_highlights_and_references() {
    use mastik_core::chart::{At, Highlighted};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(),
            "highlight": { "target": { "Categories": ["Apr"] } },
            "references": [{ "id": 1, "at": { "Value": 50 }, "label": "Target", "colour": "#c0392b" }] }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(
        got.highlight.target,
        Highlighted::Categories(vec!["Apr".into()])
    );
    assert_eq!(got.references.len(), 1);
    assert_eq!(got.references[0].at, At::Value(50.0));
    let typo =
        json!({ "node": c.to_wire(), "highlight": { "target": { "Categories": ["Nope"] } } });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_chart", typo),
        "highlight"
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "highlight": null }),
    );
    assert_eq!(chart_of(&doc, c).highlight.target, Highlighted::None);
}

/// `chart` set on chart `id` whole, as the card's commit does.
fn put_chart(doc: &mut Document, id: NodeId, chart: mastik_core::chart::Chart) {
    doc.apply(&mastik_core::Transaction(vec![
        mastik_core::Operation::SetChart {
            id,
            chart: Some(Box::new(chart)),
        },
    ]))
    .expect("a valid chart");
}

/// A highlight `set_chart` takes lights something on the chart's kind: a pie's
/// slices by category, a grouped scatter's groups by series, a Sankey nothing.
/// flip: `chart_names_known` skipping the kind's targets → fails at "a pie
/// refuses series".
#[test]
fn set_chart_refuses_a_highlight_the_kind_does_not_light() {
    use mastik_core::chart::ColumnId;
    let (mut doc, mut ids, page) = blank();
    let insert = |doc: &mut Document, ids: &mut IdSource, kind: &str| {
        run(
            doc,
            ids,
            "insert_chart",
            json!({ "parent": page.to_wire(), "kind": kind }),
        )[0]
    };
    let pie = insert(&mut doc, &mut ids, "pie");
    let slice = chart_of(&doc, pie).table.rows[0][0].clone();
    let series =
        json!({ "node": pie.to_wire(), "highlight": { "target": { "Series": [slice.clone()] } } });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_chart", series),
        "highlight",
        "a pie refuses series"
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": pie.to_wire(), "highlight": { "target": { "Categories": [slice] } } }),
    );
    let sankey = insert(&mut doc, &mut ids, "sankey");
    let node = chart_of(&doc, sankey).table.rows[0][0].clone();
    for target in [
        json!({ "Series": [node.clone()] }),
        json!({ "Categories": [node] }),
    ] {
        let args = json!({ "node": sankey.to_wire(), "highlight": { "target": target } });
        assert_eq!(
            refused_param(&doc, &mut ids, "set_chart", args),
            "highlight",
            "a Sankey refuses {target}"
        );
    }
    let scatter = insert(&mut doc, &mut ids, "scatter");
    let mut grouped = chart_of(&doc, scatter);
    grouped.mapping.series.truncate(1);
    grouped.mapping.group = Some(ColumnId(2));
    put_chart(&mut doc, scatter, grouped);
    let group = mastik_core::chart::named_marks(&chart_of(&doc, scatter))
        .and_then(|m| m.into_iter().next())
        .map(|(n, _)| n)
        .expect("a grouped scatter names its groups");
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": scatter.to_wire(), "highlight": { "target": { "Series": [group] } } }),
    );
}

/// A chart's `chart` value written back whole keeps a highlight naming a
/// category the data lost, and a value leaving the highlight out clears it.
/// flip: `chart_set` checking the names the chart holds → fails at "a stale
/// highlight kept".
#[test]
fn a_chart_value_written_back_keeps_a_stale_highlight() {
    use mastik_core::chart::Highlighted;
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let mut stale = chart_of(&doc, c);
    stale.highlight.target = Highlighted::Categories(vec!["Gone".into()]);
    put_chart(&mut doc, c, stale);
    let value = verbs::chart_value(&doc, c).unwrap();
    let ops = verbs::chart_whole(&doc, c, &value).expect("a stale highlight kept");
    assert!(ops.is_empty(), "nothing changes: {ops:?}");
    // A value that leaves the highlight out still clears it.
    let mut bare = value.clone();
    bare.as_object_mut().unwrap().remove("highlight");
    assert!(!verbs::chart_whole(&doc, c, &bare).unwrap().is_empty());
}

/// A file whose chart's plot fill is a mesh short of its counts opens with the
/// mesh repaired, so the chart's next regeneration is not refused.
/// flip: `into_node` without the chart brushes' `repair_mesh` → fails at "the
/// loaded mesh is drawable".
#[test]
fn a_short_mesh_in_a_charts_series_opens_repaired() {
    use mastik_core::Brush;
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let mut chart = chart_of(&doc, c);
    let mesh = mastik_core::mesh::MeshGradient::grid(3, 3, |_, _| {
        mastik_core::peniko::Color::from_rgb8(9, 8, 7)
    });
    chart.options.plot.fill = Some(Brush::Mesh(mesh).into());
    put_chart(&mut doc, c, chart);
    let mut value: Value = serde_json::from_slice(&mastik_core::io::save(&doc).unwrap()).unwrap();
    fn shorten(v: &mut Value, cut: &mut usize) {
        match v {
            Value::Object(map) => {
                if let Some(Value::Array(points)) = map.get_mut("points") {
                    points.truncate(2);
                    *cut += 1;
                }
                map.values_mut().for_each(|v| shorten(v, cut));
            }
            Value::Array(list) => list.iter_mut().for_each(|v| shorten(v, cut)),
            _ => {}
        }
    }
    let mut cut = 0;
    shorten(&mut value["nodes"], &mut cut);
    assert!(cut >= 1, "the fixture holds the mesh");
    let loaded = mastik_core::io::load(&serde_json::to_vec(&value).unwrap()).expect("it opens");
    let fill = chart_of(&loaded, c).options.plot.fill.clone();
    let Some(Brush::Mesh(m)) = fill.as_ref().and_then(|f| f.literal()) else {
        panic!("the mesh fill survives: {fill:?}");
    };
    assert!(m.is_valid(), "the loaded mesh is drawable");
}

/// A column chart's series highlight, kept through a switch to a pie, writes back
/// as it stands; a new series highlight on the pie is still refused.
/// flip: `chart_names_known` refusing the kind before the held exemption → fails
/// at "a kept highlight".
#[test]
fn a_chart_value_written_back_keeps_a_highlight_its_kind_does_not_light() {
    use mastik_core::chart::{ChartKind, Highlighted};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let mut pie = chart_of(&doc, c);
    let series = pie
        .table
        .column(pie.mapping.series[0])
        .unwrap()
        .name
        .clone();
    pie.highlight.target = Highlighted::Series(vec![series]);
    pie.kind = ChartKind::Pie;
    put_chart(&mut doc, c, pie);
    let value = verbs::chart_value(&doc, c).unwrap();
    let ops = verbs::chart_whole(&doc, c, &value).expect("a kept highlight");
    assert!(ops.is_empty(), "nothing changes: {ops:?}");
    let mut other = value.clone();
    let mut h = chart_of(&doc, c).highlight;
    h.target = Highlighted::Series(vec!["Nothing".into()]);
    other["highlight"] = serde_json::to_value(&h).unwrap();
    assert!(
        verbs::chart_whole(&doc, c, &other).is_err(),
        "a new one refused"
    );
}

/// `v` with every null left out, as a script's table holds it (Lua has no nil
/// value in a table).
fn as_a_script_holds_it(v: &Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(
            m.iter()
                .filter(|(_, x)| !x.is_null())
                .map(|(k, x)| (k.clone(), as_a_script_holds_it(x)))
                .collect(),
        ),
        Value::Array(a) => Value::Array(a.iter().map(as_a_script_holds_it).collect()),
        other => other.clone(),
    }
}

/// A waterfall's switched-off final total stays off through its `chart` value
/// written back by a script, which drops a null.
/// flip: `chart_value` writing an off total as null → fails at "the total stays
/// off".
#[test]
fn a_chart_value_written_back_keeps_a_final_total_off() {
    let (mut doc, mut ids, page) = blank();
    let w = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "waterfall" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": w.to_wire(), "options": { "waterfall": { "final_total": "" } } }),
    );
    assert_eq!(chart_of(&doc, w).options.waterfall.final_total, None);
    let value = as_a_script_holds_it(&verbs::chart_value(&doc, w).unwrap());
    let ops = verbs::chart_whole(&doc, w, &value).expect("written back");
    assert!(ops.is_empty(), "the total stays off: {ops:?}");
}

/// A whole `chart` value colouring a series by its column id keeps that colour.
/// flip: `chart_whole` comparing the given colour keys as typed → fails at
/// "red by id".
#[test]
fn a_chart_value_colours_a_series_by_its_id() {
    use mastik_core::chart::series_fill;
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let first = chart_of(&doc, c).mapping.series[0];
    let value = json!({ "colours": { first.0.to_string(): "#ff0000" } });
    let ops = verbs::chart_whole(&doc, c, &value).expect("written");
    doc.apply(&mastik_core::Transaction(ops)).unwrap();
    assert_eq!(
        series_fill(&chart_of(&doc, c), first),
        Some(Brush::Solid(Color::from_rgb8(255, 0, 0)).into()),
        "red by id"
    );
}

/// `set_chart`'s options, highlight and references take colours as `"#rrggbb"`
/// and enum words in any case at run time as the check does, and a null in the
/// options still sets its field back.
/// flip: the run reading the raw `options` instead of the loosened patch → fails
/// at the `run`; `nulls_back` doing nothing → fails at "the null resets".
#[test]
fn set_chart_takes_short_forms() {
    use mastik_core::chart::{BarShape, Highlighted, Theme};
    let solid = |r, g, b| Some(Brush::Solid(Color::from_rgb8(r, g, b)).into());
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "waterfall" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": {
            "theme": "dark",
            "below_zero": "#c0392b",
            "bars": { "shape": "lollipops", "stem_colour": "#112233" },
            "waterfall": { "increase": "#00ff00" } } }),
    );
    let o = chart_of(&doc, c).options;
    assert_eq!(o.theme, Theme::Dark);
    assert_eq!(o.bars.shape, BarShape::Lollipops);
    assert_eq!(o.below_zero, solid(0xc0, 0x39, 0x2b));
    assert_eq!(o.bars.stem_colour, solid(0x11, 0x22, 0x33));
    assert_eq!(o.waterfall.increase, solid(0, 255, 0));
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": { "below_zero": null },
            "highlight": { "target": { "categories": ["COGS"] }, "muted": "#808080" } }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(got.options.below_zero, None, "the null resets");
    assert_eq!(got.options.theme, Theme::Dark, "the rest stays");
    assert_eq!(
        got.highlight.target,
        Highlighted::Categories(vec!["COGS".into()])
    );
    assert_eq!(got.highlight.muted, solid(0x80, 0x80, 0x80));
    // A waterfall's refusal names each step once, not its rows and steps both.
    let typo =
        json!({ "node": c.to_wire(), "highlight": { "target": { "Categories": ["Nope"] } } });
    let why = refused_why(&doc, &mut ids, "set_chart", typo);
    assert_eq!(why.matches("`COGS`").count(), 1, "{why}");
}

/// A chart style written as a value reads its options as `set_chart` does: a
/// bare `padding` is the chart's own number, not a frame's four sides, and
/// colours and words take their short forms.
/// flip: `loosen_model` loosening a style's `chart` as a layer's fields → fails
/// at the `add_style`.
#[test]
fn a_chart_style_value_takes_chart_short_forms() {
    use mastik_core::chart::Theme;
    let (mut doc, mut ids, _) = blank();
    let script = json!([{ "verb": "add_style", "args": { "name": "Report",
        "value": { "chart": { "padding": 16, "theme": "dark", "below_zero": "#c0392b" } } } }]);
    verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let s = doc.styles().iter().find(|s| s.name == "Report").unwrap();
    let mastik_core::style::StyleValue::Chart(o) = &s.value else {
        panic!("{:?}", s.value)
    };
    assert_eq!(o.padding, 16.0);
    assert_eq!(o.theme, Theme::Dark);
    assert_eq!(
        o.below_zero,
        Some(Brush::Solid(Color::from_rgb8(0xc0, 0x39, 0x2b)).into())
    );
}

/// A chart style written wrong is refused with a chart's form: the fields a
/// chart's options have, and a chart look as the example, never a fills style.
/// flip: `step_key` leaving a variant unnamed → fails at "lists the chart's
/// fields"; the `chart_look_example` arm in `explain` → fails at "a style holds no
/// stacking".
#[test]
fn a_chart_style_written_wrong_is_shown_a_charts_form() {
    let (doc, mut ids, _) = blank();
    let why = |ids: &mut IdSource, value: Value| {
        refused_why(&doc, ids, "add_style", json!({ "value": value }))
    };
    let field = why(&mut ids, json!({ "chart": { "colour": "#ff0000" } }));
    assert!(
        field.contains("`legend`, `palette`"),
        "lists the chart's fields: {field}"
    );
    let word = why(
        &mut ids,
        json!({ "chart": { "legend": { "position": "Under" } } }),
    );
    assert!(
        word.contains("for example `{\"bars\""),
        "a chart look: {word}"
    );
    assert!(
        !word.contains("stacking"),
        "a style holds no stacking: {word}"
    );
}

/// `set_chart` switching to or from a Sankey re-reads the mapping off the
/// table's columns, as the Chart card does (`Chart::with_kind`).
/// flip: the verb assigning `chart.kind` alone → fails at "a column chart maps
/// a category and series".
#[test]
fn set_chart_rereads_the_mapping_across_a_sankey() {
    use mastik_core::chart::{ChartKind, ColumnId};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "sankey" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "kind": "column" }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(got.kind, ChartKind::Column);
    assert_eq!(
        (got.mapping.category, got.mapping.series.as_slice()),
        (Some(ColumnId(0)), &[ColumnId(2)][..]),
        "a column chart maps a category and series"
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "kind": "sankey" }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(
        (got.mapping.from, got.mapping.to, got.mapping.value),
        (Some(ColumnId(0)), Some(ColumnId(1)), Some(ColumnId(2))),
        "a Sankey maps its flows"
    );
}

/// A null in `set_chart`'s options resets the key to the chart's default, not
/// to the default of the struct holding it: the value axis's line and the
/// category axis's gridlines start off.
/// flip: `patched` removing a nulled key → fails at "the value axis's line".
#[test]
fn set_chart_null_resets_to_the_charts_default() {
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": {
            "value_axis": { "line": true }, "category_axis": { "grid": { "show": true } } } }),
    );
    let set = chart_of(&doc, c).options;
    assert!(
        set.value_axis.line && set.category_axis.grid.show,
        "the fixture set both"
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "options": {
            "value_axis": { "line": null }, "category_axis": { "grid": { "show": null } } } }),
    );
    let got = chart_of(&doc, c).options;
    assert!(!got.value_axis.line, "the value axis's line");
    assert!(
        !got.category_axis.grid.show,
        "the category axis's gridlines"
    );
}

/// `set_chart`'s options bind a colour that was plain, a palette picked with its
/// *From variables* group in one patch keeps the group, and `colours` takes a
/// null to put a series back on the palette.
/// flip: `patched` merging one variant over another → the bound write is
/// refused as no brush; `chart_set` letting `with_palette` clear the group →
/// fails at "the group kept".
#[test]
fn set_chart_rebinds_a_colour_keeps_a_group_and_unsets_a_series() {
    use mastik_core::BrushSource;
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let made = script(
        &mut doc,
        &mut ids,
        json!([{ "verb": "add_variable", "args": { "kind": "color", "name": "brand",
            "value": { "color": "#0e9f6e" } } }]),
    );
    let brand = made[0][0].clone();
    let set = |doc: &mut Document, ids: &mut IdSource, args: Value| {
        let mut args = args;
        args["node"] = json!(c.to_wire());
        run(doc, ids, "set_chart", args);
    };
    set(
        &mut doc,
        &mut ids,
        json!({ "options": { "below_zero": "#ff0000" } }),
    );
    set(
        &mut doc,
        &mut ids,
        json!({ "options": { "below_zero": { "var": brand } } }),
    );
    assert!(
        matches!(
            chart_of(&doc, c).options.below_zero,
            Some(BrushSource::Bound { .. })
        ),
        "bound over a plain colour"
    );
    set(
        &mut doc,
        &mut ids,
        json!({ "options": { "palette": "Cool", "palette_group": [{ "var": brand }] } }),
    );
    let o = chart_of(&doc, c).options;
    assert_eq!(o.palette, mastik_core::chart::Palette::Cool);
    assert_eq!(o.palette_group.len(), 1, "the group kept");

    let chart = chart_of(&doc, c);
    let name = chart
        .table
        .column(chart.mapping.series[0])
        .unwrap()
        .name
        .clone();
    set(
        &mut doc,
        &mut ids,
        json!({ "colours": { name.clone(): "#ff0000" } }),
    );
    set(&mut doc, &mut ids, json!({ "colours": { name: null } }));
    assert!(
        chart_of(&doc, c).series.iter().all(|s| s.fill.is_none()),
        "back on the palette"
    );
}

/// `set_chart`'s `series` dashes, marks and hides a series by name, words in any
/// case, a null point back to the chart's; the defaults written to a series
/// with no style add none; an unknown series, field or word is refused as
/// `series`' fault.
/// flip: `chart_series_style` pushing a style the patch left at the defaults →
/// fails at "no style for the defaults".
#[test]
fn set_chart_series_dashes_marks_and_hides() {
    use mastik_core::chart::{Dash, PointShape};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "line" }),
    )[0];
    let chart = chart_of(&doc, c);
    let [first, second, ..] = chart.mapping.series[..] else {
        panic!("the sample has two series")
    };
    let name = |col| chart.table.column(col).unwrap().name.clone();
    let style = |doc: &Document, col| {
        chart_of(doc, c)
            .series
            .into_iter()
            .find(|s| s.column == col)
    };
    assert!(
        style(&doc, second).is_none(),
        "the fixture's second is unstyled"
    );
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "series": {
            name(first): { "dash": "dashed", "point": "SQUARE", "visible": false },
            name(second): { "dash": "Solid", "point": null, "visible": true } } }),
    );
    let s = style(&doc, first).unwrap();
    assert_eq!(
        (s.dash, s.point, s.visible),
        (Dash::Dashed, Some(PointShape::Square), false)
    );
    assert!(style(&doc, second).is_none(), "no style for the defaults");
    run(
        &mut doc,
        &mut ids,
        "set_chart",
        json!({ "node": c.to_wire(), "series": { name(first): { "point": null } } }),
    );
    let s = style(&doc, first).unwrap();
    assert_eq!((s.dash, s.point), (Dash::Dashed, None), "the rest kept");
    for bad in [
        json!({ "Nope": { "dash": "Dashed" } }),
        json!({ name(first): { "width": 2 } }),
        json!({ name(first): { "dash": "Wavy" } }),
    ] {
        let args = json!({ "node": c.to_wire(), "series": bad });
        assert_eq!(refused_param(&doc, &mut ids, "set_chart", args), "series");
    }
}

/// `set_chart_data` replaces the table, keeping the mapping and series styles of
/// each column whose name survives, and drops the linked file.
#[test]
fn set_chart_data_keeps_the_columns_whose_names_survive() {
    use mastik_core::chart::{ColumnId, DataLink, SeriesStyle};
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    let mut linked = chart_of(&doc, c);
    linked.source = Some(DataLink {
        path: "C:/sales.csv".into(),
        size: 1,
        modified: 1,
        header: None,
    });
    linked.series.push(SeriesStyle {
        column: ColumnId(1),
        fill: Some(mastik_core::Brush::Solid(Color::BLACK).into()),
        visible: true,
        dash: Default::default(),
        point: Default::default(),
    });
    doc.apply(&Transaction(vec![Operation::SetChart {
        id: c,
        chart: Some(Box::new(linked)),
    }]))
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_chart_data",
        json!({
            "node": c.to_wire(),
            "table": {
                "columns": [{ "id": 7, "name": "Revenue" }, { "id": 8, "name": "Category" }],
                "rows": [["5", "Q1"], ["9", "Q2"]],
            },
        }),
    );
    let got = chart_of(&doc, c);
    assert_eq!(got.table.columns[0].id, ColumnId(1), "Revenue keeps its id");
    assert_eq!(got.mapping.category, Some(ColumnId(0)));
    assert_eq!(got.mapping.series, [ColumnId(1)]);
    assert_eq!(got.series.len(), 1, "its colour is kept");
    assert_eq!(got.source, None, "the file no longer is its table");

    let ragged = json!({
        "node": c.to_wire(),
        "table": { "columns": [{ "id": 0, "name": "A" }], "rows": [["1", "2"]] },
    });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_chart_data", ragged),
        "table"
    );
}

/// `flatten_chart` drops the description and leaves the parts where they are;
/// a layer that is not a chart is refused.
#[test]
fn flatten_chart_leaves_the_parts() {
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "area" }),
    )[0];
    Resolved::settled(&mut doc);
    let children = doc.get(c).unwrap().children().to_vec();
    assert!(!children.is_empty(), "the fixture settled");
    run(
        &mut doc,
        &mut ids,
        "flatten_chart",
        json!({ "nodes": [c.to_wire()] }),
    );
    let n = doc.get(c).unwrap();
    assert!(n.chart().is_none());
    assert_eq!(n.children(), children.as_slice());
    let again = json!({ "nodes": [c.to_wire()] });
    assert_eq!(
        refused_param(&doc, &mut ids, "flatten_chart", again),
        "nodes"
    );
}

/// A chart read with `get_tree` inserts back as a chart, its parts generated
/// again, and one bound to a chart style keeps the binding.
///
/// flip: `tree_to` without `collapse_charts` → the insert is refused, its chart
/// style bound to a frame that is no chart.
#[test]
fn a_chart_read_as_a_tree_inserts_back_as_a_chart() {
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "bar" }),
    )[0];
    Resolved::settled(&mut doc);
    run(
        &mut doc,
        &mut ids,
        "add_style",
        json!({ "from": c.to_wire(), "slot": "chart", "name": "Look", "nodes": [c.to_wire()] }),
    );
    assert!(
        doc.get(c).unwrap().styles().chart.is_some(),
        "fixture: bound to a chart style"
    );
    let read = verbs::tree(&doc, c).expect("a tree");
    let back = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    Resolved::settled(&mut doc);
    let copy = doc.get(back).unwrap();
    assert_eq!(
        copy.chart().map(|ch| ch.table.clone()),
        Some(chart_of(&doc, c).table),
        "a chart again"
    );
    assert_eq!(copy.styles().chart, doc.get(c).unwrap().styles().chart);
    assert_eq!(
        copy.children().len(),
        doc.get(c).unwrap().children().len(),
        "its parts made again, none carried as plain layers"
    );
}

/// `flatten_chart` detaches a line's stroke drawing a colour scoped to fills to
/// the colour it drew, whether the scope came before the binding or was
/// narrowed after it, so the commit takes it.
/// flip: `flatten_ops` without its `out_of_scope_ops` → fails at "flatten_chart commits".
#[test]
fn flatten_chart_detaches_a_line_drawing_a_fill_scoped_colour() {
    use mastik_core::chart::PartRole;
    use mastik_core::variable::{Cell, CollectionId, Field, Scope, VarKind, Variable};
    let red = Color::from_rgb8(255, 0, 0);
    let fills = Some(Scope::of([Field::Fill]));
    for narrowed in [false, true] {
        let (mut doc, mut ids, page) = blank();
        let c = run(
            &mut doc,
            &mut ids,
            "insert_chart",
            json!({ "parent": page.to_wire(), "kind": "line" }),
        )[0];
        let (light, var) = (ids.mint_mode(), ids.mint_var());
        let bound = mastik_core::chart::with_variables(&chart_of(&doc, c), &[var]);
        doc.apply(&Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: mastik_core::Mode {
                    id: light,
                    name: "Light".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "brand".into(),
                    kind: VarKind::Color,
                    cells: [(light, Cell::Color(red))].into(),
                    scope: if narrowed { None } else { fills },
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetChart {
                id: c,
                chart: Some(Box::new(bound)),
            },
        ]))
        .expect("a colour binds the chart");
        Resolved::settled(&mut doc);
        if narrowed {
            let ops = mastik_core::variable::scope_ops(&doc, var, fills);
            doc.apply(&Transaction(ops)).expect("the scope narrows");
        }
        let line = chart_of(&doc, c)
            .parts
            .iter()
            .find(|(k, _)| k.role == PartRole::Line)
            .map(|(_, id)| *id)
            .expect("a line part");
        let stroke = |doc: &Document| doc.get(line).unwrap().paint().strokes[0].brush.clone();
        assert_eq!(stroke(&doc).var(), Some(var), "the line draws the binding");
        run(
            &mut doc,
            &mut ids,
            "flatten_chart",
            json!({ "nodes": [c.to_wire()] }),
        );
        assert_eq!(
            stroke(&doc).literal().cloned(),
            Some(Brush::Solid(red)),
            "narrowed {narrowed}: the line holds the colour it drew"
        );
    }
}

/// A verb writing a chart's part answers its edit, and the commit refuses it with
/// the chart's sentence; the chart's own verbs reach the part instead.
#[test]
fn a_part_edited_by_a_verb_is_refused_at_the_commit() {
    let (mut doc, mut ids, page) = blank();
    let c = run(
        &mut doc,
        &mut ids,
        "insert_chart",
        json!({ "parent": page.to_wire(), "kind": "column" }),
    )[0];
    Resolved::settled(&mut doc);
    let (_, bar) = *chart_of(&doc, c)
        .parts
        .iter()
        .find(|(k, _)| k.role == mastik_core::chart::PartRole::Bar)
        .unwrap();
    for (verb, args) in [
        (
            "set_fills",
            json!({ "nodes": [bar.to_wire()], "fills": [] }),
        ),
        ("set_name", json!({ "node": bar.to_wire(), "name": "Mine" })),
        ("delete_node", json!({ "nodes": [bar.to_wire()] })),
    ] {
        let done = answer(&doc, &mut ids, verb, args).unwrap_or_else(|e| panic!("{verb}: {e}"));
        let err = doc.apply(&done.tx).expect_err(verb);
        assert_eq!(
            err.to_string(),
            "Part of a chart — edit the chart, or flatten it first",
            "{verb}"
        );
    }
}

/// Two rectangles on the page, `a` (40 × 20) at the origin and `b` (20 × 40) at
/// `(x, y)`; answers both.
fn two_rects(
    doc: &mut Document,
    ids: &mut IdSource,
    page: NodeId,
    x: f64,
    y: f64,
) -> (NodeId, NodeId) {
    let p = page.to_wire();
    let a = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": p, "kind": rect(40.0, 20.0), "name": "A" }),
    )[0];
    let b = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": p, "kind": rect(20.0, 40.0), "name": "B", "transform": Affine::translate((x, y)) }),
    )[0];
    (a, b)
}

/// `frame` wraps layers in a frame sized to them; `outline_shape` makes a
/// rectangle a path; `outline_stroke` refuses a layer with no stroke and outlines
/// one with a stroke; `outline_text` refuses a layer that is not text.
///
/// flip: `outline_stroke` without its `can_outline_stroke` check → fails at
/// "no stroke is refused", since the builder refuses as `Refused`, not `Nothing`.
#[test]
fn frame_and_the_outlines_rebuild_layers() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 60.0, 0.0);
    let f = run(
        &mut doc,
        &mut ids,
        "frame",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    assert!(matches!(
        doc.get(f).unwrap().kind(),
        NodeKind::Artboard { .. }
    ));
    assert_eq!(doc.get(a).unwrap().parent(), Some(f));
    let bounds = Resolved::rebuild(&doc).world_bounds(f).unwrap();
    assert_eq!((bounds.width(), bounds.height()), (80.0, 40.0));

    let path = run(
        &mut doc,
        &mut ids,
        "outline_shape",
        json!({ "node": a.to_wire() }),
    )[0];
    assert!(matches!(
        doc.get(path).unwrap().kind(),
        NodeKind::Path { .. }
    ));

    let bare = answer(
        &doc,
        &mut ids,
        "outline_stroke",
        json!({ "node": b.to_wire() }),
    );
    assert!(
        matches!(bare, Err(VerbError::Nothing(_))),
        "no stroke is refused: {bare:?}"
    );
    let strokes = verbs::example("[Stroke]").unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({ "nodes": [b.to_wire()], "strokes": strokes }),
    );
    let made = run(
        &mut doc,
        &mut ids,
        "outline_stroke",
        json!({ "node": b.to_wire() }),
    );
    assert_eq!(made.len(), 1);
    assert!(
        doc.get(made[0]).unwrap().paint().strokes.is_empty(),
        "the stroke became a fill"
    );

    let not_text = answer(
        &doc,
        &mut ids,
        "outline_text",
        json!({ "node": path.to_wire() }),
    );
    assert!(not_text.is_err(), "a path is no text");
}

/// `divide` cuts two crossing rectangles into their four faces in a group,
/// and refuses two that do not touch.
///
/// flip: `divide` answering the first source rather than the group → fails at
/// "a group of faces".
#[test]
fn divide_cuts_overlapping_shapes_into_faces() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 400.0, 400.0);
    let apart = answer(
        &doc,
        &mut ids,
        "divide",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    );
    assert!(matches!(apart, Err(VerbError::Nothing(_))), "{apart:?}");

    let (c, d) = two_rects(&mut doc, &mut ids, page, 10.0, 0.0);
    let g = run(
        &mut doc,
        &mut ids,
        "divide",
        json!({ "nodes": [c.to_wire(), d.to_wire()] }),
    )[0];
    let group = doc.get(g).unwrap();
    assert!(matches!(group.kind(), NodeKind::Group), "a group of faces");
    assert_eq!(
        group.children().len(),
        4,
        "A's two sides, the overlap, B's foot"
    );
    assert!(
        doc.get(c).is_none() && doc.get(d).is_none(),
        "the sources go"
    );
}

/// `blend_shapes` puts its steps between two shapes in a new group, and refuses
/// a step count out of range.
#[test]
fn blend_shapes_steps_between_two() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 200.0, 0.0);
    let pair = json!([a.to_wire(), b.to_wire()]);
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "blend_shapes",
            json!({ "nodes": pair, "steps": 0 })
        ),
        "steps"
    );
    let g = run(
        &mut doc,
        &mut ids,
        "blend_shapes",
        json!({ "nodes": pair, "steps": 3 }),
    )[0];
    assert_eq!(
        doc.get(g).unwrap().children().len(),
        5,
        "the two and three steps"
    );
}

/// `blend_shapes` follows the path named as `spine`, or the path selected with
/// the two, and turns the steps with it under `turn`.
///
/// flip: `blend_shapes` ignoring `spine` → fails at "B on the spine's end".
#[test]
fn blend_shapes_follows_a_spine_and_turns_with_it() {
    use mastik_core::kurbo::{BezPath, Point};
    for named in [true, false] {
        let (mut doc, mut ids, page) = blank();
        let (a, b) = two_rects(&mut doc, &mut ids, page, 200.0, 0.0);
        let spine = ids.mint();
        let mut path = BezPath::new();
        path.move_to((0.0, 300.0));
        path.line_to((300.0, 300.0));
        path.line_to((300.0, 600.0));
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: spine,
            parent: page,
            index: 2,
            kind: NodeKind::Path {
                path,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: None,
            name: None,
        }]))
        .unwrap();
        let args = match named {
            true => {
                json!({ "nodes": [a.to_wire(), b.to_wire()], "spine": spine.to_wire(), "turn": true })
            }
            false => json!({ "nodes": [a.to_wire(), b.to_wire(), spine.to_wire()], "turn": true }),
        };
        let g = run(&mut doc, &mut ids, "blend_shapes", args)[0];
        let res = Resolved::rebuild(&doc);
        let centre = res.world_bounds(b).unwrap().center();
        assert!(
            centre.distance(Point::new(300.0, 600.0)) < 1e-3,
            "B on the spine's end ({named}): {centre:?}"
        );
        let c = res.world_transform(b).unwrap().as_coeffs();
        assert!(
            (c[1].atan2(c[0]).to_degrees() - 90.0).abs() < 1e-6,
            "and turned a quarter"
        );
        assert_eq!(doc.get(page).unwrap().children(), &[g, spine]);
    }
}

/// `apply_brush` bends or scatters the brush along the path into a group in the
/// path's place, keeping the path hidden under `keep_path`, and refuses a width
/// out of range and a brush that is the path.
/// flip: `apply_brush` ignoring `keep_path` → fails at "the path kept".
#[test]
fn apply_brush_bakes_into_a_group() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 200.0, 0.0);
    let args = |extra: Value| {
        let mut v = json!({ "path": a.to_wire(), "brush": b.to_wire() });
        v.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        v
    };
    assert_eq!(
        refused_param(&doc, &mut ids, "apply_brush", args(json!({ "width": 0 }))),
        "width"
    );
    assert!(matches!(
        answer(
            &doc,
            &mut ids,
            "apply_brush",
            json!({ "path": a.to_wire(), "brush": a.to_wire() })
        ),
        Err(VerbError::Nothing(
            "A brush can't be the path it runs along"
        ))
    ));
    let g = run(
        &mut doc,
        &mut ids,
        "apply_brush",
        args(json!({ "mode": "scatter", "spacing": 1.0, "keep_path": true, "bake": true })),
    )[0];
    let group = doc.get(g).unwrap();
    assert_eq!(group.name(), "Brushed · B");
    assert_eq!(group.children()[0], a, "the path kept");
    assert!(group.children().len() > 2, "copies round the rectangle");
    assert_eq!(doc.get(page).unwrap().children(), &[g, b]);
}

/// `apply_brush` links a live brush unless told to bake; `get_node`'s brush
/// goes back through `set_brush`, and `remove_brush` drops it.
#[test]
fn apply_brush_links_a_live_brush() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 200.0, 0.0);
    let made = run(
        &mut doc,
        &mut ids,
        "apply_brush",
        json!({ "path": a.to_wire(), "brush": b.to_wire(), "mode": "scatter", "seed": 4 }),
    );
    assert!(made.is_empty(), "a live brush makes no layer");
    assert_eq!(doc.get(page).unwrap().children(), &[a, b], "the path stays");
    let link = doc.get(a).and_then(|n| n.brush()).expect("linked");
    assert_eq!(link.of, b);
    // The reported form, written back with the brush hidden.
    let mut v = verbs::brush_value(&link);
    let m = v.as_object_mut().unwrap();
    let of = m.remove("of").unwrap();
    m.insert("brush".into(), of);
    m.insert("node".into(), json!(a.to_wire()));
    m.insert("visible".into(), json!(false));
    run(&mut doc, &mut ids, "set_brush", v);
    let back = doc.get(a).and_then(|n| n.brush()).expect("still linked");
    assert_eq!(back.mode, link.mode, "the options round-trip");
    assert!(!back.visible);
    run(
        &mut doc,
        &mut ids,
        "remove_brush",
        json!({ "nodes": [a.to_wire()] }),
    );
    assert!(doc.get(a).and_then(|n| n.brush()).is_none());
}

/// `bake_brush` turns a live brush into layers once, even when the layer is
/// named twice, and refuses a layer with no live brush.
/// flip: `bake_brush` without its de-duplication → `run` panics at the commit.
#[test]
fn bake_brush_bakes_a_layer_once_and_refuses_an_unbrushed_one() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 200.0, 0.0);
    let args = json!({ "nodes": [a.to_wire()] });
    assert_eq!(refused_param(&doc, &mut ids, "bake_brush", args), "nodes");
    run(
        &mut doc,
        &mut ids,
        "apply_brush",
        json!({ "path": a.to_wire(), "brush": b.to_wire(), "mode": "scatter", "seed": 4 }),
    );
    let made = run(
        &mut doc,
        &mut ids,
        "bake_brush",
        json!({ "nodes": [a.to_wire(), a.to_wire()] }),
    );
    assert_eq!(made.len(), 1, "one group of baked copies");
    assert!(
        doc.get(a).is_none_or(|n| n.brush().is_none()),
        "no live brush is left"
    );
}

/// A live-brushed path read with `get_tree` inserts back, drawn by the copy of
/// its brush, with its options.
///
/// flip: `tree_ops` skipping `tree.brush` → fails at "linked to the new brush".
#[test]
fn a_live_brushed_tree_inserts_back() {
    let (mut doc, mut ids, page) = blank();
    let board = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(400.0, 200.0), "name": "Board" }),
    )[0];
    let (a, b) = two_rects(&mut doc, &mut ids, board, 200.0, 0.0);
    run(
        &mut doc,
        &mut ids,
        "apply_brush",
        json!({ "path": a.to_wire(), "brush": b.to_wire(), "mode": "scatter", "seed": 4 }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_brush",
        json!({ "node": a.to_wire(), "brush": b.to_wire(), "mode": "scatter", "seed": 4, "visible": false }),
    );
    let link = doc.get(a).and_then(|n| n.brush()).expect("fixture: linked");
    let read = verbs::tree(&doc, board).expect("the board");
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    let kids = doc.get(copy).unwrap().children().to_vec();
    let back = doc.get(kids[0]).and_then(|n| n.brush());
    assert_eq!(back.map(|l| l.of), Some(kids[1]), "linked to the new brush");
    let back = back.unwrap();
    assert_eq!(back.mode, link.mode, "its options");
    assert!(!back.visible, "still hidden");
}

/// `tidy_up` evens the gaps of a row, then answers that the row is tidy.
///
/// flip: `tidy_up` answering an empty edit as done → fails at "already tidy".
#[test]
fn tidy_up_evens_a_row_once() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let row: Vec<NodeId> = [0.0, 50.0, 130.0]
        .into_iter()
        .map(|x| {
            run(
                &mut doc,
                &mut ids,
                "create_node",
                json!({ "parent": p, "kind": rect(20.0, 20.0), "transform": Affine::translate((x, 0.0)) }),
            )[0]
        })
        .collect();
    let wires: Vec<String> = row.iter().map(|i| i.to_wire()).collect();
    run(&mut doc, &mut ids, "tidy_up", json!({ "nodes": wires }));
    let res = Resolved::rebuild(&doc);
    let x: Vec<f64> = row
        .iter()
        .map(|i| res.world_bounds(*i).unwrap().x0)
        .collect();
    assert!(
        ((x[1] - x[0]) - (x[2] - x[1])).abs() < 1e-6,
        "even gaps: {x:?}"
    );
    let again = answer(&doc, &mut ids, "tidy_up", json!({ "nodes": wires }));
    assert!(
        matches!(again, Err(VerbError::Unchanged("already tidy"))),
        "{again:?}"
    );
}

/// `slice` adds a slice over its layers' bounds and refuses to slice a slice.
#[test]
fn slice_fits_its_layers_and_skips_a_slice() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 60.0, 0.0);
    let s = run(
        &mut doc,
        &mut ids,
        "slice",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    assert!(matches!(doc.get(s).unwrap().kind(), NodeKind::Slice { .. }));
    let r = Resolved::rebuild(&doc).world_bounds(s).unwrap();
    assert_eq!((r.width(), r.height()), (80.0, 40.0));
    let again = answer(&doc, &mut ids, "slice", json!({ "nodes": [s.to_wire()] }));
    assert!(matches!(again, Err(VerbError::Nothing(_))), "{again:?}");
}

/// `push_to_main` writes an instance's overridden fill into its main, and
/// refuses a layer in no instance.
///
/// flip: `push_to_main` pushing `Kind::Order` for every scope → fails at "the
/// main took the fill".
#[test]
fn push_to_main_writes_an_override_into_the_main() {
    let (mut doc, mut ids, page) = blank();
    let (card, inner) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": page.to_wire() }),
    )[0];
    let copy = doc.get(inst).unwrap().children()[0];
    let red = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::from_rgb8(200, 0, 0)).into(),
        visible: true,
    }])
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [copy.to_wire()], "fills": red }),
    );
    assert!(
        doc.get(inner).unwrap().paint().fills.is_empty(),
        "fixture: the main is bare"
    );
    run(
        &mut doc,
        &mut ids,
        "push_to_main",
        json!({ "node": copy.to_wire() }),
    );
    assert_eq!(
        doc.get(inner).unwrap().paint().fills.len(),
        1,
        "the main took the fill"
    );

    let loose = answer(
        &doc,
        &mut ids,
        "push_to_main",
        json!({ "node": card.to_wire() }),
    );
    assert!(matches!(loose, Err(VerbError::Nothing(_))), "{loose:?}");
}

/// `add_variant` grows a set by one main, clear of the variants there;
/// `duplicate_as_component` copies a main as a new main, not an instance, and a
/// layer holding a main with a new main in it.
///
/// flip: `add_variant` placing the copy below its source → fails at "the copy
/// covers no variant"; `duplicate` without its main note → fails at "the
/// duplicate's note".
#[test]
fn add_variant_and_duplicate_as_component_make_mains() {
    let (mut doc, mut ids, page) = blank();
    let (a, _) = main_component(&mut doc, &mut ids, page, "On", 100.0);
    let (b, _) = main_component(&mut doc, &mut ids, page, "Off", 100.0);
    let set = run(
        &mut doc,
        &mut ids,
        "combine_as_variants",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    let new = run(
        &mut doc,
        &mut ids,
        "add_variant",
        json!({ "node": set.to_wire() }),
    )[0];
    assert!(doc.get(new).unwrap().component());
    assert_eq!(doc.get(set).unwrap().children().len(), 3);
    // A copy of the first variant lands clear of every other one.
    let first = run(
        &mut doc,
        &mut ids,
        "add_variant",
        json!({ "node": a.to_wire() }),
    )[0];
    let res = Resolved::rebuild(&doc);
    let at = res.world_bounds(first).unwrap();
    for v in doc
        .get(set)
        .unwrap()
        .children()
        .iter()
        .filter(|v| **v != first)
    {
        let other = res.world_bounds(*v).unwrap();
        assert!(
            at.intersect(other).area() <= 0.0,
            "the copy covers no variant: {at:?} over {other:?}"
        );
    }
    // A main's plain copy is an instance, and its answer says what copies a main.
    let said = answer(
        &doc,
        &mut ids,
        "duplicate",
        json!({ "nodes": [a.to_wire()] }),
    )
    .unwrap()
    .said
    .unwrap_or_default();
    assert!(said.contains("add_variant"), "the duplicate's note: {said}");
    let (lone, _) = main_component(&mut doc, &mut ids, page, "Lone", 50.0);
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "add_variant",
            json!({ "node": lone.to_wire() })
        ),
        "node",
        "a main in no set"
    );

    let copy = run(
        &mut doc,
        &mut ids,
        "duplicate_as_component",
        json!({ "node": lone.to_wire(), "dx": 80 }),
    )[0];
    let node = doc.get(copy).unwrap();
    assert!(
        node.component() && node.link().is_none(),
        "a main, not an instance"
    );
    assert_ne!(copy, lone);

    // A layer holding a main copies with a new main in it; one holding none is refused.
    let sheet = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [lone.to_wire()] }),
    )[0];
    let copy = run(
        &mut doc,
        &mut ids,
        "duplicate_as_component",
        json!({ "node": sheet.to_wire() }),
    )[0];
    let inside = doc.get(copy).unwrap().children()[0];
    assert!(doc.get(inside).unwrap().component(), "a new main inside");
    assert_eq!(doc.get(inside).unwrap().link(), None);
    let leaf = doc.get(lone).unwrap().children()[0];
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "duplicate_as_component",
            json!({ "node": leaf.to_wire() })
        ),
        "node",
        "a layer holding no main"
    );
}

/// `import_svg` reads markup into one group placed at `x`/`y`, named as asked,
/// says what it left out, and refuses markup that draws nothing.
///
/// flip: `import_svg` leaving the root's transform alone → fails at "placed".
#[test]
fn import_svg_reads_markup_into_a_placed_group() {
    let (mut doc, mut ids, page) = blank();
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10"><rect width="10" height="10" fill="red"/><blink/></svg>"#;
    let args = json!({ "parent": page.to_wire(), "svg": svg, "x": 100, "y": 50, "name": "Icon" });
    let done = answer(&doc, &mut ids, "import_svg", args.clone()).unwrap();
    assert!(
        done.said.as_deref().is_some_and(|s| s.contains("blink")),
        "{:?}",
        done.said
    );
    let g = run(&mut doc, &mut ids, "import_svg", args)[0];
    assert_eq!(doc.get(g).unwrap().name(), "Icon");
    let r = Resolved::rebuild(&doc).world_bounds(g).unwrap();
    assert_eq!((r.x0, r.y0), (100.0, 50.0), "placed");

    let empty = answer(
        &doc,
        &mut ids,
        "import_svg",
        json!({ "parent": page.to_wire(), "svg": "<svg xmlns=\"http://www.w3.org/2000/svg\"/>" }),
    );
    assert!(matches!(empty, Err(VerbError::Nothing(_))), "{empty:?}");
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "import_svg",
            json!({ "parent": page.to_wire(), "svg": "<html/>" })
        ),
        "svg"
    );
}

/// An icon drawn at 22 px on a 256 `viewBox`, imported into a flex row, is laid
/// out as the 22 px it draws: after the row's padding and its first item, inside
/// the row.
///
/// flip: `svg_in::import` leaving the `viewBox` scale in the root's transform →
/// fails at "laid out at its drawn size".
#[test]
fn an_icon_imported_into_a_flex_row_is_laid_out_at_its_drawn_size() {
    let (mut doc, mut ids, page) = blank();
    let tree = json!({
        "kind": frame(300.0, 60.0),
        "display": { "Flex": { "gap": 8, "padding": 10 } },
        "children": [{ "kind": { "Rect": { "size": { "width": 40, "height": 40 } } } }],
    });
    let row = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    )[0];
    let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22" viewBox="0 0 256 256"><rect width="256" height="256" fill="black"/></svg>"#;
    let icon = run(
        &mut doc,
        &mut ids,
        "import_svg",
        json!({ "parent": row.to_wire(), "svg": svg }),
    )[0];
    let res = Resolved::rebuild(&doc);
    let (r, outer) = (
        res.world_bounds(icon).unwrap(),
        res.world_bounds(row).unwrap(),
    );
    assert!(
        (r.width() - 22.0).abs() < 1e-6 && (r.x0 - outer.x0 - 58.0).abs() < 1e-6,
        "laid out at its drawn size: {r:?} in {outer:?}"
    );
    assert!(outer.contains_rect(r), "inside the row: {r:?} in {outer:?}");
}

/// `replace_text` rewrites every match in scope, keeps a styled run's styling,
/// leaves a locked layer alone and says so.
///
/// flip: `replace_text` writing through `set_text`'s empty runs → fails at "the
/// run survives".
#[test]
fn replace_text_rewrites_matches_and_keeps_their_styling() {
    let (mut doc, mut ids, page) = blank();
    let p = page.to_wire();
    let a = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": p, "text": "Sign in to Acme" }),
    )[0];
    let b = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": p, "text": "Acme rules" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "style_text",
        json!({ "node": a.to_wire(), "attrs": [{ "Weight": 700 }], "start": 11, "end": 15 }),
    );
    let spans = |doc: &Document| match doc.get(a).unwrap().kind() {
        NodeKind::Text { spans, .. } => spans.as_slice().len(),
        _ => 0,
    };
    assert_eq!(spans(&doc), 1, "fixture: the name is bold");
    run(
        &mut doc,
        &mut ids,
        "set_locked",
        json!({ "nodes": [b.to_wire()], "locked": true }),
    );
    let done = answer(
        &doc,
        &mut ids,
        "replace_text",
        json!({ "find": "acme", "replace": "Mastik" }),
    )
    .unwrap();
    assert_eq!(
        done.said.as_deref(),
        Some(
            "Replaced 1 match in 1 layer; 1 locked, in an instance or filled by a list left alone"
        )
    );
    run(
        &mut doc,
        &mut ids,
        "replace_text",
        json!({ "find": "acme", "replace": "Mastik" }),
    );
    let text = |id: NodeId, doc: &Document| match doc.get(id).unwrap().kind() {
        NodeKind::Text { content, .. } => content.clone(),
        _ => String::new(),
    };
    assert_eq!(text(a, &doc), "Sign in to Mastik");
    assert_eq!(text(b, &doc), "Acme rules", "the locked layer");
    assert_eq!(spans(&doc), 1, "the run survives");
    let none = answer(
        &doc,
        &mut ids,
        "replace_text",
        json!({ "find": "zebra", "replace": "x" }),
    );
    assert!(matches!(none, Err(VerbError::Nothing(_))), "{none:?}");
}

/// `merge_colours` repaints a near-identical colour as the one named, and
/// refuses an `into` no paint uses.
///
/// flip: `merge_colours` merging into the other member rather than `into` →
/// fails at the last assertion: both still match, in the wrong colour.
#[test]
fn merge_colours_repaints_near_identical_colours() {
    let (mut doc, mut ids, page) = blank();
    let (a, b) = two_rects(&mut doc, &mut ids, page, 60.0, 0.0);
    let fill = |r, g, b| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(Color::from_rgb8(r, g, b)).into(),
            visible: true,
        }])
        .unwrap()
    };
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [a.to_wire()], "fills": fill(0x1f, 0x3a, 0x5f) }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [b.to_wire()], "fills": fill(0x20, 0x3b, 0x5e) }),
    );
    let (into, other) = ("#1f3a5fff", "#203b5e");
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "merge_colours",
            json!({ "colours": [into], "into": "#010203" })
        ),
        "into",
        "no paint is this colour"
    );
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "merge_colours",
            json!({ "colours": ["teal-ish"], "into": into })
        ),
        "colours"
    );
    run(
        &mut doc,
        &mut ids,
        "merge_colours",
        json!({ "colours": [other], "into": into }),
    );
    let solid = |id: NodeId| match &doc.get(id).unwrap().paint().fills[0].brush.literal() {
        Some(Brush::Solid(c)) => c.to_rgba8().to_u8_array(),
        _ => [0; 4],
    };
    assert_eq!(solid(a), solid(b), "both take `into`");
    assert_eq!(solid(b), [0x1f, 0x3a, 0x5f, 0xff]);
}

/// `merge_colours` into a colour a variable carries binds the raw paints to that
/// variable, as Colour review's default target does.
///
/// flip: `merge_colours` matching `into` on raw paints alone → fails at the
/// refusal, as no raw paint is that colour.
#[test]
fn merge_colours_into_a_bound_colour_binds_the_raw_paints() {
    let (mut doc, mut ids, _) = blank();
    let blue =
        serde_json::to_value(mastik_core::Cell::Color(Color::from_rgb8(0x33, 0x66, 0xcc))).unwrap();
    let fill = |r, g, b| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(Color::from_rgb8(r, g, b)).into(),
            visible: true,
        }])
        .unwrap()
    };
    let script = json!([
        { "verb": "add_variable", "args": { "kind": "color", "name": "brand/blue", "value": blue }, "as": "c" },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "x" },
        { "verb": "set_fills", "args": { "nodes": ["@x"], "fills": fill(0x33, 0x66, 0xcc) } },
        { "verb": "bind_variable", "args": { "nodes": ["@x"], "field": { "fill": 0 }, "variable": "@c" } },
        { "verb": "create_node", "args": { "parent": "@page", "kind": rect(40.0, 40.0) }, "as": "y" },
        { "verb": "set_fills", "args": { "nodes": ["@y"], "fills": fill(0x34, 0x67, 0xcb) } },
        { "verb": "merge_colours", "args": { "colours": ["#3467cbff"], "into": "#3366ccff" } },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let y = NodeId::from_wire(&made[4][0]).unwrap();
    assert!(
        doc.get(y).unwrap().paint().fills[0].brush.var().is_some(),
        "the raw paint is bound to the variable"
    );
}

/// `set_fills` over several layers writes as the Fill card writes a selection:
/// layers sharing a list keep their own item ids for its rows and share one id
/// for a row added, a group's shapes take it, and differing lists are replaced
/// position by position; an empty group, which takes no paint, is refused.
/// `set_exports` shares one id for a row added over a selection. The text setters
/// take text layers only.
///
/// flip: `set_fills` writing the anchor's ids onto every layer rather than
/// `retarget_fills_all` → fails at "b keeps its own id"; `set_fills` without
/// `painted` → fails at "an empty group takes no paint"; `set_exports` with a
/// `PastTheEnd` per layer → fails at "one id for the added row".
#[test]
fn set_fills_writes_a_selection_as_the_inspector_does() {
    let (mut doc, mut ids, page) = blank();
    let solid = |c: Color| Fill {
        brush: Brush::Solid(c).into(),
        visible: true,
    };
    let fills = |list: &[Fill]| serde_json::to_value(list).unwrap();
    let make = |doc: &mut Document, ids: &mut IdSource| {
        run(
            doc,
            ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
        )[0]
    };
    let (a, b) = (make(&mut doc, &mut ids), make(&mut doc, &mut ids));
    for id in [a, b] {
        run(
            &mut doc,
            &mut ids,
            "set_fills",
            json!({ "nodes": [id.to_wire()], "fills": fills(&[solid(Color::WHITE)]) }),
        );
    }
    let item_ids = |doc: &Document, id: NodeId| -> Vec<_> {
        doc.get(id)
            .unwrap()
            .paint()
            .fills
            .iter()
            .map(|f| f.id)
            .collect()
    };
    let (was_a, was_b) = (item_ids(&doc, a), item_ids(&doc, b));
    assert_ne!(was_a, was_b, "fills added apart have ids of their own");
    let two = fills(&[solid(Color::BLACK), solid(Color::WHITE)]);
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [a.to_wire(), b.to_wire()], "fills": two }),
    );
    let (now_a, now_b) = (item_ids(&doc, a), item_ids(&doc, b));
    assert_eq!(now_a[0], was_a[0], "a keeps its own id");
    assert_eq!(now_b[0], was_b[0], "b keeps its own id");
    assert_eq!(now_a[1], now_b[1], "the added row shares one id");
    assert_eq!(doc.get(b).unwrap().paint().fills.len(), 2);

    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [a.to_wire()] }),
    )[0];
    let red = fills(&[solid(Color::from_rgb8(200, 0, 0))]);
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [g.to_wire(), b.to_wire()], "fills": red }),
    );
    for (id, own) in [(a, now_a[0]), (b, now_b[0])] {
        let f = &doc.get(id).unwrap().paint().fills;
        assert_eq!(f.len(), 1, "a group's shape takes it too");
        assert_eq!(f[0].id, own, "the first row keeps each layer's id");
    }

    let empty = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "kind": "Group" } }),
    )[0];
    let args = json!({ "nodes": [empty.to_wire()], "fills": fills(&[solid(Color::WHITE)]) });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_fills", args),
        "nodes",
        "an empty group takes no paint"
    );

    // A row added over a selection shares one id, as the Export card adds it.
    let spec = verbs::example("[ExportSpec]").unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_exports",
        json!({ "nodes": [a.to_wire(), b.to_wire()], "exports": spec }),
    );
    let export_id = |id: NodeId| doc.get(id).unwrap().exports()[0].id;
    assert_eq!(export_id(a), export_id(b), "one id for the added row");

    let args = json!({ "nodes": [b.to_wire()], "style": serde_json::to_value(mastik_core::TextStyle::default()).unwrap() });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_text_style", args),
        "nodes"
    );
}

/// `verbs::tree` reads a layer back in `insert_subtree`'s shape with what the
/// snapshot leaves out — a hidden fill, the strokes, effects and exports whole, a
/// text's runs, a mask's mode — and a bound width as drawn, so inserting what it
/// read makes a copy drawn the same that reads back the same.
///
/// flip: `tree` keeping visible fills only → fails at "the hidden fill is read";
/// `tree` writing the stored kind → fails at "the bound width as drawn".
#[test]
fn tree_reads_a_layer_back_as_insert_subtree_takes_it() {
    use mastik_core::typography::CharAttr;
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(200.0, 100.0), "name": "Card" }),
    )[0];
    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": f.to_wire(), "text": "Hello world" }),
    )[0];
    let bold = serde_json::to_value(vec![CharAttr::Weight(700)]).unwrap();
    run(
        &mut doc,
        &mut ids,
        "style_text",
        json!({ "node": t.to_wire(), "attrs": bold, "start": 0, "end": 5 }),
    );
    let fills = serde_json::to_value(vec![
        Fill {
            brush: Brush::Solid(Color::WHITE).into(),
            visible: true,
        },
        Fill {
            brush: Brush::Solid(Color::BLACK).into(),
            visible: false,
        },
    ])
    .unwrap();
    let steps = json!([
        { "verb": "set_fills", "args": { "nodes": [f.to_wire()], "fills": fills } },
        { "verb": "set_strokes", "args": { "nodes": [f.to_wire()], "strokes": verbs::example("[Stroke]").unwrap() } },
        { "verb": "set_effects", "args": { "nodes": [f.to_wire()], "effects": verbs::example("[Effect]").unwrap() } },
        { "verb": "set_exports", "args": { "nodes": [f.to_wire()], "exports": verbs::example("[ExportSpec]").unwrap() } },
        { "verb": "create_node", "args": { "parent": f.to_wire(), "kind": rect(10.0, 10.0) }, "as": "m" },
        { "verb": "set_mask", "args": { "nodes": ["@m"], "mask": true, "mode": "luminance" } },
        { "verb": "add_variable", "args": { "kind": "number", "name": "w", "value": { "number": 240.0 } }, "as": "w" },
        { "verb": "bind_variable", "args": { "nodes": [f.to_wire()], "field": { "size": 0 }, "variable": "@w" } },
    ]);
    script(&mut doc, &mut ids, steps);
    let read = verbs::tree(&doc, f).expect("a layer");
    assert_eq!(
        read["kind"]["Artboard"]["size"]["width"],
        json!(0.0),
        "the bound width's placeholder"
    );
    assert_eq!(
        read["bindings"],
        json!([{ "field": { "size": 0 }, "variable": doc.variables().iter().next().unwrap().id }]),
        "beside its binding"
    );
    assert_eq!(
        read["fills"].as_array().map(Vec::len),
        Some(2),
        "the hidden fill is read"
    );
    assert!(read["children"][0]["kind"]["Text"].is_object(), "{read}");
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    assert_eq!(
        verbs::tree(&doc, copy),
        Some(read),
        "the copy reads back the same"
    );
    let drawn = doc.resolved_kind(copy).unwrap();
    assert_eq!(
        drawn.box_size().map(|s| s.width),
        Some(240.0),
        "drawn bound"
    );
    let NodeKind::Text { spans, .. } = doc
        .get(doc.get(copy).unwrap().children()[0])
        .unwrap()
        .kind()
    else {
        unreachable!()
    };
    assert!(!spans.as_slice().is_empty(), "the runs came across");
}

/// The full JSON of a solid colour, as the model writes it.
fn solid(c: Color) -> Value {
    serde_json::to_value(Brush::Solid(c)).unwrap()
}

/// A tree written in the short forms (hex colours, a bare-colour fill, a stroke
/// and a text style without their default fields) makes the layers its full form
/// makes.
///
/// flip: `loosen` leaving a bare-colour fill as it is → fails at the short tree's
/// `insert_subtree` panic.
#[test]
fn short_forms_make_what_full_forms_make() {
    let (mut doc, mut ids, page) = blank();
    let shadow = |color: Value| {
        json!([{ "visible": true, "kind": { "type": "drop_shadow", "color": color,
            "offset": { "x": 0.0, "y": 4.0 }, "blur": 8.0, "spread": 0.0 } }])
    };
    let short = json!({
        "kind": rect(40.0, 20.0),
        "name": "Box",
        "fills": ["#12352a"],
        "strokes": [{ "brush": "#ff7a1a80", "width": 2.0 }],
        "effects": shadow(json!("#00000033")),
        "children": [{ "kind": { "Text": { "content": "Hi", "sizing": "Auto",
            "style": { "font_size": 20.0, "color": "#fff" } } } }],
    });
    let c = |r: u8, g: u8, b: u8, a: u8| Color::from_rgba8(r, g, b, a);
    let full = json!({
        "kind": rect(40.0, 20.0),
        "name": "Box",
        "fills": [{ "brush": solid(c(0x12, 0x35, 0x2a, 255)), "visible": true }],
        "strokes": [{ "brush": solid(c(0xff, 0x7a, 0x1a, 0x80)), "width": 2.0, "visible": true,
            "join": "Miter", "cap": "Butt", "dashes": [], "dash_offset": 0.0 }],
        "effects": shadow(serde_json::to_value(c(0, 0, 0, 0x33)).unwrap()),
        "children": [{ "kind": { "Text": { "content": "Hi", "sizing": "Auto",
            "style": { "font_family": "Inter", "font_size": 20.0, "weight": 400, "italic": false,
                "color": serde_json::to_value(c(255, 255, 255, 255)).unwrap() } } } }],
    });
    let insert = |doc: &mut Document, ids: &mut IdSource, tree: &Value| {
        run(
            doc,
            ids,
            "insert_subtree",
            json!({ "parent": page.to_wire(), "tree": tree }),
        )[0]
    };
    let a = insert(&mut doc, &mut ids, &short);
    let b = insert(&mut doc, &mut ids, &full);
    let read = verbs::tree(&doc, a).unwrap();
    assert_eq!(
        Some(&read),
        verbs::tree(&doc, b).as_ref(),
        "the same layers"
    );
    assert_eq!(read["fills"], json!(["#12352a"]), "read back short: {read}");
    assert_eq!(
        read["strokes"],
        json!([{ "brush": "#ff7a1a80", "width": 2.0, "align": "Center", "miter_limit": 4.0 }]),
        "{read}"
    );
}

/// `tree` writes a colour between two bytes as its nearest hex, and the copy
/// that hex makes reads back as the same tree.
///
/// flip: `nearest_hex` refusing a colour that does not read back exactly → fails
/// at "the nearest byte".
#[test]
fn tree_writes_a_colour_as_its_nearest_hex() {
    let (mut doc, mut ids, page) = blank();
    let between = Color::new([0.123_456_7, 0.5, 0.25, 1.0]);
    let fills = |c: Color| {
        serde_json::to_value(vec![Fill {
            brush: Brush::Solid(c).into(),
            visible: true,
        }])
        .unwrap()
    };
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [r.to_wire()], "fills": fills(between) }),
    );
    let read = verbs::tree(&doc, r).unwrap();
    assert_eq!(read["fills"][0], json!("#1f8040"), "the nearest byte");
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    assert_eq!(
        verbs::tree(&doc, copy),
        Some(read),
        "and reads back the same"
    );
}

/// `like` gives a layer another's text style field by field, under what it
/// writes itself, and its fills.
///
/// flip: `expand_like` skipping the text style → fails at "the size comes from
/// the like".
#[test]
fn like_takes_another_layers_text_style_and_paint() {
    let (mut doc, mut ids, page) = blank();
    let src = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "fills": ["#12352a"],
            "kind": { "Text": { "content": "Title", "sizing": "Auto",
            "style": { "font_size": 48.0, "weight": 800, "letter_spacing": { "Px": -1.4 } } } } } }),
    )[0];
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "like": src.to_wire(),
            "kind": { "Text": { "content": "Another", "sizing": "Auto",
            "style": { "weight": 600 } } } } }),
    )[0];
    let read = verbs::tree(&doc, copy).unwrap();
    let style = &read["kind"]["Text"]["style"];
    assert_eq!(
        style["font_size"],
        json!(48.0),
        "the size comes from the like"
    );
    assert_eq!(style["weight"], json!(600), "its own weight wins");
    assert_eq!(style["letter_spacing"], json!("-1.4px"), "{read}");
    assert_eq!(read["fills"], json!(["#12352a"]), "and the fills");
    assert!(
        refused_param(
            &doc,
            &mut ids,
            "insert_subtree",
            json!({ "parent": page.to_wire(), "tree": { "like": "zz", "kind": rect(1.0, 1.0) } }),
        ) == "tree"
    );

    // The text kind written in lower case is a text all the same.
    // flip: `expand_like` reading only the key `Text` → fails at "lower case".
    let lower = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "like": src.to_wire(),
            "kind": { "text": { "content": "Lower", "sizing": "Auto", "style": {} } } } }),
    )[0];
    let read = verbs::tree(&doc, lower).unwrap();
    assert_eq!(
        read["kind"]["Text"]["style"]["font_size"],
        json!(48.0),
        "lower case: {read}"
    );
}

/// A text that gives its own fills does not take its `like`'s style colour, which
/// would draw over them; one that gives none takes it.
///
/// flip: `expand_like` copying the style's `color` whatever the layer gives →
/// fails at "its own fills are its colour".
#[test]
fn like_leaves_the_style_colour_to_a_text_with_its_own_fills() {
    let (mut doc, mut ids, page) = blank();
    let src = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "kind": { "Text": { "content": "On dark",
            "sizing": "Auto", "style": { "font_size": 16.0, "color": "#ffffff" } } } } }),
    )[0];
    let text = |fills: Option<Value>| {
        let mut t = json!({ "like": src.to_wire(),
            "kind": { "Text": { "content": "Copy", "sizing": "Auto" } } });
        if let Some(f) = fills {
            t["fills"] = f;
        }
        json!({ "parent": page.to_wire(), "tree": t })
    };
    let own = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        text(Some(json!(["#12352a"]))),
    )[0];
    let read = verbs::tree(&doc, own).unwrap();
    let style = &read["kind"]["Text"]["style"];
    assert_eq!(style["font_size"], json!(16.0), "the like still reached it");
    assert!(
        style.get("color").is_none(),
        "its own fills are its colour: {read}"
    );
    assert_eq!(read["fills"], json!(["#12352a"]));
    let bare = run(&mut doc, &mut ids, "insert_subtree", text(None))[0];
    let read = verbs::tree(&doc, bare).unwrap();
    assert_eq!(
        read["kind"]["Text"]["style"]["color"],
        json!("#ffffff"),
        "{read}"
    );
}

/// `like` refuses a sample with nothing to give, naming what it is: a text
/// that names a group, and a shape that names a group with no paint. A filled
/// shape gives a text nothing either, since it has no text style.
///
/// flip: `expand_like` without its text check → fails at "a group gives a text
/// nothing", refused for its paint instead of for being no text.
#[test]
fn like_refuses_a_sample_with_nothing_to_give() {
    let (mut doc, mut ids, page) = blank();
    let filled = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "kind": rect(10.0, 10.0), "fills": ["#ff7a1a"] } }),
    )[0];
    let group = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [filled.to_wire()] }),
    )[0];
    let text = |like: NodeId| {
        json!({ "parent": page.to_wire(), "tree": { "like": like.to_wire(),
            "kind": { "Text": { "content": "Hi", "sizing": "Auto" } } } })
    };
    let mut why = |args: Value| match answer(&doc, &mut ids, "insert_subtree", args) {
        Err(VerbError::Invalid { why, .. }) => why,
        other => panic!("{other:?}"),
    };
    let said = why(text(group));
    assert!(
        said.contains("is a group, not a text"),
        "a group gives a text nothing: {said}"
    );
    assert!(why(text(filled)).contains("is a rectangle, not a text"));
    let said = why(
        json!({ "parent": page.to_wire(), "tree": { "like": group.to_wire(),
        "kind": rect(10.0, 10.0) } }),
    );
    assert!(said.contains("no fill, stroke or effect"), "{said}");
    run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "like": filled.to_wire(), "kind": rect(5.0, 5.0) } }),
    );
}

/// `set_mask` sets a mask's mode with it, and refuses a mode for a layer that
/// stops being one.
///
/// flip: `set_mask` dropping its `SetMaskMode` → fails at "alpha".
#[test]
fn set_mask_sets_the_mode_of_a_mask() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_mask",
        json!({ "nodes": [r.to_wire()], "mask": true, "mode": "alpha" }),
    );
    let n = doc.get(r).unwrap();
    assert!(n.mask());
    assert_eq!(n.mask_mode(), mastik_core::MaskMode::Alpha, "alpha");
    let args = json!({ "nodes": [r.to_wire()], "mask": false, "mode": "shape" });
    assert_eq!(refused_param(&doc, &mut ids, "set_mask", args), "mode");
}

/// `set_mask` inverts a mask and keeps the inversion when not given, and
/// refuses one for a layer that stops being a mask.
///
/// flip: `set_mask` dropping its `SetMaskInverted` → fails at "inverted".
#[test]
fn set_mask_inverts_a_mask() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_mask",
        json!({ "nodes": [r.to_wire()], "mask": true, "inverted": true }),
    );
    assert!(doc.get(r).unwrap().mask_inverted(), "inverted");
    run(
        &mut doc,
        &mut ids,
        "set_mask",
        json!({ "nodes": [r.to_wire()], "mask": true, "mode": "alpha" }),
    );
    assert!(doc.get(r).unwrap().mask_inverted(), "kept unless given");
    let args = json!({ "nodes": [r.to_wire()], "mask": false, "inverted": false });
    assert_eq!(refused_param(&doc, &mut ids, "set_mask", args), "inverted");
}

/// A stroke's ends are written through `set_strokes` like its other fields, a
/// marker in any case, and `verbs::tree` reads them back on the stroke.
#[test]
fn a_strokes_ends_are_set_with_its_other_fields() {
    use mastik_core::Marker;
    let (mut doc, mut ids, page) = blank();
    let line = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": { "Line": { "end": [100.0, 0.0] } } }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({
            "nodes": [line.to_wire()],
            "strokes": [{ "brush": "#000000", "width": 2, "end": "open arrow", "marker_size": 1.5 }],
        }),
    );
    let s = &doc.get(line).unwrap().paint().strokes[0];
    assert_eq!(
        (s.start, s.end, s.marker_size),
        (Marker::None, Marker::OpenArrow, 1.5)
    );
    let shown = verbs::tree(&doc, line)
        .expect("the line's tree")
        .to_string();
    assert!(shown.contains(r#""end":"OpenArrow""#), "{shown}");
}

/// A frame is written as an element its kind offers and, as a link, takes an
/// address; a shape, an element a text takes, a link address on a layer that is
/// no link and an address a link cannot take are refused.
///
/// flip: `set_link` without its element check → fails at "no link yet".
#[test]
fn set_element_and_set_link_write_what_code_export_reads() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 40.0) }),
    )[0];
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_element",
        json!({ "node": f.to_wire(), "element": "nav" }),
    );
    assert_eq!(
        doc.get(f).unwrap().element(),
        Some(mastik_core::element::HtmlElement::Nav)
    );
    for (node, element, param) in [(f, "h1", "element"), (r, "nav", "node")] {
        let args = json!({ "node": node.to_wire(), "element": element });
        assert_eq!(refused_param(&doc, &mut ids, "set_element", args), param);
    }
    let link = |href: &str| json!({ "node": f.to_wire(), "href": href });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_link", link("/about")),
        "node",
        "no link yet"
    );
    run(
        &mut doc,
        &mut ids,
        "set_element",
        json!({ "node": f.to_wire(), "element": "a" }),
    );
    run(&mut doc, &mut ids, "set_link", link(" /about "));
    assert_eq!(doc.get(f).unwrap().href(), "/about");
    assert_eq!(
        refused_param(&doc, &mut ids, "set_link", link("javascript:alert(1)")),
        "href"
    );
    run(
        &mut doc,
        &mut ids,
        "set_element",
        json!({ "node": f.to_wire() }),
    );
    assert_eq!(doc.get(f).unwrap().element(), None, "back to Automatic");

    // A copy takes its element and link from its main, and is refused both.
    // flip: `element_refusal` without its main arm → `refused_param` panics.
    let (card, _) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": card.to_wire(), "parent": page.to_wire() }),
    )[0];
    let args = json!({ "node": inst.to_wire(), "element": "nav" });
    assert_eq!(refused_param(&doc, &mut ids, "set_element", args), "node");
    let args = json!({ "node": inst.to_wire(), "href": "/about" });
    assert_eq!(refused_param(&doc, &mut ids, "set_link", args), "node");
}

/// A main takes a description and a documentation link, a bare host made an
/// https address; a style takes a description; a plain frame, two subjects and a
/// file address are refused.
///
/// flip: `set_doc_link` writing the address as typed → fails at the commit, which
/// refuses a link not in `web_link`'s form.
#[test]
fn descriptions_and_doc_links_are_set() {
    let (mut doc, mut ids, page) = blank();
    let (card, inside) = main_component(&mut doc, &mut ids, page, "Card", 100.0);
    run(
        &mut doc,
        &mut ids,
        "set_description",
        json!({ "node": card.to_wire(), "text": " A card. " }),
    );
    assert_eq!(doc.get(card).unwrap().description(), "A card.");
    run(
        &mut doc,
        &mut ids,
        "set_doc_link",
        json!({ "node": card.to_wire(), "url": "example.com/card" }),
    );
    assert_eq!(
        doc.get(card).unwrap().doc_link(),
        "https://example.com/card"
    );
    let fills = serde_json::to_value(vec![Fill {
        brush: Brush::Solid(Color::WHITE).into(),
        visible: true,
    }])
    .unwrap();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_style", "args": { "value": { "fills": fills } }, "as": "s" },
            { "verb": "set_description", "args": { "style": "@s", "text": "Paper" } },
        ]),
    );
    let style: mastik_core::style::StyleId = serde_json::from_value(json!(made[0][0])).unwrap();
    assert_eq!(doc.styles().get(style).unwrap().description, "Paper");
    for (args, param, verb) in [
        (
            json!({ "node": inside.to_wire(), "text": "x" }),
            "node",
            "set_description",
        ),
        (
            json!({ "node": card.to_wire(), "style": made[0][0], "text": "x" }),
            "node",
            "set_description",
        ),
        (
            json!({ "node": card.to_wire(), "url": "file:///x" }),
            "url",
            "set_doc_link",
        ),
    ] {
        assert_eq!(refused_param(&doc, &mut ids, verb, args), param, "{verb}");
    }
}

/// A group becomes a frame and back, each answering what it became; an empty
/// frame is refused. A frame fits its content once, then says it already fits.
///
/// flip: `fit_to_content` answering nothing to do where `fit_frame` declines →
/// fails at "already fits".
#[test]
fn containers_convert_and_fit_their_content() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({
            "parent": page.to_wire(),
            "kind": rect(10.0, 10.0),
            "transform": Affine::translate((20.0, 30.0)),
        }),
    )[0];
    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [r.to_wire()] }),
    )[0];
    let f = run(
        &mut doc,
        &mut ids,
        "convert_container",
        json!({ "node": g.to_wire() }),
    )[0];
    assert!(matches!(
        doc.get(f).unwrap().kind(),
        NodeKind::Artboard { .. }
    ));
    assert_eq!(doc.get(r).unwrap().parent(), Some(f), "its layers move in");
    let back = run(
        &mut doc,
        &mut ids,
        "convert_container",
        json!({ "node": f.to_wire() }),
    )[0];
    assert!(matches!(doc.get(back).unwrap().kind(), NodeKind::Group));
    let empty = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(50.0, 50.0) }),
    )[0];
    let args = json!({ "node": empty.to_wire() });
    assert_eq!(
        refused_param(&doc, &mut ids, "convert_container", args),
        "node"
    );

    let card = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(300.0, 200.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({
            "parent": card.to_wire(),
            "kind": rect(40.0, 24.0),
            "transform": Affine::translate((16.0, 16.0)),
        }),
    );
    run(
        &mut doc,
        &mut ids,
        "fit_to_content",
        json!({ "node": card.to_wire() }),
    );
    let NodeKind::Artboard { size, .. } = doc.get(card).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!((size.width, size.height), (40.0, 24.0));
    let again = answer(
        &doc,
        &mut ids,
        "fit_to_content",
        json!({ "node": card.to_wire() }),
    );
    assert!(
        matches!(&again, Err(VerbError::Invalid { why, .. }) if why.contains("already fits")),
        "already fits: {again:?}"
    );
}

/// `replace_font` rewrites a layer's family, and refuses a family nothing sets
/// and a family replaced by itself, which would drop its axis settings.
///
/// flip: `replace_font` swapping `from` and `to` → fails at the first call, refused
/// as nothing is set in the new family yet; without its same-family check → fails
/// at "a family is not replaced by itself".
#[test]
fn replace_font_rewrites_a_family_everywhere() {
    let (mut doc, mut ids, page) = blank();
    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": page.to_wire(), "text": "Hi" }),
    )[0];
    let family = |doc: &Document| match doc.get(t).unwrap().kind() {
        NodeKind::Text { style, .. } => style.font_family.clone(),
        _ => unreachable!(),
    };
    let from = family(&doc);
    let args = json!({ "from": from.to_uppercase(), "to": "Test Serif" });
    let said = answer(&doc, &mut ids, "replace_font", args.clone()).map(|d| d.said);
    assert_eq!(
        said.unwrap().as_deref(),
        Some("Now in `Test Serif`: 1 text"),
        "what it changed"
    );
    run(&mut doc, &mut ids, "replace_font", args);
    assert_eq!(family(&doc), "Test Serif");
    let gone = answer(
        &doc,
        &mut ids,
        "replace_font",
        json!({ "from": "Nowhere Sans", "to": "Test Serif" }),
    );
    assert!(matches!(gone, Err(VerbError::Nothing(_))), "{gone:?}");
    let args = json!({ "from": "test serif", "to": "Test Serif" });
    assert_eq!(
        refused_param(&doc, &mut ids, "replace_font", args),
        "to",
        "a family is not replaced by itself"
    );
}

/// Three 10 × 10 rectangles on the page at x 0, 30 and 100, bottom first.
fn three_rects(doc: &mut Document, ids: &mut IdSource, page: NodeId) -> [NodeId; 3] {
    [0.0, 30.0, 100.0].map(|x| {
        run(
            doc,
            ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "x": x, "y": 0 }),
        )[0]
    })
}

fn kids(doc: &Document, id: NodeId) -> Vec<NodeId> {
    doc.get(id).unwrap().children().to_vec()
}

/// `arrange` maps each word to its move, and a move that changes nothing, or a
/// missing layer, is refused rather than answered as done.
/// flip: `arrange` mapping `forward` to `ZMove::Front` → fails at "forward".
#[test]
fn arrange_moves_each_word_and_refuses_a_move_that_does_nothing() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, c] = three_rects(&mut doc, &mut ids, page);
    let mv = |doc: &mut Document, ids: &mut IdSource, id: NodeId, word: &str| {
        run(
            doc,
            ids,
            "arrange",
            json!({ "nodes": [id.to_wire()], "move": word }),
        );
    };
    mv(&mut doc, &mut ids, a, "forward");
    assert_eq!(kids(&doc, page), [b, a, c], "forward");
    mv(&mut doc, &mut ids, a, "front");
    assert_eq!(kids(&doc, page), [b, c, a], "front");
    mv(&mut doc, &mut ids, a, "backward");
    assert_eq!(kids(&doc, page), [b, a, c], "backward");
    mv(&mut doc, &mut ids, c, "back");
    assert_eq!(kids(&doc, page), [c, b, a], "back");
    let top = answer(
        &doc,
        &mut ids,
        "arrange",
        json!({ "nodes": [a.to_wire()], "move": "front" }),
    );
    assert!(
        matches!(top, Err(VerbError::Unchanged(_))),
        "already at the front: {top:?}"
    );
    let missing = json!({ "nodes": ["7e5b:999"], "move": "front" });
    assert!(
        answer(&doc, &mut ids, "arrange", missing).is_err(),
        "a missing layer"
    );
}

/// `reorder` puts a layer at the index given among its siblings.
#[test]
fn reorder_moves_a_layer_to_its_index() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, c] = three_rects(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "reorder",
        json!({ "node": c.to_wire(), "index": 0 }),
    );
    assert_eq!(kids(&doc, page), [c, a, b]);
}

/// `reparent` into a layer's own parent with no index puts it on top, as its doc
/// says; a page is the parent here.
/// flip: `reparent` counting the moving layer among its parent's children → fails at the commit.
#[test]
fn reparent_into_its_own_parent_puts_it_on_top() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, c] = three_rects(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "reparent",
        json!({ "node": a.to_wire(), "parent": page.to_wire() }),
    );
    assert_eq!(kids(&doc, page), [b, c, a]);
    let at_count = json!({ "node": b.to_wire(), "parent": page.to_wire(), "index": 3 });
    run(&mut doc, &mut ids, "reparent", at_count);
    assert_eq!(kids(&doc, page), [c, a, b]);
}

/// `distribute` spaces three layers evenly along each axis, and refuses two,
/// counted as outermost layers.
/// flip: `distribute` mapping `horizontal` to `Axis::Y` → the first call is refused,
/// the three sharing one top; counting the ids as given → fails at "a layer
/// inside another".
#[test]
fn distribute_spaces_three_layers_and_refuses_two() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, c] = three_rects(&mut doc, &mut ids, page);
    let nodes = json!([a.to_wire(), b.to_wire(), c.to_wire()]);
    run(
        &mut doc,
        &mut ids,
        "distribute",
        json!({ "nodes": nodes, "axis": "horizontal" }),
    );
    let res = Resolved::rebuild(&doc);
    assert_eq!(res.world_bounds(b).unwrap().x0, 50.0, "evenly across");
    let again = answer(
        &doc,
        &mut ids,
        "distribute",
        json!({ "nodes": nodes, "axis": "horizontal" }),
    );
    assert!(
        matches!(again, Err(VerbError::Unchanged(_))),
        "already even: {again:?}"
    );
    let two = json!({ "nodes": [a.to_wire(), b.to_wire()], "axis": "vertical" });
    let two = answer(&doc, &mut ids, "distribute", two);
    assert!(
        matches!(two, Err(VerbError::Nothing(_))),
        "two layers: {two:?}"
    );
    // A group named with one of its layers is two layers taking part, not three.
    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    let nested = json!({ "nodes": [g.to_wire(), a.to_wire(), c.to_wire()], "axis": "vertical" });
    let nested = answer(&doc, &mut ids, "distribute", nested);
    assert!(
        matches!(nested, Err(VerbError::Nothing(_))),
        "a layer inside another: {nested:?}"
    );
}

/// `ungroup` lifts a group's children into its parent where they are drawn, and
/// `flatten` bakes layers into one path.
/// flip: `ungroup` not keeping world placement → fails at "where it was drawn".
#[test]
fn ungroup_keeps_where_layers_are_drawn_and_flatten_makes_a_path() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, _] = three_rects(&mut doc, &mut ids, page);
    let g = run(
        &mut doc,
        &mut ids,
        "group",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_transform",
        json!({ "node": g.to_wire(), "transform": [1, 0, 0, 1, 7, 9] }),
    );
    let drawn = Resolved::rebuild(&doc).world_bounds(b).unwrap();
    run(
        &mut doc,
        &mut ids,
        "ungroup",
        json!({ "nodes": [g.to_wire()] }),
    );
    assert!(doc.get(g).is_none(), "the group went");
    assert_eq!(doc.get(b).unwrap().parent(), Some(page));
    assert_eq!(
        Resolved::rebuild(&doc).world_bounds(b).unwrap(),
        drawn,
        "where it was drawn"
    );
    let p = run(
        &mut doc,
        &mut ids,
        "flatten",
        json!({ "nodes": [a.to_wire(), b.to_wire()] }),
    )[0];
    assert!(
        matches!(doc.get(p).unwrap().kind(), NodeKind::Path { .. }),
        "a path"
    );
}

/// `delete_node`, `reset_overrides` and `frame` refuse what would write nothing
/// or name a missing layer, rather than answer as done or blame something else.
/// flip: `delete_node` without its loop refusing a missing layer → fails at "a missing layer".
#[test]
fn verbs_that_would_write_nothing_are_refused() {
    let (mut doc, mut ids, page) = blank();
    let [a, ..] = three_rects(&mut doc, &mut ids, page);
    let gone = answer(
        &doc,
        &mut ids,
        "delete_node",
        json!({ "nodes": ["7e5b:999"] }),
    );
    assert!(gone.is_err(), "a missing layer: {gone:?}");
    let frame = answer(
        &doc,
        &mut ids,
        "frame",
        json!({ "nodes": [a.to_wire(), "7e5b:999"] }),
    );
    let said = format!("{frame:?}");
    assert!(
        frame.is_err() && !said.contains("boolean"),
        "a missing member: {said}"
    );
    let (main, _) = main_component(&mut doc, &mut ids, page, "Card", 40.0);
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": page.to_wire() }),
    )[0];
    let reset = answer(
        &doc,
        &mut ids,
        "reset_overrides",
        json!({ "nodes": [inst.to_wire()] }),
    );
    assert!(
        matches!(reset, Err(VerbError::Unchanged(_))),
        "no overrides: {reset:?}"
    );
}

/// `set_mask` on a flex child writes it where it is drawn first, so it does not
/// jump to its stored transform when it leaves the flow.
/// flip: `set_mask` skipping `build::baked` → fails at "stays where it is drawn".
#[test]
fn set_mask_on_a_layout_child_keeps_where_it_is_drawn() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(200.0, 100.0) }),
    )[0];
    let made: Vec<NodeId> = (0..3)
        .map(|_| {
            run(
                &mut doc,
                &mut ids,
                "create_node",
                json!({ "parent": f.to_wire(), "kind": rect(40.0, 40.0) }),
            )[0]
        })
        .collect();
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [f.to_wire()], "display": { "Flex": { "gap": 20, "padding": 10 } } }),
    );
    let mid = made[1];
    let drawn = Resolved::rebuild(&doc).world_bounds(mid).unwrap();
    assert_eq!(drawn.x0, 70.0, "the fixture: laid out by the flex");
    run(
        &mut doc,
        &mut ids,
        "set_mask",
        json!({ "nodes": [mid.to_wire()], "mask": true }),
    );
    assert!(doc.get(mid).unwrap().mask());
    assert_eq!(
        Resolved::rebuild(&doc).world_bounds(mid).unwrap(),
        drawn,
        "stays where it is drawn"
    );
}

/// `set_display` with no display takes the layout away keeping every child
/// where it is drawn, as the panel's *Remove layout* does.
/// flip: `set_display` writing a bare `SetDisplay` → fails at "stays where it
/// is drawn".
#[test]
fn removing_a_layout_keeps_the_children_where_drawn() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(200.0, 100.0) }),
    )[0];
    let made: Vec<NodeId> = (0..3)
        .map(|_| {
            run(
                &mut doc,
                &mut ids,
                "create_node",
                json!({ "parent": f.to_wire(), "kind": rect(40.0, 40.0) }),
            )[0]
        })
        .collect();
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [f.to_wire()], "display": { "Flex": { "gap": 20, "padding": 10 } } }),
    );
    let last = made[2];
    let drawn = Resolved::rebuild(&doc).world_bounds(last).unwrap();
    assert_eq!(drawn.x0, 130.0, "the fixture: laid out by the flex");
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [f.to_wire()] }),
    );
    assert!(doc.get(f).unwrap().display().is_none());
    assert_eq!(
        Resolved::rebuild(&doc).world_bounds(last).unwrap(),
        drawn,
        "stays where it is drawn"
    );
}

/// `replace_text` with no `nodes` leaves a draft page alone, the first one too.
/// flip: `replace_text` searching from `first_page` → fails at "the draft".
#[test]
fn replace_text_skips_draft_pages() {
    let (mut doc, mut ids, draft) = blank();
    let other = run(&mut doc, &mut ids, "add_page", json!({ "name": "Other" }))[0];
    run(
        &mut doc,
        &mut ids,
        "set_page_draft",
        json!({ "page": draft.to_wire(), "draft": true }),
    );
    let text = |doc: &mut Document, ids: &mut IdSource, page: NodeId| {
        run(
            doc,
            ids,
            "create_text",
            json!({ "parent": page.to_wire(), "text": "Foo" }),
        )[0]
    };
    let (in_draft, shown) = (
        text(&mut doc, &mut ids, draft),
        text(&mut doc, &mut ids, other),
    );
    run(
        &mut doc,
        &mut ids,
        "replace_text",
        json!({ "find": "Foo", "replace": "Bar" }),
    );
    let content = |id| match doc.get(id).unwrap().kind() {
        NodeKind::Text { content, .. } => content.clone(),
        _ => unreachable!(),
    };
    assert_eq!(content(shown), "Bar");
    assert_eq!(content(in_draft), "Foo", "the draft");
}

/// Runs given to `set_text_style` and `set_text_spans` count characters, as the
/// snapshot reads them, and are kept as the byte ranges the model holds.
/// flip: `spans_in_bytes` keeping the numbers as bytes → fails at "set_text_style".
#[test]
fn text_runs_are_counted_in_characters() {
    let (mut doc, mut ids, page) = blank();
    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": page.to_wire(), "text": "Café ok" }),
    )[0];
    let bold = json!([{ "start": 5, "end": 7, "attr": { "Weight": 700 } }]);
    let ranges = |doc: &Document| match doc.get(t).unwrap().kind() {
        NodeKind::Text { spans, .. } => spans
            .as_slice()
            .iter()
            .map(|s| (s.start, s.end))
            .collect::<Vec<_>>(),
        _ => unreachable!(),
    };
    run(
        &mut doc,
        &mut ids,
        "set_text_style",
        json!({ "nodes": [t.to_wire()], "style": {}, "spans": bold }),
    );
    assert_eq!(ranges(&doc), [(6, 8)], "set_text_style");
    run(
        &mut doc,
        &mut ids,
        "set_text_spans",
        json!({ "node": t.to_wire(), "spans": [] }),
    );
    assert!(ranges(&doc).is_empty());
    run(
        &mut doc,
        &mut ids,
        "set_text_spans",
        json!({ "node": t.to_wire(), "spans": bold }),
    );
    assert_eq!(ranges(&doc), [(6, 8)], "set_text_spans");
    let past = json!([{ "start": 5, "end": 8, "attr": { "Weight": 700 } }]);
    assert_eq!(
        refused_param(
            &doc,
            &mut ids,
            "set_text_spans",
            json!({ "node": t.to_wire(), "spans": past })
        ),
        "spans"
    );
}

/// `fill_content` writes a text layer named for a kind of content with one.
#[test]
fn fill_content_fills_a_named_text() {
    let (mut doc, mut ids, page) = blank();
    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": page.to_wire(), "text": "Placeholder" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_name",
        json!({ "node": t.to_wire(), "name": "Full name" }),
    );
    run(
        &mut doc,
        &mut ids,
        "fill_content",
        json!({ "nodes": [t.to_wire()], "seed": 3 }),
    );
    let NodeKind::Text { content, .. } = doc.get(t).unwrap().kind() else {
        unreachable!()
    };
    assert!(!content.is_empty() && content != "Placeholder", "{content}");
}

/// `import_svg` says what it approximated, as the app's import does.
/// flip: `import_svg` building `said` from `skipped` alone → fails at "approximated".
#[test]
fn import_svg_says_what_it_approximated() {
    let (doc, mut ids, page) = blank();
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="20"><svg width="10" height="10"><rect width="20" height="20"/></svg></svg>"##;
    let done = answer(
        &doc,
        &mut ids,
        "import_svg",
        json!({ "parent": page.to_wire(), "svg": svg }),
    )
    .unwrap();
    let said = done.said.unwrap_or_default();
    assert!(said.contains("Approximated"), "approximated: {said}");
}

/// `set_layout_grids` completes a grid given in part from a new grid on its
/// axis, `grids_value` reads it back in that short form, and a layer that is no
/// frame or an axis that names neither is refused.
/// flip: `loose::loosen_grid` leaving the fields out → fails at the commit;
/// `loose::grid_axis` reading any other word as the columns → fails at "a word
/// that is no axis".
#[test]
fn layout_grids_are_written_short_and_read_back() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(400.0, 300.0) }),
    )[0];
    let grids = json!([
        { "axis": "columns", "count": 4, "gutter": 24, "color": "#ff000033" },
        { "axis": "Rows" },
    ]);
    run(
        &mut doc,
        &mut ids,
        "set_layout_grids",
        json!({ "nodes": [f.to_wire()], "grids": grids }),
    );
    let stored = doc.get(f).unwrap().grids();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[0].value.count, 4);
    assert_eq!(
        stored[1].value,
        mastik_core::container::grid::LayoutGrid::new(mastik_core::container::grid::GridAxis::Rows)
    );
    let read = verbs::grids_value(stored);
    assert_eq!(
        read,
        json!([
            { "axis": "Columns", "count": 4, "gutter": 24.0, "color": "#ff000033" },
            { "axis": "Rows" },
        ])
    );
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let args = json!({ "nodes": [r.to_wire()], "grids": [] });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_layout_grids", args),
        "nodes"
    );
    // An axis that names neither is refused, not read as the columns.
    let args = json!({ "nodes": [f.to_wire()], "grids": [{ "axis": "horizontal", "count": 8 }] });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_layout_grids", args),
        "grids",
        "a word that is no axis"
    );
    run(
        &mut doc,
        &mut ids,
        "set_layout_grids",
        json!({ "nodes": [f.to_wire()], "grids": [{ "axis": "row", "count": 8 }] }),
    );
    let stored = doc.get(f).unwrap().grids();
    assert_eq!(
        stored[0].value.axis,
        mastik_core::container::grid::GridAxis::Rows
    );
}

/// `set_guides` keeps a listed guide by its id and moves it, adds one with no
/// id, removes the unlisted, and refuses an id that is none of the owner's.
/// flip: `guide_ops` adding a guide for every entry → fails at `run`'s "undo
/// restores", the re-added guides landing in another order.
#[test]
fn set_guides_keeps_adds_and_removes() {
    let (mut doc, mut ids, page) = blank();
    let guides = json!([
        { "axis": "vertical", "position": 100 },
        { "axis": "horizontal", "position": 40 },
    ]);
    let args = json!({ "owner": page.to_wire(), "guides": guides });
    run(&mut doc, &mut ids, "set_guides", args);
    assert_eq!(doc.guides().len(), 2);
    let read = verbs::guides_value(&doc, page);
    let vertical = read
        .iter()
        .find(|g| g["axis"] == "vertical")
        .unwrap()
        .clone();
    let mut kept = vertical.clone();
    kept["position"] = json!(120);
    kept["color"] = json!("#0a84ff");
    let added = json!({ "axis": "horizontal", "position": 10 });
    let args = json!({ "owner": page.to_wire(), "guides": [kept, added] });
    run(&mut doc, &mut ids, "set_guides", args);
    assert_eq!(doc.guides().len(), 2);
    let id = vertical["id"].as_str().unwrap();
    let g = doc
        .guides()
        .iter()
        .find(|g| g.id.to_wire() == id)
        .expect("kept");
    assert_eq!(g.position, 120.0);
    assert!(g.color.is_some());
    assert!(doc.guides().iter().any(|g| g.position == 10.0));
    assert!(!doc.guides().iter().any(|g| g.position == 40.0), "removed");

    let stranger = json!([{ "id": "7e5b:999", "axis": "vertical", "position": 1 }]);
    let args = json!({ "owner": page.to_wire(), "guides": stranger });
    assert_eq!(refused_param(&doc, &mut ids, "set_guides", args), "guides");
    let mut flipped = vertical.clone();
    flipped["axis"] = json!("horizontal");
    let args = json!({ "owner": page.to_wire(), "guides": [flipped] });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_guides", args),
        "guides",
        "a kept id keeps its axis"
    );
    let mut again = vertical.clone();
    again["position"] = json!(20);
    let args = json!({ "owner": page.to_wire(), "guides": [vertical.clone(), again] });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_guides", args),
        "guides",
        "one id listed twice"
    );
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let args = json!({ "owner": r.to_wire(), "guides": [] });
    assert_eq!(
        refused_param(&doc, &mut ids, "set_guides", args),
        "owner",
        "a rectangle holds no guides"
    );
    let args = json!({ "owner": page.to_wire(), "guides": verbs::guides_value(&doc, page) });
    assert!(
        matches!(
            answer(&doc, &mut ids, "set_guides", args),
            Err(VerbError::Unchanged(_))
        ),
        "the same list writes nothing"
    );
}

/// `boolean` makes the operation each of its words names, and `set_clip` sets
/// and clears a frame's clip.
/// flip: `boolean` without its `"exclude"` arm → fails at "exclude".
#[test]
fn boolean_makes_each_named_op_and_set_clip_toggles() {
    use mastik_core::BoolOp;
    for (word, op) in [
        ("union", BoolOp::Union),
        ("subtract", BoolOp::Subtract),
        ("intersect", BoolOp::Intersect),
        ("exclude", BoolOp::Exclude),
    ] {
        let (mut doc, mut ids, page) = blank();
        let shape = |ids: &mut IdSource, doc: &mut Document| {
            run(
                doc,
                ids,
                "create_node",
                json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
            )[0]
        };
        let (a, b) = (shape(&mut ids, &mut doc), shape(&mut ids, &mut doc));
        let made = run(
            &mut doc,
            &mut ids,
            "boolean",
            json!({ "nodes": [a.to_wire(), b.to_wire()], "op": word }),
        );
        assert!(
            matches!(doc.get(made[0]).unwrap().kind(), NodeKind::Boolean { op: o } if *o == op),
            "{word}"
        );
    }
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(40.0, 40.0) }),
    )[0];
    for clip in [false, true] {
        run(
            &mut doc,
            &mut ids,
            "set_clip",
            json!({ "nodes": [f.to_wire()], "clip": clip }),
        );
        assert_eq!(doc.get(f).unwrap().clip(), clip);
    }
}

/// `set_canvas_colour` sets a page's ground opaque and clears it without one.
#[test]
fn set_canvas_colour_sets_and_clears_the_ground() {
    let (mut doc, mut ids, page) = blank();
    let args = json!({ "page": page.to_wire(), "colour": "#10203080" });
    run(&mut doc, &mut ids, "set_canvas_colour", args);
    let ground = doc.own_ground(page).expect("set");
    assert_eq!(
        ground.to_rgba8().to_u8_array(),
        [0x10, 0x20, 0x30, 0xff],
        "opaque"
    );
    run(
        &mut doc,
        &mut ids,
        "set_canvas_colour",
        json!({ "page": page.to_wire() }),
    );
    assert!(doc.own_ground(page).is_none(), "cleared");
}

/// `warp` bakes an arc into a rectangle, answering the path that replaced it,
/// and refuses an arc bent past folding and an envelope that moves nothing.
/// flip: `warp` without its `folds` check → fails at "folds".
#[test]
fn warp_bends_layers_into_paths() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(200.0, 40.0) }),
    )[0];
    let flat = json!({ "nodes": [r.to_wire()], "preset": "arc", "bend": 0 });
    assert!(matches!(
        answer(&doc, &mut ids, "warp", flat),
        Err(VerbError::Nothing(_))
    ));
    let folds =
        json!({ "nodes": [r.to_wire()], "corners": [[0, 0], [200, 40], [200, 0], [0, 40]] });
    assert!(
        matches!(
            answer(&doc, &mut ids, "warp", folds),
            Err(VerbError::Nothing(_))
        ),
        "folds"
    );
    let args = json!({ "nodes": [r.to_wire()], "preset": "arc", "bend": 0.3 });
    let made = run(&mut doc, &mut ids, "warp", args);
    assert_eq!(made.len(), 1, "the path that replaced the rectangle");
    assert!(doc.get(r).is_none());
    assert!(matches!(
        doc.get(made[0]).unwrap().kind(),
        NodeKind::Path { .. }
    ));
}

/// `trace_image` refuses a layer showing no picture, settings out of range, and,
/// without a host that renders, says so.
#[test]
fn trace_image_needs_a_renderer() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(20.0, 20.0) }),
    )[0];
    let args = json!({ "node": r.to_wire() });
    assert_eq!(
        refused_param(&doc, &mut ids, "trace_image", args),
        "node",
        "no picture"
    );

    // A picture: its settings are refused out of range before the renderer is
    // asked for, and with them in range the missing renderer is the refusal.
    // flip: `trace_image`'s `unit` accepting any number → fails at `threshold`.
    let picture = ImageId("test:trace".into());
    doc.apply(&Transaction(vec![
        Operation::AddImage {
            id: picture.clone(),
            entry: ImageEntry {
                source: ImageSource::Embedded(vec![1, 2, 3, 4].into()),
                format: ImageFormat::Png,
                width: 2,
                height: 2,
            },
        },
        Operation::SetFills {
            id: r,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: mastik_core::image::image_brush(picture).into(),
                visible: true,
            }]),
        },
    ]))
    .unwrap();
    for (bad, param) in [
        (json!({ "colours": 1 }), "colours"),
        (json!({ "colours": 17 }), "colours"),
        (json!({ "threshold": 1.5 }), "threshold"),
        (json!({ "speck": -1 }), "speck"),
    ] {
        let mut args = bad.clone();
        args["node"] = json!(r.to_wire());
        assert_eq!(
            refused_param(&doc, &mut ids, "trace_image", args),
            param,
            "{bad}"
        );
    }
    let args = json!({ "node": r.to_wire() });
    assert!(
        matches!(
            answer(&doc, &mut ids, "trace_image", args),
            Err(VerbError::Nothing(why)) if why.contains("cannot render")
        ),
        "the renderer refusal"
    );
}

/// A frame's guides travel in its tree: inserted back, the copy owns a guide
/// at the same axis, position and colour under a new id, and a page's guides
/// are no part of a frame's read. A layer binding that travels elsewhere is
/// refused naming where.
/// flip: `tree_ops` without its guides loop → fails at *"the copy's guide"*.
#[test]
fn a_frames_guides_travel_in_its_tree() {
    let (mut doc, mut ids, page) = blank();
    let args = json!({ "parent": page.to_wire(), "kind": frame(300.0, 200.0), "name": "Board" });
    let board = run(&mut doc, &mut ids, "create_node", args)[0];
    let guide = json!([{ "axis": "vertical", "position": 100, "color": "#0a84ff" }]);
    let args = json!({ "owner": board.to_wire(), "guides": guide });
    run(&mut doc, &mut ids, "set_guides", args);
    let on_page = json!([{ "axis": "horizontal", "position": 40 }]);
    let args = json!({ "owner": page.to_wire(), "guides": on_page });
    run(&mut doc, &mut ids, "set_guides", args);

    let read = verbs::tree(&doc, board).expect("the board");
    assert_eq!(read["guides"].as_array().map(Vec::len), Some(1), "its own");
    let args = json!({ "parent": page.to_wire(), "tree": read });
    let copy = run(&mut doc, &mut ids, "insert_subtree", args)[0];
    let of = |owner: NodeId| -> Vec<_> {
        doc.guides()
            .iter()
            .filter(|g| g.owner == owner)
            .cloned()
            .collect()
    };
    let (was, now) = (of(board), of(copy));
    assert_eq!(now.len(), 1, "the copy's guide");
    assert_eq!(
        (now[0].axis, now[0].position, now[0].color),
        (was[0].axis, was[0].position, was[0].color)
    );
    assert_ne!(now[0].id, was[0].id, "a new id");

    let args = json!({ "kind": "number", "name": "r", "value": 6 });
    run(&mut doc, &mut ids, "add_variable", args);
    let var = serde_json::to_value(doc.variables().iter().next().unwrap().id).unwrap();
    for (field, says) in [
        (json!({ "Fill": 0 }), "travels in that item"),
        (json!({ "Flow": 0 }), "travels in its `display`"),
        (json!({ "Corner": 9 }), "names no such place"),
    ] {
        let mut tree = verbs::tree(&doc, board).unwrap();
        tree["bindings"] = json!([{ "field": field, "variable": var }]);
        let args = json!({ "parent": page.to_wire(), "tree": tree });
        let why = refused_why(&doc, &mut ids, "insert_subtree", args);
        assert!(why.contains(says), "{field}: {why}");
    }
}

/// A board holding a main and its instance, read with `tree` and inserted back,
/// is a main and its instance again: the copy's links point at the new main,
/// its property at the new label, and the style, the binding, the pivot, the
/// frame's mode and the instance's override come across. The instance read
/// alone inserts as another instance of the first main.
/// flip: `tree_ops` without its `copy_of` → fails at "an instance of the new main".
#[test]
fn a_tree_inserts_back_as_what_it_read() {
    let (mut doc, mut ids, page) = blank();
    let steps = json!([
        { "verb": "create_node", "args": { "parent": page.to_wire(), "kind": frame(400.0, 200.0), "name": "Board" }, "as": "board" },
        { "verb": "create_node", "args": { "parent": "@board", "kind": frame(120.0, 40.0), "name": "Button" }, "as": "main" },
        { "verb": "create_text", "args": { "parent": "@main", "text": "Go" }, "as": "label" },
        { "verb": "make_component", "args": { "nodes": ["@main"] } },
        { "verb": "define_property", "args": { "node": "@label", "kind": "text", "name": "Label" } },
        { "verb": "add_variable", "args": { "kind": "number", "name": "r", "value": 6 }, "as": "r" },
        { "verb": "bind_variable", "args": { "nodes": ["@main"], "field": "radius", "variable": "@r" } },
        { "verb": "add_style", "args": { "value": { "fills": ["#3366cc"] }, "name": "Brand", "nodes": ["@main"] } },
        { "verb": "set_pivot", "args": { "node": "@main", "pivot": { "Normalized": { "x": 0.0, "y": 1.0 } } } },
        { "verb": "add_mode", "args": { "name": "Dark" }, "as": "dark" },
        { "verb": "set_frame_mode", "args": { "node": "@board", "mode": "@dark" } },
        { "verb": "create_instance", "args": { "main": "@main", "parent": "@board", "x": 200, "y": 0 }, "as": "inst" },
        { "verb": "set_instance_property", "args": { "node": "@inst", "property": "Label", "value": "Stop" } },
    ]);
    let made = script(&mut doc, &mut ids, steps);
    let board = NodeId::from_wire(&made[0][0]).unwrap();
    let main = NodeId::from_wire(&made[1][0]).unwrap();
    let inst = NodeId::from_wire(&made[11][0]).unwrap();

    let read = verbs::tree(&doc, board).expect("the board");
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    let kids = doc.get(copy).unwrap().children().to_vec();
    let (new_main, new_inst) = (kids[0], kids[1]);
    let m = doc.get(new_main).unwrap();
    assert!(m.component(), "a main");
    assert_eq!(
        m.styles().fills,
        doc.get(main).unwrap().styles().fills,
        "its style"
    );
    assert_eq!(
        m.corner_vars(),
        doc.get(main).unwrap().corner_vars(),
        "its binding"
    );
    assert_eq!(m.pivot(), doc.get(main).unwrap().pivot(), "its pivot");
    let label = m.children()[0];
    assert_eq!(
        m.props()[0].value.bound,
        vec![label],
        "its property, at the new label"
    );
    assert_eq!(
        doc.get(copy).unwrap().modes(),
        doc.get(board).unwrap().modes(),
        "the frame's mode"
    );
    assert_eq!(
        doc.get(new_inst).unwrap().link(),
        Some(new_main),
        "an instance of the new main"
    );
    let inst_label = doc.get(new_inst).unwrap().children()[0];
    assert_eq!(doc.get(inst_label).unwrap().link(), Some(label));
    let NodeKind::Text { content, .. } = doc.get(inst_label).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!(content, "Stop", "its override");
    assert_eq!(
        verbs::tree(&doc, copy).map(|mut v| {
            v.as_object_mut().unwrap().remove("name");
            v
        }),
        verbs::tree(&doc, board)
            .map(|mut v| {
                v.as_object_mut().unwrap().remove("name");
                v
            })
            .map(|v| {
                // The ids a tree keeps are its own layers', new in the copy.
                let mut text = v.to_string();
                for (old, new) in [
                    (main, new_main),
                    (doc.get(main).unwrap().children()[0], label),
                ] {
                    text = text.replace(&old.to_wire(), &new.to_wire());
                }
                serde_json::from_str(&text).unwrap()
            }),
        "the copy reads back as the board"
    );

    let alone = verbs::tree(&doc, inst).expect("the instance");
    let another = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": alone }),
    )[0];
    assert_eq!(
        doc.get(another).unwrap().link(),
        Some(main),
        "another instance"
    );
    assert_eq!(
        mastik_core::component::instance_root(&doc, another),
        Some(another)
    );
}

/// An instance read alone, whose main lies outside the read, inserts back as
/// it read when its overrides are a new layer's defaults: square corners on a
/// rounded main, an upright label of an italic main, no flex where the main
/// has one, a label's Original case and zero spacing under an Upper main spaced
/// in em. A path read even-odd, exporting without its fill and with its
/// proportions locked, inserts back so.
/// flip: `copy_defaults` without `explicit_kind` → fails at "the square
/// corners"; `explicit_kind` without its type defaults → fails at "the label's
/// own case"; `tree` without `keep_copy_italics` → fails at "the upright label";
/// `full_tree` without its `fill_rule` → fails at "the even-odd path".
#[test]
fn a_copy_read_alone_keeps_its_default_overrides() {
    use mastik_core::typography::{Length, TextCase};
    let (mut doc, mut ids, page) = blank();
    let rounded = json!({ "Artboard": { "size": { "width": 120, "height": 40 },
        "corner_radii": { "top_left": 12, "top_right": 12, "bottom_right": 12, "bottom_left": 12 } } });
    let steps = json!([
        { "verb": "create_node", "args": { "parent": page.to_wire(), "kind": rounded, "name": "Button" }, "as": "main" },
        { "verb": "create_text", "args": { "parent": "@main", "text": "Go" }, "as": "label" },
        { "verb": "set_text_style", "args": { "nodes": ["@label"], "style": { "italic": true, "case": "Upper", "letter_spacing": "0.05em" } } },
        { "verb": "set_display", "args": { "nodes": ["@main"], "display": { "Flex": {} } } },
        { "verb": "make_component", "args": { "nodes": ["@main"] } },
        { "verb": "create_instance", "args": { "main": "@main", "parent": "@page", "x": 200, "y": 0 }, "as": "inst" },
        { "verb": "set_geometry", "args": { "node": "@inst", "geometry": { "CornerRadius": 0 } } },
        { "verb": "set_display", "args": { "nodes": ["@inst"] } },
    ]);
    let made = script(&mut doc, &mut ids, steps);
    let inst = NodeId::from_wire(&made[5][0]).unwrap();
    let inst_label = doc.get(inst).unwrap().children()[0];
    run(
        &mut doc,
        &mut ids,
        "set_text_style",
        json!({ "nodes": [inst_label.to_wire()], "style": { "italic": false, "case": "Original", "letter_spacing": "0px" } }),
    );
    let NodeKind::Text { style, .. } = doc.get(inst_label).unwrap().kind() else {
        panic!("a label");
    };
    assert_eq!(
        (style.case, style.letter_spacing),
        (TextCase::Original, Length::Px(0.0)),
        "the fixture's label case and spacing overridden"
    );
    assert!(
        doc.get(inst).unwrap().display().is_none(),
        "the fixture's flex removed"
    );
    assert_eq!(
        doc.get(inst)
            .unwrap()
            .kind()
            .corner_radii()
            .map(|r| r.top_left),
        Some(0.0),
        "the fixture's corners squared"
    );

    let read = verbs::tree(&doc, inst).expect("the instance");
    let back = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    let b = doc.get(back).unwrap();
    assert_eq!(
        b.kind().corner_radii().map(|r| r.top_left),
        Some(0.0),
        "the square corners"
    );
    assert!(b.display().is_none(), "no flex");
    let NodeKind::Text { style, .. } = doc.get(b.children()[0]).unwrap().kind() else {
        panic!("a label");
    };
    assert!(!style.italic, "the upright label");
    assert_eq!(style.case, TextCase::Original, "the label's own case");
    assert_eq!(
        style.letter_spacing,
        Length::Px(0.0),
        "the label's own spacing"
    );
    let name = |mut v: Value| {
        v.as_object_mut().unwrap().remove("name");
        v
    };
    assert_eq!(
        verbs::tree(&doc, back).map(name),
        verbs::tree(&doc, inst).map(name),
        "reads back as it read"
    );

    let ring = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": { "Path": { "path": "M0 0 L40 0 L40 40 L0 40 Z M10 10 L30 10 L30 30 L10 30 Z" } } }),
    )[0];
    let ops = vec![
        mastik_core::Operation::SetFillRule {
            id: ring,
            rule: mastik_core::FillRule::EvenOdd,
        },
        mastik_core::Operation::SetFillHiddenInExport {
            id: ring,
            hidden: true,
        },
        mastik_core::Operation::SetProportionsLocked {
            id: ring,
            locked: true,
        },
    ];
    doc.apply(&mastik_core::Transaction(ops)).unwrap();
    let read = verbs::tree(&doc, ring).expect("the ring");
    let back = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    let b = doc.get(back).unwrap();
    assert_eq!(
        b.fill_rule(),
        mastik_core::FillRule::EvenOdd,
        "the even-odd path"
    );
    assert!(
        b.fill_hidden_in_export() && b.proportions_locked(),
        "its flags"
    );
}

/// A tree copy written in the loose forms takes its main's completion: a
/// label's kind in lowercase keeps the main's family, and a card's
/// `corner_radius` is its own corners.
/// flip: `expand_copies` without `name_variant` → fails at "the main's family";
/// without its `corner_radius` move → the card is refused.
#[test]
fn a_loose_tree_copy_takes_its_mains_completion() {
    let (mut doc, mut ids, page) = blank();
    let rounded = json!({ "Artboard": { "size": { "width": 120, "height": 40 },
        "corner_radii": { "top_left": 12, "top_right": 12, "bottom_right": 12, "bottom_left": 12 } } });
    let steps = json!([
        { "verb": "create_node", "args": { "parent": page.to_wire(), "kind": rounded, "name": "Card" }, "as": "card" },
        { "verb": "create_text", "args": { "parent": "@card", "text": "Go" }, "as": "label" },
        { "verb": "set_text_style", "args": { "nodes": ["@label"], "style": { "font_family": "Georgia", "font_size": 30 } } },
        { "verb": "make_component", "args": { "nodes": ["@card"] } },
    ]);
    let made = script(&mut doc, &mut ids, steps);
    let (card, label) = (&made[0][0], &made[1][0]);
    let tree = json!({ "kind": frame(300.0, 300.0), "children": [
        { "copy_of": card, "corner_radius": 0, "children": [
            { "copy_of": label, "kind": { "text": { "content": "Stop", "sizing": "Auto",
                "style": { "weight": 700 } } } },
        ] },
    ] });
    let root = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    )[0];
    let kids = doc.get(root).unwrap().children().to_vec();
    let text = doc.get(kids[0]).unwrap().children()[0];
    let NodeKind::Text { style, .. } = doc.get(text).unwrap().kind() else {
        panic!("a label");
    };
    assert_eq!(
        (style.font_family.as_str(), style.font_size, style.weight),
        ("Georgia", 30.0, 700),
        "the main's family"
    );
    assert_eq!(
        doc.get(kids[0])
            .unwrap()
            .kind()
            .corner_radii()
            .map(|r| r.top_left),
        Some(0.0),
        "the card's own corners"
    );
}

/// A tree layer naming `copy_of` takes what it leaves out from its main: one
/// with no kind and no children is the main whole, and one giving only a
/// label's content keeps the main's display, fills and the label's look. A
/// copy whose fills were cleared reads back saying so, and inserts that way.
/// flip: `insert_subtree` without `expand_copies` → the kind-less copy is refused.
/// flip: `full_tree` without its copy defaults → fails at "the cleared fills";
/// `expand_copies` giving every nested copy its source's place → fails at "a
/// copy from elsewhere at the origin"; without `merge_kind` → fails at "the
/// main's size beside its own weight".
#[test]
fn a_tree_copy_takes_what_it_leaves_out_from_its_main() {
    let (mut doc, mut ids, page) = blank();
    let main = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": {
            "kind": frame(120.0, 40.0),
            "name": "Button",
            "fills": ["#3366cc"],
            "display": { "Flex": { "gap": 8, "padding": 10 } },
            "component": true,
            "children": [{
                "kind": { "Text": { "content": "Go", "sizing": "Auto",
                    "style": { "font_family": "Inter", "font_size": 15 } } },
                "name": "Label",
                "fills": ["#ffffff"],
            }],
        } }),
    );
    let (main, label) = (main[0], main[1]);
    let whole = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "copy_of": main.to_wire() } }),
    );
    let w = doc.get(whole[0]).unwrap();
    assert_eq!(w.link(), Some(main), "an instance");
    assert_eq!(w.name(), "Button");
    let fills = |doc: &Document, id: NodeId| -> Vec<Fill> {
        let paint = doc.get(id).unwrap().paint();
        paint.fills.iter().map(|k| k.value.clone()).collect()
    };
    assert_eq!(fills(&doc, whole[0]), fills(&doc, main));
    assert_eq!(whole.len(), 2, "with the main's label");
    assert_eq!(doc.get(whole[1]).unwrap().link(), Some(label));

    let tree = json!({
        "kind": frame(120.0, 40.0),
        "copy_of": main.to_wire(),
        "children": [{
            "copy_of": label.to_wire(),
            "kind": { "Text": { "content": "Stop", "style": { "weight": 700 } } },
        }],
    });
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    );
    let (copy, copy_label) = (made[0], made[1]);
    assert_eq!(
        doc.get(copy).unwrap().display(),
        doc.get(main).unwrap().display(),
        "the main's display"
    );
    assert_eq!(
        fills(&doc, copy_label),
        fills(&doc, label),
        "the label's fills"
    );
    let NodeKind::Text { content, style, .. } = doc.get(copy_label).unwrap().kind() else {
        unreachable!()
    };
    assert_eq!(content, "Stop", "its override");
    assert_eq!(
        (style.font_size, style.weight),
        (15.0, 700),
        "the main's size beside its own weight"
    );

    // A layer copied in from elsewhere lands where a new layer does, not at
    // its source's place in another frame.
    let elsewhere = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0), "transform": [1, 0, 0, 1, 500, 500] }),
    )[0];
    let tree = json!({ "copy_of": main.to_wire(), "children": [
        { "copy_of": label.to_wire() }, { "copy_of": elsewhere.to_wire() },
    ] });
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    );
    assert_eq!(
        doc.get(made[2]).unwrap().transform(),
        Affine::IDENTITY,
        "a copy from elsewhere at the origin"
    );

    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [copy.to_wire()], "fills": [] }),
    );
    let read = verbs::tree(&doc, copy).expect("the copy");
    assert_eq!(read["fills"], json!([]), "the cleared fills");
    let back = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    assert!(doc.get(back).unwrap().paint().fills.is_empty());
}

/// A main's child recoloured after a tree copy of the main was inserted
/// recolours the copy's child, which never overrode its fills.
/// flip: `insert_subtree` without `copies_keep_source_items` → fails at "the
/// copy's label follows".
#[test]
fn a_tree_copy_follows_its_mains_later_fills() {
    let (mut doc, mut ids, page) = blank();
    let main = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": {
            "kind": frame(120.0, 40.0),
            "name": "Row",
            "children": [{
                "kind": { "Text": { "content": "Healthy", "sizing": "Auto" } },
                "name": "Label",
                "fills": ["#22aa66"],
            }],
        } }),
    );
    let (main, label) = (main[0], main[1]);
    run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [main.to_wire()] }),
    );
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "copy_of": main.to_wire() } }),
    );
    let copy_label = copy[1];
    assert_eq!(doc.get(copy_label).unwrap().link(), Some(label));
    run(
        &mut doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [label.to_wire()], "fills": ["#114433"] }),
    );
    let fills = |id: NodeId| -> Vec<Fill> {
        let paint = doc.get(id).unwrap().paint();
        paint.fills.iter().map(|k| k.value.clone()).collect()
    };
    assert_eq!(fills(copy_label), fills(label), "the copy's label follows");
}

/// A frame's item set to `Auto` says that is its stored size and names
/// `FitContent` for hugging; `FitContent` itself says nothing.
/// flip: `set_layout_item` without its `Auto` note → fails at "names FitContent".
#[test]
fn a_frames_auto_size_names_fit_content() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 300.0) }),
    )[0];
    let said = |doc: &Document, ids: &mut IdSource, h: &str| {
        let args = json!({ "nodes": [f.to_wire()], "item": { "height": h } });
        answer(doc, ids, "set_layout_item", args).unwrap().said
    };
    let auto = said(&doc, &mut ids, "Auto").unwrap_or_default();
    assert!(auto.contains("FitContent"), "names FitContent: {auto}");
    assert_eq!(said(&doc, &mut ids, "FitContent"), None);

    // A tree's frame says so too.
    // flip: `insert_subtree` without `frame_writes_auto` → fails at "in a tree".
    let tree = json!({ "kind": frame(10.0, 10.0), "children": [
        { "kind": frame(10.0, 10.0), "item": { "width": "auto" } },
    ] });
    let args = json!({ "parent": page.to_wire(), "tree": tree });
    let said = answer(&doc, &mut ids, "insert_subtree", args).unwrap().said;
    assert!(said.unwrap_or_default().contains("FitContent"), "in a tree");

    // Beside the note a group placed at `x`, `y` gets, not in place of it.
    // flip: `insert_subtree`'s group note set with `saying` → fails at "both notes".
    let tree = json!({ "kind": "Group", "children": [
        { "kind": frame(10.0, 10.0), "item": { "height": "Auto" },
          "transform": [1, 0, 0, 1, 20, 20] },
    ] });
    let args = json!({ "parent": page.to_wire(), "x": 100, "y": 100, "tree": tree });
    let said = answer(&doc, &mut ids, "insert_subtree", args)
        .unwrap()
        .said
        .unwrap_or_default();
    assert!(
        said.contains("FitContent") && said.contains("placed the group's box"),
        "both notes: {said}"
    );
}

/// A text taking its look `like` a sample bound to a text style is bound to
/// that style; one writing a style of its own is not.
/// flip: `expand_like` without its style cards → fails at "bound like its sample".
#[test]
fn a_text_like_a_styled_sample_takes_its_style() {
    let (mut doc, mut ids, _) = blank();
    let script = json!([
        { "verb": "create_text", "args": { "parent": "@page", "text": "Eyebrow" }, "as": "t" },
        { "verb": "add_style", "args": { "from": "@t", "slot": "text", "name": "type/eyebrow",
            "nodes": ["@t"] }, "as": "s" },
    ]);
    let made = verbs::run_script(&mut doc, &mut ids, Lent::default(), &script)
        .unwrap_or_else(|e| panic!("{e}"));
    let (sample, style) = (made[0][0].clone(), made[1][0].clone());
    let page = doc.first_page().to_wire();
    let text = |own: Value| {
        let mut kind = json!({ "Text": { "content": "Next" } });
        if !own.is_null() {
            kind["Text"]["style"] = own;
        }
        json!({ "parent": page, "tree": { "kind": kind, "like": sample } })
    };
    let bound = |doc: &Document, id: NodeId| {
        doc.get(id)
            .unwrap()
            .styles()
            .text
            .map(|s| serde_json::to_value(s).unwrap())
    };
    let like = run(&mut doc, &mut ids, "insert_subtree", text(Value::Null))[0];
    assert_eq!(
        bound(&doc, like),
        Some(json!(style)),
        "bound like its sample"
    );
    let own = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        text(json!({ "font_size": 30 })),
    )[0];
    assert_eq!(bound(&doc, own), None, "its own style is its own");
}

/// A group inserted at `x`, `y` whose layers do not start at its origin says
/// how far they moved, since its corner is their union's; at their own place
/// it says nothing.
/// flip: `insert_subtree` without its group note → fails at "the shift said".
#[test]
fn a_group_placed_by_its_corner_says_how_its_layers_moved() {
    let (doc, mut ids, page) = blank();
    let mut at = |x: f64, y: f64| {
        let tree = json!({ "kind": "Group", "children": [
            { "kind": rect(10.0, 10.0), "transform": [1, 0, 0, 1, 16, 76] },
            { "kind": rect(10.0, 10.0), "transform": [1, 0, 0, 1, 40, 90] },
        ] });
        let args = json!({ "parent": page.to_wire(), "tree": tree, "x": x, "y": y });
        answer(&doc, &mut ids, "insert_subtree", args).map(|d| d.said)
    };
    let said = at(0.0, 0.0).unwrap().unwrap_or_default();
    assert!(said.contains("16, 76"), "the shift said: {said}");
    assert_eq!(at(16.0, 76.0).unwrap(), None, "none at their own place");

    // A path whose drawing starts below its 0, 0 says where its box began.
    // flip: `insert_subtree` without its path note → fails at "the path's box".
    let tree = json!({ "kind": { "Path": { "path": "M0 36 L100 36 L100 56 L0 56 Z" } } });
    let args = json!({ "parent": page.to_wire(), "tree": tree, "x": 0, "y": 744 });
    let said = answer(&doc, &mut ids, "insert_subtree", args).unwrap().said;
    assert!(
        said.unwrap_or_default().contains("path's drawn box"),
        "the path's box"
    );
}

/// `set_fills` on a boolean's operand says the boolean paints the shape, since
/// the operand's own fills draw nothing.
/// flip: `set_fills` without its boolean note → fails at "names the boolean".
#[test]
fn fills_on_a_boolean_operand_name_the_boolean() {
    let (mut doc, mut ids, page) = blank();
    let [a, b, _] = three_rects(&mut doc, &mut ids, page);
    let made = run(
        &mut doc,
        &mut ids,
        "boolean",
        json!({ "nodes": [a.to_wire(), b.to_wire()], "op": "union" }),
    );
    let said = answer(
        &doc,
        &mut ids,
        "set_fills",
        json!({ "nodes": [a.to_wire()], "fills": ["#ff0000"] }),
    )
    .map(|d| d.said);
    let said = said.unwrap().unwrap_or_default();
    assert!(
        said.contains(&made[0].to_wire()),
        "names the boolean: {said}"
    );
}

/// `set_reactions` reads the short forms: an item without an id is given one,
/// an action as a bare word or in another case, and a transition left out or
/// written as its kind completed from the page's; Run script under a trigger no
/// person fires is refused naming the reaction.
///
/// flip: `actions_in` without its transition fill → fails at "the page's
/// transition"; `set_reactions` without its per-reaction `check` → fails at
/// "names the reaction", as the door's refusal.
#[test]
fn set_reactions_reads_the_short_forms_and_refuses_an_unasked_script() {
    use mastik_core::prototype::{Action, Direction, PagePlay, Transition, TransitionKind};
    let (mut doc, mut ids, page) = blank();
    let push = Transition {
        kind: TransitionKind::Push,
        direction: Direction::Right,
        ..Transition::default()
    };
    doc.apply(&Transaction(vec![Operation::SetPagePlay {
        id: page,
        play: PagePlay {
            transition: push,
            ..PagePlay::default()
        },
    }]))
    .unwrap();
    let [a, b] = [0, 1].map(|_| {
        run(
            &mut doc,
            &mut ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
        )[0]
    });
    let reactions = json!([{ "trigger": "click", "actions": [
        { "navigate": { "to": b.to_wire() } },
        { "OpenOverlay": { "overlay": b.to_wire(), "transition": "Dissolve" } },
        "Back",
    ] }]);
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": reactions }),
    );
    let held = doc.get(a).unwrap().reactions().to_vec();
    assert_eq!(held.len(), 1);
    let actions: Vec<&Action> = held[0].actions.iter().map(|k| &k.value).collect();
    assert_eq!(
        actions[0],
        &Action::Navigate {
            to: b,
            transition: push,
            keep_scroll: false,
        },
        "the page's transition"
    );
    assert!(
        matches!(actions[1], Action::OpenOverlay { transition, .. }
            if transition.kind == TransitionKind::Dissolve && transition.direction == Direction::Right),
        "a kind alone keeps the rest of the page's: {:?}",
        actions[1]
    );
    assert_eq!(actions[2], &Action::Back);
    let read = verbs::reactions_value(&doc, &held, &push);
    assert!(
        read[0]["actions"][0]["Navigate"]
            .get("transition")
            .is_none(),
        "the page's transition is left out of the read: {read}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": read }),
    );
    assert_eq!(
        doc.get(a).unwrap().reactions(),
        &held[..],
        "what is read writes back as it was"
    );

    let script = json!([{ "trigger": "Click", "actions": [] },
        { "trigger": { "After": { "ms": 500 } }, "actions": [{ "RunScript": { "script": "7e5b:99" } }] }]);
    let refused = answer(
        &doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": script }),
    );
    let why = format!("{:?}", refused.err());
    assert!(
        why.contains("reactions[1]") && why.contains("Run script"),
        "names the reaction: {why}"
    );
}

/// `set_reactions` stores an expression written with names in the id form, as the
/// Prototype tab's field does, and refuses one that names nothing, does not read
/// or comes to the variable's wrong kind; a blank cell is dropped from Add row
/// and refused by Edit row; `reactions_value` reads it back by name, which
/// writes back as it was; an expression read back naming a variable since
/// deleted is written back as it was.
///
/// flip: `exprs_stored` not called from `set_reactions` → fails at "stored by
/// id"; `reactions_json` without `exprs_shown` → fails at "read by name"; its
/// cells keeping a blank one for Add row → fails at "Add row";
/// `exprs_stored` without its pass for a stored read of what is gone → the
/// dangling write back is refused at its `run`.
#[test]
fn set_reactions_stores_names_by_id_and_refuses_what_does_not_read() {
    use mastik_core::prototype::{Action, VarChange};
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "add_variable",
        json!({ "kind": "number", "name": "Count" }),
    );
    run(
        &mut doc,
        &mut ids,
        "add_table",
        json!({ "name": "Products", "columns": ["Name", "Price"], "rows": [["Linen", "12"]] }),
    );
    let count = doc.variables().ids_named("Count")[0];
    let products = doc.data_sets()[0].id;
    let write = |when: &str, to: &str| {
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "actions": [
            { "Conditional": { "branches": [{ "when": when, "actions": [{ "SetVariable": {
                "var": count.0.to_wire(), "change": { "Set": { "to": to } } } }] }] } },
        ] }] })
    };
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        write("{Count} < {Products.rows}", "{Count} + 1"),
    );
    let held = doc.get(a).unwrap().reactions().to_vec();
    let Action::Conditional { branches, .. } = &held[0].actions[0].value else {
        panic!("a conditional: {held:?}")
    };
    let c = count.0.to_wire();
    let t = products.0.to_wire();
    assert_eq!(
        branches[0].when.0,
        format!("{{{c}}} < {{{t}:rows}}"),
        "stored by id"
    );
    assert!(
        matches!(&branches[0].actions[0].value,
            Action::SetVariable { change: VarChange::Set { to }, .. } if to.0 == format!("{{{c}}} + 1")),
        "the nested Set variable stored by id: {:?}",
        branches[0].actions
    );
    let read = verbs::reactions_value(&doc, &held, &Default::default());
    let branch = &read[0]["actions"][0]["Conditional"]["branches"][0];
    assert_eq!(
        branch["when"], "{Count} < {Products.rows}",
        "read by name: {read}"
    );
    assert_eq!(
        branch["actions"][0]["SetVariable"]["change"]["Set"]["to"],
        "{Count} + 1"
    );
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": read }),
    );
    assert_eq!(
        doc.get(a).unwrap().reactions(),
        &held[..],
        "the named read writes back as it was"
    );

    for (when, to, says) in [
        ("{Nope} > 1", "1", "branches[0].when"),
        ("true", "{Count} +", "actions[0].to"),
        ("true", "\"ten\"", "not a number"),
    ] {
        let why = format!(
            "{:?}",
            answer(&doc, &mut ids, "set_reactions", write(when, to)).err()
        );
        assert!(
            why.contains(says),
            "{when} / {to} refused naming {says}: {why}"
        );
    }

    // A blank cell: dropped from Add row, refused by Edit row.
    let price = doc.data_sets()[0].table.columns[1].id;
    let row_action = |kind: &str| {
        let mut body = json!({ "table": t, "cells": [
            { "column": price, "to": "" }, { "column": price, "to": "{Count} * 2" }] });
        if kind == "EditRow" {
            body["row"] = json!("Opened");
        }
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "actions": [{ kind: body }] }] })
    };
    let done = answer(&doc, &mut ids, "set_reactions", row_action("AddRow")).expect("Add row");
    let Some(Operation::SetReactions { reactions, .. }) = done.tx.0.first() else {
        panic!("one SetReactions: {:?}", done.tx)
    };
    assert!(
        matches!(&reactions[0].actions[0].value, Action::AddRow { cells, .. } if cells.len() == 1),
        "the blank cell is dropped: {reactions:?}"
    );
    let why = format!(
        "{:?}",
        answer(&doc, &mut ids, "set_reactions", row_action("EditRow")).err()
    );
    assert!(
        why.contains("cells[0]"),
        "Edit row refuses a blank cell: {why}"
    );

    let tree = json!({ "kind": frame(10.0, 10.0), "reactions": [{ "trigger": "Click",
        "actions": [{ "SetVariable": { "var": c, "change": { "Set": { "to": "{Count} * 2" } } } }] }] });
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    )[0];
    assert!(
        matches!(&doc.get(made).unwrap().reactions()[0].actions[0].value,
            Action::SetVariable { change: VarChange::Set { to }, .. } if to.0 == format!("{{{c}}} * 2")),
        "insert_subtree stores a tree's reactions by id too"
    );

    run(
        &mut doc,
        &mut ids,
        "remove_variable",
        json!({ "variable": c }),
    );
    assert!(doc.variables().get(count).is_none(), "the variable is gone");
    let read = verbs::reactions_value(&doc, &held, &Default::default());
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": read }),
    );
    assert_eq!(
        doc.get(a).unwrap().reactions(),
        &held[..],
        "a dangling read writes back as it was"
    );
}

/// `copy_reactions` pastes a layer's reactions after each layer's own as *Paste
/// interactions* does: fresh item ids, and *On drop at* the source's snap point
/// moved to the layer's point of that name; a layer with no such point refuses.
/// flip: `rehomed` keeping the copied point → fails at "its own point".
#[test]
fn copy_reactions_pastes_as_paste_interactions_does() {
    use mastik_core::prototype::{DropAt, Trigger};
    let (mut doc, mut ids, page) = blank();
    let [a, b, c] = [0, 1, 2].map(|_| {
        run(
            &mut doc,
            &mut ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": frame(40.0, 40.0) }),
        )[0]
    });
    for (layer, point) in [(a, "7e5b:50"), (b, "7e5b:60")] {
        run(
            &mut doc,
            &mut ids,
            "set_play",
            json!({ "nodes": [layer.to_wire()], "play": { "follow": { "points": [
                { "id": point, "name": "End", "x": 40.0, "y": 0.0 }] } } }),
        );
    }
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": [
            { "trigger": { "Drop": { "at": { "Point": "7e5b:50" } } }, "actions": ["Back"] }] }),
    );
    run(
        &mut doc,
        &mut ids,
        "copy_reactions",
        json!({ "nodes": [b.to_wire()], "from": a.to_wire() }),
    );
    let theirs = &doc.get(a).unwrap().reactions()[0];
    let ours = &doc.get(b).unwrap().reactions()[0];
    let b_point = doc.get(b).unwrap().play().follow.as_ref().unwrap().points[0].id;
    assert_eq!(
        ours.value.trigger,
        Trigger::Drop {
            at: DropAt::Point(b_point)
        },
        "its own point"
    );
    assert_ne!(ours.id, theirs.id, "a fresh id");
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "copy_reactions",
            json!({ "nodes": [c.to_wire()], "from": a.to_wire() })
        )
        .err()
    );
    assert!(why.contains("snap point"), "{why}");
}

/// `copy_reactions` from a layer with no reactions is refused as nothing to
/// do, rather than answered done with writes that change nothing.
/// flip: `copy_reactions` without its empty check → fails at "refused".
#[test]
fn copy_reactions_from_a_layer_with_none_is_refused() {
    let (mut doc, mut ids, page) = blank();
    let [a, b] = [0, 1].map(|_| {
        run(
            &mut doc,
            &mut ids,
            "create_node",
            json!({ "parent": page.to_wire(), "kind": frame(40.0, 40.0) }),
        )[0]
    });
    let out = answer(
        &doc,
        &mut ids,
        "copy_reactions",
        json!({ "nodes": [b.to_wire()], "from": a.to_wire() }),
    );
    assert!(
        matches!(out, Err(VerbError::Nothing(_))),
        "refused: {:?}",
        out.map(|d| d.tx)
    );
}

/// `set_play_export` writes the HTML export's settings as the card keeps them,
/// refusing a flow that is none (listing the flows) and an `opens` outside a
/// non-empty `flows`.
/// flip: `set_play_export` without its flow check → fails at "lists the flows".
#[test]
fn set_play_export_writes_the_settings_and_refuses_a_flow_that_is_none() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [{ "name": "Checkout", "start": a.to_wire() },
            { "name": "Browse", "start": a.to_wire() }] }),
    );
    let flows: Vec<_> = doc.page(page).unwrap().flows.iter().map(|k| k.id).collect();
    let r = |f: mastik_core::item::ItemId| json!({ "page": page.to_wire(), "flow": f.0.to_wire() });
    run(
        &mut doc,
        &mut ids,
        "set_play_export",
        json!({ "settings": { "flows": [r(flows[1])], "opens": r(flows[1]), "player_bar": false } }),
    );
    let s = doc.play_export();
    assert_eq!(s.flows.len(), 1);
    assert_eq!(s.opens.map(|o| o.flow), Some(flows[1]));
    assert!(
        !s.player_bar && s.device_frame,
        "the rest as written or the default"
    );

    let gone = json!({ "page": page.to_wire(), "flow": "7e5b:999" });
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "set_play_export",
            json!({ "settings": { "flows": [gone] } })
        )
        .err()
    );
    assert!(
        why.contains("Checkout") && why.contains("Browse"),
        "lists the flows: {why}"
    );
    let outside = json!({ "settings": { "flows": [r(flows[0])], "opens": r(flows[1]) } });
    let why = format!(
        "{:?}",
        answer(&doc, &mut ids, "set_play_export", outside).err()
    );
    assert!(why.contains("opens"), "{why}");
}

/// A flow's modes read by collection, as `get_prototype` writes them
/// (`Theme: Dark`) and as a map; a refusal inside a flow names its field; the
/// export takes a flow by its name.
///
/// flip: `flow_names` without `mode_in_collection` → fails at the first `set_flows`.
#[test]
fn flows_read_modes_by_collection_and_name_their_fields() {
    let (mut doc, mut ids, page) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_collection", "args": { "name": "Theme" }, "as": "t" },
            { "verb": "add_mode", "args": { "name": "Dark", "collection": "@t" }, "as": "td" },
            { "verb": "add_collection", "args": { "name": "Contrast" }, "as": "c" },
            { "verb": "add_mode", "args": { "name": "Dark", "collection": "@c" }, "as": "cd" },
        ]),
    );
    let mode = |s: &str| -> mastik_core::ModeId { serde_json::from_value(json!(s)).unwrap() };
    let (theme_dark, contrast_dark) = (mode(&made[1][0]), mode(&made[3][0]));
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [
            { "name": "Night", "start": a.to_wire(), "modes": ["Theme: Dark"] },
            { "name": "Bold", "start": a.to_wire(), "modes": { "Contrast": "Dark" } },
        ] }),
    );
    let flows = &doc.page(page).unwrap().flows;
    assert_eq!(flows[0].modes, vec![theme_dark], "a mode by its collection");
    assert_eq!(
        flows[1].modes,
        vec![contrast_dark],
        "a map of collection to mode"
    );

    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "set_flows",
            json!({ "page": page.to_wire(), "flows": [
                { "name": "Night", "start": a.to_wire(), "values": [[1, 2, 3]] },
            ] })
        )
        .err()
    );
    assert!(
        why.contains("[0]") && why.contains("values"),
        "the field inside the flow: {why}"
    );

    run(
        &mut doc,
        &mut ids,
        "set_play_export",
        json!({ "settings": { "flows": [{ "page": page.to_wire(), "flow": "Bold" }] } }),
    );
    let bold = doc.page(page).unwrap().flows[1].id;
    assert_eq!(doc.play_export().flows[0].flow, bold, "a flow by its name");
}

/// A partial layout item is a patch over the layer's own: writing `shrink` keeps
/// the hug and the size written before it.
///
/// flip: `set_layout_item` writing the item whole → fails at "the hug is kept".
#[test]
fn a_partial_layout_item_keeps_the_rest() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_layout_item",
        json!({ "nodes": [a.to_wire()], "item": { "width": "FitContent", "height": { "Px": 40 } } }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_layout_item",
        json!({ "nodes": [a.to_wire()], "item": { "Shrink": 0 } }),
    );
    let item = *doc.get(a).unwrap().item();
    assert_eq!(item.shrink, 0.0, "the field written");
    assert_eq!(
        item.width,
        mastik_core::container::Dimension::FitContent,
        "the hug is kept"
    );
    assert_eq!(item.height, mastik_core::container::Dimension::Px(40.0));
}

/// A layout item's sizes take CSS's forms: a bare number of px, `"12px"` and
/// `"50%"`.
///
/// flip: `loosen_in` without its `item` arm → fails at the `set_layout_item`.
#[test]
fn a_layout_items_sizes_take_css_lengths() {
    use mastik_core::container::Dimension;
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_layout_item",
        json!({ "nodes": [a.to_wire()],
                "item": { "grow": 1, "basis": 0, "max_width": "50%", "min_height": "12px" } }),
    );
    let item = *doc.get(a).unwrap().item();
    assert_eq!(item.basis, Dimension::Px(0.0), "a bare number is px");
    assert_eq!(item.max_width, Dimension::Percent(50.0));
    assert_eq!(item.min_height, Dimension::Px(12.0));
}

/// A new layer given `x` or `y` in a parent whose layout places it is made, and
/// the answer says the place was left out, naming `set_insets`; placed outside a
/// layout it lands there and nothing is said.
///
/// flip: `place_corner` without its `laid_out_place` note → fails at "noted in a flex".
#[test]
fn a_place_in_a_laid_out_parent_is_noted() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(300.0, 300.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [f.to_wire()], "display": { "Flex": { "gap": 8 } } }),
    );
    let args = json!({ "parent": f.to_wire(), "kind": rect(40.0, 40.0), "x": 100, "y": 50 });
    let said = answer(&doc, &mut ids, "create_node", args).unwrap().said;
    assert!(
        said.as_deref().is_some_and(|s| s.contains("set_insets")),
        "noted in a flex: {said:?}"
    );
    let text = json!({ "parent": f.to_wire(), "text": "Hi", "y": 50 });
    let said = answer(&doc, &mut ids, "create_text", text).unwrap().said;
    assert!(said.is_some_and(|s| s.contains("left out")), "a text too");
    let free = answer(
        &doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(40.0, 40.0), "x": 500, "y": 50 }),
    )
    .unwrap();
    assert_eq!(free.said, None, "nothing said outside a layout");
    let free = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(40.0, 40.0), "x": 500, "y": 50 }),
    )[0];
    let drawn = Resolved::rebuild(&doc).world_bounds(free).unwrap();
    assert_eq!(
        (drawn.x0, drawn.y0),
        (500.0, 50.0),
        "placed outside a layout"
    );
}

/// Making a component of a keyed layer says its keys now play on the main's
/// timeline, which plays only through instances; an unkeyed one says nothing.
///
/// flip: `make_component` without its `keyed` arm → fails at "says where its keys play".
#[test]
fn making_a_keyed_layer_a_component_says_where_its_keys_play() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, ..] = motion_page(&mut doc, &mut ids, page);
    let plain = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": screen.to_wire(), "kind": rect(20.0, 20.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "Opacity",
                "keys": [{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }] }),
    );
    let keyed = answer(
        &doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [card.to_wire()] }),
    )
    .unwrap();
    assert!(
        keyed
            .said
            .as_deref()
            .is_some_and(|s| s.contains("place one")),
        "says where its keys play: {:?}",
        keyed.said
    );
    let quiet = answer(
        &doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [plain.to_wire()] }),
    )
    .unwrap();
    assert_eq!(quiet.said, None);
}

/// `leave_instance` leaves an instance of the new main where the layer stood, at
/// its index and box, and moves the main onto the page beside every layer there,
/// its top at its screen's; a reaction, a path track, a scroll effect and a
/// scroll drive naming the layer now name the instance's copy of it; a layer
/// already on the page is refused.
///
/// flip: `leave_instance` reparenting the main into its old parent → fails at "the main sits on the page";
/// `leave_instance` without `pointed_at_copies` → fails at "now names the instance's copy";
/// `pointed_at_copies` without its tracks, play or timeline arm → fails at that one's
/// "names the copy".
#[test]
fn make_component_can_leave_an_instance_in_its_place() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, ..] = motion_page(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "set_transform",
        json!({ "node": card.to_wire(), "transform": [1, 0, 0, 1, 30, 50] }),
    );
    let button = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": screen.to_wire(), "kind": rect(20.0, 20.0), "name": "Go" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [button.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [{ "ScrollTo": { "layer": card.to_wire() } }] }
        ] }),
    );
    // The button travels the card's outline and fades with its scroll; the
    // screen's timeline follows the card's scroll.
    {
        use mastik_core::motion::{Drive, Ease, Key, Property, Timeline, Track, Value};
        let key = |ms, v| Key {
            ms,
            value: Value::Number(v),
            ease: Ease::default(),
        };
        let along = mastik_core::Keyed::new(
            ids.mint_item(),
            Track {
                property: Property::Path {
                    layer: card,
                    turn: false,
                },
                keys: vec![key(0, 0.0), key(400, 1.0)],
                by_parent: false,
            },
        );
        doc.apply(&Transaction(vec![
            Operation::SetTracks {
                id: button,
                tracks: vec![along],
            },
            Operation::SetPlay {
                id: button,
                play: mastik_core::prototype::LayerPlay {
                    scroll_effect: Some(mastik_core::prototype::ScrollEffect {
                        frame: Some(card),
                        from: 0.0,
                        to: 100.0,
                        props: Vec::new(),
                    }),
                    ..Default::default()
                },
            },
            Operation::SetTimeline {
                id: screen,
                timeline: Some(Timeline {
                    drive: Drive::Scroll {
                        frame: Some(card),
                        from: 0.0,
                        to: 100.0,
                    },
                    ..Default::default()
                }),
            },
        ]))
        .expect("fixture: the card named by a track, a play and a drive");
    }
    let res = Resolved::rebuild(&doc);
    let was = res.world_bounds(card).unwrap();
    let index = doc
        .get(screen)
        .unwrap()
        .children()
        .iter()
        .position(|c| *c == card);
    let right = doc
        .get(page)
        .unwrap()
        .children()
        .iter()
        .filter_map(|id| res.world_bounds(*id))
        .map(|b| b.x1)
        .fold(f64::MIN, f64::max);
    let made = run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [card.to_wire()], "leave_instance": true }),
    );
    let [main, instance] = made[..] else {
        panic!("answers the main and the instance: {made:?}")
    };
    assert_eq!(
        doc.get(main).unwrap().parent(),
        Some(page),
        "the main sits on the page"
    );
    assert_eq!(doc.get(instance).unwrap().parent(), Some(screen));
    assert_eq!(
        doc.get(screen)
            .unwrap()
            .children()
            .iter()
            .position(|c| *c == instance),
        index,
        "the instance keeps the layer's place in the stack"
    );
    assert_eq!(mastik_core::component::main_of(&doc, instance), Some(main));
    // The main wraps the card, so the instance's copy of the card is its child.
    let copy = doc.get(instance).unwrap().children()[0];
    let go = doc.get(button).unwrap().reactions()[0].actions[0]
        .value
        .clone();
    assert!(
        matches!(go, mastik_core::prototype::Action::ScrollTo { layer, .. } if layer == copy),
        "a reaction naming the layer now names the instance's copy: {go:?}"
    );
    let b = doc.get(button).unwrap();
    assert_eq!(
        b.tracks()[0].property.path(),
        Some((copy, false)),
        "the path track names the copy"
    );
    assert_eq!(
        b.play().layer_target(),
        Some(copy),
        "the scroll effect names the copy"
    );
    assert!(
        matches!(
            doc.get(screen).unwrap().timeline().map(|t| t.drive),
            Some(mastik_core::motion::Drive::Scroll { frame: Some(f), .. }) if f == copy
        ),
        "the scroll drive names the copy"
    );
    let res = Resolved::rebuild(&doc);
    let now = res.world_bounds(instance).unwrap();
    assert!(
        (now.x0 - was.x0).abs() < 1e-6 && (now.y0 - was.y0).abs() < 1e-6,
        "the instance stands where the layer was: {now:?} vs {was:?}"
    );
    let moved = res.world_bounds(main).unwrap();
    assert!(
        (moved.x0 - (right + mastik_core::build::MAIN_GAP)).abs() < 1e-6 && moved.y0.abs() < 1e-6,
        "the main sits beside the page's layers at its screen's top: {moved:?}"
    );
    let on_page = answer(
        &doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [screen.to_wire()], "leave_instance": true }),
    );
    assert!(
        matches!(on_page, Err(VerbError::Nothing(why)) if why.contains("already sits on the page")),
        "{on_page:?}"
    );
}

/// Keying a main that sits inside a screen says its keys play on its own
/// timeline, not the screen's, in the answer and beside a design-time refusal.
///
/// flip: `main_in_screen` answering `None` → fails at "says whose timeline".
#[test]
fn keying_a_main_inside_a_screen_says_whose_timeline_it_is() {
    let (mut doc, mut ids, page) = blank();
    let [_, card, ..] = motion_page(&mut doc, &mut ids, page);
    let main = run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [card.to_wire()] }),
    );
    let main = main.first().copied().unwrap_or(card).to_wire();
    let fade = json!({ "node": main, "property": "Opacity",
                       "keys": [{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }] });
    let said = answer(&doc, &mut ids, "set_track", fade).unwrap().said;
    assert!(
        said.as_deref()
            .is_some_and(|s| s.contains("not on “Screen”'s")),
        "says whose timeline: {said:?}"
    );
    let grow = json!({ "node": main, "property": "ScaleX",
                       "keys": [{ "ms": 0, "value": 0.9 }, { "ms": 400, "value": 1 }] });
    let why = refused_why(&doc, &mut ids, "set_track", grow);
    assert!(why.contains("its own timeline"), "{why}");
}

/// A *Set mode* takes its mode as `Collection: Mode`, as a flow does; an *Add
/// row* takes its cells as a map of column to expression; a flex's `wrap` takes
/// a switch.
///
/// flip: `tagged_names` without its `cells` map arm → fails at the `set_reactions`.
#[test]
fn reactions_and_layouts_take_agents_spellings() {
    let (mut doc, mut ids, page) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "add_collection", "args": { "name": "Theme" }, "as": "t" },
            { "verb": "add_mode", "args": { "name": "Dark", "collection": "@t" }, "as": "td" },
            { "verb": "add_collection", "args": { "name": "Contrast" }, "as": "c" },
            { "verb": "add_mode", "args": { "name": "Dark", "collection": "@c" } },
            { "verb": "add_table", "args": { "name": "Cart", "columns": ["Name", "Qty"] } },
        ]),
    );
    let theme_dark: mastik_core::ModeId = serde_json::from_value(json!(made[1][0])).unwrap();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "actions": [
            { "SetMode": { "mode": "Theme: Dark" } },
            { "AddRow": { "table": "Cart", "cells": { "Name": "\"Mug\"", "Qty": "1" } } },
        ] }] }),
    );
    let actions = &doc.get(a).unwrap().reactions()[0].actions;
    assert!(
        matches!(&actions[0].value, mastik_core::prototype::Action::SetMode { mode, .. } if *mode == theme_dark),
        "the mode by its collection: {:?}",
        actions[0].value
    );
    assert!(
        matches!(&actions[1].value, mastik_core::prototype::Action::AddRow { cells, .. } if cells.len() == 2),
        "both cells: {:?}",
        actions[1].value
    );
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [a.to_wire()], "display": { "Flex": { "wrap": true } } }),
    );
    let wraps = format!("{:?}", doc.get(a).unwrap().display());
    assert!(wraps.contains("wrap: Wrap"), "a switch: {wraps}");
}

/// A *Change to* written on a layer of a main variant switches that main when
/// it names no instance, and smart animates when it names no transition; a
/// variable of the wrong kind for a field is refused naming both kinds.
///
/// flip: `actions_in` without its default instance → fails at the `set_reactions`.
#[test]
fn a_change_to_defaults_to_its_own_instance() {
    let (mut doc, mut ids, page) = blank();
    let made = script(
        &mut doc,
        &mut ids,
        json!([
            { "verb": "create_node", "args": { "parent": "@page", "kind": frame(40.0, 20.0) }, "as": "a" },
            { "verb": "create_node", "args": { "parent": "@page", "kind": frame(40.0, 20.0), "x": 60 }, "as": "b" },
            { "verb": "make_component", "args": { "nodes": ["@a"] }, "as": "ma" },
            { "verb": "make_component", "args": { "nodes": ["@b"] }, "as": "mb" },
            { "verb": "combine_as_variants", "args": { "nodes": ["@ma", "@mb"] } },
        ]),
    );
    let id = |s: &str| NodeId::from_wire(s).unwrap();
    let (ma, mb) = (id(&made[2][0]), id(&made[3][0]));
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [ma.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [{ "ChangeState": { "to": mb.to_wire() } }] },
        ] }),
    );
    let action = &doc.get(ma).unwrap().reactions()[0].actions[0].value;
    let mastik_core::prototype::Action::ChangeState {
        instance,
        transition,
        ..
    } = action
    else {
        panic!("{action:?}");
    };
    assert_eq!(*instance, ma, "the main's own");
    assert_eq!(
        transition.kind,
        mastik_core::prototype::TransitionKind::SmartAnimate,
        "a state change goes no way"
    );

    let t = run(
        &mut doc,
        &mut ids,
        "create_text",
        json!({ "parent": page.to_wire(), "text": "3 items" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "add_variable",
        json!({ "name": "Count", "kind": "number" }),
    );
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "bind_variable",
            json!({ "nodes": [t.to_wire()], "field": "content", "variable": "Count" })
        )
        .err()
    );
    assert!(
        why.contains("number variable") && why.contains("string"),
        "both kinds named: {why}"
    );
}

/// `get_tree` carries reactions and play settings in `set_reactions`' short
/// forms, keeping the id of a layer a reaction targets; `insert_subtree` writes
/// them back, a target inside the tree moved to its copy and one outside kept. A
/// copy writes its reactions too, so a new instance follows its new main.
///
/// flip: `tree` not calling `put_prototype` → fails at the frame's `play`;
/// `tree_reactions` not remapping → fails at "the target inside moves".
#[test]
fn get_tree_and_insert_subtree_carry_reactions() {
    let (mut doc, mut ids, page) = blank();
    let make = |doc: &mut Document, ids: &mut IdSource, parent: NodeId, kind: Value| {
        run(
            doc,
            ids,
            "create_node",
            json!({ "parent": parent.to_wire(), "kind": kind }),
        )[0]
    };
    let f = make(&mut doc, &mut ids, page, frame(300.0, 300.0));
    let b = make(&mut doc, &mut ids, page, frame(100.0, 100.0));
    let card = make(&mut doc, &mut ids, f, rect(50.0, 50.0));
    let button = make(&mut doc, &mut ids, f, rect(20.0, 20.0));
    let main = make(&mut doc, &mut ids, f, frame(30.0, 30.0));
    run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [main.to_wire()] }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [main.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [{ "Navigate": { "to": b.to_wire() } }] }
        ] }),
    );
    let instance = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": f.to_wire() }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [button.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [
                { "ScrollTo": { "layer": card.to_wire() } },
                { "Navigate": { "to": b.to_wire() } },
            ] }
        ] }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [f.to_wire()], "play": { "scroll": "Vertical" } }),
    );
    let read = verbs::tree(&doc, f).expect("a tree");
    let kids = read["children"].as_array().unwrap();
    assert_eq!(read["play"], json!({ "scroll": "Vertical" }), "{read}");
    assert!(
        kids[1]["reactions"][0]["actions"][0]["ScrollTo"].is_object(),
        "the reactions are read: {read}"
    );
    assert_eq!(
        kids[0]["id"],
        json!(card.to_wire()),
        "a target keeps its id"
    );
    assert_eq!(
        kids[3]["reactions"], kids[2]["reactions"],
        "the instance's are its main's: {read}"
    );
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": read }),
    )[0];
    let made = doc.get(copy).unwrap().children().to_vec();
    let actions = doc.get(made[1]).unwrap().reactions()[0].actions.clone();
    use mastik_core::prototype::Action;
    assert!(
        matches!(actions[0].value, Action::ScrollTo { layer, .. } if layer == made[0]),
        "the target inside moves: {:?}",
        actions[0].value
    );
    assert!(
        matches!(actions[1].value, Action::Navigate { to, .. } if to == b),
        "the target outside stays"
    );
    assert_eq!(
        doc.get(made[3]).unwrap().reactions(),
        doc.get(made[2]).unwrap().reactions(),
        "the new instance follows the new main"
    );
    assert_eq!(
        doc.get(copy).unwrap().play(),
        doc.get(f).unwrap().play(),
        "the play settings"
    );
    let _ = instance;
}

/// `set_play` and a tree layer's `play` give each snap point written without an
/// `id` one of its own, as a reaction's actions are given theirs.
///
/// flip: `play_in` not minting point ids → `set_play` is refused at its `run`;
/// the tree's `play` read without `play_in` → `insert_subtree` is refused.
#[test]
fn set_play_gives_snap_points_their_ids() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(40.0, 40.0) }),
    )[0];
    let play = json!({ "follow": { "range": "Points", "release": "Snaps", "points": [
        { "name": "Open", "x": 200.0, "y": 0.0 },
        { "name": "Half", "x": 100.0, "y": 0.0 },
    ] } });
    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [a.to_wire()], "play": play }),
    );
    let points = doc.get(a).unwrap().play().follow.clone().unwrap().points;
    assert_eq!(points.len(), 2);
    assert_ne!(points[0].id, points[1].id, "each point its own id");
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": { "kind": rect(40.0, 40.0), "play": play } }),
    )[0];
    let points = doc.get(made).unwrap().play().follow.clone().unwrap().points;
    assert_eq!(points.len(), 2, "the tree's points");
}

/// `set_reactions` and `set_flows` take a variable, mode, script, table or
/// column by its name where they take its id, as a top-level id parameter does;
/// a name that is none is refused naming its path, an id is kept as it is, and a
/// name that reads as an id (`4:3`) is taken as the name when no id matches.
///
/// flip: `by_names` not reading a `[Reaction]` → fails at the first `run`;
/// `reaction_names` not reading a row action's cells → the same `run`, at
/// `cells[0].column`; `by_names` not reading a `[Flow]` → fails at the flows'
/// `run`; `id_field` keeping every id-shaped string → fails at "the mode by name".
#[test]
fn reactions_and_flows_take_names_for_ids() {
    use mastik_core::prototype::{Action, Trigger};
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "add_variable",
        json!({ "kind": "number", "name": "Count" }),
    );
    run(&mut doc, &mut ids, "add_mode", json!({ "name": "Dark" }));
    run(
        &mut doc,
        &mut ids,
        "add_script",
        json!({ "name": "Shuffle", "source": "" }),
    );
    run(
        &mut doc,
        &mut ids,
        "add_table",
        json!({ "name": "Cart", "columns": ["Item", "Qty"], "rows": [] }),
    );
    let count = doc.variables().ids_named("Count")[0];
    let cart = doc.data_sets()[0].id;
    let qty = doc.data_sets()[0].table.columns[1].id;
    let reactions = json!([
        { "trigger": { "VariableChanges": { "var": "Count" } }, "actions": [
            { "SetMode": { "mode": "Dark" } },
        ] },
        { "trigger": "Click", "actions": [
            { "SetVariable": { "var": "Count", "change": "Toggle" } },
            { "RunScript": { "script": "Shuffle" } },
            { "AddRow": { "table": "Cart", "cells": [{ "column": "Qty", "to": "1" }] } },
            { "Conditional": { "branches": [{ "when": "true", "actions": [
                { "DeleteRow": { "table": "Cart", "row": "Opened" } },
            ] }] } },
        ] },
    ]);
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": reactions }),
    );
    let held = doc.get(a).unwrap().reactions().to_vec();
    assert!(matches!(held[0].trigger, Trigger::VariableChanges { var } if var == count));
    let actions: Vec<&Action> = held[1].actions.iter().map(|k| &k.value).collect();
    assert!(matches!(actions[0], Action::SetVariable { var, .. } if *var == count));
    assert!(
        matches!(actions[2], Action::AddRow { table, cells, .. } if *table == cart && cells[0].column == qty),
        "the column: {:?}",
        actions[2]
    );
    let Action::Conditional { branches, .. } = actions[3] else {
        panic!()
    };
    assert!(
        matches!(branches[0].actions[0].value, Action::DeleteRow { table, .. } if table == cart)
    );

    let wrong = json!([{ "trigger": "Click", "actions": [{ "RunScript": { "script": "Nope" } }] }]);
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "set_reactions",
            json!({ "nodes": [a.to_wire()], "reactions": wrong })
        )
        .err()
    );
    assert!(
        why.contains("[0].actions[0]") && why.contains("Nope"),
        "{why}"
    );

    run(
        &mut doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [
            { "name": "Main", "start": a.to_wire(), "modes": ["Dark"], "values": [["Count", { "number": 3 }]] },
        ] }),
    );
    let flow = &doc.page(page).unwrap().flows[0];
    assert_eq!(flow.values[0].0, count, "the flow's variable");

    run(&mut doc, &mut ids, "add_mode", json!({ "name": "4:3" }));
    run(
        &mut doc,
        &mut ids,
        "add_table",
        json!({ "name": "16:9", "columns": ["Item"], "rows": [] }),
    );
    let ratio = doc
        .variables()
        .modes()
        .find(|m| m.name == "4:3")
        .unwrap()
        .id;
    let wide = doc
        .data_sets()
        .iter()
        .find(|d| d.name == "16:9")
        .unwrap()
        .id;
    let reactions = json!([{ "trigger": "Click", "actions": [
        { "SetMode": { "mode": "4:3" } },
        { "AddRow": { "table": "16:9", "cells": [] } },
    ] }]);
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": reactions }),
    );
    let held = &doc.get(a).unwrap().reactions()[0].actions;
    assert!(
        matches!(held[0].value, Action::SetMode { mode, .. } if mode == ratio),
        "the mode by name though it reads as an id: {held:?}"
    );
    assert!(
        matches!(held[1].value, Action::AddRow { table, .. } if table == wide),
        "the table by name though it reads as an id: {held:?}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [
            { "name": "Main", "start": a.to_wire(), "modes": ["4:3"] },
        ] }),
    );
    assert_eq!(
        doc.page(page).unwrap().flows[0].modes,
        vec![ratio],
        "the flow's mode by name"
    );
}

/// A main's `set_reactions` moving an action, id kept, to another reaction lands
/// when a copy overrode the reaction it left: the moved action takes a fresh id,
/// so the copy, keeping its own version of that reaction, holds no id twice.
///
/// flip: `set_reactions` without `moved_actions_reminted` → the move's `run`
/// is refused with two actions sharing an id.
#[test]
fn a_main_moving_an_action_between_reactions_lands_past_a_copys_override() {
    use mastik_core::prototype::Action;
    let (mut doc, mut ids, page) = blank();
    let screen = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let shape = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(20.0, 20.0) }),
    )[0];
    let main = run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [shape.to_wire()] }),
    )[0];
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": page.to_wire(), "x": 300, "y": 0 }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [main.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [{ "Navigate": { "to": screen.to_wire() } }, "Back"] },
            { "trigger": "HoverEnter", "actions": ["Back"] },
        ] }),
    );
    let mut own = doc.get(inst).unwrap().reactions().to_vec();
    assert_eq!(own.len(), 2, "the copy has the main's reactions");
    let Action::Navigate { keep_scroll, .. } = &mut own[0].value.actions[0].value else {
        panic!("a navigate first")
    };
    *keep_scroll = true;
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [inst.to_wire()], "reactions": serde_json::to_value(&own).unwrap() }),
    );

    let mut moved = doc.get(main).unwrap().reactions().to_vec();
    let x = moved[0].value.actions.remove(0);
    moved[1].value.actions.push(x);
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [main.to_wire()], "reactions": serde_json::to_value(&moved).unwrap() }),
    );
    let on_main = doc.get(main).unwrap().reactions();
    assert_eq!(
        (on_main[0].actions.len(), on_main[1].actions.len()),
        (1, 2),
        "the main's action moved"
    );
    let on_copy = doc.get(inst).unwrap().reactions();
    assert!(
        mastik_core::prototype::check(on_copy).is_ok(),
        "the copy holds no id twice"
    );
    assert!(
        matches!(
            on_copy[0].actions[0].value,
            Action::Navigate {
                keep_scroll: true,
                ..
            }
        ),
        "the copy keeps its override"
    );
}

/// A screen action or a flow's start naming a layer that is there but is no
/// frame is refused at its path, and so is *Change to* naming a layer that is
/// no component main, since play would pass over each; a target that is gone is
/// kept, since targets dangle.
///
/// flip: `targets_checked` not called from `set_reactions` → fails at "Navigate
/// to a rectangle"; its `ChangeState` arm left out → fails at "Change to a
/// rectangle"; the arm's `to` check, the `SwapOverlay` arm, the `Conditional`
/// recursion or `tree_reactions_checked`'s call left out → fails at its own assertion;
/// `set_flows` without its start check → fails at "a flow".
#[test]
fn a_link_to_the_wrong_kind_of_layer_is_refused() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": a.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let refused = |doc: &Document, ids: &mut IdSource, action: Value| {
        let reactions = json!([{ "trigger": "Click", "actions": [action] }]);
        let out = answer(
            doc,
            ids,
            "set_reactions",
            json!({ "nodes": [r.to_wire()], "reactions": reactions }),
        );
        format!("{:?}", out.err())
    };
    let why = refused(&doc, &mut ids, json!({ "Navigate": { "to": r.to_wire() } }));
    assert!(
        why.contains("[0].actions[0].Navigate.to") && why.contains("frame"),
        "Navigate to a rectangle: {why}"
    );
    let why = refused(
        &doc,
        &mut ids,
        json!({ "OpenOverlay": { "overlay": r.to_wire() } }),
    );
    assert!(why.contains("overlay"), "an overlay of a rectangle: {why}");
    let why = refused(
        &doc,
        &mut ids,
        json!({ "ChangeState": { "instance": r.to_wire(), "to": r.to_wire() } }),
    );
    assert!(why.contains("ChangeState"), "Change to a rectangle: {why}");
    let shape = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(20.0, 20.0) }),
    )[0];
    let main = run(
        &mut doc,
        &mut ids,
        "make_component",
        json!({ "nodes": [shape.to_wire()] }),
    )[0];
    let inst = run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": a.to_wire(), "x": 0, "y": 0 }),
    )[0];
    let why = refused(
        &doc,
        &mut ids,
        json!({ "ChangeState": { "instance": inst.to_wire(), "to": r.to_wire() } }),
    );
    assert!(
        why.contains("ChangeState.to"),
        "an instance changed to a rectangle: {why}"
    );
    let why = refused(
        &doc,
        &mut ids,
        json!({ "SwapOverlay": { "overlay": r.to_wire() } }),
    );
    assert!(
        why.contains("SwapOverlay.overlay"),
        "a swap to a rectangle: {why}"
    );
    let why = refused(
        &doc,
        &mut ids,
        json!({ "Conditional": {
            "branches": [{ "when": "true", "actions": [{ "Navigate": { "to": r.to_wire() } }] }],
        } }),
    );
    assert!(
        why.contains("branches[0].actions[0].Navigate.to"),
        "a branch navigating to a rectangle: {why}"
    );
    let tree = json!({ "kind": frame(10.0, 10.0), "reactions": [{ "trigger": "Click",
        "actions": [{ "Navigate": { "to": r.to_wire() } }] }] });
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "insert_subtree",
            json!({ "parent": page.to_wire(), "tree": tree })
        )
        .err()
    );
    assert!(
        why.contains("Navigate.to"),
        "a tree's reaction navigating to a rectangle: {why}"
    );
    for kept in [
        json!({ "Navigate": { "to": a.to_wire() } }),
        json!({ "Navigate": { "to": "7e5b:999" } }),
    ] {
        assert_eq!(
            refused(&doc, &mut ids, kept.clone()),
            "None",
            "kept: {kept}"
        );
    }
    let out = answer(
        &doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [{ "name": "Main", "start": r.to_wire() }] }),
    );
    let why = format!("{:?}", out.err());
    assert!(why.contains("[0].start"), "a flow: {why}");
}

/// *When scrolled past* is refused watching a layer that does not scroll or at
/// a point no scroll offset reaches; a frame that is gone is let through.
///
/// flip: `set_reactions` without `trigger_checked` → fails at "a rectangle";
/// `trigger_checked` without its range test → fails at "a negative point".
#[test]
fn a_scroll_trigger_that_never_fires_is_refused() {
    let (mut doc, mut ids, page) = blank();
    let f = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let still = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": f.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [f.to_wire()], "play": { "scroll": "Vertical" } }),
    );
    let answer_of = |doc: &Document, ids: &mut IdSource, frame: &str, at: f64| {
        let reactions = json!([{ "trigger": { "ScrollPast": { "frame": frame, "at": at } },
            "actions": ["Back"] }]);
        format!(
            "{:?}",
            answer(
                doc,
                ids,
                "set_reactions",
                json!({ "nodes": [r.to_wire()], "reactions": reactions }),
            )
            .err()
        )
    };
    let why = answer_of(&doc, &mut ids, &r.to_wire(), 200.0);
    assert!(why.contains("ScrollPast.frame"), "a rectangle: {why}");
    let why = answer_of(&doc, &mut ids, &still.to_wire(), 200.0);
    assert!(
        why.contains("ScrollPast.frame"),
        "a frame that does not scroll: {why}"
    );
    let why = answer_of(&doc, &mut ids, &f.to_wire(), -50.0);
    assert!(why.contains("ScrollPast.at"), "a negative point: {why}");
    assert_eq!(answer_of(&doc, &mut ids, &f.to_wire(), 200.0), "None");
    assert_eq!(answer_of(&doc, &mut ids, "7e5b:999", 200.0), "None", "gone");
}

/// A tree's reaction naming one of the tree's own layers is judged by what the
/// tree makes that layer, as `set_reactions` judges a document layer.
///
/// flip: `tree_reactions_checked` judging by the document alone → fails at "a
/// group of the tree".
#[test]
fn a_tree_reaction_to_its_own_layer_is_judged_by_that_layer() {
    let (doc, mut ids, page) = blank();
    let tree_to = |target: Value| {
        json!({ "kind": frame(200.0, 200.0), "children": [
            target,
            { "kind": rect(10.0, 10.0), "reactions": [{ "trigger": "Click",
                "actions": [{ "Navigate": { "to": "aa:9" } }] }] },
        ] })
    };
    let group = json!({ "id": "aa:9", "kind": "Group",
        "children": [{ "kind": rect(10.0, 10.0) }] });
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "insert_subtree",
            json!({ "parent": page.to_wire(), "tree": tree_to(group) }),
        )
        .err()
    );
    assert!(why.contains("Navigate.to"), "a group of the tree: {why}");
    let kept = answer(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(),
            "tree": tree_to(json!({ "id": "aa:9", "kind": frame(50.0, 50.0) })) }),
    );
    assert!(kept.is_ok(), "a frame of the tree: {:?}", kept.err());
}

/// A flow's or reaction's field it has no place for is refused listing the
/// fields, never dropped; a flow's `values` take an object of bare values by
/// variable name; an input names its variable by name; and a prototype struct
/// or action's unknown or missing field lists that place's fields.
///
/// flip: `keyed_arg` without `keyed_extra` → fails at "a flow's unknown field";
/// `tree_reactions` without it → fails at "a tree's reaction";
/// `flow_names` without the object arm → the `set_flows` run is refused;
/// `play_fields` answering `None` → fails at "the overlay's fields";
/// `tree_ops` without `play_names` → the tree's `insert_subtree` is refused;
/// `model_fields` without its one-key arm → fails at "a field right under an
/// action"; `play_fields` without its `cells` arm → fails at "a cell's fields".
#[test]
fn prototype_fields_are_refused_by_name_and_values_take_names() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    let t = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": a.to_wire(), "kind": { "Text": { "content": "", "style": { "font_size": 16 } } } }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "add_variable",
        json!({ "name": "Filter", "kind": "string" }),
    );
    let filter = doc
        .variables()
        .iter()
        .find(|v| v.name == "Filter")
        .unwrap()
        .id;
    let refusal = |doc: &Document, ids: &mut IdSource, verb: &str, args: Value| {
        format!("{:?}", answer(doc, ids, verb, args).err())
    };

    let why = refusal(
        &doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [{ "name": "Main", "start": a.to_wire(), "variables": {} }] }),
    );
    assert!(
        why.contains("[0].variables") && why.contains("`values`"),
        "a flow's unknown field: {why}"
    );
    let why = refusal(
        &doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "when": 1, "actions": [] }] }),
    );
    assert!(
        why.contains("[0].when") && why.contains("`trigger`"),
        "a reaction's unknown field: {why}"
    );
    let tree = json!({ "kind": frame(10.0, 10.0),
        "reactions": [{ "trigger": "Click", "when": 1, "actions": [] }] });
    let why = refusal(
        &doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": page.to_wire(), "tree": tree }),
    );
    assert!(why.contains("[0].when"), "a tree's reaction: {why}");

    run(
        &mut doc,
        &mut ids,
        "set_flows",
        json!({ "page": page.to_wire(), "flows": [
            { "name": "Main", "start": a.to_wire(), "values": { "Filter": "Fix" } },
        ] }),
    );
    let flow = &doc.page(page).unwrap().flows[0];
    assert_eq!(flow.values.len(), 1, "values by name");
    assert_eq!(flow.values[0].0, filter);

    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [t.to_wire()], "play": { "input": { "var": "Filter" } } }),
    );
    let input = doc.get(t).unwrap().play().input.clone();
    assert_eq!(input.unwrap().var, filter, "an input by name");
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": a.to_wire(), "tree": {
            "kind": { "Text": { "content": "", "style": { "font_size": 16 } } },
            "play": { "input": { "var": "Filter" } } } }),
    )[0];
    let input = doc.get(made).unwrap().play().input.clone();
    assert_eq!(input.unwrap().var, filter, "a tree's input by name");

    let why = refusal(
        &doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "actions": [
            { "OpenOverlay": { "overlay": a.to_wire(), "settings": { "close_on_outside": true } } },
        ] }] }),
    );
    assert!(
        why.contains("`close_outside`"),
        "the overlay's fields: {why}"
    );
    let why = refusal(
        &doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click", "actions": [
            { "EditRow": { "row": "This" } },
        ] }] }),
    );
    assert!(
        why.contains("`table`") && why.contains("`cells`"),
        "an action's fields: {why}"
    );

    run(
        &mut doc,
        &mut ids,
        "add_table",
        json!({ "name": "Tasks", "columns": ["Status"] }),
    );
    let edit = |body: Value| {
        json!({ "nodes": [a.to_wire()], "reactions": [{ "trigger": "Click",
            "actions": [{ "EditRow": body }] }] })
    };
    let why = refusal(
        &doc,
        &mut ids,
        "set_reactions",
        edit(json!({ "table": "Tasks", "row": "Opened", "values": {} })),
    );
    assert!(
        why.contains("`values`") && why.contains("`cells`"),
        "a field right under an action: {why}"
    );
    let why = refusal(
        &doc,
        &mut ids,
        "set_reactions",
        edit(json!({ "table": "Tasks", "row": "Opened",
            "cells": [{ "column": "Status", "value": "Done" }] })),
    );
    assert!(
        why.contains("`column`") && why.contains("`to`"),
        "a cell's fields: {why}"
    );
}

/// A word written as a key with a value (`{"visible": true}`) is refused saying
/// to write the word alone.
///
/// flip: `explain` without its `expected unit` arm → fails at "the word alone".
#[test]
fn a_word_written_with_a_value_is_refused_with_the_word() {
    let (mut doc, mut ids, page) = blank();
    let a = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(100.0, 100.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "add_variable",
        json!({ "name": "Shown", "kind": "boolean" }),
    );
    let why = format!(
        "{:?}",
        answer(
            &doc,
            &mut ids,
            "bind_variable",
            json!({ "nodes": [a.to_wire()], "field": { "visible": true }, "variable": "Shown" }),
        )
        .err()
    );
    assert!(
        why.contains("the word \\\"visible\\\""),
        "the word alone: {why}"
    );
}

/// A link's transition reads back as it is: a smart animate's side survives
/// `reactions_value` and `set_reactions` on a page whose default shares it,
/// and a tree read on one page and inserted on another whose default differs
/// keeps every transition, a child's included; a child's link written without
/// one takes the destination page's.
///
/// flip: `reactions_value` dropping a smart animate's side equal to the base's →
/// fails at "the side survives"; `put_prototype` tightening against the page →
/// fails at "kept on another page"; `tree_reactions` reading the base from the
/// child's own parent → fails at "the destination page's default".
#[test]
fn transitions_read_back_as_they_are() {
    use mastik_core::prototype::{Action, Direction, PagePlay, Transition, TransitionKind};
    let (mut doc, mut ids, page) = blank();
    let make = |doc: &mut Document, ids: &mut IdSource, parent: NodeId, kind: Value| {
        run(
            doc,
            ids,
            "create_node",
            json!({ "parent": parent.to_wire(), "kind": kind }),
        )[0]
    };
    let f = make(&mut doc, &mut ids, page, frame(300.0, 300.0));
    let b = make(&mut doc, &mut ids, page, frame(100.0, 100.0));
    let button = make(&mut doc, &mut ids, f, rect(20.0, 20.0));
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [button.to_wire()], "reactions": [
            { "trigger": "Click", "actions": [
                { "Navigate": { "to": b.to_wire(),
                    "transition": { "kind": "SmartAnimate", "direction": "Left" } } },
                { "OpenOverlay": { "overlay": b.to_wire() } },
            ] }
        ] }),
    );
    let held = doc.get(button).unwrap().reactions().to_vec();
    let transitions = |doc: &Document, id: NodeId| -> Vec<Transition> {
        doc.get(id).unwrap().reactions()[0]
            .actions
            .iter()
            .filter_map(|k| match k.value {
                Action::Navigate { transition, .. } | Action::OpenOverlay { transition, .. } => {
                    Some(transition)
                }
                _ => None,
            })
            .collect()
    };
    let start = transitions(&doc, button);
    assert_eq!(start[0].direction, Direction::Left, "fixture: a side");
    assert_eq!(start[1], Transition::default(), "fixture: the page's");

    let read = verbs::reactions_value(&doc, &held, &Transition::default());
    run(
        &mut doc,
        &mut ids,
        "set_reactions",
        json!({ "nodes": [button.to_wire()], "reactions": read }),
    );
    assert_eq!(
        transitions(&doc, button),
        start,
        "the side survives: {read}"
    );

    let other = run(&mut doc, &mut ids, "add_page", json!({ "name": "Other" }))[0];
    doc.apply(&Transaction(vec![Operation::SetPagePlay {
        id: other,
        play: PagePlay {
            transition: Transition {
                kind: TransitionKind::Push,
                direction: Direction::Right,
                ..Transition::default()
            },
            ..PagePlay::default()
        },
    }]))
    .unwrap();
    let tree = verbs::tree(&doc, f).expect("a tree");
    let copy = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": other.to_wire(), "tree": tree }),
    )[0];
    let child = doc.get(copy).unwrap().children()[0];
    assert_eq!(transitions(&doc, child), start, "kept on another page");

    // A child's link written without a transition takes the page it goes into.
    let written = json!({ "kind": frame(100.0, 100.0), "children": [
        { "kind": rect(20.0, 20.0), "reactions": [
            { "trigger": "Click", "actions": [{ "Navigate": { "to": b.to_wire() } }] }
        ] }
    ] });
    let made = run(
        &mut doc,
        &mut ids,
        "insert_subtree",
        json!({ "parent": other.to_wire(), "tree": written }),
    )[0];
    let child = doc.get(made).unwrap().children()[0];
    assert_eq!(
        transitions(&doc, child)[0].kind,
        TransitionKind::Push,
        "the destination page's default"
    );
}

/// A page holding a screen (a top-level frame) with a red rectangle in it, a main
/// component beside it, and an instance of that main on the screen; answers the
/// screen, the rectangle, the main and the instance.
fn motion_page(doc: &mut Document, ids: &mut IdSource, page: NodeId) -> [NodeId; 4] {
    let screen = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": frame(400.0, 300.0), "name": "Screen" }),
    )[0];
    let card = run(
        doc,
        ids,
        "create_node",
        json!({ "parent": screen.to_wire(), "kind": rect(40.0, 20.0), "name": "Card" }),
    )[0];
    run(
        doc,
        ids,
        "set_fills",
        json!({ "nodes": [card.to_wire()], "fills": ["#c80000"] }),
    );
    let (main, _) = main_component(doc, ids, page, "Button", 80.0);
    let inst = run(
        doc,
        ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": screen.to_wire() }),
    )[0];
    [screen, card, main, inst]
}

/// Whether `name` with `args` answers that it would change nothing.
fn changes_nothing(doc: &Document, ids: &mut IdSource, name: &str, args: Value) -> bool {
    matches!(answer(doc, ids, name, args), Err(VerbError::Unchanged(_)))
}

/// `set_timeline` writes an owner's settings in part over its own, a `null`
/// setting back to a new timeline's, and `timeline: null` clears them; it refuses
/// a layer that owns none, naming where its motion is set, and the door's checks.
///
/// flip: `set_timeline` building from `Timeline::default()` rather than the
/// owner's own → fails at "the length is kept".
#[test]
fn set_timeline_writes_an_owners_settings_and_refuses_a_non_owner() {
    use mastik_core::motion::{Direction, Repeat};
    let (mut doc, mut ids, page) = blank();
    let [screen, card, _, inst] = motion_page(&mut doc, &mut ids, page);
    let s = screen.to_wire();
    let timeline = |doc: &Document| doc.get(screen).unwrap().timeline().copied();

    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "length_ms": 1200, "repeat": 3 } }),
    );
    let t = timeline(&doc).expect("a timeline");
    assert_eq!((t.length_ms, t.repeat), (1200, Repeat::Times(3)));
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "direction": "alternate", "repeat": null } }),
    );
    let t = timeline(&doc).unwrap();
    assert_eq!(t.length_ms, 1200, "the length is kept");
    assert_eq!(t.direction, Direction::Alternate, "its word put right");
    assert_eq!(t.repeat, Repeat::Once, "null takes a new timeline's");
    assert!(changes_nothing(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "length_ms": 1200 } }),
    ));

    let why = |doc: &Document, ids: &mut IdSource, args: Value| {
        refused_why(doc, ids, "set_timeline", args)
    };
    let not = why(
        &doc,
        &mut ids,
        json!({ "node": card.to_wire(), "timeline": {} }),
    );
    assert!(
        not.contains("top-level frame or a main component") && not.contains(&s),
        "names the timeline it is keyed on: {not}"
    );
    let not = why(
        &doc,
        &mut ids,
        json!({ "node": inst.to_wire(), "timeline": {} }),
    );
    assert!(not.contains("set_instance_motion"), "{not}");
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": s, "timeline": { "length_ms": 0 } }),
    );
    assert!(
        bad.contains("1 ms to 10 minutes"),
        "Timeline::check's: {bad}"
    );
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": s, "timeline": { "repeat": "Hold" } }),
    );
    assert!(bad.contains("never holds a single frame"), "{bad}");
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": s, "timeline": { "length": 900 } }),
    );
    assert!(bad.contains("no such field"), "{bad}");
    let bad = why(&doc, &mut ids, json!({ "node": s }));
    assert!(bad.contains("null to clear"), "{bad}");

    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": null }),
    );
    assert_eq!(timeline(&doc), None, "cleared");
}

/// `set_timeline`'s `drive` takes the short forms — `{"scroll": {…}}`,
/// `{"view": "entry"}`, `"time"` — and refuses a frame that is no scroller
/// inside the owner, an empty range and in view on a screen's timeline, which
/// only a main may follow. A drive already written stands once its frame stops
/// scrolling, so the timeline's other settings still change.
///
/// flip: `set_timeline` without its in-view check → fails at "a screen
/// follows no view"; without its scroller check → `refused_why` panics; its
/// scroller check asking of a drive already written → fails at "a stale drive
/// stands".
#[test]
fn set_timeline_takes_a_drive_in_its_short_forms() {
    use mastik_core::motion::{Drive, ViewRange};
    let (mut doc, mut ids, page) = blank();
    let [screen, card, main, _] = motion_page(&mut doc, &mut ids, page);
    let s = screen.to_wire();
    let drive = |doc: &Document, id: NodeId| doc.get(id).unwrap().timeline().unwrap().drive;
    let feed = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": s, "kind": frame(200.0, 200.0), "name": "Feed" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [feed.to_wire()], "play": { "scroll": "Vertical" } }),
    );
    // Only a scrolling frame inside the owner is followed; the refusal names it.
    let bad = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "drive": { "scroll": {
            "frame": card.to_wire(), "from": 0, "to": 600 } } } }),
    );
    assert!(
        bad.contains("“Feed”") && bad.contains(&feed.to_wire()),
        "a rectangle scrolls nothing: {bad}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "drive": { "scroll": {
            "frame": feed.to_wire(), "from": 0, "to": 600 } } } }),
    );
    assert_eq!(
        drive(&doc, screen),
        Drive::Scroll {
            frame: Some(feed),
            from: 0.0,
            to: 600.0
        }
    );
    // A key's place under the scroll is echoed in px.
    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "X",
                "keys": [{ "ms": 0, "value": 0 }, { "ms": 500, "value": 40 }] }),
    )
    .expect("keyed");
    let said = done.said.unwrap_or_default();
    assert!(said.contains("500 ms at 300 px"), "{said}");
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": main.to_wire(), "timeline": { "drive": { "view": "entry" } } }),
    );
    assert_eq!(drive(&doc, main), Drive::View(ViewRange::Enter));
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": main.to_wire(), "timeline": { "drive": "time" } }),
    );
    assert_eq!(drive(&doc, main), Drive::Time);
    let bad = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "drive": { "view": "cover" } } }),
    );
    assert!(
        bad.contains("each use of a component"),
        "a screen follows no view: {bad}"
    );
    let bad = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "drive": { "scroll": { "from": 50, "to": 50 } } } }),
    );
    assert!(bad.contains("its end past its start"), "{bad}");
    run(
        &mut doc,
        &mut ids,
        "set_play",
        json!({ "nodes": [feed.to_wire()], "play": { "scroll": "None" } }),
    );
    answer(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "length_ms": 2000 } }),
    )
    .expect("a stale drive stands");
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "length_ms": 2000 } }),
    );
    assert_eq!(
        drive(&doc, screen),
        Drive::Scroll {
            frame: Some(feed),
            from: 0.0,
            to: 600.0
        },
        "the drive kept"
    );
}

/// `set_track` writes one track whole, in the snapshot's shape and the short
/// forms, keeps its id when written again, and removes it with `keys: null`; on
/// an instance root it keys the timeline around it unless told otherwise.
///
/// flip: `set_track` minting a new id for a track it replaces → fails at "the
/// same track".
#[test]
fn set_track_writes_and_removes_one_track() {
    use mastik_core::motion::{Ease, Jump, Property, Value as Key};
    use mastik_core::prototype::Easing;
    let (mut doc, mut ids, page) = blank();
    let [_, card, _, inst] = motion_page(&mut doc, &mut ids, page);
    let c = card.to_wire();
    let tracks = |doc: &Document, id: NodeId| doc.get(id).unwrap().tracks().to_vec();

    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "opacity", "keys": [
            { "ms": 400, "value": 0.25, "ease": "Hold" },
            { "ms": 0, "value": 1 },
            { "ms": 900, "value": 0.5 },
        ] }),
    );
    let t = &tracks(&doc, card)[0];
    assert_eq!(t.property, Property::Opacity, "its word put right");
    let ms: Vec<u32> = t.keys.iter().map(|k| k.ms).collect();
    assert_eq!(ms, [0, 400, 900], "sorted by time");
    assert_eq!(
        t.keys[0].ease,
        Ease::Curve(Easing::EaseOut),
        "EaseOut unless given"
    );
    assert_eq!(
        t.keys[1].ease,
        Ease::Steps {
            count: 1,
            jump: Jump::End
        }
    );
    let id = t.id;

    // Written again in the snapshot's own shape.
    let read = serde_json::to_value(&t.value.keys).unwrap();
    let mut keys = read.clone();
    keys[2]["value"] = json!({ "Number": 0.75 });
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Opacity", "keys": keys }),
    );
    let t = &tracks(&doc, card)[0];
    assert_eq!(
        (t.id, t.keys[2].value),
        (id, Key::Number(0.75)),
        "the same track"
    );

    let fill = doc.get(card).unwrap().paint().fills[0].id.0.to_wire();
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": { "Fill": fill }, "keys": [
            { "ms": 0, "value": "#c80000", "ease": { "Cubic": [0.2, 0, 0, 1] } },
            { "ms": 300, "value": { "Color": "#0000ff" } },
        ] }),
    );
    let t = &tracks(&doc, card)[1];
    assert!(matches!(t.property, Property::Fill(_)));
    assert_eq!(
        t.keys[0].ease,
        Ease::Curve(Easing::Cubic([0.2, 0.0, 0.0, 1.0]))
    );

    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Opacity", "keys": null }),
    );
    assert_eq!(tracks(&doc, card).len(), 1, "the opacity track removed");
    assert!(changes_nothing(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Opacity", "keys": null }),
    ));

    // An instance root is keyed on the screen around it.
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": inst.to_wire(), "property": "X", "keys": [
            { "ms": 0, "value": 0 }, { "ms": 300, "value": 40 },
        ] }),
    );
    assert!(tracks(&doc, inst)[0].by_parent, "the timeline around it");
}

/// `set_track` writes a path track naming its layer by id, moving the layer so
/// its pivot sits on the path at the design time and saying so, and refuses a
/// rotation beside it, and a layer travelling its own outline, in `keyable`'s
/// words.
///
/// flip: `field_keyable` letting a rotation beside a path through → the door's
/// own `PathTurns` refuses it instead, and fails at "turns".
#[test]
fn set_track_writes_a_path_and_refuses_a_turn_beside_it() {
    use mastik_core::motion::Property;
    let (mut doc, mut ids, page) = blank();
    let [screen, card, _, _] = motion_page(&mut doc, &mut ids, page);
    let route = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": screen.to_wire(), "kind": rect(200.0, 100.0), "name": "Route" }),
    )[0];
    let c = card.to_wire();
    let placed = doc.get(card).unwrap().transform();
    let path = json!({ "Path": { "layer": route.to_wire(), "turn": true } });
    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": path,
                "keys": [{ "ms": 0, "value": 0 }, { "ms": 800, "value": 1 }] }),
    )
    .unwrap();
    assert!(
        done.said
            .as_deref()
            .is_some_and(|s| s.contains("onto the path")),
        "{:?}",
        done.said
    );
    doc.apply(&done.tx).unwrap();
    let t = &doc.get(card).unwrap().tracks()[0];
    assert_eq!(
        t.property,
        Property::Path {
            layer: route,
            turn: true
        }
    );
    // The 40 × 20 card's centre onto the route's start, its top left corner.
    assert_eq!(
        doc.get(card).unwrap().transform(),
        Affine::translate((-20.0, -10.0)) * placed,
        "its pivot on the path"
    );
    let turns = refused_why(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Rotation",
                "keys": [{ "ms": 0, "value": 0 }, { "ms": 800, "value": 90 }] }),
    );
    assert!(turns.contains("moves along a path"), "turns: {turns}");
    let own = refused_why(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": route.to_wire(), "property": { "Path": { "layer": route.to_wire() } },
                "keys": [{ "ms": 0, "value": 0 }] }),
    );
    assert!(own.contains("another layer's outline"), "{own}");
}

/// `set_track` refuses what may not be keyed in `keyable`'s words, the door's
/// `motion::check` errors, a scale off 1 at the design time, and `by_parent` off
/// an instance root; a key past the length is written and said.
///
/// flip: `set_track` without `scale_breaks` → `refused_why` panics at the scale
/// from 1 to 2.
#[test]
fn set_track_refuses_what_its_timeline_cannot_play() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, _, inst] = motion_page(&mut doc, &mut ids, page);
    let c = card.to_wire();
    let why =
        |doc: &Document, ids: &mut IdSource, args: Value| refused_why(doc, ids, "set_track", args);
    let fade = json!([{ "ms": 0, "value": 1 }, { "ms": 400, "value": 0 }]);

    // A layer inside an instance keys an override of its main's track.
    let inside = doc.get(inst).unwrap().children()[0];
    assert!(
        answer(
            &doc,
            &mut ids,
            "set_track",
            json!({ "node": inside.to_wire(), "property": "Opacity", "keys": fade }),
        )
        .is_ok(),
        "an override inside an instance"
    );
    let loose = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    let not = why(
        &doc,
        &mut ids,
        json!({ "node": loose.to_wire(), "property": "Opacity", "keys": fade }),
    );
    assert!(
        not.contains("top-level frame or a main component have a timeline"),
        "{not}"
    );
    let not = why(
        &doc,
        &mut ids,
        json!({ "node": c, "property": { "Fill": "7e5b:999" }, "keys": fade }),
    );
    assert!(not.contains("the fill is gone"), "{not}");

    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": c, "property": "Opacity", "keys": [
            { "ms": 0, "value": 1 }, { "ms": 400, "value": 1.5 },
        ] }),
    );
    assert!(bad.contains("outside 0–100%"), "motion::check's: {bad}");
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": c, "property": "X", "keys": [
            { "ms": 0, "value": 0 }, { "ms": 0, "value": 5 },
        ] }),
    );
    assert!(bad.contains("two share a time"), "{bad}");

    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": screen.to_wire(), "timeline": { "design_ms": 200 } }),
    );
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": c, "property": "ScaleX", "keys": [
            { "ms": 0, "value": 1 }, { "ms": 400, "value": 2 },
        ] }),
    );
    assert!(
        bad.contains("at the design time, 200 ms") && bad.contains("design scale is always 1"),
        "{bad}"
    );

    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": c, "property": "X", "by_parent": true, "keys": fade }),
    );
    assert!(bad.contains("only an instance root"), "{bad}");

    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Opacity", "keys": [
            { "ms": 200, "value": 1 }, { "ms": 1500, "value": 0 },
        ] }),
    )
    .unwrap();
    let said = done.said.unwrap_or_default();
    assert!(
        said.contains("1 key lies past the timeline's length, 1000 ms"),
        "{said}"
    );
}

/// `set_track` with an offset that is not zero at the design time moves the
/// design there and re-zeroes the track, as the editor settles; an opacity that
/// differs becomes the layer's. The answer says so.
///
/// flip: `set_track` writing the tracks without `keying::settle_node` → fails at
/// "the design moved by the entrance's start".
#[test]
fn set_track_settles_the_design_at_the_design_time() {
    let (mut doc, mut ids, page) = blank();
    let [_, card, _, _] = motion_page(&mut doc, &mut ids, page);
    let c = card.to_wire();
    let x0 = doc.get(card).unwrap().transform().translation().x;
    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "X", "keys": [
            { "ms": 0, "value": -100 }, { "ms": 400, "value": 0 },
        ] }),
    )
    .unwrap();
    let said = done.said.unwrap_or_default();
    assert!(said.contains("re-zeroed"), "{said}");
    // Named, since a batch's steps answer in a list matched by eye.
    assert!(
        said.contains(&format!("“Card” ({c})")),
        "names the layer: {said}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "X", "keys": [
            { "ms": 0, "value": -100 }, { "ms": 400, "value": 0 },
        ] }),
    );
    let n = doc.get(card).unwrap();
    assert!(
        (n.transform().translation().x - (x0 - 100.0)).abs() < 1e-9,
        "the design moved by the entrance's start"
    );
    let keys: Vec<f64> = doc.get(card).unwrap().tracks()[0]
        .keys
        .iter()
        .filter_map(|k| k.value.number())
        .collect();
    assert_eq!(keys, vec![0.0, 100.0], "re-zeroed at the design time");

    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "Opacity", "keys": [
            { "ms": 0, "value": 0.25 }, { "ms": 400, "value": 1 },
        ] }),
    );
    assert_eq!(
        doc.get(card).unwrap().opacity(),
        0.25,
        "the design's opacity"
    );
}

/// `set_timeline` moving the design time settles every keyed layer at the new
/// one, naming how many moved, and refuses one that would leave a scale off 1.
///
/// flip: `set_timeline` without `retime_ops` → fails at "the card's design is
/// where the track ends".
#[test]
fn set_timeline_settles_every_keyed_layer_at_the_new_design_time() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, _, _] = motion_page(&mut doc, &mut ids, page);
    let s = screen.to_wire();
    let y0 = doc.get(card).unwrap().transform().translation().y;
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "Y", "keys": [
            { "ms": 0, "value": 0 }, { "ms": 600, "value": 30 },
        ] }),
    );
    let done = answer(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "design_ms": 600 } }),
    )
    .unwrap();
    assert!(
        done.said
            .unwrap_or_default()
            .contains("1 keyed layer's design"),
        "said"
    );
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "design_ms": 600 } }),
    );
    assert!(
        (doc.get(card).unwrap().transform().translation().y - (y0 + 30.0)).abs() < 1e-9,
        "the card's design is where the track ends"
    );

    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "ScaleY", "keys": [
            { "ms": 0, "value": 2 }, { "ms": 600, "value": 1 },
        ] }),
    );
    let why = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "design_ms": 0 } }),
    );
    assert!(why.contains("“Card”") && why.contains("gives 2"), "{why}");
}

/// `set_track` tells the agent the value it writes: a spring overshooting past
/// a width's range at the design time is said held at 0, as the design is.
///
/// flip: `design_moves` reading `sample` → fails at "says what it wrote".
#[test]
fn set_track_says_an_overshoot_held_within_its_range() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, _, _] = motion_page(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": screen.to_wire(), "timeline": { "design_ms": 300 } }),
    );
    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "Width", "keys": [
            { "ms": 0, "value": 10,
              "ease": { "Spring": { "mass": 1.0, "stiffness": 100.0, "damping": 2.0 } } },
            { "ms": 400, "value": 0 },
        ] }),
    )
    .expect("keyed");
    let said = done.said.unwrap_or_default();
    assert!(
        said.contains("width is now 0 ") && !said.contains('-'),
        "says what it wrote: {said}"
    );
}

/// `set_timeline` moving a main's design time leaves each instance drawn where
/// it was at every time: a plain one, one turned against its main, and one that
/// overrides the main's y.
///
/// flip: `settle_checked` without `carried_to_instances` → fails at "plain at
/// 0 ms"; `carried_to_instances` moving each instance by every re-zeroed track,
/// followed or not → fails at "overriding y at 0 ms".
#[test]
fn moving_a_mains_design_time_leaves_its_instances_drawn_in_place() {
    use mastik_core::motion::{Timeline, compose, eval::pose};
    let (mut doc, mut ids, page) = blank();
    let main = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0, 10.0))),
            name: Some("Card".into()),
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline::default()),
        },
    ]))
    .unwrap();
    let places = [
        ("plain", Affine::translate((300.0, 40.0))),
        (
            "turned",
            Affine::translate((300.0, 300.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2),
        ),
        ("overriding y", Affine::translate((600.0, 40.0))),
    ];
    let mut insts = Vec::new();
    for (_, at) in places {
        let (tx, inst) =
            mastik_core::build::place_instance(&doc, &mut ids, main, page, None).expect("placed");
        doc.apply(&tx).unwrap();
        doc.apply(&Transaction(vec![Operation::SetTransform {
            id: inst,
            transform: at,
        }]))
        .unwrap();
        insts.push(inst);
    }
    for (property, to) in [("X", 100), ("Y", 50), ("Rotation", 30)] {
        run(
            &mut doc,
            &mut ids,
            "set_track",
            json!({ "node": main.to_wire(), "property": property, "keys": [
                { "ms": 0, "value": 0 }, { "ms": 500, "value": to },
            ] }),
        );
    }
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": insts[2].to_wire(), "property": "Y", "by_parent": false, "keys": [
            { "ms": 0, "value": 0 }, { "ms": 500, "value": 20 },
        ] }),
    );
    let drawn = |doc: &Document, id: NodeId, ms: f64| {
        let res = Resolved::rebuild(doc);
        let n = doc.get(id).unwrap();
        let pivot = mastik_core::keying::pivot_of(doc, &res, id);
        compose(n.transform(), pivot, &pose(n.tracks(), false, ms))
    };
    let times = [0.0, 250.0, 500.0];
    let before: Vec<Vec<Affine>> = insts
        .iter()
        .map(|i| times.iter().map(|ms| drawn(&doc, *i, *ms)).collect())
        .collect();
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": main.to_wire(), "timeline": { "design_ms": 500 } }),
    );
    for ((i, (what, _)), was) in insts.iter().zip(places).zip(before) {
        for (ms, was) in times.iter().zip(was) {
            let now = drawn(&doc, *i, *ms);
            let off = now
                .as_coeffs()
                .iter()
                .zip(was.as_coeffs())
                .map(|(a, b)| (a - b).abs())
                .fold(0.0, f64::max);
            assert!(off < 1e-6, "{what} at {ms} ms: {now:?} vs {was:?}");
        }
    }
}

/// A main's new x track keyed off 0 at the design time re-zeroes the main's
/// design and carries its instance with it: the instance plays from its place
/// less 40 to its place, as the main does.
///
/// flip: `carried_to_instances` moving an instance only by the tracks it
/// already follows → fails at "at 0 ms".
#[test]
fn a_mains_new_offset_track_carries_its_instances() {
    use mastik_core::motion::{Timeline, compose, eval::pose};
    let (mut doc, mut ids, page) = blank();
    let main = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: main,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0, 10.0))),
            name: Some("Card".into()),
        },
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetTimeline {
            id: main,
            timeline: Some(Timeline::default()),
        },
    ]))
    .unwrap();
    let (tx, inst) =
        mastik_core::build::place_instance(&doc, &mut ids, main, page, None).expect("placed");
    doc.apply(&tx).unwrap();
    doc.apply(&Transaction(vec![Operation::SetTransform {
        id: inst,
        transform: Affine::translate((300.0, 40.0)),
    }]))
    .unwrap();
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": main.to_wire(), "property": "X", "keys": [
            { "ms": 0, "value": -40 }, { "ms": 400, "value": 0 },
        ] }),
    );
    let drawn_x = |doc: &Document, ms: f64| {
        let res = Resolved::rebuild(doc);
        let n = doc.get(inst).unwrap();
        let pivot = mastik_core::keying::pivot_of(doc, &res, inst);
        compose(n.transform(), pivot, &pose(n.tracks(), false, ms))
            .translation()
            .x
    };
    assert!(
        !doc.get(inst).unwrap().tracks().is_empty(),
        "fixture: the instance takes the track"
    );
    let x = drawn_x(&doc, 0.0);
    assert!((x - 260.0).abs() < 1e-6, "at 0 ms: {x}");
    let x = drawn_x(&doc, 400.0);
    assert!((x - 300.0).abs() < 1e-6, "at 400 ms: {x}");
}

/// `set_instance_motion` writes an instance's clock in part over its own, a
/// `null` setting following the timeline's and `clock: null` every one; it
/// refuses a layer that is no instance and the door's checks.
///
/// flip: `set_instance_motion` reading a left-out setting as `null` → fails at
/// "the delay is kept".
#[test]
fn set_instance_motion_writes_an_instances_clock() {
    use mastik_core::motion::Repeat;
    let (mut doc, mut ids, page) = blank();
    let [screen, _, _, inst] = motion_page(&mut doc, &mut ids, page);
    let i = inst.to_wire();
    let clock = |doc: &Document| *doc.get(inst).unwrap().clock();

    run(
        &mut doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": i, "clock": { "delay_ms": -200, "repeat": "hold", "speed": 2 } }),
    );
    let c = clock(&doc);
    assert_eq!(
        (c.delay_ms, c.repeat, c.speed),
        (Some(-200), Some(Repeat::Hold), Some(2.0))
    );
    run(
        &mut doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": i, "clock": { "speed": null } }),
    );
    let c = clock(&doc);
    assert_eq!(c.speed, None, "null follows the timeline's");
    assert_eq!(c.delay_ms, Some(-200), "the delay is kept");

    let why = |doc: &Document, ids: &mut IdSource, args: Value| {
        refused_why(doc, ids, "set_instance_motion", args)
    };
    let not = why(
        &doc,
        &mut ids,
        json!({ "node": screen.to_wire(), "clock": {} }),
    );
    assert!(not.contains("not an instance"), "{not}");
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": i, "clock": { "speed": 20 } }),
    );
    assert!(bad.contains("0.1× to 10×"), "InstanceClock::check's: {bad}");
    let bad = why(
        &doc,
        &mut ids,
        json!({ "node": i, "clock": { "repeat": 0 } }),
    );
    assert!(bad.contains("repeats at least once"), "{bad}");

    run(
        &mut doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": i, "clock": null }),
    );
    assert!(
        clock(&doc).is_empty(),
        "every setting back to the timeline's"
    );
    assert!(changes_nothing(
        &doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": i, "clock": null }),
    ));
}

/// A motion argument written short of its form is refused with the form to
/// write: a track property naming an item without it, a timeline field that is
/// none listing `drive` among every field, and an export setting listing
/// `motion`; `describe_tools`' model lookup answers the motion models and a
/// layer's kind.
///
/// flip: `model_fields` without its `Timeline` arm → fails at "drive is named".
#[test]
fn a_motion_argument_short_of_its_form_is_refused_with_it() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, ..] = motion_page(&mut doc, &mut ids, page);
    let (s, c) = (screen.to_wire(), card.to_wire());
    let track = |doc: &Document, ids: &mut IdSource, property: Value| {
        refused_why(
            doc,
            ids,
            "set_track",
            json!({ "node": c, "property": property, "keys": [{ "ms": 0, "value": 0 }] }),
        )
    };
    let trim = track(&doc, &mut ids, json!("TrimEnd"));
    assert!(trim.contains("{\"TrimEnd\": <a stroke's id>}"), "{trim}");
    let fill = serde_json::to_value(doc.get(card).unwrap().paint().fills[0].id).unwrap();
    let stop = track(&doc, &mut ids, json!({ "StopColor": { "fill": fill } }));
    assert!(stop.contains("\"stop\": 0"), "{stop}");
    let stop = track(&doc, &mut ids, json!({ "StopColor": fill }));
    assert!(stop.contains("{\"StopColor\": {\"fill\""), "{stop}");

    let field = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": s, "timeline": { "driver": "scroll" } }),
    );
    assert!(field.contains("`drive`"), "drive is named: {field}");
    let field = refused_why(
        &doc,
        &mut ids,
        "set_exports",
        json!({ "nodes": [c], "exports": [{ "format": "Svg", "animated": true }] }),
    );
    assert!(field.contains("`motion`"), "{field}");

    for name in [
        "TrackProperty",
        "Timeline",
        "InstanceClock",
        "[Key]",
        "NodeKind",
        "Tree",
        "LayoutItem",
        "Item",
        "Display",
        "Styles",
        "Insets",
        "Fill",
        "Stroke",
        "Effect",
        "Brush",
        "Gradient",
    ] {
        assert!(verbs::model_shape(name).is_some(), "{name} is described");
    }
    let tree = verbs::model_shape("Tree").unwrap();
    assert!(
        tree["fields"].to_string().contains("copy_of"),
        "a tree's fields: {tree}"
    );
    // A gradient shows its stops by example, its fields being peniko's.
    // flip: `example` without its `Gradient` arm → fails at "a gradient's stops".
    let gradient = verbs::model_shape("Gradient").unwrap();
    assert!(
        gradient["example"].to_string().contains("stops"),
        "a gradient's stops: {gradient}"
    );
    let display = verbs::model_shape("Display").unwrap();
    assert!(
        display["variants"]["Flex"].to_string().contains("gap"),
        "{display}"
    );
    // A tree's unknown style slot is refused naming the slots there are.
    // flip: `field_model` without `styles` → fails at "the slots named".
    let (sdoc, mut sids, spage) = blank();
    let tree = json!({ "kind": frame(10.0, 10.0), "styles": { "effect": "1:1" } });
    let why = refused_why(
        &sdoc,
        &mut sids,
        "insert_subtree",
        json!({ "parent": spage.to_wire(), "tree": tree }),
    );
    assert!(why.contains("`effects`"), "the slots named: {why}");
    // A list of sides is refused naming the forms `sides` takes.
    // flip: `explain` without its `sides` arm → fails at "the sides' forms".
    let tree = json!({ "kind": frame(10.0, 10.0),
        "strokes": [{ "brush": { "Solid": "#000000" }, "sides": ["Bottom"] }] });
    let why = refused_why(
        &sdoc,
        &mut sids,
        "insert_subtree",
        json!({ "parent": spage.to_wire(), "tree": tree }),
    );
    assert!(
        why.contains("`Custom`") || why.contains("\"Custom\""),
        "the sides' forms: {why}"
    );
    let key = verbs::model_shape("[Key]").unwrap();
    assert!(
        key["fields"].to_string().contains("ease"),
        "a track's key: {key}"
    );
}

/// Every model a parameter takes, which its schema names as "A `Model`.", is
/// answered by `model_shape`, and a list filter's shape names its test words.
///
/// flip: `model_shape` without its fallback to the example → fails at "is answered".
#[test]
fn every_model_a_schema_names_is_described() {
    for m in verbs::VERBS
        .iter()
        .flat_map(|v| v.params)
        .filter_map(|p| match p.kind {
            ParamKind::Model(m) => Some(m),
            _ => None,
        })
    {
        assert!(verbs::model_shape(m).is_some(), "`{m}` is answered");
    }
    let filter = verbs::model_shape("ListFilter").unwrap();
    assert!(
        filter["ops"].to_string().contains("is_not")
            && filter["test_fields"].to_string().contains("op"),
        "a filter's tests: {filter}"
    );
    let point = verbs::model_shape("DragPoint").unwrap();
    assert_eq!(point["fields"], json!(["name", "x", "y"]), "{point}");
    let transition = verbs::model_shape("Transition").unwrap();
    assert!(
        transition["kinds"].to_string().contains("SmartAnimate")
            && transition["example"].to_string().contains("curve"),
        "a transition's kinds and timing: {transition}"
    );
    let expression = verbs::model_shape("Expression").unwrap();
    assert!(
        expression["functions"].to_string().contains("fixed(x, 2)")
            && expression["note"]
                .to_string()
                .contains("no other functions"),
        "an expression's grammar: {expression}"
    );
    let script = verbs::model_shape("RunScript").unwrap();
    assert!(
        script["note"].to_string().contains("VariableChanges"),
        "which triggers run a script: {script}"
    );
    let key = verbs::model_shape("Key").unwrap();
    assert!(
        key["note"].to_string().contains("[Key]") && key["track_key"]["fields"][0] == "ms",
        "the key trigger answers a track's key beside it: {key}"
    );
}

/// `set_timeline` says what its change stops playing: keys a shorter length
/// leaves past its end, and instance clocks a view drive stops reading.
///
/// flip: `set_timeline` without `stops_playing` → fails at "the key past".
#[test]
fn set_timeline_says_what_stops_playing() {
    let (mut doc, mut ids, page) = blank();
    let [screen, card, main, inst] = motion_page(&mut doc, &mut ids, page);
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "X",
                "keys": [{ "ms": 0, "value": 0 }, { "ms": 900, "value": 40 }] }),
    );
    let said = answer(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": screen.to_wire(), "timeline": { "length_ms": 500 } }),
    )
    .expect("shortened")
    .said
    .unwrap_or_default();
    assert!(
        said.contains("1 key lies now past the timeline's length, 500 ms"),
        "the key past: {said}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": inst.to_wire(), "clock": { "delay_ms": 200 } }),
    );
    let said = answer(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": main.to_wire(), "timeline": { "drive": { "view": "enter" } } }),
    )
    .expect("in view")
    .said
    .unwrap_or_default();
    assert!(
        said.contains("1 instance sets a clock"),
        "the clock: {said}"
    );
}

/// A bare item word in another case or with separators names the layer's one
/// item of that kind, as every other property word is put right.
///
/// flip: `set_track` matching `ITEM_WORDS` exactly → fails at "lowercase keys
/// the fill".
#[test]
fn a_bare_item_word_in_another_case_names_the_sole_item() {
    use mastik_core::motion::Property;
    let (mut doc, mut ids, page) = blank();
    let [_, card, ..] = motion_page(&mut doc, &mut ids, page);
    let c = card.to_wire();
    let fill = doc.get(card).unwrap().paint().fills[0].id;
    let done = answer(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "fill",
                "keys": [{ "ms": 0, "value": "#ff0000" }, { "ms": 400, "value": "#0000ff" }] }),
    );
    let done = done.expect("lowercase keys the fill");
    assert!(
        done.tx
            .0
            .iter()
            .any(|op| matches!(op, Operation::SetTracks { tracks, .. }
                if tracks.iter().any(|t| t.property == Property::Fill(fill)))),
        "lowercase keys the fill"
    );
    let trim = refused_why(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "trim_end", "keys": [{ "ms": 0, "value": 0 }] }),
    );
    assert!(trim.contains("{\"TrimEnd\": <a stroke's id>}"), "{trim}");
}

/// An x or y track off 0 at the design time on a layer its parent's flex places
/// is refused, since no design holds that offset, and so is a design-time move
/// that would leave one; a track at 0 there is written and keeps its keys.
///
/// flip: `design_breaks` without `layout_breaks` → fails at "the laid-out
/// offset is refused", the track re-zeroed to −4 → 0.
#[test]
fn a_laid_out_layers_offset_at_the_design_time_is_refused() {
    let (mut doc, mut ids, page) = blank();
    let [screen, ..] = motion_page(&mut doc, &mut ids, page);
    let row = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": screen.to_wire(), "kind": frame(120.0, 40.0), "name": "Row" }),
    )[0];
    let arrow = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": row.to_wire(), "kind": rect(10.0, 10.0), "name": "Arrow" }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_display",
        json!({ "nodes": [row.to_wire()], "display": { "Flex": { "padding": 10 } } }),
    );
    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": screen.to_wire(), "timeline": { "length_ms": 320, "design_ms": 320 } }),
    );
    let key_x = |keys: Value| json!({ "node": arrow.to_wire(), "property": "X", "keys": keys });

    let why = refused_why(
        &doc,
        &mut ids,
        "set_track",
        key_x(json!([{ "ms": 0, "value": 0 }, { "ms": 320, "value": 4 }])),
    );
    assert!(
        why.contains("its parent's layout places this layer"),
        "the laid-out offset is refused: {why}"
    );
    run(
        &mut doc,
        &mut ids,
        "set_track",
        key_x(json!([{ "ms": 0, "value": -4 }, { "ms": 320, "value": 0 }])),
    );
    let keys: Vec<f64> = doc.get(arrow).unwrap().tracks()[0]
        .keys
        .iter()
        .filter_map(|k| k.value.number())
        .collect();
    assert_eq!(keys, [-4.0, 0.0], "a track at 0 there is kept as written");
    let why = refused_why(
        &doc,
        &mut ids,
        "set_timeline",
        json!({ "node": screen.to_wire(), "timeline": { "design_ms": 0 } }),
    );
    assert!(why.contains("“Arrow”") && why.contains("gives -4"), "{why}");
}

/// A stroke written with a bare colour under `paint`, the name `get_node` reads
/// its colour under, is that colour.
///
/// flip: `loosen_paint` without its `paint` arm → fails at `set_strokes`, missing
/// field `brush`.
#[test]
fn a_strokes_paint_may_be_a_bare_colour() {
    let (mut doc, mut ids, page) = blank();
    let r = run(
        &mut doc,
        &mut ids,
        "create_node",
        json!({ "parent": page.to_wire(), "kind": rect(10.0, 10.0) }),
    )[0];
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({ "nodes": [r.to_wire()], "strokes": [{ "paint": "#ffffff", "width": 2 }] }),
    );
    let stroke = &doc.get(r).unwrap().paint().strokes[0];
    assert_eq!(stroke.width, 2.0);
    assert_eq!(
        serde_json::to_value(&stroke.brush).unwrap()["Solid"],
        serde_json::to_value(Color::WHITE).unwrap()
    );
}

/// Keying a plain main with no instance says its timeline plays nowhere until
/// one is placed, and stops saying so once one is.
///
/// flip: `unplaced` answering `None` → fails at "says it plays nowhere".
#[test]
fn keying_a_main_with_no_instance_says_it_plays_nowhere() {
    let (mut doc, mut ids, page) = blank();
    let (main, _) = main_component(&mut doc, &mut ids, page, "Badge", 60.0);
    let key = json!({ "node": main.to_wire(), "property": "Opacity", "keys": [
        { "ms": 0, "value": 0 }, { "ms": 300, "value": 1 },
    ] });
    let said = |doc: &Document, ids: &mut IdSource, tool: &str, args: &Value| {
        answer(doc, ids, tool, args.clone())
            .ok()
            .and_then(|d| d.said)
            .unwrap_or_default()
    };
    let alone = said(&doc, &mut ids, "set_track", &key);
    assert!(
        alone.contains("“Badge” is a main with no instance"),
        "says it plays nowhere: {alone}"
    );
    let timeline = json!({ "node": main.to_wire(), "timeline": { "length_ms": 600 } });
    assert!(said(&doc, &mut ids, "set_timeline", &timeline).contains("no instance"));
    run(
        &mut doc,
        &mut ids,
        "create_instance",
        json!({ "main": main.to_wire(), "parent": page.to_wire() }),
    );
    let placed = said(&doc, &mut ids, "set_track", &key);
    assert!(!placed.contains("no instance"), "{placed}");
}

/// A track property naming an item, written as its word alone, keys the
/// layer's one item of that kind; with two, the word is refused with its form.
///
/// flip: `sole_item` finding no item → fails at the first `set_track`, refused.
#[test]
fn a_bare_item_property_keys_the_layers_only_one() {
    let (mut doc, mut ids, page) = blank();
    let [_, card, ..] = motion_page(&mut doc, &mut ids, page);
    let c = card.to_wire();
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({ "nodes": [c], "strokes": ["#000000"] }),
    );
    let keys = json!([{ "ms": 0, "value": 0 }, { "ms": 400, "value": 1 }]);
    run(
        &mut doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "TrimEnd", "keys": keys }),
    );
    let n = doc.get(card).unwrap();
    let stroke = n.paint().strokes[0].id;
    assert_eq!(
        n.tracks()[0].property,
        mastik_core::motion::Property::TrimEnd(stroke),
        "the only stroke"
    );
    run(
        &mut doc,
        &mut ids,
        "set_strokes",
        json!({ "nodes": [c], "strokes": ["#000000", "#ffffff"] }),
    );
    let why = refused_why(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": c, "property": "StrokeWidth", "keys": keys }),
    );
    assert!(why.contains("a stroke's id"), "{why}");
}

/// A motion write says what will not play as written: a spring the next key
/// cuts short, and an instance clock under a view drive, which is not read.
///
/// flip: `set_track` leaving out `cut_spring` → fails at "the cut spring".
#[test]
fn a_motion_write_says_what_will_not_play_as_written() {
    let (mut doc, mut ids, page) = blank();
    let [_, card, main, inst] = motion_page(&mut doc, &mut ids, page);
    let said = |doc: &Document, ids: &mut IdSource, tool: &str, args: Value| {
        answer(doc, ids, tool, args)
            .ok()
            .and_then(|d| d.said)
            .unwrap_or_default()
    };
    let spring = json!({ "Spring": { "mass": 1, "stiffness": 100, "damping": 10 } });
    let cut = said(
        &doc,
        &mut ids,
        "set_track",
        json!({ "node": card.to_wire(), "property": "X", "keys": [
            { "ms": 0, "value": 0, "ease": spring }, { "ms": 100, "value": 10 },
        ] }),
    );
    assert!(
        cut.contains("the next key, at 100 ms, cuts it"),
        "the cut spring: {cut}"
    );

    run(
        &mut doc,
        &mut ids,
        "set_timeline",
        json!({ "node": main.to_wire(), "timeline": { "drive": { "view": "enter" } } }),
    );
    let clock = said(
        &doc,
        &mut ids,
        "set_instance_motion",
        json!({ "node": inst.to_wire(), "clock": { "delay_ms": 100 } }),
    );
    assert!(clock.contains("this clock is not read"), "{clock}");
}
