//! The image card's Settings tab pieces: the Poster rows of a moving picture,
//! the Mode strip's words, the Aspect row's crop shape, and the crop seed.

use crate::app::MastikApp;
use crate::panels::paint::{self, PaintSlot};
use crate::theme::icon;
use crate::ui;
use eframe::egui;
use mastik_core::{Brush, NodeId};

/// The most frames the image card's Poster strip shows, evenly spaced: eight
/// fill the card's width at a size that still reads as a picture.
const POSTER_CELLS: usize = 8;
/// The air between the Poster strip's cells.
const POSTER_CELL_GAP: f32 = 2.0;
/// How far a Poster cell's picture sits inside its ground, so the lit ring
/// shows round it.
const POSTER_CELL_INSET: f32 = 2.0;

impl MastikApp {
    /// The image card's Poster rows for a moving picture: a strip of up to
    /// [`POSTER_CELLS`] evenly spaced frames, the poster lit, then a frame field
    /// and *First frame*. While the field is scrubbed the picture stops on the
    /// frame shown, so the person sees what they pick.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn poster_rows(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        img: &mastik_core::ImageRef,
        m: &mastik_render::images::Motion,
    ) {
        let n = m.frame_count();
        let shown = m.index_at(img.poster);
        let set_frame = |i: usize| paint::map_image(brush, |r| r.poster = m.start(i));
        let mut picked: Option<usize> = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
            ui::block_eyebrow(ui, "Poster");
            let cells = n.clamp(1, POSTER_CELLS);
            let side = (inner - POSTER_CELL_GAP * (cells - 1) as f32) / cells as f32;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = POSTER_CELL_GAP;
                for k in 0..cells {
                    let i = match cells {
                        1 => 0,
                        c => k * (n - 1) / (c - 1),
                    };
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::click());
                    ui::tile_ground(ui.painter(), rect, i == shown, resp.hovered());
                    let frame = mastik_core::ImageRef {
                        poster: m.start(i),
                        ..img.clone()
                    };
                    let edge = side - 2.0 * POSTER_CELL_INSET;
                    if let Some(tex) =
                        self.thumbs
                            .texture(ui.ctx(), self.canvas.images(), &frame, edge)
                    {
                        let at = rect.shrink(POSTER_CELL_INSET);
                        ui.painter()
                            .image(tex, at, crate::thumbs::FULL_UV, egui::Color32::WHITE);
                    }
                    let tip = format!("Frame {} — make it the poster", i + 1);
                    if resp.on_hover_text(tip).clicked() && i != shown {
                        picked = Some(i);
                    }
                }
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let half = egui::vec2((inner - ui::CARD_COL_GAP) / 2.0, ui::CONTROL_H);
                let mut number = (shown + 1) as f64;
                let of = format!("of {n}");
                let (resp, _) = ui::value_field_suffixed(
                    ui,
                    half,
                    ui::Prefix::Icon(icon::IMAGE),
                    Some(ui::Suffix {
                        text: &of,
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut number,
                    ui::Scrub::whole(0.2).range(1.0..=n as f64),
                    |d| d.custom_formatter(ui::number(0)),
                );
                if resp.dragged() || resp.has_focus() {
                    let pass = ui.ctx().cumulative_pass_nr();
                    self.poster_hold = Some((img.id.clone(), pass));
                }
                let at = (number.round().max(1.0) as usize - 1).min(n - 1);
                self.session.name_step("Poster frame", icon::IMAGE);
                let resp = resp.on_hover_text("The frame shown wherever nothing moves");
                self.valve_slot(&resp, id, slot, set_frame(at));
                let first = shown == 0;
                let button =
                    ui::label_button(ui, "First frame", half, ui::FieldButton::enabled_if(!first))
                        .on_hover_text(match first {
                            true => "The poster is already the first frame",
                            false => "Make the first frame the poster again",
                        });
                if button.clicked() && !first {
                    picked = Some(0);
                }
            });
        });
        if let Some(i) = picked {
            self.session.name_step("Poster frame", icon::IMAGE);
            self.write_slot(id, slot, set_frame(i));
        }
    }

    /// The image card's Poster rows for a video: a time field in whole seconds
    /// (its frames are too many for a strip),
    /// and *First frame*. Scrubbing holds the video on the moment shown.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn video_poster_rows(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        img: &mastik_core::ImageRef,
        v: mastik_render::images::VideoInfo,
    ) {
        let fps = v.fps.max(1.0);
        let last = ((v.length * fps).ceil() - 1.0).max(0.0) / fps;
        let at = |t: f64| {
            paint::map_image(brush, |r| {
                r.poster = ((t * fps).round() / fps).clamp(0.0, last)
            })
        };
        let mut first = false;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
            ui::block_eyebrow(ui, "Poster");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let half = egui::vec2((inner - ui::CARD_COL_GAP) / 2.0, ui::CONTROL_H);
                let mut seconds = img.poster;
                let of = format!("s of {}", crate::app::spoken_length(v.length));
                let (resp, _) = ui::value_field_suffixed(
                    ui,
                    half,
                    ui::Prefix::Icon(icon::IMAGE),
                    Some(ui::Suffix {
                        text: &of,
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut seconds,
                    // Whole seconds: a poster picked to the tenth is not a choice
                    // anyone makes, and `at` snaps the second to a frame.
                    ui::Scrub::whole(0.2).range(0.0..=last.floor()),
                    |d| d.custom_formatter(ui::number(0)),
                );
                if resp.dragged() || resp.has_focus() {
                    let pass = ui.ctx().cumulative_pass_nr();
                    self.poster_hold = Some((img.id.clone(), pass));
                }
                self.session.name_step("Poster frame", icon::IMAGE);
                let resp = resp.on_hover_text("The moment shown wherever nothing moves");
                self.valve_slot(&resp, id, slot, at(seconds.round()));
                let at_first = img.poster == 0.0;
                let button = ui::label_button(
                    ui,
                    "First frame",
                    half,
                    ui::FieldButton::enabled_if(!at_first),
                )
                .on_hover_text(match at_first {
                    true => "The poster is already the first frame",
                    false => "Make the first frame the poster again",
                });
                first = button.clicked() && !at_first;
            });
        });
        if first {
            self.session.name_step("Poster frame", icon::IMAGE);
            self.write_slot(id, slot, at(0.0));
        }
    }

    /// What `paint::with_fit` needs to seed a crop: the frame this picture is
    /// shown in, and the picture's intrinsic size.
    ///
    /// `None` where it is unknowable (no node, lost image), and for a slot spanning
    /// a selection: a write there sends one brush to every node, so seeding from
    /// the anchor would frame differently-shaped layers as the anchor.
    pub(in crate::panels) fn crop_seed(
        &self,
        id: NodeId,
        slot: paint::PaintSlot,
        brush: &Brush,
    ) -> Option<(mastik_core::kurbo::Rect, u32, u32)> {
        if matches!(
            slot,
            paint::PaintSlot::Selection(..) | paint::PaintSlot::SelectionAll(..)
        ) {
            return None;
        }
        let mastik_core::Brush::Image(img) = brush else {
            return None;
        };
        let e = self.session.doc.image(&img.image.id)?;
        let node = self.session.display_node(id)?;
        let frame =
            mastik_core::geometry::local_bounds(node.kind(), self.session.preview_text_layout(id))?;
        Some((frame, e.width, e.height))
    }
}

/// Figma's four words, deliberately: Fill and Fit are the familiar pair.
pub(super) fn fit_label(f: mastik_core::ImageFit) -> &'static str {
    match f {
        mastik_core::ImageFit::Fill => "Fill",
        mastik_core::ImageFit::Fit => "Fit",
        mastik_core::ImageFit::Crop => "Crop",
        mastik_core::ImageFit::Tile => "Tile",
    }
}

/// The shape image editing holds the crop window to, picked in the card's Aspect
/// row. Card state, not the document's: a crop's shape is already its box, so a
/// stored ratio could only disagree with it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum CropShape {
    #[default]
    Free,
    /// The picture's own shape, after its orientation.
    Original,
    Square,
    FourThree,
    ThreeTwo,
    SixteenNine,
}

impl CropShape {
    /// The dropdown's order.
    pub(crate) const ALL: [CropShape; 6] = [
        CropShape::Free,
        CropShape::Original,
        CropShape::Square,
        CropShape::FourThree,
        CropShape::ThreeTwo,
        CropShape::SixteenNine,
    ];

    /// Whether the swap button has a second shape to offer.
    pub(crate) fn turns(self) -> bool {
        matches!(
            self,
            CropShape::FourThree | CropShape::ThreeTwo | CropShape::SixteenNine
        )
    }

    /// The landscape ratio's two terms, for the shapes that have fixed ones.
    fn terms(self) -> Option<(u32, u32)> {
        match self {
            CropShape::Square => Some((1, 1)),
            CropShape::FourThree => Some((4, 3)),
            CropShape::ThreeTwo => Some((3, 2)),
            CropShape::SixteenNine => Some((16, 9)),
            CropShape::Free | CropShape::Original => None,
        }
    }

    /// The dropdown's word: `3:4` for a portrait `4:3`.
    pub(crate) fn label(self, portrait: bool) -> String {
        match (self, self.terms()) {
            (CropShape::Original, _) => "Original".into(),
            (_, Some((a, b))) if portrait && self.turns() => format!("{b}:{a}"),
            (_, Some((a, b))) => format!("{a}:{b}"),
            _ => "Free".into(),
        }
    }

    /// Width over height, or `None` for Free. `picture` is the oriented picture's
    /// size, which Original reads, so its ratio follows a turn.
    pub(crate) fn ratio(self, portrait: bool, picture: (f64, f64)) -> Option<f64> {
        let r = match (self, self.terms()) {
            (CropShape::Original, _) => {
                let (w, h) = picture;
                (w > 0.0 && h > 0.0).then(|| w / h)?
            }
            (_, Some((a, b))) => f64::from(a) / f64::from(b),
            _ => return None,
        };
        Some(if portrait && self.turns() { 1.0 / r } else { r })
    }
}

/// [`CropShape`] as the card holds it: the picture it was picked for, since a new
/// picture starts Free, and whether the swap button turned it portrait.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CropAspect {
    pub(crate) picture: Option<mastik_core::ImageId>,
    pub(crate) shape: CropShape,
    pub(crate) portrait: bool,
}

impl CropAspect {
    /// The shape in force for `picture`: Free unless it was picked for this one.
    pub(crate) fn for_picture(&self, picture: &mastik_core::ImageId) -> (CropShape, bool) {
        match self.picture.as_ref() == Some(picture) {
            true => (self.shape, self.portrait),
            false => (CropShape::Free, false),
        }
    }
}
