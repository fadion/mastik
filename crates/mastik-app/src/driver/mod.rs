//! The whole app driven as a person drives it, with no window: real pointer and
//! key events through `eframe::App`, controls found by what they show.
//!
//! One driver, several callers: `journeys` (a person's steps across features),
//! `sweep` (every menu and dialog opens and goes away), `monkey` (random input
//! that must leave the document sound) and `agent` (commands from a file, for a
//! coding agent to look at the app it is changing).
//!
//! Plain backticks in this module's prose: `cargo doc` cannot see a `cfg(test)`
//! module.

mod agent;
mod controls;
mod journeys;
mod monkey;
#[cfg(windows)]
pub(crate) mod picture;
mod sweep;

use crate::app::{MastikApp, TEST_CLIPBOARD};
use crate::session::Clash;
use crate::tabs::{Body, TabId};
use controls::{Control, Seen};
use eframe::egui;
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2, pos2, vec2};
use mastik_core::kurbo::Point;
use mastik_core::{Document, NodeId};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A laptop's window: small enough that panels scroll, as they do for a person.
const SCREEN: Vec2 = vec2(1440.0, 900.0);

/// Between two frames, on the app's clock.
const FRAME: f64 = 1.0 / 30.0;

/// Past egui's double-click delay, so two clicks are two clicks.
const APART: f64 = 0.6;

/// The most frames `Driver::settle` draws: something that animates for ever (a
/// caret, a spinner) must not hold it.
const SETTLE_FRAMES: usize = 12;

/// How long `Driver::wait_for` gives work off the frame.
const PATIENCE: Duration = Duration::from_secs(30);

pub(crate) struct Driver {
    pub(crate) ctx: egui::Context,
    pub(crate) app: MastikApp,
    /// The library's folder. After `app`: fields drop in this order, and the app's
    /// writer finishes what it was handed as it goes, making the folder again if
    /// it had gone first.
    pub(crate) root: Folder,
    screen: Vec2,
    time: f64,
    pointer: Pos2,
    /// Held through every frame until changed.
    modifiers: Modifiers,
    /// The last frame's output.
    out: egui::FullOutput,
    /// Each followed tab's document as it stood after each step of its history, by
    /// the step's serial, and with nothing done to it by `None`.
    stood: HashMap<TabId, HashMap<Option<u64>, Document>>,
    /// The app let the window go: a close it was asked for, by its ✕ or by itself,
    /// and did not refuse.
    pub(crate) closed: bool,
    #[cfg(windows)]
    pictures: Option<picture::Pictures>,
}

/// A folder removed when it is dropped.
pub(crate) struct Folder(PathBuf);

impl std::ops::Deref for Folder {
    type Target = Path;
    fn deref(&self) -> &Path {
        &self.0
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Driver {
    /// The app over an empty library of its own, its starter document in front.
    /// `tag` names the library's folder; two drivers may share one.
    pub(crate) fn new(tag: &str) -> Self {
        let ctx = crate::theme::test_context();
        let app = MastikApp::headless(&ctx);
        Self::over(tag, ctx, app)
    }

    /// `new` on the machine's GPU: the canvas draws its artwork and `picture`
    /// answers.
    #[cfg(windows)]
    pub(crate) fn with_pictures(tag: &str) -> Self {
        let ctx = egui::Context::default();
        let (pictures, canvas) = picture::Pictures::with_canvas(&ctx);
        let app = MastikApp::headless_on(&ctx, canvas);
        let mut d = Self::over(tag, ctx, app);
        d.pictures = Some(pictures);
        d
    }

    fn over(tag: &str, ctx: egui::Context, mut app: MastikApp) -> Self {
        use std::sync::atomic::{AtomicU32, Ordering};
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("mastik-driver-{tag}-{}-{n}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("a folder for the library");
        Self::settle_in(&ctx, &mut app, &root);
        // The last test on this thread may have copied.
        TEST_CLIPBOARD.take();
        let mut d = Self {
            ctx,
            app,
            root: Folder(root),
            screen: SCREEN,
            time: 0.0,
            pointer: pos2(-1.0, -1.0),
            modifiers: Modifiers::NONE,
            out: egui::FullOutput::default(),
            stood: HashMap::new(),
            closed: false,
            #[cfg(windows)]
            pictures: None,
        };
        d.settle();
        d.note_first();
        d
    }

    /// Give a new app the library at `root`.
    fn settle_in(ctx: &egui::Context, app: &mut MastikApp, root: &Path) {
        app.prefs.base_folder = Some(root.to_path_buf());
        // By the machine's clock, so a slow run would save where a fast one does not.
        app.prefs.autosave_secs = 0;
        app.library = crate::library::state::Library::open(root.to_path_buf());
        // The player's own window is a second one, as on a desktop: embedded, its
        // bar and the tab strip's would be one widget on two layers.
        ctx.set_embed_viewports(false);
        egui::Context::set_immediate_viewport_renderer(second_window);
    }

    /// End the app without its goodbyes and launch it again over the same library.
    pub(crate) fn crash(&mut self) {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        Self::settle_in(&ctx, &mut app, &self.root);
        // The old app goes first: its writer finishes what it was handed.
        self.app = app;
        self.app.library.refresh();
        self.app.open_at_launch(None);
        self.ctx = ctx;
        self.time = 0.0;
        self.closed = false;
        self.settle();
    }

    // --- frames -----------------------------------------------------------------

    /// Draw a frame, asking the window to close on it if `close`. A window that
    /// closed draws no more, and its app has said its goodbyes.
    fn frame_with(&mut self, dt: f64, events: Vec<Event>, close: bool) {
        if self.closed {
            return;
        }
        self.time += dt;
        let mut input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
            time: Some(self.time),
            focused: true,
            events,
            ..Default::default()
        };
        if close {
            let root = input.viewports.entry(egui::ViewportId::ROOT).or_default();
            root.events.push(egui::ViewportEvent::Close);
        }
        let mut input = crate::input::with_modifiers(input, self.modifiers);
        let (app, ctx) = (&mut self.app, self.ctx.clone());
        eframe::App::raw_input_hook(app, &ctx, &mut input);
        let mut frame = eframe::Frame::_new_kittest();
        self.out = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
        for command in &self.out.platform_output.commands {
            if let egui::OutputCommand::CopyText(text) = command {
                TEST_CLIPBOARD.set(text.clone());
            }
        }
        let said = |c: &egui::ViewportCommand| {
            let window = self.out.viewport_output.get(&egui::ViewportId::ROOT);
            window.is_some_and(|w| w.commands.contains(c))
        };
        if close && !said(&egui::ViewportCommand::CancelClose) {
            self.closed = true;
            eframe::App::on_exit(&mut self.app);
        } else if said(&egui::ViewportCommand::Close) {
            // eframe puts the app's own close to it as a request, on the next
            // frame, which it may refuse as it may the ✕.
            self.frame_with(FRAME, Vec::new(), true);
        }
    }

    pub(crate) fn frame(&mut self, events: Vec<Event>) {
        self.frame_with(FRAME, events, false);
    }

    /// Let `secs` pass on the app's clock.
    pub(crate) fn pass(&mut self, secs: f64) {
        self.frame_with(secs, Vec::new(), false);
    }

    /// Frames until the app asks for no more at once, so popups have their size
    /// and fades have ended.
    pub(crate) fn settle(&mut self) {
        for n in 0..SETTLE_FRAMES {
            self.pass(0.1);
            let mut viewports = self.out.viewport_output.values();
            let soon = viewports.any(|v| v.repaint_delay < Duration::from_millis(100));
            // Interaction state is the last frame's, whatever the app asks for.
            if n >= 3 && !soon {
                break;
            }
        }
    }

    /// Frames until `done`, for work another thread does.
    pub(crate) fn wait_for(&mut self, what: &str, done: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !done(self) {
            assert!(
                start.elapsed() < PATIENCE,
                "waited for {what}\n{}",
                self.describe()
            );
            std::thread::sleep(Duration::from_millis(5));
            self.frame(Vec::new());
        }
        self.settle();
    }

    // --- pointer ----------------------------------------------------------------

    fn button(&self, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton {
            pos: self.pointer,
            button,
            pressed,
            modifiers: self.modifiers,
        }
    }

    pub(crate) fn move_to(&mut self, at: Pos2) {
        self.pointer = at;
        self.frame(vec![Event::PointerMoved(at)]);
        self.frame(Vec::new());
    }

    fn press_with(&mut self, button: PointerButton) {
        for pressed in [true, false] {
            let event = self.button(button, pressed);
            self.frame(vec![event]);
        }
    }

    pub(crate) fn click_at(&mut self, at: Pos2) {
        self.pass(APART);
        self.move_to(at);
        self.press_with(PointerButton::Primary);
        self.settle();
    }

    pub(crate) fn right_click_at(&mut self, at: Pos2) {
        self.pass(APART);
        self.move_to(at);
        self.press_with(PointerButton::Secondary);
        self.settle();
    }

    pub(crate) fn double_click_at(&mut self, at: Pos2) {
        self.pass(APART);
        self.move_to(at);
        self.press_with(PointerButton::Primary);
        self.press_with(PointerButton::Primary);
        self.settle();
    }

    /// Press at `from`, move to `to` in steps, release.
    pub(crate) fn drag(&mut self, from: Pos2, to: Pos2) {
        self.pass(APART);
        self.move_to(from);
        let down = self.button(PointerButton::Primary, true);
        self.frame(vec![down]);
        for step in 1..=8 {
            self.pointer = from.lerp(to, step as f32 / 8.0);
            self.frame(vec![Event::PointerMoved(self.pointer)]);
        }
        let up = self.button(PointerButton::Primary, false);
        self.frame(vec![up]);
        self.settle();
    }

    /// Turn the wheel by `delta` points over `at`; negative `y` goes down a list.
    pub(crate) fn scroll(&mut self, at: Pos2, delta: Vec2) {
        self.move_to(at);
        self.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: self.modifiers,
        }]);
        self.settle();
    }

    // --- keys -------------------------------------------------------------------

    /// Hold `modifiers` through what `act` does.
    pub(crate) fn holding(&mut self, modifiers: Modifiers, act: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.modifiers, modifiers);
        self.frame(Vec::new());
        act(self);
        self.modifiers = before;
        self.frame(Vec::new());
    }

    /// Press and release a chord spelled as the shortcuts are: `Ctrl+Shift+Z`,
    /// `Escape`, `R`. `Ctrl` is the platform's command key.
    pub(crate) fn key(&mut self, chord: &str) {
        let (modifiers, key) = parse_chord(chord).unwrap_or_else(|e| panic!("{e}"));
        self.press_key(modifiers, key);
    }

    pub(crate) fn press_key(&mut self, modifiers: Modifiers, key: Key) {
        let event = |pressed| key_event(modifiers, key, pressed);
        let only_command = modifiers.command && !modifiers.alt && !modifiers.shift;
        // The clipboard's chords reach an app as these and never as a press; a
        // paste of nothing as its release alone.
        let mut events = match key {
            Key::C if only_command => vec![Event::Copy],
            Key::X if only_command => vec![Event::Cut],
            Key::V if only_command => {
                let text = TEST_CLIPBOARD.with_borrow(|t| t.clone());
                let held = (!text.is_empty()).then_some(Event::Paste(text));
                held.into_iter().collect()
            }
            _ => vec![event(true)],
        };
        // A plain key types its character as well.
        if !modifiers.command && !modifiers.ctrl && !modifiers.alt {
            let name = key.symbol_or_name();
            if key == Key::Space {
                events.push(Event::Text(" ".into()));
            } else if name.chars().count() == 1 {
                events.push(Event::Text(match modifiers.shift {
                    true => name.to_uppercase(),
                    false => name.to_lowercase(),
                }));
            }
        }
        self.holding(modifiers, |d| {
            d.frame(events);
            d.frame(vec![event(false)]);
        });
        self.settle();
    }

    /// Type `text` into whatever holds the keyboard: each character with the press
    /// that makes it, so typing that sets off a shortcut shows. One no key makes
    /// comes alone, as an input method sends it.
    pub(crate) fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            let typed = Event::Text(c.to_string());
            let Some((modifiers, key)) = key_of(c) else {
                self.frame(vec![typed]);
                continue;
            };
            let before = std::mem::replace(&mut self.modifiers, modifiers);
            self.frame(vec![key_event(modifiers, key, true), typed]);
            self.frame(vec![key_event(modifiers, key, false)]);
            self.modifiers = before;
        }
        self.settle();
    }

    // --- controls ---------------------------------------------------------------

    /// What the last frame shows.
    pub(crate) fn seen(&self) -> Seen {
        Seen::read(&self.ctx, &self.out)
    }

    /// The one control that shows `name`: its text, or its icon as `icon:trash`.
    pub(crate) fn control(&self, name: &str) -> Result<Control, String> {
        let mut found = self.seen().named(name);
        match found.len() {
            1 => Ok(found.remove(0)),
            0 => Err(format!("no control shows {name:?}")),
            _ => Err(format!("several controls show {name:?}: {found:#?}")),
        }
    }

    /// Whether a run of text on screen reads exactly `text`.
    pub(crate) fn shows(&self, text: &str) -> bool {
        self.seen().inks.iter().any(|i| i.text == text)
    }

    /// Click the one control that shows `name`, which must be enabled.
    pub(crate) fn click(&mut self, name: &str) {
        let c = self
            .control(name)
            .unwrap_or_else(|e| panic!("{e}\n{}", self.describe()));
        assert!(c.enabled, "{name:?} is disabled");
        self.click_at(c.at);
    }

    /// `click` of a control that shows `name` once a worker has answered.
    pub(crate) fn click_when_there(&mut self, name: &str) {
        self.wait_for(name, |d| d.control(name).is_ok_and(|c| c.enabled));
        self.click(name);
    }

    /// Bring the next tab forward, or the one before, by the platform's chord.
    pub(crate) fn step_tab(&mut self, back: bool) {
        let chords = crate::input::tab_step_chords();
        self.key(chords[usize::from(back)]);
    }

    /// Click the `n`th control from the top, counted from 0, that shows `name`.
    pub(crate) fn click_nth(&mut self, name: &str, n: usize) {
        let found = self.seen().named(name);
        let c = found
            .get(n)
            .unwrap_or_else(|| panic!("no {name:?} number {n}\n{}", self.describe()));
        assert!(c.enabled, "{name:?} number {n} is disabled");
        self.click_at(c.at);
    }

    /// Run the command the palette finds first for `words`.
    pub(crate) fn command(&mut self, words: &str) {
        // Open already, the palette would close on its chord.
        for _ in 0..4 {
            if self.app.palette.is_some() {
                self.key("Escape");
            }
        }
        assert!(self.app.palette.is_none(), "the palette stays up");
        self.key("Ctrl+K");
        self.type_text(words);
        self.key("Enter");
    }

    /// Draw the frame an autosave falls due on, which hands the document to the
    /// writer. The write lands on a later frame.
    pub(crate) fn autosave(&mut self) {
        let second = Duration::from_secs(1);
        let ago = Instant::now().checked_sub(second);
        self.app.last_autosave = ago.expect("a machine up for a second");
        self.app.prefs.autosave_secs = 1;
        self.frame(Vec::new());
        self.app.prefs.autosave_secs = 0;
    }

    /// Put `value` in the field beside or under the label `name`, over what it
    /// holds, and commit it with Enter.
    pub(crate) fn try_fill(&mut self, name: &str, value: &str) -> Result<(), String> {
        let field = self.seen().field(name);
        let field = field.ok_or_else(|| format!("no field is labelled {name:?}"))?;
        if !field.enabled {
            return Err(format!("the field {name:?} is disabled"));
        }
        self.click_at(field.at);
        // Or the keys below would go to the canvas.
        if !self.ctx.egui_wants_keyboard_input() {
            return Err(format!("the field {name:?} does not take the keyboard"));
        }
        self.key("Ctrl+A");
        self.type_text(value);
        self.key("Enter");
        Ok(())
    }

    /// `try_fill` of a field that must be there.
    pub(crate) fn fill(&mut self, name: &str, value: &str) {
        self.try_fill(name, value)
            .unwrap_or_else(|e| panic!("{e}\n{}", self.describe()));
    }

    // --- the window and the document --------------------------------------------

    /// Ask the window to close, as its ✕ does.
    pub(crate) fn close_window(&mut self) {
        self.frame_with(FRAME, Vec::new(), true);
        self.settle();
    }

    /// Where `world` is drawn, in screen points.
    pub(crate) fn on_canvas(&self, world: Point) -> Pos2 {
        self.app
            .to_screen(world, self.app.canvas_rect, self.app.canvas_ppp)
    }

    /// A point over the inspector's cards, for the wheel.
    pub(crate) fn on_screen_inspector(&self) -> Pos2 {
        MastikApp::inspector_column(self.app.canvas_rect).center()
    }

    /// Drag on the canvas between two world points.
    pub(crate) fn drag_world(&mut self, from: Point, to: Point) {
        let (from, to) = (self.on_canvas(from), self.on_canvas(to));
        self.drag(from, to);
    }

    /// The layers of the page in front named `name`, back to front.
    pub(crate) fn layers_named(&self, name: &str) -> Vec<NodeId> {
        let doc = &self.app.session.doc;
        let (mut found, mut open) = (Vec::new(), vec![self.app.session.page]);
        while let Some(id) = open.pop() {
            let Some(node) = doc.get(id) else { continue };
            if node.name() == name {
                found.push(id);
            }
            open.extend(node.children().iter().rev());
        }
        found
    }

    /// The document as its file would hold it: two are equal exactly when a save
    /// of each writes the same bytes.
    pub(crate) fn bytes(&self) -> Vec<u8> {
        mastik_core::io::save(&self.app.session.doc).expect("the document saves")
    }

    /// The document saves, and reads back to the same document and the same bytes.
    /// Bytes alone would pass a field that saving drops.
    pub(crate) fn check_document(&self) -> Result<(), String> {
        let doc = &self.app.session.doc;
        let bytes = mastik_core::io::save_checked(doc)
            .map_err(|e| format!("the document does not save: {e}"))?;
        let back = mastik_core::io::load(&bytes)
            .map_err(|e| format!("the saved document does not open: {e}"))?;
        let again = mastik_core::io::save(&back)
            .map_err(|e| format!("the opened document does not save: {e}"))?;
        if again != bytes {
            return Err("the document changes when saved and opened".into());
        }
        match back == *doc {
            true => Ok(()),
            false => Err("saving leaves out some of the document".into()),
        }
    }

    /// Keep every step of a history through `reopen`, however long the script.
    fn keep_every_step(&mut self) {
        self.app.prefs.history_size = 100_000;
    }

    /// The document in front is as `unwind` must give it back.
    fn note_first(&mut self) {
        if let Some(tab) = self.app.front_tab() {
            let top = self.app.session.history.current();
            self.stood
                .insert(tab, HashMap::from([(top, self.undoable())]));
        }
    }

    /// Whether the tab in front is one whose document the driver knows from its
    /// start; not the library's, or a document some control opened.
    fn knows_the_front(&self) -> bool {
        let front = self.app.front_tab();
        front.is_some_and(|tab| self.stood.contains_key(&tab))
    }

    /// The tab in front and the step its history stands at.
    fn stands_at(&self) -> Option<(TabId, Option<u64>)> {
        let top = self.app.session.history.current();
        self.app.front_tab().map(|tab| (tab, top))
    }

    /// What must hold after any command: the document is sound, each open file is
    /// its document's, and going back to a step gives the document as it stood
    /// there. `before` is `stands_at` from before the command.
    fn check_after(&mut self, before: Option<(TabId, Option<u64>)>) -> Result<(), String> {
        self.check_document()?;
        self.check_files()?;
        let now = self.stands_at();
        // The step it stood at already may have been added to.
        if now != before {
            self.check_step()?;
        }
        if let Some((tab, top)) = now
            && self.stood.contains_key(&tab)
        {
            let doc = self.undoable();
            self.stood.entry(tab).or_default().insert(top, doc);
        }
        Ok(())
    }

    /// The document in front is as it stood when its history was last here, if the
    /// driver saw it there.
    fn check_step(&self) -> Result<(), String> {
        let was = self
            .stands_at()
            .and_then(|(tab, top)| self.stood.get(&tab)?.get(&top));
        was.map_or(Ok(()), |was| {
            same("going back to a step", was, &self.undoable())
        })
    }

    /// No save failed or found its file changed, which only another program does,
    /// and every document with nothing to save is what its file holds.
    fn check_files(&self) -> Result<(), String> {
        let app = &self.app;
        let said = &app.session.status().text;
        if said.contains("Save failed") || said.contains("Could not create the file") {
            return Err(format!("a save failed: {said}"));
        }
        let sessions = app.tabs.list.iter().filter_map(|tab| match &tab.body {
            Body::Active => Some(&app.session),
            Body::Parked(parked) => Some(&parked.session),
            Body::Unloaded { .. } => None,
        });
        for session in sessions {
            if session.clash != Clash::Clear {
                return Err("a file changed under its document".into());
            }
            let Some(path) = session.path.as_deref() else {
                continue;
            };
            if session.is_dirty() || session.is_saving() {
                continue;
            }
            let bytes = std::fs::read(path).map_err(|e| format!("a saved file: {e}"))?;
            let held = mastik_core::io::load(&bytes)
                .map_err(|e| format!("a saved file does not open: {e}"))?;
            same(
                "reading a saved file",
                &undoable(&session.doc),
                &undoable(&held),
            )?;
        }
        Ok(())
    }

    /// Wait for the tab in front to have its document; the library's has none.
    fn wait_for_the_front(&mut self) {
        self.wait_for("the tab in front", |d| {
            d.app.front_tab().is_none() || d.app.tabs.active == d.app.front_tab()
        });
    }

    /// Ask for a new document, if whatever is up lets one come.
    fn try_new(&mut self) {
        let was = self.app.front_tab();
        self.key("Ctrl+N");
        self.wait_for_the_front();
        if self.app.front_tab() != was {
            self.note_first();
        }
    }

    /// Save, close the tab and bring it back, which must give the same document
    /// with the same steps to undo. Whatever is up may hold the save or the close;
    /// with nothing up, a document still to be saved is a fault.
    fn reopen(&mut self) -> Result<Reopen, String> {
        for _ in 0..4 {
            self.key("Escape");
        }
        self.key("Ctrl+S");
        let front = self.app.front_tab();
        let Some(stood) = front.and_then(|tab| self.stood.get(&tab).cloned()) else {
            return Ok(Reopen::Held("no followed document is in front"));
        };
        // Before what holds it: a refused save puts a card up itself.
        self.check_files()?;
        if let Some(what) = sweep::up(self) {
            return Ok(Reopen::Held(what));
        }
        let session = &self.app.session;
        if session.is_dirty() || session.is_saving() {
            return Err("the document is still to be saved after a save".into());
        }
        let path = session.path.clone().ok_or("a saved document has no file")?;
        let serials = |d: &Self| -> Vec<u64> {
            let done = d.app.session.history.done();
            done.map(|step| step.serial).collect()
        };
        let had = serials(self);
        let steps = had.len();
        let saved = self.bytes();
        self.key("Ctrl+W");
        if self.app.front_tab() == front {
            return Ok(Reopen::Held("the tab stays open"));
        }
        self.key("Ctrl+Shift+T");
        self.wait_for("the document to come back", |d| {
            d.app.tabs.active.is_some() && d.app.session.path.as_ref() == Some(&path)
        });
        if self.bytes() != saved {
            return Err("the document is not the one saved".into());
        }
        let back = serials(self);
        if back.len() != steps {
            return Err(format!(
                "{} of {steps} steps come back with the document",
                back.len()
            ));
        }
        // The same steps under new serials.
        let new: HashMap<u64, u64> = had.into_iter().zip(back).collect();
        let stood = stood.into_iter().filter_map(|(top, doc)| match top {
            None => Some((None, doc)),
            Some(serial) => new.get(&serial).map(|new| (Some(*new), doc)),
        });
        if let Some(tab) = self.app.front_tab() {
            self.stood.insert(tab, stood.collect());
        }
        Ok(Reopen::Done)
    }

    /// Undo every step, which must empty the history and give back the document as
    /// `note_first` read it, and redo it, which must give back the document as it
    /// was. Each step on the way must give the document that stood there.
    pub(crate) fn unwind(&mut self) -> Result<(), String> {
        let front = self.app.front_tab();
        let first = front.and_then(|tab| self.stood.get(&tab)?.get(&None).cloned());
        let first = first.ok_or("the document in front was not followed from its start")?;
        // Whatever is open keeps its own undo and may hold an edit not made yet.
        for _ in 0..4 {
            self.key("Escape");
        }
        let end = self.undoable();
        let steps = self.app.session.history.done().count();
        // A frame for each: a chart's parts are made again as it is drawn.
        for _ in 0..steps {
            self.app.undo();
            self.frame(Vec::new());
            self.check_step()?;
        }
        self.settle();
        if self.app.session.history.done().count() != 0 {
            return Err(format!("{steps} undos do not empty the history"));
        }
        same("undoing every step", &first, &self.undoable())?;
        for _ in 0..steps {
            self.app.redo();
            self.frame(Vec::new());
            self.check_step()?;
        }
        self.settle();
        same("redoing every step", &end, &self.undoable())
    }

    /// Open `path`, or say why the app does not.
    fn try_open(&mut self, path: &Path) -> Result<(), String> {
        // Read on the spot.
        self.app.open_path(path);
        if self.app.session.path.as_deref() != Some(path) {
            return Err(self.app.session.status().text.clone());
        }
        self.settle();
        self.note_first();
        Ok(())
    }

    /// `try_open` of a file that must open.
    pub(crate) fn open(&mut self, path: &Path) {
        self.try_open(path).unwrap_or_else(|e| panic!("{e}"));
    }

    /// `undoable` of the document in front.
    fn undoable(&self) -> Document {
        undoable(&self.app.session.doc)
    }

    /// The controls on screen, a line each.
    pub(crate) fn describe(&self) -> String {
        self.seen().describe()
    }
}

/// Run `f` on a stack a debug build's inspector fits on whatever is selected: a
/// chart's cards take more than a test thread's.
fn on_a_deep_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| {
        let thread = std::thread::Builder::new().stack_size(64 << 20);
        let run = thread.spawn_scoped(s, f).expect("a thread").join();
        run.unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// A rectangle made a component, and an instance of it, which is selected.
fn draw_an_instance(d: &mut Driver) {
    d.key("R");
    d.drag_world(Point::new(20.0, 20.0), Point::new(120.0, 100.0));
    d.key("Ctrl+Alt+K");
    d.key("Ctrl+D");
    let id = d.app.session.selection.single();
    let root = id.and_then(|id| mastik_core::component::instance_root(&d.app.session.doc, id));
    assert!(
        id.is_some() && root == id,
        "fixture: an instance is selected"
    );
}

/// A chart on the starter's frame, which is selected.
fn draw_a_chart(d: &mut Driver) {
    d.key("J");
    d.drag_world(Point::new(40.0, 240.0), Point::new(340.0, 400.0));
    let doc = &d.app.session.doc;
    let selected = d.app.session.selection.single().and_then(|id| doc.get(id));
    let chart = selected.is_some_and(|n| n.chart().is_some());
    assert!(chart, "fixture: a chart is selected");
}

/// An open path of three points, which is selected.
fn draw_a_path(d: &mut Driver) {
    d.key("P");
    for (x, y) in [(400.0, 60.0), (500.0, 60.0), (500.0, 160.0)] {
        let at = d.on_canvas(Point::new(x, y));
        d.click_at(at);
    }
    d.key("Enter");
    assert_eq!(d.layers_named("Path 1").len(), 1, "fixture: the path");
}

/// What `Driver::reopen` came to.
enum Reopen {
    Done,
    /// What kept it from trying.
    Held(&'static str),
}

/// `doc` without what no undo step holds: its record of itself (its id, name and
/// dates) and what it published as a kit.
fn undoable(doc: &Document) -> Document {
    let mut doc = doc.clone();
    doc.set_meta(Default::default());
    doc.set_published(None);
    doc
}

/// `doc`'s file, with each chart's part named by the part it is: their ids are made
/// again outside the history.
fn lines(doc: &Document) -> String {
    let bytes = mastik_core::io::save(doc).expect("the document saves");
    let mut json: serde_json::Value = serde_json::from_slice(&bytes).expect("JSON");
    let mut parts = Vec::new();
    for node in json["nodes"].as_array_mut().into_iter().flatten() {
        let id = node["id"].as_str().unwrap_or_default().to_owned();
        let Some(chart) = node.get_mut("chart").and_then(|c| c.as_object_mut()) else {
            continue;
        };
        // Counts every id the chart has ever given a part.
        chart.remove("minted");
        for part in chart
            .get("parts")
            .and_then(|p| p.as_array())
            .into_iter()
            .flatten()
        {
            let name = format!("{id} {}", part[0]).replace('"', "'");
            parts.push((part[1].to_string(), format!("\"{name}\"")));
        }
    }
    let mut text = json.to_string();
    for (id, name) in parts {
        text = text.replace(&id, &name);
    }
    // The file lists its layers by id.
    let mut json: serde_json::Value = serde_json::from_str(&text).expect("JSON");
    if let Some(nodes) = json["nodes"].as_array_mut() {
        nodes.sort_by_cached_key(|n| n["id"].to_string());
    }
    serde_json::to_string_pretty(&json).expect("JSON")
}

/// Whether `what` gives back the document `want`, else the first lines that differ.
fn same(what: &str, want: &Document, got: &Document) -> Result<(), String> {
    // Most are equal as they are, and writing one out is slow.
    if want == got {
        return Ok(());
    }
    let (want, got) = (lines(want), lines(got));
    if want == got {
        return Ok(());
    }
    let (want, got): (Vec<&str>, Vec<&str>) = (want.lines().collect(), got.lines().collect());
    let at = want.iter().zip(&got).take_while(|(a, b)| a == b).count();
    let near = |lines: &[&str]| {
        let from = at.saturating_sub(8).min(lines.len());
        lines[from..(at + 8).min(lines.len())].join("\n")
    };
    // What differs, which tells one fault from another (`monkey::kind`).
    let line = want.get(at).or(got.get(at)).copied().unwrap_or_default();
    let field = line.split(':').next().unwrap_or_default().trim();
    Err(format!(
        "{what} does not give the document back at {field}, from line {}:\n{}\n--- but\n{}",
        at + 1,
        near(&want),
        near(&got)
    ))
}

/// Run a second window's frame inside the first's, as eframe does. It takes no
/// input and no picture shows it.
fn second_window(ctx: &egui::Context, mut window: egui::ImmediateViewport<'_>) {
    let mut input = egui::RawInput {
        viewport_id: window.ids.this,
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
        time: Some(ctx.input(|i| i.time)),
        ..Default::default()
    };
    for id in [window.ids.parent, window.ids.this] {
        input.viewports.entry(id).or_default();
    }
    let _ = ctx.run_ui(input, |ui| (window.viewport_ui_cb)(ui));
}

fn key_event(modifiers: Modifiers, key: Key, pressed: bool) -> Event {
    Event::Key {
        key,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers,
    }
}

/// The press that types `c` on a US keyboard, as egui-winit reports it: by the
/// character where egui has a key of that name, else by the key's place.
fn key_of(c: char) -> Option<(Modifiers, Key)> {
    let shifted = c.is_ascii_uppercase() || "~!@#$%^&*()_+{}|:\"<>?".contains(c);
    let place = match c {
        '~' => "`",
        '@' => "2",
        '#' => "3",
        '$' => "4",
        '%' => "5",
        '^' => "6",
        '&' => "7",
        '*' => "8",
        '(' => "9",
        ')' => "0",
        '_' => "-",
        '"' => "'",
        '<' => ",",
        '>' => ".",
        _ => {
            return Some((
                shift_if(shifted),
                Key::from_name(c.encode_utf8(&mut [0; 4]))?,
            ));
        }
    };
    Some((shift_if(shifted), Key::from_name(place)?))
}

fn shift_if(on: bool) -> Modifiers {
    match on {
        true => Modifiers::SHIFT,
        false => Modifiers::NONE,
    }
}

/// `Ctrl+Shift+Z` as egui spells it.
pub(crate) fn parse_chord(chord: &str) -> Result<(Modifiers, Key), String> {
    let mut modifiers = Modifiers::NONE;
    let mut parts: Vec<&str> = chord.split('+').collect();
    let last = parts.pop().unwrap_or_default();
    for part in parts {
        modifiers |= match part {
            "Ctrl" if cfg!(target_os = "macos") => Modifiers::MAC_CMD | Modifiers::COMMAND,
            "Ctrl" => Modifiers::CTRL | Modifiers::COMMAND,
            // The Mac's own ⌃, which is not its command key.
            "Control" if cfg!(target_os = "macos") => Modifiers::CTRL,
            "Shift" => Modifiers::SHIFT,
            "Alt" => Modifiers::ALT,
            _ => return Err(format!("{part:?} in {chord:?} is no modifier")),
        };
    }
    let key = Key::from_name(last).ok_or_else(|| format!("{last:?} in {chord:?} is no key"))?;
    Ok((modifiers, key))
}
