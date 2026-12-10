//! The image card: the fill row's picture settings, its Adjustments, Curves and
//! Balance, the retouch brush, and the verbs that resize, turn and crop a picture.

mod adjustments;
mod balance;
mod curves;
pub(crate) mod retouch;
mod settings;
mod verbs;

pub(super) use adjustments::{AmountRow, image_amount_row};
pub(crate) use settings::{CropAspect, CropShape};

use super::FoldKey;
use super::inspector::FRAMING_NOT_KEYABLE;
use super::paint::{self, PaintSlot};
use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use crate::ui::{self, Prefix, Scrub, segment_label, segmented, value_field};
use eframe::egui;
use mastik_core::{Adjustment, Brush, NodeId, OrientOp};
use settings::fit_label;

/// The vertical pitch between every control in image editing's card — the
/// panel's own row gap.
pub(super) const IMAGE_CARD_GAP: f32 = ui::CARD_ROW_GAP;

/// Which tab of image editing's card is showing (§5.5a): framing and colour are
/// separate jobs, and stacking them makes the card too tall.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum ImageCard {
    /// How the picture sits in its frame: the mode, the crop's shape, the
    /// orientation, the scale, the rectangle's own actions, and the asset.
    #[default]
    Settings,
    /// The per-pixel adjustments, in `AdjustSection`'s folds.
    Adjustments,
    /// The master tone curve, whose ends and midtone are the Levels rows, and
    /// each channel's own curve.
    Curves,
}

impl ImageCard {
    /// Tab order, left to right.
    pub(crate) const ALL: [ImageCard; 3] = [
        ImageCard::Settings,
        ImageCard::Adjustments,
        ImageCard::Curves,
    ];

    /// The tab's label, which is also the card's heading when it is showing.
    fn title(self) -> &'static str {
        match self {
            ImageCard::Settings => "Settings",
            ImageCard::Adjustments => "Adjustments",
            ImageCard::Curves => "Curves",
        }
    }
}

/// Each adjustment section's fold, as `collapsed_panels` remembers it.
pub(crate) fn image_fold_key(section: mastik_core::AdjustSection) -> FoldKey {
    FoldKey::Other(match section {
        mastik_core::AdjustSection::Light => "Image light",
        mastik_core::AdjustSection::Colour => "Image colour",
        mastik_core::AdjustSection::Balance => "Image balance",
        mastik_core::AdjustSection::Looks => "Image looks",
    })
}

/// The adjustment folds a new session opens shut: Light is what a photograph
/// needs most often.
pub(crate) const IMAGE_FOLDED: [FoldKey; 3] = [
    FoldKey::Other("Image colour"),
    FoldKey::Other("Image balance"),
    FoldKey::Other("Image looks"),
];

/// Where the image card remembers the Settings tab's body height, which every
/// tab's body keeps so the card never changes height. Kept per kind, still or
/// `moving`, since a moving picture's body is taller by its Poster rows.
pub(super) fn image_body_h_id(moving: bool) -> egui::Id {
    egui::Id::unique(("image-card-body-h", moving))
}

/// The body height every tab keeps until the Settings tab has been drawn once and
/// measured: the Settings tab's own, held to it by
/// `every_tab_keeps_the_settings_tabs_height`, since a card opened on another tab
/// could never grow back to it.
pub(super) const IMAGE_BODY_FALLBACK_H: f32 = 409.0;

impl MastikApp {
    /// Anchors image editing's card to the image row.
    ///
    /// The mode opens the card; the row supplies the id, slot, brush and — through
    /// `ui.min_rect()` — the height to hang it at. Nothing for a non-image or mixed row.
    pub(super) fn image_card_anchor(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        slot: paint::PaintSlot,
        brush: &Brush,
        mixed: bool,
    ) {
        if mixed {
            return;
        }
        if paint::image_of(brush).is_none() {
            return;
        }
        let row = ui.min_rect();
        ui::refusing(ui, self.refusal(FRAMING_NOT_KEYABLE), |ui| {
            self.image_edit_card(ui, row, id, slot, brush);
        });
    }

    /// Image editing's card: everything about a picture that wants a control
    /// rather than a gesture (§5.5a), under two tabs in one `Area`.
    ///
    /// The mode owns it: it appears when a picture is double-clicked and goes when
    /// `Enter`, `Escape` or the ✕ beside its tabs leaves the mode. No click-away
    /// rule: a canvas click is often the next crop drag.
    #[allow(clippy::too_many_lines)]
    fn image_edit_card(
        &mut self,
        ui: &mut egui::Ui,
        row: egui::Rect,
        id: NodeId,
        slot: PaintSlot,
        brush: &Brush,
    ) {
        const MENU_W: f32 = crate::app::POPOVER_W;
        /// Every control's height.
        const CELL: f32 = ui::CONTROL_H;
        /// What a segmented track is asked for to paint [`CELL`]: `ui::segmented`
        /// pads two points either side.
        const TRACK_CELL: f32 = ui::SEGMENT_CELL_H;
        let PaintSlot::Fill(index) = slot else {
            return;
        };
        if self.edited_image() != Some((id, index)) {
            return;
        }
        let Some(img) = paint::image_of(brush).cloned() else {
            return;
        };
        // Retouching takes the card over, tabs and all, until it is done.
        if self.retouch_on(id).is_some() {
            return self.retouch_card(ui, row, id);
        }
        // A moving picture takes no adjustments, so its card is the Settings body
        // alone, under a plain head.
        let motion = self.canvas.images().motion(&img.id).cloned();
        let video = self.canvas.images().video(&img.id);
        let moving = motion.is_some() || video.is_some();
        // A rewrite in flight: a second would drop the first unlanded.
        let rewriting = self.picture_job.is_some();
        let card = match moving {
            true => ImageCard::Settings,
            false => self.image_tab,
        };
        // `Some(keep_framing)`, deferred past the card: each opens a modal file
        // dialog, which mid-`show` would block with the popover half-painted.
        let mut replace: Option<bool> = None;
        // Deferred too: Reduce opens a card, and Apply crop starts a worker.
        let (mut reduce, mut apply_crop, mut retouch) = (false, false, false);
        // Unreachable while the guard above requires `PaintSlot::Fill`; kept so a
        // future multi-selection entry cannot replace three pictures with one file.
        let replace_scoped = matches!(
            slot,
            paint::PaintSlot::Selection(..) | paint::PaintSlot::SelectionAll(..)
        );
        let ctx = ui.ctx().clone();
        let anchor = Self::popover_anchor(&ctx, row, MENU_W);
        // An `Area` does not inherit the styled card's disable, so its writes would
        // detach the style.
        let locked = !ui.is_enabled();
        let mut picked_tab: Option<ImageCard> = None;
        let mut close = false;
        let shown = egui::Area::new(egui::Id::unique(("image-edit", id)))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(&ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    let inner = ui::menu_inner_w(MENU_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    // Before the first control: egui spaces past a widget by the
                    // pitch in effect when it is placed.
                    ui.spacing_mut().item_spacing.y = IMAGE_CARD_GAP;

                    // The strip is also the card's heading, with the ✕ that leaves
                    // the mode beside it, as the colour picker's tabs have.
                    let current = ImageCard::ALL.iter().position(|c| *c == card).unwrap_or(0);
                    if moving {
                        let head = if video.is_some() { "Video" } else { "GIF" };
                        close |= ui::popover_head(ui, head);
                    } else {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = ui::TABS_CLOSE_GAP;
                            if let Some(i) = segmented(
                                ui,
                                inner - ui::CLOSE_BUTTON_W - ui::TABS_CLOSE_GAP,
                                TRACK_CELL,
                                ImageCard::ALL.len(),
                                current,
                                |p, i, r, on| segment_label(p, r, ImageCard::ALL[i].title(), on),
                            ) {
                                picked_tab = Some(ImageCard::ALL[i]);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui::close_button(ui).clicked() {
                                        close = true;
                                    }
                                },
                            );
                        });
                    }
                    // Below the strip: switching tabs and leaving the mode write
                    // nothing, so a styled fill locks only the controls that do.
                    if locked {
                        super::styles::lock(ui);
                    }
                    // Every tab's body is the Settings tab's height, measured where
                    // it is drawn: an `Area` shrinks to its content but a popup
                    // never grows back, and the card must not jump between tabs.
                    let body_top = ui.cursor().top();
                    let measured_h = ctx.data(|d| d.get_temp::<f32>(image_body_h_id(moving)));
                    let body_h = measured_h.unwrap_or(IMAGE_BODY_FALLBACK_H);

                    if card == ImageCard::Settings {
                        // Leaving Crop re-frames the picture in the box the crop left;
                        // `with_fit` seeds a rectangle on the way in so nothing moves.
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                            ui::block_eyebrow(ui, "Mode");
                            let fit = img.fit;
                            let current = mastik_core::ImageFit::ALL
                                .iter()
                                .position(|f| *f == fit)
                                .unwrap_or(0);
                            if let Some(i) = segmented(
                                ui,
                                inner,
                                TRACK_CELL,
                                mastik_core::ImageFit::ALL.len(),
                                current,
                                |p, i, r, on| {
                                    segment_label(
                                        p,
                                        r,
                                        fit_label(mastik_core::ImageFit::ALL[i]),
                                        on,
                                    )
                                },
                            ) && mastik_core::ImageFit::ALL[i] != fit
                            {
                                let frame = self.crop_seed(id, slot, brush);
                                self.write_slot(
                                    id,
                                    slot,
                                    paint::with_fit(brush, mastik_core::ImageFit::ALL[i], frame),
                                );
                            }
                        });
                        // The crop window's shape: card state, Free on a new picture.
                        let (shape, portrait) = self.crop_aspect.for_picture(&img.id);
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                            ui::block_eyebrow(ui, "Aspect");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                let mut picked: Option<(CropShape, bool)> = None;
                                ui.scope(|ui| {
                                    ui::combo_height(ui);
                                    egui::ComboBox::from_id_salt(("crop-shape", id))
                                        .icon(ui::combo_chevron)
                                        .width(inner - CELL - ui::CARD_COL_GAP)
                                        .selected_text(ui::combo_text(&shape.label(portrait)))
                                        .show_ui(ui, |ui| {
                                            ui::menu_rows(ui);
                                            for s in CropShape::ALL {
                                                // Re-picking reshapes again: the box may
                                                // have been dragged off the shape since.
                                                if ui
                                                    .selectable_label(s == shape, s.label(portrait))
                                                    .clicked()
                                                {
                                                    picked = Some((s, portrait));
                                                }
                                            }
                                        })
                                        .response
                                        .on_hover_text(
                                            "Crop to a shape — Shift on a handle holds the \
                                             shape too",
                                        );
                                });
                                let turns = shape.turns();
                                let swap = ui::field_button(
                                    ui,
                                    icon::ASPECT_TURN,
                                    CELL,
                                    ui::FieldButton::enabled_if(turns),
                                )
                                .on_hover_text(
                                    match (turns, portrait) {
                                        (false, _) => "Only a shape with two different sides turns",
                                        (true, false) => "Turn to portrait",
                                        (true, true) => "Turn to landscape",
                                    },
                                );
                                if swap.clicked() && turns {
                                    picked = Some((shape, !portrait));
                                }
                                if let Some((s, p)) = picked {
                                    self.crop_aspect = CropAspect {
                                        picture: Some(img.id.clone()),
                                        shape: s,
                                        portrait: p,
                                    };
                                    let picture = self
                                        .image_pixels(slot, brush)
                                        .map(|(w, h)| img.oriented_size(w, h));
                                    if let Some(r) = picture.and_then(|pic| s.ratio(p, pic)) {
                                        self.shape_crop(id, slot, brush, r);
                                    }
                                }
                            });
                        });
                        // The Transform card's row and glyphs, in its order; the
                        // tooltips say these move the picture, not the layer. Actions,
                        // not toggles, since `ImageOrient` composes.
                        let mut turn = None;
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                            ui::block_eyebrow(ui, "Orient");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                let bw = egui::vec2((inner - 3.0 * ui::CARD_COL_GAP) / 4.0, CELL);
                                for (glyph, clockwise, tip) in [
                                    (
                                        icon::ROTATE_LEFT,
                                        false,
                                        "Turn the picture a quarter counter-clockwise in its \
                                         frame",
                                    ),
                                    (
                                        icon::ROTATE_RIGHT,
                                        true,
                                        "Turn the picture a quarter clockwise in its frame",
                                    ),
                                ] {
                                    if ui::field_button_sized(ui, glyph, bw, ui::FieldButton::Off)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        turn = Some(clockwise);
                                    }
                                }
                                for (glyph, op, tip) in [
                                    (
                                        icon::FLIP_HORIZONTAL,
                                        OrientOp::FlipH,
                                        "Mirror the picture in its frame, left to right — \
                                         the layer itself does not move",
                                    ),
                                    (
                                        icon::FLIP_VERTICAL,
                                        OrientOp::FlipV,
                                        "Mirror the picture in its frame, top to bottom — \
                                         the layer itself does not move",
                                    ),
                                ] {
                                    if ui::field_button_sized(ui, glyph, bw, ui::FieldButton::Off)
                                        .on_hover_text(tip)
                                        .clicked()
                                    {
                                        // `reoriented` carries the crop through the same symmetry.
                                        self.write_slot(
                                            id,
                                            slot,
                                            paint::map_image(brush, |r| *r = r.reoriented(op)),
                                        );
                                    }
                                }
                            });
                        });
                        if let Some(clockwise) = turn {
                            self.turn_picture(id, slot, brush, clockwise);
                        }

                        // Scale for Crop, Tile for Tile: one measurement (local units
                        // per source pixel), read by one mode each. Dimmed rather
                        // than hidden off-mode: they are stored values.
                        let cropping = img.fit == mastik_core::ImageFit::Crop;
                        // An uncropped picture is seeded through `cover_crop`, as
                        // `paint::with_fit` and the canvas gesture do.
                        let scale = self.crop_seed(id, slot, brush).and_then(|(f, w, h)| {
                            let shown = mastik_core::ImageRef {
                                fit: mastik_core::ImageFit::Crop,
                                crop: match cropping {
                                    true => img.crop,
                                    false => img.cover_crop(f, w, h),
                                },
                                ..img.clone()
                            };
                            Some((shown.crop_scale(f, w, h)?, img.cover_scale(f, w, h)?))
                        });
                        let tiling = img.fit == mastik_core::ImageFit::Tile;
                        // Percent under the hand; the stored numbers are multipliers.
                        let mut crop_pct = scale.map_or(100.0, |(s, _)| s * 100.0);
                        let mut tile_pct = img.tile_scale * 100.0;
                        let half = egui::vec2((inner - ui::CARD_COL_GAP) / 2.0, CELL);
                        let mut fields = Vec::new();
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                            // Floor `cover_scale`: below it the crop leaves the source.
                            let floor = scale.map_or(1.0, |(_, c)| (c * 100.0).max(0.01));
                            // `cover_scale` is uncapped (a tiny icon on a big frame
                            // gives 12 000), so the ceiling must not fall below it.
                            let ceiling = floor.max(10_000.0);
                            let live = cropping && scale.is_some();
                            fields.push((
                                live,
                                "dimmed-crop-scale",
                                ui::disable_unless_why(
                                    ui,
                                    live,
                                    "Scale — only Crop zooms the picture",
                                    |ui| {
                                        value_field(
                                            ui,
                                            half,
                                            Prefix::Icon(icon::RESIZE),
                                            &mut crop_pct,
                                            // Hundredths: whole steps lurch a multiplicative scale.
                                            Scrub::fine(0.5, 2).range(floor..=ceiling),
                                            |d| d.suffix("%").custom_formatter(ui::number(2)),
                                        )
                                    },
                                )
                                .inner,
                            ));
                            fields.push((
                                tiling,
                                "dimmed-tile-scale",
                                ui::disable_unless_why(
                                    ui,
                                    tiling,
                                    "Tile — only Tile repeats the picture",
                                    |ui| {
                                        value_field(
                                            ui,
                                            half,
                                            Prefix::Icon(icon::IMAGE_TILE),
                                            &mut tile_pct,
                                            Scrub::whole(0.5).range(1.0..=10_000.0),
                                            |d| d.suffix("%").custom_formatter(ui::number(2)),
                                        )
                                    },
                                )
                                .inner,
                            ));
                        });
                        for (live, salt, resp) in fields {
                            if !live {
                                continue;
                            }
                            // Live fields only: the valve's `note_edit` would arm the chrome hide.
                            let (hint, edit) = match salt {
                                "dimmed-crop-scale" => (
                                    "Scale — how big the picture is inside the crop, \
                                     against its own pixels",
                                    paint::map_image(brush, |r| {
                                        if let Some((now, _)) = scale
                                            && crop_pct > 0.0
                                        {
                                            r.crop = mastik_core::image::crop_scaled(
                                                r.crop,
                                                now / (crop_pct / 100.0),
                                            );
                                        }
                                    }),
                                ),
                                _ => (
                                    "Tile — how big one repeat is, against the \
                                     picture's own pixels",
                                    paint::map_image(brush, |r| r.tile_scale = tile_pct / 100.0),
                                ),
                            };
                            self.valve_slot(&resp.on_hover_text(hint), id, slot, edit);
                        }

                        // The five actions together, then the readout they act on.
                        // *Embed*/*Link* and *Relink…* are absent, not dead: they wait
                        // on a linked source nothing can author.
                        let weight = self.picture_weight(&img.id);
                        let reset = self.crop_reset_tx(id, slot, brush);
                        let shaped = self.crop_aspect.for_picture(&img.id).0 != CropShape::Free;
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if ui::menu_action(
                                ui,
                                reset.is_some() || shaped,
                                icon::ARROW_COUNTER_CLOCKWISE,
                                "Reset crop",
                                &|on| {
                                    if on {
                                        "Show the whole picture again, as it was placed".into()
                                    } else {
                                        "The picture is shown whole, as it was placed".into()
                                    }
                                },
                            ) {
                                self.crop_aspect = CropAspect::default();
                                if let Some(tx) = reset.clone() {
                                    self.session.name_step("Reset crop", icon::CROP);
                                    self.commit_edit(tx);
                                }
                            }
                            // Also the repair for a missing picture's placeholder.
                            if ui::menu_action(
                                ui,
                                !replace_scoped,
                                icon::SWAP,
                                "Replace…",
                                &|on| {
                                    if on {
                                        "Pick a file to show here, keeping the framing".into()
                                    } else {
                                        "Replacing works on one layer at a time".into()
                                    }
                                },
                            ) {
                                replace = Some(true);
                            }
                            // The framing dropped, for a picture of another shape;
                            // the adjustments are kept (`replace_image_action`).
                            if ui::menu_action(
                                ui,
                                !replace_scoped,
                                icon::BROOM,
                                "Replace and reset",
                                &|on| {
                                    if on {
                                        "Pick a file and show all of it, \
                                             dropping the crop and the mode"
                                            .into()
                                    } else {
                                        "Replacing works on one layer at a time".into()
                                    }
                                },
                            ) {
                                replace = Some(false);
                            }
                            // The two that rewrite a picture's bytes: each its own
                            // undo step, run only from here.
                            const MISSING: &str =
                                "The picture's pixels are missing — replace it first";
                            let missing = !weight.embedded;
                            if ui::menu_action(
                                ui,
                                !missing && !moving && !replace_scoped && !rewriting,
                                icon::CORNERS_IN,
                                "Reduce picture…",
                                &|on| match (on, missing, moving) {
                                    (true, ..) => "Make the picture smaller in the file, \
                                                      on every layer that uses it"
                                        .into(),
                                    (false, true, _) => MISSING.into(),
                                    (false, false, true) => crate::pictures::MOVING.into(),
                                    (false, false, false) if rewriting => {
                                        crate::pictures::STILL_REWRITING.into()
                                    }
                                    (false, false, false) => {
                                        "Reducing works on one layer at a time".into()
                                    }
                                },
                            ) {
                                reduce = true;
                            }
                            let uncut = img.crop == mastik_core::image::whole_crop();
                            let why_not = if missing {
                                Some(MISSING)
                            } else if moving {
                                Some(crate::pictures::MOVING)
                            } else if uncut {
                                Some("This picture has not been cropped")
                            } else if img.fit != mastik_core::ImageFit::Crop {
                                Some(
                                    "Only Crop keeps part of the picture — switch the \
                                         mode to Crop first",
                                )
                            } else {
                                None
                            };
                            if ui::menu_action(
                                ui,
                                why_not.is_none(),
                                icon::CROP,
                                "Apply crop",
                                &|on| match (on, why_not) {
                                    (true, _) | (_, None) => "Keep only the pixels inside \
                                                                  the crop — undo brings the \
                                                                  rest back"
                                        .into(),
                                    (false, Some(why)) => why.into(),
                                },
                            ) {
                                apply_crop = true;
                            }
                            let retouch_why = self.retouch_refusal(id, index);
                            if ui::menu_action(
                                ui,
                                retouch_why.is_none(),
                                icon::BANDAIDS,
                                "Retouch picture…",
                                &|on| match (on, retouch_why) {
                                    (true, _) | (_, None) => "Heal spots and clone pixels, \
                                                              written into the picture"
                                        .into(),
                                    (false, Some(why)) => why.into(),
                                },
                            ) {
                                retouch = true;
                            }
                        });
                        if let Some(m) = &motion {
                            self.poster_rows(ui, inner, id, slot, brush, &img, m);
                        } else if let Some(v) = video {
                            self.video_poster_rows(ui, inner, id, slot, brush, &img, v);
                        }
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = ui::SECTION_LABEL_GAP;
                            ui::block_eyebrow(ui, "Asset");
                            // Two lines whatever they say, so the card keeps its height.
                            let (first, second, heavy) = weight.lines();
                            let readout = ui
                                .vertical(|ui| {
                                    ui.spacing_mut().item_spacing.y = 2.0;
                                    let line = |ui: &mut egui::Ui, text: String, ink| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(text)
                                                    .size(ui::SMALL_PT)
                                                    .color(ink),
                                            )
                                            .truncate(),
                                        );
                                    };
                                    line(ui, first, theme::text::muted());
                                    let ink = match heavy {
                                        true => theme::color::warn(),
                                        false => theme::text::faint(),
                                    };
                                    line(ui, second, ink);
                                })
                                .response;
                            ui.interact(
                                readout.rect,
                                ui.scope_id().with("weight"),
                                egui::Sense::hover(),
                            )
                            .on_hover_text(
                                "How heavy the picture is in the file, and how small it \
                                     is drawn",
                            );
                        });
                    }
                    if card == ImageCard::Settings {
                        let measured = ui.min_rect().bottom() - body_top;
                        if measured_h.is_none_or(|h| (measured - h).abs() > 0.5) {
                            ctx.data_mut(|d| {
                                d.insert_temp(image_body_h_id(moving), measured);
                            });
                        }
                    }
                    // The other tabs' bodies stop a reset row short of Settings',
                    // so their reset rows sit where Settings' last row ends.
                    let scroll_h = (body_h - IMAGE_CARD_GAP - ui::MENU_ROW_H).max(ui::MENU_ROW_H);

                    if card == ImageCard::Adjustments {
                        // Rows built from `Adjustment::ALL` under `AdjustSection`'s
                        // folds, so order and words are the model's. Percent (hue in
                        // degrees) under the hand, the model's `Adjustment::range` in
                        // the file. Past the card's height the folds scroll; the tab
                        // strip and the reset stay put. The minimum and the unshrunk
                        // height each hold the body at `scroll_h`; an `Area` hands a
                        // scroll area last frame's size, so keep both.
                        let adjusted = !img.adjust.is_default();
                        let field_w = inner - CELL - ui::CARD_COL_GAP;
                        let scrolled = egui::ScrollArea::vertical()
                            .id_salt(("image-adjust", id))
                            .min_scrolled_height(scroll_h)
                            .max_height(scroll_h)
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                for section in mastik_core::AdjustSection::ALL {
                                    let key = image_fold_key(section);
                                    let open = !self.collapsed_panels.contains(&key);
                                    let moved = section.moved(&img.adjust);
                                    if ui::fold_rule(ui, section.title(), open, moved).clicked() {
                                        if open {
                                            self.collapsed_panels.insert(key);
                                        } else {
                                            self.collapsed_panels.remove(&key);
                                        }
                                    }
                                    if !open {
                                        continue;
                                    }
                                    ui.scope(|ui| {
                                        for k in section.members() {
                                            let row = AmountRow {
                                                label: k.label(),
                                                hint: k.hint(),
                                                range: k.range(),
                                                scale: k.shown_scale(),
                                                degrees: k == Adjustment::Hue,
                                            };
                                            let (resp, v, reset) = image_amount_row(
                                                ui,
                                                field_w,
                                                &row,
                                                k.of(&img.adjust),
                                            );
                                            self.valve_slot(
                                                &resp,
                                                id,
                                                slot,
                                                paint::map_image(brush, |r| {
                                                    k.set(&mut r.adjust, v)
                                                }),
                                            );
                                            if reset {
                                                self.write_slot(
                                                    id,
                                                    slot,
                                                    paint::map_image(brush, |r| {
                                                        k.set(&mut r.adjust, 0.0)
                                                    }),
                                                );
                                            }
                                        }
                                        if section == mastik_core::AdjustSection::Balance {
                                            self.image_balance_rows(
                                                ui, id, slot, brush, &img, field_w,
                                            );
                                        }
                                        // Duotone's two ends under its slider, always drawn with
                                        // it; picking one before raising the amount is allowed.
                                        if section == mastik_core::AdjustSection::Looks {
                                            ui.horizontal(|ui| {
                                                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                                                let half = (field_w - ui::CARD_COL_GAP) / 2.0;
                                                for end in mastik_core::DuotoneEnd::BOTH {
                                                    self.slot_color_row(
                                        ui,
                                        id,
                                        PaintSlot::Duotone(index, end),
                                        egui::vec2(half, CELL),
                                        end.of(&img.adjust),
                                        false,
                                        match end {
                                            mastik_core::DuotoneEnd::Dark => {
                                                "Duotone's dark end: what black becomes"
                                            }
                                            mastik_core::DuotoneEnd::Light => {
                                                "Duotone's light end: what white becomes"
                                            }
                                        },
                                    );
                                                }
                                            });
                                        }
                                    });
                                }
                            });
                        ui::scroll_fade_top(
                            ui,
                            scrolled.inner_rect,
                            scrolled.state.clamped_offset().y,
                            color::card(),
                        );
                        ui.scope(|ui| {
                            ui.spacing_mut().item_spacing.y = 2.0;
                            if ui::menu_action(
                                ui,
                                adjusted,
                                icon::ARROW_COUNTER_CLOCKWISE,
                                "Reset adjustments",
                                &|on| match on {
                                    true => "Put every adjustment back to rest".into(),
                                    false => "Nothing on this picture is adjusted".into(),
                                },
                            ) {
                                self.write_slot(
                                    id,
                                    slot,
                                    paint::map_image(brush, |r| r.adjust.reset()),
                                );
                            }
                        });
                    }

                    if card == ImageCard::Curves {
                        self.image_curves_tab(ui, id, slot, brush, &img, scroll_h);
                    }
                });
            });
        // Each tab stands its own height, and it is kept on screen by its size.
        let menu = shown.response;
        ui::settle_size(&ctx, menu.id.with("size"), menu.rect.size());
        // No click-away and no `Escape` here: a canvas click is often the next crop
        // drag. Written after the `Area`, whose closure holds `&mut self`.
        if let Some(tab) = picked_tab {
            self.image_tab = tab;
        }
        if let Some(keep_framing) = replace {
            self.replace_image_action(id, slot, keep_framing);
        }
        if reduce {
            self.open_reduce(id, img.id.clone());
        }
        if apply_crop {
            self.apply_crop(id, index);
        }
        if retouch {
            self.begin_retouch(id, index);
        }
        // The ✕ leaves the mode as `Enter` does; the crop made stays made.
        if close {
            self.choose_tool(crate::tools::Tool::Select);
        }
    }
}
