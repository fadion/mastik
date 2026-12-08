//! Avatars: a person's initials or a pattern, drawn as vector art.

use super::*;

/// How an avatar is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AvatarStyle {
    /// The record's initials, white on one of [`GROUNDS`].
    #[default]
    Initials,
    /// Three shapes from [`GROUNDS`] on another of them.
    Pattern,
}

impl AvatarStyle {
    pub fn label(self) -> &'static str {
        match self {
            AvatarStyle::Initials => "Initials",
            AvatarStyle::Pattern => "Pattern",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            AvatarStyle::Initials => "initials",
            AvatarStyle::Pattern => "pattern",
        }
    }
}

/// The eight grounds an avatar is drawn on, each at least 4.5:1 against white so
/// white initials read on any of them.
pub const GROUNDS: [Color; 8] = [
    Color::from_rgb8(0x24, 0x59, 0xC4),
    Color::from_rgb8(0x0F, 0x76, 0x6E),
    Color::from_rgb8(0x2F, 0x7A, 0x3B),
    Color::from_rgb8(0x6D, 0x3F, 0xC0),
    Color::from_rgb8(0xB0, 0x30, 0x6A),
    Color::from_rgb8(0xC0, 0x39, 0x2B),
    Color::from_rgb8(0xA8, 0x4B, 0x0A),
    Color::from_rgb8(0x47, 0x55, 0x69),
];

/// An avatar for a person, seeded by the name, so the same person always gets
/// the same picture.
#[derive(Clone, Debug, PartialEq)]
pub struct Avatar {
    pub name: String,
    pub initials: String,
    pub style: AvatarStyle,
}

impl Avatar {
    fn seed(&self) -> u64 {
        fnv1a(&self.name)
    }

    /// The ground it is drawn on.
    pub fn ground(&self) -> Color {
        GROUNDS[(self.seed() % GROUNDS.len() as u64) as usize]
    }

    /// The picture as filled paths over a `w`×`h` box, bottom first: the ground,
    /// then the initials or the pattern's shapes.
    pub fn art(&self, w: f64, h: f64) -> Vec<(BezPath, Color)> {
        let ground = self.ground();
        let mut out = vec![(Rect::new(0.0, 0.0, w, h).to_path(0.1), ground)];
        let side = w.min(h);
        match self.style {
            AvatarStyle::Initials => {
                let style = crate::TextStyle {
                    font_size: side * 0.4,
                    weight: 600,
                    ..Default::default()
                };
                let (spans, para_spans) = (Default::default(), Default::default());
                let (paragraph, block) = (Default::default(), Default::default());
                let sizing = TextSizing::Auto;
                let layout = crate::text::layout(TextRef {
                    content: &self.initials,
                    style: &style,
                    spans: &spans,
                    para_spans: &para_spans,
                    paragraph: &paragraph,
                    block: &block,
                    sizing: &sizing,
                    on_path: None,
                    on_path_flip: false,
                    on_path_offset: 0.0,
                });
                let mut ink = crate::text::outline(&layout);
                let b = ink.bounding_box();
                if b.width() > 0.0 {
                    ink.apply_affine(kurbo::Affine::translate((
                        w / 2.0 - b.center().x,
                        h / 2.0 - b.center().y,
                    )));
                    out.push((ink, Color::WHITE));
                }
            }
            AvatarStyle::Pattern => {
                let mut rng = Rng::new(&[self.seed(), 7]);
                let others: Vec<Color> = GROUNDS.into_iter().filter(|c| *c != ground).collect();
                for i in 0..3u64 {
                    let colour = others[rng.below(others.len() as u64) as usize];
                    let (cx, cy) = (
                        w * (rng.range(10, 90) as f64 / 100.0),
                        h * (rng.range(10, 90) as f64 / 100.0),
                    );
                    let r = side * (rng.range(18, 40) as f64 / 100.0);
                    let path = match (i + rng.below(3)) % 3 {
                        0 => Circle::new((cx, cy), r).to_path(0.1),
                        1 => {
                            let mut p = Rect::new(cx - r, cy - r, cx + r, cy + r).to_path(0.1);
                            let turn = rng.range(0, 90) as f64;
                            p.apply_affine(kurbo::Affine::rotate_about(
                                turn.to_radians(),
                                (cx, cy),
                            ));
                            p
                        }
                        _ => {
                            let mut p = BezPath::new();
                            p.move_to((cx, cy - r));
                            p.line_to((cx + r, cy + r * 0.8));
                            p.line_to((cx - r, cy + r * 0.8));
                            p.close_path();
                            p
                        }
                    };
                    out.push((path, colour));
                }
            }
        }
        out
    }
}
