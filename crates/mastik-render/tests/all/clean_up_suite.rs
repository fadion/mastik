//! *Clean up…* (`mastik_core::clean_up::plan`) over a catalogue of documents, hand
//! made and seeded, with every rule on; each checked against what the verb
//! promises rather than a stored answer:
//!
//! - what the plan takes drew nothing: the page rendered through the CPU backend
//!   before and after the plan's transaction is the same, pixel for pixel;
//! - what it lists as kept it does not take: the layer is still there, its paint
//!   as it was.
//!
//! Here rather than in `mastik-core`, since the render is the oracle.

use mastik_core::clean_up::{Rule, Rules, Scope, Subject, plan};
use mastik_core::kurbo::{Affine, BezPath, RoundedRectRadii, Size, Vec2};
use mastik_core::live_brush::BrushLink;
use mastik_core::peniko::Color;
use mastik_core::{
    BlendMode, BoolOp, Brush, Document, Effect, EffectKind, Fill, IdSource, NodeId, NodeKind,
    Operation, Resolved, Shadow, Stroke, Transaction, item::keyed_by_position,
};
use mastik_render::{ImageStore, VelloCpuRenderer, Viewport};

/// The side of the frame every document draws in, and of its render.
const SIDE: f64 = 200.0;

/// A document holding one white frame on its first page.
struct Doc {
    doc: Document,
    ids: IdSource,
    frame: NodeId,
}

impl Doc {
    fn new() -> Self {
        let mut ids = IdSource::new(0xC1);
        let root = ids.mint();
        let doc = Document::new(root);
        let page = doc.first_page();
        let mut d = Self {
            doc,
            ids,
            frame: page,
        };
        d.frame = d.add(
            page,
            NodeKind::Artboard {
                size: Size::new(SIDE, SIDE),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            Affine::IDENTITY,
        );
        d.fills(d.frame, &[(Color::WHITE, true)]);
        d
    }

    fn apply(&mut self, ops: Vec<Operation>) {
        self.doc.apply(&Transaction(ops)).expect("a fixture edit");
    }

    /// A new layer on top of `parent`'s.
    fn add(&mut self, parent: NodeId, kind: NodeKind, at: Affine) -> NodeId {
        let id = self.ids.mint();
        let index = self.doc.get(parent).unwrap().children().len();
        self.apply(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(at),
            name: None,
        }]);
        id
    }

    fn rect(&mut self, parent: NodeId, x: f64, y: f64, w: f64, h: f64) -> NodeId {
        let kind = NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        self.add(parent, kind, Affine::translate((x, y)))
    }

    fn group(&mut self, parent: NodeId) -> NodeId {
        self.add(parent, NodeKind::Group, Affine::IDENTITY)
    }

    fn boolean(&mut self, parent: NodeId, op: BoolOp) -> NodeId {
        self.add(parent, NodeKind::Boolean { op }, Affine::IDENTITY)
    }

    /// `id`'s fills, `(colour, shown)` bottom first.
    fn fills(&mut self, id: NodeId, fills: &[(Color, bool)]) {
        self.apply(vec![Operation::SetFills {
            id,
            fills: keyed_by_position(fills.iter().map(|(c, visible)| Fill {
                brush: Brush::Solid(*c).into(),
                visible: *visible,
            })),
        }]);
    }

    fn hide(&mut self, id: NodeId) {
        self.apply(vec![Operation::SetVisible { id, visible: false }]);
    }
}

const RED: Color = Color::from_rgb8(220, 40, 40);
const BLUE: Color = Color::from_rgb8(40, 60, 220);
const GREEN: Color = Color::from_rgb8(40, 180, 90);

/// A hard drop shadow `dx` to the right, shown or not.
fn shadow(dx: f64, visible: bool) -> Effect {
    let mut e = Effect::new(EffectKind::DropShadow(Shadow {
        offset: Vec2::new(dx, 0.0),
        blur: 0.0,
        spread: 0.0,
        color: Color::BLACK,
        blend: BlendMode::Normal,
    }));
    e.visible = visible;
    e
}

/// The hand-made documents, each built around one rule and the traps beside it.
fn documents() -> Vec<(String, Doc)> {
    let mut out = Vec::new();

    let mut d = Doc::new();
    let f = d.frame;
    let a = d.rect(f, 10.0, 10.0, 60.0, 60.0);
    d.fills(a, &[(RED, true), (BLUE, false)]);
    let hidden = Stroke {
        visible: false,
        ..Stroke::default()
    };
    d.apply(vec![
        Operation::SetStrokes {
            id: a,
            strokes: keyed_by_position([hidden, Stroke::default()]),
        },
        Operation::SetEffects {
            id: a,
            effects: keyed_by_position([shadow(8.0, false), shadow(4.0, true)]),
        },
    ]);
    out.push(("hidden paint".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    let a = d.rect(f, 10.0, 10.0, 60.0, 60.0);
    d.fills(a, &[(BLUE, true), (GREEN, true), (RED, true)]);
    let b = d.rect(f, 80.0, 10.0, 60.0, 60.0);
    d.fills(b, &[(BLUE, true), (RED.with_alpha(0.5), true)]);
    let c = d.rect(f, 10.0, 80.0, 60.0, 60.0);
    d.fills(
        c,
        &[(BLUE, true), (RED, true), (GREEN.with_alpha(0.4), true)],
    );
    let g = d.group(f);
    let e = d.rect(g, 80.0, 80.0, 60.0, 60.0);
    d.fills(e, &[(GREEN, true), (BLUE, true)]);
    d.apply(vec![Operation::SetOpacity {
        id: e,
        opacity: 0.5,
    }]);
    out.push(("covered fills".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    let a = d.rect(f, 10.0, 10.0, 60.0, 60.0);
    d.fills(a, &[(RED, true)]);
    d.hide(a);
    let g = d.group(f);
    let b = d.rect(g, 50.0, 50.0, 60.0, 60.0);
    d.fills(b, &[(BLUE, true)]);
    d.hide(g);
    let shown = d.rect(f, 120.0, 120.0, 40.0, 40.0);
    d.fills(shown, &[(GREEN, true)]);
    out.push(("hidden layers".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    d.rect(f, 10.0, 10.0, 60.0, 60.0);
    d.group(f);
    let inner = d.add(
        f,
        NodeKind::Artboard {
            size: Size::new(50.0, 50.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        Affine::translate((100.0, 10.0)),
    );
    let painted_frame = d.add(
        f,
        NodeKind::Artboard {
            size: Size::new(50.0, 50.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        Affine::translate((100.0, 100.0)),
    );
    d.fills(painted_frame, &[(GREEN, true)]);
    let _ = inner;
    let only_hidden = d.rect(f, 10.0, 100.0, 60.0, 60.0);
    d.fills(only_hidden, &[(RED, false)]);
    // An unpainted operand still draws into its boolean.
    let u = d.boolean(f, BoolOp::Union);
    d.fills(u, &[(BLUE, true)]);
    d.rect(u, 20.0, 170.0, 20.0, 20.0);
    let shadowed = d.rect(f, 150.0, 150.0, 30.0, 30.0);
    d.apply(vec![Operation::SetEffects {
        id: shadowed,
        effects: keyed_by_position([shadow(5.0, true)]),
    }]);
    out.push(("empty layers".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    let g = d.add(
        f,
        NodeKind::Group,
        Affine::translate((20.0, 30.0)) * Affine::rotate(0.4),
    );
    let a = d.rect(g, 10.0, 10.0, 50.0, 30.0);
    d.fills(a, &[(RED, true)]);
    let faint = d.group(f);
    let b = d.rect(faint, 100.0, 20.0, 50.0, 50.0);
    d.fills(b, &[(BLUE, true)]);
    d.apply(vec![Operation::SetOpacity {
        id: faint,
        opacity: 0.5,
    }]);
    let mult = d.group(f);
    let c = d.rect(mult, 110.0, 40.0, 50.0, 50.0);
    d.fills(c, &[(GREEN, true)]);
    d.apply(vec![Operation::SetBlend {
        id: mult,
        blend: BlendMode::Multiply,
    }]);
    let outer = d.add(f, NodeKind::Group, Affine::scale_non_uniform(-1.0, 1.0));
    let inner = d.add(outer, NodeKind::Group, Affine::translate((-180.0, 120.0)));
    let e = d.rect(inner, 0.0, 0.0, 40.0, 40.0);
    d.fills(e, &[(BLUE, true)]);
    out.push(("one-layer groups".to_string(), d));

    // A nested boolean that evaluates to nothing is the empty set: it empties an
    // intersection above it, and a subtraction it is the base of.
    let mut d = Doc::new();
    let f = d.frame;
    let i = d.boolean(f, BoolOp::Intersect);
    d.fills(i, &[(RED, true)]);
    d.rect(i, 10.0, 10.0, 80.0, 80.0);
    d.rect(i, 40.0, 40.0, 80.0, 80.0);
    d.boolean(i, BoolOp::Union);
    out.push(("an empty boolean in an intersection".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    let s = d.boolean(f, BoolOp::Subtract);
    d.fills(s, &[(BLUE, true)]);
    d.boolean(s, BoolOp::Union);
    d.rect(s, 40.0, 40.0, 80.0, 80.0);
    out.push(("an empty boolean as a subtraction's base".to_string(), d));

    // A live brush whose artwork is a group of one layer.
    let mut d = Doc::new();
    let f = d.frame;
    let art = d.group(f);
    let leaf = d.add(
        art,
        NodeKind::Ellipse {
            size: Size::new(16.0, 8.0),
            arc: Default::default(),
        },
        Affine::translate((150.0, 170.0)),
    );
    d.fills(leaf, &[(GREEN, true)]);
    let mut line = BezPath::new();
    line.move_to((10.0, 100.0));
    line.curve_to((60.0, 40.0), (130.0, 160.0), (190.0, 100.0));
    let path = d.add(
        f,
        NodeKind::Path {
            path: line,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        Affine::IDENTITY,
    );
    let mode = mastik_core::apply_brush::Mode::Scatter(mastik_core::apply_brush::Scatter {
        size_varies: 0.0,
        scatter: 0.0,
        ..mastik_core::apply_brush::Scatter::DEFAULT
    });
    d.apply(vec![
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(art, mode)),
        },
    ]);
    out.push(("a brush drawn from a one-layer group".to_string(), d));

    // A live brush whose artwork is an empty group: the brush draws nothing, and
    // the path's own stroke stays hidden behind it.
    let mut d = Doc::new();
    let f = d.frame;
    let art = d.group(f);
    let mut line = BezPath::new();
    line.move_to((10.0, 100.0));
    line.curve_to((60.0, 40.0), (130.0, 160.0), (190.0, 100.0));
    let path = d.add(
        f,
        NodeKind::Path {
            path: line,
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        Affine::IDENTITY,
    );
    d.apply(vec![
        Operation::SetStrokes {
            id: path,
            strokes: keyed_by_position([Stroke::default()]),
        },
        Operation::SetBrush {
            id: path,
            brush: Some(BrushLink::new(art, mode)),
        },
    ]);
    out.push(("a brush drawn from an empty group".to_string(), d));

    // Patterns tiling a group of one and an empty group.
    let mut d = Doc::new();
    let f = d.frame;
    let src = d.group(f);
    let tile = d.rect(src, 180.0, 180.0, 10.0, 10.0);
    d.fills(tile, &[(BLUE, true)]);
    let empty = d.group(f);
    for (k, source) in [src, empty].into_iter().enumerate() {
        let target = d.rect(f, 10.0, 10.0 + 80.0 * k as f64, 120.0, 60.0);
        let mut p = mastik_core::pattern::PatternPaint::new(source);
        p.gap = Vec2::new(5.0, 5.0);
        d.apply(vec![Operation::SetFills {
            id: target,
            fills: keyed_by_position([Fill {
                brush: Brush::Pattern(p).into(),
                visible: true,
            }]),
        }]);
    }
    out.push(("patterns tiling groups".to_string(), d));

    // A mask that paints nothing, and a group holding only a mask, which let go
    // would cut the layer above the group.
    let mut d = Doc::new();
    let f = d.frame;
    let m = d.rect(f, 20.0, 20.0, 100.0, 100.0);
    d.fills(m, &[(Color::BLACK, false)]);
    d.apply(vec![Operation::SetMask { id: m, mask: true }]);
    let over = d.rect(f, 0.0, 0.0, 200.0, 200.0);
    d.fills(over, &[(RED, true)]);
    out.push(("a mask with hidden paint".to_string(), d));

    let mut d = Doc::new();
    let f = d.frame;
    let g = d.group(f);
    let m = d.rect(g, 20.0, 20.0, 100.0, 100.0);
    d.fills(m, &[(Color::BLACK, true)]);
    d.apply(vec![Operation::SetMask { id: m, mask: true }]);
    let over = d.rect(f, 0.0, 0.0, 200.0, 200.0);
    d.fills(over, &[(RED, true)]);
    out.push(("a group holding only a mask".to_string(), d));

    // Locked layers every rule would otherwise take: a group of one, an empty
    // group and a hidden layer.
    let mut d = Doc::new();
    let f = d.frame;
    let one = d.group(f);
    let held = d.rect(one, 20.0, 20.0, 60.0, 60.0);
    d.fills(held, &[(BLUE, true), (RED, true)]);
    let empty = d.group(f);
    let hidden = d.rect(f, 90.0, 20.0, 40.0, 40.0);
    d.fills(hidden, &[(GREEN, true)]);
    d.hide(hidden);
    d.apply(
        [one, held, empty, hidden]
            .map(|id| Operation::SetLocked { id, locked: true })
            .to_vec(),
    );
    out.push(("locked layers".to_string(), d));

    out.extend((0..24).map(|k| (format!("random {k}"), random(0xC1EA_0000 + k))));
    out
}

/// A deterministic source of numbers in [0, 1).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }

    fn chance(&mut self, p: f64) -> bool {
        self.next() < p
    }
}

/// A seeded document: a tree of groups, booleans and rects, with paint shown and
/// hidden, translucent and opaque, layers hidden and empty, and groups of one.
/// Everything sits on whole units and quarter turns: at an antialiased edge a
/// covered fill shows through the top one's partial coverage, so taking it would
/// move those pixels.
fn random(seed: u64) -> Doc {
    let mut rng = Rng(seed);
    let mut d = Doc::new();
    let colours = [RED, BLUE, GREEN, Color::BLACK];
    let mut parents = vec![d.frame];
    for _ in 0..(6 + (rng.next() * 10.0) as usize) {
        let parent = parents[(rng.next() * parents.len() as f64) as usize];
        let roll = rng.next();
        let id = if roll < 0.2 {
            let quarter = std::f64::consts::FRAC_PI_2 * (rng.next() * 4.0).floor();
            let at = Affine::translate(((40.0 * rng.next()).round(), (40.0 * rng.next()).round()))
                * Affine::rotate_about(quarter, (100.0, 100.0));
            let g = d.add(parent, NodeKind::Group, at);
            if rng.chance(0.2) {
                d.apply(vec![Operation::SetOpacity {
                    id: g,
                    opacity: 0.6,
                }]);
            }
            if rng.chance(0.15) {
                d.apply(vec![Operation::SetBlend {
                    id: g,
                    blend: BlendMode::Multiply,
                }]);
            }
            parents.push(g);
            g
        } else if roll < 0.32 {
            let op = [
                BoolOp::Union,
                BoolOp::Intersect,
                BoolOp::Subtract,
                BoolOp::Exclude,
            ][(rng.next() * 4.0) as usize];
            let b = d.boolean(parent, op);
            d.fills(b, &[(colours[(rng.next() * 4.0) as usize], true)]);
            parents.push(b);
            b
        } else {
            let mut whole = |span: f64| (span * rng.next()).round();
            let (x, y) = (whole(160.0), whole(160.0));
            let (w, h) = (20.0 + whole(60.0), 20.0 + whole(60.0));
            let r = d.rect(parent, x, y, w, h);
            let n = (rng.next() * 4.0) as usize;
            let fills: Vec<(Color, bool)> = (0..n)
                .map(|_| {
                    let c = colours[(rng.next() * 4.0) as usize];
                    let c = if rng.chance(0.3) {
                        c.with_alpha(0.5)
                    } else {
                        c
                    };
                    (c, rng.chance(0.75))
                })
                .collect();
            d.fills(r, &fills);
            if rng.chance(0.2) {
                let s = Stroke {
                    visible: rng.chance(0.5),
                    ..Stroke::default()
                };
                d.apply(vec![Operation::SetStrokes {
                    id: r,
                    strokes: keyed_by_position([s]),
                }]);
            }
            r
        };
        if rng.chance(0.1) {
            d.hide(id);
        }
    }
    d
}

/// The page rendered through the CPU backend, RGBA.
fn render(doc: &Document) -> Vec<u8> {
    let res = Resolved::rebuild(doc);
    let vp = Viewport {
        view: mastik_core::kurbo::Rect::new(0.0, 0.0, SIDE, SIDE),
        pixel_size: (SIDE as u32, SIDE as u32),
    };
    let (rgba, _, _) = VelloCpuRenderer::new().render_to_rgba(
        doc,
        &res,
        &vp,
        &ImageStore::new(),
        doc.first_page(),
    );
    rgba
}

/// Everything wrong with cleaning up `d` with every rule on.
fn clean_up_case(d: &Doc) -> Vec<String> {
    let before = d.doc.clone();
    let page = before.first_page();
    let rules = Rules {
        skip_locked: true,
        ..Rules::default()
    }
    .all_on();
    let p = plan(
        &before,
        &Resolved::rebuild(&before),
        &Scope::Pages(vec![page]),
        &rules,
    );
    let mut after = before.clone();
    if let Err(e) = after.apply(&p.tx) {
        return vec![format!("the plan's transaction did not apply: {e:?}")];
    }
    let mut out = Vec::new();
    let (was, now) = (render(&before), render(&after));
    let changed: Vec<usize> = (0..was.len() / 4)
        .filter(|i| (0..4).any(|c| was[i * 4 + c].abs_diff(now[i * 4 + c]) > 2))
        .collect();
    if let Some(i) = changed.first() {
        let taken: Vec<String> = p
            .findings
            .iter()
            .filter(|f| f.kept.is_none())
            .map(|f| format!("{:?} {}", f.rule, f.what))
            .collect();
        out.push(format!(
            "{} pixels changed, first ({}, {}); taken: {}",
            changed.len(),
            i % SIDE as usize,
            i / SIDE as usize,
            taken.join(", ")
        ));
    }
    for f in p.findings.iter().filter(|f| f.kept.is_some()) {
        let Subject::Layer(id) = f.subject else {
            continue;
        };
        let (Some(a), Some(b)) = (before.get(id), after.get(id)) else {
            out.push(format!(
                "{:?} kept {id:?} as {:?}, yet took it",
                f.rule, f.kept
            ));
            continue;
        };
        // Another rule may still take a kept layer's hidden fills.
        let shown = |n: &mastik_core::Node| {
            n.paint()
                .fills
                .iter()
                .filter(|f| f.value.visible)
                .map(|f| f.value.clone())
                .collect::<Vec<_>>()
        };
        if f.rule == Rule::CoveredFills && shown(a) != shown(b) {
            out.push(format!("kept {id:?}'s covered fills, yet took them"));
        }
    }
    out
}

/// Every document cleaned up with every rule on draws exactly what it drew, and
/// what the plan lists as kept is still there. The catalogue holds the documents
/// that exposed the verb's defects: an empty boolean under an intersection or as
/// a subtraction's base, and a live brush drawn from a group of one or none.
///
/// flip: `covered_fills` taking a translucent top as a cover → fails at "covered
/// fills"; `group_kept` ignoring opacity → "one-layer groups"; `emptiness` taking
/// an empty boolean under another → the two boolean documents and "random 16";
/// `group_kept` without its brush arm → "a brush drawn from a one-layer group".
#[test]
fn clean_up_draws_what_it_drew() {
    let docs = documents();
    let mut failures = Vec::new();
    for (name, d) in &docs {
        failures.extend(clean_up_case(d).into_iter().map(|f| format!("{name}: {f}")));
    }
    assert!(
        failures.is_empty(),
        "{} failures over {} documents:\n{}",
        failures.len(),
        docs.len(),
        failures.join("\n")
    );
}
