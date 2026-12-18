//! Colour painting (chips, ramps, the picker's planes, swatches) and the conversion between
//! model colours and egui's. Like [`super::picture`], it names `mastik_core` colour types
//! (`peniko::Color`, `oklch`) on purpose: that conversion is what it is for.

use super::*;

// --- colour painting -------------------------------------------------------

/// Paint the alpha checkerboard behind a partly transparent colour.
pub fn paint_checkerboard(painter: &egui::Painter, rect: egui::Rect, cell: f32) {
    painter.rect_filled(rect, egui::CornerRadius::ZERO, egui::Color32::WHITE);
    let dark = egui::Color32::from_gray(0xd8);
    let mut y = rect.min.y;
    let mut row = 0;
    while y < rect.max.y {
        let mut x = rect.min.x + if row % 2 == 0 { 0.0 } else { cell };
        while x < rect.max.x {
            let c = egui::Rect::from_min_max(
                egui::pos2(x, y),
                egui::pos2((x + cell).min(rect.max.x), (y + cell).min(rect.max.y)),
            );
            painter.rect_filled(c, egui::CornerRadius::ZERO, dark);
            x += cell * 2.0;
        }
        y += cell;
        row += 1;
    }
}

/// [`paint_checkerboard`] with rounded corners: the same squares as one rect
/// textured with a repeating 2×2 board, which egui rounds and antialiases
/// itself. A square board under [`mask_corners`] leaves stray pixels along the
/// curve, since the mask's mesh is not antialiased.
pub fn paint_checkerboard_rounded(
    painter: &egui::Painter,
    rect: egui::Rect,
    cell: f32,
    radius: egui::CornerRadius,
) {
    let tex = checker_texture(painter.ctx());
    let uv = egui::Rect::from_min_max(
        egui::Pos2::ZERO,
        egui::pos2(rect.width() / (2.0 * cell), rect.height() / (2.0 * cell)),
    );
    painter.add(
        egui::epaint::RectShape::filled(rect, radius, egui::Color32::WHITE).with_texture(tex, uv),
    );
}

/// The 2×2 board [`paint_checkerboard_rounded`] repeats, dark first as
/// [`paint_checkerboard`] lays it, uploaded once per context.
fn checker_texture(ctx: &egui::Context) -> egui::TextureId {
    let key = egui::Id::unique("checkerboard-texture");
    // Two separate accessors: nesting them deadlocks.
    if let Some(tex) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(key)) {
        return tex.id();
    }
    let (dark, light) = (egui::Color32::from_gray(0xd8), egui::Color32::WHITE);
    let image = egui::ColorImage::new([2, 2], vec![dark, light, light, dark]);
    let tex = ctx.load_texture("checkerboard", image, egui::TextureOptions::NEAREST_REPEAT);
    let id = tex.id();
    ctx.data_mut(|d| d.insert_temp(key, tex));
    id
}

/// A colour chip painted straight onto `p`, in the Fill row's look ([`swatch`]):
/// a rounded square with [`swatch_hairline`] round it, the checkerboard under a
/// translucent colour only. For rows that draw their chip as paint; with no
/// ground to mask against (they sit on a hover wash) the checkerboard's own cells
/// are rounded at the corners instead.
pub fn paint_colour_chip(p: &egui::Painter, rect: egui::Rect, c: egui::Color32) {
    let r = colour_chip_radius(rect);
    if c.a() < 255 {
        let cell = rect.width() * 0.5;
        let r8 = r as u8;
        p.rect_filled(rect, r8, egui::Color32::WHITE);
        let dark = egui::Color32::from_gray(0xd8);
        // Two by two, the dark ones on the diagonal, rounded at their corner.
        let tl = egui::Rect::from_min_size(rect.min, egui::vec2(cell, cell));
        let br = egui::Rect::from_min_max(rect.min + egui::vec2(cell, cell), rect.max);
        p.rect_filled(
            tl,
            egui::CornerRadius {
                nw: r8,
                ..Default::default()
            },
            dark,
        );
        p.rect_filled(
            br,
            egui::CornerRadius {
                se: r8,
                ..Default::default()
            },
            dark,
        );
    }
    p.rect_filled(rect, r, c);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
}

/// The corner radius [`paint_colour_chip`] rounds a chip in `rect` by.
pub fn colour_chip_radius(rect: egui::Rect) -> f32 {
    (rect.width().min(rect.height()) * 0.25).round()
}

/// The ring round the one picked among several (a swatch row's current
/// colour, a scale's source step): 1.5pt of `accent_200` outside `rect`,
/// following its corner `radius`.
pub fn paint_chip_ring(p: &egui::Painter, rect: egui::Rect, radius: impl Into<egui::CornerRadius>) {
    p.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.5, theme::color::accent_200()),
        egui::StrokeKind::Outside,
    );
}

/// [`paint_chip_ring`] in `color::card_border`, for a group of rows marked rather
/// than chosen (the Interactions card's block picked on the canvas): the accent,
/// or any ink as bright as text, would outshout the controls inside it.
pub fn paint_quiet_ring(
    p: &egui::Painter,
    rect: egui::Rect,
    radius: impl Into<egui::CornerRadius>,
) {
    p.rect_stroke(
        rect,
        radius,
        egui::Stroke::new(1.5, theme::color::card_border()),
        egui::StrokeKind::Outside,
    );
}

/// [`paint_colour_chip`] split down the middle, `left` and `right` opaque: a
/// choice that stands for two colours at once, as the size preview's *Both*
/// grounds does.
pub fn paint_colour_chip_halved(
    p: &egui::Painter,
    rect: egui::Rect,
    left: egui::Color32,
    right: egui::Color32,
) {
    let r = (rect.width().min(rect.height()) * 0.25).round() as u8;
    let (l, rr) = rect.split_left_right_at_fraction(0.5);
    let side = |nw: u8, ne: u8, sw: u8, se: u8| egui::CornerRadius { nw, ne, sw, se };
    p.rect_filled(l, side(r, 0, r, 0), left);
    p.rect_filled(rr, side(0, r, 0, r), right);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
}

/// Paint a left-to-right ramp of `stops` across `rect` as a vertex-coloured
/// mesh. Square corners — see [`mask_corners`]. Offsets are made monotonic here: an
/// imported `<linearGradient>` with descending offsets arrives verbatim, and the
/// swatch must clamp as the canvas does (`mastik_core::image::monotonic_offset`).
pub fn paint_ramp(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, egui::Color32)]) {
    if stops.is_empty() {
        return;
    }
    if stops.len() == 1 {
        painter.rect_filled(rect, egui::CornerRadius::ZERO, stops[0].1);
        return;
    }
    painter.add(egui::Shape::mesh(ramp_mesh(rect, stops)));
}

/// [`paint_ramp`] turned a quarter: `stops` run bottom to top across `rect`, as
/// the Curves tab's output strip reads.
pub fn paint_ramp_up(painter: &egui::Painter, rect: egui::Rect, stops: &[(f32, egui::Color32)]) {
    if stops.len() < 2 {
        return paint_ramp(painter, rect, stops);
    }
    // Laid out across a box of the turned size, then each vertex turned onto `rect`.
    let across =
        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(rect.height(), rect.width()));
    let mut mesh = ramp_mesh(across, stops);
    for v in &mut mesh.vertices {
        v.pos = egui::pos2(rect.min.x + v.pos.y, rect.max.y - v.pos.x);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// The mesh [`paint_ramp`] paints, for two stops or more.
fn ramp_mesh(rect: egui::Rect, stops: &[(f32, egui::Color32)]) -> egui::Mesh {
    // A column pair per stop, with the ends extended flat to the box edges so
    // stops that start past 0 (or end before 1) hold their colour to the edge.
    fn column(mesh: &mut egui::Mesh, rect: egui::Rect, x: f32, c: egui::Color32) -> u32 {
        let i = mesh.vertices.len() as u32;
        mesh.colored_vertex(egui::pos2(x, rect.min.y), c);
        mesh.colored_vertex(egui::pos2(x, rect.max.y), c);
        i
    }
    let mut mesh = egui::Mesh::default();
    let mut prev = column(&mut mesh, rect, rect.min.x, stops[0].1);
    let mut hi = 0.0f32;
    for (off, c) in stops {
        let off = mastik_core::image::monotonic_offset(&mut hi, *off);
        let x = rect.min.x + rect.width() * off.clamp(0.0, 1.0);
        let cur = column(&mut mesh, rect, x, *c);
        mesh.add_triangle(prev, prev + 1, cur);
        mesh.add_triangle(prev + 1, cur, cur + 1);
        prev = cur;
    }
    let last = column(&mut mesh, rect, rect.max.x, stops[stops.len() - 1].1);
    mesh.add_triangle(prev, prev + 1, last);
    mesh.add_triangle(prev + 1, last, last + 1);
    mesh
}

/// Paint the saturation/value plane for `hue` (0..1): white → hue across, and
/// down to black. Square corners — see [`mask_corners`].
pub fn paint_sv_plane(painter: &egui::Painter, rect: egui::Rect, hue: f32) {
    let pure = Hsv::new(hue, 1.0, 1.0, 1.0).to_egui();
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), egui::Color32::WHITE);
    mesh.colored_vertex(rect.right_top(), pure);
    mesh.colored_vertex(rect.left_bottom(), egui::Color32::BLACK);
    mesh.colored_vertex(rect.right_bottom(), egui::Color32::BLACK);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 2, 3);
    painter.add(egui::Shape::mesh(mesh));
}

/// The colour picker's OKLCH plane at `hue` (degrees): chroma from 0 at the
/// left to [`mastik_core::oklch::MAX_CHROMA`] at the right, lightness from 1 at
/// the top to 0 at the bottom. The sRGB gamut's edge is a line in the text
/// colour, and past it the plane is darkened and hatched: those numbers exist,
/// and this screen cannot show them. Under the hatching each point shows the
/// colour a pick there is stored as, its chroma lowered into sRGB.
pub fn paint_lch_plane(painter: &egui::Painter, rect: egui::Rect, hue: f64) {
    use mastik_core::oklch::{self, Oklch};
    // Cells, each way: fine enough that the mapped colours read smooth.
    const N: u32 = 24;
    let at = |i: u32, j: u32| {
        let (tx, ty) = (i as f32 / N as f32, j as f32 / N as f32);
        egui::pos2(
            rect.left() + rect.width() * tx,
            rect.top() + rect.height() * ty,
        )
    };
    let mut mesh = egui::Mesh::default();
    for j in 0..=N {
        for i in 0..=N {
            let lch = Oklch {
                l: 1.0 - f64::from(j) / f64::from(N),
                c: oklch::MAX_CHROMA * f64::from(i) / f64::from(N),
                h: hue,
            };
            mesh.colored_vertex(at(i, j), color_to_egui(lch.to_color(1.0)));
        }
    }
    for j in 0..N {
        for i in 0..N {
            let k = j * (N + 1) + i;
            mesh.add_triangle(k, k + 1, k + N + 1);
            mesh.add_triangle(k + 1, k + N + 1, k + N + 2);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    // The edge, sampled finer than the cells so its bend stays smooth.
    const EDGE: u32 = 64;
    let edge: Vec<egui::Pos2> = (0..=EDGE)
        .map(|j| {
            let ty = j as f32 / EDGE as f32;
            let c = oklch::max_chroma(1.0 - f64::from(ty), hue);
            egui::pos2(
                rect.left() + rect.width() * (c / oklch::MAX_CHROMA) as f32,
                rect.top() + rect.height() * ty,
            )
        })
        .collect();
    // Past the edge: a wash, one quad a sample, then the hatching over it.
    let mut wash = egui::Mesh::default();
    let shade = egui::Color32::from_black_alpha(158);
    for w in edge.windows(2) {
        let k = wash.vertices.len() as u32;
        for p in [
            w[0],
            egui::pos2(rect.right(), w[0].y),
            w[1],
            egui::pos2(rect.right(), w[1].y),
        ] {
            wash.colored_vertex(p, shade);
        }
        wash.add_triangle(k, k + 1, k + 2);
        wash.add_triangle(k + 1, k + 2, k + 3);
    }
    painter.add(egui::Shape::mesh(wash));
    // Where the edge is at height `y`, between its samples.
    let edge_x = |y: f32| {
        let t = ((y - rect.top()) / rect.height()).clamp(0.0, 1.0) * EDGE as f32;
        let (j, f) = ((t.floor() as usize).min(EDGE as usize - 1), t.fract());
        edge[j].x + (edge[j + 1].x - edge[j].x) * f
    };
    // Lines at 45° every 6pt, each drawn in the runs that lie past the edge.
    const PITCH: f32 = 6.0;
    const STEP: f32 = 1.0;
    let hatch = egui::Stroke::new(2.0, egui::Color32::from_white_alpha(26));
    let clipped = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    let mut x0 = rect.left() - rect.height();
    while x0 < rect.right() {
        let mut run: Vec<egui::Pos2> = Vec::new();
        let mut y = rect.top();
        while y <= rect.bottom() + STEP {
            let p = egui::pos2(x0 + (y - rect.top()), y.min(rect.bottom()));
            if p.x >= edge_x(p.y) && p.x <= rect.right() + STEP {
                run.push(p);
            } else if run.len() > 1 {
                clipped.add(egui::Shape::line(std::mem::take(&mut run), hatch));
            } else {
                run.clear();
            }
            y += STEP;
        }
        if run.len() > 1 {
            clipped.add(egui::Shape::line(run, hatch));
        }
        x0 += PITCH;
    }
    painter.add(egui::Shape::line(
        edge,
        egui::Stroke::new(1.0, theme::color::text_a(191)),
    ));
}

/// Trim the corners of `rect` back to `radius` by painting the leftover area in
/// `bg`: egui cannot round a vertex-coloured mesh, so the ramp and SV plane are
/// drawn square and masked. Emitted as one `Mesh`, not filled polygons: a corner
/// sliver is tangent to both its edges, and egui's anti-aliased fill mitres that
/// zero-degree vertex into spikes clear of the rect.
pub fn mask_corners(painter: &egui::Painter, rect: egui::Rect, radius: f32, bg: egui::Color32) {
    painter.add(egui::Shape::mesh(corner_mask(rect, radius, bg)));
}

/// The mask geometry [`mask_corners`] paints, split out so tests can check it.
pub(super) fn corner_mask(rect: egui::Rect, radius: f32, bg: egui::Color32) -> egui::Mesh {
    let mut mesh = egui::Mesh::default();
    let r = radius.min(rect.width() * 0.5).min(rect.height() * 0.5);
    if r <= 0.0 {
        return mesh;
    }
    // Corner point, and unit vectors along its two edges.
    let corners = [
        (rect.left_top(), egui::vec2(1.0, 0.0), egui::vec2(0.0, 1.0)),
        (
            rect.right_top(),
            egui::vec2(-1.0, 0.0),
            egui::vec2(0.0, 1.0),
        ),
        (
            rect.right_bottom(),
            egui::vec2(-1.0, 0.0),
            egui::vec2(0.0, -1.0),
        ),
        (
            rect.left_bottom(),
            egui::vec2(1.0, 0.0),
            egui::vec2(0.0, -1.0),
        ),
    ];
    const STEPS: usize = 8;
    for (corner, a, b) in corners {
        let centre = corner + a * r + b * r;
        // A fan from the square corner out to the arc.
        let apex = mesh.vertices.len() as u32;
        mesh.colored_vertex(corner, bg);
        for i in 0..=STEPS {
            let t = i as f32 / STEPS as f32 * std::f32::consts::FRAC_PI_2;
            // t = 0 lands on edge `a`, t = π/2 on edge `b`.
            mesh.colored_vertex(centre - b * (r * t.cos()) - a * (r * t.sin()), bg);
            if i > 0 {
                mesh.add_triangle(apex, apex + i as u32, apex + i as u32 + 1);
            }
        }
    }
    mesh
}

/// How a [`swatch`] should render.
pub enum Swatch<'a> {
    Solid(egui::Color32),
    /// A gradient's stops, previewed as a left-to-right ramp.
    Ramp(&'a [(f32, egui::Color32)]),
    /// A mesh gradient, previewed as its four corner colours (top left, top
    /// right, bottom right, bottom left) blended across the chip.
    Mesh([egui::Color32; 4]),
    /// The paints this chip stands for do not agree on a colour: the bare
    /// checkerboard with a dash on it, [`segment_mixed`]'s mark, since a 16px chip
    /// has no room for the word "Mixed". A plausible colour would read as a claim
    /// the next click makes true.
    Mixed,
    /// An image fill's thumbnail, cut to the chip's square by [`crate::thumbs`],
    /// over the checkerboard like the rest; a pattern's shows its source.
    ///
    /// `alpha` is the brush's own `ImageSampler::alpha` ([`panels::paint::image_alpha`]
    /// reads it). It rides on the variant because the texture is shared: two layers
    /// can carry one photograph at two opacities.
    ///
    /// [`panels::paint::image_alpha`]: crate::panels::paint::image_alpha
    Picture {
        id: egui::TextureId,
        alpha: f32,
    },
}

/// The hairline every colour chip wears, drawn over its rounded boundary after
/// the corners are masked. Always on, since a chip near the row's own ground is
/// otherwise invisible and a threshold would pop as a colour is scrubbed.
/// The far end from the theme's field: white at 76/255 in the dark theme, set by
/// the black chip (grey 76 against `color::field()`'s 47), and black at the same
/// alpha in the light one, set by the white chip.
pub fn swatch_hairline() -> egui::Color32 {
    theme::color::by_theme(
        egui::Color32::from_white_alpha(76),
        egui::Color32::from_black_alpha(76),
    )
}

/// A small colour chip: checkerboard, the paint, and [`swatch_hairline`] over the
/// rounded boundary, sensed for clicks. `bg` is the ground the chip sits on,
/// painted over the leftover corners ([`mask_corners`]); the wrong one shows
/// four notches.
pub fn swatch(
    ui: &mut egui::Ui,
    box_size: f32,
    bg: egui::Color32,
    paint: Swatch<'_>,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(box_size, box_size), egui::Sense::click());
    paint_swatch(ui.painter(), rect, bg, paint);
    resp
}

/// A [`swatch`]'s ink in `rect`, unsensed: for a chip inside a larger target
/// ([`field_row_pressable`]) that must not take the row's hover.
pub fn paint_swatch(p: &egui::Painter, rect: egui::Rect, bg: egui::Color32, paint: Swatch<'_>) {
    let box_size = rect.width();
    paint_checkerboard(p, rect, box_size * 0.5);
    match paint {
        Swatch::Solid(c) => {
            p.rect_filled(rect, egui::CornerRadius::ZERO, c);
        }
        Swatch::Ramp(stops) => paint_ramp(p, rect, stops),
        Swatch::Mesh(corners) => {
            let mut mesh = egui::Mesh::default();
            for (at, c) in [
                rect.left_top(),
                rect.right_top(),
                rect.right_bottom(),
                rect.left_bottom(),
            ]
            .into_iter()
            .zip(corners)
            {
                mesh.colored_vertex(at, c);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(mesh);
        }
        Swatch::Picture { id, alpha } => {
            let tint = egui::Color32::WHITE.gamma_multiply(alpha);
            p.image(id, rect, crate::thumbs::FULL_UV, tint);
        }
        // Dark ink, to read against the checkerboard's light squares.
        Swatch::Mixed => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "–",
                egui::FontId::proportional(box_size * 0.8),
                egui::Color32::from_gray(0x50),
            );
        }
    }
    mask_corners(p, rect, 4.0, bg);
    // After the mask, or it bites pieces out of the stroke; `Inside` so the chip does not grow.
    p.rect_stroke(
        rect,
        egui::CornerRadius::same(4),
        egui::Stroke::new(1.0, swatch_hairline()),
        egui::StrokeKind::Inside,
    );
}

// --- colour conversion -----------------------------------------------------

/// sRGB straight `peniko::Color` → egui `Color32`, for *painting only*.
///
/// One way on purpose. `Color32` is premultiplied 8-bit, so a colour that comes
/// back out of it has lost its RGB triple wherever alpha is low and the picker
/// would drift the hue. Colour *values* travel as [`Hsv`] instead.
pub fn color_to_egui(c: mastik_core::peniko::Color) -> egui::Color32 {
    let k = c.components;
    egui::Color32::from_rgba_unmultiplied(
        (k[0] * 255.0).round() as u8,
        (k[1] * 255.0).round() as u8,
        (k[2] * 255.0).round() as u8,
        (k[3] * 255.0).round() as u8,
    )
}

/// Straight-alpha HSV over sRGB values, the space the hex field agrees with.
///
/// Not egui's `Hsva`, which converts through linearised light and premultiplied
/// bytes: the round trip moves the hex and destroys the colour at low alpha.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsv {
    /// Hue, 0..1.
    pub h: f32,
    /// Saturation, 0..1.
    pub s: f32,
    /// Value, 0..1.
    pub v: f32,
    /// Alpha, 0..1.
    pub a: f32,
}

impl Hsv {
    pub fn new(h: f32, s: f32, v: f32, a: f32) -> Self {
        Self { h, s, v, a }
    }

    pub fn from_color(c: mastik_core::peniko::Color) -> Self {
        let [r, g, b, a] = c.components;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let d = max - min;
        let h = if d <= f32::EPSILON {
            0.0
        } else if max == r {
            ((g - b) / d).rem_euclid(6.0) / 6.0
        } else if max == g {
            ((b - r) / d + 2.0) / 6.0
        } else {
            ((r - g) / d + 4.0) / 6.0
        };
        let s = if max <= f32::EPSILON { 0.0 } else { d / max };
        Self { h, s, v: max, a }
    }

    pub fn to_color(self) -> mastik_core::peniko::Color {
        let (h, s, v) = (
            self.h.rem_euclid(1.0) * 6.0,
            self.s.clamp(0.0, 1.0),
            self.v.clamp(0.0, 1.0),
        );
        let sector = h.floor();
        let f = h - sector;
        let (p, q, t) = (v * (1.0 - s), v * (1.0 - s * f), v * (1.0 - s * (1.0 - f)));
        let [r, g, b] = match sector as u32 % 6 {
            0 => [v, t, p],
            1 => [q, v, p],
            2 => [p, v, t],
            3 => [p, q, v],
            4 => [t, p, v],
            _ => [v, p, q],
        };
        mastik_core::peniko::Color::new([r, g, b, self.a.clamp(0.0, 1.0)])
    }

    /// The colour as egui sees it, for painting a knob or a plane corner.
    pub fn to_egui(self) -> egui::Color32 {
        color_to_egui(self.to_color())
    }
}

/// `RRGGBB` for a colour swatch label.
pub fn hex_of(c: mastik_core::peniko::Color) -> String {
    use mastik_core::words::{HexAlpha, hex};
    hex(c, HexAlpha::Never)[1..].to_uppercase()
}

#[cfg(test)]
mod swatch_hairline_tests {
    use super::*;

    /// One swatch's frame in the dark theme, plus the rect it allocated.
    fn draw(chip: egui::Color32) -> (egui::FullOutput, egui::Rect) {
        draw_in(chip, crate::theme::color::Theme::Dark)
    }

    /// One swatch's frame in `theme`, plus the rect it allocated.
    fn draw_in(
        chip: egui::Color32,
        theme: crate::theme::color::Theme,
    ) -> (egui::FullOutput, egui::Rect) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        crate::theme::apply(&ctx, theme);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut rect = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            rect = swatch(ui, 16.0, color::field(), Swatch::Solid(chip)).rect;
        });
        (out, rect)
    }

    /// The chip's hairline (the only stroked rect) and its index in the frame.
    fn hairline(out: &egui::FullOutput) -> (usize, &egui::epaint::RectShape) {
        let mut found = out
            .shapes
            .iter()
            .enumerate()
            .filter_map(|(i, c)| match &c.shape {
                egui::Shape::Rect(r) if r.stroke.width > 0.0 => Some((i, r)),
                _ => None,
            });
        let one = found.next().expect("the chip's hairline: a stroked rect");
        assert!(found.next().is_none(), "expected exactly one stroked rect");
        one
    }

    /// `top` composited over an opaque `under`, in gamma space (the GPU blends linearly).
    fn over(top: egui::Color32, under: egui::Color32) -> egui::Color32 {
        let (t, u) = (top.to_srgba_unmultiplied(), under.to_srgba_unmultiplied());
        let a = t[3] as f32 / 255.0;
        let mix = |i: usize| (t[i] as f32 * a + u[i] as f32 * (1.0 - a)).round() as u8;
        egui::Color32::from_rgb(mix(0), mix(1), mix(2))
    }

    /// The largest per-channel gap between two opaque colours, in 8-bit levels.
    fn apart(a: egui::Color32, b: egui::Color32) -> i32 {
        (0..3)
            .map(|i| {
                (a.to_srgba_unmultiplied()[i] as i32 - b.to_srgba_unmultiplied()[i] as i32).abs()
            })
            .max()
            .unwrap()
    }

    /// A chip the colour of its row stays visible in both themes: `2F2F2F` and
    /// black (which sets `MARGIN`) on the dark field, white and `F1F1F2` on the
    /// light one.
    ///
    /// flip: `from_black_alpha(76)` for the dark hairline → fails the margin on the
    /// `2F2F2F` chip; `from_white_alpha(76)` for the light one → fails on white.
    #[test]
    fn a_chip_the_colour_of_its_row_is_still_visible() {
        use crate::theme::color::Theme;
        const MARGIN: i32 = 25;
        for (theme, name, chip) in [
            (
                Theme::Dark,
                "the reported 2F2F2F",
                egui::Color32::from_rgb(0x2F, 0x2F, 0x2F),
            ),
            (Theme::Dark, "black", egui::Color32::BLACK),
            (Theme::Light, "white", egui::Color32::WHITE),
            (
                Theme::Light,
                "the light field's F1F1F2",
                egui::Color32::from_rgb(0xF1, 0xF1, 0xF2),
            ),
        ] {
            let (out, _) = draw_in(chip, theme);
            let (_, line) = hairline(&out);
            let edge = over(line.stroke.color, chip);
            assert!(
                apart(edge, color::field()) >= MARGIN,
                "{theme:?}, {name}: the chip's edge composites to {edge:?}, only {} levels \
                 from the row's own {:?} — the chip reads as a hole in the row",
                apart(edge, color::field()),
                color::field(),
            );
        }
    }

    /// The hairline is painted after the corner mask (or the mask bites it) and stays inside the chip's rect.
    #[test]
    fn the_hairline_goes_over_the_mask_and_does_not_grow_the_chip() {
        let (out, rect) = draw(egui::Color32::from_rgb(0xEB, 0x6E, 0x5A));
        let mask = out
            .shapes
            .iter()
            .position(|c| matches!(c.shape, egui::Shape::Mesh(_)))
            .expect("the corner mask");
        let (at, line) = hairline(&out);
        assert!(
            at > mask,
            "the hairline is painted at {at} and the corner mask at {mask}, \
             so the mask bites four pieces out of it"
        );
        let grew = egui::Shape::Rect(line.clone()).visual_bounding_rect();
        assert!(
            grew.min.x >= rect.min.x && grew.max.x <= rect.max.x,
            "the hairline reaches {grew:?}, outside the {rect:?} the chip allocated"
        );
    }
}

#[cfg(test)]
mod ramp_tests {
    //! The gradient chip against the gradient on the page.

    use super::*;

    /// The ramp mesh's columns, as `(x, colour)` in build order.
    fn columns(ctx: &egui::Context, stops: &[(f32, egui::Color32)]) -> Vec<(f32, egui::Color32)> {
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 20.0));
        let out = ctx.run_ui(Default::default(), |ui| {
            paint_ramp(ui.painter(), rect, stops);
        });
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Mesh(m) => Some(m),
                _ => None,
            })
            .flat_map(|m| {
                m.vertices
                    .iter()
                    .map(|v| (v.pos.x, v.color))
                    .collect::<Vec<_>>()
            })
            // Two vertices per column, top and bottom, so every second one.
            .step_by(2)
            .collect()
    }

    /// A descending stop list is clamped as the canvas clamps it (columns never walk backwards, the first stop's colour fills the box).
    ///
    /// flip: dropping the `monotonic_offset` call → fails the non-decreasing assertion (`0` after `100`).
    #[test]
    fn a_descending_ramp_is_clamped_the_way_the_canvas_clamps_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let (red, blue) = (
            egui::Color32::from_rgb(255, 0, 0),
            egui::Color32::from_rgb(0, 0, 255),
        );

        let up = columns(&ctx, &[(0.0, blue), (1.0, red)]);
        assert_eq!(up.len(), 4, "two ends plus a column per stop: {up:?}");
        assert_eq!(
            up.iter().map(|c| c.0).collect::<Vec<_>>(),
            vec![0.0, 0.0, 100.0, 100.0]
        );
        assert_eq!((up[0].1, up[3].1), (blue, red), "blue at the left: {up:?}");

        let down = columns(&ctx, &[(1.0, red), (0.0, blue)]);
        assert!(
            down.windows(2).all(|w| w[0].0 <= w[1].0 + 1e-6),
            "the columns must not walk backwards: {down:?}"
        );
        assert_eq!(
            down[0].1, red,
            "SVG corrects the second offset up to the first, so the ramp is the \
             first stop's colour across the box: {down:?}"
        );
    }
}

#[cfg(test)]
mod picture_swatch_tests {
    //! A picture chip is drawn at the brush's own alpha.

    use super::*;

    /// The vertex colour of each textured mesh a chip paints (callers assert exactly one).
    fn chip_tint(ctx: &egui::Context, alpha: f32) -> Vec<egui::Color32> {
        let out = ctx.run_ui(Default::default(), |ui| {
            // Built inside: `run_ui` takes an `FnMut` and `Swatch` is not `Copy`.
            swatch(
                ui,
                16.0,
                egui::Color32::BLACK,
                Swatch::Picture {
                    id: picture(),
                    alpha,
                },
            );
        });
        out.shapes
            .into_iter()
            .filter_map(|c| match c.shape {
                egui::Shape::Mesh(m) if m.texture_id != egui::TextureId::default() => {
                    Some(m.vertices.first().map(|v| v.color).unwrap_or_default())
                }
                _ => None,
            })
            .collect()
    }

    /// A texture id that is not the font atlas, so `chip_tint` can tell the chip's mesh from glyphs.
    fn picture() -> egui::TextureId {
        egui::TextureId::User(7)
    }

    /// A 30% picture fill draws a fainter chip than an opaque one, whose tint is the identity `WHITE`.
    #[test]
    fn a_faded_picture_chip_is_drawn_faded() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let opaque = chip_tint(&ctx, 1.0);
        assert_eq!(opaque.len(), 1, "one textured mesh, which is the picture");
        assert_eq!(
            opaque[0],
            egui::Color32::WHITE,
            "an opaque picture keeps image's identity multiplier — a chip drawn in \
             any other colour is a photograph in one hue"
        );

        let faint = chip_tint(&ctx, 0.3);
        assert_eq!(faint.len(), 1);
        assert_ne!(
            faint[0],
            egui::Color32::WHITE,
            "a 30% image fill drew an opaque chip — the defect this test is for"
        );
        assert!(
            faint[0].a() < opaque[0].a(),
            "and it has to be fainter than the opaque one, not merely different \
             ({} vs {})",
            faint[0].a(),
            opaque[0].a()
        );
    }

    /// The chip tint is a grey multiplier (r = g = b), so the picture keeps its hues.
    #[test]
    fn the_chip_tint_stays_grey_so_the_picture_keeps_its_hues() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let t = chip_tint(&ctx, 0.4)[0];
        assert_eq!(
            (t.r(), t.g()),
            (t.g(), t.b()),
            "r = g = b, or the chip is tinting the photograph rather than fading it"
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `hex_of` writes six digits and never a hash or the alpha.
    #[test]
    fn hex_of_writes_six_digits() {
        let c = mastik_core::peniko::Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x80);
        assert_eq!(hex_of(c), "6D8CD9");
    }

    /// `Color -> Hsv -> Color` is the identity at 8-bit precision, low alpha included.
    #[test]
    fn hsv_round_trips_every_colour_exactly() {
        use mastik_core::peniko::Color;
        for c in [
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0xFF),
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x40),
            Color::from_rgba8(0x6D, 0x8C, 0xD9, 0x01),
            Color::from_rgba8(0, 0, 0, 0xFF),
            Color::from_rgba8(0xFF, 0xFF, 0xFF, 0xFF),
            Color::from_rgba8(0xFF, 0, 0, 0xFF),
            Color::from_rgba8(0, 0xFF, 0, 0x80),
            Color::from_rgba8(0, 0, 0xFF, 0x80),
            Color::from_rgba8(0x80, 0x80, 0x80, 0x80),
            Color::from_rgba8(0x12, 0x34, 0x56, 0x78),
        ] {
            let back = Hsv::from_color(c).to_color();
            let (a, b) = (c.to_rgba8().to_u8_array(), back.to_rgba8().to_u8_array());
            assert_eq!(a, b, "{a:?} -> {b:?}");
        }
    }

    /// The corner mask stays inside the box it rounds (a mitred tangent vertex once spiked out).
    #[test]
    fn the_corner_mask_never_paints_outside_its_rect() {
        let rect = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(14.0, 14.0));
        let mut tess = egui::epaint::tessellator::Tessellator::new(
            1.0,
            egui::epaint::TessellationOptions::default(),
            [16, 16],
            vec![],
        );
        let mask = corner_mask(rect, 4.0, egui::Color32::RED);
        assert!(!mask.indices.is_empty(), "the mask covered nothing");

        let mut out = egui::epaint::Mesh::default();
        tess.tessellate_shape(egui::Shape::mesh(mask), &mut out);
        for v in &out.vertices {
            assert!(
                rect.distance_to_pos(v.pos) <= 0.01,
                "mask vertex {:?} escaped {rect:?}",
                v.pos
            );
        }
    }

    /// A grey keeps the hue it is given, so saturating it does not jump to red.
    #[test]
    fn a_grey_keeps_whatever_hue_it_is_given() {
        let c = Hsv::new(0.6, 0.0, 0.5, 1.0).to_color();
        assert_eq!(Hsv::from_color(c).s, 0.0);
        let saturated = Hsv::new(0.6, 1.0, 0.5, 1.0).to_color();
        assert!((Hsv::from_color(saturated).h - 0.6).abs() < 1e-5);
    }

    /// Alpha the corner mask of a `swatch` was painted at, if one was; the mask uses the ground colour.
    fn mask_alpha(out: &egui::FullOutput, bg: egui::Color32) -> Option<u8> {
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Mesh(m) => m
                .vertices
                .iter()
                .find(|v| {
                    let (a, b) = (v.color.to_srgba_unmultiplied(), bg.to_srgba_unmultiplied());
                    a[0..3] == b[0..3]
                })
                .map(|v| v.color.a()),
            _ => None,
        })
    }

    /// A dimmed row fades but its swatch's corner mask stays opaque (`set_opacity(1.0)` escapes the enclosing `multiply_opacity`).
    #[test]
    fn a_dimmed_row_fades_everything_but_the_swatch() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        let chip = egui::Color32::from_rgb(0xEB, 0x6E, 0x5A);
        let draw = |escape: bool| {
            ctx.run_ui(Default::default(), |ui| {
                ui.scope(|ui| {
                    ui.multiply_opacity(0.7);
                    ui.scope(|ui| {
                        if escape {
                            ui.set_opacity(1.0);
                        }
                        swatch(ui, 16.0, color::field(), Swatch::Solid(chip));
                    });
                });
            })
        };

        let faded = mask_alpha(&draw(false), color::field()).expect("a corner mask, faded");
        let kept = mask_alpha(&draw(true), color::field()).expect("a corner mask, escaped");
        assert!(
            faded < 255,
            "the dim did nothing, so this test proves nothing: mask alpha {faded}"
        );
        assert_eq!(
            kept, 255,
            "the swatch's corner mask must stay opaque inside a dimmed row"
        );
    }
}
