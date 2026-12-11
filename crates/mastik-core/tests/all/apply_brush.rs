//! *Apply brush* (`apply_brush.rs`): a shape bent or repeated along a path, baked.
//!
//! The fixture's path and brush sit in a frame translated by (50, 30), so the
//! world space the brush is bent in is never the parent's.

use mastik_core::apply_brush::{self, ApplyBrush, Art, Mode, Refusal, Scatter};
use mastik_core::kurbo::{Affine, BezPath, Size};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
};

const GREEN: Color = Color::from_rgb8(0x40, 0xa0, 0x60);

struct Fixture {
    doc: Document,
    ids: IdSource,
    frame: NodeId,
    path: NodeId,
    leaf: NodeId,
}

impl Fixture {
    /// A path from (0, 100) to (400, 100) in the frame, under a green 80 × 20
    /// ellipse named *Leaf*, and a rectangle over both.
    fn new() -> Self {
        let mut ids = IdSource::new(0xB7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, path, leaf, top) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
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
            Operation::CreateNode {
                id: leaf,
                parent: frame,
                index: 1,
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
            Operation::CreateNode {
                id: top,
                parent: frame,
                index: 2,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("build the fixture");
        Fixture {
            doc,
            ids,
            frame,
            path,
            leaf,
        }
    }

    fn apply(&mut self, mode: Mode, keep_path: bool) -> Result<NodeId, Refusal> {
        let res = Resolved::rebuild(&self.doc);
        let how = ApplyBrush {
            path: self.path,
            brush: self.leaf,
            mode,
            keep_path,
        };
        let (tx, group) = apply_brush::apply(&self.doc, &res, &mut self.ids, &how)?;
        self.doc.apply(&tx).expect("the edit applies");
        Ok(group)
    }
}

/// Of two layers the lower is the path and the upper the brush, unless only the
/// upper can be run along; more than two, or neither, are refused.
#[test]
fn the_pair_is_lower_path_upper_brush() {
    let mut f = Fixture::new();
    assert_eq!(
        apply_brush::pair(&f.doc, &[f.leaf, f.path]),
        Ok((f.path, f.leaf))
    );
    let top = f.doc.get(f.frame).unwrap().children()[2];
    assert_eq!(
        apply_brush::pair(&f.doc, &[f.path, f.leaf, top]),
        Err(Refusal::Count)
    );
    // Text under a path: the path is the only one to run along, so it is the path.
    let text = f.ids.mint();
    f.doc
        .apply(&Transaction(vec![Operation::CreateNode {
            id: text,
            parent: f.frame,
            index: 0,
            kind: NodeKind::Text {
                content: "Hi".into(),
                style: Default::default(),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("add a text");
    assert_eq!(
        apply_brush::pair(&f.doc, &[text, f.path]),
        Ok((f.path, text))
    );
    let res = Resolved::rebuild(&f.doc);
    assert_eq!(
        apply_brush::selection_refusal(&f.doc, &res, &[text, f.path]),
        Some(Refusal::Text)
    );
    assert_eq!(
        apply_brush::refusal(&f.doc, &res, f.path, f.path),
        Some(Refusal::Same)
    );
    assert_eq!(
        Refusal::Count.says(),
        "Select a path, and the shape to run along it"
    );
}

/// A bake refuses a brush that is an operand of the boolean path: the bake
/// deletes the path, and the brush with it.
/// flip: `pair_refusal` asking only `path == brush` → fails at the `assert_eq`.
#[test]
fn a_bake_refuses_a_brush_inside_its_path() {
    let mut f = Fixture::new();
    let top = f.doc.get(f.frame).unwrap().children()[2];
    let res = Resolved::rebuild(&f.doc);
    let (tx, b) = mastik_core::build::boolean(
        &f.doc,
        &res,
        &mut f.ids,
        &[f.leaf, top],
        mastik_core::BoolOp::Union,
        None,
    )
    .expect("a boolean");
    f.doc.apply(&tx).expect("it applies");
    let res = Resolved::rebuild(&f.doc);
    assert_eq!(
        apply_brush::refusal(&f.doc, &res, b, f.leaf),
        Some(Refusal::Same)
    );
}

/// An art brush lands as a group named for the brush in the path's slot, one
/// path inside wearing the brush's fill and spanning the path in world space; the
/// path goes and the brush stays.
/// flip: `apply` writing the bent path in world rather than parent space → fails
/// at "spans the path".
#[test]
fn art_lands_a_group_in_the_paths_place() {
    let mut f = Fixture::new();
    let group = f.apply(Mode::Art(Art::DEFAULT), false).unwrap();
    let kids = f.doc.get(f.frame).unwrap().children().to_vec();
    assert_eq!(kids[0], group, "in the path's slot");
    assert!(f.doc.get(f.path).is_none(), "the path goes");
    assert!(kids.contains(&f.leaf), "the brush stays");
    let g = f.doc.get(group).unwrap();
    assert_eq!(g.name(), "Brushed · Leaf");
    let [made] = g.children() else {
        panic!("one bent path: {:?}", g.children());
    };
    let made = f.doc.get(*made).unwrap();
    assert_eq!(made.name(), "Leaf");
    assert_eq!(
        made.paint().fills[0].brush.literal(),
        Some(&Brush::Solid(GREEN))
    );
    let res = Resolved::rebuild(&f.doc);
    let b = res.world_bounds(made.id()).unwrap();
    assert!(
        (b.x0 - 50.0).abs() < 0.1 && (b.x1 - 450.0).abs() < 0.1,
        "spans the path: {b:?}"
    );
    assert!((b.center().y - 130.0).abs() < 0.1 && (b.height() - 20.0).abs() < 0.1);
}

/// With *Keep the path* the path sits at the group's bottom, hidden and named
/// *Path*, where it was drawn.
/// flip: `apply` leaving the kept path visible → fails at "hidden".
#[test]
fn a_kept_path_sits_hidden_in_the_group() {
    let mut f = Fixture::new();
    let group = f.apply(Mode::Art(Art::DEFAULT), true).unwrap();
    let kids = f.doc.get(group).unwrap().children();
    assert_eq!(kids.len(), 2);
    assert_eq!(kids[0], f.path);
    let path = f.doc.get(f.path).unwrap();
    assert!(!path.visible(), "hidden");
    assert_eq!(path.name(), "Path");
    let res = Resolved::rebuild(&f.doc);
    assert_eq!(
        res.world_transform(f.path),
        Some(Affine::translate((50.0, 30.0)))
    );
}

/// A scatter makes one path per copy, spaced along the path.
#[test]
fn scatter_makes_a_path_per_copy() {
    let mut f = Fixture::new();
    let sc = Scatter {
        spacing: 1.25,
        ..Scatter::DEFAULT
    };
    let group = f.apply(Mode::Scatter(sc), false).unwrap();
    // 400 along at 100 a step: five copies.
    assert_eq!(f.doc.get(group).unwrap().children().len(), 5);
}

/// A locked path is refused, the brush untouched.
#[test]
fn a_locked_path_is_refused() {
    let mut f = Fixture::new();
    f.doc
        .apply(&Transaction(vec![Operation::SetLocked {
            id: f.path,
            locked: true,
        }]))
        .unwrap();
    assert_eq!(
        f.apply(Mode::Art(Art::DEFAULT), false),
        Err(Refusal::Locked)
    );
}

/// A bake owes its group what a live link does not: a mask or a path in an auto
/// layout is refused a bake and takes a link, and a path inside a boolean takes
/// neither.
/// flip: either `bake &&` guard in `path_refusal` dropped → fails at that row's
/// live link; inverted → fails at "the fixture takes both".
#[test]
fn a_mask_and_a_layout_refuse_a_bake_but_not_a_live_link() {
    let refusals = |f: &Fixture| {
        let res = Resolved::rebuild(&f.doc);
        (
            apply_brush::refusal(&f.doc, &res, f.path, f.leaf),
            mastik_core::live_brush::refusal(&f.doc, &res, f.path, f.leaf),
        )
    };
    let f = Fixture::new();
    assert_eq!(refusals(&f), (None, None), "the fixture takes both");

    let mut f = Fixture::new();
    f.doc
        .apply(&Transaction(vec![Operation::SetMask {
            id: f.path,
            mask: true,
        }]))
        .unwrap();
    assert_eq!(refusals(&f), (Some(Refusal::Mask), None), "a mask");

    let mut f = Fixture::new();
    let flex = Some(mastik_core::container::Display::Flex(Default::default()));
    f.doc
        .apply(&Transaction(vec![Operation::SetDisplay {
            id: f.frame,
            display: flex,
        }]))
        .unwrap();
    assert_eq!(refusals(&f), (Some(Refusal::Layout), None), "a layout");

    let mut f = Fixture::new();
    let boolean = f.ids.mint();
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: boolean,
                parent: f.frame,
                index: 0,
                kind: NodeKind::Boolean {
                    op: mastik_core::node::BoolOp::Union,
                },
                transform: None,
                name: None,
            },
            Operation::Reparent {
                id: f.path,
                new_parent: boolean,
                index: 0,
            },
        ]))
        .unwrap();
    let inside = Some(Refusal::Inside);
    assert_eq!(refusals(&f), (inside, inside), "in a boolean");
}

/// A spike whose anchor's only handle leaves it has length: as a brush it is not
/// flat, and as a path it has a length to run along.
/// flip: `runs` keeping a segment only when `p3` or `p1` leaves `p0` → fails at
/// "as a brush".
#[test]
fn a_spike_with_one_handle_out_has_length() {
    let mut f = Fixture::new();
    let mut spike = BezPath::new();
    spike.move_to((0.0, 0.0));
    spike.curve_to((0.0, 0.0), (100.0, 100.0), (0.0, 0.0));
    spike.close_path();
    let kind = |path: BezPath| NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: Default::default(),
    };
    let (brush, track) = (f.ids.mint(), f.ids.mint());
    f.doc
        .apply(&Transaction(vec![
            Operation::CreateNode {
                id: brush,
                parent: f.frame,
                index: 0,
                kind: kind(spike.clone()),
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: track,
                parent: f.frame,
                index: 0,
                kind: kind(spike),
                transform: None,
                name: None,
            },
        ]))
        .unwrap();
    let res = Resolved::rebuild(&f.doc);
    assert_eq!(
        apply_brush::refusal(&f.doc, &res, f.path, brush),
        None,
        "as a brush"
    );
    assert_eq!(
        apply_brush::path_refusal(&f.doc, &res, track, true),
        None,
        "as a path"
    );
}

/// The fixture with its frame scaled by 2, *Leaf* by 3, and *Leaf* given a
/// 2-wide stroke and `gradient` as its fill.
fn scaled(gradient: &mastik_core::peniko::Gradient) -> Fixture {
    let mut f = Fixture::new();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTransform {
                id: f.frame,
                transform: Affine::translate((50.0, 30.0)) * Affine::scale(2.0),
            },
            Operation::SetTransform {
                id: f.leaf,
                transform: Affine::translate((100.0, 250.0)) * Affine::scale(3.0),
            },
            Operation::SetFills {
                id: f.leaf,
                fills: keyed_by_position([Fill {
                    brush: Brush::Gradient(gradient.clone().into()).into(),
                    visible: true,
                }]),
            },
            Operation::SetStrokes {
                id: f.leaf,
                strokes: keyed_by_position([mastik_core::Stroke {
                    width: 2.0,
                    ..mastik_core::Stroke::default()
                }]),
            },
        ]))
        .unwrap();
    f
}

/// An art bake carries the brush's stroke width through the frame's scale (2)
/// and the brush's own (3), and lays its gradient over the bend's box; the live
/// ink carries both by the same factor and map.
/// flip: `build`'s carry without `unit` → fails at "art's width"; `ink`'s
/// `widths` as 1 → fails at "the live ink's width"; `build` without `box_onto` →
/// fails at "the live ink carries the gradient as the bake does".
#[test]
fn a_bake_and_live_ink_carry_the_brushs_stroke_and_gradient() {
    use mastik_core::kurbo::{Point, Shape};
    use mastik_core::peniko::{Gradient, GradientKind};
    let own_gradient = Gradient::new_linear((0.0, 10.0), (80.0, 10.0));
    let mut f = scaled(&own_gradient);
    let res = Resolved::rebuild(&f.doc);
    let art = Mode::Art(Art::DEFAULT);
    let ink = apply_brush::ink(
        res.world_transform(f.path).unwrap(),
        &res.local_path(&f.doc, f.path).unwrap(),
        res.world_transform(f.leaf).unwrap(),
        &res.local_path(&f.doc, f.leaf).unwrap(),
        art,
    )
    .unwrap();
    // 3 × 2 for the brush's world, ÷ 2 into the path's space.
    assert!((ink.widths - 3.0).abs() < 1e-9, "the live ink's width");

    let group = f.apply(art, false).unwrap();
    let made = f.doc.get(group).unwrap().children()[0];
    let node = f.doc.get(made).unwrap();
    let width = node.paint().strokes[0].width;
    assert!((width - 6.0).abs() < 1e-9, "art's width: {width}");
    let Some(Brush::Gradient(g)) = node.paint().fills[0].brush.literal() else {
        panic!("a gradient");
    };
    let (GradientKind::Linear(line), GradientKind::Linear(own)) =
        (g.gradient.kind, own_gradient.kind)
    else {
        panic!("linear");
    };
    let (start, end) = (g.transform * line.start, g.transform * line.end);
    for (baked, own) in [(start, own.start), (end, own.end)] {
        assert!(
            baked.distance(ink.gradients * own) < 1e-6,
            "the live ink carries the gradient as the bake does"
        );
    }
    let bend = Resolved::rebuild(&f.doc)
        .local_path(&f.doc, made)
        .unwrap()
        .bounding_box();
    assert!(
        start.distance(Point::new(bend.x0, bend.center().y)) < 0.5
            && end.distance(Point::new(bend.x1, bend.center().y)) < 0.5,
        "the gradient spans the bend: {start:?} → {end:?} over {bend:?}"
    );
}

/// A baked path draws with the brush's fill rule, opacity and blend.
/// flip: `look_ops` without its `SetFillRule` → fails at "the fill rule".
#[test]
fn a_bake_carries_the_brushs_fill_rule_opacity_and_blend() {
    use mastik_core::{BlendMode, FillRule};
    let mut f = Fixture::new();
    f.doc
        .apply(&Transaction(vec![
            Operation::SetFillRule {
                id: f.leaf,
                rule: FillRule::EvenOdd,
            },
            Operation::SetOpacity {
                id: f.leaf,
                opacity: 0.5,
            },
            Operation::SetBlend {
                id: f.leaf,
                blend: BlendMode::Multiply,
            },
        ]))
        .unwrap();
    let group = f.apply(Mode::Art(Art::DEFAULT), false).unwrap();
    let made = f.doc.get(group).unwrap().children()[0];
    let node = f.doc.get(made).unwrap();
    assert_eq!(node.fill_rule(), FillRule::EvenOdd, "the fill rule");
    assert_eq!(node.opacity(), 0.5, "the opacity");
    assert_eq!(node.blend(), BlendMode::Multiply, "the blend");
}

/// A scatter copy's stroke is carried by the frame's and the brush's scales and
/// the scatter's size.
/// flip: `build`'s carry without `unit` → fails at the assert.
#[test]
fn a_scatter_copy_carries_the_brushs_stroke_by_its_size() {
    let mut f = scaled(&mastik_core::peniko::Gradient::new_linear(
        (0.0, 0.0),
        (1.0, 0.0),
    ));
    let sc = Scatter {
        size: 0.5,
        size_varies: 0.0,
        ..Scatter::DEFAULT
    };
    let group = f.apply(Mode::Scatter(sc), false).unwrap();
    let made = f.doc.get(group).unwrap().children()[0];
    // 2 wide × (3 × 2 × 0.5) for the copy's world, ÷ 2 into the frame's space.
    let width = f.doc.get(made).unwrap().paint().strokes[0].width;
    assert!((width - 3.0).abs() < 1e-9, "{width}");
}

/// A scatter copy's shadow is carried as the live ink draws it: its offset
/// turned and scaled by the copy's map, its blur scaled by the copy's size, on
/// a turned path under a scaled frame and brush.
///
/// flip: `look_ops` copying the brush's effects as they are → fails at "the
/// offset turns with the copy".
#[test]
fn a_scatter_copy_carries_the_brushs_shadow_as_the_live_ink_draws_it() {
    use mastik_core::kurbo::Vec2;
    use mastik_core::{Effect, EffectKind, Shadow};
    let mut f = scaled(&mastik_core::peniko::Gradient::new_linear(
        (0.0, 0.0),
        (1.0, 0.0),
    ));
    let turned = Affine::translate((300.0, 0.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTransform {
                id: f.path,
                transform: turned,
            },
            Operation::SetEffects {
                id: f.leaf,
                effects: keyed_by_position([Effect::new(EffectKind::DropShadow(Shadow {
                    offset: Vec2::new(0.0, 4.0),
                    blur: 4.0,
                    ..Shadow::default()
                }))]),
            },
        ]))
        .unwrap();
    let sc = Mode::Scatter(Scatter {
        size: 0.5,
        size_varies: 0.0,
        scatter: 0.0,
        ..Scatter::DEFAULT
    });
    let res = Resolved::rebuild(&f.doc);
    let ink = apply_brush::ink(
        res.world_transform(f.path).unwrap(),
        &res.local_path(&f.doc, f.path).unwrap(),
        res.world_transform(f.leaf).unwrap(),
        &res.local_path(&f.doc, f.leaf).unwrap(),
        sc,
    )
    .unwrap();
    // The live copy draws under the path's own transform, in the frame.
    let live = turned * ink.places[0];
    let group = f.apply(sc, false).unwrap();
    let made = f.doc.get(group).unwrap().children()[0];
    let effects = f.doc.get(made).unwrap().effects();
    let EffectKind::DropShadow(baked) = &effects[0].kind else {
        panic!("a drop shadow");
    };
    let [a, b, c, d, _, _] = live.as_coeffs();
    let want = Vec2::new(c * 4.0, d * 4.0);
    assert!(
        (baked.offset - want).hypot() < 1e-6,
        "the offset turns with the copy: {:?} against {want:?}",
        baked.offset
    );
    let k = (a * d - b * c).abs().sqrt();
    assert!(
        (baked.blur - 4.0 * k).abs() < 1e-6,
        "the blur scales with it: {} against {}",
        baked.blur,
        4.0 * k
    );
}
