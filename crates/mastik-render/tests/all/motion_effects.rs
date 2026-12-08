//! Effects on a layer a timeline scales and turns. The design transform never
//! scaled, so every effect's reach, offset, grain and buffer box was only ever
//! scaled by the viewport; a pose's scale must give the same pixels as that.
//!
//! Each case draws one layer with its effect twice on the CPU backend: posed
//! at scale 2 (and turned) drawn at 1×, and unposed (turned in its design)
//! drawn at 2×. About the layer's centre the two are one picture moved by
//! 100 px.

use mastik_core::effect::{BlurRamp, Effect, EffectKind, Glass, Shadow};
use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size, Vec2};
use mastik_core::motion::{Ease, Key, Property, Track, Value};
use mastik_core::noise::{Noise, Texture};
use mastik_core::peniko::Color;
use mastik_core::{
    BlendMode, Brush, Document, Fill, IdSource, Keyed, NodeId, NodeKind, Operation, Transaction,
    item::keyed_by_position,
};
use mastik_play::{Player, Start};
use mastik_render::{ImageStore, VelloCpuRenderer};

const LAYER: f64 = 40.0;
/// The layer's centre on the 200-unit screen.
const CENTRE: f64 = 100.0;

fn solid(r: u8, g: u8, b: u8, a: u8) -> Vec<Keyed<Fill>> {
    keyed_by_position([Fill {
        brush: Brush::Solid(Color::from_rgba8(r, g, b, a)).into(),
        visible: true,
    }])
}

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::from_single_radius(6.0),
        corner_smoothing: 0.0,
    }
}

/// A 200-unit screen, black left of its centre and white right of it, holding
/// a 40-unit layer with `effects` centred on it, turned `turn` degrees in its
/// design. With `posed`, a timeline scales it 2× and turns it that many degrees.
pub(crate) fn player(effects: &[EffectKind], turn: f64, posed: Option<f64>) -> Player {
    let mut ids = IdSource::new(0x7E57);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (screen, dark, layer) = (ids.mint(), ids.mint(), ids.mint());
    let half = LAYER / 2.0;
    let design = Affine::translate((CENTRE, CENTRE))
        * Affine::rotate(turn.to_radians())
        * Affine::translate((-half, -half));
    let mut ops = vec![
        Operation::CreateNode {
            id: screen,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(2.0 * CENTRE, 2.0 * CENTRE),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0, 0.0))),
            name: Some("Screen".into()),
        },
        Operation::SetFills {
            id: screen,
            fills: solid(255, 255, 255, 255),
        },
        Operation::CreateNode {
            id: dark,
            parent: screen,
            index: 0,
            kind: rect(CENTRE, 2.0 * CENTRE),
            transform: None,
            name: Some("Dark".into()),
        },
        Operation::SetFills {
            id: dark,
            fills: solid(0, 0, 0, 255),
        },
        Operation::CreateNode {
            id: layer,
            parent: screen,
            index: 1,
            kind: rect(LAYER, LAYER),
            transform: Some(design),
            name: Some("Layer".into()),
        },
        Operation::SetFills {
            id: layer,
            // Translucent, so a background blur and a glass show through it.
            fills: solid(200, 80, 40, 110),
        },
        Operation::SetEffects {
            id: layer,
            effects: effects
                .iter()
                .map(|k| Keyed::new(ids.mint_item(), Effect::new(k.clone())))
                .collect(),
        },
    ];
    if let Some(r) = posed {
        let mut track = |property, v| {
            Keyed::new(
                ids.mint_item(),
                Track {
                    property,
                    keys: vec![Key {
                        ms: 0,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    }],
                    by_parent: false,
                },
            )
        };
        let tracks = vec![
            track(Property::ScaleX, 2.0),
            track(Property::ScaleY, 2.0),
            track(Property::Rotation, r),
        ];
        ops.push(Operation::SetTracks { id: layer, tracks });
    }
    doc.apply(&Transaction(ops)).expect("the fixture");
    let _: NodeId = layer;
    Player::new(&doc, Start::Frame(screen), 0x91A7).expect("plays")
}

/// `player`'s screen drawn on the CPU at `scale`: its pixels and width.
fn render_cpu(p: &Player, scale: f64) -> (Vec<u8>, u32) {
    let (rgba, w, _) = VelloCpuRenderer::new().render_play_to_rgba(
        p.document(),
        p.resolved(),
        &ImageStore::new(),
        &p.scene(),
        scale,
    );
    (rgba, w)
}

/// How far apart the posed picture and the zoomed one are over the 120-pixel
/// square about the layer's centre, each drawn by `render` at a scale: the
/// largest channel difference, and how many pixels differ by more than
/// `tolerance`.
pub(crate) fn compare_with(
    mut render: impl FnMut(&Player, f64) -> (Vec<u8>, u32),
    effects: &[EffectKind],
    turn: f64,
    tolerance: u8,
) -> (u8, usize) {
    let (posed, pw) = render(&player(effects, 0.0, Some(turn)), 1.0);
    let (zoomed, zw) = render(&player(effects, turn, None), 2.0);
    let shift = CENTRE as u32;
    let (mut worst, mut off) = (0u8, 0usize);
    for y in 40..160u32 {
        for x in 40..160u32 {
            let a = &posed[((y * pw + x) * 4) as usize..][..4];
            let b = &zoomed[(((y + shift) * zw + x + shift) * 4) as usize..][..4];
            let d = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
            worst = worst.max(d);
            off += usize::from(d > tolerance);
        }
    }
    (worst, off)
}

fn shadow(offset: (f64, f64), blur: f64, spread: f64) -> Shadow {
    Shadow {
        offset: Vec2::new(offset.0, offset.1),
        blur,
        spread,
        color: Color::from_rgba8(20, 30, 160, 170),
        blend: BlendMode::Normal,
    }
}

/// Every effect case the CPU tests below hold, by name, for the GPU's twin.
pub(crate) fn cases() -> Vec<(&'static str, Vec<EffectKind>)> {
    vec![
        (
            "drop shadow",
            vec![EffectKind::DropShadow(shadow((6.0, 4.0), 6.0, 2.0))],
        ),
        (
            "inner shadow",
            vec![EffectKind::InnerShadow(shadow((3.0, 3.0), 4.0, 1.0))],
        ),
        (
            "layer blur",
            vec![EffectKind::LayerBlur {
                radius: 5.0,
                ramp: None,
            }],
        ),
        (
            "progressive blur",
            vec![EffectKind::LayerBlur {
                radius: 0.0,
                ramp: Some(BlurRamp {
                    end: 8.0,
                    from: Point::new(0.0, 0.0),
                    to: Point::new(1.0, 1.0),
                    ease: Default::default(),
                }),
            }],
        ),
        (
            "background blur",
            vec![EffectKind::BackgroundBlur {
                radius: 8.0,
                ramp: None,
            }],
        ),
        ("noise", vec![EffectKind::Noise(Noise::default())]),
        ("texture", vec![EffectKind::Texture(Texture::default())]),
        ("glass", vec![EffectKind::Glass(Glass::default())]),
    ]
}

/// The case `name` of `cases`.
fn case(name: &str) -> Vec<EffectKind> {
    cases()
        .into_iter()
        .find(|(n, _)| *n == name)
        .expect("a case")
        .1
}

/// Asserts the case `name` under scale 2 and under scale 2 turned 30°.
fn holds(name: &str) {
    let effects = case(name);
    for turn in [0.0, 30.0] {
        let (worst, off) = compare_with(render_cpu, &effects, turn, 4);
        assert!(
            off <= 4,
            "{name} turned {turn}°: {off} pixels off, worst by {worst}"
        );
    }
}

/// A drop shadow's offset, blur and spread scale with the layer.
/// flip: `CpuPainter::open_fx` taking the passes' scale from the viewport
/// alone → fails at "drop shadow turned 0°".
#[test]
fn a_drop_shadow_scales_with_its_layer() {
    holds("drop shadow");
}

/// An inner shadow's offset, blur and spread scale with the layer.
/// flip: as the drop shadow's → fails at "inner shadow turned 0°".
#[test]
fn an_inner_shadow_scales_with_its_layer() {
    holds("inner shadow");
}

/// A layer blur, even and progressive, blurs by the scaled radius.
/// flip: as the drop shadow's → fails at "layer blur turned 0°".
#[test]
fn a_layer_blur_scales_with_its_layer() {
    holds("layer blur");
    holds("progressive blur");
}

/// A background blur blurs what is behind by the scaled radius.
/// flip: as the drop shadow's → fails at "background blur turned 0°".
#[test]
fn a_background_blur_scales_with_its_layer() {
    holds("background blur");
}

/// Grain and texture live in the layer's own space: their cells scale with it.
/// flip: `CpuPainter::open_fx` building `to_local` without the layer's own
/// transform → fails at "noise turned 0°".
#[test]
fn grain_and_texture_scale_with_their_layer() {
    holds("noise");
    holds("texture");
}

/// Glass bends, blurs and lights its rim by the scaled layer.
/// flip: as the drop shadow's → fails at "glass turned 0°".
#[test]
fn glass_scales_with_its_layer() {
    holds("glass");
}

/// A layer placed off the screen and scaled into view by its timeline draws:
/// its culling bounds grow with the pose rather than staying where its design
/// put it.
/// flip: `RenderOverrides::placed_bounds` answering the committed bounds
/// unmoved → fails at "scaled into view".
#[test]
fn a_layer_scaled_into_view_is_not_culled() {
    let mut ids = IdSource::new(0x7E57);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (screen, layer) = (ids.mint(), ids.mint());
    let tracks = [Property::ScaleX, Property::ScaleY]
        .map(|property| {
            Keyed::new(
                ids.mint_item(),
                Track {
                    property,
                    keys: vec![Key {
                        ms: 0,
                        value: Value::Number(3.0),
                        ease: Ease::default(),
                    }],
                    by_parent: false,
                },
            )
        })
        .to_vec();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: screen,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0, 0.0))),
            name: Some("Screen".into()),
        },
        Operation::SetFills {
            id: screen,
            fills: solid(255, 255, 255, 255),
        },
        // Just past the screen's right edge: 210 to 250, scaled about 230.
        Operation::CreateNode {
            id: layer,
            parent: screen,
            index: 0,
            kind: rect(LAYER, LAYER),
            transform: Some(Affine::translate((210.0, 80.0))),
            name: Some("Layer".into()),
        },
        Operation::SetFills {
            id: layer,
            fills: solid(0, 0, 255, 255),
        },
        Operation::SetTracks { id: layer, tracks },
    ]))
    .expect("the fixture");
    let p = Player::new(&doc, Start::Frame(screen), 0x91A7).expect("plays");
    let (rgba, w, _) = VelloCpuRenderer::new().render_play_to_rgba(
        p.document(),
        p.resolved(),
        &ImageStore::new(),
        &p.scene(),
        1.0,
    );
    let px = &rgba[((100 * w + 185) * 4) as usize..][..4];
    assert_eq!(px, [0, 0, 255, 255], "scaled into view");
}
