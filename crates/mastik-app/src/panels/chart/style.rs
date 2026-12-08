//! The Chart card's look: the Style cells and their pictures, the theme cells,
//! and the chart frame's background.

use super::*;

/// A theme cell's face: the ground it picks as a swatch, *Auto* split
/// corner to corner between the light and the dark one.
pub(super) fn paint_theme_cell(p: &egui::Painter, cell: egui::Rect, theme: chart::Theme) {
    let swatch = egui::Rect::from_center_size(cell.center(), egui::Vec2::splat(THEME_SWATCH));
    let edge = egui::Stroke::new(1.0, ui::swatch_hairline());
    let ground = |dark: bool| ui::color_to_egui(chart::chrome(dark).ground);
    let round = egui::CornerRadius::same(ui::colour_chip_radius(swatch) as u8);
    match theme {
        chart::Theme::Light | chart::Theme::Dark => {
            p.rect(
                swatch,
                round,
                ground(theme == chart::Theme::Dark),
                edge,
                egui::StrokeKind::Inside,
            );
        }
        chart::Theme::Auto => {
            p.rect_filled(swatch, round, ground(false));
            let dark = vec![
                swatch.right_top(),
                swatch.right_bottom(),
                swatch.left_bottom(),
            ];
            p.add(egui::Shape::convex_polygon(
                dark,
                ground(true),
                egui::Stroke::NONE,
            ));
            p.rect_stroke(swatch, round, edge, egui::StrokeKind::Inside);
        }
    }
}

/// Chart frame `id`'s background when it is one visible solid of its own, no
/// fill style or variable: its index among the fills and its colour.
pub(super) fn own_solid(
    doc: &mastik_core::Document,
    id: NodeId,
) -> Option<(usize, mastik_core::peniko::Color)> {
    let node = doc.get(id)?;
    if node.styles().fills.is_some() {
        return None;
    }
    let mut visible = node
        .paint()
        .fills
        .iter()
        .enumerate()
        .filter(|(_, f)| f.visible);
    let (i, f) = visible.next()?;
    if visible.next().is_some() {
        return None;
    }
    match &f.brush {
        mastik_core::BrushSource::Literal(Brush::Solid(c)) => Some((i, *c)),
        _ => None,
    }
}

/// Whether `c` is the light or the dark theme's background: a background the
/// person has not chosen, which a theme pick may turn.
pub(super) fn theme_default(c: mastik_core::peniko::Color) -> bool {
    c == chart::chrome(false).ground || c == chart::chrome(true).ground
}

/// Chart frame `id`'s fills with fill `at` made solid `c`, the rest kept.
pub(super) fn fills_with(
    doc: &mastik_core::Document,
    id: NodeId,
    at: usize,
    c: mastik_core::peniko::Color,
) -> Operation {
    let mut fills = doc
        .get(id)
        .map(|n| n.paint().fills.clone())
        .unwrap_or_default();
    if let Some(f) = fills.get_mut(at) {
        f.value.brush = Brush::Solid(c).into();
    }
    Operation::SetFills { id, fills }
}

/// The device pixels a Style cell `cell_w` wide draws its picture in at `ppp`:
/// [`STYLE_PICTURE`], or smaller in its proportions to keep [`STYLE_INSET`]
/// each side. Whole pixels both ways, so the texture is never stretched.
pub(super) fn style_picture_px(cell_w: f32, ppp: f32) -> [usize; 2] {
    let w = (STYLE_PICTURE.x * ppp)
        .min((cell_w - 2.0 * STYLE_INSET) * ppp)
        .floor()
        .max(1.0);
    let h = (w * STYLE_PICTURE.y / STYLE_PICTURE.x).round().max(1.0);
    [w as usize, h as usize]
}

/// A Style cell's picture: `preset`'s drawing of `picture` in `colours` and the
/// theme's ink, rasterised at `px` with its edges on the pixel grid.
pub(super) fn style_picture(
    ctx: &egui::Context,
    picture: super::chart_picture::Picture,
    colours: &[mastik_core::peniko::Color; super::chart_picture::COLOURS],
    preset: Preset,
    px: [usize; 2],
) -> Option<egui::TextureHandle> {
    use super::chart_picture as pictures;
    let k = px[0] as f64 / STYLE_PICTURE.x as f64;
    let art = pictures::art(picture, preset, colours, &pictures::Ink::of_theme(), k);
    let rgba = mastik_render::rasterize_paths(px[0] as u32, px[1] as u32, &art)?;
    let image = egui::ColorImage::from_rgba_unmultiplied(px, &rgba);
    Some(ctx.load_texture("chart-style", image, egui::TextureOptions::LINEAR))
}

/// A Style cell: the preset's picture over its name on a [`ui::tile_ground`],
/// the lit one in the accent.
pub(super) fn style_cell(
    ui: &mut egui::Ui,
    width: f32,
    name: &str,
    picture: Option<egui::TextureId>,
    on: bool,
) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, STYLE_CELL_H), egui::Sense::click());
    let p = ui.painter();
    ui::tile_ground(p, rect, on, resp.hovered());
    // On whole device pixels, at exactly the texture's size, so no texel is
    // sampled between two pixels.
    let ppp = ui.ctx().pixels_per_point();
    let px = style_picture_px(width, ppp);
    let size = egui::vec2(px[0] as f32, px[1] as f32) / ppp;
    let snap = |v: f32| (v * ppp).round() / ppp;
    let min = egui::pos2(
        snap(rect.center().x - size.x / 2.0),
        snap(rect.top() + STYLE_TOP),
    );
    let frame = egui::Rect::from_min_size(min, size);
    if let Some(t) = picture {
        p.image(t, frame, crate::thumbs::FULL_UV, egui::Color32::WHITE);
    }
    let ink = if on {
        color::accent_200()
    } else {
        theme::text::muted()
    };
    p.text(
        egui::pos2(rect.center().x, rect.bottom() - STYLE_NAME_LIFT),
        egui::Align2::CENTER_CENTER,
        name,
        egui::FontId::proportional(ui::SMALL_PT),
        ink,
    );
    resp
}

impl MastikApp {
    /// The preset cells, each a drawing of its preset for the chart's kind; the
    /// one the options are exactly at lights.
    pub(super) fn chart_presets(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let lit = Preset::of(chart.kind, &chart.options);
        let n = Preset::ALL.len() as f32;
        let cell = (ui.available_width() - STYLE_GAP * (n - 1.0)) / n;
        let ctx = ui.ctx().clone();
        let px = style_picture_px(cell, ctx.pixels_per_point());
        if let Some(c) = self.chart_card.as_mut().filter(|c| c.id == id)
            && c.thumb_px != px
        {
            c.thumbs = Preset::ALL
                .into_iter()
                .filter_map(|p| style_picture(&ctx, c.picture, &c.colours, p, px).map(|t| (p, t)))
                .collect();
            c.thumb_px = px;
        }
        let thumbs: Vec<(Preset, egui::TextureId)> = self
            .chart_card
            .as_ref()
            .filter(|c| c.id == id)
            .map(|c| c.thumbs.iter().map(|(p, t)| (*p, t.id())).collect())
            .unwrap_or_default();
        let mut pick = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = STYLE_GAP;
            for preset in Preset::ALL {
                let picture = thumbs.iter().find(|(p, _)| *p == preset).map(|(_, t)| *t);
                if style_cell(ui, cell, preset.label(), picture, lit == Some(preset)).clicked() {
                    pick = Some(preset);
                }
            }
        });
        // Each chart takes the preset over its own options, so one already on
        // part of it still lands on all of it.
        if let Some(p) = pick {
            self.chart_each(id, chart, "Chart style", |c| {
                c.options = p.apply(c.kind, &c.options);
            });
        }
    }

    /// The theme's three cells in the picture's corner, `width` wide at the
    /// toolbar's height, each wearing the ground it picks (*Auto* both halves),
    /// as the effect popover's grounds do.
    pub(super) fn chart_theme_cells(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        chart: &Chart,
        width: f32,
    ) {
        let options = [
            (chart::Theme::Auto, "Auto theme"),
            (chart::Theme::Light, "Light theme"),
            (chart::Theme::Dark, "Dark theme"),
        ];
        let pick = ui::segmented_tipped(
            ui,
            width,
            ui::TOOLBAR_CELL_H,
            options.len(),
            lit(&options, chart.options.theme),
            |_| true,
            |i| options[i].1,
            |p, i, r, _| paint_theme_cell(p, r, options[i].0),
        );
        if let Some(i) = pick {
            self.chart_set_theme(id, chart, options[i].0);
        }
    }

    /// The theme set to `theme` on every chart the card writes, one step: the
    /// theme the unset colours are derived for, a colour of the person's own
    /// staying whatever it is. A background still at either theme's default
    /// ([`theme_default`]) turns with a pick of *Light* or *Dark* in the same
    /// step; one the person set stays.
    pub(super) fn chart_set_theme(&mut self, id: NodeId, chart: &Chart, theme: chart::Theme) {
        let mut tx = self.chart_each_tx(id, chart, |c| c.options.theme = theme);
        if theme != chart::Theme::Auto {
            let to = chart::chrome(theme == chart::Theme::Dark).ground;
            let charts: Vec<NodeId> = std::iter::once(id)
                .chain(self.chart_others.iter().copied())
                .collect();
            for c in charts {
                if let Some((at, now)) = own_solid(&self.session.doc, c)
                    && theme_default(now)
                    && now != to
                {
                    tx.0.push(fills_with(&self.session.doc, c, at, to));
                }
            }
        }
        let changes = tx.0.len() > 1
            || self
                .session
                .doc
                .get(id)
                .and_then(|n| n.chart())
                .map(|c| c.options.theme)
                != Some(theme);
        if changes {
            self.session.name_step("Chart theme", icon::CHART);
            self.commit_edit(tx);
        }
    }

    /// *Background*: the chart frame's own fill, edited where it is one colour
    /// or gradient (a single visible fill, no fill style); otherwise disabled,
    /// naming why. With no visible fill it reads *None*, and a click adds the
    /// theme's background to edit, keeping any hidden fills. The restore button
    /// puts a solid background back to the drawn theme's default.
    pub(super) fn chart_background_row(&mut self, ui: &mut egui::Ui, id: NodeId, chart: &Chart) {
        let doc = &self.session.doc;
        let Some(node) = doc.get(id) else { return };
        let fills: Vec<(usize, &mastik_core::BrushSource)> = node
            .paint()
            .fills
            .iter()
            .enumerate()
            .filter(|(_, f)| f.visible)
            .map(|(i, f)| (i, &f.brush))
            .collect();
        let style = node
            .styles()
            .fills
            .and_then(|s| doc.styles().get(s))
            .map(|s| s.name.clone());
        let why: Option<String> = match (&style, fills.as_slice()) {
            (Some(name), _) => Some(format!("The background is the style {name}")),
            (None, [_, _, ..]) => Some("The background has several fills: edit it in Fill".into()),
            (None, [(_, b)]) => match &*doc.resolve_brush(id, b) {
                Brush::Solid(_) | Brush::Gradient(_) => None,
                Brush::Image(_) => Some("The background is an image: edit it in Fill".into()),
                Brush::Pattern(_) => Some("The background is a pattern: edit it in Fill".into()),
                Brush::Mesh(_) => Some("The background is a mesh gradient: edit it in Fill".into()),
            },
            (None, []) => None,
        };
        let shown = fills
            .first()
            .map(|(_, b)| doc.resolve_brush(id, b).into_owned());
        let stops = shown.as_ref().map(super::picker::ramp).unwrap_or_default();
        let (swatch, hex) = match &shown {
            Some(Brush::Solid(c)) => (ui::Swatch::Solid(ui::color_to_egui(*c)), ui::hex_of(*c)),
            Some(Brush::Gradient(_)) => (ui::Swatch::Ramp(&stops), "Gradient".to_string()),
            Some(_) => (ui::Swatch::Mixed, String::new()),
            None => (
                ui::Swatch::Solid(egui::Color32::TRANSPARENT),
                "None".to_string(),
            ),
        };
        let slot = fills.first().map(|(i, _)| PaintSlot::Fill(*i));
        let open = self
            .doc_now
            .picker
            .as_ref()
            .is_some_and(|p| Some(p.slot) == slot && self.session.selection.ids() == [id]);
        let live = why.is_none();
        let default = chart::chrome(chart.drawn_dark()).ground;
        let restorable =
            live && fills.len() == 1 && !matches!(&shown, Some(Brush::Solid(c)) if *c == default);
        let restore_at = fills.first().map(|(i, _)| *i);
        let width = ui.available_width() - ui::CONTROL_H - ui::CARD_COL_GAP;
        let size = egui::vec2(width, ui::CONTROL_H);
        let ink = if live {
            color::text()
        } else {
            theme::text::off()
        };
        let (resp, restore) = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let (_, resp) = ui::field_row_pressable(ui, size, open, live, |ui, ground| {
                    colour_row_face(ui, ground, swatch, "Background", ink, |ui| {
                        detail_text(ui, &hex);
                    });
                });
                let restore = restore_button(
                    ui,
                    restorable,
                    (
                        "Reset to the theme's background",
                        "Already the theme's background",
                    ),
                );
                (resp, restore)
            })
            .inner;
        if let Some(why) = why {
            resp.on_hover_text(why);
            return;
        }
        if restore && let Some(i) = restore_at {
            let tx = Transaction(vec![fills_with(&self.session.doc, id, i, default)]);
            self.session.name_step("Chart background", icon::CHART);
            self.commit_edit(tx);
            return;
        }
        if !resp.clicked() {
            return;
        }
        let at = resp.rect.left_top();
        match slot {
            Some(slot) => self.open_picker(ui, id, slot, at),
            None => {
                let fill = mastik_core::Fill {
                    brush: Brush::Solid(default).into(),
                    visible: true,
                };
                // Added over any hidden fills, which stay.
                let mut fills = self
                    .session
                    .doc
                    .get(id)
                    .map(|n| n.paint().fills.clone())
                    .unwrap_or_default();
                fills.push(mastik_core::item::Keyed::new(
                    self.session.ids.mint_item(),
                    fill,
                ));
                let at_index = fills.len() - 1;
                self.session.name_step("Chart background", icon::CHART);
                self.commit_edit(Transaction(vec![Operation::SetFills { id, fills }]));
                self.open_picker(ui, id, PaintSlot::Fill(at_index), at);
            }
        }
    }
}
