//! Layer references in paint — a pattern's source, a live brush's link — through
//! every door that copies a layer: a duplicate, an instance and what its main
//! owes it, a reset, a push, a variant switch and a kit.
//!
//! The fixture is a frame *Card* holding a star-like rect *Star* and a rect
//! *Tiled* whose fill tiles *Star*.

use mastik_core::kit::{self, Published};
use mastik_core::kurbo::{Affine, BezPath, RoundedRectRadii, Size};
use mastik_core::live_brush::BrushLink;
use mastik_core::meta::{DocumentMeta, KitMark};
use mastik_core::pattern::PatternPaint;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Placement, Resolved, Stroke,
    Transaction, item::keyed_by_position,
};

const KIT: &str = "5eed00000000000000000000000000a1";

struct Fixture {
    doc: Document,
    ids: IdSource,
    page: NodeId,
    card: NodeId,
    star: NodeId,
    tiled: NodeId,
}

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

fn tiling(source: NodeId, scale: f64) -> Vec<mastik_core::Keyed<Fill>> {
    keyed_by_position([Fill {
        brush: Brush::Pattern(PatternPaint {
            scale,
            ..PatternPaint::new(source)
        })
        .into(),
        visible: true,
    }])
}

impl Fixture {
    fn new() -> Self {
        let mut ids = IdSource::new(0x9A);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let [card, star, tiled] = [(); 3].map(|_| ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: card,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(300.0, 200.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Card".into()),
            },
            Operation::CreateNode {
                id: star,
                parent: card,
                index: 0,
                kind: rect(10.0, 10.0),
                transform: None,
                name: Some("Star".into()),
            },
            Operation::CreateNode {
                id: tiled,
                parent: card,
                index: 1,
                kind: rect(100.0, 100.0),
                transform: Some(Affine::translate((50.0, 50.0))),
                name: Some("Tiled".into()),
            },
            Operation::SetFills {
                id: tiled,
                fills: tiling(star, 1.0),
            },
        ]))
        .expect("the fixture");
        Fixture {
            doc,
            ids,
            page,
            card,
            star,
            tiled,
        }
    }

    /// `ops` with everything the components owe them, applied: a commit.
    fn commit(&mut self, ops: Vec<Operation>) {
        let mut tx = Transaction(ops);
        mastik_core::propagate::owed(&self.doc, &mut tx, &mut self.ids);
        self.doc.apply(&tx).expect("the commit applies");
    }

    /// A copy of *Card* placed on the page: an instance when *Card* is a main.
    fn place(&mut self) -> NodeId {
        let (tx, made) = mastik_core::build::insert_subtrees(
            &self.doc,
            &mut self.ids,
            &[Placement {
                nodes: self.doc.capture_subtree(self.card).unwrap(),
                parent: self.page,
                index: None,
            }],
            Default::default(),
        );
        self.doc.apply(&tx).expect("the copy lands");
        made[0]
    }

    fn make_main(&mut self) {
        self.commit(vec![Operation::SetComponent {
            id: self.card,
            component: true,
        }]);
    }
}

/// The layer named `name` under `root`.
fn named(doc: &Document, root: NodeId, name: &str) -> NodeId {
    mastik_core::build::subtree_nodes(doc, &[root])
        .into_iter()
        .find(|id| doc.get(*id).is_some_and(|n| n.name() == name))
        .unwrap_or_else(|| panic!("no {name}"))
}

/// The source and scale of the first fill of `id`.
fn pattern_of(doc: &Document, id: NodeId) -> (NodeId, f64) {
    match doc.get(id).unwrap().paint().fills[0].brush.literal() {
        Some(Brush::Pattern(p)) => (p.source, p.scale),
        other => panic!("not a pattern: {other:?}"),
    }
}

/// A duplicate of a frame holding a pattern and its source tiles its own copy.
/// flip: `remap_subtree` cloning the paint unmapped → fails at the assert.
#[test]
fn a_duplicate_tiles_its_own_copy_of_the_source() {
    let mut f = Fixture::new();
    let copy = f.place();
    let (star, tiled) = (named(&f.doc, copy, "Star"), named(&f.doc, copy, "Tiled"));
    assert_ne!(star, f.star, "the fixture made a copy");
    assert_eq!(pattern_of(&f.doc, tiled).0, star);
}

/// A fill and its pattern source duplicated as two layers: the copy tiles the
/// copied source.
/// flip: `insert_subtrees_as`'s cross-placement pass skipping pattern sources →
/// fails at the assert.
#[test]
fn a_fill_and_its_source_duplicated_together_tile_the_copy() {
    let mut f = Fixture::new();
    let placements = mastik_core::build::duplicate_placements(&f.doc, &[f.star, f.tiled]);
    assert_eq!(placements.len(), 2, "two placements");
    let (tx, made) =
        mastik_core::build::insert_subtrees(&f.doc, &mut f.ids, &placements, Default::default());
    f.doc.apply(&tx).expect("the duplicate lands");
    assert_eq!(pattern_of(&f.doc, made[1]).0, made[0]);
}

/// *Outline shape* of a pattern's source leaves the fill tiling the new path.
/// flip: `replace_with_path` without its pattern-user loop → fails at the assert.
#[test]
fn outlining_a_pattern_source_keeps_the_fill_on_it() {
    let mut f = Fixture::new();
    let res = Resolved::rebuild(&f.doc);
    let (tx, new) =
        mastik_core::build::outline(&f.doc, &res, &mut f.ids, f.star).expect("an outline");
    f.commit(tx.0);
    assert!(f.doc.get(f.star).is_none(), "the star was replaced");
    assert_eq!(pattern_of(&f.doc, f.tiled).0, new);
}

/// A container that is a pattern's source, turned into a frame and back, leaves
/// the fill tiling the new container each time.
/// flip: `convert_container` without `users_retargeted` → fails at "the frame".
#[test]
fn converting_a_pattern_source_keeps_the_fill_on_it() {
    let mut f = Fixture::new();
    let res = Resolved::rebuild(&f.doc);
    let (tx, g) = mastik_core::build::group(&f.doc, &res, &mut f.ids, &[f.star]).unwrap();
    f.commit(tx.0);
    f.commit(vec![Operation::SetFills {
        id: f.tiled,
        fills: tiling(g, 1.0),
    }]);
    let res = Resolved::rebuild(&f.doc);
    let (tx, frame) = mastik_core::build::convert_container(&f.doc, &res, &mut f.ids, g).unwrap();
    f.commit(tx.0);
    assert_eq!(pattern_of(&f.doc, f.tiled).0, frame, "the frame");
    let res = Resolved::rebuild(&f.doc);
    let (tx, back) =
        mastik_core::build::convert_container(&f.doc, &res, &mut f.ids, frame).unwrap();
    f.commit(tx.0);
    assert_eq!(pattern_of(&f.doc, f.tiled).0, back, "the group again");
}

/// A card read by `get_tree` and inserted back tiles its own copy of the star,
/// as a duplicate does.
/// flip: `tree_ops` writing the fills without `map_source` → fails at "its own
/// star".
#[test]
fn a_tree_read_and_inserted_tiles_its_own_copy() {
    use mastik_core::verbs::{self, Ctx};
    let mut f = Fixture::new();
    let read = verbs::tree(&f.doc, f.card).expect("the card");
    let res = Resolved::rebuild(&f.doc);
    let done = verbs::call(
        &mut Ctx {
            doc: &f.doc,
            res: &res,
            ids: &mut f.ids,
            images: None,
            contrast: None,
        },
        "insert_subtree",
        &serde_json::json!({ "parent": f.page.to_wire(), "tree": read }),
    )
    .expect("insert_subtree");
    f.commit(done.tx.0);
    let copy = done.created[0];
    let (star, tiled) = (named(&f.doc, copy, "Star"), named(&f.doc, copy, "Tiled"));
    assert_ne!(star, f.star, "the fixture made a copy");
    assert_eq!(pattern_of(&f.doc, tiled).0, star, "its own star");
}

/// An instance tiles its own copy of the main's source, and that is no override:
/// an untouched instance still goes with its main.
/// flip: `untouched` comparing paint without `paint_at` → fails at "goes too";
/// `reset::overrides` without `op_at` → fails at "no override".
#[test]
fn an_instance_tiles_its_own_copy_without_an_override() {
    let mut f = Fixture::new();
    f.make_main();
    let inst = f.place();
    let (star, tiled) = (named(&f.doc, inst, "Star"), named(&f.doc, inst, "Tiled"));
    assert_eq!(pattern_of(&f.doc, tiled).0, star, "the instance's own star");
    assert_eq!(
        mastik_core::reset::overrides(&f.doc, tiled),
        Vec::new(),
        "no override"
    );
    let main_tiled = f.tiled;
    f.commit(vec![Operation::DeleteNode { id: main_tiled }]);
    assert!(f.doc.get(tiled).is_none(), "the instance's copy goes too");
}

/// A main tiling an instance it holds (a nested instance) reads as no override
/// on its own instances: the main's pattern edit reaches them on their own copy of
/// the nested instance, and a delete in the main takes their copy too.
/// flip: `ref_at_source` mapping only within the copy's innermost instance root →
/// fails at "goes too".
#[test]
fn a_pattern_source_in_a_nested_instance_is_no_override() {
    let mut f = Fixture::new();
    let (icon, dot, page, card) = (f.ids.mint(), f.ids.mint(), f.page, f.card);
    f.commit(vec![
        Operation::CreateNode {
            id: icon,
            parent: page,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((500.0, 0.0))),
            name: Some("Icon".into()),
        },
        Operation::CreateNode {
            id: dot,
            parent: icon,
            index: 0,
            kind: rect(6.0, 6.0),
            transform: None,
            name: Some("Dot".into()),
        },
        Operation::SetComponent {
            id: icon,
            component: true,
        },
    ]);
    let (tx, made) = mastik_core::build::insert_subtrees(
        &f.doc,
        &mut f.ids,
        &[Placement {
            nodes: f.doc.capture_subtree(icon).unwrap(),
            parent: card,
            index: None,
        }],
        Default::default(),
    );
    f.doc.apply(&tx).expect("the nested instance lands");
    let nested = made[0];
    assert_eq!(f.doc.get(nested).unwrap().link(), Some(icon), "an instance");
    let main_tiled = f.tiled;
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills: tiling(nested, 1.0),
    }]);
    f.make_main();
    let inst = f.place();
    let tiled = named(&f.doc, inst, "Tiled");
    let own = mastik_core::build::subtree_nodes(&f.doc, &[inst])
        .into_iter()
        .find(|id| f.doc.get(*id).and_then(|n| n.link()) == Some(nested))
        .expect("the instance's copy of the nested instance");
    assert_eq!(pattern_of(&f.doc, tiled).0, own, "tiles its own copy");
    assert_eq!(
        mastik_core::reset::overrides(&f.doc, tiled),
        Vec::new(),
        "no override"
    );

    let mut fills = f.doc.get(main_tiled).unwrap().paint().fills.clone();
    if let Some(Brush::Pattern(p)) = fills[0].brush.literal_mut() {
        p.scale = 2.0;
    }
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills,
    }]);
    assert_eq!(pattern_of(&f.doc, tiled), (own, 2.0), "follows");

    f.commit(vec![Operation::DeleteNode { id: main_tiled }]);
    assert!(f.doc.get(tiled).is_none(), "the instance's copy goes too");
}

/// The main's new pattern reaches the instance on the instance's own source; one
/// the instance set itself is kept, its reset puts the main's back on the
/// instance's source, and a push names the main's.
/// flip: `propagate` following without `op_at(… ref_at_source)` → fails at
/// "follows"; landing without `op_at(… ref_at_copy)` → fails at "own star";
/// `push`'s `op_at` dropped → fails at "the main's star".
#[test]
fn a_mains_pattern_reaches_the_instance_on_its_own_source() {
    let mut f = Fixture::new();
    f.make_main();
    let inst = f.place();
    let (star, tiled) = (named(&f.doc, inst, "Star"), named(&f.doc, inst, "Tiled"));
    let (main_star, main_tiled) = (f.star, f.tiled);
    let keyed = |doc: &Document, of: NodeId, scale| {
        let mut fills = doc.get(of).unwrap().paint().fills.clone();
        if let Some(Brush::Pattern(p)) = fills[0].brush.literal_mut() {
            p.scale = scale;
        }
        fills
    };
    let fills = keyed(&f.doc, main_tiled, 2.0);
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills,
    }]);
    assert_eq!(pattern_of(&f.doc, tiled), (star, 2.0), "follows, own star");

    // Pointed at another of the main's layers, the instance tiles its copy.
    let (moon, card) = (f.ids.mint(), f.card);
    f.commit(vec![Operation::CreateNode {
        id: moon,
        parent: card,
        index: 2,
        kind: rect(8.0, 8.0),
        transform: None,
        name: Some("Moon".into()),
    }]);
    let own_moon = named(&f.doc, inst, "Moon");
    let mut fills = f.doc.get(main_tiled).unwrap().paint().fills.clone();
    if let Some(Brush::Pattern(p)) = fills[0].brush.literal_mut() {
        p.source = moon;
    }
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills,
    }]);
    assert_eq!(pattern_of(&f.doc, tiled), (own_moon, 2.0), "retargets");
    let mut fills = f.doc.get(main_tiled).unwrap().paint().fills.clone();
    if let Some(Brush::Pattern(p)) = fills[0].brush.literal_mut() {
        p.source = main_star;
    }
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills,
    }]);
    assert_eq!(pattern_of(&f.doc, tiled), (star, 2.0), "and back");

    let fills = keyed(&f.doc, tiled, 3.0);
    f.commit(vec![Operation::SetFills { id: tiled, fills }]);
    let fills = keyed(&f.doc, main_tiled, 4.0);
    f.commit(vec![Operation::SetFills {
        id: main_tiled,
        fills,
    }]);
    assert_eq!(pattern_of(&f.doc, tiled), (star, 3.0), "kept");

    let mut scratch = f.doc.clone();
    let mut ids = IdSource::new(0x9B);
    let kind = mastik_core::push::Kind::Fields;
    let mut tx = Transaction(mastik_core::push::push(&f.doc, kind, inst, &mut ids));
    mastik_core::propagate::owed(&scratch, &mut tx, &mut ids);
    scratch.apply(&tx).expect("the push applies");
    assert_eq!(
        pattern_of(&scratch, main_tiled),
        (main_star, 3.0),
        "the main's star"
    );

    let reset = mastik_core::reset::overrides(&f.doc, tiled)
        .pop()
        .expect("one override")
        .reset;
    f.commit(vec![reset]);
    assert_eq!(
        pattern_of(&f.doc, tiled),
        (star, 4.0),
        "the reset's own star"
    );
}

/// A layer the main gains that tiles a layer the main already held reaches the
/// instance tiling the instance's copy; restored by a structural reset after the
/// instance deleted it, it tiles that copy again.
/// flip: `propagate_structure`'s gained copy without `ref_at_copy` → fails at
/// "gained"; `restore_missing` without it → fails at "restored".
#[test]
fn a_layer_the_main_gains_or_a_reset_restores_tiles_the_instances_copy() {
    let mut f = Fixture::new();
    f.make_main();
    let inst = f.place();
    let star = named(&f.doc, inst, "Star");
    let (added, card, main_star) = (f.ids.mint(), f.card, f.star);
    f.commit(vec![
        Operation::CreateNode {
            id: added,
            parent: card,
            index: 2,
            kind: rect(40.0, 40.0),
            transform: None,
            name: Some("Added".into()),
        },
        Operation::SetFills {
            id: added,
            fills: tiling(main_star, 1.0),
        },
    ]);
    let copy = named(&f.doc, inst, "Added");
    assert_eq!(pattern_of(&f.doc, copy).0, star, "gained");

    f.commit(vec![Operation::DeleteNode { id: copy }]);
    let kind = mastik_core::reset::Kind::Children;
    let ops = mastik_core::reset::reset(&f.doc, kind, &[inst], &mut f.ids);
    f.commit(ops);
    let back = named(&f.doc, inst, "Added");
    assert_eq!(pattern_of(&f.doc, back).0, star, "restored");
}

/// A switch to another variant tiles the instance's copy of that variant's star.
/// flip: `rewrite`'s carried fills without `at_copy` → fails at the assert.
#[test]
fn a_variant_switch_tiles_the_instances_own_copy() {
    let mut f = Fixture::new();
    let page = f.page;
    let (nodes, second) =
        mastik_core::document::remap_subtree(&f.doc.capture_subtree(f.card).unwrap(), &mut f.ids)
            .unwrap();
    let second_star = nodes.iter().find(|n| n.name() == "Star").unwrap().id();
    let second_tiled = nodes.iter().find(|n| n.name() == "Tiled").unwrap().id();
    f.commit(vec![
        Operation::InsertSubtree {
            nodes,
            parent: page,
            index: 1,
        },
        Operation::SetName {
            id: f.card,
            name: "Card/On".into(),
        },
        Operation::SetName {
            id: second,
            name: "Card/Off".into(),
        },
        // The variants differ in the fill, so the switch carries it.
        Operation::SetFills {
            id: second_tiled,
            fills: tiling(second_star, 2.0),
        },
    ]);
    for main in [f.card, second] {
        f.commit(vec![Operation::SetComponent {
            id: main,
            component: true,
        }]);
    }
    let res = Resolved::rebuild(&f.doc);
    let (tx, _) =
        mastik_core::variant::combine(&f.doc, &res, &mut f.ids, &[f.card, second]).unwrap();
    f.commit(tx.0);
    let inst = f.place();
    let tx = mastik_core::variant::switch(&f.doc, inst, second, &mut f.ids).expect("a switch");
    f.commit(tx.0);
    let (star, tiled) = (named(&f.doc, inst, "Star"), named(&f.doc, inst, "Tiled"));
    assert_eq!(f.doc.get(star).unwrap().link(), Some(second_star));
    assert_eq!(pattern_of(&f.doc, tiled), (star, 2.0));
    assert_eq!(mastik_core::reset::overrides(&f.doc, tiled), Vec::new());
}

/// `f`'s document published as a kit.
fn publish(f: &mut Fixture) -> Published {
    f.doc.set_meta(DocumentMeta {
        id: Some(KIT.into()),
        name: Some("Atlas".into()),
        kit: Some(KitMark {
            version: 1,
            ..KitMark::default()
        }),
        ..DocumentMeta::default()
    });
    kit::freeze(&f.doc).expect("the kit has a main")
}

/// A consumer with an instance of `main` inserted from `published`.
fn consume(published: &Published, main: NodeId) -> (Document, NodeId) {
    let mut ids = IdSource::new(0xDC);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (tx, made) = kit::insert(&doc, &mut ids, KIT, 1, published, main, page).unwrap();
    doc.apply(&tx).expect("the insert applies");
    (doc, made)
}

/// A kit main whose fill tiles its own layer is vendored tiling the vault's copy
/// of it, and its instance tiles the instance's own.
/// flip: `remap_subtree` cloning the paint unmapped → fails at "the vault's".
#[test]
fn a_vendored_main_tiles_its_own_copy() {
    let mut f = Fixture::new();
    f.make_main();
    let published = publish(&mut f);
    let (d, inst) = consume(&published, f.card);
    let main = d.get(inst).unwrap().link().unwrap();
    assert!(d.in_vault(main));
    let (star, tiled) = (named(&d, main, "Star"), named(&d, main, "Tiled"));
    assert_eq!(pattern_of(&d, tiled).0, star, "the vault's star");
    let (star, tiled) = (named(&d, inst, "Star"), named(&d, inst, "Tiled"));
    assert_eq!(pattern_of(&d, tiled).0, star, "the instance's star");
}

/// A main whose path draws with a brush outside it is published with the path's
/// drawing baked, so a consumer's instance draws the brush's ink rather than the
/// path's bare stroke; the kit itself keeps its live link, and a publish of the
/// same document freezes the same bytes.
/// flip: `freeze` without `baked_outside` → fails at "no live link".
#[test]
fn a_brush_outside_a_published_main_is_baked() {
    let mut f = Fixture::new();
    let (brush, path, card, page) = (f.ids.mint(), f.ids.mint(), f.card, f.page);
    let mut line = BezPath::new();
    line.move_to((0.0, 150.0));
    line.line_to((250.0, 150.0));
    f.commit(vec![
        Operation::CreateNode {
            id: brush,
            parent: page,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(80.0, 20.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Leaf".into()),
        },
        Operation::SetFills {
            id: brush,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(mastik_core::peniko::Color::from_rgb8(0x40, 0xa0, 0x60)).into(),
                visible: true,
            }]),
        },
        Operation::CreateNode {
            id: path,
            parent: card,
            index: 2,
            kind: NodeKind::Path {
                path: line,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: None,
            name: Some("Vine".into()),
        },
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(
                brush,
                mastik_core::apply_brush::Mode::Art(mastik_core::apply_brush::Art::DEFAULT),
            )),
        },
    ]);
    f.make_main();
    let published = publish(&mut f);
    assert!(
        f.doc.get(path).unwrap().brush().is_some(),
        "the kit keeps its link"
    );
    let frozen = published.document();
    assert!(
        mastik_core::build::subtree_nodes(frozen, &[card])
            .iter()
            .all(|id| frozen.get(*id).unwrap().brush().is_none()),
        "no live link"
    );
    assert!(
        mastik_core::build::subtree_nodes(frozen, &[card])
            .iter()
            .any(|id| frozen.get(*id).unwrap().name().starts_with("Brushed")),
        "the bake's group is published"
    );
    assert_eq!(
        kit::freeze(&f.doc).unwrap().document(),
        frozen,
        "a second publish freezes the same document"
    );

    let (d, inst) = consume(&published, card);
    let res = Resolved::rebuild(&d);
    let baked = mastik_core::build::subtree_nodes(&d, &[inst])
        .into_iter()
        .find(|id| d.get(*id).unwrap().name().starts_with("Brushed"))
        .expect("the instance holds the bake");
    assert!(res.world_bounds(baked).is_some(), "and draws it");
}

/// A path `id` under `parent` stroked with live brush `brush`.
fn brushed(id: NodeId, parent: NodeId, brush: NodeId, name: &str) -> Vec<Operation> {
    let mut line = BezPath::new();
    line.move_to((0.0, 150.0));
    line.line_to((250.0, 150.0));
    vec![
        Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Path {
                path: line,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: None,
            name: Some(name.into()),
        },
        Operation::SetStrokes {
            id,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id,
            brush: Some(BrushLink::new(
                brush,
                mastik_core::apply_brush::Mode::Art(mastik_core::apply_brush::Art::DEFAULT),
            )),
        },
    ]
}

/// One main's bake never renumbers another's: *Card* gains a second brushed
/// path, so its bake mints more ids, and *Badge*, untouched, is not counted
/// as changed.
/// flip: `baked_outside` minting every bake from one `IdSource` → fails at
/// "Badge unchanged".
#[test]
fn one_mains_bake_does_not_renumber_anothers() {
    let mut f = Fixture::new();
    let [brush, badge, vine, twig, tendril] = [(); 5].map(|_| f.ids.mint());
    let (card, page) = (f.card, f.page);
    let mut ops = vec![
        Operation::CreateNode {
            id: brush,
            parent: page,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(80.0, 20.0),
                arc: Default::default(),
            },
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Leaf".into()),
        },
        Operation::SetFills {
            id: brush,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(mastik_core::peniko::Color::from_rgb8(0x40, 0xa0, 0x60)).into(),
                visible: true,
            }]),
        },
        Operation::CreateNode {
            id: badge,
            parent: page,
            index: 2,
            kind: NodeKind::Artboard {
                size: Size::new(300.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((0.0, 400.0))),
            name: Some("Badge".into()),
        },
    ];
    ops.extend(brushed(vine, card, brush, "Vine"));
    ops.extend(brushed(twig, badge, brush, "Twig"));
    f.commit(ops);
    f.make_main();
    f.commit(vec![Operation::SetComponent {
        id: badge,
        component: true,
    }]);
    let published = publish(&mut f);
    f.doc.set_published(Some(published));
    assert!(
        kit::changes(&f.doc).changed.is_empty(),
        "the fixture: as published"
    );

    f.commit(brushed(tendril, card, brush, "Tendril"));
    let changed = kit::changes(&f.doc).changed;
    assert!(changed.contains(&card), "the fixture: Card changed");
    assert!(!changed.contains(&badge), "Badge unchanged");
}

/// A pattern held by a fill style tiles each user's own source: a duplicate of
/// the frame and a vendored kit main keep their own copy of the star, and a
/// style edit reaches them on it.
/// flip: `style::own_sources` keeping the style's source → fails at "the
/// style's edit".
#[test]
fn a_styled_pattern_tiles_each_users_own_source() {
    use mastik_core::style::{Style, StyleValue};
    let mut f = Fixture::new();
    let style = f.ids.mint_style();
    let tiled = f.tiled;
    f.commit(vec![
        Operation::AddStyle {
            style: Style {
                id: style,
                name: "Stars".into(),
                value: StyleValue::Fills(tiling(f.star, 1.0)),
                origin: None,
                forked: None,
                description: String::new(),
            },
        },
        Operation::SetFillStyle {
            id: tiled,
            style: Some(style),
        },
    ]);
    let copy = f.place();
    let (star, copy_tiled) = (named(&f.doc, copy, "Star"), named(&f.doc, copy, "Tiled"));
    assert_eq!(
        pattern_of(&f.doc, copy_tiled).0,
        star,
        "the duplicate's star"
    );

    f.commit(vec![Operation::SetStyleValue {
        id: style,
        value: StyleValue::Fills(tiling(f.star, 2.0)),
    }]);
    assert_eq!(
        pattern_of(&f.doc, copy_tiled),
        (star, 2.0),
        "the style's edit"
    );
    assert_eq!(pattern_of(&f.doc, tiled), (f.star, 2.0));

    f.make_main();
    let published = publish(&mut f);
    let (d, inst) = consume(&published, f.card);
    let main = d.get(inst).unwrap().link().unwrap();
    let (star, tiled) = (named(&d, main, "Star"), named(&d, main, "Tiled"));
    assert_eq!(pattern_of(&d, tiled).0, star, "the vault's star");
}

/// A path in one published main drawing with a brush inside another published
/// main is published baked: a consumer vendors the first without the second.
/// flip: `baked_outside` taking "inside" over every published main → fails at "no
/// live link".
#[test]
fn a_brush_in_another_published_main_is_baked() {
    let mut f = Fixture::new();
    let (shelf, brush, path, card, page) =
        (f.ids.mint(), f.ids.mint(), f.ids.mint(), f.card, f.page);
    let mut line = BezPath::new();
    line.move_to((0.0, 150.0));
    line.line_to((250.0, 150.0));
    f.commit(vec![
        Operation::CreateNode {
            id: shelf,
            parent: page,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 40.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Shelf".into()),
        },
        Operation::CreateNode {
            id: brush,
            parent: shelf,
            index: 0,
            kind: NodeKind::Ellipse {
                size: Size::new(80.0, 20.0),
                arc: Default::default(),
            },
            transform: None,
            name: Some("Leaf".into()),
        },
        Operation::SetFills {
            id: brush,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(mastik_core::peniko::Color::from_rgb8(0x40, 0xa0, 0x60)).into(),
                visible: true,
            }]),
        },
        Operation::CreateNode {
            id: path,
            parent: card,
            index: 2,
            kind: NodeKind::Path {
                path: line,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: None,
            name: Some("Vine".into()),
        },
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(
                brush,
                mastik_core::apply_brush::Mode::Art(mastik_core::apply_brush::Art::DEFAULT),
            )),
        },
    ]);
    f.make_main();
    f.commit(vec![Operation::SetComponent {
        id: shelf,
        component: true,
    }]);
    let published = publish(&mut f);
    let frozen = published.document();
    assert!(
        mastik_core::build::subtree_nodes(frozen, &[card])
            .iter()
            .all(|id| frozen.get(*id).unwrap().brush().is_none()),
        "no live link"
    );
}

/// A published main tiling a layer outside it is named for the publish message:
/// a consumer gets no such layer.
/// flip: `tiles_outside` answering nothing → fails at the first assert.
#[test]
fn a_pattern_tiling_outside_its_main_is_named_at_publish() {
    let mut f = Fixture::new();
    let (moon, page, tiled) = (f.ids.mint(), f.page, f.tiled);
    f.commit(vec![
        Operation::CreateNode {
            id: moon,
            parent: page,
            index: 1,
            kind: rect(8.0, 8.0),
            transform: Some(Affine::translate((400.0, 0.0))),
            name: Some("Moon".into()),
        },
        Operation::SetFills {
            id: tiled,
            fills: tiling(moon, 1.0),
        },
    ]);
    f.make_main();
    assert_eq!(kit::tiles_outside(&f.doc), vec![tiled]);
    let mut fills = f.doc.get(tiled).unwrap().paint().fills.clone();
    if let Some(Brush::Pattern(p)) = fills[0].brush.literal_mut() {
        p.source = f.star;
    }
    f.commit(vec![Operation::SetFills { id: tiled, fills }]);
    assert_eq!(kit::tiles_outside(&f.doc), Vec::new(), "its own star");
}
