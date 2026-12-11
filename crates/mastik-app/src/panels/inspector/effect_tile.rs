//! The effect popover's live tile and the Effects rows' thumbnails.
//!
//! The tile draws the edited layer through the CPU renderer with its effects as
//! they stand, under the kind combo, and says in a sentence what it shows. Each
//! kind picks from its tools: handles for values with a place, a before | after
//! split, and a reseed. A row's thumbnail is the effect on a fixed chip.

use crate::app::MastikApp;
use crate::overlays::gradient;
use crate::theme::{color, icon};
use crate::ui;
use eframe::egui;
use mastik_core::kurbo::{Affine, Point, Rect, RoundedRectRadii, Size, Vec2};
use mastik_core::peniko::Color;
use mastik_core::{
    BlendMode, Brush, Document, Effect, EffectKind, Fill, IdSource, ItemId, Keyed, NodeId,
    NodeKind, Operation, Resolved, Transaction,
};
use mastik_render::{ImageStore, RenderOverrides, VelloCpuRenderer, Viewport};
use std::hash::{Hash, Hasher};

/// The tile's height; its width is the popover's inside.
pub(super) const TILE_H: f32 = 136.0;
/// A thumbnail's side on an Effects row: wider than the glyph it replaces, so a
/// shadow has room to show beside its chip.
pub(super) const THUMB: f32 = 20.0;
/// How strongly the layer's other effects are drawn while *All* is off.
const OTHERS_INK: f32 = 0.4;
/// The most a small layer is enlarged to fit.
const MAX_UP: f64 = 2.0;
/// The air kept round the layer when it is fitted to the tile.
const FIT_AIR: f32 = 2.0 * ui::TILE_INSET;
/// The ring the glass's light rides on, beyond the layer's box.
const RING_AIR: f32 = 10.0;
/// The actor the tile's test patterns and the thumbnails' chips are minted under,
/// far from any session's, so a ghost never shares an id with a layer.
const GHOST_ACTOR: u64 = 0xEFFE_C7FF_FFFF_FFF0;

/// What the tile's picture stands on.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub(super) enum Ground {
    Light,
    Dark,
    /// A busy grid of colours: what a background blur needs to show anything.
    Picture,
    /// Fine stripes, which a blur greys out.
    Stripes,
    /// What lies under the layer on the canvas.
    Behind,
}

impl Ground {
    /// The three a kind offers, in the order the chip shows them; Behind is last
    /// and the default.
    pub(super) fn choices(kind: &EffectKind) -> [Ground; 3] {
        match reads_behind(kind) {
            true => [Ground::Picture, Ground::Stripes, Ground::Behind],
            false => [Ground::Light, Ground::Dark, Ground::Behind],
        }
    }

    fn tip(self) -> &'static str {
        match self {
            Ground::Light => "On a light ground",
            Ground::Dark => "On a dark ground",
            Ground::Picture => "Over a busy picture, which a blur shows best",
            Ground::Stripes => "Over fine stripes, which a blur greys out",
            Ground::Behind => "Over what is under the layer on the canvas",
        }
    }
}

/// Whether the kind works on what lies behind the layer, so a flat ground would
/// show it doing nothing.
pub(super) fn reads_behind(kind: &EffectKind) -> bool {
    matches!(
        kind,
        EffectKind::BackgroundBlur { .. } | EffectKind::Glass(_)
    )
}

/// The handles a kind draws in the tile.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Handles {
    None,
    /// A shadow's centre, joined to the layer's by a stem.
    Offset,
    /// A progressive blur's two ends, as on the canvas.
    Ramp,
    /// A glass's light, on a ring round the layer.
    Rim,
}

/// The tile tools a kind uses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) struct Tools {
    pub handles: Handles,
    pub split: bool,
    pub seed: bool,
}

pub(super) fn tools(kind: &EffectKind) -> Tools {
    let none = Tools {
        handles: Handles::None,
        split: false,
        seed: false,
    };
    match kind {
        EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => Tools {
            handles: Handles::Offset,
            ..none
        },
        EffectKind::LayerBlur { ramp, .. } | EffectKind::BackgroundBlur { ramp, .. } => Tools {
            handles: match ramp {
                Some(_) => Handles::Ramp,
                None => Handles::None,
            },
            ..none
        },
        EffectKind::Glass(_) => Tools {
            handles: Handles::Rim,
            ..none
        },
        EffectKind::Sharpen { .. } => Tools {
            split: true,
            ..none
        },
        EffectKind::Noise(_) | EffectKind::Texture(_) => Tools { seed: true, ..none },
        EffectKind::Filters(_) => Tools {
            split: true,
            ..none
        },
    }
}

/// The scale a layer of `size` is drawn at in a tile of `tile`: 100% when it fits
/// with [`FIT_AIR`] round it, fitted when it does not, and a layer small enough to
/// fit twice over at [`MAX_UP`].
pub(super) fn base_scale(tile: egui::Vec2, size: Size) -> f64 {
    let room = (
        f64::from(tile.x - 2.0 * FIT_AIR),
        f64::from(tile.y - 2.0 * FIT_AIR),
    );
    let fit = (room.0 / size.width.max(1e-6)).min(room.1 / size.height.max(1e-6));
    if fit >= 2.0 * MAX_UP {
        MAX_UP
    } else {
        fit.min(1.0)
    }
}

/// What the tile frames: a world box and how many tile points a world unit takes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Framing {
    pub view: Rect,
    pub scale: f64,
}

impl Framing {
    /// `tile` points across, `scale` points a unit, centred on `centre`.
    pub(super) fn new(tile: egui::Vec2, centre: Point, scale: f64) -> Self {
        let half = Vec2::new(f64::from(tile.x), f64::from(tile.y)) / (2.0 * scale);
        Self {
            view: Rect::from_points(centre - half, centre + half),
            scale,
        }
    }

    pub(super) fn to_tile(self, tile: egui::Rect, p: Point) -> egui::Pos2 {
        let d = (p - self.view.origin()) * self.scale;
        tile.min + egui::vec2(d.x as f32, d.y as f32)
    }

    pub(super) fn to_world(self, tile: egui::Rect, p: egui::Pos2) -> Point {
        let d = p - tile.min;
        self.view.origin() + Vec2::new(f64::from(d.x), f64::from(d.y)) / self.scale
    }
}

/// The direction `v` carried by `xf`'s linear part, its translation left out.
fn carry(xf: Affine, v: Vec2) -> Vec2 {
    let c = xf.as_coeffs();
    Vec2::new(c[0] * v.x + c[2] * v.y, c[1] * v.x + c[3] * v.y)
}

/// `offset` held to the X and Y fields' range, `±MAX_OFFSET` on each axis; a
/// fraction within it is kept.
pub(crate) fn offset_in_reach(offset: Vec2) -> Vec2 {
    let reach = super::MAX_OFFSET;
    Vec2::new(offset.x.clamp(-reach, reach), offset.y.clamp(-reach, reach))
}

/// The offset a throw makes with the pointer at `world`: the shadow's centre put
/// there, read in the layer's own space (`xf` its world transform, `centre` its
/// box's centre) and rounded to whole units. Under Shift the axis that moved
/// least since the press keeps `from`'s value, as a canvas drag holds one.
pub(crate) fn thrown(xf: Affine, centre: Point, world: Point, from: Vec2, shift: bool) -> Vec2 {
    let reach = super::MAX_OFFSET;
    let v = xf.inverse() * world - centre;
    let mut v = Vec2::new(
        v.x.round().clamp(-reach, reach),
        v.y.round().clamp(-reach, reach),
    );
    if shift {
        let d = v - from;
        if d.x.abs() >= d.y.abs() {
            v.y = from.y;
        } else {
            v.x = from.x;
        }
    }
    v
}

/// The rim's light angle with the pointer at `world`, `centre` the layer's centre
/// in the world: counter-clockwise from the layer's right with up positive, read
/// in the layer's own space, whole degrees, or eighths of a turn under Shift.
pub(super) fn rim_angle(xf: Affine, centre: Point, world: Point, shift: bool) -> f64 {
    let d = carry(xf.inverse(), world - centre);
    let deg = (-d.y).atan2(d.x).to_degrees();
    let step = if shift { 45.0 } else { 1.0 };
    ((deg / step).round() * step).rem_euclid(360.0)
}

/// Where a ramp end (`end`, else the start) goes with the pointer at `world`, on
/// the layer's box normalised as the ramp stores it; under Shift held to eighths
/// of a turn about the other end, as the canvas handle is.
pub(super) fn ramp_end(
    xf: Affine,
    bounds: Rect,
    ramp: &mastik_core::effect::BlurRamp,
    end: bool,
    world: Point,
    shift: bool,
) -> Point {
    let (a, z) = ramp.on_box(bounds);
    let fixed = if end { a } else { z };
    let mut p = xf.inverse() * world;
    if shift {
        p = fixed + gradient::eighths(p - fixed);
    }
    Point::new(
        (p.x - bounds.x0) / bounds.width().max(1e-9),
        (p.y - bounds.y0) / bounds.height().max(1e-9),
    )
}

/// The next seed *Another seed* draws from `seed`: a step of a linear
/// congruential sequence, so the pattern changes and the step can be tested.
pub(super) fn another_seed(seed: i32) -> i32 {
    seed.wrapping_mul(1_103_515_245).wrapping_add(12_345)
}

// --- the readout ---------------------------------------------------------------

/// A number as the popover's fields show it.
fn num(x: f64) -> String {
    ui::number(2)(x, 0..=2)
}

/// A fraction as a whole percentage.
fn pct(x: f64) -> String {
    format!("{:.0}", x * 100.0)
}

/// How soft a blur of `radius` reads, in a word.
fn softness(radius: f64) -> &'static str {
    match radius {
        r if r <= 0.0 => "hard-edged",
        r if r < 6.0 => "crisp",
        r if r < 20.0 => "soft",
        _ => "very soft",
    }
}

/// The side of a box a direction of `deg` degrees on screen (0 right, 90 down)
/// points at.
fn side(deg: f64) -> &'static str {
    const SIDES: [&str; 8] = [
        "right",
        "bottom right",
        "bottom",
        "bottom left",
        "left",
        "top left",
        "top",
        "top right",
    ];
    SIDES[((deg.rem_euclid(360.0) / 45.0).round() as usize) % 8]
}

/// Where a light at `deg` (counter-clockwise from the right, up positive) shines
/// from, in words.
fn light_from(deg: f64) -> &'static str {
    const FROM: [&str; 8] = [
        "right",
        "upper right",
        "top",
        "upper left",
        "left",
        "lower left",
        "bottom",
        "lower right",
    ];
    FROM[((deg.rem_euclid(360.0) / 45.0).round() as usize) % 8]
}

/// Whether a layer drawn through `xf` carries its effect's directions away from
/// the layer-space words: any turn, a half turn and a mirror included, since a
/// shadow's offset goes through the whole linear part.
fn turned(xf: Affine) -> bool {
    let c = xf.as_coeffs();
    c[1].abs() > 1e-9 || c[2].abs() > 1e-9 || c[0] < 0.0 || c[3] < 0.0
}

/// What a readout needs beyond the effect.
#[derive(Clone, Copy, Default)]
pub(super) struct Said {
    /// What lies behind the layer is one flat colour.
    pub flat_behind: bool,
    /// The layer is turned on the canvas, its effect with it.
    pub turned: bool,
}

/// The sentence under the tile: what `kind` (its numbers resolved) does, in words.
pub(super) fn readout(kind: &EffectKind, said: Said) -> String {
    const NOTHING: &str = "Changes nothing yet.";
    let mut s = match kind {
        EffectKind::DropShadow(sh) | EffectKind::InnerShadow(sh) => {
            let (x, y) = (sh.offset.x, sh.offset.y);
            let soft = softness(sh.blur);
            let spread = match sh.spread {
                s if s > 0.0 => format!(", grown by {}", num(s)),
                s if s < 0.0 => format!(", shrunk by {}", num(-s)),
                _ => String::new(),
            };
            if matches!(kind, EffectKind::InnerShadow(_)) {
                let vert = match y {
                    y if y > 0.0 => "top",
                    y if y < 0.0 => "bottom",
                    _ => "",
                };
                let horiz = match x {
                    x if x > 0.0 => "left",
                    x if x < 0.0 => "right",
                    _ => "",
                };
                let edge = match (vert.is_empty(), horiz.is_empty()) {
                    (true, true) => "Inside the edges all round".to_owned(),
                    (false, false) => format!("Inside the {vert} and {horiz} edges"),
                    _ => format!("Inside the {vert}{horiz} edge"),
                };
                let alpha = f64::from(sh.color.components[3]);
                format!("{edge}, {soft}{spread}, at {}%", pct(alpha))
            } else {
                let mut dirs = Vec::new();
                let mut lit = Vec::new();
                if y > 0.0 {
                    dirs.push(format!("{} down", num(y)));
                    lit.push("upper");
                } else if y < 0.0 {
                    dirs.push(format!("{} up", num(-y)));
                    lit.push("lower");
                }
                if x > 0.0 {
                    dirs.push(format!("{} right", num(x)));
                    lit.push("left");
                } else if x < 0.0 {
                    dirs.push(format!("{} left", num(-x)));
                    lit.push("right");
                }
                let head = match dirs.is_empty() {
                    true => "Straight under the layer, a glow".to_owned(),
                    false => format!("Thrown {}", dirs.join(" and ")),
                };
                // Thrown straight up or down, the light is above or below, no side.
                let light = match (lit.as_slice(), x == 0.0) {
                    ([], _) => String::new(),
                    (["upper"], true) => ", as if lit from above".to_owned(),
                    (["lower"], true) => ", as if lit from below".to_owned(),
                    _ => format!(", as if lit from the {}", lit.join(" ")),
                };
                format!("{head}, {soft}{spread}{light}")
            }
        }
        EffectKind::LayerBlur { radius, ramp } | EffectKind::BackgroundBlur { radius, ramp } => {
            let behind = matches!(kind, EffectKind::BackgroundBlur { .. });
            if behind && said.flat_behind {
                return "Nothing behind to blur here.".to_owned();
            }
            match ramp {
                None if *radius <= 0.0 => return NOTHING.to_owned(),
                None if behind => format!(
                    "What is behind is blurred {}, inside the layer's outline",
                    num(*radius)
                ),
                None => format!("Blurred {} all over", num(*radius)),
                Some(r) => {
                    let deg = r.angle();
                    let (from, to) = (side(deg + 180.0), side(deg));
                    let at = |x: f64, end: &str, first: bool| match (x <= 0.0, first) {
                        (true, true) => format!("Sharp at the {end}"),
                        (true, false) => format!("sharp at the {end}"),
                        (false, true) => format!("Blurred {} at the {end}", num(x)),
                        (false, false) => format!("blurred to {} at the {end}", num(x)),
                    };
                    let ease = match r.ease {
                        mastik_core::RampEase::Smooth => ", eased in and out",
                        mastik_core::RampEase::Linear => ", evenly",
                    };
                    let head = match behind {
                        true => "What is behind is ",
                        false => "",
                    };
                    let body = format!(
                        "{}, {}{ease}",
                        at(*radius, from, true),
                        at(r.end, to, false)
                    );
                    match behind {
                        true => format!("{head}{}", lower_first(&body)),
                        false => body,
                    }
                }
            }
        }
        EffectKind::Glass(g) => {
            let bend = match g.bend > 0.0 {
                true => format!(", bent {} deep at the edges", num(g.depth)),
                false => String::new(),
            };
            format!(
                "Blurred {}, frosted {}%{bend}, lit from the {}",
                num(g.blur),
                pct(g.frost),
                light_from(g.rim.angle)
            )
        }
        EffectKind::Sharpen { amount, radius } => {
            if *amount <= 0.0 {
                return NOTHING.to_owned();
            }
            format!(
                "Sharpened {}% over a radius of {}",
                pct(*amount),
                num(*radius)
            )
        }
        EffectKind::Noise(n) => {
            if n.density <= 0.0 {
                return NOTHING.to_owned();
            }
            let what = match (n.multi, n.colors[1].components[3] <= 0.0) {
                (true, _) => "Multicolour grain",
                (false, true) => "One-colour grain",
                (false, false) => "Two-colour grain",
            };
            let blend = match n.blend {
                BlendMode::Normal => String::new(),
                b => format!(", blended as {}", b.label()),
            };
            format!(
                "{what}, {} × {}, covering {}%{blend}",
                num(n.size[0]),
                num(n.size[1]),
                pct(n.density)
            )
        }
        EffectKind::Texture(t) => {
            if t.amount <= 0.0 {
                return NOTHING.to_owned();
            }
            let detail = match t.detail {
                0 | 1 => "coarse grain",
                2 | 3 => "some fine detail",
                _ => "fine detail",
            };
            format!(
                "Edges torn by {}, {detail}. Moves the outline, so a shadow takes the rough shape",
                num(t.amount)
            )
        }
        EffectKind::Filters(f) => {
            if f.is_neutral() {
                return NOTHING.to_owned();
            }
            let mut parts = Vec::new();
            // A level, as contrast and saturation are: 20% is a fifth as bright.
            if f.brightness != 1.0 {
                parts.push(format!("brightness {}%", pct(f.brightness)));
            }
            if f.contrast != 1.0 {
                parts.push(format!("contrast {}%", pct(f.contrast)));
            }
            if f.saturation != 1.0 {
                parts.push(format!("saturation {}%", pct(f.saturation)));
            }
            if f.hue != 0.0 {
                parts.push(format!("hue turned {}°", num(f.hue)));
            }
            ui::upper_first(&parts.join(", "))
        }
    };
    if said.turned {
        s.push_str(", turned with the layer");
    }
    s.push('.');
    s
}

fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_lowercase().chain(c).collect(),
        None => String::new(),
    }
}

// --- the row's words -----------------------------------------------------------

/// Every number of `kind`, for the row's tooltip under its hint.
pub(super) fn row_numbers(kind: &EffectKind) -> String {
    match kind {
        EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => format!(
            "X {}, Y {}, blur {}, spread {}, {} at {}%",
            num(s.offset.x),
            num(s.offset.y),
            num(s.blur),
            num(s.spread),
            ui::hex_of(s.color),
            pct(f64::from(s.color.components[3]))
        ),
        EffectKind::LayerBlur { radius, ramp } | EffectKind::BackgroundBlur { radius, ramp } => {
            match ramp {
                Some(r) => format!(
                    "Radius {} to {}, at {}°",
                    num(*radius),
                    num(r.end),
                    num(r.angle().round())
                ),
                None => format!("Radius {}", num(*radius)),
            }
        }
        EffectKind::Glass(g) => format!(
            "Blur {}, frost {}%, bend {}%, depth {}, dispersion {}%, rim at {}°, {} wide",
            num(g.blur),
            pct(g.frost),
            pct(g.bend),
            num(g.depth),
            pct(g.dispersion),
            num(g.rim.angle.round()),
            num(g.rim.width)
        ),
        EffectKind::Sharpen { amount, radius } => {
            format!("Amount {}%, radius {}", pct(*amount), num(*radius))
        }
        EffectKind::Noise(n) => format!(
            "{} × {}, density {}%, seed {}",
            num(n.size[0]),
            num(n.size[1]),
            pct(n.density),
            n.seed
        ),
        EffectKind::Texture(t) => format!(
            "{} × {}, amount {}, seed {}, detail {}",
            num(t.size[0]),
            num(t.size[1]),
            num(t.amount),
            t.seed,
            t.detail
        ),
        EffectKind::Filters(f) => format!(
            "Brightness {}%, contrast {}%, saturation {}%, hue {}°",
            pct(f.brightness),
            pct(f.contrast),
            pct(f.saturation),
            num(f.hue)
        ),
    }
}

// --- drawing ---------------------------------------------------------------------

/// A straight-alpha colour as the bytes a picture is laid on.
fn rgb_of(c: egui::Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// `rgba` (straight alpha) laid on `ground`, opaque.
fn over(rgba: &mut [u8], ground: [u8; 3]) {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for (c, g) in px.iter_mut().take(3).zip(ground) {
            *c = ((u32::from(*c) * a + u32::from(g) * (255 - a) + 127) / 255) as u8;
        }
        px[3] = 255;
    }
}

/// `a` moved toward `b` by `t`, byte by byte: two opaque pictures mixed.
fn mix(a: &[u8], b: &[u8], t: f32) -> Vec<u8> {
    a.iter()
        .zip(b)
        .map(|(x, y)| (f32::from(*x) + (f32::from(*y) - f32::from(*x)) * t).round() as u8)
        .collect()
}

/// Everything one picture in the tile is drawn from.
pub(super) struct Scene<'a> {
    pub doc: &'a Document,
    pub res: &'a Resolved,
    pub images: &'a ImageStore,
    pub subject: NodeId,
    /// The subject's stack as it stands, the edit in flight included.
    pub effects: &'a [Keyed<Effect>],
    pub index: usize,
    pub ground: Ground,
    /// The ground's colour for a plain ground, the page's for Behind.
    pub ground_rgb: [u8; 3],
    pub framing: Framing,
    pub px: (u32, u32),
}

/// The operations that clear the view down to `subject` on its page: every layer
/// painted above it made transparent, or with `alone` every layer but it and its
/// containers, whose own paint and effects are dropped too. Opacity rather than
/// visibility, so a flex layout does not close over the hidden. A mask below is
/// kept: an ink mask draws with its own opacity, and at 0 it would erase the
/// subject it masks.
fn cleared(doc: &Document, subject: NodeId, page: NodeId, alone: bool) -> Vec<Operation> {
    let mut ops = Vec::new();
    let mut link = subject;
    while let Some(parent) = doc.get(link).and_then(|n| n.parent()) {
        let Some(node) = doc.get(parent) else {
            break;
        };
        let kids = node.children();
        let at = kids.iter().position(|k| *k == link).unwrap_or(0);
        for (i, kid) in kids.iter().enumerate() {
            let mask_below = i < at && doc.get(*kid).is_some_and(|k| k.mask());
            if i != at && (alone || i > at) && !mask_below {
                ops.push(Operation::SetOpacity {
                    id: *kid,
                    opacity: 0.0,
                });
            }
        }
        if parent == page {
            break;
        }
        if alone {
            ops.push(Operation::SetFills {
                id: parent,
                fills: Vec::new(),
            });
            ops.push(Operation::SetStrokes {
                id: parent,
                strokes: Vec::new(),
            });
            ops.push(Operation::SetEffects {
                id: parent,
                effects: Vec::new(),
            });
        }
        link = parent;
    }
    ops
}

/// A rect created under `parent` at `box_`, filled with `c`.
fn rect_ops(
    ids: &mut IdSource,
    parent: NodeId,
    box_: Rect,
    radius: f64,
    c: Color,
) -> [Operation; 2] {
    let id = ids.mint();
    [
        Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Rect {
                size: box_.size(),
                corner_radii: RoundedRectRadii::from_single_radius(radius),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(box_.origin().to_vec2())),
            name: None,
        },
        Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: Brush::Solid(c).into(),
                visible: true,
            }]),
        },
    ]
}

/// The stripes ground's two colours, which its cell's swatch wears too.
const STRIPE_LIGHT: [u8; 3] = [0xe8, 0xe8, 0xea];
const STRIPE_DARK: [u8; 3] = [0x2a, 0x2c, 0x31];

/// A ground cell's mark, in a 12-point square at the cell's centre: Light, Dark
/// and Stripes paint the ground itself, Picture is the photo glyph, and Behind a
/// solid square with a dashed one standing in front of it.
fn paint_ground_cell(p: &egui::Painter, cell: egui::Rect, ground: Ground, on: bool) {
    let ink = ui::segment_ink(on);
    let swatch = egui::Rect::from_center_size(cell.center(), egui::vec2(12.0, 12.0));
    let edge = egui::Stroke::new(1.0, ink.gamma_multiply(0.5));
    let rgb = |[r, g, b]: [u8; 3]| egui::Color32::from_rgb(r, g, b);
    let round = egui::CornerRadius::same(2);
    match ground {
        Ground::Light | Ground::Dark => {
            let fill = match ground {
                Ground::Light => color::light_ground(),
                _ => color::dark_ground(),
            };
            p.rect(swatch, round, fill, edge, egui::StrokeKind::Inside);
        }
        Ground::Stripes => {
            p.rect_filled(swatch, round, rgb(STRIPE_LIGHT));
            let clip = p.with_clip_rect(swatch.intersect(p.clip_rect()));
            let dark = egui::Stroke::new(1.5, rgb(STRIPE_DARK));
            let mut x = swatch.left() - swatch.height();
            while x < swatch.right() {
                clip.line_segment(
                    [
                        egui::pos2(x, swatch.bottom()),
                        egui::pos2(x + swatch.height(), swatch.top()),
                    ],
                    dark,
                );
                x += 4.0;
            }
            p.rect_stroke(swatch, round, edge, egui::StrokeKind::Inside);
        }
        Ground::Picture => {
            p.text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                icon::IMAGE,
                crate::theme::icon_font(ui::CONTROL_GLYPH_PT),
                ink,
            );
        }
        Ground::Behind => {
            let back = egui::Rect::from_min_size(swatch.min, egui::vec2(7.5, 7.5));
            p.rect_filled(back, egui::CornerRadius::same(1), ink.gamma_multiply(0.45));
            let front = back.translate(egui::vec2(4.5, 4.5));
            let line = egui::Stroke::new(1.0, ink);
            let corners = [
                front.left_top(),
                front.right_top(),
                front.right_bottom(),
                front.left_bottom(),
                front.left_top(),
            ];
            p.extend(egui::Shape::dashed_line(&corners, line, 1.5, 1.2));
        }
    }
}

/// The All toggle's mark, in `fg`: one solid sheet over two open ones, the
/// edited effect over the layer's others.
fn paint_all_mark(p: &egui::Painter, rect: egui::Rect, fg: egui::Color32) {
    let o = rect.center() - egui::vec2(7.0, 7.0);
    let at = |x: f32, y: f32| o + egui::vec2(x, y);
    p.add(egui::Shape::convex_polygon(
        vec![at(7.0, 1.5), at(12.5, 4.25), at(7.0, 7.0), at(1.5, 4.25)],
        fg,
        egui::Stroke::NONE,
    ));
    let line = egui::Stroke::new(1.2, fg);
    for y in [7.0, 9.75] {
        p.add(egui::Shape::line(
            vec![at(2.5, y), at(7.0, y + 2.25), at(11.5, y)],
            line,
        ));
    }
}

/// A test pattern over `view`, made of rects under `parent`: the busy picture's
/// grid of colours or the stripes, sized in tile points so they read at any
/// scale.
fn pattern_ops(ground: Ground, parent: NodeId, view: Rect, scale: f64) -> Vec<Operation> {
    let mut ids = IdSource::new(GHOST_ACTOR);
    let mut ops = Vec::new();
    let rgb = |[r, g, b]: [u8; 3]| Color::from_rgb8(r, g, b);
    match ground {
        Ground::Stripes => {
            let w = 2.0 / scale;
            let mut x = view.x0;
            while x < view.x1 {
                let r = Rect::new(x, view.y0, x + w, view.y1);
                ops.extend(rect_ops(&mut ids, parent, r, 0.0, rgb(STRIPE_DARK)));
                x += 2.0 * w;
            }
            // Last: each rect goes in at index 0, under the ones before, so the
            // light ground made first would cover every stripe.
            ops.extend(rect_ops(&mut ids, parent, view, 0.0, rgb(STRIPE_LIGHT)));
        }
        _ => {
            let cell = 22.0 / scale;
            let (cols, rows) = (
                (view.width() / cell).ceil() as i32,
                (view.height() / cell).ceil() as i32,
            );
            for j in 0..rows {
                for i in 0..cols {
                    let hue = ((i * 37 + j * 61) % 360) as f32;
                    let value = if (i + j) % 2 == 0 { 0.92 } else { 0.62 };
                    let c = ui::Hsv::new(hue / 360.0, 0.55, value, 1.0).to_color();
                    let at =
                        Point::new(view.x0 + f64::from(i) * cell, view.y0 + f64::from(j) * cell);
                    let r = Rect::from_origin_size(at, Size::new(cell, cell));
                    ops.extend(rect_ops(&mut ids, parent, r, 0.0, c));
                }
            }
        }
    }
    ops
}

/// Shows `subject` and, drawn from `page`, each ancestor below it that is hidden,
/// by its eye or a bound visibility: the tile shows the layer the popover edits
/// whether or not the page shows it.
fn unhidden(doc: &Document, subject: NodeId, page: Option<NodeId>) -> Vec<Operation> {
    let mut ops = Vec::new();
    let mut at = Some(subject);
    while let Some(id) = at.filter(|id| Some(*id) != page) {
        if !doc.shown(id) {
            ops.push(Operation::SetVisible { id, visible: true });
        }
        at = page.and(doc.get(id).and_then(|n| n.parent()));
    }
    ops
}

/// The subject drawn with `stack` in place of its effects, laid on the ground.
fn render_stack(s: &Scene<'_>, stack: Vec<Keyed<Effect>>, transparent_subject: bool) -> Vec<u8> {
    let doc = s.doc;
    let mut ops = vec![Operation::SetEffects {
        id: s.subject,
        effects: stack,
    }];
    let page = doc.page_of(s.subject);
    let origins = match (s.ground, page) {
        (Ground::Behind, Some(page)) => {
            ops.extend(cleared(doc, s.subject, page, false));
            ops.extend(unhidden(doc, s.subject, Some(page)));
            vec![page]
        }
        (Ground::Picture | Ground::Stripes, Some(page)) => {
            ops.extend(cleared(doc, s.subject, page, true));
            ops.extend(pattern_ops(s.ground, page, s.framing.view, s.framing.scale));
            ops.extend(unhidden(doc, s.subject, Some(page)));
            vec![page]
        }
        _ => {
            ops.extend(unhidden(doc, s.subject, None));
            vec![s.subject]
        }
    };
    if transparent_subject {
        ops.push(Operation::SetOpacity {
            id: s.subject,
            opacity: 0.0,
        });
    }
    let ov = RenderOverrides::from_transaction(doc, s.res, &Transaction(ops)).unwrap_or_default();
    let vp = Viewport {
        view: s.framing.view,
        pixel_size: s.px,
    };
    let (mut rgba, _, _) =
        VelloCpuRenderer::new().render_subtrees_with(doc, s.res, &vp, s.images, &origins, &ov);
    over(&mut rgba, s.ground_rgb);
    rgba
}

/// The tile's picture: the edited effect at full strength (left out when
/// `!edited`, the split's *before*), the others as they stand under `all`, else
/// at [`OTHERS_INK`].
pub(super) fn draw(s: &Scene<'_>, all: bool, edited: bool) -> Vec<u8> {
    let stack = |others: bool| -> Vec<Keyed<Effect>> {
        s.effects
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut e = e.clone();
                if i == s.index {
                    e.value.visible = edited;
                } else if !others {
                    e.value.visible = false;
                }
                e
            })
            .collect()
    };
    let full = render_stack(s, stack(true), false);
    let others = s
        .effects
        .iter()
        .enumerate()
        .any(|(i, e)| i != s.index && e.visible);
    if all || !others {
        return full;
    }
    let alone = render_stack(s, stack(false), false);
    mix(&alone, &full, OTHERS_INK)
}

/// Whether what lies behind the subject, across `bounds` in the world, is one flat
/// colour: drawn small with the subject transparent, every pixel near the first.
pub(super) fn flat_behind(s: &Scene<'_>, bounds: Rect) -> bool {
    let small = Scene {
        framing: Framing {
            view: bounds,
            scale: 1.0,
        },
        px: (24, 24),
        ground: Ground::Behind,
        ..*s
    };
    let rgba = render_stack(&small, s.effects.to_vec(), true);
    let Some(first) = rgba.first_chunk::<4>() else {
        return true;
    };
    rgba.as_chunks::<4>()
        .0
        .iter()
        .all(|px| px.iter().zip(first).all(|(a, b)| a.abs_diff(*b) <= 3))
}

/// A hash of everything a picture is drawn from, for [`ui::tile_image`]'s key.
pub(super) fn picture_key(parts: impl Hash) -> u64 {
    let mut h = std::hash::DefaultHasher::new();
    parts.hash(&mut h);
    h.finish()
}

/// A row thumbnail of `kind`, `px` device pixels square: the effect on a fixed
/// white chip on `ground`, at a fixed scale, a chip translucent over the busy
/// picture for a kind that reads what is behind it.
pub(super) fn thumb_rgba(kind: &EffectKind, px: u32, ground: [u8; 3]) -> Vec<u8> {
    /// The world the thumbnail frames, and the chip in it.
    const VIEW: f64 = 64.0;
    let mut ids = IdSource::new(GHOST_ACTOR ^ 1);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let view = Rect::new(0.0, 0.0, VIEW, VIEW);
    let mut ops = Vec::new();
    let behind = reads_behind(kind);
    if behind {
        ops.extend(pattern_ops(
            Ground::Picture,
            root,
            view,
            f64::from(px) / VIEW,
        ));
    }
    let chip = Rect::new(14.0, 16.0, 50.0, 42.0);
    let white = match behind {
        true => Color::from_rgba8(255, 255, 255, 90),
        false => Color::WHITE,
    };
    // Above the pattern: each rect is created at index 0, under the ones before.
    let mut chip_ops = rect_ops(&mut ids, root, chip, 6.0, white);
    if let Operation::CreateNode { index, .. } = &mut chip_ops[0] {
        *index = ops.len() / 2;
    }
    let chip_id = match &chip_ops[0] {
        Operation::CreateNode { id, .. } => *id,
        _ => root,
    };
    ops.extend(chip_ops);
    ops.push(Operation::SetEffects {
        id: chip_id,
        effects: vec![Keyed::new(ItemId::positional(0), Effect::new(kind.clone()))],
    });
    if doc.apply(&Transaction(ops)).is_err() {
        return vec![0; (px * px * 4) as usize];
    }
    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view,
        pixel_size: (px, px),
    };
    let (mut rgba, _, _) = VelloCpuRenderer::new().render_subtrees_to_rgba(
        &doc,
        &res,
        &vp,
        &ImageStore::default(),
        &[root],
    );
    over(&mut rgba, ground);
    rgba
}

/// The row thumbnail's texture for `kind`, cached under `id` by value.
pub(super) fn thumb(ctx: &egui::Context, id: egui::Id, kind: &EffectKind) -> ui::TileImage {
    let ppp = ctx.pixels_per_point();
    let px = (THUMB * ppp).round().max(1.0) as u32;
    let ground = rgb_of(color::light_ground());
    let key = picture_key((format!("{kind:?}"), px, ground));
    ui::tile_image(ctx, id, key, || (thumb_rgba(kind, px, ground), px, px))
}

// --- the tile ----------------------------------------------------------------------

/// The tile's view state, one for the app: the ground and the toggles carry from
/// one popover to the next.
#[derive(Clone)]
struct TileState {
    /// Which of [`Ground::choices`] is lit, one per set (`[plain, reads_behind]`),
    /// so a ground picked for a shadow never moves a blur's off Behind.
    ground: [usize; 2],
    /// *All*: the layer's other effects at full strength.
    all: bool,
    /// The split's divider, a share of the tile from the left.
    split: f32,
    held: Option<Held>,
    /// Where the tile was drawn last, for a test to aim at.
    #[cfg(test)]
    tile: egui::Rect,
    /// The ground the tile was drawn on last, for a test to read.
    #[cfg(test)]
    drawn: Option<Ground>,
}

impl Default for TileState {
    fn default() -> Self {
        Self {
            ground: [2, 2],
            all: false,
            split: 0.5,
            held: None,
            #[cfg(test)]
            tile: egui::Rect::NOTHING,
            #[cfg(test)]
            drawn: None,
        }
    }
}

/// What a drag in the tile took.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Held {
    /// A shadow's centre, from the offset it had at the press.
    Offset {
        from: Vec2,
    },
    /// A ramp end: its far end when `end`.
    Ramp {
        end: bool,
    },
    Rim,
    Split,
}

impl Held {
    /// Whether the drag edits the effect, rather than the view.
    fn edits(self) -> bool {
        matches!(self, Held::Offset { .. } | Held::Ramp { .. } | Held::Rim)
    }
}

fn state_id() -> egui::Id {
    egui::Id::unique("effect-tile")
}

impl MastikApp {
    /// The tile at the head of effect `index`'s popover, `width` wide, and the
    /// sentence under it. The first subject is drawn; the edits write to all.
    pub(super) fn effect_tile(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        index: usize,
        width: f32,
    ) {
        let size = egui::vec2(width, TILE_H);
        let subject = subjects.first().copied();
        let ctx = ui.ctx().clone();
        let effects = subject
            .and_then(|s| self.session.display_node(s))
            .map(|n| n.effects().to_vec())
            .unwrap_or_default();
        // Held the same height when there is nothing to draw, so the popover does
        // not move.
        let (Some(subject), Some(effect), Some(xf), Some(local)) = (
            subject,
            effects.get(index).cloned(),
            subject.and_then(|s| self.session.preview_world_transform(s)),
            subject.and_then(|s| self.session.preview_local_box(s)),
        ) else {
            ui.allocate_space(size);
            ui::readout_line(ui, width, ui::READOUT_H, "");
            return;
        };
        let resolved = self
            .session
            .doc
            .resolved_effects(subject, &effects)
            .into_owned();
        let shown_kind = resolved
            .get(index)
            .map_or(&effect.kind, |e| &e.kind)
            .clone();
        let tools = tools(&effect.kind);
        let mut st = ctx
            .data(|d| d.get_temp::<TileState>(state_id()))
            .unwrap_or_default();
        let choices = Ground::choices(&effect.kind);
        let set = usize::from(reads_behind(&effect.kind));
        let ground = choices[st.ground[set].min(2)];
        let layer = xf.transform_rect_bbox(local);
        let base = base_scale(size, layer.size());
        let framing = Framing::new(size, layer.center(), base);
        let page = self.session.doc.page_of(subject);
        let ground_rgb = match ground {
            Ground::Light => rgb_of(color::light_ground()),
            Ground::Dark => rgb_of(color::dark_ground()),
            _ => {
                let c = page.map_or_else(crate::theme::color::canvas_document, |p| {
                    crate::session::page_ground(&self.session.doc, p)
                });
                rgb_of(ui::color_to_egui(c))
            }
        };
        // A picture costs some milliseconds per million pixels, so while an edit is
        // live it is drawn at one pixel a point and sharpened once it lands.
        let live = !self.session.render_inputs().2.is_empty();
        let ppp = match live {
            true => ctx.pixels_per_point().min(1.0),
            false => ctx.pixels_per_point(),
        };
        let px = (
            (size.x * ppp).round().max(1.0) as u32,
            (size.y * ppp).round().max(1.0) as u32,
        );
        let scene = Scene {
            doc: &self.session.doc,
            res: &self.session.resolved,
            images: self.canvas.images(),
            subject,
            effects: &effects,
            index,
            ground,
            ground_rgb,
            framing,
            px,
        };
        let drawn = (self.session.revision(), self.drawn_stamp());
        let key = |part: &str, stack: &[Keyed<Effect>]| {
            picture_key((
                part,
                subject,
                index,
                format!("{stack:?}"),
                ground,
                ground_rgb,
                st.all,
                [
                    framing.view.x0.to_bits(),
                    framing.view.y0.to_bits(),
                    framing.scale.to_bits(),
                ],
                px,
                drawn,
            ))
        };
        // Shown at the tile's size whatever the pixels they were drawn at.
        let mut after = ui::tile_image(
            &ctx,
            state_id().with("after"),
            key("after", &effects),
            || (draw(&scene, st.all, true), px.0, px.1),
        );
        after.size = size;
        let before = tools.split.then(|| {
            // Without the edited effect, which it draws hidden: a scrub of its
            // value leaves the picture as it is.
            let mut others = effects.clone();
            others.remove(index);
            let k = key("before", &others);
            let mut t = ui::tile_image(&ctx, state_id().with("before"), k, || {
                (draw(&scene, st.all, false), px.0, px.1)
            });
            t.size = size;
            t
        });
        // What lies behind is judged once per picture, not per frame, and from
        // what it reads: the page under the layer's box, not the layer's own
        // effects, which it draws transparent.
        let flat = reads_behind(&effect.kind) && ground == Ground::Behind && {
            let layer_bits = [layer.x0, layer.y0, layer.x1, layer.y1].map(f64::to_bits);
            let k = picture_key(("flat", subject, layer_bits, ground_rgb, drawn));
            let held = ctx.data(|d| d.get_temp::<(u64, bool)>(state_id().with("flat")));
            match held {
                Some((at, flat)) if at == k => flat,
                _ => {
                    let flat = flat_behind(&scene, layer);
                    ctx.data_mut(|d| d.insert_temp(state_id().with("flat"), (k, flat)));
                    flat
                }
            }
        };

        // --- the picture and its handles ------------------------------------------
        let bound = match tools.handles {
            Handles::Offset => self.offset_binding(subjects, index),
            _ => None,
        };
        let resp = ui::preview_tile(ui, size, Some(&after), egui::Sense::click_and_drag());
        let tile = resp.rect;
        #[cfg(test)]
        {
            st.tile = tile;
            st.drawn = Some(ground);
        }
        let painter = ui.painter_at(tile);
        let split_x = tile.left() + tile.width() * st.split;
        if let Some(before) = &before {
            let left = painter.with_clip_rect(
                egui::Rect::from_min_max(tile.min, egui::pos2(split_x, tile.bottom())).shrink(1.0),
            );
            left.image(
                before.texture.id(),
                egui::Rect::from_center_size(tile.center(), before.size),
                crate::thumbs::FULL_UV,
                egui::Color32::WHITE,
            );
            ui::split_handle(&painter, tile, split_x);
        }
        let centre_w = xf * local.center();
        let centre = framing.to_tile(tile, centre_w);
        let (under, line) = gradient::guide_strokes();
        let both = |shape: &dyn Fn(egui::Stroke) -> egui::Shape| {
            painter.add(shape(under));
            painter.add(shape(line));
        };
        // Where the ramp's ends are drawn, for the press to find.
        let mut ramp_ends: Option<[egui::Pos2; 2]> = None;
        match (&shown_kind, tools.handles) {
            (EffectKind::DropShadow(s) | EffectKind::InnerShadow(s), Handles::Offset) => {
                let at = framing.to_tile(tile, xf * (local.center() + s.offset));
                if at.distance(centre) > 0.5 {
                    both(&|st| egui::Shape::line_segment([centre, at], st));
                }
                gradient::paint_handle_halo(&painter, at);
                let ink = ui::color_to_egui(gradient::offset_ink(bound.is_some()));
                gradient::paint_round_handle(&painter, at, ink);
            }
            (
                EffectKind::LayerBlur {
                    radius,
                    ramp: Some(r),
                }
                | EffectKind::BackgroundBlur {
                    radius,
                    ramp: Some(r),
                },
                Handles::Ramp,
            ) => {
                let (a, z) = r.on_box(local);
                let (a, z) = (framing.to_tile(tile, xf * a), framing.to_tile(tile, xf * z));
                both(&|st| egui::Shape::line_segment([a, z], st));
                let most = radius.max(r.end);
                for (at, rad) in [(a, *radius), (z, r.end)] {
                    gradient::paint_handle_halo(&painter, at);
                    let ink = ui::color_to_egui(gradient::ramp_grey(rad, most));
                    gradient::paint_round_handle(&painter, at, ink);
                }
                ramp_ends = Some([a, z]);
            }
            (EffectKind::Glass(g), Handles::Rim) => {
                let corner = framing.to_tile(tile, xf * Point::new(local.x1, local.y1));
                let ring = (corner.distance(centre) + RING_AIR).min(TILE_H / 2.0 - ui::TILE_INSET);
                both(&|st| egui::Shape::circle_stroke(centre, ring, st));
                let rad = g.rim.angle.to_radians();
                let dir = carry(xf, Vec2::new(rad.cos(), -rad.sin()));
                let d = egui::vec2(dir.x as f32, dir.y as f32).normalized();
                let at = centre + d * ring;
                gradient::paint_handle_halo(&painter, at);
                gradient::paint_round_handle(&painter, at, egui::Color32::WHITE);
            }
            _ => {}
        }

        // --- the corners, after the picture so they win the pointer ---------------
        let inner = tile.shrink(ui::TILE_INSET);
        let cell_h = ui::TOOLBAR_CELL_H;
        let track_h = ui::TOOLBAR_H;
        let corner = |ui: &mut egui::Ui, rect: egui::Rect| {
            ui.new_child(egui::UiBuilder::new().max_rect(rect))
        };
        // The grounds, top right: square cells, each wearing its ground.
        let gw = ui::segmented_square_w_at(3, cell_h);
        let ground_rect = egui::Rect::from_min_size(
            egui::pos2(inner.right() - gw, inner.top()),
            egui::vec2(gw, track_h),
        );
        let all_rect = egui::Rect::from_min_size(
            egui::pos2(inner.left(), inner.bottom() - track_h),
            egui::vec2(track_h, track_h),
        );
        let seed_rect = egui::Rect::from_min_size(
            egui::pos2(inner.right() - track_h, inner.bottom() - track_h),
            egui::vec2(track_h, track_h),
        );
        // The tile senses drags and the corners only clicks, so egui reports the
        // tile hovered under them too: its cursor, tip and drags stop at them.
        let on_corner = |p: egui::Pos2| {
            ground_rect.contains(p) || all_rect.contains(p) || (tools.seed && seed_rect.contains(p))
        };
        let mut ground_ui = corner(ui, ground_rect);
        if let Some(i) = ui::segmented_tipped(
            &mut ground_ui,
            gw,
            cell_h,
            3,
            st.ground[set].min(2),
            |_| true,
            |i| choices[i].tip(),
            |p, i, r, on| paint_ground_cell(p, r, choices[i], on),
        ) {
            st.ground[set] = i;
        }
        // All, bottom left: the layer's other effects at full strength.
        let others = effects
            .iter()
            .enumerate()
            .any(|(i, e)| i != index && e.visible);
        let mut all_ui = corner(ui, all_rect);
        let all_state = match others {
            true => ui::FieldButton::on_if(st.all),
            false => ui::FieldButton::Disabled,
        };
        let (all, _) = ui::field_button_drawn(
            &mut all_ui,
            egui::vec2(track_h, track_h),
            all_state,
            None,
            paint_all_mark,
        );
        let all = all.on_hover_text(match (others, st.all) {
            (false, _) => "This layer has no other effects",
            (true, false) => "Show the layer's other effects at full strength",
            (true, true) => "Fade the layer's other effects",
        });
        if others && all.clicked() {
            st.all = !st.all;
        }
        let mut reseed = false;
        if tools.seed {
            let mut seed_ui = corner(ui, seed_rect);
            reseed = ui::field_button(&mut seed_ui, icon::DICE, track_h, ui::FieldButton::Off)
                .on_hover_text("Another seed · Scatter the grain anew")
                .clicked();
        }

        // --- the pointer ------------------------------------------------------------
        let shift = ui.input(|i| i.modifiers.shift);
        let near_split = |p: egui::Pos2| tools.split && (p.x - split_x).abs() <= ui::SPLIT_REACH;
        if resp.drag_started_by(egui::PointerButton::Primary)
            && let Some(p) = ui.input(|i| i.pointer.press_origin())
            && !on_corner(p)
        {
            let held = match (&shown_kind, tools.handles) {
                _ if near_split(p) => Some(Held::Split),
                (EffectKind::DropShadow(s) | EffectKind::InnerShadow(s), Handles::Offset) => {
                    bound.is_none().then_some(Held::Offset { from: s.offset })
                }
                (_, Handles::Ramp) => ramp_ends.and_then(|[a, z]| {
                    let (da, dz) = (a.distance(p), z.distance(p));
                    let reach = gradient::PICK_PX + gradient::HANDLE_R;
                    (da.min(dz) <= reach).then_some(Held::Ramp { end: dz < da })
                }),
                (_, Handles::Rim) => Some(Held::Rim),
                _ => None,
            };
            st.held = held;
        }
        let pointer = resp.interact_pointer_pos();
        let mut edit: Option<EffectKind> = None;
        if resp.dragged()
            && let (Some(held), Some(p)) = (st.held, pointer)
        {
            let world = framing.to_world(tile, p);
            let mut next = effect.kind.clone();
            match (held, &mut next) {
                (Held::Offset { from }, EffectKind::DropShadow(s) | EffectKind::InnerShadow(s)) => {
                    s.offset = thrown(xf, local.center(), world, from, shift);
                }
                (Held::Ramp { end }, k) => {
                    if let Some((_, Some(r))) = k.blur_mut() {
                        let unit = ramp_end(xf, local, r, end, world, shift);
                        match end {
                            true => r.to = unit,
                            false => r.from = unit,
                        }
                    }
                }
                (Held::Rim, EffectKind::Glass(g)) => {
                    g.rim.angle = rim_angle(xf, centre_w, world, shift);
                }
                (Held::Split, _) => {
                    st.split = ((p.x - tile.left()) / tile.width()).clamp(0.0, 1.0);
                }
                _ => {}
            }
            if held.edits() && next != effect.kind {
                edit = Some(next);
            }
        }
        // The valve runs every frame of an edit drag and on its release, so the
        // gesture previews and commits once.
        if st.held.is_some_and(Held::edits) {
            self.effect_valve(&resp, subjects, index, move |k| {
                if let Some(next) = edit {
                    *k = next;
                }
            });
        }
        if resp.drag_stopped() {
            st.held = None;
        }
        // A click throws the shadow too, as one step.
        if resp.clicked()
            && bound.is_none()
            && let (Some(p), EffectKind::DropShadow(s) | EffectKind::InnerShadow(s)) =
                (pointer, &effect.kind)
            && tools.handles == Handles::Offset
        {
            let offset = thrown(
                xf,
                local.center(),
                framing.to_world(tile, p),
                s.offset,
                false,
            );
            if offset != s.offset {
                self.write_effect_kind(subjects, index, |k| {
                    if let EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) = k {
                        s.offset = offset;
                    }
                });
            }
        }
        if reseed {
            self.session.name_step("Another seed", icon::DICE);
            self.write_effect_kind(subjects, index, |k| match k {
                EffectKind::Noise(n) => n.seed = another_seed(n.seed),
                EffectKind::Texture(t) => t.seed = another_seed(t.seed),
                _ => {}
            });
        }
        let hover = resp.hover_pos().filter(|p| !on_corner(*p));
        let cursor = match (st.held, hover) {
            (Some(Held::Split), _) => Some(egui::CursorIcon::ResizeHorizontal),
            (Some(_), _) => Some(egui::CursorIcon::Grabbing),
            (None, Some(p)) if near_split(p) => Some(egui::CursorIcon::ResizeHorizontal),
            (None, Some(_)) if tools.handles == Handles::Offset && bound.is_none() => {
                Some(egui::CursorIcon::Crosshair)
            }
            (None, Some(_)) if tools.handles == Handles::Rim => Some(egui::CursorIcon::Crosshair),
            _ => None,
        };
        if let Some(c) = cursor {
            ctx.set_cursor_icon(c);
        }
        let tip = match (&bound, tools.handles) {
            (Some(var), _) => format!("Bound to {var} — detach to edit here"),
            (None, Handles::Offset) => {
                "Drag to throw the shadow; Shift keeps it on one axis".to_owned()
            }
            (None, Handles::Ramp) => "Drag either end to move the ramp".to_owned(),
            (None, Handles::Rim) => "Drag round the ring to move the light".to_owned(),
            (None, Handles::None) => String::new(),
        };
        if !tip.is_empty() && st.held.is_none() && hover.is_some() {
            let _ = resp.on_hover_text(tip);
        }
        ctx.data_mut(|d| d.insert_temp(state_id(), st));

        // --- the sentence -------------------------------------------------------------
        let said = Said {
            flat_behind: flat,
            turned: turned(xf) && tools.handles == Handles::Offset,
        };
        let mut sentence = readout(&shown_kind, said);
        if subjects.len() > 1 {
            sentence = format!(
                "Drawn: {}, 1 of {}. {sentence}",
                crate::private::layer(&self.session.doc, subject),
                subjects.len()
            );
        }
        ui::readout_line(ui, width, ui::READOUT_H, &sentence);
    }

    /// The first variable X or Y of effect `index` is bound to on any subject, by
    /// name, which holds the tile's handle still.
    pub(crate) fn offset_binding(&self, subjects: &[NodeId], index: usize) -> Option<String> {
        let doc = &self.session.doc;
        subjects.iter().find_map(|id| {
            let e = doc.get(*id)?.effects().get(index)?;
            let var = e.vars[mastik_core::EFFECT_X].or(e.vars[mastik_core::EFFECT_Y])?;
            Some(
                doc.variables()
                    .get(var)
                    .map_or_else(|| "a variable".to_owned(), |v| v.name.clone()),
            )
        })
    }

    /// Write effect `index` with `edit` applied to its kind on every subject, as one
    /// step.
    fn write_effect_kind(
        &mut self,
        subjects: &[NodeId],
        index: usize,
        edit: impl FnOnce(&mut EffectKind),
    ) {
        let Some(mut effects) = subjects
            .first()
            .and_then(|id| self.session.display_node(*id))
            .map(|n| n.effects().to_vec())
        else {
            return;
        };
        if let Some(entry) = effects.get_mut(index) {
            edit(&mut entry.value.kind);
            self.write_effects(subjects, effects);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A white 120 × 80 card at (40, 30) on the first page, wearing `effects`.
    fn card(app: &mut MastikApp, effects: Vec<EffectKind>) -> NodeId {
        let s = &mut app.session;
        let page = s.doc.first_page();
        let mut ops = rect_ops(
            &mut s.ids,
            page,
            Rect::new(40.0, 30.0, 160.0, 110.0),
            12.0,
            Color::WHITE,
        )
        .to_vec();
        let Operation::CreateNode { id, index, .. } = &mut ops[0] else {
            unreachable!("rect_ops opens with the create");
        };
        let id = *id;
        *index = s.doc.get(page).map_or(0, |n| n.children().len());
        ops.push(Operation::SetEffects {
            id,
            effects: effects
                .into_iter()
                .map(|k| Keyed::new(s.ids.mint_item(), Effect::new(k)))
                .collect(),
        });
        assert!(s.commit(Transaction(ops)), "the card");
        id
    }

    /// Clearing down to a masked layer alone hides its other siblings but keeps
    /// the mask below it, whose own opacity an ink mask draws with.
    /// flip: `cleared` hiding every sibling → fails at "the mask kept".
    #[test]
    fn clearing_to_a_masked_layer_keeps_its_mask() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let (mask, subject, other) = (
            card(&mut app, vec![]),
            card(&mut app, vec![]),
            card(&mut app, vec![]),
        );
        assert!(app.session.commit(Transaction(vec![Operation::SetMask {
            id: mask,
            mask: true,
        }])));
        let doc = &app.session.doc;
        let page = doc.first_page();
        let hidden = |id: NodeId| {
            cleared(doc, subject, page, true)
                .iter()
                .any(|op| matches!(op, Operation::SetOpacity { id: x, opacity } if *x == id && *opacity == 0.0))
        };
        assert!(!hidden(mask), "the mask kept");
        assert!(hidden(other), "a sibling cleared");
    }

    fn shadow(x: f64, y: f64, blur: f64) -> EffectKind {
        EffectKind::DropShadow(mastik_core::effect::Shadow {
            offset: Vec2::new(x, y),
            blur,
            ..Default::default()
        })
    }

    const SCREEN: egui::Rect = egui::Rect {
        min: egui::pos2(0.0, 0.0),
        max: egui::pos2(1200.0, 900.0),
    };

    /// The Effects card drawn for one card with its first effect's popover open.
    struct Pop {
        ctx: egui::Context,
        app: MastikApp,
        id: NodeId,
        time: f64,
    }

    impl Pop {
        fn new(kinds: Vec<EffectKind>) -> Self {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let mut app = MastikApp::headless(&ctx);
            let id = card(&mut app, kinds);
            app.session.selection.set_one(id);
            app.collapsed_panels
                .remove(&crate::panels::FoldKey::Card(crate::panels::Card::Effects));
            app.popovers.effect_menu = Some((id, 0));
            let mut pop = Self {
                ctx,
                app,
                id,
                time: 0.0,
            };
            pop.settle();
            pop
        }

        fn frame(&mut self, events: Vec<egui::Event>, shift: bool) -> egui::FullOutput {
            self.time += 0.1;
            let (app, id) = (&mut self.app, self.id);
            let modifiers = egui::Modifiers {
                shift,
                ..Default::default()
            };
            self.ctx.run_ui(
                crate::input::with_modifiers(
                    egui::RawInput {
                        time: Some(self.time),
                        screen_rect: Some(SCREEN),
                        events,
                        ..Default::default()
                    },
                    modifiers,
                ),
                |ui| {
                    ui.set_max_width(280.0);
                    app.inspector_effects(ui, &[id]);
                },
            )
        }

        fn settle(&mut self) -> egui::FullOutput {
            let mut out = self.frame(Vec::new(), false);
            for _ in 0..2 {
                out = self.frame(Vec::new(), false);
            }
            out
        }

        fn state(&self) -> TileState {
            self.ctx
                .data(|d| d.get_temp::<TileState>(state_id()))
                .expect("the tile drew")
        }

        /// Press at `from`, move to each of `path`, release there.
        fn drag(&mut self, from: egui::Pos2, path: &[egui::Pos2], shift: bool) {
            let modifiers = egui::Modifiers {
                shift,
                ..Default::default()
            };
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers,
            };
            self.frame(vec![egui::Event::PointerMoved(from)], shift);
            self.frame(vec![button(from, true)], shift);
            for p in path {
                self.frame(vec![egui::Event::PointerMoved(*p)], shift);
            }
            let last = *path.last().unwrap_or(&from);
            self.frame(vec![button(last, false)], shift);
            self.settle();
        }

        fn committed(&self) -> EffectKind {
            self.committed_at(0)
        }

        fn committed_at(&self, i: usize) -> EffectKind {
            self.app
                .session
                .doc
                .get(self.id)
                .expect("the card")
                .effects()[i]
                .kind
                .clone()
        }

        fn offset(&self) -> Vec2 {
            match self.committed() {
                EffectKind::DropShadow(s) | EffectKind::InnerShadow(s) => s.offset,
                k => panic!("not a shadow: {k:?}"),
            }
        }
    }

    /// Every text run a frame paints.
    fn runs(out: &egui::FullOutput) -> Vec<String> {
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// A throw puts the shadow's centre under the pointer, read in the layer's own
    /// space: a moved layer subtracts its place, a turned one turns the offset back.
    /// flip: `thrown` dropping `xf.inverse()` → fails at "the layer's place".
    #[test]
    fn a_throw_puts_the_shadow_centre_under_the_pointer() {
        let centre = Point::new(60.0, 40.0);
        let moved = Affine::translate((40.0, 30.0));
        let at = moved * (centre + Vec2::new(5.0, 9.0));
        assert_eq!(
            thrown(moved, centre, at, Vec2::ZERO, false),
            Vec2::new(5.0, 9.0),
            "the layer's place is taken off"
        );
        let turned = Affine::rotate(std::f64::consts::FRAC_PI_2);
        let at = turned * (centre + Vec2::new(5.0, 9.0));
        let v = thrown(turned, centre, at, Vec2::ZERO, false);
        assert_eq!(v, Vec2::new(5.0, 9.0), "a turned layer's offset is its own");
        let at = moved * (centre + Vec2::new(4.4, -2.6));
        assert_eq!(
            thrown(moved, centre, at, Vec2::ZERO, false),
            Vec2::new(4.0, -3.0),
            "whole units"
        );
    }

    /// Under Shift the axis that moved least since the press keeps the press's value.
    /// flip: `thrown` ignoring `shift` → fails at "Y held".
    #[test]
    fn shift_keeps_a_throw_on_one_axis() {
        let c = Point::ZERO;
        let from = Vec2::new(2.0, 3.0);
        let wide = thrown(Affine::IDENTITY, c, Point::new(12.0, 6.0), from, true);
        assert_eq!(wide, Vec2::new(12.0, 3.0), "Y held");
        let tall = thrown(Affine::IDENTITY, c, Point::new(4.0, 20.0), from, true);
        assert_eq!(tall, Vec2::new(2.0, 20.0), "X held");
    }

    /// A layer that fits is drawn at 100%, a big one fitted, a tiny one at 200%.
    #[test]
    fn the_tile_draws_at_real_size_when_it_can() {
        let tile = egui::vec2(248.0, TILE_H);
        assert_eq!(base_scale(tile, Size::new(120.0, 80.0)), 1.0);
        assert_eq!(base_scale(tile, Size::new(40.0, 40.0)), 1.0);
        assert_eq!(base_scale(tile, Size::new(16.0, 16.0)), MAX_UP);
        let big = base_scale(tile, Size::new(400.0, 300.0));
        let room = f64::from(TILE_H - 2.0 * FIT_AIR);
        assert!((big - room / 300.0).abs() < 1e-9, "fitted: {big}");
        let fr = Framing::new(tile, Point::new(100.0, 70.0), 0.5);
        let r = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), tile);
        let p = Point::new(140.0, 60.0);
        let back = fr.to_world(r, fr.to_tile(r, p));
        assert!((back - p).hypot() < 1e-4, "the tile maps both ways");
    }

    /// The rim's light is read counter-clockwise from the right with up positive.
    #[test]
    fn the_rim_handle_reads_the_light_s_angle() {
        let c = Point::new(10.0, 10.0);
        let at =
            |dx: f64, dy: f64, shift| rim_angle(Affine::IDENTITY, c, c + Vec2::new(dx, dy), shift);
        assert_eq!(at(0.0, -5.0, false), 90.0, "above");
        assert_eq!(at(-5.0, -5.0, false), 135.0, "upper left");
        assert_eq!(at(5.0, -1.0, true), 0.0, "Shift holds eighths");
    }

    /// Each kind's sentence, for a representative value of each.
    #[test]
    fn each_kind_says_what_it_does() {
        let said = Said::default();
        assert_eq!(
            readout(&shadow(4.0, 8.0, 16.0), said),
            "Thrown 8 down and 4 right, soft, as if lit from the upper left."
        );
        let s = mastik_core::effect::Shadow {
            offset: Vec2::new(0.0, 2.0),
            blur: 4.0,
            color: Color::from_rgba8(0, 0, 0, 77),
            ..Default::default()
        };
        assert_eq!(
            readout(&EffectKind::InnerShadow(s), said),
            "Inside the top edge, crisp, at 30%."
        );
        let blur = EffectKind::LayerBlur {
            radius: 0.0,
            ramp: Some(mastik_core::effect::BlurRamp::down(12.0)),
        };
        assert_eq!(
            readout(&blur, said),
            "Sharp at the top, blurred to 12 at the bottom, eased in and out."
        );
        let behind = EffectKind::BackgroundBlur {
            radius: 16.0,
            ramp: None,
        };
        assert_eq!(
            readout(&behind, said),
            "What is behind is blurred 16, inside the layer's outline."
        );
        let flat = Said {
            flat_behind: true,
            ..said
        };
        assert_eq!(readout(&behind, flat), "Nothing behind to blur here.");
        assert_eq!(
            readout(&EffectKind::Glass(Default::default()), said),
            "Blurred 16, frosted 10%, bent 12 deep at the edges, lit from the upper left."
        );
        let sharpen = EffectKind::Sharpen {
            amount: 0.8,
            radius: 2.0,
        };
        assert_eq!(readout(&sharpen, said), "Sharpened 80% over a radius of 2.");
        let noise = EffectKind::Noise(mastik_core::Noise {
            size: [1.0, 1.0],
            density: 0.6,
            blend: BlendMode::Overlay,
            colors: [Color::BLACK, Color::TRANSPARENT],
            multi: false,
            ..Default::default()
        });
        assert_eq!(
            readout(&noise, said),
            "One-colour grain, 1 × 1, covering 60%, blended as Overlay."
        );
        let texture = EffectKind::Texture(mastik_core::Texture {
            amount: 6.0,
            detail: 4,
            ..Default::default()
        });
        assert_eq!(
            readout(&texture, said),
            "Edges torn by 6, fine detail. Moves the outline, so a shadow takes the rough shape."
        );
        assert_eq!(
            readout(&EffectKind::Filters(Default::default()), said),
            "Changes nothing yet."
        );
        let filters = EffectKind::Filters(mastik_core::Filters {
            brightness: 1.1,
            saturation: 0.45,
            hue: 20.0,
            ..Default::default()
        });
        assert_eq!(
            readout(&filters, said),
            "Brightness 110%, saturation 45%, hue turned 20°."
        );
        let dimmed = EffectKind::Filters(mastik_core::Filters {
            brightness: 0.2,
            ..Default::default()
        });
        assert_eq!(readout(&dimmed, said), "Brightness 20%.");
        assert_eq!(
            readout(&shadow(0.0, 4.0, 0.0), said),
            "Thrown 4 down, hard-edged, as if lit from above."
        );
        assert_eq!(
            readout(&shadow(0.0, -4.0, 0.0), said),
            "Thrown 4 up, hard-edged, as if lit from below."
        );
        let turned = Said {
            turned: true,
            ..said
        };
        assert_eq!(
            readout(&shadow(0.0, 0.0, 0.0), turned),
            "Straight under the layer, a glow, hard-edged, turned with the layer."
        );
    }

    /// A half turn and a mirror carry a shadow's offset as a quarter turn does,
    /// so each counts as turned; an upright layer does not. flip: `turned`
    /// reading the off-diagonals alone → fails at "a half turn".
    #[test]
    fn a_half_turn_or_a_mirror_is_turned() {
        assert!(!turned(Affine::translate((5.0, 9.0))), "upright");
        assert!(turned(Affine::rotate(std::f64::consts::FRAC_PI_2)));
        assert!(turned(Affine::rotate(std::f64::consts::PI)), "a half turn");
        assert!(turned(Affine::FLIP_Y), "a mirror");
        assert!(turned(Affine::FLIP_X), "a mirror");
    }

    /// The row's tooltip carries every number the short summary leaves out.
    #[test]
    fn a_shadow_row_tells_its_numbers() {
        assert_eq!(
            super::super::effect_summary(&shadow(4.0, 8.0, 16.0)),
            "8 · 16"
        );
        let full = row_numbers(&shadow(4.0, 8.0, 16.0));
        assert!(full.starts_with("X 4, Y 8, blur 16, spread 0"), "{full}");
    }

    /// *Another seed* always draws a different seed.
    #[test]
    fn another_seed_is_another() {
        for seed in [0, 1, -7, i32::MAX, i32::MIN] {
            assert_ne!(another_seed(seed), seed);
        }
    }

    /// A thumbnail is drawn from the effect's value: another shadow, another
    /// picture; a background blur over the busy picture is not flat.
    /// flip: `thumb_rgba` drawing the chip without `SetEffects` → fails at "the
    /// shadow shows".
    #[test]
    fn a_thumbnail_is_drawn_from_its_effect() {
        let g = [233, 233, 236];
        let plain = thumb_rgba(&shadow(0.0, 0.0, 0.0), 40, g);
        let cast = thumb_rgba(&shadow(0.0, 8.0, 8.0), 40, g);
        assert_eq!(plain.len(), 40 * 40 * 4);
        assert_ne!(plain, cast, "the shadow shows");
        let behind = thumb_rgba(
            &EffectKind::BackgroundBlur {
                radius: 4.0,
                ramp: None,
            },
            40,
            g,
        );
        let first = &behind[..4];
        assert!(
            behind.chunks(4).any(|p| p != first),
            "the busy picture is under the chip"
        );
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("thumb-test");
        let a = thumb(&ctx, id, &shadow(0.0, 8.0, 8.0)).key;
        let again = thumb(&ctx, id, &shadow(0.0, 8.0, 8.0)).key;
        let b = thumb(&ctx, id, &shadow(0.0, 9.0, 8.0)).key;
        assert_eq!(a, again, "cached by value");
        assert_ne!(a, b, "a changed value is a new picture");
    }

    /// The edited effect at full strength and the split's *before* without it; *This
    /// one* fades the layer's others, *All* draws them whole.
    /// flip: `draw` ignoring `edited` → fails at "before and after differ".
    #[test]
    fn the_tile_draws_this_one_and_the_others() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let id = card(
            &mut app,
            vec![shadow(0.0, 20.0, 0.0), shadow(30.0, 0.0, 0.0)],
        );
        let effects = app.session.doc.get(id).expect("card").effects().to_vec();
        let scene = Scene {
            doc: &app.session.doc,
            res: &app.session.resolved,
            images: app.canvas.images(),
            subject: id,
            effects: &effects,
            index: 0,
            ground: Ground::Light,
            ground_rgb: [255, 255, 255],
            framing: Framing::new(egui::vec2(248.0, TILE_H), Point::new(100.0, 70.0), 1.0),
            px: (248, 136),
        };
        let at = |rgba: &[u8], x: u32, y: u32| rgba[((y * 248 + x) * 4) as usize];
        let after = draw(&scene, true, true);
        let before = draw(&scene, true, false);
        // The card is at x 64..184, y 28..108 in the tile. Under its bottom edge,
        // where only the first shadow lands:
        let (x, y) = (100, 118);
        assert!(at(&after, x, y) < 250, "the first shadow is drawn");
        assert_eq!(at(&before, x, y), 255, "before and after differ");
        // Right of the card, where only the second lands.
        let (x2, y2) = (200, 60);
        let all = at(&after, x2, y2);
        let faded = at(&draw(&scene, false, true), x2, y2);
        assert!(all < faded && faded < 255, "faded {faded}, whole {all}");
    }

    /// A texture tears the card's edge in the tile: the picture with it differs from
    /// the one without along the outline.
    /// flip: `draw` hiding the edited effect → fails at "torn".
    #[test]
    fn the_tile_draws_a_texture_s_torn_edge() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let torn = EffectKind::Texture(mastik_core::Texture {
            amount: 8.0,
            ..Default::default()
        });
        let id = card(&mut app, vec![torn]);
        let effects = app.session.doc.get(id).expect("card").effects().to_vec();
        let scene = Scene {
            doc: &app.session.doc,
            res: &app.session.resolved,
            images: app.canvas.images(),
            subject: id,
            effects: &effects,
            index: 0,
            // Dark: the card is white, so on a light ground a tear would not show.
            ground: Ground::Dark,
            ground_rgb: [0x2a, 0x2c, 0x31],
            framing: Framing::new(egui::vec2(248.0, TILE_H), Point::new(100.0, 70.0), 1.0),
            px: (248, 136),
        };
        let after = draw(&scene, false, true);
        let before = draw(&scene, false, false);
        let moved = after
            .chunks(4)
            .zip(before.chunks(4))
            .filter(|(a, b)| a[0].abs_diff(b[0]) > 40)
            .count();
        assert!(moved > 150, "torn: {moved} pixels changed");
    }

    /// Over the busy picture a background blur changes what shows through the card.
    /// flip: `render_stack` leaving out `pattern_ops` → fails at "blurred inside the
    /// card" (the card alone already makes the picture uneven).
    #[test]
    fn a_background_blur_blurs_the_test_picture() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let blur = EffectKind::BackgroundBlur {
            radius: 8.0,
            ramp: None,
        };
        let id = card(&mut app, vec![blur]);
        // A see-through fill, as picking the kind gives.
        let fills = mastik_core::item::keyed_by_position([Fill {
            brush: Brush::Solid(Color::from_rgba8(255, 255, 255, 60)).into(),
            visible: true,
        }]);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetFills { id, fills }]))
        );
        let effects = app.session.doc.get(id).expect("card").effects().to_vec();
        let scene = Scene {
            doc: &app.session.doc,
            res: &app.session.resolved,
            images: app.canvas.images(),
            subject: id,
            effects: &effects,
            index: 0,
            ground: Ground::Picture,
            ground_rgb: [128, 128, 128],
            framing: Framing::new(egui::vec2(248.0, TILE_H), Point::new(100.0, 70.0), 1.0),
            px: (248, 136),
        };
        let after = draw(&scene, true, true);
        let before = draw(&scene, true, false);
        let row = |rgba: &[u8], y: u32| -> Vec<u8> {
            rgba[((y * 248 + 70) * 4) as usize..((y * 248 + 180) * 4) as usize].to_vec()
        };
        let first = &before[..4];
        assert!(before.chunks(4).any(|p| p != first), "the picture is drawn");
        assert_ne!(
            row(&after, 68),
            row(&before, 68),
            "and blurred inside the card"
        );
        assert_eq!(row(&after, 5), row(&before, 5), "outside it, left alone");
    }

    /// A drag in the tile throws the shadow there: X and Y follow, and the whole
    /// gesture is one undo step. Shift keeps it on one axis.
    /// flip: the tile calling the valve only while `dragged()`, so the release
    /// never commits → fails at "where the pointer let go".
    #[test]
    fn a_drag_in_the_tile_throws_the_shadow_in_one_step() {
        let mut pop = Pop::new(vec![shadow(0.0, 0.0, 4.0)]);
        let tile = pop.state().tile;
        assert!(tile.is_positive(), "the tile drew at {tile:?}");
        let depth = pop.app.session.history.undo_depth();
        let c = tile.center();
        pop.drag(
            c,
            &[
                c + egui::vec2(3.0, 2.0),
                c + egui::vec2(6.0, 5.0),
                c + egui::vec2(10.0, 7.0),
            ],
            false,
        );
        assert_eq!(
            pop.offset(),
            Vec2::new(10.0, 7.0),
            "the shadow went where the pointer let go"
        );
        assert_eq!(pop.app.session.history.undo_depth(), depth + 1, "one step");
        pop.drag(
            c,
            &[c + egui::vec2(5.0, 1.0), c + egui::vec2(20.0, 4.0)],
            true,
        );
        assert_eq!(pop.offset(), Vec2::new(20.0, 7.0), "Shift held Y");
    }

    /// While Y is bound to a variable the handle stays put, naming the variable.
    /// flip: the tile's drag start taking the offset whatever `bound` says → fails
    /// at "held still".
    #[test]
    fn a_bound_offset_holds_the_handle_still() {
        use mastik_core::variable::{Cell, CollectionId, Mode, VarKind, Variable};
        let mut pop = Pop::new(vec![shadow(0.0, 0.0, 4.0)]);
        let ids = &mut pop.app.session.ids;
        let (mode, var) = (ids.mint_mode(), ids.mint_var());
        assert!(pop.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "Lift".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(3.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let mut effects = pop
            .app
            .session
            .doc
            .get(pop.id)
            .expect("card")
            .effects()
            .to_vec();
        effects[0].value.vars[mastik_core::EFFECT_Y] = Some(var);
        assert!(
            pop.app
                .session
                .commit(Transaction(vec![Operation::SetEffects {
                    id: pop.id,
                    effects,
                }]))
        );
        pop.settle();
        assert_eq!(
            pop.app.offset_binding(&[pop.id], 0).as_deref(),
            Some("Lift")
        );
        let c = pop.state().tile.center();
        pop.drag(
            c,
            &[c + egui::vec2(8.0, 8.0), c + egui::vec2(12.0, 9.0)],
            false,
        );
        assert_eq!(pop.offset().x, 0.0, "held still");
    }

    /// The tile and its sentence keep one place and one height: another value, a
    /// longer sentence or another kind moves nothing above the fields.
    /// flip: the readout sized to its sentence → fails at "one height".
    #[test]
    fn the_popover_keeps_one_height_above_its_fields() {
        let mut pop = Pop::new(vec![shadow(0.0, 0.0, 0.0)]);
        let field_top = |out: &egui::FullOutput| -> f32 {
            out.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::epaint::Shape::Text(t)
                        if t.galley.text() == "X"
                            || t.galley.text() == "Blur"
                            || t.galley.text() == "Radius" =>
                    {
                        Some(t.pos.y)
                    }
                    _ => None,
                })
                .fold(f32::INFINITY, f32::min)
        };
        let short = pop.settle();
        let tile = pop.state().tile;
        let top = field_top(&short);
        assert!(top.is_finite(), "the fields drew");
        let s = mastik_core::effect::Shadow {
            offset: Vec2::new(-123.0, 456.0),
            spread: 33.0,
            blur: 80.0,
            ..Default::default()
        };
        let mut effects = pop
            .app
            .session
            .doc
            .get(pop.id)
            .expect("card")
            .effects()
            .to_vec();
        effects[0].value.kind = EffectKind::DropShadow(s);
        assert!(
            pop.app
                .session
                .commit(Transaction(vec![Operation::SetEffects {
                    id: pop.id,
                    effects: effects.clone(),
                }]))
        );
        let long = pop.settle();
        assert_eq!(pop.state().tile, tile, "the tile stays put");
        assert_eq!(field_top(&long), top, "one height");
        effects[0].value.kind = EffectKind::LayerBlur {
            radius: 4.0,
            ramp: None,
        };
        assert!(
            pop.app
                .session
                .commit(Transaction(vec![Operation::SetEffects {
                    id: pop.id,
                    effects,
                }]))
        );
        let blur = pop.settle();
        assert_eq!(pop.state().tile, tile, "another kind, the same tile");
        assert!(
            runs(&blur).iter().any(|t| t == "Blurred 4 all over."),
            "the sentence is the kind's: {:?}",
            runs(&blur)
        );
    }

    /// Press and release at `at`.
    fn click(pop: &mut Pop, at: egui::Pos2) {
        pop.drag(at, &[], false);
    }

    /// *Another seed* in a noise's tile draws a new seed in one named step.
    /// flip: the tile dropping `reseed` → fails at "a new seed".
    #[test]
    fn another_seed_rerolls_the_grain_in_one_step() {
        let mut pop = Pop::new(vec![EffectKind::Noise(Default::default())]);
        let seed = |pop: &Pop| match pop.committed() {
            EffectKind::Noise(n) => n.seed,
            k => panic!("not a noise: {k:?}"),
        };
        let before = seed(&pop);
        let depth = pop.app.session.history.undo_depth();
        let tile = pop.state().tile;
        let inset = ui::TILE_INSET + ui::TOOLBAR_H / 2.0;
        click(&mut pop, tile.right_bottom() - egui::vec2(inset, inset));
        assert_eq!(seed(&pop), another_seed(before), "a new seed");
        assert_eq!(pop.app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A shadow's tile shows the crosshair over the picture, and not over the
    /// buttons in its corners.
    /// flip: the tile's cursor without `on_corner` → fails at "not over a ground cell".
    #[test]
    fn the_crosshair_stops_at_the_tile_s_buttons() {
        let mut pop = Pop::new(vec![shadow(4.0, 4.0, 6.0)]);
        let cursor_at = |pop: &mut Pop, at: egui::Pos2| {
            let mut out = pop.frame(vec![egui::Event::PointerMoved(at)], false);
            for _ in 0..3 {
                out = pop.frame(Vec::new(), false);
            }
            out.platform_output.cursor_icon
        };
        let tile = pop.state().tile;
        let middle = egui::pos2(tile.center().x - 40.0, tile.center().y);
        assert_eq!(
            cursor_at(&mut pop, middle),
            egui::CursorIcon::Crosshair,
            "fixture: the crosshair over the picture"
        );
        let cell = ground_cell(&pop, 1);
        assert_ne!(
            cursor_at(&mut pop, cell),
            egui::CursorIcon::Crosshair,
            "not over a ground cell"
        );
    }

    /// The centre of ground cell `i` of three, top right in the tile.
    fn ground_cell(pop: &Pop, i: usize) -> egui::Pos2 {
        let inner = pop.state().tile.shrink(ui::TILE_INSET);
        let gw = ui::segmented_square_w_at(3, ui::TOOLBAR_CELL_H);
        egui::pos2(
            inner.right() - gw + gw * (2 * i + 1) as f32 / 6.0,
            inner.top() + ui::TOOLBAR_H / 2.0,
        )
    }

    /// The tile's corners carry no words: no zoom chip, no scale, no ground or
    /// This one / All names. The All toggle, bottom left, flips the others to full
    /// strength and back.
    /// flip: the toggle not flipping `all` on its click → fails at "All on".
    #[test]
    fn the_corners_carry_marks_not_words() {
        let sharpen = EffectKind::Sharpen {
            amount: 0.8,
            radius: 2.0,
        };
        let mut pop = Pop::new(vec![shadow(0.0, 4.0, 4.0), sharpen]);
        pop.app.popovers.effect_menu = Some((pop.id, 1));
        let out = pop.settle();
        let words = runs(&out);
        for gone in ["400%", "100%", "Light", "Dark", "Behind", "This one", "All"] {
            assert!(!words.iter().any(|t| t == gone), "no {gone:?}: {words:?}");
        }
        assert!(!pop.state().all);
        let tile = pop.state().tile;
        let inset = ui::TILE_INSET + ui::TOOLBAR_H / 2.0;
        let toggle = egui::pos2(tile.left() + inset, tile.bottom() - inset);
        click(&mut pop, toggle);
        assert!(pop.state().all, "All on");
        click(&mut pop, toggle);
        assert!(!pop.state().all, "and off again");
    }

    /// The stripes ground draws its stripes: the light ground goes in under them.
    /// flip: `pattern_ops` making the light rect first → fails at "dark stripes".
    #[test]
    fn the_stripes_ground_shows_its_stripes() {
        let mut ids = IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let view = Rect::new(0.0, 0.0, 40.0, 20.0);
        let tx = Transaction(pattern_ops(Ground::Stripes, root, view, 1.0));
        assert!(doc.apply(&tx).is_ok(), "the pattern applies");
        let res = Resolved::rebuild(&doc);
        let vp = Viewport {
            view,
            pixel_size: (40, 20),
        };
        let (rgba, _, _) =
            VelloCpuRenderer::new().render_to_rgba(&doc, &res, &vp, &ImageStore::new(), root);
        let dark = rgba.chunks(4).filter(|p| p[3] > 200 && p[0] < 0x80).count();
        let light = rgba.chunks(4).filter(|p| p[3] > 200 && p[0] > 0xc0).count();
        assert!(dark > 200, "dark stripes: {dark}");
        assert!(light > 200, "between light ones: {light}");
    }

    /// A ground picked for a shadow leaves a background blur on Behind: each set of
    /// grounds keeps its own pick.
    /// flip: one remembered index for both sets → fails at "still on Behind".
    #[test]
    fn a_shadow_s_ground_leaves_a_blur_on_behind() {
        let blur = EffectKind::BackgroundBlur {
            radius: 8.0,
            ramp: None,
        };
        let mut pop = Pop::new(vec![shadow(0.0, 4.0, 4.0), blur]);
        pop.settle();
        let light = ground_cell(&pop, 0);
        click(&mut pop, light);
        pop.settle();
        assert_eq!(
            pop.state().drawn,
            Some(Ground::Light),
            "the fixture put the shadow on Light"
        );
        pop.app.popovers.effect_menu = Some((pop.id, 1));
        let out = pop.settle();
        assert!(
            runs(&out).iter().any(|t| t == icon::IMAGE),
            "the blur's popover is open, its Picture cell drawn: {:?}",
            runs(&out)
        );
        assert_eq!(pop.state().drawn, Some(Ground::Behind), "still on Behind");
        pop.app.popovers.effect_menu = Some((pop.id, 0));
        pop.settle();
        assert_eq!(
            pop.state().drawn,
            Some(Ground::Light),
            "the shadow keeps Light"
        );
    }

    /// The tile's picture is redrawn when a value changes and not otherwise.
    #[test]
    fn the_tile_redraws_only_for_a_change() {
        let mut pop = Pop::new(vec![shadow(0.0, 4.0, 4.0)]);
        let key = |pop: &Pop| {
            pop.ctx
                .data(|d| d.get_temp::<ui::TileImage>(state_id().with("after")))
                .expect("a picture")
                .key
        };
        let a = key(&pop);
        pop.settle();
        assert_eq!(key(&pop), a, "nothing changed");
        let mut effects = pop
            .app
            .session
            .doc
            .get(pop.id)
            .expect("card")
            .effects()
            .to_vec();
        effects[0].value.kind = shadow(0.0, 6.0, 4.0);
        assert!(
            pop.app
                .session
                .commit(Transaction(vec![Operation::SetEffects {
                    id: pop.id,
                    effects,
                }]))
        );
        pop.settle();
        assert_ne!(key(&pop), a, "a new offset, a new picture");
    }

    /// A scrub of the edited value redraws the split's *after* and leaves its
    /// *before*, which draws the edited effect hidden, as it was; a scrub of a
    /// blur's radius leaves what lies behind judged once. A picture landing
    /// redraws them all.
    /// flip: *before* keyed on the whole stack → fails at "before held";
    /// the tile keyed without `drawn_stamp` → fails at "a decode redraws".
    #[test]
    fn a_scrub_redraws_only_what_reads_the_value() {
        let sharpen = |amount| EffectKind::Sharpen {
            amount,
            radius: 2.0,
        };
        let blur = EffectKind::BackgroundBlur {
            radius: 8.0,
            ramp: None,
        };
        let mut pop = Pop::new(vec![sharpen(0.5), blur]);
        let key = |pop: &Pop, part: &str| {
            pop.ctx
                .data(|d| d.get_temp::<ui::TileImage>(state_id().with(part)))
                .expect("a picture")
                .key
        };
        let flat = |pop: &Pop| {
            pop.ctx
                .data(|d| d.get_temp::<(u64, bool)>(state_id().with("flat")))
                .expect("judged")
                .0
        };
        let (after, before) = (key(&pop, "after"), key(&pop, "before"));
        let scrub = |pop: &mut Pop, i: usize, kind: EffectKind| {
            let mut effects = pop
                .app
                .session
                .doc
                .get(pop.id)
                .expect("card")
                .effects()
                .to_vec();
            effects[i].value.kind = kind;
            let tx = Transaction(vec![Operation::SetEffects {
                id: pop.id,
                effects,
            }]);
            pop.app.session.set_preview(&tx);
            pop.settle();
        };
        scrub(&mut pop, 0, sharpen(0.9));
        assert_ne!(key(&pop, "after"), after, "after follows the value");
        assert_eq!(key(&pop, "before"), before, "before held");

        pop.app.session.clear_preview();
        pop.app.popovers.effect_menu = Some((pop.id, 1));
        pop.settle();
        let judged = flat(&pop);
        scrub(
            &mut pop,
            1,
            EffectKind::BackgroundBlur {
                radius: 20.0,
                ramp: None,
            },
        );
        assert_eq!(flat(&pop), judged, "what lies behind judged once");

        let after = key(&pop, "after");
        use mastik_core::peniko;
        let pixels = peniko::ImageData {
            data: peniko::Blob::new(std::sync::Arc::new(vec![0; 4])),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        };
        let picture = mastik_core::ImageId("p".into());
        pop.app.canvas.images_mut().adopt(&picture, pixels);
        pop.settle();
        assert_ne!(key(&pop, "after"), after, "a decode redraws");
    }

    /// A hidden layer is drawn in its tile on every ground, Behind included,
    /// since the popover edits it.
    /// flip: `render_stack` un-hiding the subject on the Light and Dark grounds
    /// alone → fails at "the hidden card's shadow".
    #[test]
    fn a_hidden_layer_is_drawn_on_behind() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let id = card(&mut app, vec![shadow(0.0, 20.0, 0.0)]);
        assert!(app.session.commit(Transaction(vec![Operation::SetVisible {
            id,
            visible: false,
        }])));
        let effects = app.session.doc.get(id).expect("card").effects().to_vec();
        let scene = Scene {
            doc: &app.session.doc,
            res: &app.session.resolved,
            images: app.canvas.images(),
            subject: id,
            effects: &effects,
            index: 0,
            ground: Ground::Behind,
            ground_rgb: [255, 255, 255],
            framing: Framing::new(egui::vec2(248.0, TILE_H), Point::new(100.0, 70.0), 1.0),
            px: (248, 136),
        };
        let after = draw(&scene, true, true);
        // Under the card's bottom edge, where its shadow lands.
        let at = |x: u32, y: u32| after[((y * 248 + x) * 4) as usize];
        assert!(at(100, 118) < 250, "the hidden card's shadow");
    }

    /// A click into a progressive blur's angle field over a hand-placed ramp and
    /// `Enter` keeps its ends: turning the ramp frames it edge to edge.
    /// flip: `ui::moved_by_hand` counting a focused field as moved → fails at
    /// "ends kept".
    #[test]
    fn a_click_through_a_hand_placed_ramps_angle_keeps_its_ends() {
        let ramp = mastik_core::effect::BlurRamp {
            end: 0.0,
            from: Point::new(0.5, 0.3),
            to: Point::new(0.5, 0.6),
            ease: Default::default(),
        };
        assert!(!ramp.is_framed(), "the fixture's ramp is placed by hand");
        let mut pop = Pop::new(vec![EffectKind::LayerBlur {
            radius: 8.0,
            ramp: Some(ramp),
        }]);
        let depth = pop.app.session.history.undo_depth();
        let out = pop.settle();
        let mut angle = None;
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape
                && t.galley.text().trim_end_matches('°') == "90"
            {
                angle = Some(t.visual_bounding_rect().center());
            }
        }
        let at = angle.expect("the angle field reads 90");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pop.frame(vec![egui::Event::PointerMoved(at), button(true)], false);
        pop.frame(vec![button(false)], false);
        pop.frame(Vec::new(), false);
        let focused = pop.ctx.memory(|m| m.focused()).is_some();
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        pop.frame(vec![enter], false);
        pop.settle();
        match pop.committed() {
            EffectKind::LayerBlur { ramp: Some(r), .. } => {
                assert_eq!((r.from, r.to), (ramp.from, ramp.to), "ends kept");
            }
            k => panic!("the fixture's blur, not {k:?}"),
        }
        assert_eq!(pop.app.session.history.undo_depth(), depth, "and no step");
        assert!(focused, "the fixture: the click reached the field");
    }
}
