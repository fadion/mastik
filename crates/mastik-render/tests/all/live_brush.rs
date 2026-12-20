//! A live brush through the scene walk: the brush's ink drawn in place of the
//! path's strokes, committed and under a preview that writes the link.

use mastik_core::Brush;
use mastik_core::apply_brush::{Mode, Scatter};
use mastik_core::kurbo::{Affine, BezPath, Rect, Size};
use mastik_core::live_brush::BrushLink;
use mastik_core::peniko::Color;
use mastik_core::{
    Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Stroke, Transaction,
    item::keyed_by_position,
};
use mastik_render::scene::{self, ClipRule, ScenePainter, StrokePaint, TextRun};
use mastik_render::{RenderOverrides, Viewport};

const GREEN: Color = Color::from_rgb8(0x40, 0xa0, 0x60);

/// The colour a preview gives the brush.
const RED: Color = Color::from_rgb8(0xd0, 0x30, 0x30);

/// Counts the green fills (the brush's), the red ones (a previewed brush's)
/// and every stroke laid.
#[derive(Default)]
struct Counter {
    green: usize,
    red: usize,
    strokes: usize,
}

impl ScenePainter for Counter {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _transform: Affine,
        _path: &BezPath,
        brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        _rule: ClipRule,
    ) {
        if matches!(brush, Brush::Solid(c) if *c == GREEN) {
            self.green += 1;
        }
        if matches!(brush, Brush::Solid(c) if *c == RED) {
            self.red += 1;
        }
    }
    fn stroke_path(&mut self, _transform: Affine, _path: &BezPath, _stroke: &StrokePaint<'_>) {
        self.strokes += 1;
    }
    fn draw_text(&mut self, _transform: Affine, _run: &TextRun<'_>) {}
    fn push_layer(&mut self, _t: Affine, _clip: Option<&BezPath>, _rule: ClipRule, _o: f32) {}
    fn push_mask_layer(&mut self) {}
    fn pop_layer(&mut self) {}
}

/// A stroked curve from (0, 100) to (400, 100) and a green 40 × 20 ellipse. A
/// curve, since a straight stroke snaps to the device and is laid as fills.
fn fixture() -> (Document, NodeId, NodeId) {
    let mut ids = IdSource::new(0xB9);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let (path, leaf) = (ids.mint(), ids.mint());
    let mut line = BezPath::new();
    line.move_to((0.0, 100.0));
    line.curve_to((130.0, 40.0), (270.0, 160.0), (400.0, 100.0));
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: path,
            parent: root,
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
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::CreateNode {
            id: leaf,
            parent: root,
            index: 1,
            kind: NodeKind::Ellipse {
                size: Size::new(40.0, 20.0),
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
    (doc, path, leaf)
}

fn link(path: NodeId, leaf: NodeId) -> Operation {
    let mode = Mode::Scatter(Scatter {
        size_varies: 0.0,
        scatter: 0.0,
        ..Scatter::DEFAULT
    });
    Operation::SetBrush {
        id: path,
        brush: Some(BrushLink::new(leaf, mode)),
    }
}

fn drawn(doc: &Document, res: &Resolved, ov: &RenderOverrides) -> Counter {
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut c = Counter::default();
    scene::build(doc, res, &vp, ov, doc.first_page(), &mut c);
    c
}

/// Linked, the path draws a copy of the leaf per place and no stroke; the leaf
/// itself still draws where it is.
/// flip: `paint_node_pass` keeping the strokes of a brushed layer → fails at
/// "the brush draws in place of the stroke".
#[test]
fn a_brushed_path_draws_the_brush_not_its_stroke() {
    let (mut doc, path, leaf) = fixture();
    let res = Resolved::rebuild(&doc);
    let before = drawn(&doc, &res, &RenderOverrides::default());
    assert_eq!(
        (before.green, before.strokes),
        (1, 1),
        "the leaf and the stroke"
    );
    doc.apply(&Transaction(vec![link(path, leaf)])).unwrap();
    let res = Resolved::rebuild(&doc);
    let copies = res.brush_ink(path).map(|i| i.places.len()).expect("ink");
    assert!(copies > 2, "{copies}");
    let after = drawn(&doc, &res, &RenderOverrides::default());
    assert_eq!(after.strokes, 0, "the brush draws in place of the stroke");
    assert_eq!(after.green, copies + 1, "a copy per place, and the leaf");
}

/// A preview writing the link draws what the commit will, from the preview's
/// own geometry.
/// flip: `from_transaction_following` without `rebrush` → fails at "the
/// preview draws the brush".
#[test]
fn a_previewed_link_draws_as_committed() {
    let (doc, path, leaf) = fixture();
    let res = Resolved::rebuild(&doc);
    let tx = Transaction(vec![link(path, leaf)]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let seen = drawn(&doc, &res, &ov);
    let mut committed = doc.clone();
    committed.apply(&tx).unwrap();
    let res2 = Resolved::rebuild(&committed);
    let want = drawn(&committed, &res2, &RenderOverrides::default());
    assert_eq!(seen.green, want.green, "the preview draws the brush");
    assert_eq!(seen.strokes, 0);
}

/// A preview of the brush's own fill redraws every copy it lays along the
/// path, not only the brush layer.
/// flip: `paint_brush` reading the brush's committed paint → fails at "every
/// copy in the previewed colour".
#[test]
fn a_previewed_brush_fill_redraws_its_copies() {
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![link(path, leaf)])).unwrap();
    let res = Resolved::rebuild(&doc);
    let copies = res.brush_ink(path).map(|i| i.places.len()).expect("ink");
    let tx = Transaction(vec![Operation::SetFills {
        id: leaf,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(RED).into(),
            visible: true,
        }]),
    }]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let seen = drawn(&doc, &res, &ov);
    assert_eq!(seen.green, 0, "no copy in the committed colour");
    assert_eq!(seen.red, copies + 1, "every copy in the previewed colour");
}

/// A brushed path only moved, or its brush only moved, draws its committed ink
/// rather than one bent again; a path turned has its ink bent again.
/// flip: `RenderOverrides::rebrush` bending every reached link again → fails at
/// "the committed ink, moved".
#[test]
fn a_moved_brushed_path_keeps_its_committed_ink() {
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![link(path, leaf)])).unwrap();
    let res = Resolved::rebuild(&doc);
    let committed = res.brush_ink(path).expect("ink").clone();
    let ink_of = |ov: &RenderOverrides| {
        ov.brush_of(path)
            .flatten()
            .and_then(|b| b.ink.clone())
            .expect("a previewed ink")
    };
    for (id, what) in [(path, "path"), (leaf, "brush")] {
        let tx = Transaction(vec![Operation::SetTransform {
            id,
            transform: Affine::translate((30.0, 20.0)) * doc.get(id).unwrap().transform(),
        }]);
        let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
        assert!(
            std::sync::Arc::ptr_eq(&ink_of(&ov), &committed),
            "the committed ink, moved: the {what}"
        );
    }
    let tx = Transaction(vec![Operation::SetTransform {
        id: path,
        transform: Affine::rotate(0.3),
    }]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    assert!(
        !std::sync::Arc::ptr_eq(&ink_of(&ov), &committed),
        "a turn bends it again"
    );
}

/// Outline mode traces the path, not the ink.
#[test]
fn outline_mode_traces_the_path_not_the_ink() {
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![link(path, leaf)])).unwrap();
    let res = Resolved::rebuild(&doc);
    let mut ov = RenderOverrides::default();
    ov.set_outline(Some(Color::BLACK));
    let c = drawn(&doc, &res, &ov);
    // Outline draws every outline as a hairline stroke: the path and the leaf.
    assert_eq!(c.strokes, 2, "the path and the leaf, no copies");
}

/// A brush that draws nothing (here, more copies than a scatter may make) still
/// takes the strokes' place, and a preview moving the path keeps it so.
/// flip: `RenderOverrides::rebrush` answering the layer's own strokes for a link
/// with no ink → fails at "the preview keeps the strokes hidden".
#[test]
fn a_brush_that_draws_nothing_keeps_the_strokes_hidden_in_a_preview() {
    let (mut doc, path, leaf) = fixture();
    let crowded = Mode::Scatter(Scatter {
        spacing: 0.0,
        ..Scatter::DEFAULT
    });
    doc.apply(&Transaction(vec![
        Operation::SetGeometry {
            id: leaf,
            geometry: mastik_core::GeometryPatch::Size(Size::new(4.0, 20.0)),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(leaf, crowded)),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    assert!(res.brush_ink(path).is_none(), "too many copies: no ink");
    assert_eq!(drawn(&doc, &res, &RenderOverrides::default()).strokes, 0);
    let tx = Transaction(vec![Operation::SetTransform {
        id: path,
        transform: Affine::translate((5.0, 0.0)),
    }]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    assert_eq!(
        drawn(&doc, &res, &ov).strokes,
        0,
        "the preview keeps the strokes hidden"
    );
}

/// A brushed layer inside a group whose committed ink lies outside the view
/// draws when a preview of its brush grows the ink into the view, as the
/// commit does: the group is not culled on its committed bounds.
/// flip: `RenderOverrides::patched` without the rebrushed layers → fails at
/// "the grown copies draw".
#[test]
fn a_group_is_not_culled_when_a_preview_grows_its_brush_ink() {
    let (mut doc, path, leaf) = fixture();
    let root = doc.first_page();
    let group = IdSource::new(0xBA).mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: group,
            parent: root,
            index: 0,
            kind: NodeKind::Group,
            transform: None,
            name: None,
        },
        Operation::Reparent {
            id: path,
            new_parent: group,
            index: 0,
        },
        link(path, leaf),
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view: Rect::new(-50.0, 190.0, 550.0, 790.0),
        pixel_size: (600, 600),
    };
    let ink = res.ink_bounds(group).expect("the group has ink");
    assert!(
        ink.y1 < vp.view.y0,
        "fixture: the group starts out of view: {ink:?}"
    );
    let count = |doc: &Document, res: &Resolved, ov: &RenderOverrides| {
        let mut c = Counter::default();
        scene::build(doc, res, &vp, ov, doc.first_page(), &mut c);
        c.green
    };
    let tx = Transaction(vec![Operation::SetGeometry {
        id: leaf,
        geometry: mastik_core::GeometryPatch::Size(Size::new(40.0, 300.0)),
    }]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let seen = count(&doc, &res, &ov);
    let mut committed = doc.clone();
    committed.apply(&tx).unwrap();
    let res2 = Resolved::rebuild(&committed);
    let want = count(&committed, &res2, &RenderOverrides::default());
    assert!(want > 1, "fixture: the committed copies reach the view");
    assert_eq!(seen, want, "the grown copies draw");
}

/// Counts the green fills drawn inside an effect layer carrying a `Filters` row.
#[derive(Default)]
struct Filtered {
    open: Vec<bool>,
    green: usize,
}

impl ScenePainter for Filtered {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _transform: Affine,
        _path: &BezPath,
        brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        _rule: ClipRule,
    ) {
        if matches!(brush, Brush::Solid(c) if *c == GREEN) && self.open.iter().any(|f| *f) {
            self.green += 1;
        }
    }
    fn stroke_path(&mut self, _transform: Affine, _path: &BezPath, _stroke: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _transform: Affine, _run: &TextRun<'_>) {}
    fn push_layer(&mut self, _t: Affine, _clip: Option<&BezPath>, _rule: ClipRule, _o: f32) {
        self.open.push(false);
    }
    fn push_mask_layer(&mut self) {
        self.open.push(false);
    }
    fn push_effect_layer(
        &mut self,
        _transform: Affine,
        _bounds: Rect,
        effects: &[mastik_core::Keyed<mastik_core::Effect>],
    ) {
        let filters = effects
            .iter()
            .any(|e| matches!(e.kind, mastik_core::EffectKind::Filters(_)));
        self.open.push(filters);
    }
    fn pop_layer(&mut self) {
        self.open.pop();
    }
}

/// A brushed layer's `Filters` row filters its brush's ink: it is not folded
/// into the layer's own strokes, which the ink draws in place of.
///
/// flip: `paint_node_pass` folding the filters whatever the brush draws →
/// fails at "every copy under the filter".
#[test]
fn a_brushed_layers_filters_filter_its_ink() {
    use mastik_core::{Effect, EffectKind, Filters, item::keyed_by_position};
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![
        link(path, leaf),
        Operation::SetEffects {
            id: path,
            effects: keyed_by_position([Effect::new(EffectKind::Filters(Filters {
                saturation: 0.0,
                ..Filters::default()
            }))]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let copies = res.brush_ink(path).map(|i| i.places.len()).expect("ink");
    assert!(copies > 2, "fixture: the brush draws {copies}");
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut f = Filtered::default();
    scene::build(
        &doc,
        &res,
        &vp,
        &RenderOverrides::default(),
        doc.first_page(),
        &mut f,
    );
    assert_eq!(f.green, copies, "every copy under the filter");
}

/// Records each effect layer's world box, and the world box of every green fill
/// drawn inside one with the innermost such layer's.
#[derive(Default)]
struct FxBoxes {
    open: Vec<Option<Rect>>,
    layers: Vec<Rect>,
    green: Vec<(Rect, Rect)>,
}

impl FxBoxes {
    /// The green fills that reach past their effect layer's box.
    fn cut(&self) -> Vec<(Rect, Rect)> {
        self.green
            .iter()
            .copied()
            .filter(|(b, l)| {
                b.x0 < l.x0 - 0.5 || b.y0 < l.y0 - 0.5 || b.x1 > l.x1 + 0.5 || b.y1 > l.y1 + 0.5
            })
            .collect()
    }
}

impl ScenePainter for FxBoxes {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        transform: Affine,
        path: &BezPath,
        brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        _rule: ClipRule,
    ) {
        use mastik_core::kurbo::Shape;
        if matches!(brush, Brush::Solid(c) if *c == GREEN)
            && let Some(layer) = self.open.iter().rev().find_map(|l| *l)
        {
            let ink = transform.transform_rect_bbox(path.bounding_box());
            self.green.push((ink, layer));
        }
    }
    fn stroke_path(&mut self, _transform: Affine, _path: &BezPath, _stroke: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _transform: Affine, _run: &TextRun<'_>) {}
    fn push_layer(&mut self, _t: Affine, _clip: Option<&BezPath>, _rule: ClipRule, _o: f32) {
        self.open.push(None);
    }
    fn push_mask_layer(&mut self) {
        self.open.push(None);
    }
    fn push_effect_layer(
        &mut self,
        transform: Affine,
        bounds: Rect,
        _effects: &[mastik_core::Keyed<mastik_core::Effect>],
    ) {
        let world = transform.transform_rect_bbox(bounds);
        self.layers.push(world);
        self.open.push(Some(world));
    }
    fn pop_layer(&mut self) {
        self.open.pop();
    }
}

/// A brushed layer's effect buffer holds its brush's ink, which reaches past
/// the path's own box, so no leaf is cut at the buffer's edge; an Alt-drag
/// copy's buffer too.
/// flip: `effect_bounds` without its brush union → fails at "every leaf inside";
/// `ghost_ink`'s `own` without the brush → fails at "every leaf of the copy inside too".
#[test]
fn a_brushed_layers_effect_buffer_holds_its_ink() {
    use mastik_core::{Effect, EffectKind, Filters, item::keyed_by_position};
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![
        link(path, leaf),
        Operation::SetEffects {
            id: path,
            effects: keyed_by_position([Effect::new(EffectKind::Filters(Filters {
                saturation: 0.0,
                ..Filters::default()
            }))]),
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut f = FxBoxes::default();
    scene::build(
        &doc,
        &res,
        &vp,
        &RenderOverrides::default(),
        doc.first_page(),
        &mut f,
    );
    assert_eq!(f.layers.len(), 1, "one effect layer: {:?}", f.layers);
    assert!(!f.green.is_empty(), "fixture: the leaves draw in the layer");
    assert_eq!(f.cut(), [], "every leaf inside");

    // An Alt-drag copy of the layer, whose ghost is measured by `ghost_ink`.
    let mut ids = IdSource::new(0x305);
    let template = doc.capture_subtree(path).expect("capture");
    let (nodes, copy) = mastik_core::document::remap_subtree(&template, &mut ids).expect("remap");
    let root = doc.first_page();
    let index = doc.get(root).unwrap().children().len();
    let tx = Transaction(vec![
        Operation::InsertSubtree {
            nodes,
            parent: root,
            index,
        },
        Operation::SetTransform {
            id: copy,
            transform: Affine::translate((0.0, 200.0)),
        },
    ]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let mut f = FxBoxes::default();
    scene::build(&doc, &res, &vp, &ov, root, &mut f);
    assert_eq!(f.layers.len(), 2, "the layer and its copy: {:?}", f.layers);
    assert_eq!(f.cut(), [], "every leaf of the copy inside too");
}

/// Counts the isolation groups the walk opens (`push_blend_layer(Normal)`).
#[derive(Default)]
struct Isolations(usize);

impl ScenePainter for Isolations {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _: Affine,
        _: &BezPath,
        _: &Brush,
        _: Option<mastik_core::Framing>,
        _: ClipRule,
    ) {
    }
    fn stroke_path(&mut self, _: Affine, _: &BezPath, _: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _: Affine, _: &TextRun<'_>) {}
    fn push_layer(&mut self, _: Affine, _: Option<&BezPath>, _: ClipRule, _: f32) {}
    fn push_mask_layer(&mut self) {}
    fn push_blend_layer(&mut self, mode: mastik_core::BlendMode) {
        if mode == mastik_core::BlendMode::Normal {
            self.0 += 1;
        }
    }
    fn pop_layer(&mut self) {}
}

/// A top-level frame holding a layer brushed with a blending brush is isolated,
/// as one holding a blending layer is, so it looks the same on the canvas as
/// exported alone: the page and the frame each open one isolation group, and
/// so does an Alt-drag copy of the frame.
/// flip: `holds_blend` without its brushed term → fails at "the frame too";
/// `ghost_blends` without its brush term → fails at "the frame and its copy".
#[test]
fn a_frame_holding_a_blending_brush_is_isolated() {
    let (mut doc, path, leaf) = fixture();
    let frame = IdSource::new(0x509).mint();
    let root = doc.first_page();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(500.0, 200.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::Reparent {
            id: path,
            new_parent: frame,
            index: 0,
        },
        link(path, leaf),
        Operation::SetBlend {
            id: leaf,
            blend: mastik_core::BlendMode::Multiply,
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    assert!(
        res.brush_ink(path).is_some(),
        "the fixture: the path is brushed"
    );
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut f = Isolations::default();
    scene::build(&doc, &res, &vp, &RenderOverrides::default(), root, &mut f);
    assert_eq!(f.0, 2, "the page, and the frame too");

    // An Alt-drag copy of the frame is isolated as the committed copy will be.
    let mut ids = IdSource::new(0x50B);
    let template = doc.capture_subtree(frame).expect("capture");
    let (nodes, copy) = mastik_core::document::remap_subtree(&template, &mut ids).expect("remap");
    let tx = Transaction(vec![
        Operation::InsertSubtree {
            nodes,
            parent: root,
            index: 1,
        },
        Operation::SetTransform {
            id: copy,
            transform: Affine::translate((0.0, 250.0)),
        },
    ]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let mut f = Isolations::default();
    scene::build(&doc, &res, &vp, &ov, root, &mut f);
    assert_eq!(f.0, 3, "the page, the frame and its copy");
}

/// A blending brush link the preview writes isolates the frame before it is
/// committed, as the commit will.
/// flip: `holds_blend` without the preview's brushes → fails at "the frame too".
#[test]
fn a_frame_previewing_a_blending_brush_is_isolated() {
    let (mut doc, path, leaf) = fixture();
    let frame = IdSource::new(0x50A).mint();
    let root = doc.first_page();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(500.0, 200.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::Reparent {
            id: path,
            new_parent: frame,
            index: 0,
        },
        Operation::SetBlend {
            id: leaf,
            blend: mastik_core::BlendMode::Multiply,
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let tx = Transaction(vec![link(path, leaf)]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    assert!(
        ov.brush_of(path).is_some_and(|b| b.is_some()),
        "the fixture: the preview brushes the path"
    );
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut f = Isolations::default();
    scene::build(&doc, &res, &vp, &ov, root, &mut f);
    assert_eq!(f.0, 2, "the page, and the frame too");
}

/// A ghost carries its layer's live brush: an Alt-drag copy of a brushed path
/// draws the brush's copies and no stroke while it is carried, as the commit
/// draws it, and a ghost of the layer as drawn (onion skin, prototype placing)
/// holds the committed ink.
/// flip: `build_ghost` leaving `brush` `None` → fails at "the carried copy";
/// `ghost_posed` leaving it `None` → fails at "as drawn".
#[test]
fn a_ghost_draws_its_live_brush() {
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![link(path, leaf)])).unwrap();
    let res = Resolved::rebuild(&doc);
    let mut ids = IdSource::new(0x303);
    let template = doc.capture_subtree(path).expect("capture");
    let (nodes, copy) = mastik_core::document::remap_subtree(&template, &mut ids).expect("remap");
    let root = doc.first_page();
    let index = doc.get(root).unwrap().children().len();
    let tx = Transaction(vec![
        Operation::InsertSubtree {
            nodes,
            parent: root,
            index,
        },
        Operation::SetTransform {
            id: copy,
            transform: Affine::translate((0.0, 100.0)),
        },
    ]);
    let ov = RenderOverrides::from_transaction(&doc, &res, &tx).expect("previewable");
    let previewed = drawn(&doc, &res, &ov);
    let mut committed_doc = doc.clone();
    committed_doc.apply(&tx).unwrap();
    let committed_res = Resolved::rebuild(&committed_doc);
    let committed = drawn(&committed_doc, &committed_res, &RenderOverrides::default());
    assert_eq!(
        (previewed.green, previewed.strokes),
        (committed.green, committed.strokes),
        "the carried copy"
    );

    let ghost = mastik_render::ghost_as_drawn(&doc, &res, path, 0x304).expect("a ghost");
    let (of, ink) = ghost.brush.expect("as drawn");
    assert_eq!(of, leaf);
    assert_eq!(ink.as_deref(), res.brush_ink(path).map(|i| &**i));
}

/// A layer open while a fill is laid: its opacity, or its blend mode.
#[derive(Clone, Debug, PartialEq)]
enum Open {
    Opacity(f32),
    Blend(mastik_core::BlendMode),
}

/// Records each green fill's rule and the layers open over it.
#[derive(Default)]
struct Looks {
    open: Vec<Open>,
    green: Vec<(ClipRule, Vec<Open>)>,
}

impl ScenePainter for Looks {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _transform: Affine,
        _path: &BezPath,
        brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        rule: ClipRule,
    ) {
        if matches!(brush, Brush::Solid(c) if *c == GREEN) {
            self.green.push((rule, self.open.clone()));
        }
    }
    fn stroke_path(&mut self, _transform: Affine, _path: &BezPath, _stroke: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _transform: Affine, _run: &TextRun<'_>) {}
    fn push_layer(&mut self, _t: Affine, _clip: Option<&BezPath>, _rule: ClipRule, o: f32) {
        self.open.push(Open::Opacity(o));
    }
    fn push_blend_layer(&mut self, mode: mastik_core::BlendMode) {
        self.open.push(Open::Blend(mode));
    }
    fn push_mask_layer(&mut self) {
        self.open.push(Open::Opacity(1.0));
    }
    fn pop_layer(&mut self) {
        self.open.pop();
    }
}

/// Every live copy draws with the brush's fill rule, opacity and blend, as the
/// bake writes them onto each baked path.
/// flip: `paint_brush`'s ghost taking the default fill rule → fails at "the
/// fill rule".
#[test]
fn a_live_copy_draws_with_the_brushs_fill_rule_opacity_and_blend() {
    use mastik_core::{BlendMode, FillRule};
    let (mut doc, path, leaf) = fixture();
    doc.apply(&Transaction(vec![
        link(path, leaf),
        Operation::SetFillRule {
            id: leaf,
            rule: FillRule::EvenOdd,
        },
        Operation::SetOpacity {
            id: leaf,
            opacity: 0.5,
        },
        Operation::SetBlend {
            id: leaf,
            blend: BlendMode::Multiply,
        },
    ]))
    .unwrap();
    let res = Resolved::rebuild(&doc);
    let copies = res.brush_ink(path).map(|i| i.places.len()).expect("ink");
    let vp = Viewport {
        view: Rect::new(-50.0, -50.0, 550.0, 550.0),
        pixel_size: (600, 600),
    };
    let mut looks = Looks::default();
    let ov = RenderOverrides::default();
    scene::build(&doc, &res, &vp, &ov, doc.first_page(), &mut looks);
    assert_eq!(
        looks.green.len(),
        copies + 1,
        "a copy per place, and the leaf"
    );
    for (rule, open) in &looks.green {
        assert_eq!(*rule, ClipRule::EvenOdd, "the fill rule");
        assert!(open.contains(&Open::Opacity(0.5)), "the opacity: {open:?}");
        assert!(
            open.contains(&Open::Blend(BlendMode::Multiply)),
            "the blend: {open:?}"
        );
    }
}
