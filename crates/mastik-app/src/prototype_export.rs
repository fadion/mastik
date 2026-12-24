//! The prototype's export card (`docs/design/prototyping-export.md`): one card
//! with three outputs switched at its head. *HTML file* picks the flows that go
//! into the file, the one it opens on, the player's chrome and scaling, and
//! shows the file's size split by what makes it, warnings, and what holds the
//! export, all measured before anything is written. *Video* writes one of the
//! player's takes; *Flow map* a PDF of the flows picked. The HTML settings are
//! kept with the document, so a second export asks nothing.

use crate::app::MastikApp;
use crate::export::prototype::{
    Downscale, downscale, every_flow, file_safe, flow_map_name, html_name, layer_showing,
    live_flows, player_build, stem_of, toggled, with_flow,
};
use crate::infra::job::Job;
use crate::settings;
use crate::theme::{self, color, icon};
use crate::ui::{self, CardHold};
use eframe::egui;
use mastik_core::prototype::{FlowRef, OnPhone, PlayExport};
use mastik_core::{Document, ImageId, Operation, Transaction};
use mastik_export::prototype::{Breakdown, Hold, HoldWhy};
use mastik_export::video::Format;

/// Why *Export prototype…* and *Export flow map…* are dimmed in the palette.
pub(crate) const NO_FLOWS: &str = "Add a flow in prototype mode first";

/// The card's width.
const W: f32 = 380.0;
/// The preview's height in the Video output.
const PREVIEW_H: f32 = 132.0;
/// The air the preview's still keeps inside its well, on every side.
const PREVIEW_INSET: f32 = 4.0;
/// A video's frame rate.
const VIDEO_FPS: u32 = 30;
/// The sizes a video is offered at, as multiples of the screen.
const VIDEO_TIMES: [u32; 3] = [1, 2, 3];

/// The card's three outputs, in the order its head shows them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Output {
    Html,
    Video,
    FlowMap,
}

impl Output {
    const ALL: [Output; 3] = [Output::Html, Output::Video, Output::FlowMap];

    fn label(self) -> &'static str {
        match self {
            Output::Html => "HTML file",
            Output::Video => "Video",
            Output::FlowMap => "Flow map",
        }
    }
}

/// What the measure worker answers: the file's size split by part, the
/// pictures it carries, and what holds the export.
#[derive(Clone)]
struct Measured {
    breakdown: Breakdown,
    pictures: Vec<(ImageId, u64)>,
    holds: Vec<Hold>,
}

/// What a measure is keyed by: the settings, the document's revision and the
/// pictures downscaled.
type Key = (PlayExport, u64, Vec<Downscale>);

/// The Video output's choices.
#[derive(Clone, Copy, Debug, PartialEq)]
struct VideoPick {
    /// The take, by its place among the player's takes, oldest first.
    take: usize,
    format: Format,
    times: u32,
    clicks: bool,
    device: bool,
}

impl VideoPick {
    fn options(&self) -> mastik_export::video::Options {
        mastik_export::video::Options {
            format: self.format,
            fps: VIDEO_FPS,
            scale: f64::from(self.times),
            clicks: self.clicks,
            device: self.device,
        }
    }
}

/// A heavy picture's warning: drawn far below its size.
struct Heavy {
    id: ImageId,
    layer: String,
    bytes: u64,
    size: (u32, u32),
    /// How wide it is drawn, in units, at most.
    drawn_w: u32,
    /// 2× as drawn, the size *Downscale to 2×* makes it.
    target: (u32, u32),
    /// A moving picture, which the file carries as it is: no downscale is offered.
    moving: bool,
}

/// The card's state while it is open.
pub(crate) struct ExportCard {
    pub(crate) output: Output,
    /// The HTML settings as the card shows them.
    settings: PlayExport,
    /// The pictures this export downscales.
    downscale: Vec<Downscale>,
    measured: Option<(Key, Result<Measured, String>)>,
    measuring: Option<(Key, Job<Result<Measured, String>>)>,
    /// The flows the flow map takes; empty is every flow.
    map_flows: Vec<FlowRef>,
    video: VideoPick,
    /// The screen size of the take picked, in units, by take.
    screen: Option<(usize, Option<mastik_core::kurbo::Size>)>,
    preview: Option<(VideoPick, Option<egui::TextureHandle>)>,
    previewing: Option<(VideoPick, Job<Option<egui::ColorImage>>)>,
    /// The tallest the body has been, which it keeps: switching to a shorter
    /// output never shrinks the card.
    body_h: f32,
}

/// The file's parts and holds for `doc` under its own settings.
fn measure(doc: &Document, fonts: &[mastik_core::peniko::FontData]) -> Result<Measured, String> {
    mastik_core::text::register_font_data(fonts);
    let holds = mastik_export::prototype::holds(doc);
    let (wasm, glue) = player_build(doc)?;
    let player = mastik_export::prototype::Player {
        wasm: &wasm,
        glue: &glue,
    };
    let parts = mastik_export::prototype::Parts::of(doc, player).map_err(|e| e.to_string())?;
    Ok(Measured {
        breakdown: parts.breakdown(),
        pictures: parts.pictures.clone(),
        holds,
    })
}

/// *On a phone*'s choices: the setting, its words and its caption.
const ON_PHONE: [(OnPhone, &str, &str); 2] = [
    (
        OnPhone::Follow,
        "Follow its turn",
        "laid out at the phone's size",
    ),
    (
        OnPhone::Keep,
        "Keep the page's",
        "the page's device, fitted",
    ),
];

/// *On a phone* as a dropdown, each row's caption in the accelerator's place,
/// as the scaling dropdown above it shows its own.
fn on_phone_combo(ui: &mut egui::Ui, w: f32, s: &mut PlayExport) {
    let shown = ON_PHONE
        .iter()
        .find(|(o, ..)| *o == s.on_phone)
        .map_or("Follow its turn", |(_, label, _)| label);
    ui::fitted_combo(
        ui,
        "export-on-phone",
        w,
        ui::combo_text(shown),
        shown,
        |ui| {
            ui::menu_rows(ui);
            for (o, label, caption) in ON_PHONE {
                let on = s.on_phone == o;
                let row = ui::MenuRow::new("", label).note(caption).selected(on);
                if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && !on {
                    s.on_phone = o;
                }
            }
        },
    )
    .response
    .on_hover_text("What a Responsive page does on a phone, which never draws the device frame");
}

/// The size meter's parts: each one's name, share and ink.
fn meter_parts(b: &Breakdown) -> [(&'static str, u64, egui::Color32); 6] {
    [
        // Neutral inks only: `warn()` and `saved()` mean a state, and the
        // heavy-picture lines under the meter wear `warn()`.
        ("Player", b.player, color::accent()),
        ("Fonts", b.fonts, color::accent_300()),
        ("Images", b.images, theme::text::muted()),
        ("Video", b.video, theme::text::dim()),
        ("Document", b.document, theme::text::faint()),
        ("Inspect", b.inspect, color::accent_700()),
    ]
}

/// The size meter: the total on disk, the bar split by part, and its legend.
fn size_meter(ui: &mut egui::Ui, b: &Breakdown) {
    let total = b.total().max(1);
    let parts = meter_parts(b);
    ui::labelled(
        ui,
        &format!("On disk, about {}", settings::human_bytes(b.total())),
        |ui| {
            let shares: Vec<(f32, egui::Color32)> = parts
                .iter()
                .map(|(_, n, ink)| (*n as f32 / total as f32, *ink))
                .collect();
            ui::level_bar_parts(ui, ui.available_width(), &shares);
            let legend: Vec<(String, egui::Color32)> = parts
                .iter()
                .filter(|(_, n, _)| *n > 0)
                .map(|(name, n, ink)| (format!("{name} {}", settings::human_bytes(*n)), *ink))
                .collect();
            ui::level_bar_legend(ui, &legend);
        },
    );
}

/// A take's row words: what played and when, then its length and clicks.
pub(crate) fn take_words(t: &crate::modes::player::TakeRec) -> (String, String) {
    let when = format!("{}, {}", t.name(), crate::library::clock::time_label(t.at));
    let clicks = match t.clicks() {
        1 => "1 click".to_string(),
        n => format!("{n} clicks"),
    };
    (
        when,
        format!("{} · {clicks}", crate::modes::player::clock(t.take.length)),
    )
}

impl MastikApp {
    /// Open the export card on `output`, the HTML settings the document's own.
    /// The HTML file and the flow map need a flow; a video needs none.
    pub(crate) fn open_export(&mut self, output: Output) {
        if output != Output::Video && every_flow(&self.session.doc).is_empty() {
            let what = match output {
                Output::FlowMap => "a flow map",
                _ => "a prototype",
            };
            self.session
                .info(format!("Add a flow in prototype mode to export {what}"));
            return;
        }
        let takes = self.front_takes().len();
        if let Some(card) = self.modals.proto_export.as_mut() {
            card.output = output;
            card.video.take = takes.saturating_sub(1);
            return;
        }
        self.modals.proto_export = Some(ExportCard {
            output,
            settings: self.session.doc.play_export().clone(),
            downscale: Vec::new(),
            measured: None,
            measuring: None,
            map_flows: Vec::new(),
            video: VideoPick {
                take: takes.saturating_sub(1),
                format: Format::Mp4,
                times: 2,
                clicks: true,
                device: false,
            },
            screen: None,
            preview: None,
            previewing: None,
            body_h: 0.0,
        });
    }

    /// A flow chip's menu row on `flow`: play it over the canvas, or open the
    /// export card with the file opening on it or the map holding it alone.
    pub(crate) fn act_on_flow(
        &mut self,
        ctx: &egui::Context,
        item: crate::menu::Item,
        flow: FlowRef,
    ) {
        use crate::menu::Item;
        match item {
            Item::Play => self.play_at(
                ctx,
                mastik_play::Start::Flow(flow),
                crate::modes::player::Place::Over,
                false,
            ),
            Item::ExportPrototype => {
                self.open_export(Output::Html);
                if let Some(card) = self.modals.proto_export.as_mut() {
                    let all: Vec<FlowRef> = every_flow(&self.session.doc)
                        .into_iter()
                        .map(|(r, _)| r)
                        .collect();
                    if !card.settings.flows.is_empty() && !card.settings.flows.contains(&flow) {
                        card.settings = with_flow(&card.settings, &all, flow, true);
                    }
                    card.settings.opens = Some(flow);
                }
            }
            Item::ExportFlowMap => {
                self.open_export(Output::FlowMap);
                if let Some(card) = self.modals.proto_export.as_mut() {
                    card.map_flows = vec![flow];
                }
            }
            _ => {}
        }
    }

    /// The export card, while open.
    pub(crate) fn prototype_export_ui(&mut self, ctx: &egui::Context, canvas: egui::Rect) {
        let Some(mut card) = self.modals.proto_export.take() else {
            return;
        };
        let revision = self.session.revision();
        let all = every_flow(&self.session.doc);
        if card.output == Output::Html && !all.is_empty() {
            self.measure_export(ctx, &mut card, revision);
        }
        let takes: Vec<crate::modes::player::TakeRec> = self.front_takes().to_vec();
        if card.output == Output::Video
            && let Some(t) = takes.get(card.video.take)
        {
            self.preview_take(ctx, &mut card, t);
        }
        // From the measurement of what is asked now only: a stale one still lists
        // a picture just downscaled, offering it again.
        let key = (card.settings.clone(), revision, card.downscale.clone());
        let heavy = match (&card.output, &card.measured) {
            (Output::Html, Some((k, Ok(m)))) if *k == key => self.heavy_pictures(&m.pictures),
            _ => Vec::new(),
        };
        let mut close = false;
        let mut export = false;
        let outside = ui::canvas_card(ctx, "prototype-export", canvas, W, CardHold::Modal, |ui| {
            if ui::card_head(ui, W, "Export prototype") {
                close = true;
            }
            let mut why_not: Option<String> = None;
            let mut note = String::new();
            egui::Frame::NONE
                .inner_margin(egui::Margin::symmetric(ui::CANVAS_CARD_PAD as i8, 4))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                    let inner = W - 2.0 * ui::CANVAS_CARD_PAD;
                    let at = Output::ALL
                        .iter()
                        .position(|o| *o == card.output)
                        .unwrap_or(0);
                    let picked =
                        ui::segmented(ui, inner, ui::SEGMENT_CELL_H, 3, at, |p, i, r, on| {
                            ui::segment_label(p, r, Output::ALL[i].label(), on);
                        });
                    if let Some(i) = picked {
                        card.output = Output::ALL[i];
                    }
                    let top = ui.cursor().top();
                    ui.scope(|ui| {
                        ui.set_min_height(card.body_h);
                        match card.output {
                            Output::Html => self.html_body(
                                ui,
                                &mut card,
                                &all,
                                &heavy,
                                revision,
                                &mut note,
                                &mut why_not,
                            ),
                            Output::Video => {
                                video_body(ui, &mut card, &takes, &mut note, &mut why_not)
                            }
                            Output::FlowMap => flow_map_body(ui, &mut card, &all, &mut why_not),
                        }
                    });
                    card.body_h = card.body_h.max(ui.cursor().top() - top - ui::CARD_ROW_GAP);
                });
            match ui::card_foot(
                ui,
                W,
                &note,
                &[
                    ("Cancel", ui::FieldButton::Off),
                    ("Export…", ui::FieldButton::Primary),
                ],
                why_not.as_deref(),
            ) {
                Some(0) => close = true,
                Some(_) => export = true,
                None => {}
            }
        });
        if outside || crate::ui::modal_escaped(ctx) {
            close = true;
        }
        if export {
            match card.output {
                Output::Html => {
                    self.export_prototype_from_card(card);
                    return;
                }
                Output::Video => {
                    if let Some(t) = takes.get(card.video.take) {
                        let (stem, take) = (self.export_stem(), t.clone());
                        let (ext, filter) = match card.video.format {
                            Format::Mp4 => ("mp4", "MP4 video"),
                            Format::Gif => ("gif", "Animated GIF"),
                        };
                        let name = format!("{stem} — {}.{ext}", file_safe(&take.name()));
                        if let Some(path) = self.ask_path(filter, ext, &name) {
                            self.export_take_to(take.take, card.video.options(), path);
                            return;
                        }
                    }
                }
                Output::FlowMap => {
                    let name = flow_map_name(&self.export_stem());
                    if let Some(path) = self.ask_path("PDF", "pdf", &name) {
                        self.export_flow_map_to(card.map_flows.clone(), path);
                        return;
                    }
                }
            }
        }
        if !close {
            self.modals.proto_export = Some(card);
        }
    }

    /// The HTML file's body: flows, opening, player, scaling, then the size
    /// meter, the warnings and what holds the export.
    #[allow(clippy::too_many_arguments)]
    fn html_body(
        &self,
        ui: &mut egui::Ui,
        card: &mut ExportCard,
        all: &[(FlowRef, String)],
        heavy: &[Heavy],
        revision: u64,
        note: &mut String,
        why_not: &mut Option<String>,
    ) {
        if all.is_empty() {
            ui::empty_note(ui, "Add a flow in prototype mode to export a prototype");
            *why_not = Some("The document has no flow".into());
            return;
        }
        let refs: Vec<FlowRef> = all.iter().map(|(r, _)| *r).collect();
        // The page the file opens on, whose own scaling *Page's own* names.
        let opens = card.settings.opens.or(refs.first().copied());
        let page_scaling = opens
            .and_then(|r| self.session.doc.page(r.page))
            .map(|p| p.play.scaling)
            .unwrap_or_default();
        let s = &mut card.settings;
        ui::labelled(ui, "Flows", |ui| {
            let chosen = live_flows(&s.flows, &refs);
            if let Some(r) = flow_ticks(ui, all, &chosen, "The file holds at least one flow") {
                let on = chosen.is_empty() || chosen.contains(&r);
                *s = with_flow(s, &refs, r, !on);
            }
        });
        let chosen = live_flows(&s.flows, &refs);
        let included: Vec<&(FlowRef, String)> = all
            .iter()
            .filter(|(r, _)| chosen.is_empty() || chosen.contains(r))
            .collect();
        ui::labelled(ui, "Opens on", |ui| {
            let shown = s
                .opens
                .and_then(|o| included.iter().copied().find(|(r, _)| *r == o))
                .or(included.first().copied())
                .map_or("None".to_string(), |(_, w)| w.clone());
            let w = ui.available_width();
            ui::fitted_combo(
                ui,
                "prototype-export-opens",
                w,
                ui::combo_text(&shown),
                &shown,
                |ui| {
                    ui::menu_rows(ui);
                    for (r, words) in &included {
                        let on = s.opens == Some(*r);
                        let row = ui::MenuRow::new("", words).selected(on);
                        if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                            s.opens = Some(*r);
                        }
                    }
                },
            );
        });
        ui::labelled(ui, "Player", |ui| {
            if ui::switch_row(ui, "Device frame", s.device_frame).clicked() {
                s.device_frame = !s.device_frame;
            }
            if ui::switch_row(ui, "Player bar", s.player_bar).clicked() {
                s.player_bar = !s.player_bar;
            }
            if ui::switch_row(ui, "Hotspots", s.hotspot_hints).clicked() {
                s.hotspot_hints = !s.hotspot_hints;
            }
        });
        ui::labelled(ui, "Scaling", |ui| {
            let w = ui.available_width();
            let page = Some(page_scaling);
            if let Some(v) =
                crate::panels::prototype::scaling_combo(ui, "export-scaling", w, page, s.scaling)
            {
                s.scaling = v;
            }
        });
        let responsive =
            s.scaling.unwrap_or(page_scaling) == mastik_core::prototype::Scaling::Responsive;
        ui::labelled(ui, "On a phone", |ui| {
            let w = ui.available_width();
            let r = ui::disable_unless(ui, responsive, |ui| on_phone_combo(ui, w, s));
            if !responsive {
                r.response
                    .on_disabled_hover_text("Only a Responsive page turns with the phone");
            }
        });
        let key = (card.settings.clone(), revision, card.downscale.clone());
        match &card.measured {
            Some((k, Ok(m))) if *k == key => {
                size_meter(ui, &m.breakdown);
                let doc = &self.session.doc;
                for h in &m.holds {
                    let name = crate::private::layer(doc, h.layer);
                    let text = match &h.why {
                        HoldWhy::Missing => format!("{name} acts on a layer that is gone"),
                        HoldWhy::Expression(e) => format!("{name}'s expression does not read: {e}"),
                    };
                    ui::note_line(ui, icon::WARNING, color::danger(), &text, None);
                }
                if !m.holds.is_empty() {
                    *why_not = Some("Fix the interactions named above first".into());
                }
            }
            Some((k, Err(why))) if *k == key => {
                *note = why.clone();
                *why_not = Some(why.clone());
            }
            // Held until measured: the measure also finds what holds the export.
            _ => {
                *note = "Measuring…".into();
                *why_not = Some("Measuring the file and checking its interactions".into());
            }
        }
        for h in heavy {
            let text = format!(
                "{}'s picture is {} at {} × {} and drawn at {} wide",
                h.layer,
                settings::human_bytes(h.bytes),
                h.size.0,
                h.size.1,
                h.drawn_w
            );
            // A moving picture ships as it is, so the line says why instead.
            let (text, act) = if h.moving {
                (format!("{text}. {}", crate::pictures::MOVING), None)
            } else {
                (text, Some("Downscale to 2×"))
            };
            if ui::note_line(ui, icon::WARNING, color::warn(), &text, act)
                && !card.downscale.iter().any(|(id, _)| *id == h.id)
            {
                card.downscale.push((h.id.clone(), h.target));
            }
        }
        let mut kept = None;
        for (i, (_, (w, h))) in card.downscale.iter().enumerate() {
            let text = format!(
                "A picture is downscaled to {w} × {h} in this file; the document keeps the original"
            );
            if ui::note_line(
                ui,
                icon::CORNERS_IN,
                theme::text::dim(),
                &text,
                Some("Keep the original"),
            ) {
                kept = Some(i);
            }
        }
        if let Some(i) = kept {
            card.downscale.remove(i);
        }
    }

    /// The pictures of `carried` drawn far below their size, with what
    /// *Downscale to 2×* makes of each.
    fn heavy_pictures(&self, carried: &[(ImageId, u64)]) -> Vec<Heavy> {
        let doc = &self.session.doc;
        let mut out = Vec::new();
        for (id, bytes) in carried {
            let Some(entry) = doc.image(id) else { continue };
            let weight = self.picture_weight(id);
            let Some(drawn) = weight.drawn.filter(|d| *d < crate::pictures::HEAVY_BELOW) else {
                continue;
            };
            let at = |n: u32, k: f64| ((f64::from(n) * drawn * k).round() as u32).max(1);
            let name = layer_showing(doc, id).map_or_else(
                || "A layer".to_string(),
                |n| crate::private::layer(doc, n).into_owned(),
            );
            out.push(Heavy {
                id: id.clone(),
                layer: name,
                bytes: *bytes,
                size: (entry.width, entry.height),
                drawn_w: at(entry.width, 1.0),
                target: (at(entry.width, 2.0), at(entry.height, 2.0)),
                moving: crate::pictures::moves(entry),
            });
        }
        out
    }

    /// Measure the file for the card's settings on a worker, once per change of
    /// settings, document or downscaled pictures; repaint when the answer lands.
    fn measure_export(&mut self, ctx: &egui::Context, card: &mut ExportCard, revision: u64) {
        if let Some((key, job)) = &card.measuring {
            match job.poll() {
                Ok(Some(answer)) => {
                    card.measured = Some((key.clone(), answer));
                    card.measuring = None;
                }
                Ok(None) => {}
                Err(()) => card.measuring = None,
            }
        }
        let key = (card.settings.clone(), revision, card.downscale.clone());
        let have = card.measured.as_ref().is_some_and(|(k, _)| *k == key);
        let asked = card.measuring.as_ref().is_some_and(|(k, _)| *k == key);
        if have || asked {
            return;
        }
        let mut doc = self.session.doc.clone();
        let _ = doc.apply(&Transaction(vec![Operation::SetPlayExport {
            settings: card.settings.clone(),
        }]));
        let fonts = self.session.resolved.text_fonts();
        let list = card.downscale.clone();
        let job = Job::spawn("mastik-export-measure", ctx, move || {
            downscale(&mut doc, &list);
            measure(&doc, &fonts)
        });
        card.measuring = Some((key, job));
    }

    /// Draw the Video output's preview of `t` on a worker, once per change of
    /// take or options; land it as a texture.
    fn preview_take(
        &mut self,
        ctx: &egui::Context,
        card: &mut ExportCard,
        t: &crate::modes::player::TakeRec,
    ) {
        if card
            .screen
            .as_ref()
            .is_none_or(|(i, _)| *i != card.video.take)
        {
            let size = mastik_export::video::screen_size(
                &self.session.doc,
                &t.take,
                crate::infra::ids::random_actor(),
            );
            card.screen = Some((card.video.take, size));
        }
        if let Some((pick, job)) = &card.previewing {
            match job.poll() {
                Ok(Some(img)) => {
                    let tex = img.map(|i| {
                        ctx.load_texture("export-take-preview", i, egui::TextureOptions::LINEAR)
                    });
                    card.preview = Some((*pick, tex));
                    card.previewing = None;
                }
                Ok(None) => {}
                Err(()) => card.previewing = None,
            }
        }
        // The preview is drawn small; its size has no bearing on what it shows.
        let pick = VideoPick {
            times: 1,
            format: Format::Mp4,
            ..card.video
        };
        let have = card.preview.as_ref().is_some_and(|(p, _)| *p == pick);
        let asked = card.previewing.as_ref().is_some_and(|(p, _)| *p == pick);
        if have || asked {
            return;
        }
        let doc = self.session.doc.clone();
        let fonts = self.session.resolved.text_fonts();
        let take = t.take.clone();
        // The first click shows its ring; a take with none shows its start.
        let at = take
            .inputs
            .iter()
            .find(|(_, i)| matches!(i, mastik_play::Input::PointerDown(_)))
            .map_or(0.0, |(at, _)| at + 120.0);
        let job = Job::spawn("mastik-take-preview", ctx, move || {
            mastik_core::text::register_font_data(&fonts);
            let options = pick.options();
            let (rgba, (w, h)) = mastik_export::video::still(
                &doc,
                &take,
                crate::infra::ids::random_actor(),
                &options,
                at,
            )
            .ok()?;
            Some(egui::ColorImage::from_rgba_unmultiplied(
                [w as usize, h as usize],
                &rgba,
            ))
        });
        card.previewing = Some((pick, job));
    }

    /// The name the export's files start with: the document's file name.
    fn export_stem(&self) -> String {
        stem_of(self.session.path.as_deref())
    }

    /// Ask where to write a file of `ext`, offering `name`.
    fn ask_path(&self, filter: &str, ext: &str, name: &str) -> Option<std::path::PathBuf> {
        crate::platform::file_dialog::FileDialog::new()
            .set_directory(self.export_start_dir())
            .add_filter(filter, &[ext])
            .set_file_name(name)
            .save_file()
    }

    /// Ask where to write the file, named `document — flow`, keep the settings
    /// with the document when they changed, and write it on an export worker.
    fn export_prototype_from_card(&mut self, card: ExportCard) {
        let settings = card.settings.clone();
        let name = html_name(&self.session.doc, &settings, &self.export_stem());
        let Some(path) = self.ask_path("HTML file", "html", &name) else {
            self.modals.proto_export = Some(card);
            return;
        };
        if *self.session.doc.play_export() != settings {
            self.session
                .name_step("Export settings", crate::theme::icon::EXPORT);
            self.commit_edit(Transaction(vec![Operation::SetPlayExport {
                settings: settings.clone(),
            }]));
        }
        self.export_prototype_to(settings, card.downscale, path);
    }
}

/// The Video output's body: the take, its format and size, the clicks and the
/// device frame, and a preview.
fn video_body(
    ui: &mut egui::Ui,
    card: &mut ExportCard,
    takes: &[crate::modes::player::TakeRec],
    note: &mut String,
    why_not: &mut Option<String>,
) {
    if takes.is_empty() {
        ui::empty_note(ui, "Record a take with the player's record button");
        *why_not = Some("No take recorded while playing".into());
        return;
    }
    card.video.take = card.video.take.min(takes.len() - 1);
    let v = &mut card.video;
    ui::labelled(ui, "Take", |ui| {
        let (shown, _) = take_words(&takes[v.take]);
        let w = ui.available_width();
        ui::fitted_combo(ui, "export-take", w, ui::combo_text(&shown), &shown, |ui| {
            ui::menu_rows(ui);
            // The newest first.
            for (i, t) in takes.iter().enumerate().rev() {
                let (words, length) = take_words(t);
                let row = ui::MenuRow::new("", &words)
                    .note(&length)
                    .selected(i == v.take);
                if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                    v.take = i;
                }
            }
        });
    });
    let screen = card
        .screen
        .as_ref()
        .filter(|(i, _)| *i == v.take)
        .and_then(|(_, s)| *s);
    let half = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
    let column = egui::Layout::top_down(egui::Align::Min);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
        ui.allocate_ui_with_layout(egui::vec2(half, 0.0), column, |ui| {
            ui::labelled(ui, "Format", |ui| {
                let shown = match v.format {
                    Format::Mp4 => "MP4",
                    Format::Gif => "GIF",
                };
                ui::fitted_combo(
                    ui,
                    "export-video-format",
                    half,
                    ui::combo_text(shown),
                    shown,
                    |ui| {
                        ui::menu_rows(ui);
                        for (f, label, caption) in [
                            (Format::Mp4, "MP4", "H.264, small"),
                            (Format::Gif, "GIF", "loops, plays anywhere"),
                        ] {
                            let row = ui::MenuRow::new("", label)
                                .note(caption)
                                .selected(v.format == f);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                v.format = f;
                            }
                        }
                    },
                );
            });
        });
        ui.allocate_ui_with_layout(egui::vec2(half, 0.0), column, |ui| {
            ui::labelled(ui, "Size", |ui| {
                let picked = v.options();
                let words = |k: u32| match screen {
                    Some(s) => {
                        let options = mastik_export::video::Options {
                            scale: f64::from(k),
                            ..picked
                        };
                        let (w, h) = mastik_export::video::frame_size(&options, s);
                        format!("{k}× · {w} × {h}")
                    }
                    None => format!("{k}×"),
                };
                let shown = words(v.times);
                ui::fitted_combo(
                    ui,
                    "export-video-size",
                    half,
                    ui::combo_text(&shown),
                    &shown,
                    |ui| {
                        ui::menu_rows(ui);
                        for k in VIDEO_TIMES {
                            let label = words(k);
                            let row = ui::MenuRow::new("", &label).selected(v.times == k);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                v.times = k;
                            }
                        }
                    },
                );
            });
        });
    });
    if ui::switch_row(ui, "Show clicks", v.clicks).clicked() {
        v.clicks = !v.clicks;
    }
    if ui::switch_row(ui, "Device frame", v.device).clicked() {
        v.device = !v.device;
    }
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, PREVIEW_H), egui::Sense::hover());
    ui.painter().rect_filled(rect, ui::BUTTON_R, color::field());
    match card.preview.as_ref().and_then(|(_, t)| t.as_ref()) {
        Some(tex) => {
            let size = tex.resolution_vec2();
            let room = rect.shrink(PREVIEW_INSET).size();
            let k = (room.y / size.y).min(room.x / size.x);
            let at = egui::Rect::from_center_size(rect.center(), size * k);
            ui.painter().image(
                tex.id(),
                at,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
        None => {
            let now = ui.input(|i| i.time);
            let ink = theme::text::faint();
            ui::paint_spinner(ui.painter(), rect.center(), ui::CONTROL_GLYPH_PT, ink, now);
            ui.ctx().request_repaint();
        }
    }
    let secs = takes[v.take].take.length / 1000.0;
    *note = format!("{secs:.1} s at {VIDEO_FPS} fps");
}

/// The Flow map output's body: which flows go in.
fn flow_map_body(
    ui: &mut egui::Ui,
    card: &mut ExportCard,
    all: &[(FlowRef, String)],
    why_not: &mut Option<String>,
) {
    if all.is_empty() {
        ui::empty_note(ui, "Add a flow in prototype mode to export a flow map");
        *why_not = Some("The document has no flow".into());
        return;
    }
    let refs: Vec<FlowRef> = all.iter().map(|(r, _)| *r).collect();
    ui::labelled(ui, "Flows", |ui| {
        if let Some(r) = flow_ticks(ui, all, &card.map_flows, "The map holds at least one flow") {
            let on = card.map_flows.is_empty() || card.map_flows.contains(&r);
            card.map_flows = toggled(&card.map_flows, &refs, r, !on);
        }
    });
    ui::caption_unled(
        ui,
        "Each flow's frames with their connectors, then every interaction in words",
    );
}

/// The flows of `all` as ticked rows, `list` (empty is every one) ticked, the
/// one left ticked alone fixed with `last_tip`. Answers the flow clicked.
fn flow_ticks(
    ui: &mut egui::Ui,
    all: &[(FlowRef, String)],
    list: &[FlowRef],
    last_tip: &str,
) -> Option<FlowRef> {
    let count = match list.is_empty() {
        true => all.len(),
        false => list.len(),
    };
    let w = ui.available_width();
    let mut clicked = None;
    // The rows touch, as a ticked list's do.
    ui.spacing_mut().item_spacing.y = 0.0;
    for (r, words) in all {
        let on = list.is_empty() || list.contains(r);
        let (tick, tip) = match on && count == 1 {
            true => (ui::Tick::Fixed, Some(last_tip)),
            false => (ui::Tick::Open(on), None),
        };
        let row = ui::tick_row(
            ui,
            w,
            tick,
            ui::RowMark::Glyph(icon::PLAY),
            words,
            ui::RowTail::None,
            tip,
        );
        if row.clicked() {
            clicked = Some(*r);
        }
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The HTML file and the flow map need a flow, so on a document without one
    /// the card does not open; a video needs none and opens on its output.
    /// flip: `open_export` refusing every output without a flow → fails at "a video opens".
    #[test]
    fn the_card_opens_on_the_output_asked_for() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.open_export(Output::FlowMap);
        assert!(app.modals.proto_export.is_none(), "no flow, no map");
        app.open_export(Output::Video);
        assert_eq!(
            app.modals.proto_export.as_ref().map(|c| c.output),
            Some(Output::Video),
            "a video opens"
        );
    }

    /// A moving picture drawn far below its size is listed as heavy but offered
    /// no downscale, which the file would not carry out; a still one is.
    /// flip: `heavy_pictures` not asking `pictures::moves` → fails at "a GIF".
    #[test]
    fn a_moving_picture_is_offered_no_downscale() {
        use mastik_core::{ImageEntry, ImageFormat, ImageSource, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut gif = Vec::new();
        {
            let mut enc = image::codecs::gif::GifEncoder::new(&mut gif);
            for px in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                let f = image::RgbaImage::from_pixel(2, 2, image::Rgba(px));
                let delay = image::Delay::from_numer_denom_ms(100, 1);
                enc.encode_frame(image::Frame::from_parts(f, 0, 0, delay))
                    .unwrap();
            }
        }
        let png = crate::app::rgba_to_png(&[0, 255, 0, 255], (1, 1)).unwrap();
        let parent = app.session.doc.first_page();
        let mut ops = Vec::new();
        for (name, bytes, format) in [
            ("moving", gif, ImageFormat::Gif),
            ("still", png, ImageFormat::Png),
        ] {
            let id = ImageId(name.into());
            ops.push(Operation::AddImage {
                id: id.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(bytes.into()),
                    format,
                    width: 4000,
                    height: 4000,
                },
            });
            let layer = app.session.ids.mint();
            ops.push(Operation::CreateNode {
                id: layer,
                parent,
                index: 0,
                kind: mastik_core::NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some(name.into()),
            });
            ops.push(Operation::SetFills {
                id: layer,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(id).into(),
                    visible: true,
                }]),
            });
        }
        assert!(app.session.commit(Transaction(ops)));
        let carried = [
            (ImageId("moving".into()), 1000),
            (ImageId("still".into()), 1000),
        ];
        let heavy = app.heavy_pictures(&carried);
        let moving: Vec<(&str, bool)> = heavy.iter().map(|h| (&*h.id.0, h.moving)).collect();
        assert_eq!(
            moving.len(),
            2,
            "both drawn far below their size: {moving:?}"
        );
        assert!(moving.contains(&("moving", true)), "a GIF: {moving:?}");
        assert!(
            moving.contains(&("still", false)),
            "a still picture: {moving:?}"
        );
    }
}
