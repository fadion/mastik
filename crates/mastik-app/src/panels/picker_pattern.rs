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

/// A source's thumbnail as uploaded, with what it was drawn from.
#[derive(Clone)]
struct Thumb {
    key: (NodeId, u64, u32),
    texture: egui::TextureHandle,
    /// The source's world box, whose aspect the texture keeps.
    size: mastik_core::kurbo::Size,
}

impl MastikApp {
    /// The kind the picker's head lights: Pattern while a pattern waits for its
    /// first source, else `kind`.
    pub(super) fn shown_kind(&self, kind: PaintKind) -> PaintKind {
        match self.picker.as_ref().is_some_and(|p| p.pattern_wait) {
            true => PaintKind::Pattern,
            false => kind,
        }
    }

    /// The Pattern cell picked: a pattern of the last source used in this
    /// document, or, with none, the Pattern face waiting on its source list.
    pub(super) fn pick_pattern_kind(&mut self, node: NodeId, slot: PaintSlot, brush: &Brush) {
        if matches!(brush, Brush::Pattern(_)) {
            return;
        }
        match self.last_pattern_source(node) {
            Some(source) => self.write_pattern_source(node, slot, brush, source),
            None => {
                if let Some(p) = &mut self.picker {
                    p.pattern_wait = true;
                }
            }
        }
    }

    /// The source a pattern fill used most recently in this document that `node`
    /// may tile, by the newest layer using it.
    fn last_pattern_source(&self, node: NodeId) -> Option<NodeId> {
        let doc = &self.session.doc;
        mastik_core::pattern::users(doc)
            .into_iter()
            .filter(|(s, _)| mastik_core::pattern::refusal(doc, node, *s).is_none())
            .max_by_key(|(_, users)| users.iter().max().copied())
            .map(|(s, _)| s)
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
        if let Some(p) = &mut self.picker {
            p.pattern_wait = false;
            p.pattern_pick = false;
        }
        self.write_slot(node, slot, Brush::Pattern(next));
    }

    /// Whether the canvas waits for a click on a layer for the open picker's
    /// pattern to tile.
    pub(crate) fn pattern_picking(&self) -> bool {
        self.picker.as_ref().is_some_and(|p| p.pattern_pick)
    }

    /// Stop waiting for a source. Answers whether it was waiting.
    pub(crate) fn cancel_pattern_pick(&mut self) -> bool {
        if !self.pattern_picking() {
            return false;
        }
        if let Some(p) = &mut self.picker {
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
        let node = self.picker.as_ref()?.node;
        let hit = self.pick_leaf(world)?;
        // The outermost layer under the page holding the hit, so a click on a
        // component's part tiles the component.
        let doc = &self.session.doc;
        let mut top = hit;
        while let Some(parent) = doc.get(top).and_then(|n| n.parent()) {
            if doc.is_page(parent) {
                break;
            }
            top = parent;
        }
        Some(match mastik_core::pattern::refusal(doc, node, top) {
            Some(r) => Err(r),
            None => Ok(top),
        })
    }

    /// A click while the canvas waits for a source: a layer that can be tiled is
    /// taken; a refused one says why.
    pub(crate) fn pattern_pick_at(&mut self, world: mastik_core::kurbo::Point) {
        let Some((node, slot)) = self.picker.as_ref().map(|p| (p.node, p.slot)) else {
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
        let status = self.session.status();
        let fading = status.at.elapsed() + std::time::Duration::from_secs(1)
            >= crate::app::status_hold(status);
        let refusal = [
            mastik_core::pattern::Refusal::PartOf,
            mastik_core::pattern::Refusal::Cycle,
            mastik_core::pattern::Refusal::Page,
        ]
        .iter()
        .any(|r| status.text == r.message());
        if fading || (status.text != PICK_SOURCE_STATUS && !refusal) {
            self.session.info(PICK_SOURCE_STATUS);
        }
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
        let rows_id = egui::Id::new("pattern-face-rows-h");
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
        let search_id = egui::Id::new(("pattern-source-search", node, slot_key(slot)));
        let wait = self.picker.as_ref().is_some_and(|p| p.pattern_wait);
        let mut pick: Option<NodeId> = None;
        let mut arm = false;
        ui::combo_height(ui);
        let combo = egui::ComboBox::from_id_salt(("pattern-source", node, slot_key(slot)))
            .icon(ui::combo_chevron)
            .width(w)
            .truncate()
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .height(SOURCE_LIST_H + 80.0)
            .selected_text(ui::combo_text(&shown));
        let resp = combo.show_ui(ui, |ui| {
            ui::menu_rows(ui);
            ui.spacing_mut().item_spacing.y = 3.0;
            let mut search = ui
                .data(|d| d.get_temp::<String>(search_id))
                .unwrap_or_default();
            let private = crate::private::on();
            ui::disable_unless(ui, !private, |ui| {
                ui::search_box(
                    ui,
                    egui::vec2(w.max(160.0), ui::CONTROL_H),
                    &mut search,
                    if private {
                        crate::private::DECLINE_SEARCH
                    } else {
                        "Search…"
                    },
                    search_id.with("field"),
                );
            });
            ui.data_mut(|d| d.insert_temp(search_id, search.clone()));
            let needle = if private {
                String::new()
            } else {
                search.to_lowercase()
            };
            let doc = &self.session.doc;
            let matches = |id: &NodeId| {
                needle.is_empty()
                    || crate::private::layer(doc, *id)
                        .to_lowercase()
                        .contains(&needle)
            };
            // One height whatever the list holds: a popup can shrink but never
            // grow back.
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height(SOURCE_LIST_H)
                .min_scrolled_height(SOURCE_LIST_H)
                .show(ui, |ui| {
                    let groups = [("Used as patterns", &used), ("This document", &mains)];
                    let mut any = false;
                    for (heading, ids) in groups {
                        let shown: Vec<NodeId> =
                            ids.iter().copied().filter(|i| matches(i)).collect();
                        if shown.is_empty() {
                            continue;
                        }
                        any = true;
                        ui::menu_eyebrow(ui, heading);
                        for id in shown {
                            let refused = mastik_core::pattern::refusal(doc, node, id);
                            let on = pattern.is_some_and(|p| p.source == id);
                            let name = crate::private::layer(doc, id).into_owned();
                            let glyph = doc
                                .get(id)
                                .map(|n| super::layers::kind_glyph(n.kind()).0)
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
                    if !any {
                        ui::empty_note(ui, "No layers match");
                    }
                    ui::menu_sep(ui);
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
        // A pattern waiting on its first source opens on the list, once.
        let list_id = egui::Popup::default_response_id(&resp.response);
        let opened = egui::Id::new(("pattern-list-opened", node, slot_key(slot)));
        if wait && !ui.data(|d| d.get_temp::<bool>(opened).unwrap_or(false)) {
            egui::Popup::open_id(ui.ctx(), list_id);
            ui.data_mut(|d| d.insert_temp(opened, true));
        } else if !wait {
            ui.data_mut(|d| d.remove::<bool>(opened));
        }
        if resp.inner.is_none() {
            ui.data_mut(|d| d.remove::<String>(search_id));
        }
        let missing = pattern.is_some_and(|p| self.session.doc.get(p.source).is_none());
        if missing {
            resp.response
                .on_hover_text("The source was deleted. Pick another to draw again.");
        }
        if let Some(source) = pick {
            self.write_pattern_source(node, slot, brush, source);
        }
        if arm && let Some(p) = &mut self.picker {
            p.pattern_pick = true;
            self.session.info(PICK_SOURCE_STATUS);
        }
    }

    /// The fill drawn at the face's width: the source's thumbnail tiled as the
    /// pattern lays it out, a checkerboard behind.
    fn pattern_preview(&mut self, ui: &egui::Ui, rect: egui::Rect, pattern: Option<&PatternPaint>) {
        let p = ui.painter_at(rect);
        ui::paint_checkerboard(&p, rect, 6.0);
        let thumb = pattern.and_then(|pat| self.pattern_thumb(ui.ctx(), pat.source));
        if let (Some(pat), Some(t)) = (pattern, thumb) {
            // The tile at the size it is drawn on the layer, held to at least 8
            // points so a fine pattern still reads.
            let size = t.size * pat.scale;
            let fit = (8.0 / size.width.min(size.height).max(1e-6)).max(1.0);
            let k = fit as f32;
            let tile = egui::vec2(size.width as f32, size.height as f32) * k;
            let step = pat.step(size);
            let step = egui::vec2(step.x as f32, step.y as f32) * k;
            let shift = match pat.layout {
                PatternLayout::Grid => 0.0,
                PatternLayout::OffsetRows { offset } => offset.rem_euclid(1.0) as f32 * step.x,
            };
            let tint = egui::Color32::WHITE.gamma_multiply(pat.opacity.clamp(0.0, 1.0));
            let rows = (rect.height() / step.y).ceil() as i32 + 1;
            let cols = (rect.width() / step.x).ceil() as i32 + 2;
            if rows * cols <= 4096 {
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
    }

    /// A pattern source's thumbnail texture, for a fill row's swatch.
    pub(crate) fn pattern_swatch(
        &mut self,
        ctx: &egui::Context,
        source: NodeId,
    ) -> Option<egui::TextureId> {
        self.pattern_thumb(ctx, source).map(|t| t.texture.id())
    }

    /// The source drawn small, uploaded once per document revision.
    fn pattern_thumb(&mut self, ctx: &egui::Context, source: NodeId) -> Option<Thumb> {
        let doc = &self.session.doc;
        let res = &self.session.resolved;
        let world = mastik_core::pattern::tile_box(doc, res, source)?;
        let ppp = ctx.pixels_per_point();
        let px = (THUMB_PX * ppp).round() as u32;
        let key = (source, self.session.revision(), px);
        let id = egui::Id::new(("pattern-thumb", source));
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
        // Drawn shown, as the pattern tiles it even while hidden on its page.
        let shown = mastik_core::Transaction(vec![mastik_core::Operation::SetVisible {
            id: source,
            visible: true,
        }]);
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
        crate::repeat::pair(ui, |ui, left| {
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
        crate::repeat::pair(ui, |ui, left| {
            if left {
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
            } else if let PatternLayout::OffsetRows { offset } = p.layout {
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
                        next.layout = PatternLayout::OffsetRows {
                            offset: (pct / 100.0).clamp(0.0, 1.0),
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
}

/// A slot as a hashable salt for the face's widget ids.
fn slot_key(slot: PaintSlot) -> String {
    format!("{slot:?}")
}
