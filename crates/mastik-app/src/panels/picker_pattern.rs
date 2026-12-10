//! The colour picker's Pattern face: the source tiled, a live preview, and the
//! layout, gap, scale and offset. The source is picked from a list or on the
//! canvas (*Pick a layer…*), which waits while the picker stays open.

use super::paint::{PaintKind, PaintSlot};
use crate::app::MastikApp;
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use eframe::egui;
use mastik_core::pattern::{PatternLayout, PatternPaint};
use mastik_core::{Brush, NodeId};

/// What the status line says while the canvas waits for a source.
pub(crate) const PICK_SOURCE_STATUS: &str = "Click a layer to tile · Esc to cancel";

/// The height of the source list's rows, which scroll past it.
const SOURCE_LIST_H: f32 = 220.0;

/// The longest side of a source's thumbnail, in pixels at 1×.
const THUMB_PX: f32 = 96.0;

/// The narrowest a tile is drawn in the preview, in points.
const MIN_TILE_PT: f32 = 4.0;

/// The most tiles the preview draws; past it, it says why it shows none.
const MAX_PREVIEW_TILES: i32 = 4096;

/// The scale the preview draws a tile of `size` stepping `step` at in a strip
/// of `strip`: two rows and at least four across, but never a tile thinner
/// than [`MIN_TILE_PT`], so a long thin source shows fewer rows rather than a
/// grey wash of sub-pixel tiles.
fn preview_scale(
    strip: egui::Vec2,
    size: mastik_core::kurbo::Size,
    step: mastik_core::kurbo::Vec2,
) -> f32 {
    let k = (f64::from(strip.y) / (2.0 * step.y.max(size.height)))
        .min(f64::from(strip.x) / (4.0 * step.x.max(size.width)))
        .max(f64::from(MIN_TILE_PT) / size.width.min(size.height));
    if k.is_finite() && k > 0.0 {
        k as f32
    } else {
        1.0
    }
}

/// A source's thumbnail as uploaded, with what it was drawn from.
#[derive(Clone)]
struct Thumb {
    key: (NodeId, u64, [u64; 2], u32),
    texture: egui::TextureHandle,
    /// The source's world box, whose aspect the texture keeps.
    size: mastik_core::kurbo::Size,
}

impl MastikApp {
    /// The kind the picker's head lights: Pattern while a pattern waits for its
    /// first source, else `kind`.
    pub(super) fn shown_kind(&self, kind: PaintKind) -> PaintKind {
        match self.doc_now.picker.as_ref().is_some_and(|p| p.pattern_wait) {
            true => PaintKind::Pattern,
            false => kind,
        }
    }

    /// The Pattern cell picked: a pattern of the last source used in this
    /// document, or, with none, the Pattern face waiting for a source.
    pub(super) fn pick_pattern_kind(&mut self, node: NodeId, slot: PaintSlot, brush: &Brush) {
        if matches!(brush, Brush::Pattern(_)) {
            return;
        }
        match self.last_pattern_source(node) {
            Some(source) => self.write_pattern_source(node, slot, brush, source),
            None => {
                if let Some(p) = &mut self.doc_now.picker {
                    p.pattern_wait = true;
                }
            }
        }
    }

    /// Why the open picker's pattern could not tile `source`: on `node`, and on
    /// a selection's slot on every layer the write reaches, a selected group's
    /// members included (`build::paint_targets`).
    fn pattern_refusal(
        &self,
        node: NodeId,
        source: NodeId,
    ) -> Option<mastik_core::pattern::Refusal> {
        let doc = &self.session.doc;
        let selection = matches!(
            self.doc_now.picker.as_ref().map(|p| p.slot),
            Some(PaintSlot::Selection(..) | PaintSlot::SelectionAll(_))
        );
        let targets = match selection {
            true => mastik_core::build::paint_targets(doc, self.session.selection.ids()),
            false => Vec::new(),
        };
        std::iter::once(&node)
            .chain(&targets)
            .find_map(|t| mastik_core::pattern::refusal(doc, *t, source))
    }

    /// The source `node` starts on: the one the picker last tiled in this
    /// document while a fill still tiles it, else one the document tiles,
    /// either only where `node` may tile it.
    fn last_pattern_source(&self, node: NodeId) -> Option<NodeId> {
        let doc = &self.session.doc;
        let tiled: Vec<NodeId> = mastik_core::pattern::users(doc)
            .into_keys()
            .filter(|s| self.pattern_refusal(node, *s).is_none())
            .collect();
        self.session
            .last_pattern_source
            .filter(|s| tiled.contains(s))
            .or_else(|| tiled.iter().max().copied())
    }

    /// Make the slot a pattern of `source`: the pattern it holds with its source
    /// changed, or a new one at the paint's opacity.
    fn write_pattern_source(
        &mut self,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        source: NodeId,
    ) {
        let next = match brush {
            Brush::Pattern(p) => PatternPaint {
                source,
                ..p.clone()
            },
            other => {
                let mut p = PatternPaint::new(source);
                p.opacity = super::paint::alpha_of(other);
                p
            }
        };
        if let Some(p) = &mut self.doc_now.picker {
            p.pattern_wait = false;
            p.pattern_pick = false;
        }
        self.session.last_pattern_source = Some(source);
        self.write_slot(node, slot, Brush::Pattern(next));
    }

    /// Whether the canvas waits for a click on a layer for the open picker's
    /// pattern to tile.
    pub(crate) fn pattern_picking(&self) -> bool {
        self.doc_now.picker.as_ref().is_some_and(|p| p.pattern_pick)
    }

    /// Stop waiting for a source. Answers whether it was waiting.
    pub(crate) fn cancel_pattern_pick(&mut self) -> bool {
        if !self.pattern_picking() {
            return false;
        }
        if let Some(p) = &mut self.doc_now.picker {
            p.pattern_pick = false;
        }
        self.session.info("");
        true
    }

    /// The layer under `world` the open picker's pattern would tile, or why the
    /// topmost layer there cannot be tiled.
    pub(crate) fn pattern_source_at(
        &self,
        world: mastik_core::kurbo::Point,
    ) -> Option<Result<NodeId, mastik_core::pattern::Refusal>> {
        let node = self.doc_now.picker.as_ref()?.node;
        // What a click there selects: a shape in a frame is itself, a part of
        // a group or an instance is the whole, and the frame's empty part or
        // edge is the frame with everything in it.
        let top = self.pick_whole(world)?;
        Some(match self.pattern_refusal(node, top) {
            Some(r) => Err(r),
            None => Ok(top),
        })
    }

    /// A click while the canvas waits for a source: a layer that can be tiled is
    /// taken; a refused one says why.
    pub(crate) fn pattern_pick_at(&mut self, world: mastik_core::kurbo::Point) {
        let Some((node, slot)) = self.doc_now.picker.as_ref().map(|p| (p.node, p.slot)) else {
            return;
        };
        match self.pattern_source_at(world) {
            Some(Ok(source)) => {
                let Some(brush) = self.slot_brush(node, slot) else {
                    return;
                };
                self.session.info("");
                self.write_pattern_source(node, slot, &brush, source);
            }
            Some(Err(r)) => self.session.info(r.message()),
            None => {}
        }
    }

    /// Say [`PICK_SOURCE_STATUS`] again before it fades, as the blend pick's
    /// wait does, unless a refusal is being said.
    pub(crate) fn keep_pattern_pick_status(&mut self) {
        if !self.pattern_picking() {
            return;
        }
        let refusals = mastik_core::pattern::Refusal::ALL.map(|r| r.message());
        self.keep_wait_status(PICK_SOURCE_STATUS, &refusals);
    }

    /// The Pattern face, `h` tall so the picker keeps one height across faces.
    pub(super) fn pattern_face(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        w: f32,
        h: f32,
    ) {
        let top = ui.cursor().top();
        let pattern = match brush {
            Brush::Pattern(p) => Some(p.clone()),
            _ => None,
        };
        let gap = ui.spacing().item_spacing.y;
        // The preview takes what the other rows leave, as they measured when
        // last drawn: the source row and three labelled rows until then.
        let rows_id = egui::Id::unique("pattern-face-rows-h");
        let rows = ui
            .data(|d| d.get_temp::<f32>(rows_id))
            .unwrap_or(ui::CONTROL_H + 3.0 * ui::labelled_h(ui) + 4.0 * gap);
        let preview_h = (h - rows).max(24.0);

        self.pattern_source_combo(ui, node, slot, brush, pattern.as_ref(), w);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(w, preview_h), egui::Sense::hover());
        self.pattern_preview(ui, rect, pattern.as_ref());

        ui::disable_unless(ui, pattern.is_some(), |ui| {
            let p = pattern.clone().unwrap_or_else(|| PatternPaint::new(node));
            self.pattern_controls(ui, node, slot, &p, pattern.is_some());
        });
        let used = ui.min_rect().bottom() - top;
        ui.data_mut(|d| d.insert_temp(rows_id, used - preview_h));
    }

    /// The source dropdown: the sources this document already tiles, then its
    /// components, then *Pick a layer…*, which arms the canvas.
    fn pattern_source_combo(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        brush: &Brush,
        pattern: Option<&PatternPaint>,
        w: f32,
    ) {
        let doc = &self.session.doc;
        let shown = match pattern {
            Some(p) => match doc.get(p.source) {
                Some(_) => crate::private::layer(doc, p.source).into_owned(),
                None => "Missing".to_owned(),
            },
            None => "Pick a source…".to_owned(),
        };
        let used: Vec<NodeId> = {
            let mut v: Vec<NodeId> = mastik_core::pattern::users(doc).into_keys().collect();
            v.retain(|s| doc.get(*s).is_some());
            v.sort_by_key(|s| crate::private::layer(doc, *s).to_lowercase());
            v
        };
        let mut mains: Vec<NodeId> = doc
            .node_ids()
            .filter(|id| doc.get(*id).is_some_and(|n| n.component()) && !doc.in_vault(*id))
            .filter(|id| !used.contains(id))
            .collect();
        mains.sort_by_key(|s| crate::private::layer(doc, *s).to_lowercase());
        let mut pick: Option<NodeId> = None;
        let mut arm = false;
        ui::combo_height(ui);
        let combo = egui::ComboBox::from_id_salt(("pattern-source", node, slot_key(slot)))
            .icon(ui::combo_chevron)
            .width(w)
            .truncate()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .height(SOURCE_LIST_H + 40.0)
            .selected_text(ui::combo_text(&shown));
        let resp = combo.show_ui(ui, |ui| {
            ui::menu_rows(ui);
            ui.spacing_mut().item_spacing.y = 3.0;
            let doc = &self.session.doc;
            // The list cannot change while it is open, so it is sized to what it
            // holds, scrolling past `SOURCE_LIST_H`.
            egui::ScrollArea::vertical()
                .max_height(SOURCE_LIST_H)
                .show(ui, |ui| {
                    let groups = [("Used as patterns", &used), ("This document", &mains)];
                    let mut any = false;
                    for (heading, ids) in groups {
                        if ids.is_empty() {
                            continue;
                        }
                        any = true;
                        ui::menu_eyebrow(ui, heading);
                        for id in ids.iter().copied() {
                            let refused = self.pattern_refusal(node, id);
                            let on = pattern.is_some_and(|p| p.source == id);
                            let name = crate::private::layer(doc, id).into_owned();
                            let glyph = doc
                                .get(id)
                                .map(|n| crate::ui::kind_glyph(n.kind()).0)
                                .unwrap_or(icon::SQUARE);
                            let row = ui::MenuRow::new(glyph, &name)
                                .selected(on)
                                .enabled(refused.is_none());
                            let r = ui::menu_row(ui, row, ui::MENU_ROW_H);
                            match refused {
                                Some(why) => {
                                    r.on_disabled_hover_text(why.message());
                                }
                                None if r.clicked() => {
                                    pick = Some(id);
                                    ui.close();
                                }
                                None => {}
                            }
                        }
                    }
                    if any {
                        ui::menu_sep(ui);
                    }
                    let row = ui::MenuRow::new(icon::CROSSHAIR, "Pick a layer…");
                    if ui::menu_row(ui, row, ui::MENU_ROW_H)
                        .on_hover_text("Click a layer on the canvas to tile it")
                        .clicked()
                    {
                        arm = true;
                        ui.close();
                    }
                });
        });
        let missing = pattern.is_some_and(|p| self.session.doc.get(p.source).is_none());
        if missing {
            resp.response
                .on_hover_text("The source was deleted. Pick another to draw again");
        }
        if let Some(source) = pick {
            self.write_pattern_source(node, slot, brush, source);
        }
        if arm && let Some(p) = &mut self.doc_now.picker {
            p.pattern_pick = true;
            self.session.info(PICK_SOURCE_STATUS);
        }
    }

    /// The pattern's rhythm at the face's width: the source's thumbnail tiled as
    /// the pattern lays it out, at a density of its own, a checkerboard behind.
    fn pattern_preview(&mut self, ui: &egui::Ui, rect: egui::Rect, pattern: Option<&PatternPaint>) {
        let p = ui.painter_at(rect);
        ui::paint_checkerboard(&p, rect, 6.0);
        let thumb = pattern.and_then(|pat| self.pattern_thumb(ui.ctx(), pat.source));
        if let (Some(pat), Some(t)) = (pattern, thumb) {
            // The pattern's rhythm, not its size, which the canvas shows: tiles
            // drawn so two rows and at least four across fill the strip whatever
            // the scale, so the gaps and the offset read as they change. An
            // overlap is measured by the tile, so it never blows the tile up.
            let size = t.size * pat.scale;
            let step = pat.step(size);
            let k = preview_scale(rect.size(), size, step);
            let tile = egui::vec2(size.width as f32, size.height as f32) * k;
            let step = egui::vec2(step.x as f32, step.y as f32) * k;
            let shift = match pat.layout {
                PatternLayout::Grid => 0.0,
                PatternLayout::OffsetRows { offset } => offset.rem_euclid(1.0) as f32 * step.x,
            };
            let tint = egui::Color32::WHITE.gamma_multiply(pat.opacity.clamp(0.0, 1.0));
            let rows = (rect.height() / step.y).ceil() as i32 + 1;
            let cols = (rect.width() / step.x).ceil() as i32 + 2;
            if rows.saturating_mul(cols) > MAX_PREVIEW_TILES {
                p.text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "Too dense to preview",
                    egui::FontId::proportional(ui::SMALL_PT),
                    theme::text::faint(),
                );
            } else {
                for r in 0..rows {
                    let dx = if r % 2 == 1 { shift } else { 0.0 };
                    for c in -1..cols {
                        let at = rect.min + egui::vec2(c as f32 * step.x + dx, r as f32 * step.y);
                        p.image(
                            t.texture.id(),
                            egui::Rect::from_min_size(at, tile),
                            crate::thumbs::FULL_UV,
                            tint,
                        );
                    }
                }
            }
        } else {
            let text = match pattern {
                Some(_) => "The source was deleted",
                None => "Pick a layer to tile",
            };
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                text,
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::faint(),
            );
        }
        ui::mask_corners(&p, rect, f32::from(ui::BUTTON_R), theme::color::card());
        // A picture well's hairline, so the edge holds where the tiles leave gaps.
        p.rect_stroke(
            rect,
            egui::CornerRadius::same(ui::BUTTON_R),
            egui::Stroke::new(1.0, theme::color::field_border()),
            egui::StrokeKind::Inside,
        );
    }

    /// A pattern source's thumbnail texture, for a fill row's swatch.
    pub(crate) fn pattern_swatch(
        &mut self,
        ctx: &egui::Context,
        source: NodeId,
    ) -> Option<egui::TextureId> {
        self.pattern_thumb(ctx, source).map(|t| t.texture.id())
    }

    /// The source drawn small, uploaded again when the document or what it is
    /// drawn with changes ([`MastikApp::drawn_stamp`]).
    fn pattern_thumb(&mut self, ctx: &egui::Context, source: NodeId) -> Option<Thumb> {
        let stamp = self.drawn_stamp();
        let doc = &self.session.doc;
        let res = &self.session.resolved;
        let world = mastik_core::pattern::tile_box(doc, res, source)?;
        let ppp = ctx.pixels_per_point();
        let px = (THUMB_PX * ppp).round() as u32;
        let key = (source, self.session.revision(), stamp, px);
        let id = egui::Id::unique(("pattern-thumb", source));
        if let Some(t) = ctx
            .data(|d| d.get_temp::<Thumb>(id))
            .filter(|t| t.key == key)
        {
            return Some(t);
        }
        let scale = f64::from(px) / world.width().max(world.height());
        let (w, h) = (
            ((world.width() * scale).ceil() as u32).max(1),
            ((world.height() * scale).ceil() as u32).max(1),
        );
        let vp = mastik_render::Viewport {
            view: world,
            pixel_size: (w, h),
        };
        // Drawn as it tiles: shown even while hidden on its page, and without a
        // frame's fill its exports leave out.
        let mut ops = vec![mastik_core::Operation::SetVisible {
            id: source,
            visible: true,
        }];
        ops.extend(mastik_export::plan::strip_fills(doc, &[source]));
        let shown = mastik_core::Transaction(ops);
        let ov =
            mastik_render::RenderOverrides::from_transaction(doc, res, &shown).unwrap_or_default();
        let (rgba, w, h) = mastik_render::VelloCpuRenderer::new().render_subtrees_with(
            doc,
            res,
            &vp,
            self.canvas.images(),
            &[source],
            &ov,
        );
        let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
        let texture = ctx.load_texture("pattern-thumb", image, egui::TextureOptions::LINEAR);
        let t = Thumb {
            key,
            texture,
            size: world.size(),
        };
        ctx.data_mut(|d| d.insert_temp(id, t.clone()));
        Some(t)
    }

    /// Layout, the gaps, scale and offset.
    fn pattern_controls(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        p: &PatternPaint,
        live: bool,
    ) {
        let offset_rows = matches!(p.layout, PatternLayout::OffsetRows { .. });
        let mut write = None;
        ui::labelled(ui, "Layout", |ui| {
            let picked = ui::segmented(
                ui,
                ui.available_width(),
                ui::SEGMENT_CELL_H,
                2,
                usize::from(offset_rows),
                |painter, i, rect, on| {
                    ui::segment_label(painter, rect, ["Grid", "Offset rows"][i], on)
                },
            );
            if live && let Some(i) = picked.filter(|i| *i != usize::from(offset_rows)) {
                let mut next = p.clone();
                next.layout = match i {
                    0 => PatternLayout::Grid,
                    _ => PatternLayout::OffsetRows { offset: 0.5 },
                };
                write = Some(next);
            }
        });
        let mut gaps = [p.gap.x, p.gap.y];
        crate::cards::repeat::pair(ui, |ui, left| {
            let (label, axis, glyph, tip) = match left {
                true => (
                    "Gap across",
                    0,
                    icon::ARROWS_OUT_LINE_HORIZONTAL,
                    "Between one tile and the next; negative overlaps",
                ),
                false => (
                    "Gap down",
                    1,
                    icon::ARROWS_OUT_LINE_VERTICAL,
                    "Between one row and the next; negative overlaps",
                ),
            };
            ui::labelled(ui, label, |ui| {
                let resp = ui::value_field(
                    ui,
                    egui::vec2(ui.available_width(), ui::CONTROL_H),
                    Prefix::Icon(glyph),
                    &mut gaps[axis],
                    Scrub::whole(1.0),
                    |d| d.custom_formatter(ui::number(0)),
                );
                let resp = resp.on_hover_text(tip);
                if live {
                    let mut next = p.clone();
                    next.gap = mastik_core::kurbo::Vec2::new(gaps[0], gaps[1]);
                    self.valve_slot(&resp, node, slot, Brush::Pattern(next));
                }
            });
        });
        // Scale takes the row alone on a grid, and shares it with Offset under
        // offset rows.
        let PatternLayout::OffsetRows { offset } = p.layout else {
            self.pattern_scale_field(ui, node, slot, p, live);
            if let Some(next) = write {
                self.write_slot(node, slot, Brush::Pattern(next));
            }
            return;
        };
        crate::cards::repeat::pair(ui, |ui, left| {
            if left {
                self.pattern_scale_field(ui, node, slot, p, live);
            } else {
                ui::labelled(ui, "Offset", |ui| {
                    let mut pct = offset * 100.0;
                    let resp = ui::value_field(
                        ui,
                        egui::vec2(ui.available_width(), ui::CONTROL_H),
                        Prefix::Icon(icon::ROWS_OFFSET),
                        &mut pct,
                        Scrub::whole(0.5).range(0.0..=100.0),
                        |d| d.suffix("%").max_decimals(0),
                    );
                    let resp = resp.on_hover_text("How far each other row slides across");
                    if live {
                        let mut next = p.clone();
                        // Not clamped: a stored offset past a whole row is valid, and
                        // the field's range already bounds what a scrub or a typed
                        // number writes.
                        next.layout = PatternLayout::OffsetRows {
                            offset: pct / 100.0,
                        };
                        self.valve_slot(&resp, node, slot, Brush::Pattern(next));
                    }
                });
            }
        });
        if let Some(next) = write {
            self.write_slot(node, slot, Brush::Pattern(next));
        }
    }

    /// The labelled Scale field, as wide as the room it is given.
    fn pattern_scale_field(
        &mut self,
        ui: &mut egui::Ui,
        node: NodeId,
        slot: PaintSlot,
        p: &PatternPaint,
        live: bool,
    ) {
        ui::labelled(ui, "Scale", |ui| {
            let mut pct = p.scale * 100.0;
            let lo = mastik_core::pattern::SCALE_RANGE.start() * 100.0;
            let hi = mastik_core::pattern::SCALE_RANGE.end() * 100.0;
            let resp = ui::value_field(
                ui,
                egui::vec2(ui.available_width(), ui::CONTROL_H),
                Prefix::Icon(icon::IMAGE_TILE),
                &mut pct,
                Scrub::whole(0.5).range(lo..=hi),
                |d| d.suffix("%").max_decimals(0),
            );
            let resp = resp.on_hover_text("The tile's size over its source's");
            if live {
                let mut next = p.clone();
                next.scale = (pct / 100.0).clamp(
                    *mastik_core::pattern::SCALE_RANGE.start(),
                    *mastik_core::pattern::SCALE_RANGE.end(),
                );
                self.valve_slot(&resp, node, slot, Brush::Pattern(next));
            }
        });
    }
}

/// A slot as a hashable salt for the face's widget ids.
fn slot_key(slot: PaintSlot) -> String {
    format!("{slot:?}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::kurbo::{Size, Vec2};
    use mastik_core::{Fill, NodeKind, Operation, Transaction, item::keyed_by_position};

    /// A 1 × 300 bar's tile is drawn at least `MIN_TILE_PT` across, and few
    /// enough to draw; an ordinary square still fits two rows.
    /// flip: `preview_scale` without its lower bound → fails at "thin bar".
    #[test]
    fn the_preview_never_draws_a_sub_pixel_tile() {
        let strip = egui::vec2(260.0, 74.0);
        let bar = Size::new(1.0, 300.0);
        let k = preview_scale(strip, bar, Vec2::new(1.0, 300.0));
        assert!(k * 1.0 >= MIN_TILE_PT - 1e-4, "thin bar: {k}");
        let cols = (strip.x / k).ceil() as i32 + 2;
        let rows = (strip.y / (300.0 * k)).ceil() as i32 + 1;
        assert!(rows * cols <= MAX_PREVIEW_TILES, "{rows} × {cols}");
        let square = Size::new(50.0, 50.0);
        let k = preview_scale(strip, square, Vec2::new(50.0, 50.0));
        assert!((k * 50.0 - 37.0).abs() < 1e-3, "two rows: {}", k * 50.0);
    }

    /// The Pattern cell starts on the source the picker last tiled, though
    /// another source's user has the higher id.
    /// flip: `last_pattern_source` ignoring the session's last source → fails
    /// at "the last tiled".
    #[test]
    fn the_pattern_cell_starts_on_the_last_source_tiled() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let root = app.session.doc.first_page();
        let [s2, s1, l2, l1, l3] = std::array::from_fn(|_| app.session.ids.mint());
        let mut ops = Vec::new();
        for (i, id) in [s2, s1, l2, l1, l3].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            ops.push(Operation::SetFills {
                id,
                fills: keyed_by_position([Fill {
                    brush: mastik_core::peniko::Color::BLACK.into(),
                    visible: true,
                }]),
            });
        }
        assert!(app.commit_edit(Transaction(ops)));
        let solid = app.slot_brush(l1, PaintSlot::Fill(0)).expect("a fill");
        app.write_pattern_source(l1, PaintSlot::Fill(0), &solid, s1);
        app.write_pattern_source(l2, PaintSlot::Fill(0), &solid, s2);
        assert!(
            l1 > l2 && s1 > s2,
            "fixture: the first source and its user rank higher"
        );
        assert_eq!(app.last_pattern_source(l3), Some(s2), "the last tiled");
    }

    /// Over one selected group the write reaches its members, so a member is
    /// refused as a source, since its own fill would tile it.
    /// flip: `pattern_refusal` checking the selected ids, not their paint
    /// targets → fails at "a member".
    #[test]
    fn a_selected_groups_member_is_no_source_for_it() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let page = app.session.doc.first_page();
        let [group, member, other] = std::array::from_fn(|_| app.session.ids.mint());
        let rect = |id, parent, index| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        };
        let ops = vec![
            Operation::CreateNode {
                id: group,
                parent: page,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            rect(member, group, 0),
            rect(other, page, 1),
        ];
        assert!(app.commit_edit(Transaction(ops)));
        app.session.selection.set_one(group);
        let slot = PaintSlot::Selection(mastik_core::PaintTarget::Fill, 0);
        app.doc_now.picker = Some(super::super::picker::Picker::new(
            page,
            slot,
            egui::Pos2::ZERO,
        ));
        assert_eq!(
            app.pattern_refusal(page, member),
            Some(mastik_core::pattern::Refusal::PartOf),
            "a member"
        );
        assert_eq!(app.pattern_refusal(page, other), None, "a layer outside");
    }

    /// A click into the picker's Offset over a stored offset outside 0..1 (125%,
    /// drawn as a quarter) and `Enter` writes nothing. Two defences: the valve's
    /// moved latch, and the Offset writing its number unclamped.
    /// flip: `ui::moved_by_hand` counting a focused field as moved, with the
    /// Offset clamping to 0..1 → fails at "offset kept"; either alone stays green.
    #[test]
    fn a_click_through_an_offset_past_a_whole_row_writes_nothing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let page = app.session.doc.first_page();
        let [source, user] = std::array::from_fn(|_| app.session.ids.mint());
        let mut ops = Vec::new();
        for (i, id) in [source, user].into_iter().enumerate() {
            ops.push(Operation::CreateNode {
                id,
                parent: page,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            ops.push(Operation::SetFills {
                id,
                fills: keyed_by_position([Fill {
                    brush: mastik_core::peniko::Color::BLACK.into(),
                    visible: true,
                }]),
            });
        }
        assert!(app.commit_edit(Transaction(ops)));
        let solid = app.slot_brush(user, PaintSlot::Fill(0)).expect("a fill");
        app.write_pattern_source(user, PaintSlot::Fill(0), &solid, source);
        let offset_of = |app: &MastikApp| match app.slot_brush(user, PaintSlot::Fill(0)) {
            Some(Brush::Pattern(p)) => match p.layout {
                PatternLayout::OffsetRows { offset } => offset,
                other => panic!("offset rows, not {other:?}"),
            },
            other => panic!("a pattern, not {other:?}"),
        };
        let Some(Brush::Pattern(mut p)) = app.slot_brush(user, PaintSlot::Fill(0)) else {
            panic!("the pattern landed");
        };
        p.layout = PatternLayout::OffsetRows { offset: 1.25 };
        app.write_slot(user, PaintSlot::Fill(0), Brush::Pattern(p));
        assert_eq!(offset_of(&app), 1.25, "the fixture's offset");
        app.session.selection.set_one(user);
        app.doc_now.picker = Some(super::super::picker::Picker::new(
            user,
            PaintSlot::Fill(0),
            egui::pos2(400.0, 300.0),
        ));
        let depth = app.session.history.undo_depth();
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.picker_ui(ui.ctx()),
            )
        };
        for _ in 0..2 {
            frame(&mut app, Vec::new());
        }
        let out = frame(&mut app, Vec::new());
        let mut at = None;
        for c in &out.shapes {
            if let egui::Shape::Text(t) = &c.shape
                && t.galley.text().starts_with("125")
            {
                at = Some(t.visual_bounding_rect().center());
            }
        }
        let at = at.expect("the Offset field reads 125");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut app, vec![egui::Event::PointerMoved(at), button(true)]);
        frame(&mut app, vec![button(false)]);
        frame(&mut app, Vec::new());
        let focused = ctx.memory(|m| m.focused()).is_some();
        frame(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        frame(&mut app, Vec::new());
        assert_eq!(offset_of(&app), 1.25, "offset kept");
        assert_eq!(app.session.history.undo_depth(), depth, "and no step");
        assert!(focused, "the fixture: the click reached the field");
    }
}

#[cfg(test)]
mod thumb_tests {
    use super::*;
    use mastik_core::{Operation, Transaction};

    /// A source's thumbnail is drawn again when a picture decodes or a font
    /// lands, neither of which moves the document's revision.
    /// flip: `pattern_thumb` keyed without `drawn_stamp` → fails at "a picture
    /// decoded".
    #[test]
    fn a_pattern_thumbnail_redraws_when_a_picture_or_font_lands() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let source = app.session.ids.mint();
        let page = app.session.doc.first_page();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: source,
            parent: page,
            index: 0,
            kind: mastik_core::NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(40.0, 30.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        let key = |app: &mut MastikApp| app.pattern_thumb(&ctx, source).expect("a thumbnail").key;
        let first = key(&mut app);
        assert_eq!(key(&mut app), first, "held while nothing changes");
        use mastik_core::peniko;
        let pixels = peniko::ImageData {
            data: peniko::Blob::new(std::sync::Arc::new(vec![0; 4])),
            format: peniko::ImageFormat::Rgba8,
            alpha_type: peniko::ImageAlphaType::Alpha,
            width: 1,
            height: 1,
        };
        app.canvas
            .images_mut()
            .adopt(&mastik_core::ImageId("p".into()), pixels);
        let decoded = key(&mut app);
        assert_ne!(decoded, first, "a picture decoded");
        app.session.fonts_changed();
        assert_ne!(key(&mut app), decoded, "a font landed");
    }
}
