//! The eyedropper: picks a colour off anything in
//! the window — onto the selection from the rail (`I`), or into one slot from a
//! colour picker's pick button.
//!
//! **Two sources.** Over the canvas a click asks for the rendered pixel under it
//! and the write waits for that sample ([`PendingPick`]), because the GPU
//! readback lands a frame later (`canvas::CanvasRenderer::request_sample`); it
//! follows a pan or zoom made while armed. Everywhere else a click reads a
//! capture of the window taken while armed ([`Frozen`]): a live capture would
//! always read the loupe, which sits under the pointer.
//!
//! Nothing is previewed on the canvas: a preview would change the very pixels
//! the next sample reads.
//!
//! **A pick snaps** to a colour the document already uses within Colour
//! review's Tight limit, binding when that colour is a variable's; `Ctrl` takes
//! the raw pixel ([`MastikApp::dropper_snap`]).

use crate::app::MastikApp;
use crate::canvas::{LOUPE_SIDE, Sample, SampleKey};
use crate::panels::paint;
use crate::tools::Tool;
use eframe::egui;
use mastik_core::Brush;
use mastik_core::color_review;
use mastik_core::peniko::Color;
use std::sync::Arc;

/// Where an armed eyedropper's pick lands.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DropTarget {
    /// The rail's: each selected layer's top fill, or stroke with Alt.
    Selection,
    /// A picker's pick button: that picker's slot.
    Picker,
}

/// Where a pick reads its colour.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum PickAt {
    /// The canvas: the write needs a sample with this key.
    Canvas(SampleKey),
    /// Anywhere else: this point of the frozen window.
    Window(egui::Pos2),
}

/// A click waiting for the colour under it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct PendingPick {
    pub at: PickAt,
    /// Alt: the top stroke rather than the top fill.
    pub stroke: bool,
    /// Shift: stay armed after the pick.
    pub stay: bool,
    /// Ctrl: the pixel as it is, never snapped to a document colour.
    pub raw: bool,
}

/// The window captured while armed, which every pixel off the canvas is read
/// from. The panels are inert while armed ([`MastikApp::gate_dropper_input`]),
/// so it stays true but for the picker's live preview; a pick that stays armed,
/// a resize or a scale change asks for it again.
#[derive(Default)]
pub(crate) enum Frozen {
    /// Not asked for: the next armed frame is drawn without the loupe and
    /// captured.
    #[default]
    None,
    /// Captured in this pass (`Context::cumulative_pass_nr`), which tags the
    /// request; lands in [`ShotSlot`] once the GPU has copied it.
    Asked(u64, Screen),
    Ready(Arc<egui::ColorImage>, Screen),
}

/// The window's size in points and its scale, which a frozen frame must match.
pub(crate) type Screen = (egui::Rect, f32);

/// Where the screenshot callback leaves its capture, tagged with the pass that
/// asked, so a capture from an earlier arming is not taken for this one.
pub(crate) type ShotSlot = Arc<std::sync::Mutex<Option<(u64, Arc<egui::ColorImage>)>>>;

/// The eyedropper's state on [`MastikApp`]: where it hands back to, the pick in
/// flight and the window it reads.
pub(crate) struct Dropper {
    /// The tool the eyedropper hands back to after a pick, `Escape` or a second `I`.
    pub(crate) returns_to: Tool,
    /// An eyedropper click waiting for the sample under it.
    pub(crate) pick: Option<PendingPick>,
    /// Numbers each eyedropper click, so its sample key is its own (`SampleKey::pick`).
    pub(crate) picks: u64,
    /// The document's colours a pick snaps to, taken at a revision
    /// (`MastikApp::dropper_snap`).
    pub(crate) colours: Option<(u64, Vec<mastik_core::color_review::Swatch>)>,
    /// Where the pointer is while an armed eyedropper hides it from egui
    /// (`MastikApp::gate_dropper_input`).
    pub(crate) pointer: Option<egui::Pos2>,
    /// The window as it stood when the eyedropper armed: what every pick off the
    /// canvas reads ([`Frozen`]).
    pub(crate) frozen: Frozen,
    /// Where the asked capture lands ([`ShotSlot`]).
    pub(crate) shot: ShotSlot,
    /// A press off the canvas while armed, which egui never saw; its release is the
    /// pick (primary) or the way out (secondary).
    pub(crate) press: Option<(egui::Pos2, egui::PointerButton)>,
}

impl Dropper {
    /// Disarmed, handing back to Select.
    pub(crate) fn new() -> Self {
        Self {
            returns_to: Tool::Select,
            pick: None,
            picks: 0,
            colours: None,
            pointer: None,
            frozen: Frozen::default(),
            shot: ShotSlot::default(),
            press: None,
        }
    }
}

/// The loupe's cells, in points.
const CELL: f32 = 8.0;
/// The gap between the loupe and its hex chip.
const CHIP_GAP: f32 = 5.0;
const CHIP_H: f32 = 20.0;

impl MastikApp {
    /// The document colour a sampled pixel snaps to: one the document already
    /// uses, within Colour review's Tight limit whatever the card is set to
    /// (`color_review::snap`), a list's copies' colours counted, since they are
    /// drawn. The census is taken once per revision.
    pub(crate) fn dropper_snap(&mut self, [r, g, b]: [u8; 3]) -> Option<color_review::Swatch> {
        let rev = self.session.revision();
        if self
            .dropper
            .colours
            .as_ref()
            .is_none_or(|(at, _)| *at != rev)
        {
            let doc = &self.session.doc;
            let roots = color_review::roots(doc, None);
            self.dropper.colours = Some((rev, color_review::census_drawn(doc, &roots)));
        }
        let (_, census) = self.dropper.colours.as_ref()?;
        color_review::snap(census, Color::from_rgba8(r, g, b, 255)).cloned()
    }

    /// What an armed eyedropper would pick into, or `None` when it is not armed.
    /// A picker's pick button outranks the rail tool: it is the narrower ask.
    pub(crate) fn dropper_armed(&self) -> Option<DropTarget> {
        if self.doc_now.picker.as_ref().is_some_and(|p| p.picking) {
            Some(DropTarget::Picker)
        } else if self.tool == Tool::Eyedropper {
            Some(DropTarget::Selection)
        } else {
            None
        }
    }

    /// Whether the canvas answers as a selecting tool: the tool selects and no
    /// eyedropper is armed. A picker's pick button arms one with the tool left on
    /// Select, so `Tool::selects` alone would still outline what a hover is over.
    pub(crate) fn selecting(&self) -> bool {
        self.tool.selects() && self.dropper_armed().is_none()
    }

    /// Disarm whichever eyedropper is armed, writing nothing: the picker's pick
    /// button first, then the rail tool, which hands back to the tool it was armed
    /// from. False when neither was.
    pub(crate) fn disarm_dropper(&mut self) -> bool {
        self.dropper.pick = None;
        self.dropper.press = None;
        self.dropper.frozen = Frozen::None;
        if let Some(p) = self.doc_now.picker.as_mut().filter(|p| p.picking) {
            p.picking = false;
            p.preview = None;
            return true;
        }
        if self.tool == Tool::Eyedropper {
            self.tool = self.dropper.returns_to;
            return true;
        }
        false
    }

    /// While an eyedropper is armed, egui sees the pointer only over the canvas.
    /// Elsewhere it is told the pointer is gone and gets no press and no wheel,
    /// so no panel hovers, takes a click or scrolls, and the frozen window stays
    /// true; [`Dropper::pointer`] keeps the position for the loupe. A
    /// click there is the dropper's own: a pick off the frozen window, or with
    /// the secondary button the way out. Run on the raw input, before egui.
    ///
    /// A press egui already has finishes untouched wherever it goes, so a pan
    /// dragged off the canvas still ends — and a release with no press egui saw
    /// is dropped, which is what spends the release of a swallowed press.
    pub(crate) fn gate_dropper_input(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.dropper_armed().is_none() {
            self.dropper.press = None;
            self.dropper.frozen = Frozen::None;
            // Disarmed with the pointer hidden: hand it back where it is, or the
            // panel under it would not hover until it moved.
            if let Some(p) = self.dropper.pointer.take() {
                raw.events.insert(0, egui::Event::PointerMoved(p));
            }
            return;
        }
        let shot = self
            .dropper
            .shot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
        if let Frozen::Asked(n, screen) = self.dropper.frozen
            && let Some((_, image)) = shot.filter(|(pass, _)| *pass == n)
        {
            self.dropper.frozen = Frozen::Ready(image, screen);
        }
        let canvas = self.canvas_rect;
        // The panels all draw in the background layer, and the canvas is the one
        // among them egui keeps; any area above it is chrome, the picker too.
        let live = |p: egui::Pos2| match ctx.layer_id_at(p) {
            Some(l) if l.order != egui::Order::Background => false,
            _ => canvas.contains(p),
        };
        let modifiers = crate::input::modifiers_after(ctx.input(|i| i.modifiers), raw);
        let (mut press, mut released) = (self.dropper.press, None);
        let (mut down, latest) = ctx.input(|i| (i.pointer.any_down(), i.pointer.latest_pos()));
        let mut hidden = self.dropper.pointer;
        // Armed with the pointer resting on a panel — `I`, or the rail's own
        // button: hide it now rather than at its first move. Its `PointerGone` goes
        // in after the pass below, which would read it as the pointer leaving.
        let resting = hidden.is_none() && !down && latest.is_some_and(|p| !live(p));
        if resting {
            hidden = latest;
        }
        let mut at = hidden.or(latest);
        raw.events.retain_mut(|e| match *e {
            egui::Event::PointerMoved(p) => {
                at = Some(p);
                if down || live(p) {
                    hidden = None;
                } else {
                    hidden = Some(p);
                    *e = egui::Event::PointerGone;
                }
                true
            }
            egui::Event::PointerGone => {
                (at, hidden) = (None, None);
                true
            }
            egui::Event::PointerButton {
                pos,
                button,
                pressed,
                ..
            } => {
                let keep = if pressed { down || live(pos) } else { down };
                if keep {
                    down = pressed;
                } else if pressed {
                    press = press.or(Some((pos, button)));
                } else if let Some((at, b)) = press.filter(|&(_, b)| b == button) {
                    press = None;
                    released = Some((at, b));
                }
                keep
            }
            egui::Event::MouseWheel { .. } | egui::Event::Zoom(_) | egui::Event::Rotate(_) => {
                down || at.is_none_or(live)
            }
            _ => true,
        });
        if resting {
            raw.events.insert(0, egui::Event::PointerGone);
        }
        self.dropper.pointer = hidden;
        self.dropper.press = press;
        match released {
            Some((at, egui::PointerButton::Primary)) => {
                self.dropper.pick = Some(PendingPick {
                    at: PickAt::Window(at),
                    stroke: modifiers.alt,
                    stay: modifiers.shift,
                    raw: modifiers.command,
                });
            }
            Some((_, egui::PointerButton::Secondary)) => {
                self.disarm_dropper();
            }
            _ => {}
        }
    }

    /// The canvas's input while an eyedropper is armed: a click asks for the
    /// pixel under it, and nothing else on the canvas answers the press. A
    /// right-click is spent by `cancel_gesture`'s caller before this runs.
    pub(crate) fn dropper_input(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) {
        if !resp.clicked() {
            return;
        }
        let Some(p) = resp.interact_pointer_pos() else {
            return;
        };
        let m = ui.input(|i| i.modifiers);
        self.dropper.picks += 1;
        self.dropper.pick = Some(PendingPick {
            at: PickAt::Canvas(SampleKey {
                pick: self.dropper.picks,
                ..self.sample_key(p, rect, ppp)
            }),
            stroke: m.alt,
            stay: m.shift,
            raw: m.command,
        });
    }

    /// The sample key for the device pixel under `p`, against what the canvas is
    /// showing now.
    pub(crate) fn sample_key(&self, p: egui::Pos2, rect: egui::Rect, ppp: f32) -> SampleKey {
        let (w, h) = self.canvas_px;
        let px = |v: f32, max: u32| ((v * ppp).floor().max(0.0) as u32).min(max.saturating_sub(1));
        SampleKey {
            at: (px(p.x - rect.min.x, w), px(p.y - rect.min.y, h)),
            revision: self.session.revision(),
            page: self.session.page,
            center: self.session.camera.center,
            zoom: self.session.camera.zoom,
            size: self.canvas_px,
            frame: self.canvas.frame(),
            pick: 0,
        }
    }

    /// Land a pick whose sample has arrived: `rgb` is the pixel under the click.
    pub(crate) fn land_pick(&mut self, ctx: &egui::Context, pick: PendingPick, rgb: [u8; 3]) {
        let [r, g, b] = rgb;
        // A document colour a hair away is what was meant; Ctrl takes the pixel.
        let snapped = match pick.raw {
            true => None,
            false => self.dropper_snap(rgb),
        };
        let color = snapped
            .as_ref()
            .map_or(Color::from_rgba8(r, g, b, 255), |s| s.color);
        let var = snapped.and_then(|s| s.var);
        match self.dropper_armed() {
            Some(DropTarget::Picker) => {
                let Some((node, slot)) = self.doc_now.picker.as_ref().map(|p| (p.node, p.slot))
                else {
                    return;
                };
                use mastik_core::PaintTarget as T;
                use paint::PaintSlot as S;
                let label = match slot {
                    S::Fill(_) | S::Selection(T::Fill, _) | S::SelectionAll(T::Fill) => "Fill",
                    S::Stroke(_) | S::Selection(T::Stroke, _) | S::SelectionAll(T::Stroke) => {
                        "Stroke"
                    }
                    _ => "Colour",
                };
                self.session
                    .name_step(label, crate::theme::icon::EYEDROPPER);
                self.write_slot_rgb(node, slot, color, None);
                if !pick.stay
                    && let Some(p) = &mut self.doc_now.picker
                {
                    p.picking = false;
                    p.preview = None;
                }
            }
            Some(DropTarget::Selection) => {
                let ids = self.session.selection.ids().to_vec();
                if ids.is_empty() {
                    let hex = crate::ui::hex_of(color);
                    ctx.copy_text(hex.clone());
                    self.session
                        .info(format!("Copied {hex} · nothing selected"));
                } else {
                    let target = if pick.stroke {
                        mastik_core::PaintTarget::Stroke
                    } else {
                        mastik_core::PaintTarget::Fill
                    };
                    // Snapped to a bound colour, the pick binds rather than copying
                    // — where that variable's scope takes the field, and it draws
                    // the snapped colour in the modes of every target.
                    let field = match pick.stroke {
                        true => mastik_core::variable::Field::Stroke,
                        false => mastik_core::variable::Field::Fill,
                    };
                    let doc = &self.session.doc;
                    let var = var.filter(|v| {
                        doc.variables().get(*v).is_some_and(|x| x.binds(field))
                            && ids.iter().all(|id| {
                                doc.resolve_var(*id, *v)
                                    == Some(mastik_core::variable::Value::Color(color))
                            })
                    });
                    let tx = match var {
                        Some(var) => mastik_core::build::bind_top_paint_all(
                            &self.session.doc,
                            &ids,
                            target,
                            var,
                            &mut self.session.ids,
                        ),
                        None => mastik_core::build::set_top_paint_all(
                            &self.session.doc,
                            &ids,
                            target,
                            |b| Brush::Solid(color.with_alpha(b.map_or(1.0, paint::alpha_of))),
                            &mut self.session.ids,
                        ),
                    };
                    let label = if pick.stroke { "Stroke" } else { "Fill" };
                    self.session
                        .name_step(label, crate::theme::icon::EYEDROPPER);
                    self.commit_edit(tx);
                    self.remember_colour(color);
                }
                if !pick.stay {
                    self.disarm_dropper();
                }
            }
            None => {}
        }
        // Still armed: the pick changed what the panels show, so the frozen
        // window is asked for again on the next frame, which draws the change.
        if self.dropper_armed().is_some() {
            self.dropper.frozen = Frozen::None;
        }
    }

    /// Sample under the pointer, land a waiting pick, feed the picker's preview,
    /// and draw the loupe — once a frame, after the canvas has rendered.
    /// Returns true while a readback or the frozen window is in flight.
    pub(crate) fn dropper_frame(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        rect: egui::Rect,
        ppp: f32,
    ) -> bool {
        let Some(target) = self.dropper_armed() else {
            self.dropper.pick = None;
            self.dropper.frozen = Frozen::None;
            return false;
        };
        let ctx = ui.ctx().clone();
        let screen: Screen = (ctx.content_rect(), ctx.pixels_per_point());
        if matches!(&self.dropper.frozen, Frozen::Asked(_, s) | Frozen::Ready(_, s) if *s != screen)
        {
            self.dropper.frozen = Frozen::None;
        }
        // This frame is the one captured, so it draws no loupe.
        let pass = ctx.cumulative_pass_nr();
        let freezing = matches!(self.dropper.frozen, Frozen::None);
        if freezing {
            let (slot, repaint) = (self.dropper.shot.clone(), ctx.clone());
            ctx.request_screenshot(move |image| {
                *slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some((pass, image));
                repaint.request_repaint();
            });
            self.dropper.frozen = Frozen::Asked(pass, screen);
        }
        let frozen = match &self.dropper.frozen {
            Frozen::Ready(image, (_, ppp)) => Some((image.clone(), *ppp)),
            _ => None,
        };
        // Off the canvas egui is told the pointer is gone (`gate_dropper_input`).
        let pointer = ctx.pointer_hover_pos().or(self.dropper.pointer);
        let over_canvas = pointer
            .filter(|_| resp.hovered())
            .filter(|p| rect.contains(*p));
        let camera = self.session.camera;
        let backdrop = self.session.preview_ground();
        // Ask for frames until the capture lands, but not forever: a surface
        // format egui cannot capture never answers.
        let mut busy = matches!(self.dropper.frozen, Frozen::Asked(at, _) if pass < at + 30);
        self.reaim_pick(&camera);
        // The pick first: it is the sample that must land, and the hover is
        // usually the same pixel.
        let want = self
            .dropper
            .pick
            .and_then(|p| match p.at {
                PickAt::Canvas(key) => Some(key),
                PickAt::Window(_) => None,
            })
            .or_else(|| over_canvas.map(|p| self.sample_key(p, rect, ppp)));
        if let Some(key) = want {
            let (doc, res, _) = self.session.render_inputs();
            busy |= self.canvas.request_sample(key, doc, res, &camera, backdrop);
        }
        if let Some(pick) = self.dropper.pick {
            let landed = match pick.at {
                PickAt::Canvas(key) => self
                    .canvas
                    .sample()
                    .filter(|s| s.key == key)
                    .map(|s| s.center()),
                PickAt::Window(p) => frozen
                    .as_ref()
                    .map(|(image, ppp)| center(&window_region(image, p, *ppp))),
            };
            match landed {
                Some(Some(rgb)) => {
                    self.dropper.pick = None;
                    self.land_pick(&ctx, pick, rgb);
                }
                Some(None) => self.dropper.pick = None,
                None => {}
            }
        }
        let window = frozen.as_ref().and_then(|(image, ppp)| {
            let p = pointer.filter(|_| over_canvas.is_none())?;
            Some(window_region(image, p, *ppp))
        });
        // The picker shows what the loupe shows; with nothing under the pointer
        // yet, its own colour.
        //
        // ⚠️ **On the canvas, the latest sample, not the one for this pixel.**
        // Each pixel of movement starts a readback that lands a frame later, and
        // waiting for the matching one put the slot's own colour back for that
        // frame: the picker flickered on every move. Headless samples land at
        // once, so no test here can see this.
        let hovered = match &window {
            Some(px) => center(px),
            None => over_canvas
                .and(self.canvas.sample())
                .and_then(Sample::center),
        };
        if target == DropTarget::Picker
            && let Some(p) = &mut self.doc_now.picker
        {
            p.preview = hovered;
        }
        let Some(p) = pointer else { return busy };
        // What a click here would apply, for the chip: the snapped document
        // colour unless Ctrl is held.
        let raw = ctx.input(|i| i.modifiers.command);
        let chip = |app: &mut Self, rgb: Option<[u8; 3]>| {
            let rgb = rgb?;
            let snapped = match raw {
                true => None,
                false => app.dropper_snap(rgb),
            };
            Some(match snapped {
                Some(s) => Chip {
                    color: s.color,
                    text: s
                        .var
                        .and_then(|v| app.session.doc.variables().get(v))
                        .map_or_else(|| crate::ui::hex_of(s.color), |v| v.name.clone()),
                    snapped: true,
                },
                None => {
                    let [r, g, b] = rgb;
                    let color = Color::from_rgba8(r, g, b, 255);
                    Chip {
                        color,
                        text: crate::ui::hex_of(color),
                        snapped: false,
                    }
                }
            })
        };
        if over_canvas.is_some() {
            if !freezing {
                let rgb = self.canvas.sample().and_then(Sample::center);
                let chip = chip(self, rgb);
                let sample = self.canvas.sample().map(|s| s.pixels.as_slice());
                draw_loupe(&ctx, p, sample, chip, ctx.content_rect());
            }
        } else if let Some(px) = &window {
            ctx.set_cursor_icon(egui::CursorIcon::None);
            let chip = chip(self, center(px));
            draw_loupe(&ctx, p, Some(px), chip, ctx.content_rect());
        } else {
            // Until the frozen window lands there is nothing to read off the
            // canvas, and the dropper's own cursor stands in for the loupe.
            ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            ctx.set_cursor_image(self.cursors.image(&ctx, crate::cursor::Bitmap::Eyedropper));
        }
        busy
    }

    /// Re-aim a canvas pick made under another camera or canvas size at the
    /// pixel now showing the world point it was clicked on, or drop it when that
    /// point has left the canvas. A pick waiting behind a hover readback is
    /// copied a frame late, off that frame's render, so a pan or zoom in between
    /// would otherwise read whatever now sits under the old screen spot.
    fn reaim_pick(&mut self, camera: &crate::view::Camera) {
        let Some(PendingPick {
            at: PickAt::Canvas(key),
            ..
        }) = &mut self.dropper.pick
        else {
            return;
        };
        let size = self.canvas_px;
        if (key.center, key.zoom, key.size) == (camera.center, camera.zoom, size) {
            return;
        }
        let then = crate::view::Camera {
            center: key.center,
            zoom: key.zoom,
        };
        let at = mastik_core::kurbo::Vec2::new(key.at.0 as f64 + 0.5, key.at.1 as f64 + 0.5);
        let now = camera.world_to_screen(then.screen_to_world(at, key.size), size);
        let inside = |v: f64, max: u32| (0.0..max as f64).contains(&v);
        if !(inside(now.x, size.0) && inside(now.y, size.1)) {
            self.dropper.pick = None;
            return;
        }
        key.at = (now.x.floor() as u32, now.y.floor() as u32);
        (key.center, key.zoom, key.size) = (camera.center, camera.zoom, size);
    }
}

/// The loupe's pixels round `at` (in points) off a frozen window captured at
/// `ppp` pixels per point; `None` past its edge.
fn window_region(image: &egui::ColorImage, at: egui::Pos2, ppp: f32) -> Vec<Option<[u8; 3]>> {
    let half = (LOUPE_SIDE / 2) as i64;
    let [w, h] = image.resolution().map(|v| v as i64);
    let (cx, cy) = ((at.x * ppp).floor() as i64, (at.y * ppp).floor() as i64);
    (-half..=half)
        .flat_map(|dy| (-half..=half).map(move |dx| (cx + dx, cy + dy)))
        .map(|(x, y)| {
            ((0..w).contains(&x) && (0..h).contains(&y)).then(|| {
                let c = image.pixels()[(y * w + x) as usize];
                [c.r(), c.g(), c.b()]
            })
        })
        .collect()
}

/// A loupe's hotspot colour.
fn center(pixels: &[Option<[u8; 3]>]) -> Option<[u8; 3]> {
    pixels[(LOUPE_SIDE * LOUPE_SIDE / 2) as usize]
}

/// The painter the loupe and its chip draw with, over every panel and popover.
fn loupe_painter(ctx: &egui::Context) -> egui::Painter {
    ctx.layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("eyedropper-loupe"),
    ))
}

/// The loupe centred on the hotspot `at`, with `chip` under it — above it
/// where the chip would leave `screen`. `pixels` are
/// [`LOUPE_SIDE`]² row-major; before the first sample lands it is an empty
/// frame with no chip.
///
/// **Two rims, dark outside light**, under a soft shadow: whatever the ground,
/// one of the pair contrasts with it, so the loupe never dissolves into a
/// flat colour the way a single light hairline did over a pale page.
fn draw_loupe(
    ctx: &egui::Context,
    at: egui::Pos2,
    pixels: Option<&[Option<[u8; 3]>]>,
    chip: Option<Chip>,
    screen: egui::Rect,
) {
    let painter = loupe_painter(ctx);
    let side = LOUPE_SIDE as f32 * CELL;
    let loupe = egui::Rect::from_center_size(at, egui::vec2(side, side));
    let radius = egui::CornerRadius::same(8);
    painter.add(
        egui::epaint::Shadow {
            offset: [0, 4],
            blur: 14,
            spread: 0,
            color: egui::Color32::from_black_alpha(90),
        }
        .as_shape(loupe, radius),
    );
    painter.rect_filled(loupe, radius, egui::Color32::from_gray(18));
    if let Some(pixels) = pixels {
        for (i, px) in pixels.iter().enumerate() {
            let Some([r, g, b]) = *px else { continue };
            let (x, y) = (
                (i as u32 % LOUPE_SIDE) as f32,
                (i as u32 / LOUPE_SIDE) as f32,
            );
            let cell = egui::Rect::from_min_size(
                loupe.min + egui::vec2(x * CELL, y * CELL),
                egui::vec2(CELL, CELL),
            );
            // The four corner cells take the rim's rounding, or their
            // square corners would show past it.
            let last = (LOUPE_SIDE - 1) as f32;
            let round = |on: bool| if on { radius.nw } else { 0 };
            let corners = egui::CornerRadius {
                nw: round(x == 0.0 && y == 0.0),
                ne: round(x == last && y == 0.0),
                sw: round(x == 0.0 && y == last),
                se: round(x == last && y == last),
            };
            painter.rect_filled(cell, corners, egui::Color32::from_rgb(r, g, b));
        }
        let mid = (LOUPE_SIDE / 2) as f32 * CELL;
        let hot =
            egui::Rect::from_min_size(loupe.min + egui::vec2(mid, mid), egui::vec2(CELL, CELL));
        painter.rect_stroke(
            hot.expand(1.0),
            0.0,
            egui::Stroke::new(1.0, egui::Color32::from_black_alpha(178)),
            egui::StrokeKind::Outside,
        );
        painter.rect_stroke(
            hot,
            0.0,
            egui::Stroke::new(1.5, egui::Color32::WHITE),
            egui::StrokeKind::Outside,
        );
    }
    painter.rect_stroke(
        loupe,
        radius,
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(190)),
        egui::StrokeKind::Outside,
    );
    painter.rect_stroke(
        loupe.expand(1.0),
        egui::CornerRadius::same(9),
        egui::Stroke::new(1.0, egui::Color32::from_black_alpha(150)),
        egui::StrokeKind::Outside,
    );
    let below = loupe.bottom() + CHIP_GAP + CHIP_H <= screen.bottom();
    let top = if below {
        loupe.bottom() + CHIP_GAP
    } else {
        loupe.top() - CHIP_GAP - CHIP_H
    };
    if let Some(chip) = chip.filter(|_| pixels.is_some()) {
        draw_chip(&painter, at.x, top, &chip);
    }
}

/// What the chip under the loupe says: the colour a click would apply, by name.
struct Chip {
    color: Color,
    /// Its hex, or its variable's name when it snapped to a bound colour.
    text: String,
    /// Snapped to a document colour: the chip wears the magnet.
    snapped: bool,
}

/// The chip under the loupe — swatch and name, and the magnet when it snapped —
/// centred on `x` with its top at `top`.
fn draw_chip(painter: &egui::Painter, x: f32, top: f32, c: &Chip) {
    let font = egui::FontId::proportional(crate::ui::CAPTION_PT);
    let galley = painter.layout_no_wrap(c.text.clone(), font, egui::Color32::WHITE);
    let swatch = 10.0 + 5.0;
    let magnet = if c.snapped { 12.0 + 5.0 } else { 0.0 };
    let w = galley.size().x + swatch + magnet + 12.0;
    let chip = egui::Rect::from_min_size(egui::pos2(x - w / 2.0, top), egui::vec2(w, CHIP_H));
    painter.rect(
        chip,
        egui::CornerRadius::same(5),
        egui::Color32::from_rgba_unmultiplied(18, 18, 20, 235),
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(31)),
        egui::StrokeKind::Inside,
    );
    let x = chip.left() + 6.0;
    let sw =
        egui::Rect::from_min_size(egui::pos2(x, chip.center().y - 5.0), egui::vec2(10.0, 10.0));
    painter.rect(
        sw,
        egui::CornerRadius::same(3),
        crate::ui::color_to_egui(c.color),
        egui::Stroke::new(1.0, egui::Color32::from_white_alpha(64)),
        egui::StrokeKind::Inside,
    );
    let x = x + swatch;
    let text_w = galley.size().x;
    painter.galley(
        egui::pos2(x, chip.center().y - galley.size().y / 2.0),
        galley,
        egui::Color32::WHITE,
    );
    if c.snapped {
        painter.text(
            egui::pos2(x + text_w + 5.0 + 6.0, chip.center().y),
            egui::Align2::CENTER_CENTER,
            crate::theme::icon::MAGNET,
            crate::theme::icon_font(12.0),
            crate::theme::color::accent_200(),
        );
    }
}

#[cfg(test)]
mod tests {
    //! The eyedropper end to end on a headless app: real clicks through
    //! `canvas_ui`, sampled through the CPU path (`canvas::cpu_region`).
    //!
    //! Plain backticks: a `#[cfg(test)]` module is invisible to `cargo doc`.
    use super::*;
    use crate::panels::{PaintSlot, Picker};
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Document, Fill, NodeId, NodeKind, Operation, Transaction};

    const RECT: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(800.0, 600.0),
    };
    const BLUE: [u8; 3] = [0x6D, 0x8C, 0xD9];
    const ON_BLUE: egui::Pos2 = egui::pos2(250.0, 50.0);

    /// Two 100×100 rects at world (0,0) and (200,0) — on screen at the same
    /// points under the default camera. `a` is red at 40%, `b` opaque blue, and
    /// `a` is selected.
    fn app(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let rect = |id, index, x: f64| Operation::CreateNode {
            id,
            parent: root,
            index,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, 0.0))),
            name: None,
        };
        let paint = |id, c: Color| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: Brush::Solid(c).into(),
                visible: true,
            }]),
        };
        let [r, g, bl] = BLUE;
        doc.apply(&Transaction(vec![
            rect(a, 0, 0.0),
            rect(b, 1, 200.0),
            paint(a, Color::from_rgba8(255, 0, 0, 102)),
            paint(b, Color::from_rgba8(r, g, bl, 255)),
        ]))
        .expect("build the fixture");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(a);
        (app, a, b)
    }

    fn frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        held(ctx, app, events, egui::Modifiers::NONE);
    }

    /// One frame with `modifiers` held — what `i.modifiers` reads, which the
    /// button event's own field does not set.
    fn held(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let _ = ctx.run_ui(
            crate::input::with_modifiers(
                egui::RawInput {
                    screen_rect: Some(RECT),
                    events,
                    ..Default::default()
                },
                modifiers,
            ),
            |ui| app.canvas_ui(ui),
        );
    }

    /// Move to `at`, press and release the primary button there with
    /// `modifiers` held, and settle.
    fn click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2, modifiers: egui::Modifiers) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        held(ctx, app, vec![button(true)], modifiers);
        held(ctx, app, vec![button(false)], modifiers);
        frame(ctx, app, Vec::new());
    }

    fn top_fill(app: &MastikApp, id: NodeId) -> Option<[u8; 4]> {
        let fills = &app.session.doc.get(id)?.paint().fills;
        match fills.last()?.brush.literal()? {
            Brush::Solid(c) => Some(c.to_rgba8().to_u8_array()),
            _ => None,
        }
    }

    /// **A rail pick recolours the selection's top fill and keeps its opacity**,
    /// as one undo step, and hands back to the tool it came from.
    /// flip: `land_pick` writing `Brush::Solid(color)` → fails at the alpha.
    #[test]
    fn a_rail_pick_paints_the_top_fill_and_keeps_its_opacity() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Scale);
        app.choose_tool(Tool::Eyedropper);
        assert_eq!(app.dropper_armed(), Some(DropTarget::Selection));
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::NONE);
        let [r, g, b] = BLUE;
        assert_eq!(
            top_fill(&app, a),
            Some([r, g, b, 102]),
            "blue, at a's own 40%"
        );
        assert_eq!(
            app.tool,
            Tool::Scale,
            "one shot: back to the tool it came from"
        );
        assert_eq!(
            app.session.selection.ids(),
            &[a],
            "the click selected nothing"
        );
        assert!(app.session.undo(), "one step to undo");
        assert_eq!(top_fill(&app, a), Some([255, 0, 0, 102]));
        assert!(!app.session.undo(), "and only one");
    }

    /// **Shift keeps the rail tool armed** for another pick.
    /// flip: `land_pick` ignoring `stay` → fails at the tool.
    #[test]
    fn shift_keeps_it_armed() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::SHIFT);
        assert!(
            top_fill(&app, a).is_some_and(|c| c[..3] == BLUE),
            "the pick landed"
        );
        assert_eq!(app.tool, Tool::Eyedropper);
    }

    /// **Alt writes the top stroke**, adding one to a layer that has none, and
    /// leaves the fill alone.
    /// flip: `dropper_input` ignoring Alt → fails at the stroke.
    #[test]
    fn alt_paints_the_top_stroke() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::ALT);
        let node = app.session.doc.get(a).expect("a");
        let stroke = node.paint().strokes.last().expect("a stroke was added");
        let Some(Brush::Solid(c)) = stroke.brush.literal() else {
            panic!("a solid stroke")
        };
        assert_eq!(c.to_rgba8().to_u8_array()[..3], BLUE);
        assert_eq!(
            top_fill(&app, a),
            Some([255, 0, 0, 102]),
            "the fill is untouched"
        );
    }

    /// **With nothing selected the pick is copied, not written.**
    /// flip: `land_pick`'s empty-selection arm removed → fails at the status.
    #[test]
    fn nothing_selected_copies_the_hex_and_writes_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        app.session.selection.clear();
        app.choose_tool(Tool::Eyedropper);
        let revision = app.session.revision();
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::NONE);
        assert_eq!(
            app.session.status().text,
            "Copied 6D8CD9 · nothing selected"
        );
        assert_eq!(app.session.revision(), revision, "nothing written");
    }

    /// **`I` toggles the rail tool back to the tool it was armed from, and
    /// `Escape` does the same.**
    /// flip: `choose_tool`'s toggle arm removed → fails at the second `I`.
    #[test]
    fn i_and_escape_hand_back_to_the_previous_tool() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        app.choose_tool(Tool::Hand);
        app.choose_tool(Tool::Eyedropper);
        app.choose_tool(Tool::Eyedropper);
        assert_eq!(app.tool, Tool::Hand, "a second I");
        app.choose_tool(Tool::Eyedropper);
        app.escape(&ctx);
        assert_eq!(app.tool, Tool::Hand, "Escape");
        assert_eq!(
            app.session.selection.ids().len(),
            1,
            "and only one rung was spent"
        );
    }

    /// **A picker's pick writes its own slot**, keeps that paint's alpha, and
    /// leaves the picker open and disarmed.
    /// flip: `land_pick`'s `Picker` arm not disarming → fails at `picking`.
    #[test]
    fn a_picker_pick_writes_its_slot_and_stays_open() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let mut picker = Picker::new(a, PaintSlot::Fill(0), egui::pos2(500.0, 300.0));
        picker.picking = true;
        app.doc_now.picker = Some(picker);
        assert_eq!(app.dropper_armed(), Some(DropTarget::Picker));
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::NONE);
        let [r, g, b] = BLUE;
        assert_eq!(top_fill(&app, a), Some([r, g, b, 102]));
        let p = app.doc_now.picker.as_ref().expect("still open");
        assert!(!p.picking, "disarmed by the pick");
        assert_eq!(app.tool, Tool::Select, "the tool never moved");
    }

    /// **Hovering previews into the picker only**: the picker reads the colour,
    /// the document does not.
    /// flip: `dropper_frame` not setting `preview` → fails at the preview.
    #[test]
    fn hovering_previews_in_the_picker_and_writes_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let mut picker = Picker::new(a, PaintSlot::Fill(0), egui::pos2(500.0, 300.0));
        picker.picking = true;
        app.doc_now.picker = Some(picker);
        let revision = app.session.revision();
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            app.doc_now.picker.as_ref().and_then(|p| p.preview),
            Some(BLUE)
        );
        assert_eq!(app.session.revision(), revision, "nothing written");
    }

    /// **`Escape` disarms the pick button before it closes the picker**: one
    /// rung a press.
    /// flip: the `disarm_dropper` rung removed from `escape` → fails at the
    /// picker being closed by the first press.
    #[test]
    fn escape_disarms_the_pick_button_before_closing_the_picker() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        let mut picker = Picker::new(a, PaintSlot::Fill(0), egui::pos2(500.0, 300.0));
        picker.picking = true;
        app.doc_now.picker = Some(picker);
        app.escape(&ctx);
        let p = app
            .doc_now
            .picker
            .as_ref()
            .expect("the first press leaves the picker open");
        assert!(!p.picking);
        app.escape(&ctx);
        assert!(app.doc_now.picker.is_none(), "the second closes it");
    }

    /// **A pick reads afresh, never the hover's sample**: pixels that moved
    /// without the revision moving (typing, a preview) must not land stale.
    /// flip: `dropper_input` minting no `pick` number → fails at the colour.
    #[test]
    fn a_pick_reads_afresh_when_pixels_moved_under_a_still_pointer() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            app.canvas.sample().and_then(|s| s.center()),
            Some(BLUE),
            "fixture"
        );
        // Repaint b green behind the session's back: the pixels change and the
        // revision does not, which is what an uncommitted change looks like here.
        let revision = app.session.revision();
        app.session
            .doc
            .apply(&Transaction(vec![Operation::SetFills {
                id: b,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: Brush::Solid(Color::from_rgba8(0, 255, 0, 255)).into(),
                    visible: true,
                }]),
            }]))
            .expect("repaint b");
        assert_eq!(
            app.session.revision(),
            revision,
            "fixture: the revision stood still"
        );
        click(&ctx, &mut app, ON_BLUE, egui::Modifiers::NONE);
        assert_eq!(
            top_fill(&app, a),
            Some([0, 255, 0, 102]),
            "green, not the stale blue"
        );
    }

    /// **A picker's pick button stops the canvas answering as Select**, as the
    /// rail tool does by not selecting: no hover outline, no spacing band.
    /// flip: `selecting` reading only `Tool::selects` → fails at the picker.
    #[test]
    fn a_picking_picker_stops_the_canvas_selecting() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        assert!(app.selecting(), "fixture: Select, nothing armed");
        let mut picker = Picker::new(a, PaintSlot::Fill(0), egui::pos2(500.0, 300.0));
        picker.picking = true;
        app.doc_now.picker = Some(picker);
        assert_eq!(app.tool, Tool::Select, "fixture: the tool never moved");
        assert!(!app.selecting());
    }

    fn gate(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> Vec<egui::Event> {
        let mut raw = egui::RawInput {
            events,
            ..Default::default()
        };
        app.gate_dropper_input(ctx, &mut raw);
        raw.events
    }

    fn button(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    const SCREEN: egui::Rect = egui::Rect {
        min: egui::Pos2::ZERO,
        max: egui::Pos2::new(1320.0, 820.0),
    };
    /// Over the canvas, the layers panel, the inspector and the picker under
    /// `SCREEN`.
    const ON_CANVAS: egui::Pos2 = egui::pos2(600.0, 300.0);
    const ON_LAYERS: egui::Pos2 = egui::pos2(150.0, 300.0);
    const ON_INSPECTOR: egui::Pos2 = egui::pos2(1205.0, 165.0);
    const ON_PICKER: egui::Pos2 = egui::pos2(1000.0, 400.0);

    /// The fixture with a picker picking, laid out by whole app frames so
    /// `layer_id_at` sees the real layers. A context that never drew a frame has
    /// none, and over none the gate's question has a different answer.
    fn laid_out(ctx: &egui::Context) -> MastikApp {
        crate::theme::install(ctx);
        let (mut app, a, _) = app(ctx);
        let mut picker = Picker::new(a, PaintSlot::Fill(0), egui::pos2(900.0, 300.0));
        picker.picking = true;
        app.doc_now.picker = Some(picker);
        let mut f = eframe::Frame::_new_kittest();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                ..Default::default()
            };
            let _ = ctx.run_ui(raw, |ui| eframe::App::ui(&mut app, ui, &mut f));
        }
        let layer = |p| ctx.layer_id_at(p).map(|l| l.id);
        assert_eq!(
            layer(ON_CANVAS),
            Some(egui::Id::unique("background")),
            "fixture"
        );
        assert_eq!(
            layer(ON_LAYERS),
            Some(egui::Id::unique("background")),
            "fixture"
        );
        assert!(!app.canvas_rect.contains(ON_LAYERS), "fixture");
        assert_eq!(
            layer(ON_INSPECTOR),
            Some(egui::Id::unique("inspector")),
            "fixture"
        );
        assert_eq!(
            layer(ON_PICKER),
            Some(crate::panels::picker_layer_id()),
            "fixture"
        );
        app
    }

    /// **Off the canvas an armed dropper hides the pointer from egui and keeps
    /// its click and wheel** — over a panel and over the inspector — keeping the
    /// position for the loupe and the click as a window pick; disarming hands
    /// the pointer back.
    /// flip: `gate_dropper_input`'s `live` answering true → fails at the gone.
    #[test]
    fn off_the_canvas_the_panels_get_no_pointer() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: egui::vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let out = gate(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(ON_LAYERS),
                button(ON_LAYERS, true),
                button(ON_LAYERS, false),
                wheel,
                egui::Event::PointerMoved(ON_INSPECTOR),
                button(ON_INSPECTOR, true),
                button(ON_INSPECTOR, false),
            ],
        );
        assert_eq!(out, vec![egui::Event::PointerGone; 2]);
        assert_eq!(app.dropper.pointer, Some(ON_INSPECTOR));
        assert_eq!(
            app.dropper.pick.map(|p| p.at),
            Some(PickAt::Window(ON_INSPECTOR)),
            "the last click is the dropper's"
        );
        assert!(app.disarm_dropper(), "fixture: disarmed");
        let out = gate(&ctx, &mut app, Vec::new());
        assert_eq!(out, vec![egui::Event::PointerMoved(ON_INSPECTOR)]);
        assert_eq!(app.dropper.pointer, None);
    }

    /// **Over the canvas everything passes, and a press made on the canvas
    /// finishes off it** — a pan dragged past the canvas still gets its
    /// release. The picking picker is pickable, not clickable.
    /// flip: `live` taking the background layer for chrome → fails at the first
    /// move; the `PointerMoved` arm ignoring `down` → fails at the drag; `live`
    /// answering true over the picker → fails at the picker.
    #[test]
    fn the_canvas_gets_the_pointer_and_the_picker_does_not() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let events = vec![
            egui::Event::PointerMoved(ON_CANVAS),
            button(ON_CANVAS, true),
            egui::Event::PointerMoved(ON_LAYERS),
            button(ON_LAYERS, false),
        ];
        assert_eq!(gate(&ctx, &mut app, events.clone()), events);
        assert_eq!(app.dropper.pointer, None);
        let out = gate(
            &ctx,
            &mut app,
            vec![
                egui::Event::PointerMoved(ON_PICKER),
                button(ON_PICKER, true),
                button(ON_PICKER, false),
            ],
        );
        assert_eq!(out, vec![egui::Event::PointerGone], "the picker");
        assert_eq!(
            app.dropper.pick.map(|p| p.at),
            Some(PickAt::Window(ON_PICKER))
        );
    }

    const GREEN: [u8; 3] = [0x2E, 0xB8, 0x6E];

    /// One whole app frame at `SCREEN`, through the gate as eframe runs it.
    fn app_frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> egui::FullOutput {
        let mut raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events: [egui::Event::ModifiersChanged(modifiers)]
                .into_iter()
                .chain(events)
                .collect(),
            ..Default::default()
        };
        app.gate_dropper_input(ctx, &mut raw);
        let mut f = eframe::Frame::_new_kittest();
        ctx.run_ui(raw, |ui| eframe::App::ui(app, ui, &mut f))
    }

    /// Move to `at`, then press and release `which` there, each in a frame.
    fn app_click(
        ctx: &egui::Context,
        app: &mut MastikApp,
        at: egui::Pos2,
        which: egui::PointerButton,
        modifiers: egui::Modifiers,
    ) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: which,
            pressed,
            modifiers,
        };
        app_frame(ctx, app, vec![egui::Event::PointerMoved(at)], modifiers);
        app_frame(ctx, app, vec![press(true)], modifiers);
        app_frame(ctx, app, vec![press(false)], modifiers);
        app_frame(ctx, app, Vec::new(), modifiers);
    }

    /// Land the capture eframe answers a pending ask with, tagged `pass`:
    /// `SCREEN` in grey, with `GREEN` round `ON_LAYERS`.
    fn capture(app: &MastikApp, pass: u64) {
        let w = SCREEN.width() as usize;
        let mut image =
            egui::ColorImage::filled([w, SCREEN.height() as usize], egui::Color32::from_gray(40));
        let [r, g, b] = GREEN;
        for y in 290..310 {
            for x in 140..160 {
                image.pixels_mut()[y * w + x] = egui::Color32::from_rgb(r, g, b);
            }
        }
        *app.dropper.shot.lock().unwrap() = Some((pass, Arc::new(image)));
    }

    fn asked(app: &MastikApp) -> u64 {
        match app.dropper.frozen {
            Frozen::Asked(pass, _) => pass,
            _ => panic!("fixture: a capture is asked for"),
        }
    }

    /// **Off the canvas a click picks off the frozen window**: the layers panel's
    /// pixel lands in the picker's slot, and a capture tagged for another ask is
    /// not taken for this one.
    /// flip: `gate_dropper_input` ignoring the tag → fails at the stale capture.
    #[test]
    fn off_the_canvas_a_pick_reads_the_frozen_window() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let a = app.doc_now.picker.as_ref().expect("fixture").node;
        let pass = asked(&app);
        capture(&app, pass + 1);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        assert!(
            matches!(app.dropper.frozen, Frozen::Asked(..)),
            "a stale capture is not this one"
        );
        capture(&app, pass);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        assert!(matches!(app.dropper.frozen, Frozen::Ready(..)));
        app_click(
            &ctx,
            &mut app,
            ON_LAYERS,
            egui::PointerButton::Primary,
            egui::Modifiers::NONE,
        );
        let [r, g, b] = GREEN;
        assert_eq!(top_fill(&app, a), Some([r, g, b, 102]), "green, at a's 40%");
        assert!(
            !app.doc_now.picker.as_ref().expect("still open").picking,
            "disarmed by the pick"
        );
        assert!(
            matches!(app.dropper.frozen, Frozen::None),
            "disarming drops the frozen window"
        );
    }

    /// **Hovering off the canvas previews the frozen pixel in the picker.**
    /// flip: `dropper_frame`'s `hovered` reading only the canvas → fails here.
    #[test]
    fn hovering_off_the_canvas_previews_the_frozen_pixel() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let pass = asked(&app);
        capture(&app, pass);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        app_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(ON_LAYERS)],
            egui::Modifiers::NONE,
        );
        assert_eq!(
            app.doc_now.picker.as_ref().and_then(|p| p.preview),
            Some(GREEN)
        );
    }

    /// **A right-click off the canvas is the way out**: it disarms and writes
    /// nothing, as the picker's own button is no longer clickable.
    /// flip: the `Secondary` arm of `gate_dropper_input`'s release removed →
    /// fails at `picking`.
    #[test]
    fn a_right_click_off_the_canvas_disarms() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let pass = asked(&app);
        capture(&app, pass);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        let revision = app.session.revision();
        app_click(
            &ctx,
            &mut app,
            ON_LAYERS,
            egui::PointerButton::Secondary,
            egui::Modifiers::NONE,
        );
        assert!(!app.doc_now.picker.as_ref().expect("still open").picking);
        assert_eq!(app.session.revision(), revision, "nothing written");
    }

    /// **Leaving the editor disarms the rail tool**: on the library a click off
    /// the old canvas reaches egui, and none is kept as a pick.
    /// flip: `go_to_dashboard` not calling `disarm_dropper` → fails at the events.
    #[test]
    fn leaving_the_editor_disarms_the_eyedropper() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        app.doc_now.picker = None;
        app.choose_tool(Tool::Hand);
        app.choose_tool(Tool::Eyedropper);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        assert!(
            matches!(app.dropper.frozen, Frozen::Asked(..)),
            "fixture: armed"
        );
        app.go_to_dashboard();
        let events = vec![
            egui::Event::PointerMoved(ON_LAYERS),
            button(ON_LAYERS, true),
            button(ON_LAYERS, false),
        ];
        assert_eq!(gate(&ctx, &mut app, events.clone()), events);
        assert_eq!(app.dropper.pick, None);
        assert_eq!(app.tool, Tool::Hand, "handed back");
    }

    /// **Armed with the pointer resting on a panel, the pointer is hidden at
    /// once**, not at its first move.
    /// flip: `gate_dropper_input`'s resting-pointer branch removed → fails at the
    /// events.
    #[test]
    fn arming_over_a_panel_hides_the_resting_pointer() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        app.doc_now.picker = None;
        let none = egui::Modifiers::NONE;
        app_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(ON_LAYERS)],
            none,
        );
        app_frame(&ctx, &mut app, Vec::new(), none);
        assert_eq!(app.dropper.pointer, None, "fixture: not armed yet");
        app.choose_tool(Tool::Eyedropper);
        assert_eq!(
            gate(&ctx, &mut app, Vec::new()),
            vec![egui::Event::PointerGone]
        );
        assert_eq!(app.dropper.pointer, Some(ON_LAYERS));
    }

    /// **A pick that stays armed asks for the window again**, since the panels
    /// now show what it wrote.
    /// flip: `land_pick` not resetting `dropper.frozen` → fails at `Asked`.
    #[test]
    fn a_shift_pick_refreezes_the_window() {
        let ctx = crate::theme::test_context();
        let mut app = laid_out(&ctx);
        let pass = asked(&app);
        capture(&app, pass);
        app_frame(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
        app_click(
            &ctx,
            &mut app,
            ON_LAYERS,
            egui::PointerButton::Primary,
            egui::Modifiers::SHIFT,
        );
        assert!(
            app.doc_now.picker.as_ref().expect("open").picking,
            "still armed"
        );
        assert!(asked(&app) > pass, "asked again after the pick");
    }

    /// The loupe's dark body among a frame's shapes.
    fn has_loupe(out: &egui::FullOutput) -> bool {
        let side = LOUPE_SIDE as f32 * CELL;
        out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Rect(r) => {
                r.rect.size() == egui::vec2(side, side) && r.fill == egui::Color32::from_gray(18)
            }
            _ => false,
        })
    }

    fn asks_capture(out: &egui::FullOutput) -> bool {
        out.viewport_output
            .get(&egui::ViewportId::ROOT)
            .is_some_and(|v| {
                v.commands
                    .iter()
                    .any(|c| matches!(c, egui::ViewportCommand::Screenshot(_)))
            })
    }

    /// **The captured frame is drawn without the loupe**, which is back on the
    /// next; a resize asks again.
    /// flip: `dropper_frame` drawing the canvas loupe while `freezing` → fails
    /// at the first frame.
    #[test]
    fn the_captured_frame_has_no_loupe() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _, _) = app(&ctx);
        let none = egui::Modifiers::NONE;
        app_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(ON_CANVAS)],
            none,
        );
        app_frame(&ctx, &mut app, Vec::new(), none);
        app.choose_tool(Tool::Eyedropper);
        let out = app_frame(&ctx, &mut app, Vec::new(), none);
        assert!(asks_capture(&out), "the arming frame asks");
        assert!(!has_loupe(&out), "and draws no loupe");
        let out = app_frame(&ctx, &mut app, Vec::new(), none);
        assert!(!asks_capture(&out), "asked once");
        assert!(
            has_loupe(&out),
            "fixture: the loupe is back over the canvas"
        );
        let pass = asked(&app);
        let mut f = eframe::Frame::_new_kittest();
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(SCREEN.shrink(10.0)),
                ..Default::default()
            },
            |ui| eframe::App::ui(&mut app, ui, &mut f),
        );
        assert!(
            asks_capture(&out) && asked(&app) > pass,
            "a resize asks again"
        );
    }

    /// A redraw under a still pointer is read again, so the loupe never shows
    /// pixels from before the canvas changed. flip: `sample_key` without the
    /// canvas's frame → fails at "read again".
    #[test]
    fn a_redraw_under_a_still_pointer_is_read_again() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        frame(&ctx, &mut app, Vec::new());
        let before = app.canvas.sample().map(|s| s.key).expect("a sample");
        // A preview moves pixels without moving the revision.
        app.session.set_preview(&mastik_core::Transaction(vec![
            mastik_core::Operation::SetOpacity {
                id: a,
                opacity: 0.5,
            },
        ]));
        frame(&ctx, &mut app, Vec::new());
        frame(&ctx, &mut app, Vec::new());
        assert!(
            app.canvas.frame() > before.frame,
            "fixture: the canvas redrew"
        );
        let after = app.canvas.sample().map(|s| s.key).expect("a sample");
        assert_ne!(after, before, "read again");
    }

    /// **The hover sample is the pixel under the pointer, keyed to it**, and a
    /// request for that same key asks for no further frame.
    ///
    /// ⚠️ **Not the guard against a still pointer repainting forever**: that is
    /// `request_sample`'s GPU arm, and headless the CPU arm answers `false`
    /// whatever the key — flip: skipping the `fresh` check does not bite here.
    #[test]
    fn the_hover_sample_is_keyed_to_the_pointer() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        frame(&ctx, &mut app, Vec::new());
        let key = app.canvas.sample().map(|s| s.key).expect("a sample");
        let (doc, res, _) = app.session.render_inputs();
        let camera = app.session.camera;
        assert!(
            !app.canvas
                .request_sample(key, doc, res, &camera, Color::WHITE)
        );
        assert_eq!(app.canvas.sample().map(|s| s.center()), Some(Some(BLUE)));
    }

    /// **A translucent layer picks as drawn**: its colour composited over the
    /// canvas ground.
    /// flip: `loupe_pixels`' `over` ignoring alpha → fails at the colour.
    #[test]
    fn a_translucent_layer_picks_its_blend_over_the_ground() {
        let ctx = crate::theme::test_context();
        let (mut app, _, b) = app(&ctx);
        app.session.selection.set_one(b);
        app.choose_tool(Tool::Eyedropper);
        click(
            &ctx,
            &mut app,
            egui::pos2(50.0, 50.0),
            egui::Modifiers::NONE,
        );
        let [gr, gg, gb, _] = app.session.preview_ground().to_rgba8().to_u8_array();
        let over = |c: u32, bg: u8| ((c * 102 + bg as u32 * 153 + 127) / 255) as i32;
        let want = [over(255, gr), over(0, gg), over(0, gb)];
        let got = top_fill(&app, b).expect("a solid fill");
        for i in 0..3 {
            assert!(
                (got[i] as i32 - want[i]).abs() <= 1,
                "40% red over the ground: got {got:?}, want {want:?}"
            );
        }
        assert_eq!(got[3], 255, "b keeps its own opacity");
    }

    /// **A canvas pick landing under a moved camera reads the point it was
    /// clicked on**, not what now sits under the old screen spot — the GPU
    /// readback can copy it a frame late.
    /// flip: `reaim_pick` not called → fails at the colour.
    #[test]
    fn a_late_pick_follows_its_world_point_across_a_pan() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        let key = SampleKey {
            pick: 99,
            ..app.sample_key(ON_BLUE, app.canvas_rect, 1.0)
        };
        // World 250 moves to screen 50; screen 250 now shows bare ground.
        app.session.camera.center.x += 200.0;
        app.dropper.pick = Some(PendingPick {
            at: PickAt::Canvas(key),
            stroke: false,
            stay: false,
            raw: false,
        });
        frame(&ctx, &mut app, Vec::new());
        let [r, g, bl] = BLUE;
        assert_eq!(top_fill(&app, a), Some([r, g, bl, 102]));
    }

    /// A canvas pick whose point a pan has carried off the canvas is dropped,
    /// not read at the edge pixel its coordinate would saturate to.
    /// flip: `reaim_pick` without its `inside` check → fails at "nothing
    /// written" (the edge pixel's colour is taken).
    #[test]
    fn a_late_pick_panned_off_the_canvas_is_dropped() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, vec![egui::Event::PointerMoved(ON_BLUE)]);
        let before = top_fill(&app, a);
        let key = SampleKey {
            pick: 99,
            ..app.sample_key(ON_BLUE, app.canvas_rect, 1.0)
        };
        // Far past the canvas's width: the clicked point now lies left of it.
        app.session.camera.center.x += 5000.0;
        app.dropper.pick = Some(PendingPick {
            at: PickAt::Canvas(key),
            stroke: false,
            stay: false,
            raw: false,
        });
        frame(&ctx, &mut app, Vec::new());
        assert!(app.dropper.pick.is_none(), "dropped");
        assert_eq!(top_fill(&app, a), before, "nothing written");
    }

    /// A frozen frame is kept while the window stays as it was captured, and
    /// asked for again once the window is resized.
    /// flip: `dropper_frame` without its screen check → fails at "refrozen".
    #[test]
    fn a_resized_window_refreezes_the_frame() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        frame(&ctx, &mut app, Vec::new());
        let Frozen::Asked(_, screen) = app.dropper.frozen else {
            panic!("fixture: the first armed frame asks for a capture");
        };
        let image = Arc::new(egui::ColorImage::filled([1, 1], egui::Color32::BLACK));
        app.dropper.frozen = Frozen::Ready(image, screen);
        frame(&ctx, &mut app, Vec::new());
        assert!(
            matches!(app.dropper.frozen, Frozen::Ready(..)),
            "kept on the same window"
        );
        let wider = egui::Rect::from_min_size(RECT.min, RECT.size() + egui::vec2(100.0, 0.0));
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(wider),
                ..Default::default()
            },
            |ui| app.canvas_ui(ui),
        );
        assert!(matches!(app.dropper.frozen, Frozen::Asked(..)), "refrozen");
    }

    /// A pixel a hair from a document colour, as antialiasing or a blend leaves
    /// one.
    fn near_blue() -> [u8; 3] {
        let [r, g, b] = BLUE;
        let near = [r + 1, g + 1, b];
        let c = |[r, g, b]: [u8; 3]| Color::from_rgba8(r, g, b, 255);
        assert!(
            color_review::delta(c(near), c(BLUE)) <= color_review::Threshold::Tight.limit(),
            "the fixture's pixel is within Tight"
        );
        near
    }

    fn pick(raw: bool) -> PendingPick {
        PendingPick {
            at: PickAt::Window(egui::Pos2::ZERO),
            stroke: false,
            stay: false,
            raw,
        }
    }

    /// **A pick snaps to the document colour a hair away; Ctrl takes the pixel.**
    ///
    /// flip: `land_pick` ignoring `dropper_snap` → fails at "snapped to b's blue".
    #[test]
    fn a_pick_snaps_to_a_near_document_colour_unless_ctrl_is_held() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _) = app(&ctx);
        app.choose_tool(Tool::Eyedropper);
        let near = near_blue();
        app.land_pick(&ctx, pick(false), near);
        let [r, g, b] = BLUE;
        assert_eq!(
            top_fill(&app, a),
            Some([r, g, b, 102]),
            "snapped to b's blue"
        );

        app.choose_tool(Tool::Eyedropper);
        app.land_pick(&ctx, pick(true), near);
        let [r, g, b] = near;
        assert_eq!(top_fill(&app, a), Some([r, g, b, 102]), "the raw pixel");
    }

    /// A colour only a list's copy draws is one the pick snaps to: the copy is
    /// drawn, though Colour review leaves it out.
    /// flip: `dropper_snap` taking `color_review::census` → fails at "the
    /// copy's colour".
    #[test]
    fn a_pick_snaps_to_a_colour_only_a_lists_copy_draws() {
        use serde_json::json;
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let s = &mut app.session;
        let page = s.doc.first_page();
        let frame = serde_json::to_value(NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        })
        .unwrap();
        let made = mastik_core::verbs::run_script(
            &mut s.doc,
            &mut s.ids,
            Default::default(),
            &json!([
                { "verb": "create_node", "args": { "parent": page.to_wire(), "kind": frame, "x": 500, "y": 0, "name": "Row" }, "as": "main" },
                { "verb": "make_component", "args": { "nodes": ["@main"] } },
                { "verb": "create_instance", "args": { "main": "@main", "parent": page.to_wire(), "x": 0, "y": 0 }, "as": "inst" },
                { "verb": "add_table", "args": { "name": "Rows", "columns": ["Name"], "rows": [["a"], ["b"], ["c"]] } },
                { "verb": "make_list", "args": { "node": "@inst", "table": "Rows" }, "as": "list" },
            ]),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let l = NodeId::from_wire(&made[4][0]).unwrap();
        mastik_core::list::regenerate_outside_history(&mut s.doc, &[l]);
        let copies = s
            .doc
            .get(l)
            .and_then(|n| n.list())
            .map(|x| x.copies.clone());
        let copy = *copies
            .as_ref()
            .and_then(|c| c.first())
            .unwrap_or_else(|| panic!("fixture: a list with copies, {copies:?}"));
        let only = Color::from_rgb8(0x10, 0x20, 0x30);
        s.doc
            .apply(&Transaction(vec![Operation::SetFills {
                id: copy,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: Brush::Solid(only).into(),
                    visible: true,
                }]),
            }]))
            .unwrap();
        s.resolved = mastik_core::Resolved::settled(&mut s.doc);
        let snapped = app.dropper_snap([0x10, 0x20, 0x31]).map(|s| s.color);
        assert_eq!(snapped, Some(only), "the copy's colour");
    }

    /// Snapped to a bound colour, the pick binds the top fill to its variable,
    /// keeping the fill's own `%`.
    #[test]
    fn a_pick_that_snaps_to_a_bound_colour_binds() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        let (mode, var) = (app.session.ids.mint_mode(), app.session.ids.mint_var());
        let [r, g, bl] = BLUE;
        assert!(app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: mastik_core::variable::CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Mode 1".into(),
                },
                index: 0,
                cells: Vec::new(),
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "color/blue".into(),
                    kind: VarKind::Color,
                    cells: [(mode, Cell::Color(Color::from_rgba8(r, g, bl, 255)))]
                        .into_iter()
                        .collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetFills {
                id: b,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::BrushSource::Bound { var, alpha: 1.0 },
                    visible: true,
                }]),
            },
        ])));
        app.choose_tool(Tool::Eyedropper);
        app.land_pick(&ctx, pick(false), near_blue());
        match app.session.doc.get(a).unwrap().paint().fills[0].brush {
            mastik_core::BrushSource::Bound { var: v, alpha } => {
                assert_eq!(v, var);
                assert!((alpha - 0.4).abs() < 1e-3, "a's own 40%: {alpha}");
            }
            ref other => panic!("bound, not {other:?}"),
        }
    }

    /// A snap to a variable that draws another colour in the target's mode
    /// copies the snapped colour instead of binding.
    /// flip: `land_pick` binding without its mode test → fails at "copied".
    #[test]
    fn a_pick_snapped_to_a_variable_another_mode_recolours_copies() {
        use mastik_core::variable::{Cell, Mode, VarKind, Variable};
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app(&ctx);
        let (light, dark) = (app.session.ids.mint_mode(), app.session.ids.mint_mode());
        let var = app.session.ids.mint_var();
        let [r, g, bl] = BLUE;
        let page = app.session.doc.first_page();
        let add = |id, name: &str, index| Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: Mode {
                id,
                name: name.into(),
            },
            index,
            cells: Vec::new(),
        };
        assert!(app.session.commit(Transaction(vec![
            add(light, "Light", 0),
            add(dark, "Dark", 1),
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "color/blue".into(),
                    kind: VarKind::Color,
                    cells: [
                        (light, Cell::Color(Color::from_rgba8(r, g, bl, 255))),
                        (dark, Cell::Color(Color::from_rgba8(17, 17, 17, 255))),
                    ]
                    .into_iter()
                    .collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
            Operation::SetFills {
                id: b,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::BrushSource::Bound { var, alpha: 1.0 },
                    visible: true,
                }]),
            },
            Operation::SetModes {
                id: page,
                modes: vec![dark],
            },
        ])));
        app.choose_tool(Tool::Eyedropper);
        app.land_pick(&ctx, pick(false), near_blue());
        assert_eq!(top_fill(&app, a), Some([r, g, bl, 102]), "copied");
    }
}
