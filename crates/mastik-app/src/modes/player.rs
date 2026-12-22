//! The prototype player in the app: the play engine's shell
//! (`docs/design/prototyping-player.md`). A [`Playing`] holds a `mastik_play::Player` over a copy of the document
//! it was started from, follows that document's commits, and shows in one of
//! three places: a card floating over the canvas, a window of its own, or the
//! main window filled (present mode). Every place draws the same body: the
//! screen, the hotspot hints and the notices, over a bar of the player's
//! commands.

use crate::canvas::CanvasRenderer;
use crate::tabs::TabId;
use crate::theme::{self, color, icon};
use crate::ui;
use eframe::egui;
use mastik_core::kurbo::{Point, Size, Vec2};
use mastik_core::prototype::{Action, FlowRef, Scaling};
use mastik_core::{Document, NodeId, Value, VarKind};
use mastik_play::{Input, Notice, Player, Request, Scene, Start, Take};

/// Why *Play prototype* is dimmed in the palette: [`start_for`] finds nothing.
pub(crate) const NO_FRAMES_TO_PLAY: &str = "No frames to play";

/// Where the player shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Place {
    /// A card floating over the canvas, the editor usable around it.
    Over,
    /// A window of its own.
    Detached,
    /// The main window filled, the editor hidden: present mode.
    Fullscreen,
}

/// How long a notice stays in the player's corner, in seconds.
const NOTICE_HOLD: f64 = 4.0;
/// The most room a screen takes over the canvas, as a share of the canvas.
const OVER_SHARE: f32 = 0.7;
/// The narrowest the card over the canvas gets, so its bar fits with the flow
/// menu's head at its longest ([`FLOW_HEAD_CHARS`]).
const OVER_MIN_W: f32 = 380.0;
/// The most characters of a flow's name the bar's flow menu head shows before
/// it elides: the bar is the card's width, and the card is the screen's.
const FLOW_HEAD_CHARS: usize = 14;
/// How long the size readout stays after the play size last changed, in seconds,
/// before it fades.
const READOUT_HOLD: f64 = 1.0;
/// How long the size readout takes to fade, in seconds.
const READOUT_FADE: f64 = 0.3;
/// How long the bar stays after the pointer last moved while the player fills
/// a screen, in seconds, before it fades.
const BAR_HOLD: f64 = 2.0;
/// How long the bar takes to fade, in seconds.
const BAR_FADE: f64 = 0.3;
/// How long the bar's row and its recording row take to cross-fade, in seconds.
const RECORD_FADE: f32 = 0.18;
/// How near the bottom edge the pointer brings the hidden bar back, in points.
const BAR_WAKE_EDGE: f32 = 80.0;
/// Between two of the bar's icon buttons, which read as one strip.
const BAR_BUTTON_GAP: f32 = 2.0;
/// Between the bar's flow menu and the buttons after it.
const BAR_MENU_GAP: f32 = 4.0;
/// Before a readout or a chip at the bar's right end, parting it from the buttons.
const BAR_GROUP_GAP: f32 = 8.0;
/// How long the screen's edge pulses when a live edit lands, in seconds.
const PULSE_LEN: f64 = 0.6;
/// The side column's width: the state card's, and the sharing card's in its
/// place. Wide enough that a variable's collection path and name mostly show.
const SIDE_W: f32 = 260.0;
/// The detached window's id.
const WINDOW_ID: &str = "prototype-player-window";
/// The card's id over the canvas.
const CARD_ID: &str = "prototype-player";

/// A finished take with what the export card lists it by.
#[derive(Clone)]
pub(crate) struct TakeRec {
    pub(crate) take: Take,
    /// What played, unmasked: the flow's name, else the page's.
    name: PlayName,
    /// When it was recorded, in seconds since the epoch.
    pub(crate) at: u64,
}

/// What played, by its real name and its place, so private mode masks it
/// where it is drawn rather than when it was recorded.
#[derive(Clone)]
pub(crate) enum PlayName {
    /// A flow's name and its place among its page's flows.
    Flow(String, usize),
    /// A page's name and its place among the pages.
    Page(String, usize),
}

impl PlayName {
    /// The name as drawn now: masked while private mode is on.
    pub(crate) fn shown(&self) -> std::borrow::Cow<'_, str> {
        match self {
            PlayName::Flow(name, at) => crate::private::flow(name, *at),
            PlayName::Page(name, at) => crate::private::page_named(name, *at),
        }
    }
}

impl TakeRec {
    /// What played, as drawn now.
    pub(crate) fn name(&self) -> std::borrow::Cow<'_, str> {
        self.name.shown()
    }

    /// How many clicks the take holds.
    pub(crate) fn clicks(&self) -> usize {
        self.take
            .inputs
            .iter()
            .filter(|(_, i)| matches!(i, Input::PointerDown(_)))
            .count()
    }
}

/// What `p` plays: its flow, else its page.
fn play_name(p: &Playing) -> PlayName {
    let doc = p.player.document();
    if let Start::Flow(r) = p.start
        && let Some(i) = doc.page(r.page)
        && let Some(at) = i.flows.iter().position(|f| f.id == r.flow)
    {
        return PlayName::Flow(i.flows[at].name.clone(), at);
    }
    let page = p.player.page();
    let name = doc.get(page).map_or("", |n| n.name()).to_string();
    PlayName::Page(name, doc.page_index(page).unwrap_or(0))
}

/// Play asked for and held while its scripts are shown first.
#[derive(Clone)]
pub(crate) struct Owed {
    start: Start,
    place: Place,
    /// Present mode asked.
    from_present: bool,
    /// Each script's name and source.
    scripts: Vec<(String, String)>,
}

/// A prototype being played.
pub(crate) struct Playing {
    pub(crate) player: Player,
    /// Where it started, for *Restart* after the document was replaced.
    start: Start,
    /// The tab whose document is played; `None` for a document no tab shows.
    tab: Option<TabId>,
    pub(crate) place: Place,
    /// Started by present mode: Escape and leaving fullscreen end play.
    from_present: bool,
    /// Whether the window was fullscreen before play filled it.
    was_fullscreen: bool,
    /// The detached window is fullscreen.
    detached_full: bool,
    /// Where the detached window opened, read from the prefs once as it
    /// opens; `None` until then. Fixed for the window's life: a builder fed
    /// the position read back each frame moves the window against the drag.
    window_from: Option<Option<[f32; 2]>>,
    /// The detached window's inner size, the screen's as it opens; `None`
    /// until then. Fixed for the window's life like `window_from`: a builder
    /// fed the screen's size each frame undoes a resize, and under
    /// *Responsive* shrinks the window every frame.
    window_size: Option<egui::Vec2>,
    /// The player's own renderer and texture; `None` headless.
    canvas: Option<CanvasRenderer>,
    texture: Option<egui::TextureId>,
    /// What the texture holds: the scene, its pixel size and the view of the
    /// screen it shows, in screen units.
    drawn: Option<(Scene, (u32, u32), mastik_core::kurbo::Rect)>,
    /// The picture store's generation the texture was drawn at, so a moving
    /// picture's next frame redraws it.
    drawn_pictures: Option<u64>,
    /// egui's clock at the last tick.
    last_time: Option<f64>,
    /// The hotspot hints are shown.
    pub(crate) hints: bool,
    /// The state card is open.
    pub(crate) card: bool,
    /// The player holds the keyboard (a press landed in it).
    pub(crate) focused: bool,
    /// A press began in the player and has not been released.
    pressing: bool,
    /// The pointer as the player last heard it, in screen space.
    pointer: Option<Point>,
    /// Notices to show, each with when it came.
    notices: Vec<(String, f64)>,
    /// The takes the record button finished this run, oldest first.
    pub(crate) takes: Vec<TakeRec>,
    /// The state card's field being typed in, by its variable.
    draft: Option<ui::Draft<mastik_core::VarId>>,
    /// The device turned from the bar for this run, `Some(true)` on its side;
    /// `None` follows the page's own setting. Play state: never the document's.
    turned: Option<bool>,
    /// egui's clock when the play size last changed under a resize or a turn,
    /// for the bar's size readout.
    resized_at: Option<f64>,
    /// *Play on a phone*, while asked for: it stops with the player.
    pub(crate) sharing: Option<crate::modes::phone::Sharing>,
    /// egui's clock when the pointer last moved over a player filling a screen,
    /// for its floating bar.
    stirred_at: f64,
    /// egui's clock when a live edit last landed, for the screen's edge pulse.
    pulse_at: Option<f64>,
    /// The player was last told the pointer is a finger.
    touch: bool,
    /// The table the state card's *Show* opened, read-only over the screen,
    /// with its grid's state.
    table_shown: Option<(mastik_core::list::DataSetId, crate::data::window::ChartData)>,
    /// How far the stage is scrolled down, in points, while the screen is
    /// taller than the room (*Actual size*, *Fill width*), as the export's does.
    stage_y: f32,
    /// The wheel's vertical travel this pass that the prototype did not use,
    /// which scrolls the stage instead, as a page scrolls past a scroller's end.
    wheel_left: f32,
}

/// Where play starts on `page` of `doc`: the selected top-level `frame` when
/// given, else the page's first flow, else the page's first top-level frame in
/// reading order, else the first flow on another page. `None` when there is
/// nothing to play.
pub(crate) fn start_for(doc: &Document, page: NodeId, frame: Option<NodeId>) -> Option<Start> {
    if let Some(f) = frame {
        return Some(Start::Frame(f));
    }
    let first_flow = |p: NodeId| {
        doc.page(p)
            .and_then(|info| info.flows.first().map(|f| f.id))
            .map(|flow| Start::Flow(FlowRef { page: p, flow }))
    };
    if let Some(s) = first_flow(page) {
        return Some(s);
    }
    let frames: Vec<_> = doc.get(page).map_or_else(Vec::new, |p| {
        p.children()
            .iter()
            .filter(|id| {
                doc.get(**id)
                    .is_some_and(|n| matches!(n.kind(), mastik_core::NodeKind::Artboard { .. }))
            })
            .filter_map(|id| Some((*id, doc_bounds(doc, *id)?)))
            .collect()
    });
    if let Some(f) = crate::modes::present::reading_order(frames).first() {
        return Some(Start::Frame(*f));
    }
    doc.pages().iter().find_map(|p| first_flow(p.id))
}

fn doc_bounds(doc: &Document, id: NodeId) -> Option<mastik_core::kurbo::Rect> {
    let n = doc.get(id)?;
    let size = n.kind().box_size()?;
    Some(n.transform().transform_rect_bbox(size.to_rect()))
}

/// Whether `doc` has any flow, on any page: present mode plays when it does.
pub(crate) fn has_flows(doc: &Document) -> bool {
    doc.pages().iter().any(|p| !p.flows.is_empty())
}

/// The document scripts *Run script* names anywhere in `doc`, each once.
pub(crate) fn scripts_played(doc: &Document) -> Vec<mastik_core::ScriptId> {
    let mut out = Vec::new();
    for id in doc.node_ids() {
        let Some(n) = doc.get(id) else { continue };
        for r in n.reactions() {
            mastik_core::prototype::each_action(&r.value.actions, &mut |a| {
                if let Action::RunScript { script } = a
                    && !out.contains(script)
                {
                    out.push(*script);
                }
            });
        }
    }
    out
}

/// A number as the state card writes it: whole without a point.
fn number_text(n: f64) -> String {
    format!("{n}")
}

/// The scale, in points per screen unit, that shows a `screen` in `room` by
/// `scaling`: *Fit* whole, *Fill width* across, *Actual size* one to one — each
/// no larger than the room allows across, so the bar never runs off.
pub(crate) fn fit_scale(screen: Size, room: egui::Vec2, scaling: Scaling) -> f32 {
    let (w, h) = (screen.width.max(1.0) as f32, screen.height.max(1.0) as f32);
    let fit = (room.x / w).min(room.y / h);
    match scaling {
        // Laid out at the room, the screen fits it one to one; a device's
        // size is fitted.
        Scaling::Fit | Scaling::Responsive => fit,
        Scaling::FillWidth => room.x / w,
        Scaling::ActualSize => 1.0f32.min(room.x / w),
    }
    .max(0.01)
}

/// `pos` on the screen drawn in `rect`, at `scale` points per unit, in screen space.
pub(crate) fn to_screen(pos: egui::Pos2, rect: egui::Rect, scale: f32) -> Point {
    let v = (pos - rect.min) / scale;
    Point::new(f64::from(v.x), f64::from(v.y))
}

/// What a notice says, in the app's words.
pub(crate) fn notice_text(n: &Notice) -> String {
    n.sentence(mastik_play::Audience::App)
}

/// An egui key as the player names it, for a key trigger: the same name the
/// prototype mode records.
fn key_name(key: egui::Key) -> String {
    key.name().to_string()
}

impl Playing {
    fn new(player: Player, start: Start, tab: Option<TabId>, place: Place) -> Self {
        Playing {
            player,
            start,
            tab,
            place,
            from_present: false,
            was_fullscreen: false,
            detached_full: false,
            window_from: None,
            window_size: None,
            canvas: None,
            texture: None,
            drawn: None,
            drawn_pictures: None,
            last_time: None,
            hints: false,
            card: false,
            focused: true,
            pressing: false,
            pointer: None,
            notices: Vec::new(),
            takes: Vec::new(),
            draft: None,
            turned: None,
            resized_at: None,
            sharing: None,
            stirred_at: f64::NEG_INFINITY,
            pulse_at: None,
            touch: false,
            table_shown: None,
            stage_y: 0.0,
            wheel_left: 0.0,
        }
    }

    /// How much of the floating bar shows, 0 to 1: whole while the pointer moved
    /// in the last [`BAR_HOLD`] seconds, rests near the bottom edge, or a menu
    /// or the side column is open; then fading over [`BAR_FADE`].
    fn bar_shown(&mut self, ui: &egui::Ui, bar: egui::Rect, now: f64) -> f32 {
        let (moved, near) = ui.input(|i| {
            let moved = i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_pressed();
            let near = i
                .pointer
                .hover_pos()
                .is_some_and(|p| p.y >= bar.bottom() - BAR_WAKE_EDGE);
            (moved, near)
        });
        let held = near || self.side_open() || egui::Popup::is_any_open(ui.ctx());
        if moved || held {
            self.stirred_at = now;
        }
        let age = now - self.stirred_at;
        let shown = ((BAR_HOLD + BAR_FADE - age) / BAR_FADE).clamp(0.0, 1.0) as f32;
        // Only the fade needs frames of its own: while the bar is held, any
        // change to that comes with an input event, which wakes a frame anyway.
        if age >= BAR_HOLD && shown > 0.0 {
            ui.ctx().request_repaint();
        } else if age < BAR_HOLD && !held {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(BAR_HOLD - age));
        }
        shown
    }

    /// The detached window's inner size: the screen's, under the window's
    /// head, as the window opens, then the same for its life.
    fn window_size(&mut self) -> egui::Vec2 {
        let scene = self.player.scene();
        *self.window_size.get_or_insert_with(|| {
            egui::vec2(scene.size.width as f32, scene.size.height as f32 + 48.0)
                .clamp(egui::vec2(OVER_MIN_W, 200.0), egui::vec2(1600.0, 1200.0))
        })
    }

    /// Whether the side column is open: the state card or the sharing card,
    /// never both.
    fn side_open(&self) -> bool {
        self.card || self.sharing.as_ref().is_some_and(|s| s.open)
    }

    /// Where a phone's mirror starts: where this play started.
    fn opening(&self) -> mastik_export::prototype::Opening {
        use mastik_export::prototype::Opening;
        match self.start {
            Start::Flow(r) => Opening::Flow(r),
            Start::Frame(f) => Opening::Frame(f),
        }
    }

    /// The bar's size readout: the play size in units and its ink's strength,
    /// held [`READOUT_HOLD`] after the size last changed, then fading.
    fn readout(&self, ctx: &egui::Context, now: f64) -> Option<(String, f32)> {
        let age = now - self.resized_at?;
        let strength = ((READOUT_HOLD + READOUT_FADE - age) / READOUT_FADE).clamp(0.0, 1.0);
        let size = self.player.play_size()?;
        if strength <= 0.0 {
            return None;
        }
        ctx.request_repaint();
        let text = format!("{:.0} × {:.0}", size.width, size.height);
        Some((text, strength as f32))
    }

    /// The chip naming the mode the play width picks, `‹Collection› · ‹Mode›`,
    /// while it differs from the mode the screen was drawn in.
    fn width_chip(&self) -> Option<String> {
        let (collection, mode) = self.player.width_pick()?;
        Some(format!("{collection} · {mode}"))
    }

    /// The page play's settings for the screen shown, from the copy.
    fn page_play(&self) -> mastik_core::prototype::PagePlay {
        let doc = self.player.document();
        doc.page(self.player.page())
            .map(|p| p.play.clone())
            .unwrap_or_default()
    }

    /// Whether the device plays on its side: the bar's turn, else the page's.
    fn is_turned(&self) -> bool {
        self.turned.unwrap_or_else(|| self.page_play().landscape)
    }

    /// Advance the engine to `now` (egui's clock) and gather what it says.
    fn tick(&mut self, ctx: &egui::Context, now: f64) {
        let dt = self
            .last_time
            .map_or(0.0, |t| ((now - t) * 1000.0).max(0.0));
        self.last_time = Some(now);
        if self.player.is_moving() || self.player.is_recording() {
            self.player.tick(dt);
        }
        for n in self.player.take_notices() {
            let text = notice_text(&n);
            if !self.notices.iter().any(|(t, _)| *t == text) {
                self.notices.push((text, now));
            }
        }
        self.notices.retain(|(_, at)| now - at < NOTICE_HOLD);
        for r in self.player.take_requests() {
            match r {
                Request::OpenUrl(url) => ctx.open_url(egui::OpenUrl::new_tab(url)),
            }
        }
        if self.player.is_animating() || self.player.is_recording() || !self.notices.is_empty() {
            ctx.request_repaint();
        } else if let Some(due) = self.player.next_due() {
            // A timer or a held gesture waiting: one pass when it falls due,
            // not every frame until then.
            let wait = ((due - self.player.now()) / 1000.0).max(0.0);
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    /// Feed `ui`'s pointer over `rect` (the part of the screen shown: its foot
    /// cut off under a floating bar, its head above a scrolled stage) to the
    /// player, measured from `screen`, the whole screen drawn at `scale`.
    /// Answers whether the pointer is over it.
    fn drive_pointer(
        &mut self,
        ui: &egui::Ui,
        rect: egui::Rect,
        screen: egui::Rect,
        scale: f32,
    ) -> bool {
        self.wheel_left = 0.0;
        let id = ui.scope_id().with("player-screen");
        let resp = ui.interact(rect, id, egui::Sense::click_and_drag());
        let hovered = resp.hovered() || self.pressing;
        let (pos, pressed, released, wheel) = ui.input(|i| {
            (
                i.pointer.interact_pos(),
                i.pointer.primary_pressed(),
                i.pointer.primary_released(),
                i.smooth_scroll_delta,
            )
        });
        let at = pos.map(|p| to_screen(p, screen, scale));
        // A finger hovers nothing: tell the player which hand moves it. A touch
        // this pass is a finger; a move with none, nothing touching, a mouse.
        let hand = ui.input(|i| {
            let touched = i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::Touch { .. }));
            let moved = i
                .events
                .iter()
                .any(|e| matches!(e, egui::Event::PointerMoved(_)));
            match (touched, moved && !i.any_touches()) {
                (true, _) => Some(true),
                (false, true) => Some(false),
                _ => None,
            }
        });
        if let Some(finger) = hand
            && finger != self.touch
        {
            self.touch = finger;
            self.player.input(Input::Touch(finger));
        }
        if hovered && let Some(at) = at {
            if self.pointer != Some(at) {
                self.player.input(Input::PointerMove(at));
                self.pointer = Some(at);
            }
            if pressed && resp.hovered() {
                self.player.input(Input::PointerDown(at));
                self.pressing = true;
                self.focused = true;
            }
            if wheel != egui::Vec2::ZERO && resp.hovered() {
                let delta = Vec2::new(f64::from(-wheel.x), f64::from(-wheel.y)) / f64::from(scale);
                if !self.player.input(Input::Wheel { at, delta }) {
                    self.wheel_left = wheel.y;
                }
            }
        } else if self.pointer.take().is_some() {
            self.player.input(Input::PointerLeave);
        }
        if released && self.pressing {
            self.pressing = false;
            let at = at.or(self.pointer).unwrap_or_default();
            self.player.input(Input::PointerUp(at));
        }
        hovered
    }

    /// Take this pass's plain and Shift-ed keys and text for the player, leaving
    /// chords with Ctrl or Alt for the editor. An Escape the prototype does not
    /// use closes the sharing card when it is open, else hands the keyboard
    /// back; answers whether one did. A text field holding focus (the state
    /// card's) keeps every key, Escape included.
    fn take_keys(&mut self, ctx: &egui::Context) -> bool {
        if ctx.text_edit_focused() {
            return false;
        }
        let mut gave_back = false;
        let player = &mut self.player;
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    modifiers,
                    ..
                } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                    let used = player.input(Input::Key {
                        key: key_name(*key),
                        shift: modifiers.shift,
                    });
                    if *key == egui::Key::Escape && !used {
                        gave_back = true;
                    }
                    false
                }
                egui::Event::Key {
                    pressed: false,
                    modifiers,
                    ..
                } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => false,
                egui::Event::Text(t) => {
                    player.input(Input::Text(t.clone()));
                    false
                }
                _ => true,
            });
        });
        // The sharing card closes first, sharing going on; the next Escape
        // gives the keyboard back.
        if gave_back && let Some(s) = self.sharing.as_mut().filter(|s| s.open) {
            s.open = false;
            return false;
        }
        if gave_back {
            self.focused = false;
        }
        gave_back
    }

    /// Draw the screen, laid at `rect` at `scale` points per screen unit, through
    /// the player's own renderer when anything moved since the last draw. Only
    /// the part the stage shows is drawn ([`shown_window`]), so a tall screen
    /// keeps full density and its texture stays the room's size.
    fn paint_screen(&mut self, ui: &egui::Ui, rect: egui::Rect, scale: f32, ground: egui::Color32) {
        let mut scene = self.player.scene();
        // The hints' flash moves every frame for a while after a click on
        // nothing, and is painted over the texture: kept out of the redraw test.
        let flash = scene.hint_flash.take();
        let ppp = ui.ctx().pixels_per_point();
        let limit = ui.ctx().input(|i| i.max_texture_side);
        let window = shown_window(rect, ui.clip_rect(), scale, ppp);
        let (at, view) = window.unwrap_or((egui::Rect::NOTHING, Default::default()));
        let px = match window {
            Some(_) => screen_pixels(at.size(), ppp, limit),
            None => (0, 0),
        };
        let moved = !self.player.take_dirty().is_empty();
        // Moving pictures play on the canvas's clock; *Pause animations* does
        // not reach the player, which shows the design as it runs. A video's
        // open and each of its frames land only in a `prepare`, which moves the
        // generation, so the store is prepared every pass, not only on a redraw,
        // and only here: `render_play` leaves it to this.
        let doc = self.player.document();
        let pictures = self.canvas.as_mut().map(|c| {
            c.images_mut().set_time(Some(ui.input(|i| i.time)));
            c.images_mut().prepare(doc);
            c.images().generation()
        });
        // A picture drawn from its reduced preview settles to full resolution
        // only when it is drawn again on the passes after.
        let owed = self
            .canvas
            .as_ref()
            .is_some_and(|c| c.images().wants_frame());
        let stale = moved
            || owed
            || self.texture.is_none()
            || pictures != self.drawn_pictures
            || self
                .drawn
                .as_ref()
                .is_none_or(|(s, p, v)| *s != scene || *p != px || *v != view);
        if stale && let Some(canvas) = self.canvas.as_mut() {
            let backdrop = crate::session::page_ground(self.player.document(), scene.page);
            self.texture = canvas.render_play(
                self.player.document(),
                self.player.resolved(),
                &scene,
                view,
                px,
                backdrop,
            );
            self.drawn = Some((scene.clone(), px, view));
            self.drawn_pictures = Some(canvas.images().generation());
        }
        if self
            .canvas
            .as_ref()
            .is_some_and(|c| c.images().wants_frame())
        {
            ui.ctx().request_repaint();
        }
        if let Some(due) = self
            .canvas
            .as_ref()
            .and_then(|c| c.images().next_frame_in())
        {
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64(due.max(0.0)));
        }
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 0.0, ground);
        if let Some(tex) = self.texture.filter(|_| window.is_some()) {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            painter.image(tex, at, uv, egui::Color32::WHITE);
        }
        // The hints: every place that takes an act, outlined, while switched on or
        // flashing after a click on nothing. The canvas's selection blue at 2pt,
        // as the exported page draws them.
        let strength = match (self.hints, flash) {
            (true, _) => 1.0,
            (false, Some(f)) => f,
            (false, None) => 0.0,
        };
        if strength > 0.0 {
            let a = (strength * 255.0) as u8;
            for h in self.player.hotspots() {
                let r = egui::Rect::from_min_max(
                    rect.min + egui::vec2(h.rect.x0 as f32, h.rect.y0 as f32) * scale,
                    rect.min + egui::vec2(h.rect.x1 as f32, h.rect.y1 as f32) * scale,
                );
                painter.rect_filled(r, 2.0, color::select_a(a / 5));
                painter.rect_stroke(
                    r,
                    2.0,
                    egui::Stroke::new(2.0, color::select_a(a)),
                    egui::StrokeKind::Inside,
                );
            }
        }
        // The notices, newest last, in the screen's top-left corner.
        let mut y = rect.top() + 8.0;
        for (text, _) in &self.notices {
            let galley = painter.layout(
                text.clone(),
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::strong(),
                (rect.width() - 32.0).max(40.0),
            );
            let bg = egui::Rect::from_min_size(
                egui::pos2(rect.left() + 8.0, y),
                galley.size() + egui::vec2(16.0, 10.0),
            );
            painter.rect_filled(bg, 4.0, color::card());
            painter.galley(bg.min + egui::vec2(8.0, 5.0), galley, theme::text::strong());
            y = bg.bottom() + 6.0;
        }
    }
}

/// What the bar's flow menu lists: the flows of the page playing, each with
/// its starting frame's name, and the frame selected on the canvas for *From
/// the selected frame*.
struct FlowMenu {
    /// What the menu's head shows: the flow playing, else the page.
    shown: String,
    page: String,
    flows: Vec<(FlowRef, String, String)>,
    frame: Option<(NodeId, String)>,
    /// Why *From the selected frame* is off while `frame` is `None`.
    no_frame: &'static str,
    /// The flow playing, ticked.
    current: Option<FlowRef>,
}

/// `ms` as a clock reads it, minutes and seconds: `0:24`.
pub(crate) fn clock(ms: f64) -> String {
    let s = (ms.max(0.0) / 1000.0).floor() as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

/// `name` cut to `max` characters, an ellipsis standing for the rest.
fn elide(name: &str, max: usize) -> String {
    match name.chars().count() > max {
        true => format!("{}…", name.chars().take(max - 1).collect::<String>()),
        false => name.to_string(),
    }
}

/// The flow menu's row that restarts on the frame selected on the canvas.
const FROM_SELECTED: &str = "From the selected frame";

/// The bar's flow menu: a head naming what plays, and under it the page's
/// flows and *From the selected frame*. Answers the pick.
fn flow_menu(ui: &mut egui::Ui, menu: &FlowMenu) -> Option<BarAct> {
    let lead = egui::RichText::new(elide(&menu.shown, FLOW_HEAD_CHARS)).size(ui::SMALL_PT);
    let id = ui.scope_id().with("player-flow-menu");
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let head = ui::menu_head(ui, lead, 4.0, open).on_hover_text("Play another flow");
    let mut act = None;
    egui::Popup::menu(&head)
        .id(id)
        .gap(ui::MENU_GAP)
        .show(|ui| {
            ui::popup_rows(ui);
            let note = menu.frame.as_ref().map_or("", |(_, n)| n.as_str());
            let rows = menu
                .flows
                .iter()
                .map(|(_, n, start)| (n.as_str(), start.as_str()))
                .chain([(FROM_SELECTED, note)]);
            ui.set_width(ui::menu_noted_width(ui.ctx(), rows, false));
            ui::menu_eyebrow(ui, &format!("Flows on {}", menu.page));
            if menu.flows.is_empty() {
                ui::menu_note(ui, "No flows on this page");
            }
            for (r, name, start) in &menu.flows {
                let on = menu.current == Some(*r);
                let row = ui::MenuRow::new("", name).note(start).selected(on);
                if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                    act = Some(BarAct::Flow(*r));
                }
            }
            ui::menu_sep(ui);
            let row = ui::MenuRow::new("", FROM_SELECTED)
                .note(note)
                .enabled(menu.frame.is_some());
            let row = ui::menu_row(ui, row, ui::MENU_ROW_H);
            match menu.frame {
                Some((f, _)) if row.clicked() => act = Some(BarAct::Frame(f)),
                Some(_) => {}
                None => {
                    // A dimmed row's response stays enabled: its reason is a hover text.
                    row.on_hover_text(menu.no_frame);
                }
            }
        });
    act
}

/// What a click on the player's bar asked for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum BarAct {
    /// Restart on this flow.
    Flow(FlowRef),
    /// Restart on this frame, *From the selected frame*.
    Frame(NodeId),
    Restart,
    Hints,
    /// Hold every timeline at its design, as a system asking for reduced
    /// motion does, or play them again.
    ReduceMotion,
    Card,
    /// Turn the device on its side, or back, for this run.
    Turn,
    Record,
    Detach,
    Attach,
    Fullscreen,
    Close,
    /// The export card: on *Video* once a take exists, else on *HTML file*.
    Export,
    /// *Play on a phone*: start sharing and open its card, or, while sharing,
    /// open or close the card.
    Phone,
    /// The sharing card's *Try again*, *Stop sharing* and *Copy*.
    ShareRetry,
    ShareStop,
    ShareCopied,
}

/// The player's bar: its commands as icon buttons, `hint`-ed as the rest of
/// the app's are, then the size `readout` and, fullscreen where there is no
/// head, the `chip` naming the mode picked by width; the flow menu leads.
/// While a take records, the row fades out for *Stop recording* and the time
/// so far, fading in where the row began. Returns the one clicked.
fn bar(
    ui: &mut egui::Ui,
    p: &Playing,
    flows: &FlowMenu,
    readout: Option<(String, f32)>,
    chip: Option<&str>,
) -> Option<BarAct> {
    let mut act = None;
    let mut turn = false;
    let mut reduce = false;
    let size = ui::CONTROL_H;
    let glyph = ui::CONTROL_GLYPH_PT;
    let mut button = |ui: &mut egui::Ui, g: &str, lit: bool, tip: &str, a: BarAct| {
        if ui::icon_button(ui, g, size, glyph, lit, true)
            .on_hover_text(tip)
            .clicked()
        {
            act = Some(a);
        }
    };
    let mut picked = None;
    let recording = p.player.is_recording();
    let t = ui.ctx().animate_bool_with_time(
        egui::Id::unique("player-recording-row"),
        recording,
        RECORD_FADE,
    );
    let row = ui.max_rect();
    let layout = egui::Layout::left_to_right(egui::Align::Center);
    // The commands, out of reach while recording so a faded button takes no click.
    if t < 1.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(layout), |ui| {
            ui.multiply_opacity(1.0 - t);
            if recording {
                ui.disable();
            }
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = BAR_BUTTON_GAP;
                picked = flow_menu(ui, flows);
                ui.add_space(BAR_MENU_GAP);
                button(
                    ui,
                    icon::ARROW_COUNTER_CLOCKWISE,
                    false,
                    "Restart",
                    BarAct::Restart,
                );
                button(ui, icon::HAND_POINTING, p.hints, "Hotspots", BarAct::Hints);
                button(ui, icon::SLIDERS_HORIZONTAL, p.card, "State", BarAct::Card);
                button(ui, icon::RECORD, false, "Record a take", BarAct::Record);
                let tip = match p.takes.is_empty() {
                    true => "Export as an HTML file or a flow map",
                    false => "Export a take as a video",
                };
                button(ui, icon::EXPORT, false, tip, BarAct::Export);
                let sharing = p.sharing.as_ref().is_some_and(|s| s.is_sharing());
                button(
                    ui,
                    icon::PHONE,
                    sharing,
                    "Play on a phone on this network",
                    BarAct::Phone,
                );
                let following = p.sharing.as_ref().map_or(0, |s| s.following());
                if following > 0 {
                    ui.add_space(BAR_BUTTON_GAP);
                    ui::head_badge(ui, &following.to_string());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = BAR_BUTTON_GAP;
                    if p.place != Place::Fullscreen {
                        button(
                            ui,
                            icon::ARROWS_OUT,
                            false,
                            "Fullscreen",
                            BarAct::Fullscreen,
                        );
                    }
                    match p.place {
                        Place::Detached => button(
                            ui,
                            icon::BROWSERS,
                            true,
                            "Back over the canvas",
                            BarAct::Attach,
                        ),
                        _ => button(
                            ui,
                            icon::BROWSERS,
                            false,
                            "Open in a window",
                            BarAct::Detach,
                        ),
                    }
                    if p.place == Place::Fullscreen {
                        button(ui, icon::X, false, "Stop playing", BarAct::Close);
                    }
                    // Before *Open in a window*: turning is play state, so trying
                    // landscape never changes the file.
                    let can = p.page_play().can_turn();
                    let turned = p.is_turned();
                    let tip = match (can, turned) {
                        (false, _) => "Pick a device to turn",
                        (true, true) => "Turn to portrait",
                        (true, false) => "Turn to landscape",
                    };
                    let r = ui::icon_button(ui, icon::TURN_DEVICE, size, glyph, turned && can, can);
                    turn = r.on_hover_text(tip).clicked() && can;
                    // *Reduce motion*: every timeline held at its design, as a
                    // system asking for reduced motion shows the exported page.
                    let has = p.player.has_timelines();
                    let still = p.player.reduce_motion();
                    let tip = match (has, still) {
                        (false, _) => "No timeline to hold",
                        (true, true) => "Play motion",
                        (true, false) => "Reduce motion",
                    };
                    let r = ui::icon_button(ui, icon::PAUSE, size, glyph, still && has, has);
                    reduce = r.on_hover_text(tip).clicked() && has;
                    if let Some((text, strength)) = readout {
                        ui.add_space(BAR_GROUP_GAP);
                        ui.label(
                            egui::RichText::new(text)
                                .size(ui::CAPTION_PT)
                                .color(theme::text::faint().gamma_multiply(strength)),
                        );
                    }
                    if let Some(chip) = chip {
                        ui.add_space(BAR_GROUP_GAP);
                        ui::scope_chip(ui, icon::DATABASE, chip, None);
                    }
                });
            });
        });
    }
    // The recording row, drawn last so it is the one on top of the faded row.
    if t > 0.0 {
        ui.scope_builder(egui::UiBuilder::new().max_rect(row).layout(layout), |ui| {
            ui.multiply_opacity(t);
            if !recording {
                ui.disable();
            }
            ui.spacing_mut().item_spacing.x = BAR_BUTTON_GAP;
            button(ui, icon::STOP, true, "Stop recording", BarAct::Record);
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(clock(p.player.now()))
                    .size(ui::CAPTION_PT)
                    .color(color::danger()),
            );
        });
    }
    if turn {
        act = Some(BarAct::Turn);
    }
    if reduce {
        act = Some(BarAct::ReduceMotion);
    }
    act.or(picked)
}

/// Whether the system asks for reduced motion: what the player's *Reduce
/// motion* starts as. Linux has no one setting to read, so it starts off there.
fn os_reduces_motion() -> bool {
    #[cfg(target_os = "macos")]
    {
        objc2_app_kit::NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW,
        };
        let mut animate: i32 = 1;
        // SAFETY: the out pointer is a live BOOL for the call's length.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&mut animate as *mut i32).cast(),
                0,
            )
        };
        ok != 0 && animate == 0
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        false
    }
}

/// The state card's rows: each variable with its value, set by typing (a
/// number or text) or a switch (a boolean). A colour is shown, not set.
fn state_rows(ui: &mut egui::Ui, p: &mut Playing) {
    screen_row(ui, p);
    let opened = p.player.opened_rows();
    // A section's eyebrow stands a row gap further off the rows above it.
    let section = |ui: &mut egui::Ui, name: &str| {
        ui.add_space(ui::CARD_ROW_GAP);
        ui.label(ui::eyebrow(name));
    };
    if !opened.is_empty() {
        section(ui, "Opened rows");
        for (i, row) in opened.iter().enumerate() {
            opened_row(ui, p, i, row);
        }
    }
    let tables = p.player.tables();
    if !tables.is_empty() {
        section(ui, "Tables");
        for row in &tables {
            table_row(ui, p, row);
        }
    }
    let modes = p.player.modes();
    if !modes.is_empty() {
        section(ui, "Modes");
        let mut kit = None;
        for (i, row) in modes.iter().enumerate() {
            // A kit's collections under the kit's name, as Set mode lists them.
            if let Some(k) = row.kit.as_deref()
                && kit != Some(k)
            {
                kit = Some(k);
                let name = crate::panels::binding::kit_name(p.player.document(), k);
                ui.label(ui::eyebrow(&name));
            }
            mode_row(ui, p, i, row);
        }
        section(ui, "Variables");
    }
    let rows = p.player.values();
    if rows.is_empty() {
        ui::empty_note(ui, "No variables");
        return;
    }
    for row in rows {
        // A value play set reads strong, one it has not muted.
        let ink = ui::switch_row_ink(row.played);
        match (&row.value, row.kind) {
            (Value::Boolean(b), VarKind::Boolean) => {
                if ui::switch_row_h(ui, &row.name, *b, ui::CONTROL_H).clicked() {
                    let _ = p.player.set_value(row.var, Value::Boolean(!b));
                }
            }
            (Value::Number(_) | Value::String(_), _) => {
                let shown = match &row.value {
                    Value::Number(n) => number_text(*n),
                    Value::String(s) => s.clone(),
                    _ => String::new(),
                };
                let w = state_control_w(ui);
                ui::label_row(ui, &row.name, ink, |ui| {
                    let mut text = match ui::Draft::live(&mut p.draft, ui.ctx(), row.var) {
                        Some(d) => d.text.clone(),
                        None => shown,
                    };
                    let r = ui::text_field(ui, egui::vec2(w, ui::CONTROL_H), &mut text, "");
                    // Set on leaving the field, as every field commits; a
                    // number that does not read is dropped.
                    if let Some(typed) = ui::Draft::follow(&mut p.draft, &r, row.var, &text) {
                        let value = match row.kind {
                            VarKind::Number => typed.trim().parse::<f64>().ok().map(Value::Number),
                            _ => Some(Value::String(typed)),
                        };
                        if let Some(v) = value {
                            let _ = p.player.set_value(row.var, v);
                        }
                    }
                });
            }
            _ => {
                ui::label_row(ui, &row.name, ink, |ui| {
                    ui.label(
                        egui::RichText::new(crate::modes::player::value_words(&row.value))
                            .size(ui::SMALL_PT)
                            .color(theme::text::muted()),
                    );
                });
            }
        }
    }
}

/// How wide the state card's controls are: the share of the row its name
/// leaves them.
fn state_control_w(ui: &egui::Ui) -> f32 {
    ui.available_width() * STATE_CONTROL_SHARE
}

/// The share of a state card row its control takes.
const STATE_CONTROL_SHARE: f32 = 0.55;

/// How many steps *Back* goes from here: each open overlay closes first, then
/// the navigation history pops.
fn back_steps(player: &Player) -> usize {
    player.overlays().len() + player.history().len()
}

/// The state card's first row: the frame shown, and how far *Back* reaches.
fn screen_row(ui: &mut egui::Ui, p: &Playing) {
    let w = ui.available_width();
    let doc = p.player.document();
    let name = crate::private::layer(doc, p.player.screen()).into_owned();
    let back = match back_steps(&p.player) {
        0 => "No way back".to_string(),
        n => format!("{n} back"),
    };
    ui.allocate_ui_with_layout(
        egui::vec2(w, ui::CONTROL_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(theme::icon_text(
                icon::FRAME,
                ui::CONTROL_GLYPH_PT,
                theme::text::dim(),
            ));
            ui.add_space(4.0);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    egui::RichText::new(back)
                        .size(ui::CAPTION_PT)
                        .color(theme::text::faint()),
                );
                ui.add_space(8.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    let text = egui::RichText::new(name)
                        .size(ui::SMALL_PT)
                        .color(theme::text::strong());
                    ui.add(egui::Label::new(text).truncate());
                });
            });
        },
    );
}

/// One collection's row in the state card: its name and a dropdown of its modes.
/// A pick sets the mode on every page, as *Set mode* does by default; a screen
/// that sets its own shows that one, the dropdown dim.
fn mode_row(ui: &mut egui::Ui, p: &mut Playing, i: usize, row: &mastik_play::ModeRow) {
    let field = state_control_w(ui);
    let mut pick = None;
    ui::label_row(ui, &row.name, theme::text::muted(), |ui| {
        let shown = row
            .modes
            .iter()
            .find(|(m, _)| *m == row.current)
            .map_or(String::new(), |(_, n)| n.clone());
        let r = ui::disable_unless(ui, !row.screen_sets, |ui| {
            ui::fitted_combo(ui, ("play-mode", i), field, &shown, &shown, |ui| {
                ui::menu_rows(ui);
                for (m, n) in &row.modes {
                    let on = *m == row.current;
                    if ui.selectable_label(on, n).clicked() && !on {
                        pick = Some(*m);
                    }
                }
            })
        });
        r.response
            .on_disabled_hover_text(format!("This screen sets its own {} mode", row.name));
    });
    if let Some(m) = pick {
        p.player.input(mastik_play::Input::SetMode(m));
    }
}

/// One data set's row in *Opened rows*: its name, and a dropdown of its rows
/// by number and first cell, the open one ticked. A pick opens the row as a tap
/// on it would.
fn opened_row(ui: &mut egui::Ui, p: &mut Playing, i: usize, row: &mastik_play::OpenedRow) {
    let field = state_control_w(ui);
    let mut pick = None;
    let label = |n: usize| crate::data::lists::row_words(n, row.rows.get(n).map(String::as_str));
    ui::label_row(ui, &row.name, theme::text::muted(), |ui| {
        let shown = crate::data::lists::row_words(row.current, Some(&row.open));
        ui::fitted_combo(ui, ("play-opened", i), field, &shown, &shown, |ui| {
            ui::menu_rows(ui);
            for n in 0..row.rows.len().min(crate::data::lists::ROWS_LISTED) {
                let on = n == row.current;
                if ui.selectable_label(on, label(n)).clicked() && !on {
                    pick = Some(n);
                }
            }
        });
    });
    if let Some(n) = pick {
        p.player.input(mastik_play::Input::OpenRow {
            data: row.data,
            row: n,
        });
    }
}

/// One table in *Tables*: its name, its rows in play against the document's,
/// *Show* opening it read-only over the screen, and *Reset* putting it back.
fn table_row(ui: &mut egui::Ui, p: &mut Playing, row: &mastik_play::TableRow) {
    let (mut show, mut reset) = (false, false);
    let shown = p.table_shown.as_ref().is_some_and(|(d, _)| *d == row.data);
    ui::label_row(ui, &row.name, ui::switch_row_ink(true), |ui| {
        let button = |ui: &mut egui::Ui, glyph, on| {
            ui::icon_button(ui, glyph, ui::CONTROL_H, ui::CONTROL_GLYPH_PT, on, true)
        };
        reset = button(ui, icon::ARROW_COUNTER_CLOCKWISE, false)
            .on_hover_text(format!("Put {} back as the document has it", row.name))
            .clicked();
        show = button(ui, icon::TABLE, shown)
            .on_hover_text(format!("{} as it is in play, read-only", row.name))
            .clicked();
        let count = format!(
            "{} \u{b7} {} in the file",
            ui::count_as(row.rows, "row", "rows"),
            row.in_file
        );
        ui.label(
            egui::RichText::new(count)
                .size(ui::CAPTION_PT)
                .color(theme::text::faint()),
        );
    });
    if show {
        p.table_shown = match shown {
            true => None,
            false => Some((row.data, crate::data::window::ChartData::played())),
        };
    }
    if reset {
        p.player.input(mastik_play::Input::ResetTable(row.data));
    }
}

/// A value the state card shows but cannot set, in words.
pub(crate) fn value_words(v: &Value) -> String {
    match v {
        Value::Color(c) => {
            let [r, g, b, a] = c.to_rgba8().to_u8_array();
            match a {
                255 => format!("#{r:02x}{g:02x}{b:02x}"),
                _ => format!("#{r:02x}{g:02x}{b:02x}{a:02x}"),
            }
        }
        Value::Number(n) => number_text(*n),
        Value::String(s) => s.clone(),
        Value::Boolean(b) => crate::panels::binding::bool_word(*b).into(),
    }
}

/// The device pixels a window of the screen drawn at `size` points takes at
/// `ppp`, scaled down as a whole so neither side passes `limit`, the device's
/// largest texture side: past it the GPU refuses the texture and the app
/// aborts. A window that large is drawn softer, stretched over its rect.
fn screen_pixels(size: egui::Vec2, ppp: f32, limit: usize) -> (u32, u32) {
    let (w, h) = (size.x * ppp, size.y * ppp);
    let limit = limit.max(1) as f32;
    let shrink = (limit / w.max(h)).min(1.0);
    let side = |v: f32| ((v * shrink).round() as u32).clamp(1, limit as u32);
    (side(w), side(h))
}

/// The part of a screen laid at `rect`, `scale` points per screen unit, that
/// `clip` shows: its rect in points, grown out to whole device pixels at `ppp`
/// so the texture lands one texel to a pixel, and that rect in screen units.
/// `None` when none of it shows.
fn shown_window(
    rect: egui::Rect,
    clip: egui::Rect,
    scale: f32,
    ppp: f32,
) -> Option<(egui::Rect, mastik_core::kurbo::Rect)> {
    let shown = rect.intersect(clip);
    if !shown.is_positive() || scale <= 0.0 || ppp <= 0.0 {
        return None;
    }
    let at = egui::Rect::from_min_max(
        ((shown.min.to_vec2() * ppp).floor() / ppp).to_pos2(),
        ((shown.max.to_vec2() * ppp).ceil() / ppp).to_pos2(),
    );
    let units = |p: egui::Pos2| {
        (
            f64::from((p.x - rect.min.x) / scale),
            f64::from((p.y - rect.min.y) / scale),
        )
    };
    Some((
        at,
        mastik_core::kurbo::Rect::from_points(units(at.min), units(at.max)),
    ))
}

/// Whether the document `p` plays is the one in front: its tab is active, or
/// no tab shows it.
fn plays_front(p: &Playing, tabs: &crate::tabs::Tabs) -> bool {
    p.tab.is_none() || p.tab == tabs.active
}

/// The session holding the document `tab` plays: `session`, the fields', while
/// that tab is active or no tab shows it, else the one parked with the tab;
/// `None` once the tab is closed or not read.
fn played_session<'a>(
    session: &'a crate::session::EditorSession,
    tabs: &'a crate::tabs::Tabs,
    tab: Option<TabId>,
) -> Option<&'a crate::session::EditorSession> {
    match tab {
        Some(t) if tabs.active != Some(t) => match &tabs.get(t)?.body {
            crate::tabs::Body::Parked(parked) => Some(&parked.session),
            _ => None,
        },
        _ => Some(session),
    }
}

/// [`played_session`], to change.
fn played_session_mut<'a>(
    session: &'a mut crate::session::EditorSession,
    tabs: &'a mut crate::tabs::Tabs,
    tab: Option<TabId>,
) -> Option<&'a mut crate::session::EditorSession> {
    match tab {
        Some(t) if tabs.active != Some(t) => match &mut tabs.get_mut(t)?.body {
            crate::tabs::Body::Parked(parked) => Some(&mut parked.session),
            _ => None,
        },
        _ => Some(session),
    }
}

impl crate::app::MastikApp {
    /// Play the prototype from the current page in `place`, where `start_for`
    /// says: the selected frame, the page's first flow, the page's first frame,
    /// or another page's flow. Scripts the person has not seen run here are
    /// shown first.
    pub(crate) fn play(&mut self, ctx: &egui::Context, place: Place, from_present: bool) {
        let doc = &self.session.doc;
        let page = self.session.page;
        let selected = self.selected_frame();
        let Some(start) = start_for(doc, page, selected) else {
            self.session
                .info("Nothing to play: the page has no frames".to_string());
            return;
        };
        self.play_at(ctx, start, place, from_present);
    }

    /// The top-level frame selected on the canvas's page, if any.
    pub(crate) fn selected_frame(&self) -> Option<NodeId> {
        let doc = &self.session.doc;
        let page = self.session.page;
        self.session.selection.ids().iter().copied().find(|id| {
            doc.get(*id).is_some_and(|n| {
                n.parent() == Some(page)
                    && matches!(n.kind(), mastik_core::NodeKind::Artboard { .. })
            })
        })
    }

    /// The bar's flow menu for `p`: the flows of the page it plays, and the
    /// frame selected on the canvas while the canvas shows the played document.
    fn flow_menu_for(&self, p: &Playing) -> FlowMenu {
        let doc = p.player.document();
        let page = p.player.page();
        let flows = doc.page(page).map_or_else(Vec::new, |info| {
            info.flows
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let name = crate::private::flow(&f.name, i).into_owned();
                    let start = crate::private::layer(doc, f.value.start).into_owned();
                    (FlowRef { page, flow: f.id }, name, start)
                })
                .collect()
        });
        let in_front = plays_front(p, &self.tabs);
        let frame = in_front.then(|| self.selected_frame()).flatten().map(|f| {
            let name = crate::private::layer(&self.session.doc, f).into_owned();
            (f, name)
        });
        FlowMenu {
            shown: self.play_title(p),
            page: crate::private::page(doc, page).into_owned(),
            flows,
            frame,
            no_frame: match in_front {
                true => "Select a frame on the canvas",
                false => "The canvas shows another document",
            },
            current: match p.start {
                Start::Flow(r) => Some(r),
                Start::Frame(_) => None,
            },
        }
    }

    /// Each script a *Run script* of the document names whose current source
    /// this machine has not shown, by name and source.
    fn unseen_scripts(&self) -> Vec<(String, String)> {
        let doc = &self.session.doc;
        scripts_played(doc)
            .into_iter()
            .filter_map(|id| {
                let s = doc.script(id)?;
                let key = crate::prefs::disclosure_key(doc.meta().id.as_deref(), id);
                let seen = key.is_some_and(|k| self.prefs.disclosed(&k, &s.source));
                (!seen).then(|| (s.name.clone(), s.source.clone()))
            })
            .collect()
    }

    /// Play from `start` in `place`, the scripts the person has not seen run
    /// here shown first.
    pub(crate) fn play_at(
        &mut self,
        ctx: &egui::Context,
        start: Start,
        place: Place,
        from_present: bool,
    ) {
        let unseen = self.unseen_scripts();
        if !unseen.is_empty() {
            self.modals.play_disclosure = Some(Owed {
                start,
                place,
                from_present,
                scripts: unseen,
            });
            return;
        }
        self.play_from(ctx, start, place, from_present);
    }

    /// Start playing at `start`, the disclosure owed already shown.
    pub(crate) fn play_from(
        &mut self,
        ctx: &egui::Context,
        start: Start,
        place: Place,
        from_present: bool,
    ) {
        self.stop_playing(ctx);
        let player = match Player::new(&self.session.doc, start, crate::infra::ids::random_actor())
        {
            // *Reduce motion* starts from the system's own setting.
            Ok(mut p) => {
                if os_reduces_motion() {
                    p.input(Input::ReduceMotion(true));
                }
                p
            }
            Err(e) => {
                self.session.fail(format!("Cannot play: {e}"));
                return;
            }
        };
        self.session.history.keep_journal(true);
        let mut p = Playing::new(player, start, self.tabs.active, place);
        p.from_present = from_present;
        p.canvas = self.canvas.another();
        if place == Place::Fullscreen {
            p.was_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        self.playing = Some(Box::new(p));
    }

    /// Stop playing, putting the window back as play found it.
    pub(crate) fn stop_playing(&mut self, ctx: &egui::Context) {
        let Some(p) = self.playing.take() else {
            return;
        };
        if p.place == Place::Fullscreen && !p.was_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if p.place == Place::Detached {
            self.prefs.save();
        }
        if p.sharing.as_ref().is_some_and(|s| s.is_sharing()) {
            self.session
                .info("Stopped sharing — the player closed".to_string());
        }
        // The played document's journal, parked behind another tab or not.
        if let Some(s) = played_session_mut(&mut self.session, &mut self.tabs, p.tab) {
            s.history.keep_journal(false);
        }
    }

    /// The takes of a player playing the document in front: the export card
    /// replays them against that document, so another document's never show.
    pub(crate) fn front_takes(&self) -> &[TakeRec] {
        self.playing
            .as_ref()
            .filter(|p| plays_front(p, &self.tabs))
            .map_or(&[], |p| &p.takes)
    }

    /// Whether the player holds the keyboard this pass.
    pub(crate) fn player_holds_keys(&self) -> bool {
        self.playing
            .as_ref()
            .is_some_and(|p| p.focused && p.place != Place::Detached)
    }

    /// Hand this pass's plain keys to the player, then the editor's chords to
    /// the keymap as ever.
    pub(crate) fn player_keys(&mut self, ctx: &egui::Context) {
        if let Some(p) = self.playing.as_mut() {
            let gave_back = p.take_keys(ctx);
            if gave_back && p.place == Place::Fullscreen {
                match p.from_present {
                    true => self.stop_playing(ctx),
                    false => self.place_player(ctx, Place::Over),
                }
            }
        }
        for action in crate::input::resolve(ctx, self.keymap_mode(), self.prefs.nudge) {
            self.dispatch(ctx, action);
        }
    }

    /// Move the player to `place`.
    pub(crate) fn place_player(&mut self, ctx: &egui::Context, place: Place) {
        let Some(p) = self.playing.as_mut() else {
            return;
        };
        if p.place == place {
            return;
        }
        if p.place == Place::Fullscreen && !p.was_fullscreen {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(false));
        }
        if p.place == Place::Detached {
            self.prefs.save();
        }
        if place == Place::Fullscreen {
            p.was_fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(true));
        }
        p.from_present = false;
        p.detached_full = false;
        p.window_from = None;
        p.window_size = None;
        p.place = place;
        p.focused = true;
    }

    /// Bring the player up to date with the document it plays: the commits since
    /// last pass, a document read again (restart), a tab closed (stop).
    fn follow_document(&mut self, ctx: &egui::Context) {
        let Some(p) = self.playing.as_mut() else {
            return;
        };
        if let Some(tab) = p.tab
            && !self.tabs.list.iter().any(|t| t.id == tab)
        {
            self.stop_playing(ctx);
            return;
        }
        // Only the document in front commits; a parked one waits, and its player
        // catches up when it comes back.
        if p.tab != self.tabs.active {
            return;
        }
        let now = ctx.input(|i| i.time);
        if !self.session.history.keeps_journal() {
            // The session read another document in: play it again from the start,
            // its scripts this machine has not shown shown first, as at Play.
            self.session.history.keep_journal(true);
            if !self.unseen_scripts().is_empty() {
                let Some(p) = self.playing.as_ref() else {
                    return;
                };
                let (start, place, from_present) = (p.start, p.place, p.from_present);
                self.stop_playing(ctx);
                self.play_at(ctx, start, place, from_present);
                return;
            }
            let Some(p) = self.playing.as_mut() else {
                return;
            };
            match Player::new(
                &self.session.doc,
                p.start,
                crate::infra::ids::random_actor(),
            ) {
                Ok(mut fresh) => {
                    // A fresh player starts with motion on; the run's switch carries.
                    fresh.input(Input::ReduceMotion(p.player.reduce_motion()));
                    p.player = fresh;
                    p.touch = false;
                    // The fresh player's scene can equal the old one, so the
                    // stored picture of the old document is dropped, as Restart
                    // drops it.
                    p.drawn = None;
                    p.draft = None;
                }
                Err(_) => {
                    self.stop_playing(ctx);
                    return;
                }
            }
            if let Some(s) = p.sharing.as_mut() {
                s.changed(now);
            }
            return;
        }
        let journal = self.session.history.take_journal();
        for a in &journal {
            let _ = match a.restoring {
                true => p.player.apply_restoring(&a.tx),
                false => p.player.apply_edit(&a.tx),
            };
        }
        if !journal.is_empty() {
            p.pulse_at = Some(now);
            ctx.request_repaint();
        }
        if let Some(s) = p.sharing.as_mut() {
            if !journal.is_empty() {
                s.changed(now);
            }
            s.send(ctx, &self.session.doc, &self.session.resolved, now);
        }
    }

    /// The player for this pass: follow the document, tick, and draw it where it
    /// shows. Called once per editor pass, after the canvas.
    pub(crate) fn player_ui(&mut self, ctx: &egui::Context) {
        self.play_disclosure_card(ctx);
        self.follow_document(ctx);
        let now = ctx.input(|i| i.time);
        let Some(mut p) = self.playing.take() else {
            return;
        };
        p.tick(ctx, now);
        let act = match p.place {
            Place::Over => self.player_card(ctx, &mut p),
            Place::Detached => self.player_window(ctx, &mut p),
            Place::Fullscreen => None,
        };
        self.playing = Some(p);
        if let Some(a) = act {
            self.player_act(ctx, a);
        }
        // Still holding the keys, it stands over a popover left open beside it.
        if self.player_holds_keys() {
            crate::ui::keep_modal_escape(ctx);
        }
    }

    /// Present mode's branch of the frame: the player filling the window.
    pub(crate) fn player_fullscreen_ui(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        self.follow_document(&ctx);
        let now = ctx.input(|i| i.time);
        let Some(mut p) = self.playing.take() else {
            return;
        };
        p.tick(&ctx, now);
        if !self.modal_is_up() {
            let gave_back = p.take_keys(&ctx);
            p.focused = true;
            if gave_back {
                self.playing = Some(p);
                match self.playing.as_ref().is_some_and(|p| p.from_present) {
                    true => self.stop_playing(&ctx),
                    false => self.place_player(&ctx, Place::Over),
                }
                return;
            }
            // The editor is hidden, so of its keymap only what reaches the
            // document passes: undo, redo and save. A text field keeps its keys,
            // and none pass while another document is in front behind the player.
            if !ctx.text_edit_focused() && plays_front(&p, &self.tabs) {
                for action in crate::input::passing_keys(&ctx, self.prefs.nudge) {
                    self.dispatch(&ctx, action);
                }
            }
        }
        let act = self.player_body(ui, &mut p, ui.available_rect_before_wrap());
        self.playing = Some(p);
        if let Some(a) = act {
            self.player_act(&ctx, a);
        }
    }

    /// The screen, bar and state card, laid out in `rect`.
    fn player_body(
        &mut self,
        ui: &mut egui::Ui,
        p: &mut Playing,
        rect: egui::Rect,
    ) -> Option<BarAct> {
        let play = p.page_play();
        let scaling = play.scaling;
        let bar_h = ui::CONTROL_H + 8.0;
        let card_w = if p.side_open() { SIDE_W } else { 0.0 };
        // Filling a screen, the bar floats over the bottom edge and hides.
        let floating = p.place == Place::Fullscreen || p.detached_full;
        let room = match floating {
            true => egui::vec2(rect.width() - card_w, rect.height()),
            false => egui::vec2(rect.width() - card_w, rect.height() - bar_h),
        };
        // The screen laid out at the room, or the device's size, turned or not.
        // Over the canvas the card is sized from the screen, so there the room
        // cannot lay it out: a screen with no device plays as drawn.
        let units = Size::new(f64::from(room.x), f64::from(room.y));
        let want = match p.place == Place::Over && !play.can_turn() {
            true => None,
            false => play.play_size(scaling, p.is_turned(), units),
        };
        let was = p.player.play_size();
        let now = ui.input(|i| i.time);
        if p.player.set_play_size(want) {
            p.drawn = None;
            // A resize or a turn, not play's first size; over the canvas the
            // card never resizes and its bar has no room for the readout.
            if was.is_some() && want.is_some() && p.place != Place::Over {
                p.resized_at = Some(now);
            }
        }
        let scene = p.player.scene();
        let scale = fit_scale(scene.size, room, scaling);
        let size = egui::vec2(scene.size.width as f32, scene.size.height as f32) * scale;
        let screen_area = egui::Rect::from_min_size(rect.min, room);
        let screen = egui::Rect::from_center_size(screen_area.center(), size)
            .intersect(screen_area)
            .with_min_x((screen_area.center().x - size.x / 2.0).max(screen_area.left()))
            .with_min_y((screen_area.center().y - size.y / 2.0).max(screen_area.top()));
        let screen = egui::Rect::from_min_size(screen.min, size);
        // A screen taller than the room scrolls the stage, as the export's does:
        // the wheel the prototype leaves unused moves it.
        let overflow = (size.y - room.y).max(0.0);
        p.stage_y = p.stage_y.clamp(0.0, overflow);
        // A timeline following the screen's own scroll reads it in the
        // screen's units; under *Fit* nothing overflows, so it holds at 0.
        if scale > 0.0 {
            let view = room.y.min(size.y) / scale;
            p.player
                .set_stage_scroll(f64::from(p.stage_y / scale), f64::from(view));
            // The scroll may have started a timeline that waited for the view,
            // after this frame's tick asked for what it needed.
            if p.player.scene_moves() {
                ui.ctx().request_repaint();
            }
        }
        let screen = screen.translate(egui::vec2(0.0, -p.stage_y));
        let ground =
            crate::ui::color_to_egui(crate::session::page_ground(p.player.document(), scene.page));
        ui.painter().rect_filled(screen_area, 0.0, ground);
        let bar_rect = egui::Rect::from_min_size(
            egui::pos2(rect.left(), rect.bottom() - bar_h),
            egui::vec2(rect.width(), bar_h),
        );
        let shown = match floating {
            true => p.bar_shown(ui, bar_rect, now),
            false => 1.0,
        };
        // The pointer drives the screen short of a floating bar while it shows:
        // egui reports a press on a bar button to the screen beneath it too.
        let mut hit = screen.intersect(screen_area);
        if floating && shown > 0.0 {
            hit.max.y = hit.max.y.min(bar_rect.top()).max(hit.min.y);
        }
        ui.scope_builder(egui::UiBuilder::new().max_rect(screen_area), |ui| {
            ui.set_clip_rect(screen_area.intersect(ui.clip_rect()));
            p.drive_pointer(ui, hit, screen, scale);
            p.paint_screen(ui, screen, scale, ground);
        });
        let scrolled = (p.stage_y - p.wheel_left).clamp(0.0, overflow);
        if scrolled != p.stage_y {
            p.stage_y = scrolled;
            ui.ctx().request_repaint();
        }
        // One pulse round the screen when a live edit lands.
        if let Some(at) = p.pulse_at {
            let age = now - at;
            match age < PULSE_LEN {
                true => {
                    let a = ((1.0 - age / PULSE_LEN) * 200.0) as u8;
                    ui.painter().rect_stroke(
                        screen.intersect(screen_area),
                        0.0,
                        egui::Stroke::new(2.0, color::accent_a(a)),
                        egui::StrokeKind::Inside,
                    );
                    ui.ctx().request_repaint();
                }
                false => p.pulse_at = None,
            }
        }
        // *Show*'s table over the screen, while play still holds it.
        if let Some((data, state)) = &mut p.table_shown {
            let closed = match p.player.document().data_set(*data) {
                Some(set) => {
                    crate::data::window::played_table_card(ui.ctx(), screen_area, set, state)
                }
                None => true,
            };
            if closed {
                p.table_shown = None;
            }
        }
        let mut card_act = None;
        if p.side_open() {
            let card = egui::Rect::from_min_size(
                egui::pos2(screen_area.right(), rect.top()),
                egui::vec2(card_w, room.y),
            );
            ui.painter().rect_filled(card, 0.0, color::card());
            // A canvas card's side inset; the first row is a full control
            // high, so half of it above and below.
            let pad = crate::ui::CANVAS_CARD_PAD;
            ui.scope_builder(
                egui::UiBuilder::new()
                    .max_rect(card.shrink2(egui::vec2(pad, pad / 2.0)))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
                |ui| match p.sharing.as_ref().filter(|s| s.open) {
                    Some(s) => {
                        card_act = s.card(ui, p.player.document()).map(|a| match a {
                            crate::modes::phone::CardAct::Retry => BarAct::ShareRetry,
                            crate::modes::phone::CardAct::Stop => BarAct::ShareStop,
                            crate::modes::phone::CardAct::Copied => BarAct::ShareCopied,
                        });
                    }
                    None => {
                        egui::ScrollArea::vertical()
                            .id_salt("player-state")
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(
                                egui::scroll_area::ScrollBarVisibility::AlwaysHidden,
                            )
                            .show(ui, |ui| {
                                // The inspector's row pitch, as every column of
                                // rows of controls keeps.
                                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                                state_rows(ui, p);
                            });
                    }
                },
            );
        }
        let mut act = None;
        if shown > 0.0 {
            let readout = p.readout(ui.ctx(), now);
            let chip = (p.place == Place::Fullscreen)
                .then(|| p.width_chip())
                .flatten();
            let flows = self.flow_menu_for(p);
            ui.scope_builder(egui::UiBuilder::new().max_rect(bar_rect), |ui| {
                ui.multiply_opacity(shown);
                // Its own ground only where it floats over the screen: over the
                // canvas and in the window it sits on the card's, and a square
                // fill there would cover the card's rounded corners.
                if floating {
                    ui.painter().rect_filled(bar_rect, 0.0, color::card());
                }
                ui.scope_builder(
                    egui::UiBuilder::new()
                        .max_rect(bar_rect.shrink2(egui::vec2(8.0, 4.0)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    |ui| act = bar(ui, p, &flows, readout, chip.as_deref()),
                );
            });
        }
        act.or(card_act)
    }

    /// The card over the canvas. Answers the bar's act, or `Close` for its ✕.
    fn player_card(&mut self, ctx: &egui::Context, p: &mut Playing) -> Option<BarAct> {
        let canvas = self.canvas_rect;
        let scene = p.player.scene();
        let room = egui::vec2(canvas.width(), canvas.height() - 120.0) * OVER_SHARE;
        let scale = fit_scale(scene.size, room, Scaling::Fit);
        let card_w = if p.side_open() { SIDE_W } else { 0.0 };
        let w = (scene.size.width as f32 * scale + card_w).max(OVER_MIN_W);
        let body_h = scene.size.height as f32 * scale + ui::CONTROL_H + 8.0;
        let id = egui::Id::unique(CARD_ID);
        let at =
            egui::pos2(canvas.right() - w - 24.0, canvas.top() + 24.0) + ui::card_drag(ctx, id);
        let title = self.play_title(p);
        let mut act = None;
        let mut pressed_in = false;
        egui::Window::new("Prototype")
            .id(id)
            .title_bar(false)
            .resizable(false)
            .collapsible(false)
            .movable(false)
            .fixed_size(egui::vec2(w, crate::ui::CANVAS_CARD_HEAD_H + 1.0 + body_h))
            .current_pos(at)
            .frame(crate::ui::card_frame().inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let chip = p.width_chip();
                let closed = crate::ui::card_head_with(ui, w, &title, |ui| {
                    if let Some(chip) = &chip {
                        ui::scope_chip(ui, icon::DATABASE, chip, None);
                    }
                });
                if closed {
                    act = Some(BarAct::Close);
                }
                ui::card_rule(ui);
                let (rect, _) = ui.allocate_exact_size(egui::vec2(w, body_h), egui::Sense::hover());
                if let Some(a) = self.player_body(ui, p, rect) {
                    act = Some(a);
                }
                pressed_in = ui.ui_contains_pointer();
            });
        // A press on the canvas gives the keyboard back to the editor.
        if ctx.input(|i| i.pointer.any_pressed()) && !pressed_in {
            p.focused = false;
        }
        act
    }

    /// The detached window: the same body in a viewport of its own, wearing the
    /// app's title bar. Its keys are its own.
    fn player_window(&mut self, ctx: &egui::Context, p: &mut Playing) -> Option<BarAct> {
        let chrome = crate::platform::chrome::Chrome::current();
        let title = format!("{} — Mastik", self.play_title(p));
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size(p.window_size())
            .with_min_inner_size(egui::vec2(OVER_MIN_W, 200.0));
        if let Some([x, y]) = *p.window_from.get_or_insert(self.prefs.player_window) {
            builder = builder.with_position(egui::pos2(x, y));
        }
        let builder = chrome.viewport(builder);
        let id = egui::ViewportId::from_hash_of(WINDOW_ID);
        let mut act = None;
        let mut moved_to = None;
        ctx.show_viewport_immediate(id, builder, |ctx, _class| {
            if ctx.input(|i| i.viewport().close_requested()) {
                act = Some(BarAct::Close);
            }
            moved_to = ctx
                .input(|i| i.viewport().outer_rect)
                .map(|r| [r.min.x, r.min.y]);
            let focused = ctx.input(|i| i.focused);
            if focused {
                p.focused = true;
                p.take_keys(ctx);
            }
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(color::card()))
                .show(ctx, |ui| {
                    let full = ui.max_rect();
                    let head = egui::Rect::from_min_size(
                        full.min,
                        egui::vec2(full.width(), crate::app::TOP_BAR_H),
                    );
                    crate::platform::chrome::drag_strip(ui, head, true);
                    ui.scope_builder(
                        egui::UiBuilder::new()
                            .max_rect(head.shrink2(egui::vec2(12.0, 0.0)))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                        |ui| {
                            ui.label(
                                egui::RichText::new(&title)
                                    .size(ui::SMALL_PT)
                                    .color(theme::text::muted()),
                            );
                            if let Some(chip) = p.width_chip() {
                                ui.add_space(8.0);
                                ui::scope_chip(ui, icon::DATABASE, &chip, None);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| crate::platform::chrome::caption_buttons(ui, chrome, true),
                            );
                        },
                    );
                    let body = full.with_min_y(head.bottom());
                    if let Some(a) = self.player_body(ui, p, body) {
                        act = Some(a);
                    }
                });
            if p.detached_full != ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(p.detached_full));
            }
        });
        // Kept as it moves, written when play leaves the window (`stop_playing`,
        // `place_player`), not on every pass of a drag.
        if let Some(at) = moved_to {
            self.prefs.player_window = Some(at);
        }
        // In the detached window, *Fullscreen* fills its own screen.
        if act == Some(BarAct::Fullscreen) {
            p.detached_full = !p.detached_full;
            return None;
        }
        act
    }

    /// The player's title: the flow's name, else the page's, masked in private
    /// mode as the page and flow names are everywhere.
    fn play_title(&self, p: &Playing) -> String {
        play_name(p).shown().into_owned()
    }

    /// Makes the played document's tab the active one, when another is in front.
    fn bring_played_forward(&mut self) {
        if let Some(tab) = self.playing.as_ref().and_then(|p| p.tab)
            && self.tabs.active != Some(tab)
        {
            self.activate_tab(tab);
        }
    }

    fn player_act(&mut self, ctx: &egui::Context, act: BarAct) {
        match act {
            BarAct::Flow(r) => self.replay_from(Start::Flow(r), ctx.input(|i| i.time)),
            BarAct::Frame(f) => self.replay_from(Start::Frame(f), ctx.input(|i| i.time)),
            BarAct::Close => self.stop_playing(ctx),
            BarAct::Detach => self.place_player(ctx, Place::Detached),
            BarAct::Attach => self.place_player(ctx, Place::Over),
            BarAct::Fullscreen => {
                // Fullscreen passes undo, redo and save to the front session:
                // bring the played document forward so they act on what shows.
                self.bring_played_forward();
                self.place_player(ctx, Place::Fullscreen);
            }
            BarAct::Export => {
                // The card exports the document in front.
                self.bring_played_forward();
                let takes = !self.front_takes().is_empty();
                self.open_export(match takes {
                    true => crate::prototype_export::Output::Video,
                    false => crate::prototype_export::Output::Html,
                });
            }
            BarAct::Phone | BarAct::ShareRetry => {
                let tab = self.playing.as_ref().and_then(|p| p.tab);
                let Some(session) = played_session(&self.session, &self.tabs, tab) else {
                    return;
                };
                let doc = &session.doc;
                let Some(p) = self.playing.as_mut() else {
                    return;
                };
                match (act, p.sharing.as_mut()) {
                    (BarAct::ShareRetry, Some(s)) => s.retry(ctx, doc),
                    (_, Some(s)) => s.open = !s.open,
                    (_, None) => {
                        p.sharing =
                            Some(crate::modes::phone::Sharing::start(ctx, doc, p.opening()));
                    }
                }
                if p.sharing.as_ref().is_some_and(|s| s.open) {
                    p.card = false;
                }
            }
            BarAct::ShareStop => {
                if let Some(p) = self.playing.as_mut() {
                    p.sharing = None;
                }
                self.session.info("Stopped sharing".to_string());
            }
            BarAct::ShareCopied => self.session.info("Copied the link".to_string()),
            BarAct::Restart
            | BarAct::Hints
            | BarAct::ReduceMotion
            | BarAct::Card
            | BarAct::Record
            | BarAct::Turn => {
                let title = match self.playing.as_deref() {
                    Some(p) => play_name(p),
                    None => return,
                };
                let Some(p) = self.playing.as_mut() else {
                    return;
                };
                match act {
                    BarAct::Restart => {
                        p.player.restart();
                        p.drawn = None;
                    }
                    BarAct::Turn => p.turned = Some(!p.is_turned()),
                    BarAct::Hints => p.hints = !p.hints,
                    BarAct::ReduceMotion => {
                        let on = !p.player.reduce_motion();
                        p.player.input(Input::ReduceMotion(on));
                    }
                    BarAct::Card => {
                        p.card = !p.card;
                        if let Some(s) = p.sharing.as_mut() {
                            s.open &= !p.card;
                        }
                    }
                    _ => match p.player.is_recording() {
                        true => {
                            if let Some(take) = p.player.stop_recording() {
                                let secs = take.length / 1000.0;
                                p.takes.push(TakeRec {
                                    take,
                                    name: title,
                                    at: crate::library::clock::now(),
                                });
                                self.session.info(format!("Take recorded: {secs:.1} s"));
                            }
                        }
                        false => p.player.record(),
                    },
                }
            }
        }
    }

    /// Restart the player on `start`, where it shows: a new copy of the played
    /// document, front or parked, play state dropped as *Restart* drops it, a
    /// recording under way ended unkept. Phones sharing it open on `start` from
    /// the next page, sent once it settles from `now`.
    fn replay_from(&mut self, start: Start, now: f64) {
        let tab = self.playing.as_ref().and_then(|p| p.tab);
        let Some(session) = played_session(&self.session, &self.tabs, tab) else {
            return;
        };
        let fresh = Player::new(&session.doc, start, crate::infra::ids::random_actor());
        let Some(p) = self.playing.as_mut() else {
            return;
        };
        match fresh {
            Ok(mut fresh) => {
                fresh.input(Input::ReduceMotion(p.player.reduce_motion()));
                p.player = fresh;
                p.start = start;
                p.drawn = None;
                p.draft = None;
                p.touch = false;
                // Phones open on what the app plays now.
                let opening = p.opening();
                if let Some(s) = p.sharing.as_mut() {
                    s.set_opening(opening, now);
                }
            }
            Err(e) => self.session.fail(format!("Cannot play: {e}")),
        }
    }

    /// The card a prototype's scripts are shown in before they first run here,
    /// as Command Mode shows a document's script before its first run.
    fn play_disclosure_card(&mut self, ctx: &egui::Context) {
        let Some(Owed {
            start,
            place,
            from_present,
            scripts,
        }) = self.modals.play_disclosure.clone()
        else {
            return;
        };
        const W: f32 = 472.0;
        let mut answer = None;
        let outside = crate::ui::canvas_card(
            ctx,
            "play-scripts",
            self.canvas_rect,
            W,
            crate::ui::CardHold::Modal,
            |ui| {
                if crate::ui::card_head(ui, W, "This prototype runs scripts") {
                    answer = Some(false);
                }
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(crate::ui::CANVAS_CARD_PAD as i8, 4))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 12.0;
                        ui.label(
                            egui::RichText::new(
                                "Its interactions run these scripts on the played copy. \
                                 Read them before you play.",
                            )
                            .size(ui::CONTROL_PT)
                            .color(theme::text::strong()),
                        );
                        ui::field_frame()
                            .inner_margin(egui::Margin::symmetric(10, 10))
                            .show(ui, |ui| {
                                egui::ScrollArea::both()
                                    .id_salt("play-scripts-code")
                                    .max_height(220.0)
                                    .show(ui, |ui| {
                                        for (name, source) in &scripts {
                                            ui.label(ui::eyebrow(name));
                                            ui.label(
                                                egui::RichText::new(mastik_vm::as_read(source))
                                                    .monospace()
                                                    .size(ui::SMALL_PT)
                                                    .color(theme::text::muted()),
                                            );
                                        }
                                    });
                            });
                    });
                let foot = crate::ui::card_foot(
                    ui,
                    W,
                    "",
                    &[
                        ("Cancel", ui::FieldButton::Off),
                        ("Play", ui::FieldButton::Primary),
                    ],
                    None,
                );
                match foot {
                    Some(0) => answer = Some(false),
                    Some(_) => answer = Some(true),
                    None => {}
                }
            },
        );
        if outside || crate::ui::modal_escaped(ctx) {
            answer = answer.or(Some(false));
        }
        let Some(play) = answer else {
            return;
        };
        self.modals.play_disclosure = None;
        if !play {
            return;
        }
        let owner = self.session.doc.meta().id.clone();
        for id in scripts_played(&self.session.doc) {
            if let (Some(s), Some(key)) = (
                self.session.doc.script(id),
                crate::prefs::disclosure_key(owner.as_deref(), id),
            ) {
                self.prefs.mark_disclosed(&key, &s.source);
            }
        }
        self.prefs.save();
        self.play_from(ctx, start, place, from_present);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::{Affine, RoundedRectRadii};
    use mastik_core::prototype::{Flow, Reaction, Transition, Trigger};
    use mastik_core::{IdSource, Keyed, NodeKind, Operation, Transaction};

    /// Core's list of the keys a *Key* trigger may name is exactly the names
    /// the player sends, egui's, so the door refuses only keys that never fire.
    /// flip: a name dropped from `PLAYER_KEYS` → fails at "a key egui sends".
    #[test]
    fn the_key_triggers_list_is_the_keys_the_player_sends() {
        for key in egui::Key::ALL {
            assert!(
                mastik_core::prototype::is_player_key(key.name()),
                "a key egui sends: {}",
                key.name()
            );
        }
        assert_eq!(
            mastik_core::prototype::PLAYER_KEYS.len(),
            egui::Key::ALL.len(),
            "and no name egui does not send"
        );
    }

    /// One frame of the whole app, with `events` delivered to it.
    fn whole_frame(ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>) {
        let _ = frame_out(ctx, app, events);
    }

    /// `whole_frame`, answering egui's output. A key's modifiers are held for
    /// the frame, as the keymap reads them.
    fn frame_out(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let modifiers = events
            .iter()
            .find_map(|e| match e {
                egui::Event::Key { modifiers, .. } => Some(*modifiers),
                _ => None,
            })
            .unwrap_or_default();
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(1320.0, 820.0),
                )),
                events,
                ..Default::default()
            },
            modifiers,
        );
        ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    /// Where the drawn text reading `text` sits in `out`, its centre.
    fn text_at(out: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == text => {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
    }

    /// A press and release at `at`, the pointer brought there first.
    fn click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        whole_frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        whole_frame(ctx, app, vec![button(true)]);
        whole_frame(ctx, app, vec![button(false)]);
    }

    /// Over the canvas the bar paints no ground of its own, which as a square
    /// would cover the card's rounded bottom corners.
    ///
    /// flip: the bar painting its ground whatever `floating` says → fails at
    /// "none over the canvas".
    #[test]
    fn the_bar_paints_its_own_ground_only_when_floating() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        let bar_grounds = |ctx: &egui::Context, app: &mut MastikApp| {
            let mut p = app.playing.take().expect("playing");
            let body = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 600.0));
            let out = ctx.run_ui(Default::default(), |ui| {
                app.player_body(ui, &mut p, body);
            });
            app.playing = Some(p);
            let bar_h = ui::CONTROL_H + 8.0;
            out.shapes
                .iter()
                .filter(|c| match &c.shape {
                    egui::Shape::Rect(r) => {
                        r.fill == color::card()
                            && r.corner_radius == egui::CornerRadius::ZERO
                            && (r.rect.height() - bar_h).abs() < 0.5
                    }
                    _ => false,
                })
                .count()
        };
        app.play(&ctx, Place::Over, false);
        for _ in 0..3 {
            whole_frame(&ctx, &mut app, Vec::new());
        }
        assert!(app.playing.is_some(), "fixture: playing over the canvas");
        assert_eq!(bar_grounds(&ctx, &mut app), 0, "none over the canvas");
    }

    /// An *Actual size* screen taller than the room scrolls the stage with the
    /// wheel the prototype leaves unused, up to its foot and no further.
    /// flip: `player_body` dropping `wheel_left` → fails at "scrolled".
    #[test]
    fn a_screen_taller_than_the_room_scrolls_the_stage() {
        use mastik_core::prototype::{PagePlay, Scaling};
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        let page = app.session.page;
        assert!(app.session.commit(Transaction(vec![Operation::SetPagePlay {
            id: page,
            play: PagePlay {
                scaling: Scaling::ActualSize,
                ..Default::default()
            },
        }])));
        app.play(&ctx, Place::Detached, false);
        let mut p = app.playing.take().expect("playing");
        // The bar takes 36 of the 60, so the 80-tall screen overflows by 56.
        let body = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(400.0, 60.0));
        let over = egui::pos2(200.0, 10.0);
        let run = |app: &mut MastikApp, p: &mut Playing, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(body),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                app.player_body(ui, p, body);
            });
        };
        for _ in 0..3 {
            run(&mut app, &mut p, vec![egui::Event::PointerMoved(over)]);
        }
        assert_eq!(p.stage_y, 0.0, "fixture: at rest at the top");
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -400.0),
            modifiers: egui::Modifiers::NONE,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
        };
        run(&mut app, &mut p, vec![wheel]);
        for _ in 0..40 {
            run(&mut app, &mut p, Vec::new());
        }
        assert!(p.stage_y > 0.0, "scrolled");
        assert_eq!(p.stage_y, 56.0, "to the screen's foot and no further");
        app.playing = Some(p);
    }

    /// A page with frames A (holding a rectangle) and B to its right; A's key
    /// `N` navigates to B. With `flow`, the page has a flow starting at B. The
    /// app, then A, B and the rectangle.
    fn fixture(ctx: &egui::Context, flow: bool) -> (MastikApp, [NodeId; 3]) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x9E);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let [a, b, rect] = [(); 3].map(|_| ids.mint());
        let frame = |id, x: f64, name: &str| Operation::CreateNode {
            id,
            parent: page,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(100.0, 80.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, 0.0))),
            name: Some(name.into()),
        };
        let navigate = Action::Navigate {
            to: b,
            transition: Transition::default(),
            keep_scroll: false,
        };
        let mut ops = vec![
            frame(a, 0.0, "A"),
            frame(b, 300.0, "B"),
            Operation::CreateNode {
                id: rect,
                parent: a,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((5.0, 5.0))),
                name: Some("Dot".into()),
            },
            Operation::SetReactions {
                id: a,
                reactions: vec![Keyed::new(
                    ids.mint_item(),
                    Reaction {
                        trigger: Trigger::Key {
                            key: "N".into(),
                            shift: false,
                        },
                        actions: vec![Keyed::new(ids.mint_item(), navigate)],
                    },
                )],
            },
        ];
        if flow {
            ops.push(Operation::SetFlows {
                id: page,
                flows: vec![Keyed::new(
                    ids.mint_item(),
                    Flow {
                        name: "Checkout".into(),
                        start: b,
                        modes: Vec::new(),
                        values: Vec::new(),
                    },
                )],
            });
        }
        doc.apply(&Transaction(ops)).expect("the fixture applies");
        app.session.adopt_document(doc, None);
        (app, [a, b, rect])
    }

    /// A document read in again under a running player whose *Run script*
    /// names a script this machine has not shown stops play and shows the
    /// script first, as Play does.
    ///
    /// flip: `follow_document`'s reload arm building the player without asking
    /// `unseen_scripts` → fails at "the scripts are shown first".
    #[test]
    fn a_document_read_in_under_play_shows_its_scripts_first() {
        use mastik_core::script::Script;
        let ctx = crate::theme::test_context();
        let (mut app, [_, _, rect]) = fixture(&ctx, false);
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(app.playing.is_some(), "fixture: playing");
        let mut doc = app.session.doc.clone();
        let script = app.session.ids.mint_script();
        doc.apply(&Transaction(vec![
            Operation::AddScript {
                script: Script {
                    id: script,
                    name: "S".into(),
                    source: "print(1)".into(),
                },
                index: 0,
            },
            Operation::SetReactions {
                id: rect,
                reactions: vec![Keyed::new(
                    app.session.ids.mint_item(),
                    Reaction {
                        trigger: Trigger::Click,
                        actions: vec![Keyed::new(
                            app.session.ids.mint_item(),
                            Action::RunScript { script },
                        )],
                    },
                )],
            },
        ]))
        .expect("a script and its reaction");
        app.session.adopt_document(doc, None);
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            app.modals.play_disclosure.is_some(),
            "the scripts are shown first"
        );
        assert!(app.playing.is_none(), "play waits for them");
    }

    /// Play starts on the selected frame, else the page's first flow, else the
    /// page's first frame, and only then on another page's flow.
    /// flip: `start_for` trying the selection after the page's flow → fails at
    /// "the selection wins"; trying other pages' flows before the page's frames →
    /// fails at "the page's own frame".
    #[test]
    fn play_starts_on_the_selection_then_the_page_then_elsewhere() {
        let ctx = crate::theme::test_context();
        let (app, [a, ..]) = fixture(&ctx, true);
        let page = app.session.page;
        let doc = &app.session.doc;
        assert_eq!(
            start_for(doc, page, Some(a)),
            Some(Start::Frame(a)),
            "the selection wins"
        );
        assert!(
            matches!(start_for(doc, page, None), Some(Start::Flow(r)) if r.page == page),
            "the page's flow"
        );
        // The flow's page is a second one; the first keeps its frames, and a
        // third has none.
        let (mut app, [a, ..]) = fixture(&ctx, false);
        let first = app.session.page;
        let [second, third, c] = [(); 3].map(|_| app.session.ids.mint());
        let flow = app.session.ids.mint_item();
        let page = |id, index, name: &str| Operation::AddPage {
            id,
            index,
            name: name.into(),
            ground: None,
            draft: false,
            modes: Vec::new(),
            flows: Vec::new(),
            play: Default::default(),
        };
        assert!(app.session.commit(Transaction(vec![
            page(second, 1, "Checkout"),
            page(third, 2, "Empty"),
            Operation::CreateNode {
                id: c,
                parent: second,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 80.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("C".into()),
            },
            Operation::SetFlows {
                id: second,
                flows: vec![Keyed::new(
                    flow,
                    Flow {
                        name: "Pay".into(),
                        start: c,
                        modes: Vec::new(),
                        values: Vec::new(),
                    },
                )],
            },
        ])));
        let doc = &app.session.doc;
        assert!(
            doc.page(second).is_some_and(|p| p.flows.len() == 1),
            "the fixture's flow"
        );
        assert_eq!(
            start_for(doc, first, None),
            Some(Start::Frame(a)),
            "the page's own frame"
        );
        assert_eq!(
            start_for(doc, third, None),
            Some(Start::Flow(FlowRef { page: second, flow })),
            "another page's flow"
        );
    }

    /// The bar's flow menu lists the page's flows with their starting frames and
    /// offers the selected frame; *From the selected frame* restarts there, and the state
    /// card's Back count follows the navigation.
    /// flip: `flow_menu_for` not reading the selection → fails at "the selected frame";
    /// `back_steps` counting only overlays → fails at "one step back".
    #[test]
    fn the_flow_menu_restarts_on_a_frame_and_back_counts() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, b, _]) = fixture(&ctx, true);
        app.play(&ctx, Place::Over, false);
        app.session.selection.set_one(a);
        let menu = {
            let p = app.playing.as_ref().expect("playing");
            app.flow_menu_for(p)
        };
        assert_eq!(menu.flows.len(), 1);
        assert_eq!(
            (menu.flows[0].1.as_str(), menu.flows[0].2.as_str()),
            ("Checkout", "B")
        );
        assert_eq!(
            menu.current,
            Some(menu.flows[0].0),
            "the flow playing is ticked"
        );
        assert_eq!(
            menu.frame.as_ref().map(|f| f.0),
            Some(a),
            "the selected frame"
        );
        app.player_act(&ctx, BarAct::Frame(a));
        let p = app.playing.as_mut().expect("still playing");
        assert_eq!(p.player.screen(), a, "restarted on the frame");
        assert_eq!(back_steps(&p.player), 0);
        p.player.input(Input::Key {
            key: "N".into(),
            shift: false,
        });
        assert_eq!(p.player.screen(), b, "navigated");
        assert_eq!(back_steps(&p.player), 1, "one step back");
    }

    /// While another tab is in front, the bar acts on the played document: a
    /// flow pick replays from its parked copy, *From the selected frame* is off,
    /// a frame of the front document cannot replace it, and stopping turns off
    /// the played document's journal, not the front one's.
    ///
    /// flip: `replay_from` building from `self.session` → fails at "the copy
    /// is still the played document"; `stop_playing` turning off `self.session`'s journal
    /// → fails at "the played document's journal is off".
    #[test]
    fn the_bar_acts_on_the_played_tab_from_behind_another() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, b, rect]) = fixture(&ctx, true);
        let played = app.tabs.active.expect("fixture: a tab in front");
        // On frame A, so the flow, which starts on B, is seen to replay.
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let (front, other_frame) = open_another_document(&ctx, &mut app);
        assert_ne!(front, played, "fixture: another tab in front");
        let p = app.playing.as_ref().expect("fixture: still playing");
        assert_eq!(p.player.screen(), a, "fixture: playing from A");

        let menu = {
            let p = app.playing.as_ref().expect("playing");
            app.flow_menu_for(p)
        };
        assert!(menu.frame.is_none(), "no frame of another document");
        let flow = menu.flows[0].0;
        app.player_act(&ctx, BarAct::Frame(other_frame));
        app.player_act(&ctx, BarAct::Flow(flow));
        let p = app.playing.as_ref().expect("still playing");
        assert!(
            p.player.document().get(rect).is_some(),
            "the copy is still the played document"
        );
        assert_eq!(p.player.screen(), b, "the played flow replays");

        app.player_act(&ctx, BarAct::Close);
        assert!(app.playing.is_none(), "fixture: stopped");
        app.activate_tab(played);
        assert!(
            !app.session.history.keeps_journal(),
            "the played document's journal is off"
        );
    }

    /// Opens a second document, one frame on its page, in a tab of its own in
    /// front; answers that tab and the frame.
    fn open_another_document(ctx: &egui::Context, app: &mut MastikApp) -> (TabId, NodeId) {
        let mut ids = IdSource::new(0x5A);
        let other_page = ids.mint();
        let other_frame = ids.mint();
        let mut other = Document::new(other_page);
        other
            .apply(&Transaction(vec![Operation::CreateNode {
                id: other_frame,
                parent: other_page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(50.0, 50.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Other".into()),
            }]))
            .expect("the other document applies");
        let front = app.tab_for_adopting(None);
        app.session.adopt_document(other, None);
        app.session.selection.set_one(other_frame);
        whole_frame(ctx, app, Vec::new());
        (front, other_frame)
    }

    /// *Fullscreen* from behind another tab brings the played document forward,
    /// so the undo, redo and save fullscreen passes act on what it shows.
    /// flip: `player_act`'s Fullscreen arm without `bring_played_forward` →
    /// fails at "the played tab is in front".
    #[test]
    fn fullscreen_brings_the_played_tab_forward() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, true);
        let played = app.tabs.active.expect("fixture: a tab in front");
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let (front, _) = open_another_document(&ctx, &mut app);
        assert_ne!(app.tabs.active, Some(played), "fixture: {front:?} in front");
        app.player_act(&ctx, BarAct::Fullscreen);
        assert_eq!(app.tabs.active, Some(played), "the played tab is in front");
        assert_eq!(
            app.playing.as_ref().map(|p| p.place),
            Some(Place::Fullscreen),
            "fullscreen"
        );
    }

    /// Fullscreen play passes no key to a document brought in front behind it,
    /// as a file opened from outside the app is.
    /// flip: `player_fullscreen_ui` passing keys without `plays_front` → fails
    /// at "the hidden document keeps its step".
    #[test]
    fn fullscreen_passes_no_key_to_a_document_behind_it() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, true);
        let played = app.tabs.active.expect("fixture: a tab in front");
        app.play(&ctx, Place::Fullscreen, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let (_, other) = open_another_document(&ctx, &mut app);
        assert_ne!(
            app.tabs.active,
            Some(played),
            "fixture: another tab in front"
        );
        let p = app.playing.as_ref().expect("fixture: still playing");
        assert_eq!(p.place, Place::Fullscreen, "fixture: still fullscreen");
        let moved = Transaction(vec![Operation::SetTransform {
            id: other,
            transform: Affine::translate((5.0, 5.0)),
        }]);
        assert!(
            app.session.commit(moved),
            "fixture: a step on the front tab"
        );
        let depth = app.session.history.undo_depth();
        let undo = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        whole_frame(&ctx, &mut app, vec![undo]);
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "the hidden document keeps its step"
        );
    }

    /// A tall screen at *Fill width* asks for no texture side past the device's
    /// limit, and keeps its shape; one that fits is drawn at full size.
    /// flip: `screen_pixels` without its `shrink` → fails at "its shape" (the
    /// per-side clamp alone squashes the screen).
    #[test]
    fn a_tall_screen_draws_within_the_texture_limit() {
        // 390 × 5000 at *Fill width* in a 1440 pt room, at 200 %.
        let size = egui::vec2(1440.0, 5000.0 * 1440.0 / 390.0);
        let (w, h) = screen_pixels(size, 2.0, 8192);
        assert!(w <= 8192 && h <= 8192, "within the limit: {w}×{h}");
        let (ratio, drawn) = (size.y / size.x, h as f32 / w as f32);
        assert!(
            (ratio - drawn).abs() < 0.01,
            "its shape: {ratio} vs {drawn}"
        );
        assert_eq!(
            screen_pixels(egui::vec2(390.0, 844.0), 2.0, 8192),
            (780, 1688)
        );
    }

    /// A tall screen scrolled in the stage draws only the room it shows, at
    /// full density, and its view is that room in screen units.
    /// flip: `shown_window` answering the whole `rect` → fails at "the room".
    #[test]
    fn a_tall_screen_draws_only_the_room_it_shows() {
        // 390 × 5000 at *Fill width* in a 1440 × 900 room at 200 %, scrolled
        // 1000 pt down; the room starts at 40 pt.
        let scale = 1440.0 / 390.0;
        let room = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(1440.0, 900.0));
        let rect = egui::Rect::from_min_size(
            egui::pos2(0.0, 40.0 - 1000.0),
            egui::vec2(1440.0, 5000.0 * scale),
        );
        let (at, view) = shown_window(rect, room, scale, 2.0).expect("it shows");
        assert_eq!(at, room, "the room");
        assert_eq!(
            screen_pixels(at.size(), 2.0, 8192),
            (2880, 1800),
            "full density"
        );
        let units = 1000.0 / f64::from(scale);
        assert!((view.y0 - units).abs() < 1e-3, "its top: {view:?}");
        assert!(
            (view.height() - 900.0 / f64::from(scale)).abs() < 1e-3,
            "{view:?}"
        );
        assert!((view.width() - 390.0).abs() < 1e-3, "{view:?}");

        // Half a device pixel off the grid grows out to whole pixels.
        let off = room.translate(egui::vec2(0.25, 0.25));
        let (at, _) = shown_window(rect.translate(egui::vec2(0.25, 0.25)), off, scale, 2.0)
            .expect("it shows");
        assert_eq!(at.min, egui::pos2(0.0, 40.0), "{at:?}");
        assert_eq!(at.max, egui::pos2(1440.5, 940.5), "{at:?}");

        // Scrolled out of the room entirely, nothing is drawn.
        let gone = rect.translate(egui::vec2(0.0, -20_000.0));
        assert!(
            shown_window(gone, room, scale, 2.0).is_none(),
            "out of view"
        );
    }

    /// A take recorded with private mode off is masked once it is turned on, and
    /// one recorded while private shows its name once it is off.
    /// flip: `TakeRec` keeping the name masked at record time → fails at
    /// "masked afterwards".
    #[test]
    fn a_takes_name_is_masked_as_it_is_drawn() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, true);
        app.play(&ctx, Place::Over, false);
        let record = |app: &mut MastikApp| {
            app.player_act(&ctx, BarAct::Record);
            app.player_act(&ctx, BarAct::Record);
        };
        record(&mut app);
        crate::private::set(true);
        record(&mut app);
        let names = |app: &MastikApp| {
            let p = app.playing.as_ref().expect("playing");
            p.takes
                .iter()
                .map(|t| t.name().into_owned())
                .collect::<Vec<_>>()
        };
        let private = names(&app);
        crate::private::set(false);
        let open = names(&app);
        assert_eq!(private, vec!["Flow 1", "Flow 1"], "masked afterwards");
        assert_eq!(open, vec!["Checkout", "Checkout"], "shown afterwards");
    }

    /// A take's row writes its time of day zero-padded, as the version history
    /// does.
    /// flip: `take_words` writing the hour unpadded → fails at "09:05".
    #[test]
    fn a_takes_time_of_day_is_zero_padded() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, true);
        app.play(&ctx, Place::Over, false);
        app.player_act(&ctx, BarAct::Record);
        app.player_act(&ctx, BarAct::Record);
        let mut take = app.playing.as_ref().expect("playing").takes[0].clone();
        // 09:05 local on 14 Nov 2023, a day far from any clock change.
        let utc = 1_699_920_000 + 9 * 3600 + 5 * 60;
        take.at = (utc - crate::library::clock::local_offset(utc as u64)) as u64;
        let (when, _) = crate::prototype_export::take_words(&take);
        // The name is left out: another test turns private mode on meanwhile.
        assert!(when.ends_with(", 09:05"), "{when}");
    }

    /// An edit committed in the editor reaches the played copy on the next pass;
    /// so does its undo.
    /// flip: `follow_document` not applying the journal → fails at "the move reached the copy".
    #[test]
    fn the_player_follows_commits_and_undo() {
        let ctx = crate::theme::test_context();
        let (mut app, [_, _, rect]) = fixture(&ctx, false);
        app.play(&ctx, Place::Over, false);
        assert!(app.playing.is_some(), "playing");
        let moved = Affine::translate((40.0, 30.0));
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetTransform {
                    id: rect,
                    transform: moved,
                }]))
        );
        whole_frame(&ctx, &mut app, Vec::new());
        let at = |app: &MastikApp| {
            let p = app.playing.as_ref().expect("still playing");
            p.player.document().get(rect).map(|n| n.transform())
        };
        assert_eq!(at(&app), Some(moved), "the move reached the copy");
        app.undo();
        whole_frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            at(&app),
            Some(Affine::translate((5.0, 5.0))),
            "the undo reached the copy"
        );
    }

    /// A page whose phone is turned plays the screen laid out on its side; the
    /// bar's turn puts it back for the run without touching the document.
    /// flip: `player_body` not passing the turn to `play_size` → fails at "laid
    /// out on its side".
    #[test]
    fn a_turned_device_lays_the_screen_out_on_its_side() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        let page = app.session.page;
        let play = mastik_core::prototype::PagePlay {
            device: Some("iPhone 16".into()),
            landscape: true,
            ..Default::default()
        };
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetPagePlay { id: page, play }]))
        );
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let size = |app: &MastikApp| app.playing.as_ref().expect("playing").player.play_size();
        assert_eq!(
            size(&app),
            Some(Size::new(852.0, 393.0)),
            "laid out on its side"
        );
        app.player_act(&ctx, BarAct::Turn);
        whole_frame(&ctx, &mut app, Vec::new());
        assert_eq!(
            size(&app),
            Some(Size::new(393.0, 852.0)),
            "turned back, the phone upright"
        );
        let saved = app.session.doc.page(page).map(|p| p.play.landscape);
        assert_eq!(saved, Some(true), "the document keeps its own");
    }

    /// The bar's size readout shows the new play size after a turn, not as play
    /// starts, and is gone once it has faded.
    /// flip: `player_body` stamping `resized_at` on play's first size too →
    /// fails at "nothing as play starts".
    #[test]
    fn the_size_readout_follows_a_change_and_fades() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        let page = app.session.page;
        let play = mastik_core::prototype::PagePlay {
            device: Some("iPhone 16".into()),
            scaling: Scaling::Responsive,
            ..Default::default()
        };
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetPagePlay { id: page, play }]))
        );
        app.play(&ctx, Place::Fullscreen, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let p = app.playing.as_ref().expect("playing");
        assert_eq!(p.place, Place::Fullscreen, "fixture: fullscreen");
        assert_eq!(
            p.player.play_size(),
            Some(Size::new(393.0, 852.0)),
            "fixture: the device's size"
        );
        assert!(p.resized_at.is_none(), "nothing as play starts");
        app.player_act(&ctx, BarAct::Turn);
        whole_frame(&ctx, &mut app, Vec::new());
        let p = app.playing.as_ref().expect("playing");
        let at = p.resized_at.expect("the turn is stamped");
        assert_eq!(
            p.readout(&ctx, at).map(|(t, _)| t),
            Some("852 × 393".to_string()),
            "the turned size"
        );
        assert!(
            p.readout(&ctx, at + READOUT_HOLD + READOUT_FADE).is_none(),
            "gone once faded"
        );
    }

    /// While the player holds the keyboard a plain key is the prototype's: `N`
    /// fires the key reaction.
    /// flip: `player_holds_keys` answering false → fails at "the key reaction fired".
    #[test]
    fn a_plain_key_goes_to_the_focused_player() {
        let ctx = crate::theme::test_context();
        let (mut app, [_, b, _]) = fixture(&ctx, false);
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let key = |pressed| egui::Event::Key {
            key: egui::Key::N,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        whole_frame(&ctx, &mut app, vec![key(true), key(false)]);
        let p = app.playing.as_ref().expect("still playing");
        assert_eq!(p.player.screen(), b, "the key reaction fired");
    }

    /// A key typed into the state card's text field is the field's, set on
    /// leaving it, and fires no key reaction though the player holds the keys.
    ///
    /// flip: `Playing::take_keys` not leaving the keys to a focused text field
    /// → fails at "typed into the field".
    #[test]
    fn the_state_cards_field_takes_typed_keys() {
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        let (mut app, [a, ..]) = fixture(&ctx, false);
        let (mode, var) = (app.session.ids.mint_mode(), app.session.ids.mint_var());
        assert!(app.session.commit(Transaction(vec![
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
                    name: "Word".into(),
                    kind: VarKind::String,
                    cells: [(mode, Cell::String("qq".into()))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Over, false);
        app.player_act(&ctx, BarAct::Card);
        for _ in 0..3 {
            whole_frame(&ctx, &mut app, Vec::new());
        }
        let out = frame_out(&ctx, &mut app, Vec::new());
        let field = text_at(&out, "qq").expect("fixture: the card shows the field");
        click(&ctx, &mut app, field);
        assert!(ctx.text_edit_focused(), "fixture: the field holds focus");
        let n = egui::Event::Key {
            key: egui::Key::N,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        whole_frame(&ctx, &mut app, vec![n, egui::Event::Text("N".into())]);
        let card = ctx
            .memory(|m| m.area_rect(egui::Id::unique(CARD_ID)))
            .expect("fixture: the card's place");
        click(
            &ctx,
            &mut app,
            egui::pos2(card.left() - 40.0, card.center().y),
        );
        let p = app.playing.as_ref().expect("still playing");
        let word = p.player.values().into_iter().find(|r| r.var == var);
        let typed = match word.map(|r| r.value) {
            Some(Value::String(s)) => s,
            other => panic!("the variable's row: {other:?}"),
        };
        assert!(
            typed.len() == 3 && typed.contains('N'),
            "typed into the field: {typed:?}"
        );
        assert_eq!(p.player.screen(), a, "no key reaction fired");
    }

    /// An Escape the prototype does not use closes the sharing card and keeps
    /// sharing; the next gives the keyboard back.
    /// flip: `Playing::take_keys` not closing the card first → fails at "the
    /// card closed".
    #[test]
    fn escape_closes_the_sharing_card_and_keeps_sharing() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let p = app.playing.as_mut().expect("playing");
        let opening = p.opening();
        p.sharing = Some(crate::modes::phone::Sharing::start_with(
            &ctx,
            &app.session.doc,
            opening,
            (b"\0asm".to_vec(), "let wasm_bindgen;".into()),
            Some(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
        ));
        assert!(
            p.sharing.as_ref().is_some_and(|s| s.is_sharing() && s.open),
            "fixture: sharing, the card open"
        );
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        whole_frame(&ctx, &mut app, vec![escape(true), escape(false)]);
        let p = app.playing.as_ref().expect("still playing");
        let s = p.sharing.as_ref().expect("still sharing");
        assert!(!s.open, "the card closed");
        assert!(s.is_sharing() && p.focused, "sharing, the keys kept");
        whole_frame(&ctx, &mut app, vec![escape(true), escape(false)]);
        assert!(
            !app.playing.as_ref().expect("still playing").focused,
            "the next Escape gives the keys back"
        );
    }

    /// Holding the keys, the player takes Escape over a popover left open beside
    /// it: it gives the keys back, and the popover is not given the press.
    /// flip: `player_ui` not calling `ui::keep_modal_escape` → fails at "the
    /// popover keeps its press".
    #[test]
    fn escape_in_the_player_leaves_a_popover_open() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, false);
        app.play(&ctx, Place::Over, false);
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            app.player_holds_keys(),
            "fixture: the player holds the keys"
        );
        // A popover drawn last frame asks for the press.
        crate::ui::keep_popover_escape(&ctx);
        let escape = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        whole_frame(&ctx, &mut app, vec![escape(true), escape(false)]);
        assert!(
            !app.playing.as_ref().expect("still playing").focused,
            "Escape gives the keys back"
        );
        assert!(
            !crate::ui::popover_escaped(&ctx),
            "the popover keeps its press"
        );
    }

    /// Filling the window, the player passes `Ctrl+Z` to the document, and
    /// goes back over the canvas when its bar's Export raises the export card,
    /// keeping the take just recorded.
    ///
    /// flip: `frame_body` without its fullscreen modal guard → fails at "back
    /// over the canvas"; `player_fullscreen_ui` without `passing_keys` → fails
    /// at "Ctrl+Z undid it".
    #[test]
    fn fullscreen_play_passes_undo_and_leaves_for_a_modal() {
        let ctx = crate::theme::test_context();
        let (mut app, [_, _, rect]) = fixture(&ctx, true);
        app.play(&ctx, Place::Fullscreen, false);
        whole_frame(&ctx, &mut app, Vec::new());
        let depth = app.session.history.undo_depth();
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetTransform {
                    id: rect,
                    transform: Affine::translate((40.0, 30.0)),
                }]))
        );
        let undo = egui::Event::Key {
            key: egui::Key::Z,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::COMMAND,
        };
        whole_frame(&ctx, &mut app, vec![undo]);
        let p = app.playing.as_ref().expect("still playing");
        assert_eq!(p.place, Place::Fullscreen, "fixture: still fullscreen");
        assert_eq!(app.session.history.undo_depth(), depth, "Ctrl+Z undid it");

        app.player_act(&ctx, BarAct::Record);
        app.player_act(&ctx, BarAct::Record);
        app.player_act(&ctx, BarAct::Export);
        assert!(
            app.modals.proto_export.is_some(),
            "fixture: the card asked for"
        );
        whole_frame(&ctx, &mut app, Vec::new());
        let p = app.playing.as_ref().expect("still playing");
        assert_eq!(p.place, Place::Over, "back over the canvas");
        assert_eq!(p.takes.len(), 1, "the take kept");
        assert!(app.modals.proto_export.is_some(), "the card is up");
    }

    /// Filling the window, a click on the floating bar's *Hotspots* is the
    /// bar's alone: the screen under it, which navigates on a click, stays.
    ///
    /// flip: `player_body` driving the pointer over the whole screen → fails
    /// at "the screen under the bar stayed".
    #[test]
    fn a_click_on_the_floating_bar_taps_nothing_beneath() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, b, _]) = fixture(&ctx, false);
        let page = app.session.page;
        let play = mastik_core::prototype::PagePlay {
            scaling: Scaling::Responsive,
            ..Default::default()
        };
        let mut ids = IdSource::new(0x6B);
        let tap = Reaction {
            trigger: Trigger::Click,
            actions: vec![Keyed::new(
                ids.mint_item(),
                Action::Navigate {
                    to: b,
                    transition: Transition::default(),
                    keep_scroll: false,
                },
            )],
        };
        assert!(app.session.commit(Transaction(vec![
            Operation::SetPagePlay { id: page, play },
            Operation::SetReactions {
                id: a,
                reactions: vec![Keyed::new(ids.mint_item(), tap)],
            },
        ])));
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Fullscreen, false);
        for _ in 0..3 {
            whole_frame(&ctx, &mut app, Vec::new());
        }
        // The bar wakes for a pointer near the bottom edge.
        whole_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(egui::pos2(660.0, 810.0))],
        );
        let out = frame_out(&ctx, &mut app, Vec::new());
        let hotspots = text_at(&out, icon::HAND_POINTING).expect("fixture: the bar shows");
        let p = app.playing.as_ref().expect("playing");
        assert!(
            p.player.play_size().is_some_and(|s| s.width > 1000.0),
            "fixture: the screen fills the window"
        );
        click(&ctx, &mut app, hotspots);
        let p = app.playing.as_ref().expect("still playing");
        assert!(p.hints, "the bar's button acted");
        assert_eq!(p.player.screen(), a, "the screen under the bar stayed");
        click(&ctx, &mut app, egui::pos2(660.0, 300.0));
        let p = app.playing.as_ref().expect("still playing");
        assert_eq!(
            p.player.screen(),
            b,
            "fixture: a click on the screen navigates"
        );
    }

    /// A screen waiting on an *After* timer asks for one pass when it falls
    /// due, not a pass every frame.
    ///
    /// flip: `Playing::tick` repainting while `is_moving` → fails at "a pass
    /// when the timer is due".
    #[test]
    fn a_waiting_timer_repaints_when_due() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, b, _]) = fixture(&ctx, false);
        let mut ids = IdSource::new(0x7C);
        let after = Reaction {
            trigger: Trigger::After { ms: 3000 },
            actions: vec![Keyed::new(
                ids.mint_item(),
                Action::Navigate {
                    to: b,
                    transition: Transition::default(),
                    keep_scroll: false,
                },
            )],
        };
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: a,
                    reactions: vec![Keyed::new(ids.mint_item(), after)],
                }]))
        );
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Over, false);
        let mut p = app.playing.take().expect("playing");
        assert!(p.player.next_due().is_some(), "fixture: the timer waits");
        let mut delay = std::time::Duration::ZERO;
        for t in 0..3 {
            let out = ctx.run_ui(Default::default(), |ui| p.tick(ui.ctx(), f64::from(t)));
            delay = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
        }
        // Two seconds of play gone by the third pass.
        let left = delay.as_secs_f64();
        assert!(
            (0.9..=1.0).contains(&left),
            "a pass when the timer is due: {left} s"
        );
    }

    /// The floating bar held by an open card asks for no pass of its own, and
    /// once let go asks for one when its fade begins, then a pass a frame while
    /// it fades.
    ///
    /// flip: `Playing::bar_shown` repainting whenever the bar shows → fails at
    /// "no pass while held".
    #[test]
    fn a_held_bar_asks_for_no_pass() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, _, _]) = fixture(&ctx, false);
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Over, false);
        let mut p = app.playing.take().expect("playing");
        let bar = egui::Rect::from_min_size(egui::pos2(0.0, 700.0), egui::vec2(400.0, 40.0));
        let pass = |p: &mut Playing, now: f64| {
            let out = ctx.run_ui(Default::default(), |ui| {
                p.bar_shown(ui, bar, now);
            });
            out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
        };
        p.card = true;
        // A fresh context asks for its first passes itself.
        for _ in 0..4 {
            let _ = ctx.run_ui(Default::default(), |_| {});
        }
        for t in 0..3 {
            assert_eq!(
                pass(&mut p, f64::from(t)),
                std::time::Duration::MAX,
                "no pass while held"
            );
        }
        p.card = false;
        let wait = pass(&mut p, 2.5).as_secs_f64();
        // Last held at 2, so the fade begins at 4.
        assert!(
            (1.4..=1.5).contains(&wait),
            "a pass as the fade begins: {wait} s"
        );
        assert_eq!(pass(&mut p, 4.1), std::time::Duration::ZERO, "fading");
    }

    /// The flow menu is wide enough for *From the selected frame* to stay whole
    /// beside a frame's name as its note, as `menu_row` divides the row.
    ///
    /// flip: `menu_noted_width` measuring labels only → fails at "the label
    /// whole".
    #[test]
    fn the_flow_menu_fits_its_notes() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let note = "Order confirmation";
        let rows = [("Checkout", "Cart"), (FROM_SELECTED, note)];
        let w = ui::menu_noted_width(&ctx, rows, false);
        let text = |s: &str, pt: f32| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.into(),
                    egui::FontId::proportional(pt),
                    egui::Color32::WHITE,
                )
                .size()
                .x
            })
        };
        // `menu_row`: the note up to half of what is past the label's inset, the
        // label in what is left.
        let inner = w - ui::MENU_ROW_INSET - 8.0;
        let note_w = text(note, ui::CAPTION_PT).min(inner / 2.0) + 2.0;
        assert!(
            text(FROM_SELECTED, ui::SMALL_PT) <= inner - note_w + 0.5,
            "the label whole"
        );
    }

    /// A document read in again restarts play and drops the stored picture, so
    /// the next pass draws the new document though the scene reads the same.
    ///
    /// flip: `follow_document`'s reload not clearing `drawn` → fails at "the
    /// picture dropped".
    #[test]
    fn a_reloaded_document_is_drawn_again() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, _, _]) = fixture(&ctx, false);
        app.session.selection.set_one(a);
        app.play(&ctx, Place::Over, false);
        let scene = app.playing.as_ref().expect("playing").player.scene();
        app.playing.as_mut().expect("playing").drawn = Some((scene, (10, 10), Default::default()));
        app.session.history.keep_journal(false);
        app.follow_document(&ctx);
        let p = app.playing.as_ref().expect("still playing");
        assert!(
            app.session.history.keeps_journal(),
            "fixture: read in again"
        );
        assert!(p.drawn.is_none(), "the picture dropped");
    }

    /// The detached window keeps the size it opened at while the screen's size
    /// changes (a *Responsive* layout at the window's room, a frame of another
    /// size), so its viewport builder never resizes it; moving the player
    /// reads it again.
    ///
    /// flip: `Playing::window_size` reading the screen's size every call →
    /// fails at "the size it opened at".
    #[test]
    fn the_detached_window_keeps_the_size_it_opened_at() {
        let ctx = crate::theme::test_context();
        let (mut app, [a, ..]) = fixture(&ctx, false);
        app.session.selection.set_one(a);
        // No whole frame: headless, the window's viewport is embedded, and two
        // drag strips then share one id.
        app.play(&ctx, Place::Detached, false);
        let p = app.playing.as_mut().expect("playing");
        let opened = p.window_size();
        assert!(
            p.player.set_play_size(Some(Size::new(700.0, 500.0))),
            "fixture: the screen's size changed"
        );
        assert_eq!(p.window_size(), opened, "the size it opened at");
        app.place_player(&ctx, Place::Over);
        app.place_player(&ctx, Place::Detached);
        let p = app.playing.as_mut().expect("playing");
        assert_eq!(
            p.window_size(),
            egui::vec2(700.0, 548.0),
            "read again as it opens again"
        );
    }

    /// Present mode plays the prototype fullscreen when the document has a flow,
    /// and steps through frames as before when it has none.
    /// flip: `Action::Present` always presenting → fails at "a flow plays".
    #[test]
    fn present_mode_plays_a_document_with_flows() {
        let ctx = crate::theme::test_context();
        let (mut app, _) = fixture(&ctx, true);
        app.dispatch(&ctx, crate::input::Action::Present);
        assert_eq!(
            app.playing.as_ref().map(|p| p.place),
            Some(Place::Fullscreen),
            "a flow plays"
        );
        assert!(app.presenting.is_none());
        app.stop_playing(&ctx);
        let (mut app, _) = fixture(&ctx, false);
        app.dispatch(&ctx, crate::input::Action::Present);
        assert!(app.playing.is_none(), "no flow: no player");
        assert!(app.presenting.is_some(), "the frames are presented");
    }

    /// The scale fits, fills the width or keeps one to one, never past the room
    /// across; a point maps back into screen space.
    #[test]
    fn the_screen_scales_and_maps_back() {
        let s = Size::new(400.0, 800.0);
        let room = egui::vec2(200.0, 200.0);
        assert_eq!(fit_scale(s, room, Scaling::Fit), 0.25);
        assert_eq!(fit_scale(s, room, Scaling::FillWidth), 0.5);
        assert_eq!(fit_scale(s, room, Scaling::ActualSize), 0.5);
        let rect = egui::Rect::from_min_size(egui::pos2(10.0, 20.0), egui::vec2(100.0, 200.0));
        assert_eq!(
            to_screen(egui::pos2(60.0, 70.0), rect, 0.5),
            Point::new(100.0, 100.0)
        );
    }
}
