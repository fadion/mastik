//! What the person does: pointer, keys and text in screen space, hit-tested
//! against the shown frames, and the triggers they fire.

use crate::actions::Undo;
use crate::player::{Notice, Player};
use crate::scene::Hotspot;
use mastik_core::kurbo::{Affine, Point, Rect, Size, Vec2};
use mastik_core::prototype::{self, Going, Pin, ScrollAxis, Side, Trigger};
use mastik_core::variable::{ModeId, Value, VarId};
use mastik_core::variant::{self, Interaction};
use mastik_core::{ItemId, NodeId, NodeKind, build::subtree_nodes};
use unicode_segmentation::UnicodeSegmentation;

/// How far, in screen units, a press moves before it is a drag.
const DRAG_SLOP: f64 = 4.0;
/// A drag let go within this many milliseconds of the press is thrown…
const QUICK_MS: f64 = 300.0;
/// …carrying on at its pace for this long before the nearest rest point is
/// picked.
const THROW_MS: f64 = 200.0;

/// Where a release at `at`, having `moved` over `ms` milliseconds, is aimed:
/// carried on at its pace for a quick one, `at` for the rest. A snapping
/// frame's release and a following layer's both pick their rest point nearest
/// this.
pub(crate) fn thrown<T>(at: T, moved: T, ms: f64) -> T
where
    T: std::ops::Add<Output = T> + std::ops::Mul<f64, Output = T> + std::ops::Div<f64, Output = T>,
{
    match ms <= QUICK_MS {
        true => at + moved / ms.max(1.0) * THROW_MS,
        false => at,
    }
}
/// How long after a click a second one makes a double click, in milliseconds.
/// A layer with both waits this long before its click runs, so only such a
/// layer is slowed.
pub(crate) const DOUBLE_MS: f64 = 250.0;
/// How far a swipe goes toward its side, in screen units.
const SWIPE_MIN: f64 = 30.0;
/// A drag released within this many milliseconds is quick enough for a swipe…
const SWIPE_MS: f64 = 300.0;
/// …as is one moving at least this many units a millisecond; a slow drag that
/// ends to one side is a drag, not a swipe.
const SWIPE_SPEED: f64 = 0.5;

/// One thing the person did, in screen space ([`crate::Scene`]).
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    PointerMove(Point),
    PointerDown(Point),
    PointerUp(Point),
    /// The pointer left the player.
    PointerLeave,
    /// A wheel or trackpad scroll by `delta`, positive into the content.
    Wheel {
        at: Point,
        delta: Vec2,
    },
    /// A key by egui's name (`"A"`, `"Enter"`, `"Left"`, `"Space"`,
    /// `"Backspace"`), plain or Shift-ed. Chords with Ctrl or Alt are the editor's and never come here.
    Key {
        key: String,
        shift: bool,
    },
    /// Text typed, for the focused input.
    Text(String),
    /// A value set from the state card.
    SetValue {
        var: VarId,
        value: Value,
    },
    /// A mode picked from the state card: set everywhere, as *Set mode* sets
    /// it by default.
    SetMode(ModeId),
    /// A data set's row picked from the state card's *Opened rows*: opened as a
    /// tap on that row would open it.
    OpenRow {
        data: mastik_core::list::DataSetId,
        row: usize,
    },
    /// A table put back as the document has it, from the state card's
    /// *Tables*.
    ResetTable(mastik_core::list::DataSetId),
    /// The pointer is a finger (`true`) or a mouse from here on. A finger
    /// hovers nothing: the hover triggers and hover states keep still, as on a
    /// phone, where a tap would otherwise fire *On hover* first.
    Touch(bool),
    /// The screen is laid out at this size from here on, as
    /// [`Player::set_play_size`] lays it out: what a take records of that call,
    /// so its replay lays each screen out as the run did.
    PlaySize(Option<Size>),
    /// Timelines are held at their design from here on (`true`), as a browser
    /// asked for reduced motion shows them, or play again.
    ReduceMotion(bool),
    /// The stage is scrolled `offset` down the shown screen, showing `view` of
    /// it, as [`Player::set_stage_scroll`] sets it: what a take records of that
    /// call, so its replay plays a timeline following the screen's own scroll
    /// as the run did.
    StageScroll {
        offset: f64,
        view: f64,
    },
}

/// A press in progress.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Press {
    pub(crate) last: Point,
    pub(crate) start: Point,
    /// What was under the press, deepest first.
    pub(crate) chain: Vec<NodeId>,
    pub(crate) dragging: bool,
    /// The scrolling frame a drag scrolls, once it is one.
    pub(crate) scroller: Option<NodeId>,
    /// The scroller's offset when the drag took it, for a snap's step.
    pub(crate) scroll_start: Vec2,
    /// The layer that follows this drag, with how far it was moved before.
    pub(crate) follower: Option<(NodeId, Vec2)>,
    /// When the press went down, in play's milliseconds.
    pub(crate) at: f64,
    /// The long-press reactions waiting, each with its holder and when it is due.
    pub(crate) long: Vec<(NodeId, ItemId, f64)>,
    /// Whether a long press took it: no click follows.
    pub(crate) spent: bool,
    /// Whether a swipe reaction took the drag, so nothing else moves with it.
    pub(crate) swipe: bool,
    /// Whether anything in the prototype took the drag once it became one: a
    /// swipe, a drag reaction, a following layer or a scrolling frame.
    pub(crate) taken: bool,
}

/// A click held back because a second could still make it a double click.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Tap {
    /// The layer whose double click a second click would fire.
    pub(crate) layer: NodeId,
    /// When the first click came up.
    pub(crate) at: f64,
    /// What was under it, for the click it runs if no second comes.
    pub(crate) chain: Vec<NodeId>,
}

/// A *while* reaction in force, and what to put back when it ends.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct While {
    pub(crate) node: NodeId,
    pub(crate) press: bool,
    pub(crate) undo: Vec<Undo>,
    /// For *while hovering*, where the layer was on the screen when it began:
    /// the hover lasts while the pointer stays there, even once what the
    /// reaction did (a navigation, a modal overlay) takes the layer from under it.
    pub(crate) area: Option<Rect>,
}

/// Hand each ending while's put-back (`ends` true at its index) of a variable,
/// an instance's state or a node's mode of one collection to the first later
/// while still going that changed the same: that one saw the ending one's
/// change as what to put back, so it takes the older value instead, and the
/// ending one leaves it alone. The oldest value wins: a slot filled once, by
/// an older while or by an earlier entry of the same one, is not filled again.
fn hand_over(whiles: &mut [While], ends: &[bool], t: &mastik_core::variable::Variables) {
    let mut filled: Vec<(usize, usize)> = Vec::new();
    for i in 0..whiles.len() {
        if !ends[i] {
            continue;
        }
        let mut kept = Vec::new();
        for u in std::mem::take(&mut whiles[i].undo) {
            let later = (i + 1..whiles.len()).filter(|j| !ends[*j]).find_map(|j| {
                let k = whiles[j].undo.iter().position(|v| same_thing(v, &u, t))?;
                Some((j, k))
            });
            let Some((j, k)) = later else {
                kept.push(u);
                continue;
            };
            if !filled.contains(&(j, k)) {
                whiles[j].undo[k] = taking_was(&whiles[j].undo[k], &u);
                filled.push((j, k));
            }
        }
        whiles[i].undo = kept;
    }
}

/// Whether put-backs `a` and `b` restore the same thing: one variable, one
/// instance's state, or one node's mode of one collection.
fn same_thing(a: &Undo, b: &Undo, t: &mastik_core::variable::Variables) -> bool {
    match (a, b) {
        (Undo::Value(x, _), Undo::Value(y, _)) => x == y,
        (Undo::State(x, _), Undo::State(y, _)) => x == y,
        (
            Undo::Modes {
                node: x, set: s, ..
            },
            Undo::Modes {
                node: y, set: r, ..
            },
        ) => x == y && mastik_core::variable::same_collection(t, *s, *r),
        _ => false,
    }
}

/// `to` putting back what `from` would: its value, its main, or its mode and
/// play's record of it.
fn taking_was(to: &Undo, from: &Undo) -> Undo {
    match (to, from) {
        (Undo::Modes { node, set, .. }, Undo::Modes { was, played, .. }) => Undo::Modes {
            node: *node,
            set: *set,
            was: *was,
            played: played.clone(),
        },
        _ => from.clone(),
    }
}

/// What is under a point: the overlay it is in (or outside of), and the layers
/// under it, deepest first and its frame last; empty outside the top overlay.
struct Hit {
    overlay: Option<usize>,
    chain: Vec<NodeId>,
}

/// The pointer as play follows it: where it is, what it hovers and presses,
/// a click held back for a double, the input holding focus, and the *while*
/// reactions in force.
#[derive(Default)]
pub(crate) struct Pointer {
    pub(crate) at: Option<Point>,
    /// The layers under the pointer, deepest first.
    pub(crate) hovered: Vec<NodeId>,
    /// The pointer is a finger (`Input::Touch`), which hovers nothing.
    pub(crate) touch: bool,
    pub(crate) press: Option<Press>,
    /// A click waiting to see whether it becomes a double click.
    pub(crate) tap: Option<Tap>,
    /// The input holding focus: a text being typed into, or an input instance
    /// Tab reached. Set through `Player::set_focus` alone.
    pub(crate) focus: Option<NodeId>,
    /// The instance showing its *Focus* state for the focused input.
    pub(crate) focus_shown: Option<NodeId>,
    pub(crate) whiles: Vec<While>,
}

impl Pointer {
    /// The instance showing *Focus* forgotten once `doc` no longer has it.
    pub(crate) fn retain_live(&mut self, doc: &mastik_core::Document) {
        if self.focus_shown.is_some_and(|f| doc.get(f).is_none()) {
            self.focus_shown = None;
        }
    }
}

impl Player {
    /// Take one input. Answers whether the prototype used it, so a shell can
    /// hand an unused Escape back to the editor. A take being recorded records it.
    pub fn input(&mut self, input: Input) -> bool {
        // `set_play_size` and `set_stage_scroll` record themselves, and only
        // when they change.
        if let Some(r) = &mut self.recording
            && !matches!(input, Input::PlaySize(_) | Input::StageScroll { .. })
        {
            r.inputs.push((self.now, input.clone()));
        }
        let used = match input {
            Input::PointerMove(p) => self.pointer_move(p),
            Input::PointerDown(p) => self.pointer_down(p),
            Input::PointerUp(p) => self.pointer_up(p),
            Input::PointerLeave => {
                self.hand.at = None;
                self.rehover();
                true
            }
            Input::Wheel { at, delta } => self.wheel(at, delta),
            Input::Key { key, shift } => self.key(&key, shift),
            Input::Text(text) => self.text(&text),
            Input::SetValue { var, value } => {
                self.set_play(var, value);
                true
            }
            Input::SetMode(mode) => {
                let at = self.everywhere(mode);
                !self.set_mode_on(&at, mode).is_empty()
            }
            Input::OpenRow { data, row } => {
                self.open_data_row(data, row);
                true
            }
            Input::ResetTable(data) => self.reset_table(data),
            Input::Touch(on) => {
                let was = std::mem::replace(&mut self.hand.touch, on);
                if was != on {
                    self.rehover();
                }
                false
            }
            Input::PlaySize(size) => self.set_play_size(size),
            Input::ReduceMotion(on) => {
                let was = std::mem::replace(&mut self.timelines.reduce, on);
                was != on
            }
            Input::StageScroll { offset, view } => {
                self.set_stage_scroll(offset, view);
                false
            }
        };
        self.check_scrolls();
        self.start_shown();
        used
    }

    /// The places the person can act on in the frame that takes input (the top
    /// overlay, else the screen), for the hints.
    pub fn hotspots(&self) -> Vec<Hotspot> {
        let (frame, at) = match self.overlays.last() {
            Some(o) => (o.frame, self.overlay_at(o)),
            None => (self.screen, Point::ZERO),
        };
        let origin = self.origin(frame);
        let mut out = Vec::new();
        for id in subtree_nodes(&self.doc, &[frame]) {
            let Some(n) = self.doc.get(id) else { continue };
            let acts = n.reactions().iter().any(|r| {
                matches!(
                    r.value.trigger,
                    Trigger::Click
                        | Trigger::DoubleClick
                        | Trigger::Press
                        | Trigger::PressWhile
                        | Trigger::LongPress { .. }
                        | Trigger::Drag
                        | Trigger::Swipe { .. }
                        | Trigger::HoverEnter
                        | Trigger::HoverWhile
                        | Trigger::HoverLeave
                )
            });
            let takes = n.play().input.is_some() || n.play().follow.is_some();
            if !(acts || takes) || !self.doc.shown_through(id) {
                continue;
            }
            if let Some(r) = self.rect(id) {
                let shift = self.drawn_shift(id);
                out.push(Hotspot {
                    layer: id,
                    rect: r + (shift + (at - origin)),
                });
            }
        }
        out
    }

    // ── Hit testing ──────────────────────────────────────────────────────────

    /// What is under screen point `p`. Overlays are modal: a point outside the
    /// top one hits nothing beneath it.
    fn hit(&self, p: Point) -> Hit {
        if let Some((i, o)) = self.overlays.iter().enumerate().next_back() {
            let at = self.overlay_at(o);
            let size = self.size(o.frame);
            let inside = mastik_core::kurbo::Rect::from_origin_size(at, size).contains(p);
            let chain = match inside {
                true => self.chain(o.frame, p - at.to_vec2()),
                false => Vec::new(),
            };
            return Hit {
                overlay: Some(i),
                chain,
            };
        }
        Hit {
            overlay: None,
            chain: self.chain(self.screen, p),
        }
    }

    /// Where `id` is on the screen now, in the space [`Self::hit`] reads a point
    /// in: its box as drawn (`drawn_rect`), in the screen or an overlay.
    fn screen_area(&self, id: NodeId) -> Option<Rect> {
        let frame = self.frame_of(id)?;
        let at = self
            .overlays
            .iter()
            .find(|o| o.frame == frame)
            .map_or(Vec2::ZERO, |o| self.overlay_at(o).to_vec2());
        Some(self.drawn_rect(id)? - self.origin(frame).to_vec2() + at)
    }

    /// The layers of `frame` under `q` (in the frame's own screen space), deepest
    /// first, the frame last.
    fn chain(&self, frame: NodeId, q: Point) -> Vec<NodeId> {
        let w = self.origin(frame) + q.to_vec2();
        let mut out = Vec::new();
        self.walk(frame, w, Vec2::ZERO, &mut out);
        out
    }

    /// The world move a scroll effect makes of `id` now, `None` when none moves
    /// it: it moves, scales and turns the layer and what it holds about its
    /// centre as drawn (`rect`, shifted by `shift`, under the pose `delta`). The
    /// renderer applies it in the parent's space, so it is carried into the
    /// world through the parent's shifted world. Singular when that world is.
    pub(crate) fn effect_world(
        &self,
        id: NodeId,
        rect: Option<Rect>,
        shift: Vec2,
        delta: Option<Affine>,
    ) -> Option<Affine> {
        let e = self.effect_now(id).filter(|e| e.transforms)?;
        let r = rect?;
        let centre = delta.map_or(r.center(), |d| d * r.center());
        let parent = self
            .doc
            .get(id)?
            .parent()
            .and_then(|p| self.res.world_transform(p))
            .unwrap_or(Affine::IDENTITY);
        let a = Affine::translate(shift) * parent;
        if a.determinant().abs() < 1e-9 {
            return Some(Affine::scale(0.0));
        }
        Some(a * e.affine(a.inverse() * centre) * a.inverse())
    }

    fn walk(&self, id: NodeId, w: Point, shift: Vec2, out: &mut Vec<NodeId>) -> bool {
        let Some(n) = self.doc.get(id) else {
            return false;
        };
        if !self.shown_now(id).unwrap_or(n.visible()) {
            return false;
        }
        let rect = self.rect(id).map(|r| r + shift);
        let delta = self.motion_delta(id, shift);
        // A scroll effect: the point is taken back through it.
        let w = match self.effect_world(id, rect, shift, delta) {
            Some(m) if m.determinant().abs() < 1e-9 => return false,
            Some(m) => m.inverse() * w,
            None => w,
        };
        // So does a timeline's pose, about the layer's pivot.
        let w = match delta {
            Some(m) if m.determinant().abs() < 1e-9 => return false,
            Some(m) => m.inverse() * w,
            None => w,
        };
        // A turned layer is hit in its box as drawn, not in the box around it.
        let inside = rect.is_some() && self.hits(id, w - shift) == Some(true);
        let clips = n.clip() || self.scrolls(id) != ScrollAxis::None;
        if clips && matches!(n.kind(), NodeKind::Artboard { .. }) && !inside {
            return false;
        }
        for c in n.children().iter().rev() {
            if self.walk(*c, w, shift + self.child_offset_world(id, *c), out) {
                out.push(id);
                return true;
            }
        }
        let hittable = !matches!(n.kind(), NodeKind::Group | NodeKind::Root);
        if inside && hittable {
            out.push(id);
            return true;
        }
        false
    }

    /// How far `child` of `parent` is drawn from where it is placed: a scrolling
    /// frame's offset, by the child's pin, and how far the child was dragged
    /// when it follows the drag.
    pub(crate) fn child_offset(&self, parent: NodeId, child: NodeId) -> Vec2 {
        self.scroll_shift(parent, child) + self.moved(child)
    }

    /// [`Self::child_offset`] in world units: the renderer moves the child
    /// along `parent`'s axes, so a scaled or turned parent scales and turns
    /// the move.
    pub(crate) fn child_offset_world(&self, parent: NodeId, child: NodeId) -> Vec2 {
        let off = self.child_offset(parent, child);
        match self.res.world_transform(parent) {
            Some(t) if off != Vec2::ZERO => t * off.to_point() - t * Point::ZERO,
            _ => off,
        }
    }

    /// The scroll part of [`Self::child_offset`].
    pub(crate) fn scroll_shift(&self, parent: NodeId, child: NodeId) -> Vec2 {
        let Some(s) = self.scroll.get(&parent).copied() else {
            return Vec2::ZERO;
        };
        let pin = self
            .doc
            .get(child)
            .map(|c| c.play().pin)
            .unwrap_or_default();
        match pin {
            Pin::Scrolls => -s,
            Pin::Fixed => Vec2::ZERO,
            // Scrolls with the content until it meets the frame's edge, then stays.
            Pin::Sticky => {
                let at = self
                    .res
                    .used_local(&self.doc, child)
                    .map_or(Vec2::ZERO, |t| t.translation());
                Vec2::new(-s.x.min(at.x.max(0.0)), -s.y.min(at.y.max(0.0)))
            }
        }
    }

    /// How far `id` is drawn from where it is placed, in world units: every
    /// scrolling frame above it, by each one's pin.
    pub(crate) fn drawn_shift(&self, id: NodeId) -> Vec2 {
        let mut shift = Vec2::ZERO;
        let mut child = id;
        while let Some(parent) = self.doc.get(child).and_then(|n| n.parent()) {
            shift += self.child_offset_world(parent, child);
            child = parent;
        }
        shift
    }

    // ── Pointer ──────────────────────────────────────────────────────────────

    fn pointer_move(&mut self, p: Point) -> bool {
        self.hand.at = Some(p);
        let mut used = false;
        if let Some(mut press) = self.hand.press.take() {
            if !press.dragging && (p - press.start).hypot() > DRAG_SLOP {
                press.dragging = true;
                press.long.clear();
                // A swipe toward the way it is going takes the drag; else a drag
                // reaction; else the nearest scrolling frame.
                let side = side_of(p - press.start);
                press.swipe = self.holder(&press.chain, &|t| *t == Trigger::Swipe { side });
                // A layer that follows the drag moves with it, its drag
                // reactions firing too; neither leaves it to the scroll.
                press.follower = match press.swipe {
                    true => None,
                    false => self.follower(&press.chain).map(|l| (l, self.moved(l))),
                };
                let dragged = !press.swipe && self.fire(&press.chain, &|t| *t == Trigger::Drag);
                // Whether `f` has room to scroll the way the drag goes, read
                // in `f`'s own axes: a turned carousel scrolls along its turn.
                let along = |f: &NodeId| {
                    let reach = self.clamp_scroll(*f, Vec2::new(f64::MAX, f64::MAX));
                    match side_of(self.travel_in(*f, p - press.start)) {
                        Side::Left | Side::Right => reach.x > 0.0,
                        Side::Up | Side::Down => reach.y > 0.0,
                    }
                };
                if !press.swipe && !dragged && press.follower.is_none() {
                    // The nearest frame scrolling the way the drag goes, so a
                    // vertical drag on a carousel scrolls the page under it.
                    let scrolls = |f: &NodeId| self.scrolls(*f);
                    press.scroller = press.chain.iter().copied().find(along).or_else(|| {
                        let mut chain = press.chain.iter().copied();
                        chain.find(|f| scrolls(f) != ScrollAxis::None)
                    });
                    if let Some(f) = press.scroller {
                        press.scroll_start = self.scroll_offset(f);
                    }
                }
                // A frame scrolling only across the drag leaves it to the shell.
                press.taken = press.swipe
                    || dragged
                    || press.follower.is_some()
                    || press.scroller.as_ref().is_some_and(along);
                used = true;
            }
            if let Some(f) = press.scroller {
                used |= self.scroll_by(f, self.travel_in(f, press.last - p));
            }
            if let Some((layer, start)) = press.follower {
                self.follow_to(layer, start, p - press.start);
                used = true;
            }
            press.last = p;
            self.hand.press = Some(press);
        }
        self.rehover();
        used
    }

    fn pointer_down(&mut self, p: Point) -> bool {
        self.hand.at = Some(p);
        let hit = self.hit(p);
        if let (Some(i), true) = (hit.overlay, hit.chain.is_empty()) {
            // Outside the top overlay.
            if self.overlays[i].settings.close_outside {
                self.close_top(None);
                return true;
            }
            return false;
        }
        let chain = hit.chain;
        // An input's text may be empty and so have no width: a click on the box
        // holding it focuses it too. One in a disabled instance takes no focus.
        let takes = |id: NodeId| self.is_text_input(id) && !self.disabled(id);
        let held = chain.first().and_then(|deepest| {
            let n = self.doc.get(*deepest)?;
            n.children().iter().copied().find(|c| takes(*c))
        });
        let focus = chain.iter().copied().find(|id| takes(*id)).or(held);
        self.set_focus(focus);
        let long = self
            .picked(&chain, &|t| matches!(t, Trigger::LongPress { .. }))
            .into_iter()
            .filter_map(|(id, r)| {
                let n = self.doc.get(id)?;
                let reaction = n.reactions().iter().find(|k| k.id == r)?;
                let Trigger::LongPress { ms } = reaction.value.trigger else {
                    return None;
                };
                Some((id, r, self.now + f64::from(ms)))
            })
            .collect();
        self.hand.press = Some(Press {
            last: p,
            start: p,
            chain: chain.clone(),
            dragging: false,
            scroller: None,
            scroll_start: Vec2::ZERO,
            follower: None,
            at: self.now,
            long,
            spent: false,
            swipe: false,
            taken: false,
        });
        let mut used = self.fire(&chain, &|t| *t == Trigger::Press);
        used |= self.fire_while(&chain, true);
        if let Some(id) = chain
            .iter()
            .copied()
            .find(|id| self.has_state(*id, Interaction::Active))
        {
            used |= self.show_state(id, Interaction::Active);
        }
        used || self.hand.focus.is_some()
    }

    fn pointer_up(&mut self, p: Point) -> bool {
        self.hand.at = Some(p);
        let Some(press) = self.hand.press.take() else {
            return false;
        };
        // As `rehover` ends a hover: handed over to a later while still going,
        // then put back newest first.
        let ends: Vec<bool> = self.hand.whiles.iter().map(|w| w.press).collect();
        hand_over(&mut self.hand.whiles, &ends, self.doc.variables());
        let ended: Vec<_> = self
            .hand
            .whiles
            .iter()
            .filter(|w| w.press)
            .cloned()
            .collect();
        self.hand.whiles.retain(|w| !w.press);
        for w in ended.into_iter().rev() {
            self.undo(w.undo);
        }
        for id in press.chain.clone() {
            let hover = self.hand.focus_shown != Some(id) && self.hand.hovered.contains(&id);
            if self.auto.contains_key(&id) && !(hover && self.show_state(id, Interaction::Hover)) {
                self.rest(id);
            }
        }
        if press.dragging {
            if let Some(f) = press.scroller.filter(|f| self.snaps(*f)) {
                self.snap_release(f, press.scroll_start, self.now - press.at);
            }
            if let Some((layer, _)) = press.follower {
                self.follow_release(layer, p - press.start, self.now - press.at);
            }
            if press.swipe {
                let d = p - press.start;
                let side = side_of(d);
                let (along, across) = match side {
                    Side::Left | Side::Right => (d.x.abs(), d.y.abs()),
                    Side::Up | Side::Down => (d.y.abs(), d.x.abs()),
                };
                let ms = (self.now - press.at).max(1.0);
                let quick = ms <= SWIPE_MS || along / ms >= SWIPE_SPEED;
                if along >= SWIPE_MIN && along > across && quick {
                    self.fire(&press.chain, &|t| *t == Trigger::Swipe { side });
                }
            }
            return true;
        }
        if press.spent {
            return true;
        }
        let mut used = false;
        // An input instance flips its variable, unless it is disabled.
        // Read at the input, where what it shows is read, not at the screen.
        let checkbox = press.chain.iter().copied().find(|id| {
            self.doc
                .get(*id)
                .and_then(|n| n.play().input.as_ref())
                .is_some_and(|i| i.property.is_some())
                && !self.disabled(*id)
        });
        if let Some(input) = checkbox {
            used |= self.flip(input);
        }
        used |= self.click(&press.chain);
        if !used && self.hand.focus.is_none() {
            self.flash = Some(self.now);
        }
        used
    }

    fn wheel(&mut self, at: Point, delta: Vec2) -> bool {
        let chain = self.hit(at).chain;
        for f in chain {
            let axis = self.scrolls(f);
            if axis == ScrollAxis::None {
                continue;
            }
            let moved = match self.snaps(f) {
                true => self.snap_step(f, delta),
                false => self.scroll_by(f, delta),
            };
            if moved {
                return true;
            }
        }
        false
    }

    /// Bring the hover state up to date with the pointer: layers it left end
    /// their hover, layers it entered start theirs.
    pub(crate) fn rehover(&mut self) {
        let now = match self.hand.at {
            Some(p) if !self.hand.touch => self.hit(p).chain,
            _ => Vec::new(),
        };
        let left: Vec<NodeId> = self
            .hand
            .hovered
            .iter()
            .copied()
            .filter(|id| !now.contains(id))
            .collect();
        let entered: Vec<NodeId> = now
            .iter()
            .copied()
            .filter(|id| !self.hand.hovered.contains(id))
            .collect();
        // A *while hovering* ends once its layer is not under the pointer and
        // the pointer has left where the layer was when it began: what the
        // reaction did may have taken the layer from under a pointer still there.
        let pointer = self.hand.at.filter(|_| !self.hand.touch);
        let over = |w: &While| {
            !w.press
                && (now.contains(&w.node)
                    || w.area.zip(pointer).is_some_and(|(a, p)| a.contains(p)))
        };
        let ends: Vec<bool> = self
            .hand
            .whiles
            .iter()
            .map(|w| !w.press && !over(w))
            .collect();
        hand_over(&mut self.hand.whiles, &ends, self.doc.variables());
        let mut ended = Vec::new();
        let mut kept = Vec::new();
        for (w, end) in std::mem::take(&mut self.hand.whiles).into_iter().zip(&ends) {
            match end {
                true => ended.push(w),
                false => kept.push(w),
            }
        }
        self.hand.whiles = kept;
        self.hand.hovered = now;
        // Newest first, as one while's own writes are put back.
        for w in ended.into_iter().rev() {
            self.undo(w.undo);
        }
        for id in left {
            if self.auto.contains_key(&id) {
                self.rest(id);
            }
            // A layer that went with its frame is not left: it is gone.
            if !self.disabled(id) && self.frame_of(id).is_some() {
                let leave = self.picked(&[id], &|t| *t == Trigger::HoverLeave);
                for (id, r) in leave {
                    self.run_reaction(id, r, None);
                }
            }
        }
        for id in entered {
            if self.disabled(id) || !self.hand.hovered.contains(&id) {
                continue;
            }
            let reactions: Vec<_> = self
                .doc
                .get(id)
                .map(|n| n.reactions().to_vec())
                .unwrap_or_default();
            let authored = reactions
                .iter()
                .any(|r| matches!(r.value.trigger, Trigger::HoverEnter | Trigger::HoverWhile));
            for r in reactions {
                match r.value.trigger {
                    Trigger::HoverEnter => self.run_reaction(id, r.id, None),
                    Trigger::HoverWhile => {
                        let area = self.screen_area(id);
                        let mut undo = Vec::new();
                        self.run_reaction(id, r.id, Some(&mut undo));
                        self.hand.whiles.push(While {
                            node: id,
                            press: false,
                            undo,
                            area,
                        });
                    }
                    _ => {}
                }
            }
            let pressed = self
                .hand
                .press
                .as_ref()
                .is_some_and(|p| p.chain.contains(&id));
            let focused = self.hand.focus_shown == Some(id);
            if !authored && !pressed && !focused && self.has_state(id, Interaction::Hover) {
                self.show_state(id, Interaction::Hover);
            }
        }
    }

    // ── Keys and text ────────────────────────────────────────────────────────

    fn key(&mut self, key: &str, shift: bool) -> bool {
        if key == "Tab" {
            return self.tab(shift);
        }
        if let Some(field) = self.hand.focus.filter(|f| self.is_text_input(*f)) {
            match key {
                "Escape" | "Enter" => self.set_focus(None),
                "Backspace" => self.edit_text(field, |s| {
                    let last = s.grapheme_indices(true).next_back().map(|(i, _)| i);
                    s.truncate(last.unwrap_or(0));
                }),
                _ => {}
            }
            return true;
        }
        if let Some(input) = self.hand.focus {
            match key {
                "Escape" => {
                    self.set_focus(None);
                    return true;
                }
                " " | "Space" | "Enter" if !shift => return self.flip(input),
                _ => {}
            }
        }
        let frame = self.overlays.last().map_or(self.screen, |o| o.frame);
        let mut fire = Vec::new();
        for id in subtree_nodes(&self.doc, &[frame]) {
            let Some(n) = self.doc.get(id) else { continue };
            if self.disabled(id) {
                continue;
            }
            for r in n.reactions() {
                if let Trigger::Key { key: k, shift: s } = &r.value.trigger
                    && k.eq_ignore_ascii_case(key)
                    && *s == shift
                {
                    fire.push((id, r.id));
                }
            }
        }
        let used = !fire.is_empty();
        for (id, reaction) in fire {
            self.run_reaction(id, reaction, None);
        }
        used
    }

    fn text(&mut self, text: &str) -> bool {
        let Some(field) = self.hand.focus.filter(|f| self.is_text_input(*f)) else {
            return false;
        };
        let typed: String = text.chars().filter(|c| !c.is_control()).collect();
        self.edit_text(field, |s| s.push_str(&typed));
        true
    }

    fn edit_text(&mut self, field: NodeId, f: impl FnOnce(&mut String)) {
        let Some(input) = self.doc.get(field).and_then(|n| n.play().input.clone()) else {
            return;
        };
        let mut s = match self.doc.resolve_var(field, input.var) {
            Some(Value::String(s)) => s,
            _ => return,
        };
        f(&mut s);
        self.set_play(input.var, Value::String(s));
    }

    fn is_text_input(&self, id: NodeId) -> bool {
        self.doc.get(id).is_some_and(|n| {
            matches!(n.kind(), NodeKind::Text { .. })
                && n.play()
                    .input
                    .as_ref()
                    .is_some_and(|i| i.property.is_none())
        })
    }

    // ── Triggers ─────────────────────────────────────────────────────────────

    /// Run the reactions `want` picks on the deepest layer of `chain` that has
    /// one; a layer inside a disabled instance is passed over. Answers whether
    /// any ran.
    pub(crate) fn fire(&mut self, chain: &[NodeId], want: &dyn Fn(&Trigger) -> bool) -> bool {
        let picked = self.picked(chain, want);
        let used = !picked.is_empty();
        let Some(&(holder, _)) = picked.first() else {
            return false;
        };
        // A reaction's row write can make the holder's list again: each later
        // reaction is found by its place on the holder in its row, and none
        // runs once the row is no longer drawn.
        let path = self.hold_path(holder);
        let all: Vec<ItemId> = self
            .doc
            .get(holder)
            .map(|n| n.reactions().iter().map(|r| r.id).collect())
            .unwrap_or_default();
        // A row of a list is opened before its actions run, so a navigation it
        // makes lands on a detail screen already showing the row.
        self.open_row(holder);
        for (_, r) in picked {
            let Some(now) = self.still(holder, path.as_ref()) else {
                continue;
            };
            let r = match (now == holder, all.iter().position(|x| *x == r)) {
                (false, Some(i)) => self
                    .doc
                    .get(now)
                    .and_then(|n| n.reactions().get(i))
                    .map_or(r, |x| x.id),
                _ => r,
            };
            self.run_reaction(now, r, None);
        }
        self.let_go(path);
        used
    }

    /// The reactions [`Self::fire`] would run: those `want` picks on the deepest
    /// layer of `chain` that has one, with that layer.
    fn picked(&self, chain: &[NodeId], want: &dyn Fn(&Trigger) -> bool) -> Vec<(NodeId, ItemId)> {
        for &id in chain {
            if self.disabled(id) {
                continue;
            }
            let picked: Vec<_> = self
                .doc
                .get(id)
                .map(|n| {
                    n.reactions()
                        .iter()
                        .filter(|r| want(&r.value.trigger))
                        .map(|r| (id, r.id))
                        .collect()
                })
                .unwrap_or_default();
            if !picked.is_empty() {
                return picked;
            }
        }
        Vec::new()
    }

    /// Whether some layer of `chain` has a reaction `want` picks.
    fn holder(&self, chain: &[NodeId], want: &dyn Fn(&Trigger) -> bool) -> bool {
        !self.picked(chain, want).is_empty()
    }

    /// A click on `chain`. When the layer it goes to has a double click, the
    /// click is held until a second can no longer come, and a second within
    /// [`DOUBLE_MS`] fires the double click instead.
    fn click(&mut self, chain: &[NodeId]) -> bool {
        let either = |t: &Trigger| matches!(t, Trigger::Click | Trigger::DoubleClick);
        let target = self.picked(chain, &either).first().map(|(id, _)| *id);
        if let Some(tap) = self.hand.tap.take() {
            if Some(tap.layer) == target && self.now - tap.at <= DOUBLE_MS {
                return self.fire(&[tap.layer], &|t| *t == Trigger::DoubleClick);
            }
            // Another layer was clicked: the held click is no longer waiting.
            self.fire(&tap.chain, &|t| *t == Trigger::Click);
        }
        let Some(target) = target else {
            return false;
        };
        if self.holder(&[target], &|t| *t == Trigger::DoubleClick) {
            self.hand.tap = Some(Tap {
                layer: target,
                at: self.now,
                chain: chain.to_vec(),
            });
            return true;
        }
        self.fire(chain, &|t| *t == Trigger::Click)
    }

    /// When the next gesture waiting on time is due: a held click, or a long
    /// press.
    pub(crate) fn gesture_due(&self) -> Option<f64> {
        let tap = self.hand.tap.as_ref().map(|t| t.at + DOUBLE_MS);
        let long = self
            .hand
            .press
            .as_ref()
            .and_then(|p| p.long.iter().map(|l| l.2).min_by(f64::total_cmp));
        [tap, long].into_iter().flatten().min_by(f64::total_cmp)
    }

    /// Fire the gestures due by now: a held click whose second never came, and
    /// the long presses held long enough, which spend the press.
    pub(crate) fn fire_gestures(&mut self) {
        if let Some(tap) = self.hand.tap.take_if(|t| t.at + DOUBLE_MS <= self.now) {
            self.fire(&tap.chain, &|t| *t == Trigger::Click);
        }
        let now = self.now;
        let due: Vec<(NodeId, ItemId)> = match &mut self.hand.press {
            Some(p) => {
                let due = p
                    .long
                    .iter()
                    .filter(|l| l.2 <= now)
                    .map(|l| (l.0, l.1))
                    .collect();
                p.long.retain(|l| l.2 > now);
                due
            }
            None => Vec::new(),
        };
        if due.is_empty() {
            return;
        }
        if let Some(p) = &mut self.hand.press {
            p.spent = true;
        }
        for (id, r) in due {
            self.run_reaction(id, r, None);
        }
    }

    /// Fire the scroll triggers whose point a scrolling frame crossed since the
    /// last look, and remember the offsets for the next.
    pub(crate) fn check_scrolls(&mut self) {
        if self.scroll == self.scroll_seen {
            return;
        }
        let mut fire = Vec::new();
        let mut gone = Vec::new();
        for frame in self.shown() {
            for id in subtree_nodes(&self.doc, &[frame]) {
                let Some(n) = self.doc.get(id) else { continue };
                for r in n.reactions() {
                    let Trigger::ScrollPast {
                        frame: f,
                        at,
                        going,
                    } = r.value.trigger
                    else {
                        continue;
                    };
                    let f = prototype::resolve_target(&self.doc, id, f);
                    if self.doc.get(f).is_none() {
                        gone.push((id, r.id));
                        continue;
                    }
                    let along = |v: Vec2| match self.scrolls(f) {
                        ScrollAxis::Horizontal => v.x,
                        _ => v.y,
                    };
                    let was = along(self.scroll_seen.get(&f).copied().unwrap_or(Vec2::ZERO));
                    let now = along(self.scroll_offset(f));
                    let forward = was < at && now >= at;
                    let back = was >= at && now < at;
                    let hit = match going {
                        Going::Forward => forward,
                        Going::Back => back,
                        Going::Either => forward || back,
                    };
                    if hit && !self.disabled(id) {
                        fire.push((id, r.id));
                    }
                }
            }
        }
        self.scroll_seen = self.scroll.clone();
        for (id, r) in gone {
            self.notice_once(id, r, Notice::ScrollFrameGone { layer: id });
        }
        for (id, r) in fire {
            self.run_reaction(id, r, None);
        }
    }

    /// [`Self::fire`] for the *while pressed* reactions, each recording what to
    /// put back on release.
    fn fire_while(&mut self, chain: &[NodeId], press: bool) -> bool {
        for &id in chain {
            if self.disabled(id) {
                continue;
            }
            let picked: Vec<_> = self
                .doc
                .get(id)
                .map(|n| {
                    n.reactions()
                        .iter()
                        .filter(|r| r.value.trigger == Trigger::PressWhile)
                        .map(|r| r.id)
                        .collect()
                })
                .unwrap_or_default();
            if picked.is_empty() {
                continue;
            }
            for r in picked {
                let mut undo = Vec::new();
                self.run_reaction(id, r, Some(&mut undo));
                self.hand.whiles.push(While {
                    node: id,
                    press,
                    undo,
                    area: None,
                });
            }
            return true;
        }
        false
    }

    // ── A component set's interaction states ─────────────────────────────────

    /// The main `instance` shows in `state`, its other properties kept: the
    /// variant of its set whose interaction-state value is tied to `state`.
    fn state_main(&self, instance: NodeId, state: Interaction) -> Option<NodeId> {
        if !variant::can_switch(&self.doc, instance) {
            return None;
        }
        let main = match self.auto.get(&instance) {
            Some(rest) => *rest,
            None => self.doc.get(instance)?.link()?,
        };
        let set = variant::set_of(&self.doc, main)?;
        let vs = self.doc.get(set)?.set()?;
        let prop = vs.interaction()?;
        let p = &vs.props[prop];
        let value = p.values.iter().find(|v| p.state_of(v) == Some(state))?;
        variant::switch_target(&self.doc, main, prop, value)
    }

    /// The interaction state `instance`'s variant is tied to, if any.
    fn current_state(&self, instance: NodeId) -> Option<Interaction> {
        let main = self.doc.get(instance)?.link()?;
        let set = variant::set_of(&self.doc, main)?;
        let vs = self.doc.get(set)?.set()?;
        let prop = vs.interaction()?;
        let value = self.doc.get(main)?.variant().get(prop)?;
        vs.props[prop].state_of(value)
    }

    fn has_state(&self, instance: NodeId, state: Interaction) -> bool {
        !self.disabled(instance) && self.state_main(instance, state).is_some()
    }

    /// Whether `id` sits in an instance shown in its *Disabled* state, which takes
    /// no input.
    pub(crate) fn disabled(&self, id: NodeId) -> bool {
        self.doc
            .self_and_ancestors(id)
            .any(|x| self.current_state(x) == Some(Interaction::Disabled))
    }

    /// Show `instance` in `state` by itself, remembering the main to return to.
    fn show_state(&mut self, instance: NodeId, state: Interaction) -> bool {
        let Some(to) = self.state_main(instance, state) else {
            return false;
        };
        let Some(rest) = self.doc.get(instance).and_then(|n| n.link()) else {
            return false;
        };
        let rest = *self.auto.get(&instance).unwrap_or(&rest);
        if self.switch_to(instance, to) {
            self.auto.insert(instance, rest);
            return true;
        }
        false
    }

    /// Return `instance` from an interaction state to the main it rests on, or
    /// to its *Focus* state while it shows the focused input's.
    fn rest(&mut self, instance: NodeId) {
        if self.hand.focus_shown == Some(instance)
            && self.show_state(instance, Interaction::FocusVisible)
        {
            return;
        }
        if let Some(rest) = self.auto.remove(&instance) {
            self.switch_to(instance, rest);
        }
    }

    // ── Focus ────────────────────────────────────────────────────────────────

    /// Give focus to `to` (none: take it away). The instance holding the
    /// focused input, or the input itself, shows its *Focus* state; the one
    /// that showed it before rests.
    pub(crate) fn set_focus(&mut self, to: Option<NodeId>) {
        self.hand.focus = to;
        let holder = to.and_then(|f| self.focus_holder(f));
        if holder == self.hand.focus_shown {
            return;
        }
        if let Some(old) = self.hand.focus_shown.take() {
            self.rest(old);
        }
        if let Some(h) = holder
            && self.show_state(h, Interaction::FocusVisible)
        {
            self.hand.focus_shown = Some(h);
        }
    }

    /// The nearest instance from `input` up whose set has a *Focus* state.
    fn focus_holder(&self, input: NodeId) -> Option<NodeId> {
        self.doc
            .self_and_ancestors(input)
            .find(|x| self.has_state(*x, Interaction::FocusVisible))
    }

    /// Move focus to the next input of the frame that takes input in reading
    /// order (`back`: the one before), round to the first. Answers whether there
    /// was one to move to.
    fn tab(&mut self, back: bool) -> bool {
        let order = self.tab_order();
        if order.is_empty() {
            return false;
        }
        let at = self
            .hand
            .focus
            .and_then(|f| order.iter().position(|x| *x == f));
        let n = order.len();
        let next = match (at, back) {
            (None, false) => 0,
            (None, true) => n - 1,
            (Some(i), false) => (i + 1) % n,
            (Some(i), true) => (i + n - 1) % n,
        };
        self.set_focus(Some(order[next]));
        true
    }

    /// The inputs of the frame that takes input (the top overlay, else the
    /// screen) that can take focus, in reading order: topmost, then leftmost,
    /// ties to the earlier layer. Hidden ones and those in a disabled instance
    /// are left out.
    fn tab_order(&self) -> Vec<NodeId> {
        let frame = self.overlays.last().map_or(self.screen, |o| o.frame);
        let mut out: Vec<(f64, f64, usize, NodeId)> = subtree_nodes(&self.doc, &[frame])
            .into_iter()
            .enumerate()
            .filter(|(_, id)| {
                self.inputs.iter().any(|(x, _)| x == id)
                    && self.doc.shown_through(*id)
                    && !self.disabled(*id)
            })
            .filter_map(|(i, id)| {
                let r = self.rect(id)? + self.drawn_shift(id);
                Some((r.y0, r.x0, i, id))
            })
            .collect();
        out.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then(a.1.total_cmp(&b.1))
                .then(a.2.cmp(&b.2))
        });
        out.into_iter().map(|(.., id)| id).collect()
    }

    /// Flip the boolean input instance `input` holds focus on, as a click does.
    fn flip(&mut self, input: NodeId) -> bool {
        let Some(var) = self
            .doc
            .get(input)
            .and_then(|n| n.play().input.clone())
            .filter(|i| i.property.is_some())
            .map(|i| i.var)
        else {
            return false;
        };
        let Some(Value::Boolean(b)) = self.doc.resolve_var(input, var) else {
            return false;
        };
        self.set_play(var, Value::Boolean(!b));
        true
    }
}

/// The side a move of `d` goes toward most.
fn side_of(d: Vec2) -> Side {
    match d.x.abs() >= d.y.abs() {
        true if d.x < 0.0 => Side::Left,
        true => Side::Right,
        false if d.y < 0.0 => Side::Up,
        false => Side::Down,
    }
}
