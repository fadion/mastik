//! The SVG writer and the scene walk agree about what gets drawn (§15 D781).
//!
//! `svg::emit_node` re-decides things `scene::build` also decides (visibility,
//! opacity, clip, mask, effects, fill rule, paint order, stroke-alignment clip,
//! image placeholder and framing) without going through `ScenePainter`, so the
//! agreement is held by convention.
//!
//! This holds four of those decisions: which nodes get ink at all (visibility),
//! which layers are blended, which siblings a mask run covers, and where a
//! missing picture's placeholder ground is put down. Every node in the ink
//! fixture gets a unique solid fill, and the colours each walk emits are compared
//! as a set of node identities. Strokes, text, frame clips, effects and framing
//! are recorded by neither walk here and are not compared. The rest legitimately differ (SVG has no viewport cull,
//! geometry is a `BezPath` versus a `d` attribute, element order is not call
//! order), and an unscoped comparison would be turned off the first time it cried
//! wolf.
//!
//! flip: adding `|| node.opacity() == 0.0` to `emit_node`'s visibility guard →
//! fails all three tests, the first at the set comparison (*only in the scene*).

use mastik_core::kurbo::{Affine, BezPath, Rect, Size};
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Resolved, Transaction,
    item::keyed_by_position,
};
use mastik_render::scene::{ClipRule, ScenePainter, StrokePaint, TextRun};
use mastik_render::{RenderOverrides, Viewport};
use std::collections::BTreeSet;

/// Records the identity of every fill the walk asks for, by its colour. Everything
/// but `fill_path` is a no-op, so nothing implies layers, strokes or text are checked.
/// With `missing`, no picture is at hand, so a picture fill draws its placeholder.
#[derive(Default)]
struct InkSet {
    seen: BTreeSet<u32>,
    missing: bool,
}

/// A colour as a comparable key. `Color` is four `f32`s and its components round
/// -trip through `u8` exactly for the values this fixture uses.
fn key(c: Color) -> u32 {
    let [r, g, b, _] = c.to_rgba8().to_u8_array();
    u32::from_be_bytes([0, r, g, b])
}

impl ScenePainter for InkSet {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        !self.missing
    }

    fn fill_path(
        &mut self,
        _transform: Affine,
        _path: &BezPath,
        brush: &Brush,
        _framing: Option<mastik_core::Framing>,
        _rule: ClipRule,
    ) {
        if let Brush::Solid(c) = brush {
            self.seen.insert(key(*c));
        }
    }

    fn stroke_path(&mut self, _transform: Affine, _path: &BezPath, _stroke: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _transform: Affine, _run: &TextRun<'_>) {}
    fn push_layer(
        &mut self,
        _transform: Affine,
        _clip: Option<&BezPath>,
        _rule: ClipRule,
        _opacity: f32,
    ) {
    }
    fn push_mask_layer(&mut self) {}
    fn pop_layer(&mut self) {}
}

/// The colours the SVG writer put in the file, read back out of the markup.
///
/// Reads `fill="#rrggbb"` only: every node here is a solid fill, and the count
/// assertion below would catch anything else.
fn svg_ink(markup: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    for (at, _) in markup.match_indices("fill=\"#") {
        let hex = &markup[at + 7..at + 13];
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            out.insert(v);
        }
    }
    out
}

/// One colour per node, dense from `0x010000` so no two collide and none is black
/// (which is a default several things fall back to).
fn colour(n: u32) -> Color {
    let [_, r, g, b] = (0x01_00_00u32 + n * 0x01_01_01).to_be_bytes();
    Color::from_rgba8(r, g, b, 255)
}

/// A tree wide enough to make the two walks disagree if either forgets a rule:
/// a frame with a background, a plain rect, a group, a rect inside the group, a
/// **hidden** rect, and a rect at zero opacity.
struct Tree {
    doc: Document,
    res: Resolved,
    root: NodeId,
    frame: NodeId,
    /// Every node given a colour, in mint order, with the colour it wears.
    painted: Vec<(NodeId, u32)>,
}

fn tree() -> Tree {
    let mut ids = IdSource::new(0x7A11);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let frame = ids.mint();
    let plain = ids.mint();
    let group = ids.mint();
    let inside = ids.mint();
    let hidden = ids.mint();
    let clear = ids.mint();

    let mut ops = vec![Operation::CreateNode {
        id: frame,
        parent: root,
        index: 0,
        kind: NodeKind::Artboard {
            size: Size::new(400.0, 300.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: None,
        name: None,
    }];
    for (i, (id, parent)) in [
        (plain, frame),
        (group, frame),
        (inside, group),
        (hidden, frame),
        (clear, frame),
    ]
    .into_iter()
    .enumerate()
    {
        ops.push(Operation::CreateNode {
            id,
            parent,
            // Index 0 every time: `index` is within the parent, and the loop counter
            // would be refused (`IndexOutOfRange`) for the group's first child.
            index: 0,
            kind: match id == group {
                true => NodeKind::Group,
                false => NodeKind::Rect {
                    size: Size::new(30.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
            },
            transform: Some(Affine::translate((10.0 * i as f64, 10.0 * i as f64))),
            name: None,
        });
    }

    let mut painted = Vec::new();
    // The frame's background is a fill like any other (§15 D400).
    for (n, id) in [frame, plain, inside, hidden, clear]
        .into_iter()
        .enumerate()
    {
        let c = colour(n as u32);
        painted.push((id, key(c)));
        ops.push(Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(c).into(),
                visible: true,
            }]),
        });
    }
    ops.push(Operation::SetVisible {
        id: hidden,
        visible: false,
    });
    ops.push(Operation::SetOpacity {
        id: clear,
        opacity: 0.0,
    });

    doc.apply(&Transaction(ops)).expect("build the tree");
    let res = Resolved::rebuild(&doc);
    Tree {
        doc,
        res,
        root,
        frame,
        painted,
    }
}

/// A viewport far larger than the tree, so the scene walk's cull cannot differ
/// from the SVG writer.
fn everything() -> Viewport {
    Viewport {
        view: Rect::new(-10_000.0, -10_000.0, 10_000.0, 10_000.0),
        pixel_size: (2000, 2000),
    }
}

fn scene_ink(t: &Tree, origins: &[NodeId]) -> BTreeSet<u32> {
    let mut ink = InkSet::default();
    mastik_render::scene::build_of(
        &t.doc,
        &t.res,
        &everything(),
        &RenderOverrides::default(),
        origins,
        &mut ink,
    );
    ink.seen
}

/// The two walks put paint down for the same nodes.
#[test]
fn the_two_walks_draw_the_same_nodes() {
    let t = tree();
    let scene = scene_ink(&t, &[t.root]);
    let svg = svg_ink(&mastik_export::svg::svg_of(&t.doc, &t.res, &[t.root]));

    // Fixture first: two empty sets are equal.
    assert!(
        scene.len() >= 3,
        "the scene walk drew almost nothing — the fixture is wrong, not the writers: {scene:?}"
    );
    assert_eq!(
        scene,
        svg,
        "the scene walk and the SVG writer disagree about which nodes get ink.\n\
         only in the scene: {:?}\nonly in the SVG: {:?}\n\
         (colours are per-node; `Tree::painted` says which is which)",
        scene.difference(&svg).collect::<Vec<_>>(),
        svg.difference(&scene).collect::<Vec<_>>(),
    );
}

/// The same for a subtree export, where `build_of` and `svg_of` once differed by a
/// transform (§15 D258).
#[test]
fn the_two_walks_agree_on_a_subtree_too() {
    let t = tree();
    let scene = scene_ink(&t, &[t.frame]);
    let svg = svg_ink(&mastik_export::svg::svg_of(&t.doc, &t.res, &[t.frame]));
    assert!(!scene.is_empty(), "fixture: {scene:?}");
    assert_eq!(scene, svg);
}

/// A hidden node is in neither walk, and a zero-opacity node is in both: it is
/// drawn and composited away, so "fixing" one walk to skip it would diverge in a
/// way no picture shows.
#[test]
fn the_agreement_is_about_decisions_and_not_about_appearance() {
    let t = tree();
    let scene = scene_ink(&t, &[t.root]);
    let svg = svg_ink(&mastik_export::svg::svg_of(&t.doc, &t.res, &[t.root]));

    let hidden = t.painted[3].1;
    let clear = t.painted[4].1;
    assert!(
        !scene.contains(&hidden) && !svg.contains(&hidden),
        "a hidden node is in neither walk"
    );
    assert!(
        scene.contains(&clear) && svg.contains(&clear),
        "a zero-opacity node is in both: scene {} / svg {}",
        scene.contains(&clear),
        svg.contains(&clear)
    );
}

/// A missing picture's grey ground is put down by both walks where the picture
/// fills a shape, and by neither where it fills a text or strokes a shape.
///
/// flip: the SVG writer keeping a text's missing-picture fill → fails at the
/// text, its ground only in the SVG.
#[test]
fn the_two_walks_put_a_missing_pictures_ground_alike() {
    let ground = key(
        mastik_core::image::missing_placeholder(Rect::new(0.0, 0.0, 10.0, 10.0))
            .unwrap()
            .ground,
    );
    let picture = || {
        Brush::Image(mastik_core::ImageBrush {
            image: mastik_core::ImageRef::new(mastik_core::ImageId("gone".into())),
            sampler: Default::default(),
        })
    };
    let rect = || NodeKind::Rect {
        size: Size::new(60.0, 40.0),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    };
    let text = || NodeKind::Text {
        content: "Hello".into(),
        style: Box::new(mastik_core::TextStyle::default()),
        spans: Default::default(),
        para_spans: Default::default(),
        paragraph: Default::default(),
        block: Default::default(),
        sizing: mastik_core::TextSizing::Auto,
        on_path: None,
        on_path_flip: false,
        on_path_offset: 0.0,
    };
    for (case, kind, stroked, drawn) in [
        ("a shape's fill", rect(), false, true),
        ("a text's fill", text(), false, false),
        ("a shape's stroke", rect(), true, false),
    ] {
        let mut ids = IdSource::new(0x7A12);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind,
            transform: None,
            name: None,
        }];
        ops.push(match stroked {
            false => Operation::SetFills {
                id,
                fills: keyed_by_position([Fill {
                    brush: picture().into(),
                    visible: true,
                }]),
            },
            true => Operation::SetStrokes {
                id,
                strokes: keyed_by_position([mastik_core::Stroke {
                    brush: picture().into(),
                    width: 4.0,
                    visible: true,
                    ..Default::default()
                }]),
            },
        });
        doc.apply(&Transaction(ops)).expect("build the case");
        let res = Resolved::rebuild(&doc);
        let mut ink = InkSet {
            missing: true,
            ..Default::default()
        };
        mastik_render::scene::build_of(
            &doc,
            &res,
            &everything(),
            &RenderOverrides::default(),
            &[root],
            &mut ink,
        );
        let svg = svg_ink(&mastik_export::svg::svg_of(&doc, &res, &[root]));
        assert_eq!(
            (ink.seen.contains(&ground), svg.contains(&ground)),
            (drawn, drawn),
            "{case}: (scene, SVG)"
        );
    }
}

/// Records the mode of every blend layer the walk pushes, in walk order, as the
/// SVG writer spells it.
#[derive(Default)]
struct Blends(Vec<String>);

impl ScenePainter for Blends {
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
        self.0.push(match mode {
            mastik_core::BlendMode::Normal => "isolation:isolate".to_owned(),
            m => format!("mix-blend-mode:{}", m.css()),
        });
    }
    fn pop_layer(&mut self) {}
}

/// The two walks wrap the same layers in a blend, in the same order: the page,
/// an isolated group, two blended rects, and the top-level frame holding them.
/// flip: dropping `holds_blend` from `svg::blend_style` → fails at the
/// comparison, the frame's `isolation:isolate` only in the scene.
#[test]
fn the_two_walks_blend_the_same_layers() {
    use mastik_core::BlendMode as B;
    let mut t = tree();
    let (plain, inside) = (t.painted[1].0, t.painted[2].0);
    let group = t.doc.get(inside).unwrap().parent().unwrap();
    t.doc
        .apply(&Transaction(vec![
            Operation::SetBlend {
                id: group,
                blend: B::Normal,
            },
            Operation::SetBlend {
                id: inside,
                blend: B::Multiply,
            },
            Operation::SetBlend {
                id: plain,
                blend: B::Difference,
            },
        ]))
        .unwrap();
    t.res = Resolved::rebuild(&t.doc);
    let mut scene = Blends::default();
    mastik_render::scene::build_of(
        &t.doc,
        &t.res,
        &everything(),
        &RenderOverrides::default(),
        &[t.root],
        &mut scene,
    );
    let markup = mastik_export::svg::svg_of(&t.doc, &t.res, &[t.root]);
    let svg: Vec<String> = markup
        .match_indices("<g style=\"")
        .map(|(at, _)| {
            let rest = &markup[at + 10..];
            rest[..rest.find('"').unwrap()].to_owned()
        })
        .collect();
    assert_eq!(scene.0.len(), 5, "fixture: {:?}", scene.0);
    assert_eq!(scene.0, svg);
}

/// Records each solid fill with whether a clip or mask layer is open around it.
#[derive(Default)]
struct Masked {
    /// One entry per open layer: whether it clips or masks.
    layers: Vec<bool>,
    seen: Vec<(u32, bool)>,
}

impl ScenePainter for Masked {
    fn has_image(&self, _id: &mastik_core::ImageId) -> bool {
        true
    }
    fn fill_path(
        &mut self,
        _: Affine,
        _: &BezPath,
        brush: &Brush,
        _: Option<mastik_core::Framing>,
        _: ClipRule,
    ) {
        if let Brush::Solid(c) = brush {
            let masked = self.layers.iter().any(|l| *l);
            self.seen.push((key(*c), masked));
        }
    }
    fn stroke_path(&mut self, _: Affine, _: &BezPath, _: &StrokePaint<'_>) {}
    fn draw_text(&mut self, _: Affine, _: &TextRun<'_>) {}
    fn push_layer(&mut self, _: Affine, clip: Option<&BezPath>, _: ClipRule, _: f32) {
        self.layers.push(clip.is_some());
    }
    fn push_mask_layer(&mut self) {
        self.layers.push(true);
    }
    fn pop_layer(&mut self) {
        self.layers.pop();
    }
}

/// Each `fill="#rrggbb"` in `markup` with whether a `<g>` around it carries a
/// `clip-path` or a `mask`.
fn svg_masked(markup: &str) -> Vec<(u32, bool)> {
    let (mut open, mut out) = (Vec::<bool>::new(), Vec::new());
    let mut at = 0;
    while at < markup.len() {
        let rest = &markup[at..];
        if rest.starts_with("</g>") {
            open.pop();
            at += 4;
        } else if rest.starts_with("<g ") || rest.starts_with("<g>") {
            let tag = &rest[..rest.find('>').unwrap() + 1];
            if !tag.ends_with("/>") {
                open.push(tag.contains("clip-path=") || tag.contains("mask="));
            }
            at += tag.len();
        } else if let Some(hex) = rest.strip_prefix("fill=\"#") {
            if let Ok(v) = u32::from_str_radix(&hex[..6], 16) {
                out.push((v, open.iter().any(|m| *m)));
            }
            at += 7;
        } else {
            at += rest.chars().next().map_or(1, char::len_utf8);
        }
    }
    out
}

/// The two walks mask the same layers: a shape mask clips the two siblings above
/// it, and a hidden ink mask after them masks nothing, so the third draws plain.
/// flip: the SVG writer letting a hidden ink mask open a run → fails at the
/// comparison, the third sibling masked only in the SVG.
#[test]
fn the_two_walks_mask_the_same_siblings() {
    let mut ids = IdSource::new(0x7A13);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let group = ids.mint();
    let [mask, a, b, hidden, c] = [(); 5].map(|_| ids.mint());
    let mut ops = vec![Operation::CreateNode {
        id: group,
        parent: root,
        index: 0,
        kind: NodeKind::Group,
        transform: None,
        name: None,
    }];
    for (i, id) in [mask, a, b, hidden, c].into_iter().enumerate() {
        ops.push(Operation::CreateNode {
            id,
            parent: group,
            index: i,
            kind: NodeKind::Rect {
                size: Size::new(30.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0 * i as f64, 0.0))),
            name: None,
        });
        ops.push(Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(colour(i as u32)).into(),
                visible: true,
            }]),
        });
    }
    ops.extend([
        Operation::SetMask {
            id: mask,
            mask: true,
        },
        Operation::SetMask {
            id: hidden,
            mask: true,
        },
        Operation::SetMaskMode {
            id: hidden,
            mode: mastik_core::MaskMode::Alpha,
        },
        Operation::SetVisible {
            id: hidden,
            visible: false,
        },
    ]);
    doc.apply(&Transaction(ops)).expect("build the masks");
    let res = Resolved::rebuild(&doc);
    let mut scene = Masked::default();
    mastik_render::scene::build_of(
        &doc,
        &res,
        &everything(),
        &RenderOverrides::default(),
        &[root],
        &mut scene,
    );
    let siblings = [a, b, c].map(|id| {
        let i = [mask, a, b, hidden, c]
            .iter()
            .position(|x| *x == id)
            .unwrap();
        key(colour(i as u32))
    });
    let only = |all: Vec<(u32, bool)>| -> Vec<(u32, bool)> {
        all.into_iter()
            .filter(|(k, _)| siblings.contains(k))
            .collect()
    };
    let scene = only(scene.seen);
    let svg = only(svg_masked(&mastik_export::svg::svg_of(&doc, &res, &[root])));
    assert_eq!(
        scene,
        [
            (siblings[0], true),
            (siblings[1], true),
            (siblings[2], false)
        ],
        "fixture: the scene clips the run and not the third"
    );
    assert_eq!(svg, scene);
}
