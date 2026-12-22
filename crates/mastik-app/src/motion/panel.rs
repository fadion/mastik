//! Motion mode in the editor: its top-bar switch, the timeline docked under the
//! canvas, and the keys that drive it (`docs/design/motion.md`).
//!
//! The panel is the app's first bottom panel and spans the canvas only. Its
//! header holds the timeline's settings; its rows nest as the layers pane's,
//! each opening into one row per track; keys are diamonds and segments draw
//! their ease. Everything it writes goes through the commit door, one step each.

use super::{KeyRef, ResizeKeys};
use crate::app::MastikApp;
use crate::session::Workspace;
use crate::theme::{self, color, icon};
use crate::ui;
use mastik_core::keying;
use mastik_core::motion::{
    Direction, Drive, Ease, Property, Repeat, Snap, Start, Timeline, Value, ViewRange,
};
use mastik_core::reset::ItemState;
use mastik_core::{NodeId, Operation, Transaction};

/// The panel's least height.
pub(crate) const MIN_H: f32 = 160.0;
/// The panel's height when first shown.
const DEFAULT_H: f32 = 220.0;
/// The names column, beside the lanes.
const NAMES_W: f32 = 200.0;
/// The time ruler over the lanes.
const RULER_H: f32 = 20.0;
/// Added after the header's rule, before Auto-key: a menu face before the rule
/// carries its own inset, a field button after it none, so the gaps look even.
const RULE_AIR: f32 = 2.0;
/// A ruler mark's label starts this far after its tick.
const RULER_LABEL_DX: f32 = 3.0;
/// How near a key the playhead snaps, in points.
const SNAP_PX: f32 = 6.0;
/// A key's diamond, centre to point.
const KEY_R: f32 = 4.5;
/// How far either side of a key's centre a press takes it: wider than the
/// diamond, so a key is easy to grab; where reaches overlap the nearest wins.
const KEY_REACH: f32 = 9.0;
/// The longest a `Space` press lasts and still plays rather than pans, in seconds.
const SPACE_TAP_S: f64 = 0.25;
/// The header's band: a control and 6 pt above and below it, the row centred
/// on it and the rule directly under it.
const HEADER_H: f32 = ui::CONTROL_H + 12.0;
/// The air between the settings' menu heads, whose hover grounds pad them already.
const SETTINGS_GAP: f32 = 2.0;
/// A name's start past its caret column, in the rows and the crumb over them.
const NAME_LEAD: f32 = 4.0;
/// The Length and range menus' width: the zoom menu's, a field over rows.
const LENGTH_MENU_W: f32 = 150.0;
/// The Length menu's presets, in seconds.
const LENGTH_PRESETS: [u32; 4] = [1, 5, 10, 25];

/// Why play and loop are off while a timeline follows the scroll.
const FOLLOWS_SCROLL: &str = "This timeline follows the scroll. Scroll in the player to play it";

/// Whether pass `i` of a timeline played in `direction` runs forward, as
/// `timeline_at` reads it.
fn runs_forward(direction: Direction, i: f64) -> bool {
    match direction {
        Direction::Normal => true,
        Direction::Reverse => false,
        Direction::Alternate => i % 2.0 == 0.0,
        Direction::AlternateReverse => i % 2.0 != 0.0,
    }
}

/// Where Play puts the playhead `run` ms into playing `t`, each pass in the
/// timeline's direction, as the player runs it; and whether its passes have all
/// run, when play stops on the last pass's end.
pub(super) fn played_at(t: &Timeline, run: f64) -> (f64, bool) {
    let len = f64::from(t.length_ms).max(1.0);
    let passes = match t.repeat {
        Repeat::Forever => f64::INFINITY,
        Repeat::Times(n) => f64::from(n.max(1)),
        Repeat::Once | Repeat::Hold => 1.0,
    };
    let at = |i: f64, p: f64| match runs_forward(t.direction, i) {
        true => p,
        false => len - p,
    };
    if run >= len * passes {
        return (at(passes - 1.0, len).min(f64::from(t.length_ms)), true);
    }
    let i = (run / len).floor();
    (at(i, run - i * len).min(f64::from(t.length_ms)), false)
}

/// The run [`played_at`] starts from to begin at `playhead` on `t`'s first
/// pass; from that pass's end, the start again.
pub(super) fn play_from(t: &Timeline, playhead: f64) -> f64 {
    let len = f64::from(t.length_ms);
    let run = match runs_forward(t.direction, 0.0) {
        true => playhead,
        false => len - playhead,
    };
    if run >= len || run < 0.0 { 0.0 } else { run }
}

/// The Loop button's tip for a timeline repeating `repeat`: what it plays now
/// and what a click makes it, which is forever, or once from forever.
pub(super) fn loop_tip(repeat: Repeat) -> String {
    match repeat {
        Repeat::Forever => "Plays forever — click to play once".to_owned(),
        Repeat::Times(n) if n > 1 => format!("Plays {n} times — click to play forever"),
        _ => "Plays once — click to play forever".to_owned(),
    }
}

/// How far `screen` runs past its page's device, down, in px: what the
/// stage's own scroll can travel. 0 with no device or a screen no taller.
fn screen_overflow(doc: &mastik_core::Document, screen: NodeId) -> f64 {
    let height = doc
        .get(screen)
        .and_then(|n| n.kind().box_size())
        .map_or(0.0, |s| s.height);
    super::device_height(doc, screen).map_or(0.0, |d| (height - d).max(0.0))
}
/// Whether two track values are the same, numbers to a millionth.
fn same_value(a: Value, b: Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => (x - y).abs() < 1e-6,
        (a, b) => a == b,
    }
}

/// The breadcrumb's note on an in-view use with nothing above it that scrolls.
pub(crate) const NO_SCROLLER: &str = "No frame above it scrolls";

/// Whether anything above `id` scrolls: a scrolling frame, or the screen
/// holding it running past its page's device, as the player's in-view use
/// finds its scroller.
fn scrolls_above(doc: &mastik_core::Document, id: NodeId) -> bool {
    mastik_core::prototype::scroller_above(doc, id).is_some()
        || doc
            .ancestors(id)
            .find(|a| mastik_core::query::is_page_frame(doc, *a))
            .is_some_and(|screen| screen_overflow(doc, screen) > 0.0)
}

/// Indent per level of the rows' nesting, as the layers pane's.
const INDENT: f32 = 12.0;

/// What the lanes were asked this frame.
enum LaneAct {
    Scrub(f64),
    /// A key pressed: picked alone, or with Shift added or taken out; a plain
    /// click on a track's key, rather than a drag's start, opens the Key popover.
    Pick(KeyHit, bool, bool),
    /// A box drawn over the lanes: its keys, and whether they join the picked ones.
    Box(Vec<KeyRef>, bool),
    Drag(i64, bool),
    Toggle(NodeId),
    Key(NodeId, Property),
    /// An overridden instance field's ↺, from its track row.
    Reset(Transaction),
    GoMain(NodeId),
    /// A row's name clicked: select its layer, or with Shift or the command key
    /// add it to the selection or take it out.
    Select(NodeId, bool),
}

/// The panel's drag in flight: keys taken by their diamond, moved by whole ms.
#[derive(Clone, Debug)]
pub(crate) struct KeyDrag {
    /// The time the press stands for: under the pointer, or a key past the
    /// length's own stored time.
    from_ms: f64,
    delta: i64,
    copy: bool,
}

/// A diamond the lanes drew, and the keys a press on it takes: one on a track's
/// row; on a layer's row, every key its tracks have at that time.
#[derive(Clone, Debug)]
struct KeyHit {
    rect: egui::Rect,
    keys: Vec<KeyRef>,
    /// A layer row's diamond, which opens no popover.
    summary: bool,
}

/// The diamond nearest `p` within its reach, if any.
fn key_hit(hits: &[KeyHit], p: egui::Pos2) -> Option<&KeyHit> {
    hits.iter().filter(|h| h.rect.contains(p)).min_by(|a, b| {
        let d = |h: &KeyHit| (h.rect.center().x - p.x).abs();
        d(a).total_cmp(&d(b))
    })
}

/// A row of the lanes: a layer, or one of its tracks.
#[derive(Clone, Copy)]
enum Row {
    Layer {
        id: NodeId,
        depth: usize,
    },
    /// A property of an opened layer, keyed or not: `track` is `None` until it is.
    Track {
        id: NodeId,
        track: Option<mastik_core::ItemId>,
        property: Property,
        depth: usize,
    },
}

impl MastikApp {
    /// Whether the document in front is in Motion mode.
    pub(crate) fn motion_mode(&self) -> bool {
        self.session.workspace == Workspace::Motion
    }

    /// Turn Motion mode on or off. It and Prototype mode exclude each other:
    /// Prototype mode swaps the inspector's cards, Motion mode only adds.
    pub(crate) fn set_motion_mode(&mut self, on: bool) {
        if self.motion_mode() == on {
            return;
        }
        // One sentence: a second `info` in the same pass replaces the first.
        let said = match on {
            true if self.prototype_mode() => "Motion mode on, Prototype mode off",
            true => "Motion mode on",
            false => "Motion mode off",
        };
        self.set_workspace(match on {
            true => Workspace::Motion,
            false => Workspace::Design,
        });
        self.session.info(said);
    }

    /// Move the document in front to `to`, with the leave and enter steps of the
    /// workspaces it changes: the inspector's popovers go; Prototype mode's key
    /// capture ends and the library remembers the mode; Motion mode's playing,
    /// picked keys and focus reset, its scope follows the selection on the way in,
    /// and the playhead's layer is built again. Says nothing: the switches do.
    pub(crate) fn set_workspace(&mut self, to: Workspace) {
        let from = self.session.workspace;
        if from == to {
            return;
        }
        let touches = |w: Workspace| from == w || to == w;
        self.close_inspector_popovers();
        if touches(Workspace::Prototype) {
            self.proto.capture = None;
        }
        self.session.workspace = to;
        if touches(Workspace::Prototype) {
            self.remember_prototype_mode();
        }
        if touches(Workspace::Motion) {
            let m = &mut self.session.motion;
            m.playing = None;
            m.selected.clear();
            m.focused = false;
            if to == Workspace::Motion {
                self.follow_motion_scope();
            }
            self.session.refresh_playhead();
        }
    }

    /// The scope follows the selection: the nearest owner above it, or the
    /// instance whose inside it is, kept while the selection has none.
    fn follow_motion_scope(&mut self) {
        let doc = &self.session.doc;
        let owner = self
            .session
            .selection
            .ids()
            .iter()
            .find_map(|id| keying::scope_of(doc, *id).filter(|s| keying::is_scope(doc, *s)));
        if let Some(o) = owner
            && self.session.motion.scope != Some(o)
        {
            self.session.motion.scope = Some(o);
            self.session.motion.selected.clear();
            let len = f64::from(keying::timeline_of(doc, o).length_ms);
            self.session.motion.playhead = self.session.motion.playhead.min(len);
        }
        // A scope deleted or moved off its page goes.
        if let Some(s) = self.session.motion.scope
            && !keying::is_scope(doc, s)
        {
            self.session.motion.scope = None;
        }
    }

    /// Once a frame, before the canvas: the scope, the playing clock, Motion
    /// mode's keys and the playhead's layer.
    pub(crate) fn motion_tick(&mut self, ctx: &egui::Context) {
        if !self.motion_mode() {
            if self.session.motion_at().is_none() {
                self.session.refresh_playhead();
            }
            return;
        }
        self.follow_motion_scope();
        // A timeline shortened under the playhead (the length menu, an undo, an
        // agent) takes the playhead to its new end, so nothing keys past it.
        if let Some(t) = self.motion_timeline()
            && self.session.motion.playhead > f64::from(t.length_ms)
        {
            self.session.motion.playhead = f64::from(t.length_ms);
        }
        // A timeline that follows the scroll or the view has no clock to play,
        // and its Pause is disabled: playing stops with the switch.
        if self.motion_timeline().is_some_and(|t| !t.drive.is_time()) {
            self.session.motion.playing = None;
        }
        // Code export's refusals for the selection and every keyed layer of the
        // scope (whose rows carry key buttons), once per revision.
        let rev = self.session.revision();
        let mut ids = self.session.selection.ids().to_vec();
        if let Some(owner) = self.session.motion.scope {
            let doc = &self.session.doc;
            ids.extend(
                super::members(doc, owner)
                    .into_iter()
                    .map(|(id, _)| id)
                    .filter(|id| doc.get(*id).is_some_and(|n| !n.tracks().is_empty())),
            );
            ids.sort();
            ids.dedup();
        }
        let m = &self.session.motion;
        if m.blocked.0 != rev
            || ids
                .iter()
                .any(|id| m.blocked.1.iter().all(|(n, _)| n != id))
        {
            let blocked = ids
                .iter()
                .map(|id| {
                    let why = mastik_export::code::motion_blocker(
                        &self.session.doc,
                        &self.session.resolved,
                        *id,
                    );
                    (*id, why)
                })
                .collect();
            self.session.motion.blocked = (rev, blocked);
        }
        if let (Some((since, from)), Some(owner)) =
            (self.session.motion.playing, self.session.motion.scope)
        {
            let t = keying::timeline_of(&self.session.doc, owner);
            let (at, done) = played_at(&t, from + since.elapsed().as_secs_f64() * 1000.0);
            if done {
                self.session.motion.playing = None;
            }
            self.session.motion.playhead = at;
            ctx.request_repaint();
        }
        self.session.refresh_playhead();
    }

    /// Motion mode's keys, read ahead of the keymap (`route_keys`) and spent so
    /// it never also sees them: `F6`/`Shift+F6`, `,`/`.`, `[`/`]` and
    /// `Shift+Space`; with the panel focused and shown, `Home`/`End` move the
    /// playhead, `Delete` clears keys and the arrows nudge the picked keys.
    pub(crate) fn motion_keys(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() || self.session.motion.scope.is_none() {
            self.space_tap = None;
            return;
        }
        if self.space_tapped(ctx) {
            self.motion_toggle_play();
        }
        use egui::{Key, Modifiers};
        // Focus mode and a compare hide the panel, and with it its keyboard.
        let focused = self.session.motion.focused && !self.focus && self.session.compare.is_none();
        let pressed = |k: Key, m: Modifiers| ctx.input_mut(|i| i.consume_key(m, k));
        if pressed(Key::F6, Modifiers::SHIFT) {
            self.motion_clear_keys();
        } else if pressed(Key::F6, Modifiers::NONE) {
            self.motion_key_selection();
        }
        if pressed(Key::Space, Modifiers::SHIFT) {
            self.motion_toggle_play();
        }
        if pressed(Key::Comma, Modifiers::NONE) {
            self.motion_step(-1);
        }
        if pressed(Key::Period, Modifiers::NONE) {
            self.motion_step(1);
        }
        if pressed(Key::OpenBracket, Modifiers::NONE) {
            self.motion_jump(-1);
        }
        if pressed(Key::CloseBracket, Modifiers::NONE) {
            self.motion_jump(1);
        }
        if !focused {
            return;
        }
        if pressed(Key::Home, Modifiers::NONE) {
            self.motion_seek(0.0);
        }
        if pressed(Key::End, Modifiers::NONE) {
            let len = self.motion_timeline().map_or(0, |t| t.length_ms);
            self.motion_seek(f64::from(len));
        }
        // `Delete` in the focused panel is always a key edit: the picked keys,
        // or else the selection's keys at the playhead — never the layers.
        // Spent under any modifier, since the keymap's `Delete` answers to
        // `⌘⌫`/`Ctrl+Delete` too and `consume_key` would leave those queued.
        let delete = ctx.input_mut(|i| {
            let before = i.events.len();
            i.events.retain(|e| {
                !matches!(
                    e,
                    egui::Event::Key {
                        key: Key::Delete | Key::Backspace,
                        pressed: true,
                        ..
                    }
                )
            });
            i.events.len() != before
        });
        if delete {
            self.motion_clear_keys();
        }
        if !self.session.motion.selected.is_empty() {
            for (key, frames) in [(Key::ArrowLeft, -1), (Key::ArrowRight, 1)] {
                if pressed(key, Modifiers::SHIFT) {
                    self.motion_nudge_keys(frames * 10);
                }
                if pressed(key, Modifiers::NONE) {
                    self.motion_nudge_keys(frames);
                }
            }
        }
    }

    /// Whether a bare `Space` was tapped this frame: released within
    /// [`SPACE_TAP_S`] of its press with no pointer button down meanwhile. A
    /// held `Space` pans the canvas (`canvas::space_down`), so a tap is the
    /// only `Space` that can play.
    fn space_tapped(&mut self, ctx: &egui::Context) -> bool {
        let (now, down, events) = ctx.input(|i| {
            let events: Vec<(bool, bool)> = i
                .events
                .iter()
                .filter_map(|e| match e {
                    egui::Event::Key {
                        key: egui::Key::Space,
                        pressed,
                        repeat: false,
                        modifiers,
                        ..
                    } => Some((*pressed, modifiers.is_none())),
                    _ => None,
                })
                .collect();
            (i.time, i.pointer.any_down(), events)
        });
        if down && let Some((_, held)) = &mut self.space_tap {
            *held = true;
        }
        let mut tapped = false;
        for (pressed, bare) in events {
            match pressed {
                true => self.space_tap = bare.then_some((now, down)),
                false => {
                    tapped = self
                        .space_tap
                        .take()
                        .is_some_and(|(at, held)| !held && now - at <= SPACE_TAP_S);
                }
            }
        }
        tapped
    }

    /// The scope's timeline settings, the default a first key makes when it has none.
    pub(crate) fn motion_timeline(&self) -> Option<Timeline> {
        let owner = self.session.motion.scope?;
        Some(keying::timeline_of(&self.session.doc, owner))
    }

    /// Put the playhead at `ms`, stopping play.
    pub(crate) fn motion_seek(&mut self, ms: f64) {
        let len = self.motion_timeline().map_or(0, |t| t.length_ms);
        self.session.motion.playing = None;
        self.session.motion.playhead = ms.clamp(0.0, f64::from(len));
    }

    /// `,` and `.`: one frame back or forward on the fps grid (a millisecond with
    /// snapping off).
    pub(crate) fn motion_step(&mut self, frames: i32) {
        let Some(t) = self.motion_timeline() else {
            return;
        };
        let frame = grid_ms(&t).unwrap_or(1.0);
        let at = self.session.motion.playhead;
        let next = ((at / frame).round() + f64::from(frames)) * frame;
        match t.drive.is_time() {
            true => self.motion_seek(f64::from(t.snap.snap(next.max(0.0)))),
            false => self.motion_seek(next.max(0.0)),
        }
    }

    /// `[` and `]`: the previous or next key on the scope's timeline.
    pub(crate) fn motion_jump(&mut self, dir: i32) {
        let Some(owner) = self.session.motion.scope else {
            return;
        };
        let times = super::key_times(&self.session.doc, owner);
        let at = self.session.motion.playhead.round() as u32;
        let to = match dir < 0 {
            true => times.iter().rev().find(|t| **t < at),
            false => times.iter().find(|t| **t > at),
        };
        if let Some(t) = to {
            self.motion_seek(f64::from(*t));
        }
    }

    /// `Shift+Space`: play from the playhead, or stop; from the end, from the start.
    pub(crate) fn motion_toggle_play(&mut self) {
        let m = &mut self.session.motion;
        if m.playing.take().is_some() {
            // Paused on the whole ms every edit and key reads (`Motion::at`),
            // so what is drawn is what an edit is compared with.
            m.playhead = m.playhead.max(0.0).round();
            return;
        }
        // A timeline following the scroll plays only in the player.
        if self.motion_timeline().is_some_and(|t| !t.drive.is_time()) {
            return;
        }
        let Some(t) = self.motion_timeline() else {
            return;
        };
        let m = &mut self.session.motion;
        m.playing = Some((std::time::Instant::now(), play_from(&t, m.playhead)));
    }

    /// `F6`: key the selection's tracks at the playhead.
    fn motion_key_selection(&mut self) {
        let Some(cx) = super::Ctx::of(&self.session) else {
            return;
        };
        let ids = self.session.selection.ids().to_vec();
        let tx = match super::key_tracks(&self.session.doc, &self.session.resolved, cx, &ids) {
            Ok(tx) => tx,
            Err(why) => return self.session.info(why),
        };
        if tx.0.is_empty() {
            self.session
                .info("Nothing to key: the selection has no tracks — key one of its fields first");
            return;
        }
        let name = self.keys_step_name(&tx);
        self.session.name_step(name, icon::KEYFRAME);
        self.commit_edit(tx);
    }

    /// `Shift+F6`: clear the keys picked in the panel, or the keys at the playhead
    /// on the selection.
    pub(super) fn motion_clear_keys(&mut self) {
        let Some(cx) = super::Ctx::of(&self.session) else {
            return;
        };
        let doc = &self.session.doc;
        let keys: Vec<KeyRef> = match self.session.motion.selected.is_empty() {
            false => self.session.motion.selected.clone(),
            true => self
                .session
                .selection
                .ids()
                .iter()
                // Only the scope's own timeline: a layer on another screen, or an
                // instance root's main side, keys on a timeline the panel does
                // not show.
                .filter(|id| super::on_scope(doc, **id, cx.owner))
                .filter_map(|id| doc.get(*id))
                .flat_map(|n| {
                    let side = keying::by_parent_in(doc, n.id(), cx.owner);
                    n.tracks()
                        .iter()
                        .filter(|t| t.by_parent == side && t.key_at(cx.at).is_some())
                        .map(|t| KeyRef {
                            node: n.id(),
                            track: t.id,
                            ms: cx.at,
                        })
                        .collect::<Vec<_>>()
                })
                .collect(),
        };
        if keys.is_empty() {
            return;
        }
        let tx = match super::clear_keys(doc, &self.session.resolved, &keys, cx.design_ms) {
            Ok(tx) => tx,
            Err(why) => return self.session.info(why),
        };
        self.session.name_step("Clear keys", icon::KEYFRAME);
        if self.commit_edit(tx) {
            self.session.motion.selected.clear();
        }
    }

    /// The arrows in the focused panel: the picked keys one frame (`Shift`: ten).
    /// Keys sit on whole ms, so a frame under 1 ms (a scroll range longer than
    /// the stored length) still moves them by one.
    pub(super) fn motion_nudge_keys(&mut self, frames: i64) {
        let Some(t) = self.motion_timeline() else {
            return;
        };
        let frame = grid_ms(&t).unwrap_or(1.0);
        let mut delta = (frames as f64 * frame).round() as i64;
        if delta == 0 {
            delta = frames.signum();
        }
        self.motion_move_keys(delta, false);
    }

    /// Move (or copy) the picked keys by `delta` ms, one step.
    fn motion_move_keys(&mut self, delta: i64, copy: bool) {
        let keys = self.session.motion.selected.clone();
        if keys.is_empty() || (delta == 0 && !copy) {
            return;
        }
        let (design_ms, length_ms) = self
            .motion_timeline()
            .map_or((0, u32::MAX), |t| (t.design_ms, t.length_ms));
        let (tx, moved) = match super::move_keys(
            &self.session.doc,
            &self.session.resolved,
            &keys,
            delta,
            copy,
            design_ms,
            length_ms,
        ) {
            Ok(moved) => moved,
            Err(why) => return self.session.info(why),
        };
        let n = keys.len();
        self.session.name_step(
            match (copy, n) {
                (true, 1) => "Copy key".to_string(),
                (true, n) => format!("Copy {n} keys"),
                (false, 1) => "Move key".to_string(),
                (false, n) => format!("Move {n} keys"),
            },
            icon::KEYFRAME,
        );
        if self.commit_edit(tx) {
            self.session.motion.selected = moved;
        }
    }

    /// What a keyable field asked of `property` on `id`: its key toggled at the
    /// playhead.
    pub(crate) fn motion_field_act(&mut self, id: NodeId, property: Property, act: ui::SlotAct) {
        if act.key {
            self.motion_toggle_key(id, property);
        }
    }

    /// A field's key: toggle `property`'s key on `id` at the playhead.
    pub(crate) fn motion_toggle_key(&mut self, id: NodeId, property: Property) {
        if let Some(ui::KeyMark::Refused(why)) = self.key_mark(id, property) {
            let said = format!("Not keyable: {why}");
            self.session.info(said);
            return;
        }
        let Some(cx) = super::Ctx::of(&self.session) else {
            return;
        };
        let had = super::track_of(&self.session.doc, cx.owner, id, property)
            .is_some_and(|t| t.key_at(cx.at).is_some());
        let tx = match super::toggle_key(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            cx,
            id,
            property,
        ) {
            Some(Ok(tx)) => tx,
            Some(Err(why)) => return self.session.info(why),
            None => return,
        };
        let name = match had {
            true => "Clear keys".to_string(),
            false => self.keys_step_name(&tx),
        };
        self.session.name_step(name, icon::KEYFRAME);
        self.commit_edit(tx);
    }

    /// A colour hex's right-click row in Motion mode, for a fill's, a stroke's or
    /// a shadow's colour, which have no prefix to key from: the colour keyed at
    /// the playhead (*Add key at 1.00 s*), or its key there removed. A gradient
    /// fill keys the stop the picker has selected, else its first. `None`
    /// outside Motion mode, for another slot, or for a colour that may not be
    /// keyed.
    pub(crate) fn colour_key_row(
        &self,
        id: NodeId,
        slot: crate::panels::paint::PaintSlot,
    ) -> Option<(NodeId, Property, String)> {
        use crate::panels::paint::PaintSlot;
        let n = self.session.doc.get(id)?;
        let property = match slot {
            PaintSlot::Fill(i) => {
                let f = n.paint().fills.get(i)?;
                match &f.brush {
                    mastik_core::variable::BrushSource::Literal(mastik_core::Brush::Gradient(
                        _,
                    )) => {
                        let stop = self
                            .doc_now
                            .picker
                            .as_ref()
                            .filter(|p| p.node == id && p.slot == slot)
                            .map_or(0, |p| p.stop);
                        Property::StopColor {
                            fill: f.id,
                            stop: u16::try_from(stop).ok()?,
                        }
                    }
                    _ => Property::Fill(f.id),
                }
            }
            PaintSlot::Stroke(i) => Property::StrokeColor(n.paint().strokes.get(i)?.id),
            PaintSlot::Effect(i, 0) => Property::ShadowColor(n.effects().get(i)?.id),
            _ => return None,
        };
        self.key_row(id, property)
    }

    /// A field menu's first row in Motion mode for `property` of `id`: *Add key
    /// at 1.00 s*, or *Remove key at 1.00 s* while a key sits at the playhead.
    /// `None` outside Motion mode or for a property that may not be keyed.
    pub(crate) fn key_row(
        &self,
        id: NodeId,
        property: Property,
    ) -> Option<(NodeId, Property, String)> {
        let at = place(
            &self.motion_timeline().unwrap_or_default(),
            self.session.motion.playhead,
        );
        let label = match self.key_mark(id, property)? {
            ui::KeyMark::Refused(_) => return None,
            ui::KeyMark::Keyed { at_key: true } => format!("Remove key at {at}"),
            _ => format!("Add key at {at}"),
        };
        Some((id, property, label))
    }

    /// *Key Card x* for the tracks `tx` writes, as the commit door names it.
    fn keys_step_name(&self, tx: &Transaction) -> String {
        let doc = &self.session.doc;
        let mut keyed: Vec<(NodeId, Property)> = Vec::new();
        for op in &tx.0 {
            let Operation::SetTracks { id, tracks } = op else {
                continue;
            };
            let old = doc
                .get(*id)
                .map(|n| n.tracks().to_vec())
                .unwrap_or_default();
            for t in tracks {
                if old.iter().all(|o| o.value != t.value) {
                    keyed.push((*id, t.property));
                }
            }
        }
        super::step_name(doc, &keyed).unwrap_or_else(|| "Key".into())
    }

    /// A field's key state in Motion mode: `None` outside it, or for a layer off
    /// the scope's timeline.
    pub(crate) fn key_mark(&self, id: NodeId, property: Property) -> Option<ui::KeyMark<'_>> {
        let (owner, at) = self.session.motion_at()?;
        let doc = &self.session.doc;
        // Code export's own refusal: a layer it draws inside one picture.
        let export = self
            .session
            .motion
            .blocked
            .1
            .iter()
            .find(|(n, _)| *n == id)
            .and_then(|(_, why)| why.as_deref());
        match keying::keyable(doc, id, property) {
            Err(why) => Some(ui::KeyMark::Refused(why.reason())),
            Ok(o) if o != owner && id != owner => None,
            Ok(_) if export.is_some() => export.map(ui::KeyMark::Refused),
            Ok(_) => Some(match super::track_of(doc, owner, id, property) {
                Some(t) => ui::KeyMark::Keyed {
                    at_key: t.key_at(at).is_some(),
                },
                None => ui::KeyMark::Free,
            }),
        }
    }

    /// A field that no layer may key, in Motion mode: its reason, which the
    /// prefix's tooltip gives after *Not keyable:*. `None` outside Motion mode.
    pub(crate) fn not_keyable(&self, why: &'static str) -> Option<ui::KeyMark<'static>> {
        self.motion_mode().then_some(ui::KeyMark::Refused(why))
    }

    /// [`Self::not_keyable`] for a whole card's controls, given to [`ui::refusing`].
    pub(crate) fn refusal(&self, why: &'static str) -> Option<&'static str> {
        self.motion_mode().then_some(why)
    }

    /// The timeline, docked under the canvas while Motion mode is on. Drawn after
    /// the side panels and before the canvas, so it spans the canvas alone and the
    /// inspector's area ends above it.
    pub(crate) fn timeline_panel(&mut self, ui: &mut egui::Ui) {
        if !self.motion_mode() {
            return;
        }
        // The drag edge lights as the layers panel's does, after the same dwell.
        let style = crate::ui::panel_edge(ui, "timeline", &mut self.timeline_edge);
        let inner_style = style.clone();
        // Found again by the lanes, which a timeline with no scope never draws.
        self.session.motion.popover_at = None;
        // A timeline back from hiding opens with its popover closed.
        let pass = ui.ctx().cumulative_pass_nr();
        if self.session.motion.drawn_pass + 1 < pass {
            self.session.motion.popover = None;
        }
        self.session.motion.drawn_pass = pass;
        let shown = egui::Panel::bottom("timeline")
            .default_size(DEFAULT_H)
            .size_range(MIN_H..=f32::INFINITY)
            .resizable(true)
            .frame(ui::panel_frame(color::panel(), 0, 0))
            .show(ui, |ui| {
                ui.set_style(inner_style);
                // The whole height the drag gives, or a panel with little in it
                // would store its content's height and spring back on release.
                ui.set_min_size(ui.available_size());
                // The band ends at the rule: no item spacing under the row.
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    self.timeline_header(ui);
                    ui::card_rule(ui);
                });
                self.timeline_body(ui);
            });
        ui.set_style(style);
        // Over the key the lanes just placed it on.
        self.key_popover(&ui.ctx().clone());
        let rect = shown.response.rect;
        self.timeline_rect = Some(rect);
        // The panel holds the keyboard from a press in it until one outside.
        let press = ui.ctx().input(|i| {
            i.pointer
                .any_pressed()
                .then(|| i.pointer.interact_pos())
                .flatten()
        });
        if let Some(p) = press {
            self.session.motion.focused = rect.contains(p);
        }
    }

    /// The header, one row centred on its band: the scope's breadcrumb over the
    /// names; the controls — play, loop, the time over the length, Auto-key,
    /// onion skin and what a resize keys; and against the right edge the
    /// timeline's settings — its scroller under a scroll, the frame
    /// grid, the design time and what it plays with — each a menu.
    fn timeline_header(&mut self, ui: &mut egui::Ui) {
        let doc = &self.session.doc;
        let scope = self.session.motion.scope;
        let t = self.motion_timeline().unwrap_or_default();
        let parts: Vec<String> = match scope.and_then(|s| doc.get(s)) {
            None => vec!["No scope".to_string()],
            Some(owner) => {
                let picked = self
                    .session
                    .selection
                    .ids()
                    .first()
                    .filter(|id| **id != owner.id())
                    .and_then(|id| doc.get(*id));
                std::iter::once(owner.name().to_string())
                    .chain(picked.map(|p| p.name().to_string()))
                    .collect()
            }
        };
        let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
        // An in-view use with nothing above it that scrolls never moves.
        let stuck = scope.filter(|s| {
            !keying::is_owner(doc, *s)
                && matches!(t.drive, Drive::View(_))
                && !scrolls_above(doc, *s)
        });
        // An instance's scope shows its main's timeline: the settings are the main's.
        let theirs = scope
            .filter(|s| !keying::is_owner(doc, *s))
            .and_then(|s| mastik_core::component::main_of(doc, s))
            .and_then(|m| doc.get(m))
            .map(|m| {
                format!(
                    "The timeline's settings are {}'s; set how this instance plays it on its Motion card",
                    m.name()
                )
            });
        let mut set: Option<Timeline> = None;
        let mut step = "Change timeline";
        let mut design_to: Option<u32> = None;
        let width = ui.available_width();
        let row = egui::Layout::left_to_right(egui::Align::Center);
        ui.allocate_ui_with_layout(egui::vec2(width, HEADER_H), row, |ui| {
            ui.set_min_size(egui::vec2(width, HEADER_H));
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            // The crumb, left in the names column, where the names below start.
            let (col, _) = ui.allocate_exact_size(
                egui::vec2(NAMES_W - ui::CARD_COL_GAP, ui::CONTROL_H),
                egui::Sense::hover(),
            );
            let room = egui::Rect::from_min_max(
                egui::pos2(col.left() + ui::CARD_MARGIN_X + NAME_LEAD, col.top()),
                egui::pos2(col.right() - ui::CARD_COL_GAP, col.bottom()),
            );
            // A child, not a scope: a scope would move the row's cursor to its end.
            let mut column = ui.new_child(egui::UiBuilder::new().max_rect(room).layout(row));
            let crumb_r = ui::crumb(
                &mut column,
                &parts,
                stuck.map(|_| NO_SCROLLER),
                ui::SMALL_PT,
                theme::text::muted(),
            );
            if stuck.is_some() {
                crumb_r.on_hover_text(format!(
                    "{NO_SCROLLER}, so this instance stands at its first key"
                ));
            }
            let live = scope.is_some();
            let scrolled = !t.drive.is_time();
            let playing = self.session.motion.playing.is_some();
            let can_play = live && !scrolled;
            // Play and loop stand box to box, their boxes' air the gap between
            // them, as the loop's box and the column gap are before the time.
            ui.spacing_mut().item_spacing.x = 0.0;
            let play_r = ui::icon_button_as(
                ui,
                if playing { icon::PAUSE } else { icon::PLAY },
                ui::IconButton::Bar,
                false,
                can_play,
            );
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let play_tip = match (scrolled, playing) {
                (true, _) => FOLLOWS_SCROLL.into(),
                (false, true) => crate::input::keys("Pause (Shift+Space)"),
                (false, false) => crate::input::keys("Play (Shift+Space)"),
            };
            if play_r.on_hover_text(play_tip).clicked()
                && can_play
            {
                self.motion_toggle_play();
            }
            let editable = live && theirs.is_none();
            let why = theirs.as_deref().unwrap_or_default();
            let looping = t.repeat == Repeat::Forever;
            if ui::icon_button_as(ui, icon::LOOP, ui::IconButton::Bar, looping, editable && !scrolled)
                .on_hover_text(match (scrolled, editable) {
                    (true, _) => FOLLOWS_SCROLL.to_owned(),
                    (false, false) if !why.is_empty() => why.to_owned(),
                    _ => loop_tip(t.repeat),
                })
                .clicked()
                && editable
                && !scrolled
            {
                set = Some(Timeline {
                    repeat: if looping { Repeat::Once } else { Repeat::Forever },
                    ..t
                });
            }
            // The playhead over the length; under a scroll the offset over the
            // range; in view, the share of the range beside it.
            let now = place(&t, self.session.motion.playhead);
            let now = match t.drive {
                Drive::View(_) => now,
                _ => format!("{now} /"),
            };
            ui.label(
                egui::RichText::new(now)
                    .size(ui::SMALL_PT)
                    .monospace()
                    .color(theme::text::muted()),
            );
            if let Some((next, name)) = self.length_menu(ui, &t, editable, why) {
                set = Some(next);
                step = name;
            }
            ui::rule(ui, ui::CONTROL_H);
            // The menus before the rule carry their own air; the buttons after it do not.
            ui.add_space(RULE_AIR);
            let auto = self.session.motion.auto_key;
            if ui::field_button(
                ui,
                icon::RECORD,
                ui::CONTROL_H,
                if auto { ui::FieldButton::Danger } else { ui::FieldButton::Off },
            )
            .on_hover_text(match auto {
                true => "Auto-key is on: an edit of a property with no track makes one",
                false => "Auto-key: an edit of a property with no track makes one at the playhead",
            })
            .clicked()
            {
                self.session.motion.auto_key = !auto;
            }
            let onion = self.session.motion.onion;
            if ui::field_button(
                ui,
                icon::ONION_SKIN,
                ui::CONTROL_H,
                ui::FieldButton::on_if(onion),
            )
            .on_hover_text(
                "Onion skin: show the selection faded on the canvas at its keys before and \
                 after the playhead",
            )
            .clicked()
            {
                self.session.motion.onion = !onion;
            }
            // The glyphs the canvas names the two steps by: Scale's and Resize's.
            let resize = self.session.motion.resize;
            let pick = ui::segmented_tipped(
                ui,
                2.0 * ui::CONTROL_H,
                ui::SEGMENT_CELL_H,
                2,
                usize::from(resize == ResizeKeys::Size),
                |_| true,
                |i| match i {
                    0 => "Resizing at the playhead keys scale: type, strokes and corners grow with the layer",
                    _ => "Resizing at the playhead keys width and height: the layer is laid out again at each size",
                },
                |p, i, r, on| ui::segment_glyph(p, r, [icon::RESIZE, icon::ARROWS_OUT][i], on),
            );
            match pick {
                Some(0) => self.session.motion.resize = ResizeKeys::Scale,
                Some(_) => self.session.motion.resize = ResizeKeys::Size,
                None => {}
            }
            // The settings, right to left from the panel's edge.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(ui::CARD_MARGIN_X - SETTINGS_GAP);
                ui.spacing_mut().item_spacing.x = SETTINGS_GAP;
                if let Some((next, name)) = self.plays_menu(ui, &t, editable, why) {
                    set = Some(next);
                    step = name;
                }
                let design = match t.design_ms {
                    0 => "Design at the start".to_string(),
                    d if d == t.length_ms => "Design at the end".to_string(),
                    d => format!("Design at {}", place(&t, f64::from(d))),
                };
                let here = self.session.motion.playhead.round() as u32;
                let rows = [
                    (0, "At the start".to_string()),
                    (t.length_ms, "At the end".to_string()),
                    (here, format!("At the playhead, {}", place(&t, f64::from(here)))),
                ];
                let picked = header_menu(
                    ui,
                    "motion-design",
                    face(&design),
                    "The time the stored design shows: what PNG export and visitors who reduce \
                     motion see",
                    editable,
                    why,
                    |ui| {
                        ui.set_width(ui::menu_width(ui.ctx(), rows.iter().map(|r| r.1.as_str()), false));
                        let mut pick = None;
                        for (ms, l) in &rows {
                            let row = ui::MenuRow::new("", l).selected(*ms == t.design_ms);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                pick = Some(*ms);
                                ui.close();
                            }
                        }
                        pick
                    },
                );
                design_to = picked.flatten().filter(|ms| *ms != t.design_ms);
                let snap_why = match t.drive {
                    Drive::Time => why,
                    Drive::Scroll { .. } => {
                        "Keys snap to whole pixels while the timeline follows the scroll"
                    }
                    Drive::View(_) => "Keys snap to whole percent while the timeline plays in view",
                };
                let snaps = [(Snap::Fps60, "60 fps"), (Snap::Fps30, "30 fps"), (Snap::Off, "No snap")];
                let fps = snaps.iter().find(|s| s.0 == t.snap).map_or("No snap", |s| s.1);
                let picked = header_menu(
                    ui,
                    "motion-fps",
                    face(fps),
                    "The frame grid keys and the playhead snap to",
                    editable && !scrolled,
                    snap_why,
                    |ui| {
                        ui.set_width(ui::menu_width(ui.ctx(), snaps.iter().map(|s| s.1), false));
                        let mut pick = None;
                        for (s, l) in snaps {
                            let row = ui::MenuRow::new("", l).selected(s == t.snap);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                pick = Some(s);
                                ui.close();
                            }
                        }
                        pick
                    },
                );
                if let Some(s) = picked.flatten().filter(|s| *s != t.snap) {
                    set = Some(Timeline { snap: s, ..t });
                }
                if let Some((next, name)) = self.scroller_menu(ui, &t, editable, why) {
                    set = Some(next);
                    step = name;
                }
            });
        });
        let Some(owner) = scope.filter(|_| theirs.is_none()) else {
            return;
        };
        if let Some(to) = design_to {
            match super::retime_design(&self.session.doc, &self.session.resolved, owner, to) {
                Ok(tx) => {
                    self.session.name_step("Move design time", icon::KEYFRAME);
                    self.commit_edit(tx);
                }
                Err(why) => self.session.info(why),
            }
        } else if let Some(next) = set
            && next.check().is_ok()
        {
            match super::timeline_change(&self.session.doc, &self.session.resolved, owner, next) {
                Ok(tx) => {
                    self.session.name_step(step, icon::KEYFRAME);
                    self.commit_edit(tx);
                }
                Err(why) => self.session.info(why),
            }
        }
    }

    /// The *Plays* menu: when the timeline starts over time, under an *Over
    /// time* eyebrow, then *With the scroll* and *In view*, each dimmed with its
    /// reason where it cannot apply. Answers a new timeline and its step's name.
    fn plays_menu(
        &self,
        ui: &mut egui::Ui,
        t: &Timeline,
        editable: bool,
        why: &str,
    ) -> Option<(Timeline, &'static str)> {
        let doc = &self.session.doc;
        let owner = self.session.motion.scope?;
        let main = doc.get(owner).is_some_and(|n| n.component());
        let frames = keying::scrolling_frames_in(doc, owner);
        let overflow = screen_overflow(doc, owner);
        let can_scroll = main || !frames.is_empty() || overflow > 0.0;
        let face = match t.drive {
            Drive::Time => t.start.label(),
            Drive::Scroll { .. } => "With the scroll",
            Drive::View(_) => "In view",
        };
        let mut out = None;
        // What only a main's timeline may do is noted so.
        let mains = "a main's";
        let starts = Start::ALL.map(|s| (s, if s == Start::InView { mains } else { "" }));
        header_menu(
            ui,
            "motion-plays",
            self::face(face),
            "What the timeline follows: time from the move that shows the screen or from when \
             each use enters the view, the scroll, or each use's way through the view",
            editable,
            why,
            |ui| {
                let rows = starts
                    .iter()
                    .map(|(s, note)| (s.label(), *note))
                    .chain([("With the scroll", ""), ("In view", mains)]);
                ui.set_width(ui::menu_noted_width(ui.ctx(), rows, false));
                ui::menu_eyebrow(ui, "Over time");
                for (s, note) in starts {
                    let on = t.drive.is_time() && s == t.start;
                    let can = main || s != Start::InView;
                    let row = ui::MenuRow::new("", s.label())
                        .selected(on)
                        .note(note)
                        .enabled(can);
                    let resp = ui::menu_row(ui, row, ui::MENU_ROW_H);
                    let resp = match can {
                        true => resp,
                        false => resp.on_hover_text(
                            "Each use of a component starts as it scrolls into view. Make this \
                             a component to use it",
                        ),
                    };
                    if resp.clicked() && can && !on {
                        let step = match t.drive.is_time() {
                            true => "Change timeline",
                            false => "Timeline plays over time",
                        };
                        out = Some((
                            Timeline {
                                start: s,
                                drive: Drive::Time,
                                ..*t
                            },
                            step,
                        ));
                        ui.close();
                    }
                }
                ui::menu_sep(ui);
                let on = matches!(t.drive, Drive::Scroll { .. });
                let row = ui::MenuRow::new("", "With the scroll")
                    .selected(on)
                    .enabled(can_scroll);
                // A dimmed row's response stays enabled: its reason is a hover text.
                let resp = ui::menu_row(ui, row, ui::MENU_ROW_H);
                let resp = match can_scroll {
                    true => resp,
                    false => resp.on_hover_text("Nothing on this screen scrolls"),
                };
                if resp.clicked() && can_scroll && !on {
                    // The screen's own scroll when it overflows its device,
                    // else its first scrolling frame; 0 to what overflows, or
                    // 0 to 600 when nothing does.
                    let frame = match (main, overflow > 0.0) {
                        (false, false) => frames.first().copied(),
                        _ => None,
                    };
                    let to = if overflow > 0.0 {
                        overflow.round()
                    } else {
                        600.0
                    };
                    out = Some((
                        Timeline {
                            drive: Drive::Scroll {
                                frame,
                                from: 0.0,
                                to,
                            },
                            ..*t
                        },
                        "Timeline plays with the scroll",
                    ));
                    ui.close();
                }
                let on = matches!(t.drive, Drive::View(_));
                let row = ui::MenuRow::new("", "In view")
                    .selected(on)
                    .note("a main's")
                    .enabled(main);
                let resp = ui::menu_row(ui, row, ui::MENU_ROW_H);
                let resp = match main {
                    true => resp,
                    false => resp.on_hover_text(
                        "In view follows each use of a component as it scrolls past. Make \
                         this a component to use it",
                    ),
                };
                if resp.clicked() && main && !on {
                    out = Some((
                        Timeline {
                            drive: Drive::View(ViewRange::Enter),
                            ..*t
                        },
                        "Timeline plays in view",
                    ));
                    ui.close();
                }
            },
        );
        out
    }

    /// Under a scroll drive, the menu of what the timeline follows: the
    /// nearest scroller or the scrolling frames inside the scope. Nothing over
    /// time or in view. Answers a new timeline and its step's name.
    fn scroller_menu(
        &self,
        ui: &mut egui::Ui,
        t: &Timeline,
        editable: bool,
        why: &str,
    ) -> Option<(Timeline, &'static str)> {
        let Drive::Scroll { frame, from, to } = t.drive else {
            return None;
        };
        let doc = &self.session.doc;
        let owner = self.session.motion.scope?;
        let main = doc.get(owner).is_some_and(|n| n.component());
        let frames = keying::scrolling_frames_in(doc, owner);
        let own = match main {
            true => "Nearest scroller".to_string(),
            false => crate::private::layer(doc, owner).into_owned(),
        };
        let shown = match frame {
            Some(f) if doc.get(f).is_some() => crate::private::layer(doc, f).into_owned(),
            Some(_) => "Missing layer".into(),
            None => own.clone(),
        };
        let options: Vec<(Option<NodeId>, String)> = std::iter::once((None, own))
            .chain(
                frames
                    .iter()
                    .map(|f| (Some(*f), crate::private::layer(doc, *f).into_owned())),
            )
            .collect();
        header_menu(
            ui,
            "motion-scroller",
            face(&shown),
            "The scroll the timeline follows",
            editable,
            why,
            |ui| {
                ui.set_width(ui::menu_width(
                    ui.ctx(),
                    options.iter().map(|o| o.1.as_str()),
                    false,
                ));
                let mut out = None;
                for (o, label) in &options {
                    let row = ui::MenuRow::new("", label).selected(*o == frame);
                    if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                        if *o != frame {
                            out = Some((
                                Timeline {
                                    drive: Drive::Scroll {
                                        frame: *o,
                                        from,
                                        to,
                                    },
                                    ..*t
                                },
                                "Timeline scroller",
                            ));
                        }
                        ui.close();
                    }
                }
                out
            },
        )
        .flatten()
    }

    /// The menu after the playhead: over time the length, a field over the
    /// presets; under a scroll the range, *From* and *To* in px; in view, which
    /// stretch of the view. Answers a new timeline and its step's name.
    fn length_menu(
        &mut self,
        ui: &mut egui::Ui,
        t: &Timeline,
        editable: bool,
        why: &str,
    ) -> Option<(Timeline, &'static str)> {
        match t.drive {
            Drive::Time => {
                let tip = "How long the timeline runs";
                let len_face = face(&seconds(f64::from(t.length_ms))).monospace();
                header_menu(ui, "motion-length", len_face, tip, editable, why, |ui| {
                    ui.set_width(LENGTH_MENU_W);
                    let held = egui::Id::unique("motion-length-held");
                    let mut len = scrub_held(ui, held, f64::from(t.length_ms) / 1000.0);
                    let resp = ui::value_field_suffixed(
                        ui,
                        egui::vec2(ui.available_width(), ui::MENU_ROW_H),
                        ui::Prefix::Label("Length"),
                        Some(ui::Suffix {
                            text: "s",
                            clickable: false,
                            tooltip: "",
                        }),
                        &mut len,
                        // Whole seconds under the hand; a fraction is typed.
                        ui::Scrub::whole(0.1).range(0.001..=600.0),
                        |d| d.custom_formatter(ui::number(2)),
                    )
                    .0
                    .on_hover_text(tip);
                    if resp.dragged() {
                        len = len.max(1.0);
                    }
                    self.hold_scrub(ui, held, &resp, len);
                    let typed = (len * 1000.0).round().clamp(1.0, 600_000.0) as u32;
                    let mut to = (typed != t.length_ms && !ui::engaged(&resp)).then_some(typed);
                    ui.add_space(3.0);
                    for s in LENGTH_PRESETS {
                        let ms = s * 1000;
                        let label = format!("{s} s");
                        let row = ui::MenuRow::new("", &label).selected(ms == t.length_ms);
                        if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                            to = (ms != t.length_ms).then_some(ms);
                            ui.close();
                        }
                    }
                    to.map(|ms| {
                        (
                            Timeline {
                                length_ms: ms,
                                design_ms: t.design_ms.min(ms),
                                ..*t
                            },
                            "Change timeline",
                        )
                    })
                })
                .flatten()
            }
            Drive::Scroll { frame, from, to } => {
                let range = face(&format!("{from} – {to} px")).monospace();
                let tip = "The stretch of scroll the timeline spans; the keys stretch over it";
                header_menu(ui, "motion-range", range, tip, editable, why, |ui| {
                    ui.set_width(LENGTH_MENU_W);
                    let held = ["From", "To"].map(|l| egui::Id::unique(("motion-range-held", l)));
                    let mut ends = [scrub_held(ui, held[0], from), scrub_held(ui, held[1], to)];
                    // Either end held: a scrub of one keeps the other's row from committing it.
                    let mut engaged = false;
                    for (i, label) in ["From", "To"].into_iter().enumerate() {
                        let resp = ui::value_field_suffixed(
                            ui,
                            egui::vec2(ui.available_width(), ui::MENU_ROW_H),
                            ui::Prefix::Label(label),
                            Some(ui::Suffix {
                                text: "px",
                                clickable: false,
                                tooltip: "",
                            }),
                            &mut ends[i],
                            ui::Scrub::fine(1.0, 0).range(0.0..=100_000.0),
                            |d| d.custom_formatter(ui::number(0)),
                        )
                        .0
                        .on_hover_text(match i {
                            0 => "Where on the scroll the timeline starts",
                            _ => "Where on the scroll the timeline ends; the keys stretch over the range",
                        });
                        self.hold_scrub(ui, held[i], &resp, ends[i]);
                        engaged |= ui::engaged(&resp);
                    }
                    let [f, to2] = ends.map(f64::round);
                    ((f, to2) != (from, to) && to2 > f && !engaged).then_some((
                        Timeline {
                            drive: Drive::Scroll {
                                frame,
                                from: f,
                                to: to2,
                            },
                            ..*t
                        },
                        "Timeline range",
                    ))
                })
                .flatten()
            }
            Drive::View(range) => {
                let tip = "Which stretch of each use's way through the view the timeline spans";
                header_menu(
                    ui,
                    "motion-view",
                    face(range.label()),
                    tip,
                    editable,
                    why,
                    |ui| {
                        ui.set_width(ui::menu_width(
                            ui.ctx(),
                            ViewRange::ALL.iter().map(|r| r.label()),
                            false,
                        ));
                        let mut out = None;
                        for r in ViewRange::ALL {
                            let row = ui::MenuRow::new("", r.label()).selected(r == range);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                                if r != range {
                                    out = Some((
                                        Timeline {
                                            drive: Drive::View(r),
                                            ..*t
                                        },
                                        "Timeline range",
                                    ));
                                }
                                ui.close();
                            }
                        }
                        out
                    },
                )
                .flatten()
            }
        }
    }

    /// The names column and the lanes, under the header.
    fn timeline_body(&mut self, ui: &mut egui::Ui) {
        let Some(owner) = self.session.motion.scope else {
            // At the names' inset, a row's height down, as a list's empty note.
            let inset = (ui::CARD_MARGIN_X + NAME_LEAD) as i8;
            let gap = ((ui::MENU_ROW_H - ui::SMALL_PT) / 2.0).round() as i8;
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: inset,
                    right: inset,
                    top: gap,
                    bottom: 0,
                })
                .show(ui, |ui| {
                    ui::empty_note(
                        ui,
                        "Select a layer in a top-level frame or a main component to see its timeline",
                    );
                });
            return;
        };
        let t = self.motion_timeline().unwrap_or_default();
        // An instance's view of its main's timeline: its tracks follow the main's.
        let inside = !keying::is_owner(&self.session.doc, owner);
        let rows = self.timeline_rows(owner);
        let area = ui.available_rect_before_wrap();
        let lanes =
            egui::Rect::from_min_max(egui::pos2(area.left() + NAMES_W, area.top()), area.max);
        let ruler = egui::Rect::from_min_size(lanes.min, egui::vec2(lanes.width(), RULER_H));
        let len = f64::from(t.length_ms.max(1));
        let ruler_font = egui::FontId::monospace(ui::CAPTION_PT);
        // The ruler's and the playhead's, over the whole body; the rows' is `painter`.
        let top = ui.painter_at(area);
        // Room past the end for the last mark's label, which starts after its tick.
        let tail = top
            .layout_no_wrap(place(&t, len), ruler_font.clone(), theme::text::faint())
            .size()
            .x
            + RULER_LABEL_DX;
        let lane_w = (lanes.width() - 2.0 * KEY_R - ui::CARD_MARGIN_X - tail).max(1.0);
        let x0 = lanes.left() + KEY_R + 4.0;
        let x_of = move |ms: f64| x0 + (ms / len) as f32 * lane_w;
        let ms_of = move |x: f32| (f64::from((x - x0) / lane_w) * len).clamp(0.0, len);
        // The rows scroll under the ruler, by the wheel, with no bar.
        let view = egui::Rect::from_min_max(egui::pos2(area.left(), ruler.bottom()), area.max);
        let row_h = ui::MENU_ROW_H;
        let reach = (rows.len() as f32 * row_h - view.height()).max(0.0);
        let mut scroll = self.session.motion.scroll;
        if ui.rect_contains_pointer(view) {
            scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        let scroll = scroll.clamp(0.0, reach);
        self.session.motion.scroll = scroll;
        let painter = ui.painter_at(view);

        // The ruler, at round numbers of what the timeline follows: seconds,
        // px of the scroller's offset, or percent of the view range.
        top.rect_filled(ruler, 0, color::panel());
        let marks: Vec<f64> = match t.drive {
            mastik_core::motion::Drive::Time => {
                let step = nice_step(len);
                (0..)
                    .map(|i| f64::from(i) * step)
                    .take_while(|ms| *ms <= len + 0.5)
                    .collect()
            }
            mastik_core::motion::Drive::Scroll { from, to, .. } => {
                let span = (to - from).max(1.0);
                let step = [
                    10.0, 25.0, 50.0, 100.0, 200.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0,
                ]
                .into_iter()
                .find(|s| span / s <= 12.0)
                .unwrap_or(10_000.0);
                let first = (from / step).ceil() * step;
                (0..)
                    .map(|i| first + f64::from(i) * step)
                    .take_while(|p| *p <= to + 0.5)
                    .map(|p| (p - from) / span * len)
                    .collect()
            }
            mastik_core::motion::Drive::View(_) => {
                (0..=10).map(|i| f64::from(i) / 10.0 * len).collect()
            }
        };
        for ms in marks {
            let x = x_of(ms);
            top.line_segment(
                [
                    egui::pos2(x, ruler.bottom() - 5.0),
                    egui::pos2(x, ruler.bottom()),
                ],
                egui::Stroke::new(1.0, color::divider()),
            );
            top.text(
                egui::pos2(x + RULER_LABEL_DX, ruler.center().y - 2.0),
                egui::Align2::LEFT_CENTER,
                place(&t, ms),
                ruler_font.clone(),
                theme::text::faint(),
            );
        }

        // Rows: names on the left, lanes on the right, clipped under the ruler,
        // their widgets too, so a row scrolled under it takes no click.
        let clip = ui.clip_rect();
        ui.set_clip_rect(view.intersect(clip));
        let mut y = view.top() - scroll;
        let at = self.session.motion.playhead;
        let mut act: Option<LaneAct> = None;
        let mut key_rects: Vec<KeyHit> = Vec::new();
        let mut bars: Vec<(egui::Rect, NodeId)> = Vec::new();
        let doc = &self.session.doc;
        let picked = self.session.selection.ids().to_vec();
        let selected_keys = self.session.motion.selected.clone();
        for (i, row) in rows.iter().enumerate() {
            if y > area.bottom() {
                break;
            }
            let band = egui::Rect::from_min_size(
                egui::pos2(area.left(), y),
                egui::vec2(area.width(), row_h),
            );
            if band.bottom() <= view.top() {
                y += row_h;
                continue;
            }
            let (id, depth) = match *row {
                Row::Layer { id, depth } | Row::Track { id, depth, .. } => (id, depth),
            };
            let Some(n) = doc.get(id) else { continue };
            // The names column selects the row's layer, as the layers tree does;
            // taken before the caret, the key and the slot, which win over it.
            let names = egui::Rect::from_min_max(
                band.min,
                egui::pos2(area.left() + NAMES_W, band.bottom()),
            );
            let row_r = ui.interact(
                names,
                ui.scope_id().with(("motion-row", i)),
                egui::Sense::click(),
            );
            if row_r.clicked() {
                let add = ui.input(|i| i.modifiers.shift || i.modifiers.command);
                act = Some(LaneAct::Select(id, add));
            }
            let lit = matches!(row, Row::Layer { .. }) && picked.contains(&id);
            // The pointer over the names, the row's key button included, which
            // takes the hover from `row_r`; never while something is dragged.
            let hot = ui.rect_contains_pointer(names) && ui.ctx().dragged_id().is_none();
            if lit || hot {
                ui::list_row_ground(&painter, band, lit, hot);
            }
            let name_x = area.left() + ui::CARD_MARGIN_X + depth as f32 * INDENT;
            match *row {
                Row::Layer { id, .. } => {
                    // Any layer opens, so a property with no track keys from its row.
                    let has = keying::keyable(doc, id, Property::Opacity).is_ok()
                        || !n.tracks().is_empty();
                    if has {
                        let open = self.session.motion.open.contains(&id);
                        let caret = egui::Rect::from_center_size(
                            egui::pos2(name_x - 6.0, band.center().y),
                            egui::vec2(12.0, row_h),
                        );
                        painter.text(
                            caret.center(),
                            egui::Align2::CENTER_CENTER,
                            if open {
                                icon::CARET_DOWN
                            } else {
                                icon::CARET_RIGHT
                            },
                            theme::icon_font(ui::FOLD_CARET_PT),
                            theme::text::muted(),
                        );
                        if ui
                            .interact(
                                caret,
                                ui.scope_id().with(("motion-open", id)),
                                egui::Sense::click(),
                            )
                            .clicked()
                        {
                            act = Some(LaneAct::Toggle(id));
                        }
                    }
                    // Cut at the names column, so a long name never runs into the lanes.
                    let x = name_x + NAME_LEAD;
                    let (name, _) = ui::cut_line(
                        &painter,
                        n.name(),
                        egui::FontId::proportional(ui::SMALL_PT),
                        theme::text::strong(),
                        area.left() + NAMES_W - ui::CARD_MARGIN_X - x,
                    );
                    let at = egui::pos2(x, band.center().y - name.size().y / 2.0);
                    painter.galley(at, name, theme::text::strong());
                    // The layer's summary: a diamond at each time any track keys,
                    // which picks every key there, lit while all of them are picked.
                    let bp = keying::by_parent_in(doc, id, owner);
                    let mut times: std::collections::BTreeMap<u32, Vec<KeyRef>> =
                        std::collections::BTreeMap::new();
                    for tr in n.tracks().iter().filter(|t| t.by_parent == bp) {
                        for k in &tr.keys {
                            times.entry(k.ms).or_default().push(KeyRef {
                                node: id,
                                track: tr.id,
                                ms: k.ms,
                            });
                        }
                    }
                    for (ms, keys) in times {
                        // At the end for a key past the length, as a track's key is.
                        let c = egui::pos2(x_of(f64::from(ms.min(t.length_ms))), band.center().y);
                        let on = keys.iter().all(|k| selected_keys.contains(k));
                        let ink = match on {
                            true => color::accent(),
                            false => theme::text::muted(),
                        };
                        ui::diamond(&painter, c, KEY_R - 1.0, true, ink);
                        if view.contains(c) {
                            key_rects.push(KeyHit {
                                rect: egui::Rect::from_center_size(
                                    c,
                                    egui::vec2(KEY_REACH * 2.0, row_h),
                                ),
                                keys,
                                summary: true,
                            });
                        }
                    }
                    // A nested instance plays its main's timeline on its own clock.
                    if id != owner && mastik_core::component::instance_root(doc, id) == Some(id) {
                        bars.extend(self.instance_bar(&painter, band, x0, lane_w, len, id));
                    }
                }
                Row::Track {
                    id,
                    track,
                    property,
                    ..
                } => {
                    let tr = track.and_then(|t| n.tracks().iter().find(|x| x.id == t));
                    // A position reads as the X and Y fields do: the place drawn at
                    // the playhead, the design's and the offset's sum.
                    let place = match property {
                        Property::X | Property::Y => self.drawn_corner(id),
                        _ => None,
                    };
                    let value = match (property, place) {
                        (Property::X, Some(p)) => format!("{:.1}", p.x),
                        (Property::Y, Some(p)) => format!("{:.1}", p.y),
                        _ => super::value_at(doc, owner, id, property, at)
                            .map(|v| value_text(property, v))
                            .unwrap_or_default(),
                    };
                    // On a copy, a track follows its main's, overrides it, or is
                    // the instance's own.
                    let state = tr.and_then(|t| super::track_state(doc, id, t.id));
                    let value_r = painter.text(
                        egui::pos2(area.left() + NAMES_W - 26.0, band.center().y),
                        egui::Align2::RIGHT_CENTER,
                        value,
                        egui::FontId::monospace(ui::CAPTION_PT),
                        theme::text::muted(),
                    );
                    // Cut short of the override slot and the value, which it
                    // would otherwise run under.
                    let ink = match (tr, state) {
                        (Some(_), Some(ItemState::Follows)) => theme::text::muted(),
                        (Some(_), _) => color::accent_200(),
                        (None, _) if inside => theme::text::faint(),
                        (None, _) => theme::text::muted(),
                    };
                    let x = name_x + NAME_LEAD;
                    let room = value_r.left() - 8.0 - crate::panels::ITEM_SLOT_W - x;
                    let (name, _) = ui::cut_line(
                        &painter,
                        &super::property_name(doc, id, property),
                        egui::FontId::proportional(ui::SMALL_PT),
                        ink,
                        room,
                    );
                    let name_r = egui::Rect::from_min_size(
                        egui::pos2(x, band.center().y - name.size().y / 2.0),
                        name.size(),
                    );
                    painter.galley(name_r.min, name, ink);
                    // An overridden track's mark, else an overridden instance
                    // field's, as the field's beside its label: the shared item
                    // slot, a dot with ↺ under the pointer, or the instance's own.
                    let reset = match (state, tr) {
                        (Some(ItemState::Overridden), Some(t)) => {
                            super::reset_track(doc, &self.session.resolved, owner, id, t.id)
                                .map(|tx| ("Track overridden — reset to main".to_string(), tx))
                        }
                        _ => self.track_reset(id, property),
                    };
                    let slot_state = match (&reset, state) {
                        (Some(_), _) => Some(ItemState::Overridden),
                        (None, Some(ItemState::Local)) if inside => Some(ItemState::Local),
                        _ => None,
                    };
                    if let Some(slot_state) = slot_state {
                        let slot = egui::Rect::from_min_size(
                            egui::pos2(name_r.right() + 1.0, band.top()),
                            egui::vec2(crate::panels::ITEM_SLOT_W, row_h),
                        );
                        let hot = ui.rect_contains_pointer(band);
                        let tip = reset.as_ref().map_or("", |(tip, _)| tip.as_str());
                        // A push from the menu reaches the reset door as a request.
                        let asked = ui
                            .scope_builder(
                                egui::UiBuilder::new()
                                    .id_salt(("motion-row-slot", id, property))
                                    .max_rect(slot)
                                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                                |ui| crate::panels::item_slot_menu_tipped(ui, slot_state, hot, tip),
                            )
                            .inner;
                        if let (Some(_), Some((_, tx))) = (asked, reset) {
                            act = Some(LaneAct::Reset(tx));
                        }
                    }
                    // The row's key, as a field's: hollow to add one at the
                    // playhead, filled to remove the one there.
                    let at_key = tr.is_some_and(|t| t.key_at(at.round() as u32).is_some());
                    let button = egui::Rect::from_center_size(
                        egui::pos2(area.left() + NAMES_W - 13.0, band.center().y),
                        egui::vec2(ui::KEY_SLOT_W, row_h),
                    );
                    let mark = match tr {
                        Some(_) => ui::KeyMark::Keyed { at_key },
                        None => ui::KeyMark::Free,
                    };
                    let key_id = ui.scope_id().with(("motion-row-key", id, property));
                    if ui::key_button(ui, button, mark, key_id) {
                        act = Some(LaneAct::Key(id, property));
                    }
                    let Some(tr) = tr else {
                        y += row_h;
                        continue;
                    };
                    let track = tr.id;
                    // Segments, each drawn as its ease: solid for a curve, a lower
                    // line for steps, dashed for a spring over its settle time, cut
                    // at the next key.
                    let mid = band.center().y;
                    for w in tr.keys.windows(2) {
                        let (a, b) = (w[0], w[1]);
                        let (xa, xb) = (x_of(f64::from(a.ms)), x_of(f64::from(b.ms)));
                        let ink = color::text_a(70);
                        match a.ease {
                            Ease::Spring { .. } => {
                                let settle = mastik_play::motion::settle_ms(&a.ease).unwrap_or(0.0);
                                let end = (f64::from(a.ms) + settle).min(f64::from(b.ms));
                                let xe = x_of(end);
                                let dashes = egui::Shape::dashed_line(
                                    &[egui::pos2(xa, mid), egui::pos2(xe, mid)],
                                    egui::Stroke::new(1.0, ink),
                                    3.0,
                                    2.0,
                                );
                                painter.extend(dashes);
                                if f64::from(a.ms) + settle > f64::from(b.ms) {
                                    // Cut at the next key: a tick marks it.
                                    painter.line_segment(
                                        [
                                            egui::pos2(xb - 3.0, mid - 4.0),
                                            egui::pos2(xb - 3.0, mid + 4.0),
                                        ],
                                        egui::Stroke::new(1.0, color::warn()),
                                    );
                                }
                            }
                            Ease::Steps { .. } => {
                                painter.line_segment(
                                    [egui::pos2(xa, mid + 3.0), egui::pos2(xb, mid + 3.0)],
                                    egui::Stroke::new(1.0, ink),
                                );
                            }
                            Ease::Curve(_) => {
                                painter.line_segment(
                                    [egui::pos2(xa, mid), egui::pos2(xb, mid)],
                                    egui::Stroke::new(1.0, ink),
                                );
                            }
                        }
                    }
                    // A variant's design is what a switch to it morphs onto, so its
                    // first key should match that design; one that does not is warned.
                    let stray = mastik_core::variant::set_of(doc, owner).is_some()
                        && tr.keys.iter().min_by_key(|k| k.ms).is_some_and(|k| {
                            keying::design_value(n, property)
                                .is_some_and(|d| !same_value(d, k.value))
                        });
                    let first_ms = tr.keys.iter().map(|k| k.ms).min();
                    for k in &tr.keys {
                        let past = k.ms > t.length_ms;
                        let stray = stray && Some(k.ms) == first_ms;
                        let c = egui::pos2(x_of(f64::from(k.ms.min(t.length_ms))), mid);
                        let key = KeyRef {
                            node: id,
                            track,
                            ms: k.ms,
                        };
                        let on = selected_keys.contains(&key);
                        let ink = match (past || stray, on) {
                            (true, _) => color::warn(),
                            (_, true) => color::accent(),
                            _ => theme::text::strong(),
                        };
                        ui::diamond(&painter, c, KEY_R, !past, ink);
                        // A key scrolled under the ruler is not there to pick.
                        if view.contains(c) {
                            key_rects.push(KeyHit {
                                rect: egui::Rect::from_center_size(
                                    c,
                                    egui::vec2(KEY_REACH * 2.0, row_h),
                                ),
                                keys: vec![key],
                                summary: false,
                            });
                        }
                    }
                }
            }
            y += row_h;
        }
        ui.set_clip_rect(clip);
        ui::scroll_fade_top(ui, view, scroll, color::panel());

        // The design time, and the end of the timeline.
        let dx = x_of(f64::from(t.design_ms));
        top.line_segment(
            [
                egui::pos2(dx, ruler.bottom()),
                egui::pos2(dx, area.bottom()),
            ],
            egui::Stroke::new(1.0, color::text_a(40)),
        );
        // The playhead, its head in the ruler.
        let px = x_of(at);
        top.line_segment(
            [egui::pos2(px, ruler.top()), egui::pos2(px, area.bottom())],
            egui::Stroke::new(1.0, color::accent()),
        );
        ui::diamond(
            &top,
            egui::pos2(px, ruler.top() + 6.0),
            5.0,
            true,
            color::accent(),
        );

        // Input over the lanes: a key's press picks or drags it; elsewhere a click
        // or drag scrubs, and a drag under Shift (adding) or the command key draws
        // a box of keys.
        let resp = ui.interact(
            lanes,
            ui.scope_id().with("motion-lanes"),
            egui::Sense::click_and_drag(),
        );
        let (shift, command, alt) =
            ui.input(|i| (i.modifiers.shift, i.modifiers.command, i.modifiers.alt));
        let pointer = resp.interact_pointer_pos();
        // A drag starts where the button went down, not where it has moved to by
        // the time egui calls it a drag, which can be off a small key.
        let origin = ui.input(|i| i.pointer.press_origin());
        let on_key = |p: egui::Pos2| key_hit(&key_rects, p);
        let all_on = |h: &KeyHit| h.keys.iter().all(|k| selected_keys.contains(k));
        let drag_id = ui.scope_id().with("motion-key-drag");
        let box_id = ui.scope_id().with("motion-key-box");
        // A double-click on an instance's bar goes to its main, whose keys these are;
        // the bar says so under the pointer.
        if resp.hovered()
            && let Some(p) = pointer
            && on_key(p).is_none()
            && let Some((_, main)) = bars.iter().find(|(r, _)| r.contains(p))
        {
            let name = crate::private::layer(&self.session.doc, *main);
            resp.clone()
                .on_hover_text(format!("Double-click to open {name}'s timeline"));
        }
        if ui::double_clicked(ui, &resp)
            && let Some(p) = pointer
            && let Some((_, main)) = bars.iter().find(|(r, _)| r.contains(p))
        {
            act = Some(LaneAct::GoMain(*main));
        }
        if resp.drag_started()
            && let Some(p) = origin.or(pointer)
        {
            if let Some(hit) = on_key(p).filter(|_| !command) {
                if !all_on(hit) {
                    act = Some(LaneAct::Pick(hit.clone(), shift, false));
                }
                // A key past the length is drawn at the end; the drag counts from
                // its stored time, so the pointer takes it where it points.
                let excess = hit
                    .keys
                    .first()
                    .map_or(0, |k| k.ms.saturating_sub(t.length_ms));
                ui.data_mut(|d| {
                    d.insert_temp(
                        drag_id,
                        KeyDrag {
                            from_ms: ms_of(p.x) + f64::from(excess),
                            delta: 0,
                            copy: alt,
                        },
                    );
                });
            } else if shift || command {
                ui.data_mut(|d| d.insert_temp(box_id, (p, shift)));
            }
        }
        let dragging = ui.data(|d| d.get_temp::<KeyDrag>(drag_id));
        let boxing = ui.data(|d| d.get_temp::<(egui::Pos2, bool)>(box_id));
        if let (Some(mut drag), Some(p)) = (dragging.clone(), pointer) {
            let raw = ms_of(p.x) - drag.from_ms;
            drag.delta = match grid_ms(&t) {
                Some(f) => ((raw / f).round() * f).round() as i64,
                None => raw.round() as i64,
            };
            ui.data_mut(|d| d.insert_temp(drag_id, drag.clone()));
            // The keys' new places, as ghosts, stopped as the group stops.
            let delta = super::group_delta(&self.session.motion.selected, drag.delta, t.length_ms);
            for h in key_rects.iter().filter(|h| all_on(h)) {
                let ms = h.keys.first().map_or(0, |k| k.ms);
                let x = x_of((f64::from(ms) + delta as f64).clamp(0.0, f64::from(t.length_ms)));
                let r = match h.summary {
                    true => KEY_R - 1.0,
                    false => KEY_R,
                };
                ui::diamond(
                    &painter,
                    egui::pos2(x, h.rect.center().y),
                    r,
                    false,
                    color::accent(),
                );
            }
        }
        if let (Some((from, _)), Some(p)) = (boxing, pointer) {
            let r = egui::Rect::from_two_pos(from, p);
            painter.rect_stroke(
                r,
                0,
                egui::Stroke::new(1.0, color::accent()),
                egui::StrokeKind::Inside,
            );
        }
        // A key drag or box is a gesture in flight: held where the cancel finds
        // it, since egui drops its drag on `Escape` before the app reads the
        // press. One the cancel took lands nothing on release.
        let live = dragging.is_some() || boxing.is_some();
        if live && resp.dragged() && !self.gesture_cancelled {
            self.in_flight.held_scrub = Some(drag_id);
        }
        let called_off = live && resp.drag_stopped() && self.in_flight.held_scrub != Some(drag_id);
        if self.in_flight.held_scrub == Some(drag_id) && !resp.dragged() {
            self.in_flight.held_scrub = None;
        }
        if called_off {
            ui.data_mut(|d| {
                d.remove::<KeyDrag>(drag_id);
                d.remove::<(egui::Pos2, bool)>(box_id);
            });
        } else if resp.drag_stopped() {
            if let Some(drag) = dragging {
                ui.data_mut(|d| d.remove::<KeyDrag>(drag_id));
                act = Some(LaneAct::Drag(drag.delta, drag.copy));
            } else if let (Some((from, add)), Some(p)) = (boxing, pointer) {
                ui.data_mut(|d| d.remove::<(egui::Pos2, bool)>(box_id));
                let r = egui::Rect::from_two_pos(from, p);
                let mut keys: Vec<KeyRef> = Vec::new();
                for h in key_rects.iter().filter(|h| r.contains(h.rect.center())) {
                    for k in &h.keys {
                        if !keys.contains(k) {
                            keys.push(*k);
                        }
                    }
                }
                act = Some(LaneAct::Box(keys, add));
            }
        } else if dragging.is_none()
            && boxing.is_none()
            && (resp.clicked() || resp.dragged())
            && let Some(p) = pointer
            // A click on an instance's read-only bar is half of the double-click
            // that goes to its main, never a scrub; a drag over it still scrubs,
            // and a click on a diamond drawn over it still picks.
            && !(resp.clicked() && on_key(p).is_none() && bars.iter().any(|(r, _)| r.contains(p)))
            && !matches!(act, Some(LaneAct::GoMain(_)))
        {
            match (resp.clicked(), on_key(p)) {
                (true, Some(hit)) => act = Some(LaneAct::Pick(hit.clone(), shift, true)),
                _ => {
                    // Snapped to a key within reach, else to the fps grid.
                    let near = key_rects
                        .iter()
                        .filter_map(|h| Some((h.rect.center().x, h.keys.first()?.ms)))
                        .filter(|(x, _)| (x - p.x).abs() <= SNAP_PX)
                        .min_by(|a, b| (a.0 - p.x).abs().total_cmp(&(b.0 - p.x).abs()));
                    let ms = match near {
                        Some((_, ms)) => f64::from(ms),
                        // A whole px or percent away from time, else the fps grid.
                        None => match (t.drive.is_time(), grid_ms(&t)) {
                            (false, Some(g)) => ((ms_of(p.x) / g).round() * g).min(len),
                            _ => f64::from(t.snap.snap(ms_of(p.x))),
                        },
                    };
                    act = Some(LaneAct::Scrub(ms));
                }
            }
        }
        match act {
            Some(LaneAct::Scrub(ms)) => {
                self.motion_seek(ms);
                if !shift {
                    self.session.motion.selected.clear();
                }
            }
            Some(LaneAct::Pick(hit, add, click)) => {
                let m = &mut self.session.motion;
                let on = hit.keys.iter().all(|k| m.selected.contains(k));
                match (add, on) {
                    (true, true) => m.selected.retain(|x| !hit.keys.contains(x)),
                    (true, false) => {
                        for k in &hit.keys {
                            if !m.selected.contains(k) {
                                m.selected.push(*k);
                            }
                        }
                    }
                    (false, _) => m.selected = hit.keys.clone(),
                }
                // Only a plain click on a track's key opens the popover; picking
                // more with Shift, or a layer's keys, puts it away.
                m.popover = match (click, add, hit.summary, hit.keys.first()) {
                    (true, false, false, Some(k)) => Some((k.node, k.track)),
                    (true, ..) => None,
                    _ => m.popover,
                };
            }
            Some(LaneAct::Box(keys, add)) => {
                let m = &mut self.session.motion;
                match add {
                    true => {
                        for k in keys {
                            if !m.selected.contains(&k) {
                                m.selected.push(k);
                            }
                        }
                    }
                    false => m.selected = keys,
                }
                m.popover = None;
            }
            Some(LaneAct::Drag(delta, copy)) => self.motion_move_keys(delta, copy),
            Some(LaneAct::Key(id, property)) => self.motion_toggle_key(id, property),
            Some(LaneAct::Reset(tx)) => self.commit_reset(tx),
            Some(LaneAct::GoMain(main)) => self.select_main(main),
            Some(LaneAct::Select(id, true)) => self.session.selection.toggle(id),
            Some(LaneAct::Select(id, false)) => self.session.selection.set_one(id),
            Some(LaneAct::Toggle(id)) => {
                let open = &mut self.session.motion.open;
                match open.contains(&id) {
                    true => open.retain(|x| *x != id),
                    false => open.push(id),
                }
            }
            None => {}
        }
        // The key the popover hangs from: its track's picked key, else the first
        // picked key drawn; with none drawn (all scrolled away, or moved since
        // these rects) it closes.
        let m = &mut self.session.motion;
        let picked = |k: &KeyRef| m.selected.contains(k);
        let track_keys = || {
            key_rects
                .iter()
                .filter(|h| !h.summary)
                .filter_map(|h| Some((h.rect, *h.keys.first()?)))
        };
        m.popover_at = m.popover.and_then(|(node, track)| {
            track_keys()
                .find(|(_, k)| k.node == node && k.track == track && picked(k))
                .or_else(|| track_keys().find(|(_, k)| picked(k)))
                .map(|(r, _)| r)
        });
        if m.popover_at.is_none() {
            m.popover = None;
        }
        ui.allocate_rect(area, egui::Sense::hover());
    }

    /// Where `id`'s box corner is drawn at the playhead, as the Transform card's
    /// X and Y read it: the posed world transform over the box's corner.
    fn drawn_corner(&self, id: NodeId) -> Option<mastik_core::kurbo::Point> {
        let world = self.session.preview_world_transform(id)?;
        let b = self.session.preview_local_box(id)?;
        Some(world * mastik_core::kurbo::Point::new(b.x0, b.y0))
    }

    /// A nested instance's bar: its main's timeline, which it plays on its own
    /// clock, never its keys.
    fn instance_bar(
        &self,
        painter: &egui::Painter,
        band: egui::Rect,
        x0: f32,
        lane_w: f32,
        len: f64,
        id: NodeId,
    ) -> Option<(egui::Rect, NodeId)> {
        let doc = &self.session.doc;
        let main = mastik_core::component::main_of(doc, id);
        let main = main.filter(|m| keying::is_owner(doc, *m))?;
        let has = super::members(doc, main)
            .iter()
            .any(|(m, _)| doc.get(*m).is_some_and(|n| !n.tracks().is_empty()));
        if !has {
            return None;
        }
        let mt = keying::timeline_of(doc, main);
        let name = doc
            .get(main)
            .map(|n| n.name().to_string())
            .unwrap_or_default();
        // A main that follows the scroll or the view plays as the use scrolls,
        // never on this timeline's clock: a bar across the lane, no ticks.
        let follows = match mt.drive {
            Drive::Time => None,
            Drive::Scroll { .. } => Some("with the scroll".to_string()),
            Drive::View(r) => Some(format!("in view · {}", r.label().to_lowercase())),
        };
        if let Some(follows) = follows {
            let bar = egui::Rect::from_min_max(
                egui::pos2(x0, band.top() + 4.0),
                egui::pos2(x0 + lane_w, band.bottom() - 4.0),
            );
            painter.rect_filled(bar, 3, color::accent_a(30));
            bar_label(painter, bar, &format!("plays {name} · {follows}"));
            return Some((bar, main));
        }
        let clock = doc.get(id)?.clock().over(&mt);
        let late = mastik_core::list::stagger_of(doc, id);
        let (from, to, ticks) = instance_span(&clock, mt.length_ms, len, late);
        let x_of = |ms: f64| x0 + (ms.clamp(0.0, len) / len.max(1.0)) as f32 * lane_w;
        let bar = egui::Rect::from_min_max(
            egui::pos2(x_of(from), band.top() + 4.0),
            egui::pos2(x_of(to).max(x_of(from) + 2.0), band.bottom() - 4.0),
        );
        painter.rect_filled(bar, 3, color::accent_a(30));
        for at in ticks {
            let x = x_of(at);
            painter.line_segment(
                [egui::pos2(x, bar.top()), egui::pos2(x, bar.bottom())],
                egui::Stroke::new(1.0, color::accent_a(80)),
            );
        }
        let repeat = match clock.repeat {
            Repeat::Forever => " · forever".to_string(),
            Repeat::Times(n) => format!(" · {n} times"),
            Repeat::Hold => match super::instance_ms(doc, &self.session.resolved, id, 0.0) {
                Some(ms) => format!(" · held at {}", seconds(ms)),
                None => " · held at its design".to_string(),
            },
            Repeat::Once => String::new(),
        };
        let delay = match clock.delay_ms {
            0 => String::new(),
            d => format!(" · {d:+} ms"),
        };
        let speed = match clock.speed {
            s if (s - 1.0).abs() < 1e-9 => String::new(),
            s => format!(" · {}×", ui::number(2)(s, 0..=0)),
        };
        let label = format!(
            "plays {name} · {}{repeat}{delay}{speed}",
            seconds(f64::from(mt.length_ms))
        );
        bar_label(painter, bar, &label);
        Some((bar, main))
    }

    /// The rows the lanes show: every layer of the scope's timeline, nested, and
    /// under each opened one a row per track.
    fn timeline_rows(&self, owner: NodeId) -> Vec<Row> {
        let doc = &self.session.doc;
        let mut rows = Vec::new();
        for (id, depth) in super::members(doc, owner) {
            rows.push(Row::Layer { id, depth });
            if !self.session.motion.open.contains(&id) {
                continue;
            }
            // Every property the layer may key, its track's row or an empty one,
            // then any track whose field is gone, so it can still be cleared.
            let tracks = super::own_tracks(doc, owner, id);
            let mut props = doc.get(id).map(row_properties).unwrap_or_default();
            for t in &tracks {
                if !props.contains(&t.property) {
                    props.push(t.property);
                }
            }
            for property in props {
                let track = tracks.iter().find(|t| t.property == property).map(|t| t.id);
                if track.is_none() && keying::keyable(doc, id, property).is_err() {
                    continue;
                }
                rows.push(Row::Track {
                    id,
                    track,
                    property,
                    depth: depth + 1,
                });
            }
        }
        rows
    }
}

/// Where a nested instance's bar runs on a lane `len` ms long, as `timeline_at`
/// plays `clock` over its main's `length_ms`: from its delay to its last pass's
/// end, and the ms where each later pass begins inside the lane. A negative
/// delay starts it part-way in, so its first pass ends early; a held clock
/// shows one frame throughout, so the bar spans the lane with no ticks. `late`
/// is a list row's stagger (`list::stagger_of`), which plays it later still.
pub(super) fn instance_span(
    clock: &mastik_core::motion::Clock,
    length_ms: u32,
    len: f64,
    late: f64,
) -> (f64, f64, Vec<f64>) {
    let pass = f64::from(length_ms) / clock.speed;
    let passes = match clock.repeat {
        Repeat::Hold => return (0.0, len, Vec::new()),
        Repeat::Forever => f64::INFINITY,
        Repeat::Times(n) => f64::from(n.max(1)),
        Repeat::Once => 1.0,
    };
    let from = f64::from(clock.delay_ms) + late;
    let to = from + pass * passes;
    let mut ticks = Vec::new();
    if pass > 0.0 {
        // The first pass to begin after the lane's start.
        let mut at = from + ((-from / pass).floor().max(0.0) + 1.0) * pass;
        while at < len && at < to {
            ticks.push(at);
            at += pass;
        }
    }
    (from, to, ticks)
}

/// An instance bar's words, cut to the bar so they never run past its end.
fn bar_label(painter: &egui::Painter, bar: egui::Rect, label: &str) {
    let font = egui::FontId::proportional(ui::CAPTION_PT);
    let ink = theme::text::muted();
    let (galley, _) = ui::cut_line(painter, label, font, ink, bar.width() - 12.0);
    let at = bar.left_center() + egui::vec2(6.0, -galley.size().y / 2.0);
    painter.galley(at, galley, ink);
}

/// A time as the panel writes it: seconds to two places.
pub(crate) fn seconds(ms: f64) -> String {
    format!("{:.2} s", ms / 1000.0)
}

/// A header menu's face: `text` in the readout's size and ink, which a hover
/// lifts as the zoom readout's.
fn face(text: &str) -> egui::RichText {
    egui::RichText::new(text)
        .size(ui::SMALL_PT)
        .color(theme::text::muted())
}

/// One of the header's menus: `face` and a caret as a [`ui::menu_head`],
/// disabled with `why` unless `enabled`, its list under it as `add` fills it.
/// The list stays open over a click inside it, so a row that picks calls
/// `ui.close()`. Answers what `add` gave, on a frame it showed.
fn header_menu<R>(
    ui: &mut egui::Ui,
    salt: &str,
    face: egui::RichText,
    tip: &str,
    enabled: bool,
    why: &str,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let id = egui::Id::unique(salt);
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let head = ui::disable_unless(ui, enabled, |ui| ui::menu_head(ui, face, 4.0, open))
        .inner
        .on_hover_text(tip)
        .on_disabled_hover_text(why);
    egui::Popup::menu(&head)
        .id(id)
        .gap(ui::MENU_GAP)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui::popup_rows(ui);
            add(ui)
        })
        .map(|r| r.inner)
}

/// The value this pass of a field that lands on release: the one its scrub or
/// typing holds under `id`, else `stored`. A field reset to the stored value
/// every pass would scrub only the pass's own movement. On `Escape` it is
/// `stored`, so the pass where typing loses focus to it lands nothing.
pub(crate) fn scrub_held(ui: &egui::Ui, id: egui::Id, stored: f64) -> f64 {
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return stored;
    }
    ui.data(|d| d.get_temp::<f64>(id)).unwrap_or(stored)
}

impl MastikApp {
    /// Keep `value` under `id` while `resp`'s scrub or typing lasts, for
    /// [`scrub_held`] to hand back, and drop it after: a typed number must reach
    /// the pass that loses focus, or `Enter` lands the stored one. While it lasts
    /// the edit is a gesture in flight, so `Escape` or a right-click calls it off
    /// and puts the stored number back, rather than closing the menu or card
    /// around it.
    pub(crate) fn hold_scrub(
        &mut self,
        ui: &egui::Ui,
        id: egui::Id,
        resp: &egui::Response,
        value: f64,
    ) {
        if ui::engaged(resp) && !self.gesture_cancelled {
            ui.data_mut(|d| d.insert_temp(id, value));
            self.in_flight.held_scrub = Some(id);
        } else {
            ui.data_mut(|d| d.remove::<f64>(id));
            if self.in_flight.held_scrub == Some(id) {
                self.in_flight.held_scrub = None;
            }
        }
    }
}

/// `ms` on `t` as the panel writes a place: seconds over time, a whole px of
/// the scroller's offset under a scroll, a whole percent of the range in view.
pub(crate) fn place(t: &Timeline, ms: f64) -> String {
    let share = ms / f64::from(t.length_ms.max(1));
    match t.drive {
        Drive::Time => seconds(ms),
        Drive::Scroll { from, to, .. } => format!("{} px", (from + share * (to - from)).round()),
        Drive::View(_) => format!("{} %", (share * 100.0).round()),
    }
}

/// The grid keys and the playhead snap to, in ms: a frame over time (`None`
/// with snapping off), a whole px of the range under a scroll, a whole percent
/// in view.
pub(crate) fn grid_ms(t: &Timeline) -> Option<f64> {
    let len = f64::from(t.length_ms.max(1));
    match t.drive {
        Drive::Time => t.snap.frame_ms(),
        Drive::Scroll { from, to, .. } => Some(len / (to - from).max(1.0)),
        Drive::View(_) => Some(len / 100.0),
    }
}

/// The properties an opened layer row lists, in the inspector's order: the
/// transform, the size, opacity and visibility, the radius, each fill with its
/// gradient's stop colours, each stroke's colour, width and trim, and each
/// shadow's and blur's numbers.
fn row_properties(n: &mastik_core::Node) -> Vec<Property> {
    use mastik_core::effect::EffectKind;
    let mut props = vec![
        Property::X,
        Property::Y,
        Property::Rotation,
        Property::ScaleX,
        Property::ScaleY,
        Property::Width,
        Property::Height,
        Property::Opacity,
        Property::Visible,
        Property::Radius,
    ];
    for f in &n.paint().fills {
        props.push(Property::Fill(f.id));
        props.extend(stop_properties(f));
    }
    for s in &n.paint().strokes {
        props.extend([
            Property::StrokeColor(s.id),
            Property::StrokeWidth(s.id),
            Property::TrimStart(s.id),
            Property::TrimEnd(s.id),
        ]);
    }
    for e in n.effects() {
        match e.kind {
            EffectKind::DropShadow(_) | EffectKind::InnerShadow(_) => props.extend([
                Property::ShadowX(e.id),
                Property::ShadowY(e.id),
                Property::ShadowBlur(e.id),
                Property::ShadowSpread(e.id),
                Property::ShadowColor(e.id),
            ]),
            EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => {
                props.push(Property::Blur(e.id));
            }
            _ => {}
        }
    }
    props
}

/// Each stop colour of fill `f`, when it is a literal gradient.
pub(crate) fn stop_properties(
    f: &mastik_core::Keyed<mastik_core::Fill>,
) -> impl Iterator<Item = Property> + '_ {
    let stops = match &f.brush {
        mastik_core::variable::BrushSource::Literal(mastik_core::Brush::Gradient(g)) => {
            g.gradient.stops.len()
        }
        _ => 0,
    };
    (0..stops.min(usize::from(u16::MAX))).map(move |i| Property::StopColor {
        fill: f.id,
        stop: i as u16,
    })
}

/// A value as the inspector shows it: px, degrees, percent, a colour's hex, or
/// whether the layer is shown.
fn value_text(p: Property, v: Value) -> String {
    match (p, v) {
        (Property::X | Property::Y, Value::Number(n)) => format!("{n:+.1}"),
        (Property::Rotation, Value::Number(n)) => format!("{n:+.1}°"),
        (p, Value::Number(n)) if p.is_fraction() => format!("{:.0}%", n * 100.0),
        (Property::Visible, Value::Number(n)) => match n >= 0.5 {
            true => "shown".into(),
            false => "hidden".into(),
        },
        (_, Value::Number(n)) => format!("{n:.1}"),
        (_, Value::Color(c)) => ui::hex_of(c),
    }
}

/// The ruler's step: a tenth, a quarter, a half, a second or more, so labels
/// never crowd.
fn nice_step(len: f64) -> f64 {
    [
        100.0, 250.0, 500.0, 1000.0, 2000.0, 5000.0, 10_000.0, 30_000.0, 60_000.0,
    ]
    .into_iter()
    .find(|s| len / s <= 12.0)
    .unwrap_or(120_000.0)
}
