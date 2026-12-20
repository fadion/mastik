//! Live brushes (`live_brush.rs`): a path linked to a brush layer, drawn from the
//! bake's geometry and kept up to date by `Resolved` as either one changes.
//!
//! The fixture's path and brush sit in a frame translated by (50, 30), as in
//! `apply_brush.rs`'s tests.

use mastik_core::apply_brush::{Art, Mode, Refusal, Scatter};
use mastik_core::kurbo::{Affine, BezPath, Point, Shape, Size};
use mastik_core::live_brush::{self, BrushLink};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, GeometryPatch, IdSource, NodeId, NodeKind, Operation, Resolved, Stroke,
    Transaction, item::keyed_by_position,
};

const GREEN: Color = Color::from_rgb8(0x40, 0xa0, 0x60);

struct Fixture {
    doc: Document,
    res: Resolved,
    ids: IdSource,
    frame: NodeId,
    path: NodeId,
    leaf: NodeId,
}

impl Fixture {
    /// A stroked path from (0, 100) to (400, 100) in the frame and a green 80 × 20
    /// ellipse named *Leaf* inside a group.
    fn new() -> Self {
        let mut ids = IdSource::new(0xB8);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, path, group, leaf) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let mut line = BezPath::new();
        line.move_to((0.0, 100.0));
        line.line_to((400.0, 100.0));
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(600.0, 400.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((50.0, 30.0))),
                name: None,
            },
            Operation::CreateNode {
                id: path,
                parent: frame,
                index: 0,
                kind: NodeKind::Path {
                    path: line,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: Default::default(),
                },
                transform: None,
                name: Some("Stroke line".into()),
            },
            Operation::SetStrokes {
                id: path,
                strokes: keyed_by_position([Stroke::default()]),
            },
            Operation::CreateNode {
                id: group,
                parent: frame,
                index: 1,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: leaf,
                parent: group,
                index: 0,
                kind: NodeKind::Ellipse {
                    size: Size::new(80.0, 20.0),
                    arc: Default::default(),
                },
                transform: Some(Affine::translate((100.0, 250.0))),
                name: Some("Leaf".into()),
            },
            Operation::SetFills {
                id: leaf,
                fills: keyed_by_position([Fill {
                    brush: Brush::Solid(GREEN).into(),
                    visible: true,
                }]),
            },
        ]))
        .expect("build the fixture");
        let res = Resolved::rebuild(&doc);
        Fixture {
            doc,
            res,
            ids,
            frame,
            path,
            leaf,
        }
    }

    /// `ops` applied, the resolve brought up to date the way the app does it.
    fn edit(&mut self, ops: Vec<Operation>) {
        let out = self.doc.apply(&Transaction(ops)).expect("the edit applies");
        self.res.update(&self.doc, &out.dirty);
    }

    fn link(&mut self, mode: Mode) {
        let brush = Some(BrushLink::new(self.leaf, mode));
        self.edit(vec![Operation::SetBrush {
            id: self.path,
            brush,
        }]);
    }

    /// The live resolve agrees with one rebuilt from scratch on the brush.
    fn agrees(&self) {
        let fresh = Resolved::rebuild(&self.doc);
        assert_eq!(
            self.res.brush_ink(self.path).map(|i| (**i).clone()),
            fresh.brush_ink(self.path).map(|i| (**i).clone()),
            "the brush ink drifted from a rebuild"
        );
        assert_eq!(
            self.res.ink_bounds(self.path),
            fresh.ink_bounds(self.path),
            "the ink box drifted from a rebuild"
        );
    }
}

/// Linking a brush gives the path ink along its whole length and an ink box
/// that holds it, and its strokes give way.
#[test]
fn a_linked_brush_draws_along_the_path() {
    let mut f = Fixture::new();
    assert!(!live_brush::hides_strokes(&f.doc, f.path));
    f.link(Mode::Art(Art {
        width: 2.0,
        ..Art::DEFAULT
    }));
    assert!(live_brush::hides_strokes(&f.doc, f.path));
    let ink = f.res.brush_ink(f.path).expect("the brush draws");
    let b = ink.path.bounding_box();
    // In the path's own space: the line at y 100, the leaf 20 tall times 2.
    assert!(
        (b.x0 - 0.0).abs() < 0.5 && (b.x1 - 400.0).abs() < 0.5,
        "{b:?}"
    );
    assert!(
        (b.y0 - 80.0).abs() < 0.5 && (b.y1 - 120.0).abs() < 0.5,
        "{b:?}"
    );
    let ink_box = f.res.ink_bounds(f.path).expect("an ink box");
    assert!(ink_box.y0 <= 30.0 + 80.0 + 0.5, "{ink_box:?}");
    f.agrees();
}

/// A brush casting a hard (8, 8) shadow, drawn along a path turned 45°: the
/// path's ink box holds the shadow's far corner, read per contributor rather
/// than from merged insets.
/// flip: `brush_extent` growing by `escaped(…, stack_escape(…), at)` → fails at
/// "the shadow's far corner".
#[test]
fn a_turned_brush_shadow_is_inside_the_ink_box() {
    use mastik_core::effect::{Effect, EffectKind, Shadow};
    let mut f = Fixture::new();
    f.edit(vec![
        Operation::SetTransform {
            id: f.path,
            transform: Affine::rotate(std::f64::consts::FRAC_PI_4),
        },
        Operation::SetEffects {
            id: f.leaf,
            effects: keyed_by_position([Effect::new(EffectKind::DropShadow(Shadow {
                offset: mastik_core::kurbo::Vec2::new(8.0, 8.0),
                blur: 0.0,
                spread: 0.0,
                color: Color::BLACK,
                blend: mastik_core::BlendMode::Normal,
            }))]),
        },
    ]);
    f.link(Mode::Art(Art::DEFAULT));
    let ink = f.res.brush_ink(f.path).expect("the brush draws");
    let world = f.res.world_transform(f.path).expect("placed");
    let ink_box = f.res.ink_bounds(f.path).expect("an ink box");
    for place in &ink.places {
        let at = world * *place * Affine::translate((8.0, 8.0));
        let shadow = mastik_core::geometry::transform_rect(at, ink.path.bounding_box());
        assert!(
            ink_box.y1 >= shadow.y1 - 1e-6 && ink_box.x0 <= shadow.x0 + 1e-6,
            "the shadow's far corner: {shadow:?} in {ink_box:?}"
        );
    }
    f.agrees();
}

/// Reshaping the brush, or moving the group it sits in, redraws its users;
/// the update agrees with a rebuild each time.
#[test]
fn editing_the_brush_redraws_its_users() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let before = f.res.brush_ink(f.path).cloned().expect("ink");
    f.edit(vec![Operation::SetGeometry {
        id: f.leaf,
        geometry: GeometryPatch::Size(Size::new(80.0, 40.0)),
    }]);
    let after = f.res.brush_ink(f.path).cloned().expect("ink");
    assert_ne!(*before, *after, "a taller brush draws taller ink");
    f.agrees();
    // Moving the brush's group: a brush is read from its own box, so the ink
    // stays, and the resolve still agrees.
    let group = f.doc.get(f.leaf).and_then(|n| n.parent()).unwrap();
    f.edit(vec![Operation::SetTransform {
        id: group,
        transform: Affine::translate((-60.0, 10.0)),
    }]);
    let moved = f.res.brush_ink(f.path).cloned().expect("ink");
    let drift = moved
        .path
        .bounding_box()
        .union(after.path.bounding_box())
        .size()
        - after.path.bounding_box().size();
    assert!(drift.width.abs() < 1e-6 && drift.height.abs() < 1e-6);
    f.agrees();
    // Scatter, then a path edit.
    f.link(Mode::Scatter(Scatter::DEFAULT));
    let copies = f.res.brush_ink(f.path).map(|i| i.places.len()).unwrap_or(0);
    assert!(copies > 1, "scatter lays several copies");
    let mut longer = BezPath::new();
    longer.move_to((0.0, 100.0));
    longer.line_to((560.0, 100.0));
    f.edit(vec![Operation::SetGeometry {
        id: f.path,
        geometry: GeometryPatch::Path {
            path: longer,
            corner_radii: Vec::new(),
            mirror: None,
        },
    }]);
    let more = f.res.brush_ink(f.path).map(|i| i.places.len()).unwrap_or(0);
    assert!(more > copies, "a longer path takes more copies");
    f.agrees();
}

/// Hiding the link draws the path's strokes again and no ink.
#[test]
fn a_hidden_brush_gives_back_the_strokes() {
    let mut f = Fixture::new();
    let mut link = BrushLink::new(f.leaf, Mode::Art(Art::DEFAULT));
    link.visible = false;
    f.edit(vec![Operation::SetBrush {
        id: f.path,
        brush: Some(link),
    }]);
    assert!(!live_brush::hides_strokes(&f.doc, f.path));
    assert!(f.res.brush_ink(f.path).is_none());
    f.agrees();
}

/// A link draws in place of the strokes only shown and naming a layer the
/// document holds outside the vault: the one test the committed walk and a
/// preview both ask.
/// flip: `BrushLink::shows_in` without its `contains` → fails at "a brush the
/// document lost".
#[test]
fn a_link_shows_only_shown_and_to_a_held_brush() {
    let f = Fixture::new();
    let link = BrushLink::new(f.leaf, Mode::Art(Art::DEFAULT));
    assert!(link.shows_in(&f.doc), "a shown link to a held brush");
    let hidden = BrushLink {
        visible: false,
        ..link
    };
    assert!(!hidden.shows_in(&f.doc), "a hidden link");
    let mut gone = f.doc.clone();
    gone.apply(&Transaction(vec![Operation::DeleteNode { id: f.leaf }]))
        .unwrap();
    assert!(!link.shows_in(&gone), "a brush the document lost");
}

/// A click on the brush's ink picks the path layer, never the brush.
#[test]
fn a_click_on_the_ink_picks_the_brushed_layer() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art {
        width: 2.0,
        ..Art::DEFAULT
    }));
    let page = f.doc.first_page();
    // 15 above the line's centre, in world space: inside the 40-tall ink.
    let hits = mastik_core::query::hit_test(&f.res, &f.doc, page, Point::new(250.0, 115.0), 0.0);
    assert_eq!(hits.first(), Some(&f.path), "{hits:?}");
}

/// Deleting the brush bakes every layer drawn with it in the same edit, so the
/// document never holds a link to nothing; undo brings the link back.
#[test]
fn deleting_the_brush_bakes_its_users() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let delete = Transaction(vec![Operation::DeleteNode { id: f.leaf }]);
    let mut ops = live_brush::baked_for_deletes(&f.doc, &f.res, &delete, &mut f.ids);
    assert!(!ops.is_empty(), "the user is baked");
    ops.extend(delete.0);
    let out = f
        .doc
        .apply(&Transaction(ops))
        .expect("the bake and delete apply");
    assert!(
        f.doc.get(f.path).is_none(),
        "an unfilled path goes with its bake"
    );
    let group = f.doc.get(f.frame).unwrap().children()[0];
    let g = f.doc.get(group).unwrap();
    assert_eq!(g.name(), "Brushed · Leaf");
    assert!(
        f.doc
            .node_ids()
            .all(|id| f.doc.get(id).is_some_and(|n| n.brush().is_none()))
    );
    f.doc.apply(&out.inverse).expect("undo");
    assert_eq!(
        f.doc.get(f.path).and_then(|n| n.brush()).map(|l| l.of),
        Some(f.leaf)
    );
}

/// A brushed mask's bake puts a group in its place that is the mask, so the
/// layers above stay clipped.
#[test]
fn a_baked_mask_stays_a_mask() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    f.edit(vec![
        Operation::SetMask {
            id: f.path,
            mask: true,
        },
        Operation::SetMaskInverted {
            id: f.path,
            inverted: true,
        },
    ]);
    let (view, _, _) = live_brush::baked_view(&f.doc, &f.res, &[f.frame]).expect("a bake");
    let first = view.get(f.frame).unwrap().children()[0];
    let g = view.get(first).unwrap();
    assert_eq!(g.name(), "Brushed · Leaf");
    assert!(
        g.mask() && g.mask_inverted(),
        "the bake's group masks in the path's place"
    );
}

/// A turned path's shadow, drawn in its own space, keeps its direction in the
/// bake's untransformed group: a (0, 8) offset on a path turned 90° is (−8, 0).
/// flip: `carried_layer` copying the effects verbatim → fails at "the shadow turns".
#[test]
fn a_baked_turned_paths_shadow_keeps_its_direction() {
    use mastik_core::{Effect, EffectKind, Shadow};
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    f.edit(vec![
        Operation::SetTransform {
            id: f.path,
            transform: Affine::rotate(std::f64::consts::FRAC_PI_2),
        },
        Operation::SetEffects {
            id: f.path,
            effects: keyed_by_position([Effect::new(EffectKind::DropShadow(Shadow {
                offset: mastik_core::kurbo::Vec2::new(0.0, 8.0),
                ..Default::default()
            }))]),
        },
    ]);
    let (view, _, _) = live_brush::baked_view(&f.doc, &f.res, &[f.frame]).expect("a bake");
    let first = view.get(f.frame).unwrap().children()[0];
    let g = view.get(first).unwrap();
    assert_eq!(g.name(), "Brushed · Leaf");
    let EffectKind::DropShadow(sh) = &g.effects()[0].kind else {
        panic!("a drop shadow")
    };
    assert!(
        (sh.offset.x + 8.0).abs() < 1e-9 && sh.offset.y.abs() < 1e-9,
        "the shadow turns: {:?}",
        sh.offset
    );
}

/// A pattern tiling a brushed layer outside the origins tiles the bake's group
/// in the baked view, so the export's tiles show the ink.
#[test]
fn a_baked_view_tiles_a_brushed_sources_bake() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let (board, tiled) = (f.ids.mint(), f.ids.mint());
    f.edit(vec![
        Operation::CreateNode {
            id: board,
            parent: f.doc.first_page(),
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(300.0, 300.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((900.0, 0.0))),
            name: None,
        },
        Operation::CreateNode {
            id: tiled,
            parent: board,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(300.0, 300.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::SetFills {
            id: tiled,
            fills: keyed_by_position([Fill {
                brush: Brush::Pattern(mastik_core::pattern::PatternPaint::new(f.path)).into(),
                visible: true,
            }]),
        },
    ]);
    let (view, _, _) = live_brush::baked_view(&f.doc, &f.res, &[board]).expect("the source bakes");
    let fill = &view.get(tiled).unwrap().paint().fills[0].value;
    let Some(Brush::Pattern(p)) = fill.brush.literal() else {
        panic!("still a pattern");
    };
    assert_eq!(
        view.get(p.source).map(|n| n.name().to_string()).as_deref(),
        Some("Brushed · Leaf"),
        "the pattern tiles the bake"
    );
}

/// Outlining a brush shape retargets its users at the new path, unbaked, and
/// outlining a brushed shape carries its own link.
#[test]
fn outlining_keeps_live_brush_links() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let rect = f.ids.mint();
    f.edit(vec![
        Operation::CreateNode {
            id: rect,
            parent: f.frame,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(200.0, 40.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::SetBrush {
            id: rect,
            brush: Some(BrushLink::new(f.leaf, Mode::Art(Art::DEFAULT))),
        },
    ]);

    let (tx, outlined) =
        mastik_core::build::outline(&f.doc, &f.res, &mut f.ids, f.leaf).expect("outline");
    assert!(
        live_brush::baked_for_deletes(&f.doc, &f.res, &tx, &mut f.ids).is_empty(),
        "no user of the outlined brush is baked"
    );
    f.edit(tx.0);
    assert_eq!(link_of(&f, f.path).of, outlined);
    assert_eq!(link_of(&f, rect).of, outlined);

    let (tx, rect_path) =
        mastik_core::build::outline(&f.doc, &f.res, &mut f.ids, rect).expect("outline the rect");
    f.edit(tx.0);
    assert_eq!(link_of(&f, rect_path).of, outlined, "the rect's own link");
}

/// A brush can't be drawn along a path it brushes; relinking the same pair is
/// no loop.
#[test]
fn a_looping_link_is_refused() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    // The leaf drawn along the path, and now the path asked to brush the leaf.
    assert_eq!(
        live_brush::refusal(&f.doc, &f.res, f.leaf, f.path),
        Some(Refusal::Loop)
    );
    assert_eq!(
        live_brush::refusal(&f.doc, &f.res, f.path, f.leaf),
        None,
        "relinking the same pair is no loop"
    );
}

/// The save file keeps the link and its options.
#[test]
fn the_save_file_keeps_the_link() {
    let mut f = Fixture::new();
    let mode = Mode::Scatter(Scatter {
        seed: 7,
        ..Scatter::DEFAULT
    });
    f.link(mode);
    let bytes = mastik_core::io::save(&f.doc).expect("save");
    let back = mastik_core::io::load(&bytes).expect("load");
    let link = back.get(f.path).and_then(|n| n.brush()).expect("the link");
    assert_eq!(link, BrushLink::new(f.leaf, mode));
    let res = Resolved::rebuild(&back);
    assert!(res.brush_ink(f.path).is_some());
}

/// The fixture's frame made a main, with an instance of it beside: answers the
/// instance's path and its copy of *Leaf*.
fn with_instance(f: &mut Fixture) -> (NodeId, NodeId) {
    f.edit(vec![Operation::SetComponent {
        id: f.frame,
        component: true,
    }]);
    let root = f.doc.get(f.frame).and_then(|n| n.parent()).unwrap();
    let (tx, made) = mastik_core::build::insert_subtrees(
        &f.doc,
        &mut f.ids,
        &[mastik_core::Placement {
            nodes: f.doc.capture_subtree(f.frame).unwrap(),
            parent: root,
            index: None,
        }],
        Default::default(),
    );
    f.edit(tx.0);
    let copy_of = |src: NodeId| {
        mastik_core::build::subtree_nodes(&f.doc, &[made[0]])
            .into_iter()
            .find(|n| f.doc.get(*n).and_then(|n| n.link()) == Some(src))
            .expect("the instance's copy")
    };
    (copy_of(f.path), copy_of(f.leaf))
}

/// `ops` with everything the components owe them, applied: the commit's assembly.
fn commit(f: &mut Fixture, ops: Vec<Operation>) {
    let mut tx = Transaction(ops);
    mastik_core::propagate::owed(&f.doc, &mut tx, &mut f.ids);
    f.edit(tx.0);
}

fn link_of(f: &Fixture, id: NodeId) -> BrushLink {
    f.doc.get(id).and_then(|n| n.brush()).expect("the link")
}

/// A brushed path whose brush sits in the same main: each instance draws with
/// its own copy of the brush and shows no override for it.
#[test]
fn an_instance_draws_with_its_own_copy_of_the_brush() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let (path, leaf) = with_instance(&mut f);
    assert_eq!(
        link_of(&f, path).of,
        leaf,
        "the instance names its own brush"
    );
    assert!(f.res.brush_ink(path).is_some());
    assert_eq!(
        mastik_core::reset::overrides(&f.doc, path),
        Vec::new(),
        "the instance's brush is no override"
    );
    // An untouched copy goes with its source.
    let main_path = f.path;
    commit(&mut f, vec![Operation::DeleteNode { id: main_path }]);
    assert!(f.doc.get(path).is_none(), "the instance's path went too");
}

/// A brushed layer added to the main reaches the instance linked to the
/// instance's own copy of the brush.
/// flip: `propagate_structure` without the gained copy's `ref_at_copy` → fails
/// at "the instance's own brush".
#[test]
fn a_brushed_layer_added_to_a_main_lands_on_the_instances_brush() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let (_, leaf) = with_instance(&mut f);
    let (added, frame, main_leaf) = (f.ids.mint(), f.frame, f.leaf);
    let mut line = BezPath::new();
    line.move_to((0.0, 200.0));
    line.line_to((300.0, 200.0));
    commit(
        &mut f,
        vec![
            Operation::CreateNode {
                id: added,
                parent: frame,
                index: 0,
                kind: NodeKind::Path {
                    path: line,
                    corner_radii: Vec::new(),
                    corner_smoothing: 0.0,
                    mirror: Default::default(),
                },
                transform: None,
                name: None,
            },
            Operation::SetBrush {
                id: added,
                brush: Some(BrushLink::new(main_leaf, Mode::Art(Art::DEFAULT))),
            },
        ],
    );
    let copy = f
        .doc
        .node_ids()
        .find(|n| f.doc.get(*n).and_then(|n| n.link()) == Some(added))
        .expect("the instance gained a copy");
    assert_eq!(link_of(&f, copy).of, leaf, "the instance's own brush");
}

/// *Outline shape* on a main's brush leaves each instance one copy of the brush,
/// the new one, and its path linked to that copy.
/// flip: `propagate`'s landing through plain `ref_at_copy` → fails at "the
/// instance's new brush"; `follows_unlink` exempting only an unlink → fails at
/// "one brush".
#[test]
fn outlining_a_mains_brush_lands_the_instance_on_its_own_new_brush() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let (path, old_leaf) = with_instance(&mut f);
    let main_leaf = f.leaf;
    let (tx, new_main_leaf) =
        mastik_core::build::outline(&f.doc, &f.res, &mut f.ids, main_leaf).expect("an outline");
    commit(&mut f, tx.0);
    let instance = f.doc.get(path).and_then(|n| n.parent()).unwrap();
    let copies: Vec<NodeId> = mastik_core::build::subtree_nodes(&f.doc, &[instance])
        .into_iter()
        .filter(|n| f.doc.get(*n).and_then(|n| n.link()) == Some(new_main_leaf))
        .collect();
    assert_eq!(copies.len(), 1, "one copy of the new brush");
    assert!(f.doc.get(old_leaf).is_none(), "one brush");
    assert_eq!(link_of(&f, path).of, copies[0], "the instance's new brush");
}

/// A warp over a brushed rect and its ellipse brush replaces both and links the
/// new path to the new brush, whichever is the lower layer.
/// flip: `warp` replacing each leaf off the unedited document → fails at "a
/// warp" (the steps no longer apply to one another).
#[test]
fn a_warp_over_a_brushed_shape_and_its_brush_links_the_new_pair() {
    use mastik_core::warp::{Envelope, Preset, Warp};
    for below in [true, false] {
        let mut f = Fixture::new();
        let (shape, frame, leaf) = (f.ids.mint(), f.frame, f.leaf);
        f.edit(vec![
            Operation::CreateNode {
                id: shape,
                parent: frame,
                index: if below { 0 } else { 2 },
                kind: NodeKind::Rect {
                    size: Size::new(200.0, 60.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((20.0, 20.0))),
                name: Some("Band".into()),
            },
            Operation::SetBrush {
                id: shape,
                brush: Some(BrushLink::new(leaf, Mode::Art(Art::DEFAULT))),
            },
        ]);
        let warp = Warp {
            bounds: mastik_core::kurbo::Rect::new(0.0, 0.0, 700.0, 500.0),
            envelope: Envelope::Preset {
                preset: Preset::Arc,
                bend: 0.3,
                vertical: false,
            },
        };
        let (tx, picked) =
            mastik_core::warp::warp(&f.doc, &f.res, &mut f.ids, &[shape, leaf], &warp)
                .expect("a warp");
        let mut doc = f.doc.clone();
        doc.apply(&tx)
            .unwrap_or_else(|e| panic!("the warp commits, below: {below}: {e:?}"));
        let (new_shape, new_leaf) = (picked[0], picked[1]);
        assert!(doc.get(leaf).is_none() && doc.get(shape).is_none());
        assert_eq!(
            doc.get(new_shape).and_then(|n| n.brush()).map(|l| l.of),
            Some(new_leaf),
            "the new pair, below: {below}"
        );
    }
}

/// A path and its brush duplicated as two layers: the copy draws with the copied
/// brush.
/// flip: `insert_subtrees_as`'s cross-placement pass skipping `brush.of` → fails
/// at the assert.
#[test]
fn a_path_and_its_brush_duplicated_together_link_the_copies() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let placements = mastik_core::build::duplicate_placements(&f.doc, &[f.path, f.leaf]);
    assert_eq!(placements.len(), 2, "two placements");
    let (tx, made) =
        mastik_core::build::insert_subtrees(&f.doc, &mut f.ids, &placements, Default::default());
    f.edit(tx.0);
    let path_copy = made
        .iter()
        .copied()
        .find(|m| f.doc.get(*m).is_some_and(|n| n.brush().is_some()))
        .expect("the path's copy");
    let leaf_copy = made.iter().copied().find(|m| *m != path_copy).unwrap();
    assert_eq!(link_of(&f, path_copy).of, leaf_copy);
}

/// A path and its brush placed twice in one paste (*Paste to replace* over two
/// targets): each path's copy draws with the brush copied beside it, not the
/// last one made.
/// flip: `insert_subtrees_as` keeping one map across every placement → fails
/// at "the first round".
#[test]
fn a_pair_placed_twice_links_each_round_to_its_own_brush() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let once = || mastik_core::build::duplicate_placements(&f.doc, &[f.path, f.leaf]);
    let placements: Vec<_> = once().into_iter().chain(once()).collect();
    let (tx, made) =
        mastik_core::build::insert_subtrees(&f.doc, &mut f.ids, &placements, Default::default());
    f.edit(tx.0);
    assert_eq!(made.len(), 4, "two rounds of two");
    let round = |r: usize| {
        let pair = &made[2 * r..2 * r + 2];
        let path = *pair
            .iter()
            .find(|m| f.doc.get(**m).is_some_and(|n| n.brush().is_some()))
            .expect("the path's copy");
        let leaf = *pair.iter().find(|m| **m != path).unwrap();
        (path, leaf)
    };
    let (p1, l1) = round(0);
    let (p2, l2) = round(1);
    assert_eq!(link_of(&f, p1).of, l1, "the first round");
    assert_eq!(link_of(&f, p2).of, l2, "the second round");
}

/// A brushed path pinned by insets in a row, baked when its brush is deleted:
/// the bake's group stays out of the flow, so the next item keeps its place.
/// flip: `bake` without its insets carry → fails at "the next item stays".
#[test]
fn a_bake_in_an_auto_layout_keeps_the_path_place() {
    use mastik_core::container::{Display, Flex};
    use mastik_core::{Insets, LengthPct};
    let mut f = Fixture::new();
    let root = f.doc.get(f.frame).and_then(|n| n.parent()).unwrap();
    let (row, first, pinned, next, leaf) = (
        f.ids.mint(),
        f.ids.mint(),
        f.ids.mint(),
        f.ids.mint(),
        f.leaf,
    );
    let square = || NodeKind::Rect {
        size: Size::new(40.0, 40.0),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    };
    let mut line = BezPath::new();
    line.move_to((0.0, 0.0));
    line.line_to((200.0, 0.0));
    f.edit(vec![
        Operation::CreateNode {
            id: row,
            parent: root,
            index: 1,
            kind: NodeKind::Artboard {
                size: Size::new(500.0, 200.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((0.0, 600.0))),
            name: Some("Row".into()),
        },
        Operation::SetDisplay {
            id: row,
            display: Some(Display::Flex(Flex {
                column_gap: 10.0,
                ..Default::default()
            })),
        },
        Operation::CreateNode {
            id: first,
            parent: row,
            index: 0,
            kind: square(),
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: pinned,
            parent: row,
            index: 1,
            kind: NodeKind::Path {
                path: line,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: None,
            name: None,
        },
        Operation::SetStrokes {
            id: pinned,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetInsets {
            id: pinned,
            insets: Insets {
                left: Some(LengthPct::Px(20.0)),
                top: Some(LengthPct::Px(120.0)),
                ..Default::default()
            },
        },
        Operation::SetBrush {
            id: pinned,
            brush: Some(BrushLink::new(leaf, Mode::Art(Art::DEFAULT))),
        },
        Operation::CreateNode {
            id: next,
            parent: row,
            index: 2,
            kind: square(),
            transform: None,
            name: None,
        },
    ]);
    let before = f.res.world_bounds(next).unwrap();
    let mut tx = Transaction(vec![Operation::DeleteNode { id: leaf }]);
    let bakes = live_brush::baked_for_deletes(&f.doc, &f.res, &tx, &mut f.ids);
    assert!(!bakes.is_empty(), "the path is baked");
    tx.0.splice(0..0, bakes);
    f.edit(tx.0);
    assert_eq!(
        f.res.world_bounds(next).unwrap(),
        before,
        "the next item stays"
    );
}

/// *Outline stroke* is refused while a live brush hides the stroke it would
/// outline: the ink on screen is the brush's.
/// flip: `can_outline_stroke` without its `hides_strokes` test → fails at the
/// assert.
#[test]
fn outline_stroke_is_refused_while_a_brush_hides_the_stroke() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    assert!(!mastik_core::build::can_outline_stroke(&f.doc, f.path));
}

/// A path and its brush gained by a main in one edit reach the instance with the
/// path on the instance's copy of the brush, whichever comes first; deleted from
/// the instance and restored by a reset, the path names the restored brush.
/// flip: `propagate_structure` without `land_on_made` → fails at "gained";
/// `restore_missing` without it → fails at "restored".
#[test]
fn a_path_and_its_brush_gained_together_land_on_the_instances_brush() {
    for path_first in [true, false] {
        let mut f = Fixture::new();
        let (inst_path, _) = with_instance(&mut f);
        let instance = f.doc.get(inst_path).and_then(|n| n.parent()).unwrap();
        let (added, brush, frame) = (f.ids.mint(), f.ids.mint(), f.frame);
        let mut line = BezPath::new();
        line.move_to((0.0, 200.0));
        line.line_to((300.0, 200.0));
        let (pi, bi) = if path_first { (0, 1) } else { (1, 0) };
        commit(
            &mut f,
            vec![
                Operation::CreateNode {
                    id: brush,
                    parent: frame,
                    index: bi,
                    kind: NodeKind::Ellipse {
                        size: Size::new(40.0, 10.0),
                        arc: Default::default(),
                    },
                    transform: None,
                    name: Some("Seed".into()),
                },
                Operation::CreateNode {
                    id: added,
                    parent: frame,
                    index: pi,
                    kind: NodeKind::Path {
                        path: line,
                        corner_radii: Vec::new(),
                        corner_smoothing: 0.0,
                        mirror: Default::default(),
                    },
                    transform: None,
                    name: None,
                },
                Operation::SetBrush {
                    id: added,
                    brush: Some(BrushLink::new(brush, Mode::Art(Art::DEFAULT))),
                },
            ],
        );
        let copy_of = |f: &Fixture, src: NodeId| {
            mastik_core::build::subtree_nodes(&f.doc, &[instance])
                .into_iter()
                .find(|n| f.doc.get(*n).and_then(|n| n.link()) == Some(src))
                .expect("the instance's copy")
        };
        let (pc, bc) = (copy_of(&f, added), copy_of(&f, brush));
        assert_eq!(link_of(&f, pc).of, bc, "gained, path first: {path_first}");

        commit(
            &mut f,
            vec![
                Operation::DeleteNode { id: pc },
                Operation::DeleteNode { id: bc },
            ],
        );
        let kind = mastik_core::reset::Kind::Children;
        let ops = mastik_core::reset::reset(&f.doc, kind, &[instance], &mut f.ids);
        commit(&mut f, ops);
        let (pc, bc) = (copy_of(&f, added), copy_of(&f, brush));
        assert_eq!(link_of(&f, pc).of, bc, "restored, path first: {path_first}");
    }
}

/// The main's new brush options reach the instance, still naming the
/// instance's brush; options the instance set itself are kept, and their reset
/// puts the main's back on the instance's own brush.
#[test]
fn a_mains_brush_options_reach_its_instances() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let (path, leaf) = with_instance(&mut f);
    let (main_path, main_leaf) = (f.path, f.leaf);
    let scatter = Mode::Scatter(Scatter::DEFAULT);
    commit(
        &mut f,
        vec![Operation::SetBrush {
            id: main_path,
            brush: Some(BrushLink::new(main_leaf, scatter)),
        }],
    );
    assert_eq!(link_of(&f, path), BrushLink::new(leaf, scatter), "follows");
    let seeded = Mode::Scatter(Scatter {
        seed: 9,
        ..Scatter::DEFAULT
    });
    commit(
        &mut f,
        vec![Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(leaf, seeded)),
        }],
    );
    assert_eq!(mastik_core::reset::overrides(&f.doc, path).len(), 1);
    commit(
        &mut f,
        vec![Operation::SetBrush {
            id: main_path,
            brush: Some(BrushLink::new(main_leaf, Mode::Art(Art::DEFAULT))),
        }],
    );
    assert_eq!(link_of(&f, path), BrushLink::new(leaf, seeded), "kept");
    // Pushed, the main takes the options on its own brush.
    let instance = f.doc.get(path).and_then(|n| n.parent()).unwrap();
    let mut scratch = f.doc.clone();
    let mut ids = IdSource::new(0xC4);
    let kind = mastik_core::push::Kind::Fields;
    let mut tx = Transaction(mastik_core::push::push(&f.doc, kind, instance, &mut ids));
    mastik_core::propagate::owed(&scratch, &mut tx, &mut ids);
    scratch.apply(&tx).expect("the push applies");
    assert_eq!(
        scratch.get(main_path).and_then(|n| n.brush()),
        Some(BrushLink::new(main_leaf, seeded)),
        "the push names the main's brush"
    );
    let reset = mastik_core::reset::overrides(&f.doc, path)
        .pop()
        .expect("one override")
        .reset;
    commit(&mut f, vec![reset]);
    assert_eq!(
        link_of(&f, path),
        BrushLink::new(leaf, Mode::Art(Art::DEFAULT)),
        "the reset names the instance's brush"
    );
}

/// A copy of the brushed path pastes as its baked twin where *Leaf* is not,
/// naming the brush it baked, and as itself where it is.
#[test]
fn a_paste_where_the_brush_is_not_bakes_and_names_it() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let copied = vec![f.doc.capture_subtree(f.path).unwrap()];
    let baked = live_brush::baked_copies(&f.doc, &f.res, &[f.path], &mut f.ids);
    let elsewhere = Document::new(IdSource::new(0xD1).mint());
    let (subtrees, names) = live_brush::fitted(&elsewhere, &copied, &baked);
    assert_eq!(names, vec!["Leaf".to_string()]);
    assert_ne!(subtrees, copied, "the twin is pasted");
    let (subtrees, names) = live_brush::fitted(&f.doc, &copied, &baked);
    assert!(names.is_empty(), "{names:?}");
    assert_eq!(subtrees, copied, "the link is pasted where its brush is");
}

/// A copied group whose path *A* draws with a brush outside it, and whose
/// path *B* draws with *A*, pastes elsewhere with no layer linked to nothing:
/// *B* is baked too. flip: `baked_copies` without its chain closure → fails
/// at "linked to nothing".
#[test]
fn a_brush_chain_pastes_baked_through() {
    let mut f = Fixture::new();
    let (g, a, b) = (f.ids.mint(), f.ids.mint(), f.ids.mint());
    let line = |y: f64| {
        let mut p = BezPath::new();
        p.move_to((0.0, y));
        p.line_to((400.0, y));
        NodeKind::Path {
            path: p,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        }
    };
    let art = Mode::Art(Art::DEFAULT);
    f.edit(vec![
        Operation::CreateNode {
            id: g,
            parent: f.frame,
            index: 0,
            kind: NodeKind::Group,
            transform: None,
            name: None,
        },
        Operation::CreateNode {
            id: a,
            parent: g,
            index: 0,
            kind: line(50.0),
            transform: None,
            name: Some("A".into()),
        },
        Operation::CreateNode {
            id: b,
            parent: g,
            index: 1,
            kind: line(200.0),
            transform: None,
            name: Some("B".into()),
        },
        Operation::SetBrush {
            id: a,
            brush: Some(BrushLink::new(f.leaf, art)),
        },
        Operation::SetBrush {
            id: b,
            brush: Some(BrushLink::new(a, art)),
        },
    ]);
    let copied = vec![f.doc.capture_subtree(g).unwrap()];
    let baked = live_brush::baked_copies(&f.doc, &f.res, &[g], &mut f.ids);
    let elsewhere = Document::new(IdSource::new(0xD2).mint());
    let (subtrees, _) = live_brush::fitted(&elsewhere, &copied, &baked);
    let pasted: Vec<NodeId> = subtrees[0].iter().map(|n| n.id()).collect();
    let dangling: Vec<NodeId> = subtrees[0]
        .iter()
        .filter(|n| n.brush().is_some_and(|l| !pasted.contains(&l.of)))
        .map(|n| n.id())
        .collect();
    assert!(dangling.is_empty(), "linked to nothing: {dangling:?}");
}

/// Deleting the main's brush, as the app commits it (its users baked first,
/// then what the components owe), leaves no layer linked to nothing, though an
/// instance's path holds options of its own: its brush copy stays with it.
/// flip: `propagate_structure` without its spared-brush loop → fails at
/// "linked to nothing".
#[test]
fn deleting_a_mains_brush_leaves_no_instance_linked_to_nothing() {
    let mut f = Fixture::new();
    f.link(Mode::Scatter(Scatter::DEFAULT));
    let (path, leaf) = with_instance(&mut f);
    let own = Mode::Scatter(Scatter {
        seed: 9,
        ..Scatter::DEFAULT
    });
    commit(
        &mut f,
        vec![Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(leaf, own)),
        }],
    );
    let main_leaf = f.leaf;
    let delete = Transaction(vec![Operation::DeleteNode { id: main_leaf }]);
    let mut ops = live_brush::baked_for_deletes(&f.doc, &f.res, &delete, &mut f.ids);
    ops.extend(delete.0);
    commit(&mut f, ops);
    let dangling: Vec<NodeId> = mastik_core::build::subtree_nodes(&f.doc, &[f.frame])
        .into_iter()
        .chain([path])
        .filter(|id| {
            f.doc
                .get(*id)
                .and_then(|n| n.brush())
                .is_some_and(|l| !f.doc.contains(l.of))
        })
        .collect();
    assert!(dangling.is_empty(), "linked to nothing: {dangling:?}");
    assert!(
        f.doc.contains(leaf) && link_of(&f, path).of == leaf,
        "the instance keeps the brush it draws with"
    );
}

/// Deleting a main's brush whose filled user is kept by the bake takes the
/// brush out of an untouched instance too.
/// flip: the spare loop counting a copy that follows the unlink → fails at "no
/// stray copy".
#[test]
fn deleting_a_mains_brush_of_a_filled_path_leaves_no_stray_copy() {
    let mut f = Fixture::new();
    f.link(Mode::Art(Art::DEFAULT));
    let main_path = f.path;
    f.edit(vec![Operation::SetFills {
        id: main_path,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(GREEN).into(),
            visible: true,
        }]),
    }]);
    let (path, leaf) = with_instance(&mut f);
    let main_leaf = f.leaf;
    let delete = Transaction(vec![Operation::DeleteNode { id: main_leaf }]);
    let mut ops = live_brush::baked_for_deletes(&f.doc, &f.res, &delete, &mut f.ids);
    ops.extend(delete.0);
    commit(&mut f, ops);
    assert!(f.doc.get(path).is_some(), "the filled path stays");
    assert!(!f.doc.contains(leaf), "no stray copy of the brush");
}

/// The fixture's frame, brushed with *Leaf*, and a copy of it with each layer
/// named in `renames` renamed, combined into a set, with an instance of the
/// first. Answers the instance's root and the second variant.
fn two_variants(f: &mut Fixture, renames: &[(&str, &str)]) -> (NodeId, NodeId) {
    use mastik_core::variant;
    f.link(Mode::Art(Art::DEFAULT));
    let root = f.doc.get(f.frame).and_then(|n| n.parent()).unwrap();
    let (nodes, second) =
        mastik_core::document::remap_subtree(&f.doc.capture_subtree(f.frame).unwrap(), &mut f.ids)
            .unwrap();
    let mut ops: Vec<Operation> = renames
        .iter()
        .map(|(from, to)| Operation::SetName {
            id: nodes.iter().find(|n| n.name() == *from).unwrap().id(),
            name: (*to).into(),
        })
        .collect();
    ops.insert(
        0,
        Operation::InsertSubtree {
            nodes,
            parent: root,
            index: 1,
        },
    );
    ops.extend([
        Operation::SetName {
            id: f.frame,
            name: "Card/On".into(),
        },
        Operation::SetName {
            id: second,
            name: "Card/Off".into(),
        },
    ]);
    f.edit(ops);
    for main in [f.frame, second] {
        f.edit(vec![Operation::SetComponent {
            id: main,
            component: true,
        }]);
    }
    let (tx, _) = variant::combine(&f.doc, &f.res, &mut f.ids, &[f.frame, second]).unwrap();
    commit(f, tx.0);
    let (tx, made) = mastik_core::build::insert_subtrees(
        &f.doc,
        &mut f.ids,
        &[mastik_core::Placement {
            nodes: f.doc.capture_subtree(f.frame).unwrap(),
            parent: root,
            index: None,
        }],
        Default::default(),
    );
    f.edit(tx.0);
    (made[0], second)
}

/// The instance rooted at `instance` switched to `to`, with what it owes.
fn switch_to(f: &mut Fixture, instance: NodeId, to: NodeId) {
    let tx = mastik_core::variant::switch(&f.doc, instance, to, &mut f.ids).expect("a switch");
    commit(f, tx.0);
}

/// The layer named `name` in the instance rooted at `instance`.
fn named_in(f: &Fixture, instance: NodeId, name: &str) -> NodeId {
    mastik_core::build::subtree_nodes(&f.doc, &[instance])
        .into_iter()
        .find(|id| f.doc.get(*id).is_some_and(|n| n.name() == name))
        .unwrap_or_else(|| panic!("no {name} in the instance"))
}

/// A switch to a variant draws the instance's path with the instance's copy of
/// that variant's brush, whether the switch keeps the brush layer (same name) or
/// copies the variant's in (another name).
/// flip: `rewrite`'s `at_copy` as the identity → fails at "Leaf: … own copy";
/// `copy_of_new` without the inserted copies → fails at "Petal: … own copy";
/// the spared-brush loop counting rebrushed paths → fails at "Petal: … goes with
/// the switch".
#[test]
fn a_variant_switch_draws_with_the_instances_own_brush() {
    for brush_name in ["Leaf", "Petal"] {
        let mut f = Fixture::new();
        let (instance, second) = two_variants(&mut f, &[("Leaf", brush_name)]);
        switch_to(&mut f, instance, second);
        let path = named_in(&f, instance, "Stroke line");
        let brush = named_in(&f, instance, brush_name);
        assert_eq!(
            f.doc.get(instance).and_then(|n| n.link()),
            Some(second),
            "{brush_name}: the instance shows the second variant"
        );
        assert_eq!(
            link_of(&f, path).of,
            brush,
            "{brush_name}: the path draws with the instance's own copy"
        );
        assert_eq!(
            mastik_core::reset::overrides(&f.doc, path),
            Vec::new(),
            "{brush_name}: the switched path's brush is no override"
        );
        let leaves = mastik_core::build::subtree_nodes(&f.doc, &[instance])
            .into_iter()
            .filter(|id| f.doc.get(*id).is_some_and(|n| n.name() == "Leaf"))
            .count();
        assert_eq!(
            leaves,
            usize::from(brush_name == "Leaf"),
            "{brush_name}: the old variant's brush goes with the switch"
        );
    }
}

/// A switch leaves no layer linked to nothing: an instance's path set to draw
/// with its own copy of *Bud*, a layer the target variant does not have, keeps
/// that copy, which an untouched counterpart with no match would lose.
/// flip: `rewrite` skipping its spared-brush loop → fails at "linked to nothing".
#[test]
fn a_variant_switch_keeps_a_brush_the_instance_still_draws_with() {
    let mut f = Fixture::new();
    let bud = f.ids.mint();
    f.edit(vec![Operation::CreateNode {
        id: bud,
        parent: f.frame,
        index: 2,
        kind: NodeKind::Ellipse {
            size: Size::new(40.0, 40.0),
            arc: Default::default(),
        },
        transform: Some(Affine::translate((300.0, 250.0))),
        name: Some("Bud".into()),
    }]);
    let (instance, second) = two_variants(&mut f, &[("Bud", "Bloom")]);
    let path = named_in(&f, instance, "Stroke line");
    let own_bud = named_in(&f, instance, "Bud");
    commit(
        &mut f,
        vec![Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(own_bud, Mode::Art(Art::DEFAULT))),
        }],
    );
    switch_to(&mut f, instance, second);
    let of = link_of(&f, path).of;
    assert!(f.doc.contains(of), "the path is linked to nothing");
    assert_eq!(of, own_bud, "the path keeps the instance's Bud");
    assert!(f.res.brush_ink(path).is_some(), "the path still draws");
}
