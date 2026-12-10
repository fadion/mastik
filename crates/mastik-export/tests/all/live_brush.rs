//! A live brush in the writers that cannot draw one live: SVG (and PDF, which
//! follows it) write the bake in the layer's place.

use mastik_core::apply_brush::{Art, Mode};
use mastik_core::kurbo::{Affine, BezPath, Size};
use mastik_core::live_brush::BrushLink;
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeKind, Operation, Resolved, Stroke, Transaction,
    item::keyed_by_position,
};

/// A red-stroked path, "Vine", brushed with a green leaf.
fn vine() -> (Document, mastik_core::NodeId) {
    let mut ids = IdSource::new(0xBA);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let (path, leaf) = (ids.mint(), ids.mint());
    let mut line = BezPath::new();
    line.move_to((0.0, 100.0));
    line.line_to((400.0, 100.0));
    let stroke = Stroke {
        brush: Brush::Solid(Color::from_rgb8(0xd0, 0x20, 0x20)).into(),
        ..Stroke::default()
    };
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
            name: Some("Vine".into()),
        },
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([stroke]),
        },
        Operation::CreateNode {
            id: leaf,
            parent: root,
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
                brush: Brush::Solid(Color::from_rgb8(0x40, 0xa0, 0x60)).into(),
                visible: true,
            }]),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(leaf, Mode::Art(Art::DEFAULT))),
        },
    ]))
    .expect("build the fixture");
    (doc, path)
}

/// The SVG of the brushed path alone carries the brush's green, drawn along it,
/// and not the path's own stroke; the document is left as it was.
/// flip: `svg_framed` without `live_brush::baked_view` → fails at "the brush's
/// paint is written".
#[test]
fn the_svg_of_a_brushed_path_writes_its_bake() {
    let (doc, path) = vine();
    let res = Resolved::rebuild(&doc);
    let svg = mastik_export::svg::svg_of(&doc, &res, &[path]).to_lowercase();
    assert!(
        svg.contains("40a060"),
        "the brush's paint is written:\n{svg}"
    );
    assert!(!svg.contains("d02020"), "the path's stroke is not:\n{svg}");
    assert!(
        doc.get(path).and_then(|n| n.brush()).is_some(),
        "the link stays"
    );
}

/// The path's opacity, blend and shadow.
fn its_look(path: mastik_core::NodeId) -> Vec<Operation> {
    use mastik_core::{BlendMode, Effect, EffectKind, Shadow};
    vec![
        Operation::SetOpacity {
            id: path,
            opacity: 0.4,
        },
        Operation::SetBlend {
            id: path,
            blend: BlendMode::Multiply,
        },
        Operation::SetEffects {
            id: path,
            effects: keyed_by_position([Effect::new(EffectKind::DropShadow(Shadow::default()))]),
        },
    ]
}

/// The bake of an unfilled brushed path carries the path's opacity, blend and
/// shadow on its group, which the canvas applies over the ink.
///
/// flip: `live_brush::bake` not carrying the path's look onto the group →
/// fails at "the group's opacity".
#[test]
fn the_svg_of_a_brushed_path_keeps_its_opacity_and_effects() {
    let (mut doc, path) = vine();
    doc.apply(&Transaction(its_look(path))).expect("its look");
    let res = Resolved::rebuild(&doc);
    let svg = mastik_export::svg::svg_of(&doc, &res, &[path]);
    assert!(
        svg.contains(r#"opacity="0.4""#),
        "the group's opacity:\n{svg}"
    );
    assert!(svg.contains("multiply"), "its blend:\n{svg}");
    assert!(svg.contains("<filter"), "its shadow:\n{svg}");
}

/// A filled path's bake moves its opacity, blend and effects onto the group
/// and leaves the kept path plain, so they apply once, over fill and ink.
///
/// flip: `live_brush::bake` not resetting the kept path → fails at "the kept
/// path is plain".
#[test]
fn a_filled_paths_bake_moves_its_look_onto_the_group() {
    use mastik_core::BlendMode;
    let (mut doc, path) = vine();
    let fill = Operation::SetFills {
        id: path,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(Color::from_rgb8(0x20, 0x20, 0xd0)).into(),
            visible: true,
        }]),
    };
    let mut look = its_look(path);
    look.push(fill);
    doc.apply(&Transaction(look)).expect("its look and fill");
    let res = Resolved::rebuild(&doc);
    let mut ids = IdSource::new(0xBB);
    let (ops, group) = mastik_core::live_brush::bake(&doc, &res, &mut ids, path).expect("a bake");
    let group = group.expect("a group");
    doc.apply(&Transaction(ops)).expect("the bake applies");
    let (g, p) = (
        doc.get(group).unwrap(),
        doc.get(path).expect("the path kept"),
    );
    assert_eq!(
        (g.opacity(), g.blend(), g.effects().len()),
        (0.4, BlendMode::Multiply, 1),
        "the group's look"
    );
    assert_eq!(
        (p.opacity(), p.blend(), p.effects().len()),
        (1.0, BlendMode::Normal, 0),
        "the kept path is plain"
    );
}
