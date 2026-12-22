//! The player: the played copy, its play state, and the door it changes the copy
//! through.

use crate::anim::Anims;
use crate::take::Recording;
use mastik_core::kurbo::{Affine, Point, Rect, Size, Vec2};
use mastik_core::prototype::{self, FlowRef, OverlaySettings, Transition, Trigger};
use mastik_core::variable::{Cell, ModeId, Value, VarId, VarKind};
use mastik_core::{
    Document, IdSource, ItemId, NodeId, NodeKind, OpError, Resolved, Transaction,
    build::subtree_nodes, document::reserve_existing_ids,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::collections::BTreeMap;

/// Where play starts: a page's flow, or a frame with no flow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    Flow(FlowRef),
    Frame(NodeId),
}

/// Why play cannot start.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum StartError {
    #[error("the flow is not there")]
    NoFlow,
    #[error("the start frame is not there")]
    NoFrame,
}

/// Something the shell should say once, in its own corner.
#[derive(Clone, Debug, PartialEq)]
pub enum Notice {
    /// An action names a frame, layer, variable or script that is not there; it
    /// is skipped. Said once per action.
    Missing { layer: NodeId, action: ItemId },
    /// An expression does not read or evaluate; its action is skipped. Said once
    /// per action.
    Expression {
        layer: NodeId,
        action: ItemId,
        error: prototype::ExprError,
    },
    /// A script failed and what it did was rolled back.
    Script { name: String, message: String },
    /// A script asks for input, which an action cannot give; it was not run.
    ScriptNeedsInput { name: String },
    /// This player was built without scripts; *Run script* is skipped.
    ScriptsOff,
    /// An edit removed what play was showing or holding, and play fell back.
    Fallback(Fallback),
    /// Reactions set each other off past the depth the player follows.
    Loop,
    /// *Add row* on a table holding the most rows a table can; it is skipped.
    /// Said once per action.
    TableFull {
        layer: NodeId,
        action: ItemId,
        table: String,
    },
    /// A scroll trigger watches a frame that is gone, so it never fires. Said
    /// once per reaction, the first time its screen scrolls.
    ScrollFrameGone { layer: NodeId },
    /// A live edit reached a run being recorded: the take ended unkept, since
    /// its replay on one document could not reach what a run across two did.
    TakeEnded,
}

/// What an edit took away from under play.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fallback {
    /// The current frame: play went to the flow's start.
    Screen,
    /// An open overlay: it closed.
    Overlay,
    /// A variable: its play value went.
    Variable,
}

/// Where a [`Notice`] is said: the app's player, or an exported prototype.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Audience {
    App,
    Export,
}

impl Notice {
    /// The notice as one sentence, the same words in every player but for where
    /// scripts are missing.
    pub fn sentence(&self, at: Audience) -> String {
        match self {
            Notice::Missing { .. } => "An action names something not there; it was skipped".into(),
            Notice::Expression { error, .. } => format!("An expression does not read: {error}"),
            Notice::Script { name, message } => format!("{name} failed: {message}"),
            Notice::ScriptNeedsInput { name } => {
                format!("{name} asks for input, which play cannot give")
            }
            Notice::ScriptsOff => match at {
                Audience::App => "Scripts do not run in this player".into(),
                Audience::Export => "Scripts do not run in an exported prototype".into(),
            },
            Notice::Fallback(Fallback::Screen) => {
                "The frame playing was deleted; back to the start".into()
            }
            Notice::Fallback(Fallback::Overlay) => "The overlay showing was deleted".into(),
            Notice::Fallback(Fallback::Variable) => "A variable playing was deleted".into(),
            Notice::Loop => "Reactions set each other off too deep; stopped there".into(),
            Notice::ScrollFrameGone { .. } => {
                "A scroll trigger watches a frame that is gone; it never fires".into()
            }
            Notice::TakeEnded => "The document changed, so the take was not kept".into(),
            Notice::TableFull { table, .. } => format!(
                "Skipped Add row: {table} holds {} rows, the most a table can",
                mastik_core::words::grouped(mastik_core::chart::MAX_ROWS as u64)
            ),
        }
    }

    /// Whether the viewer is shown the notice at `at`, rather than only a
    /// console: in the app every one; in an exported prototype, which a viewer
    /// cannot fix, only missing scripts, which change what plays.
    pub fn shown(&self, at: Audience) -> bool {
        at == Audience::App || matches!(self, Notice::ScriptsOff)
    }
}

/// Something the engine cannot do itself and asks of the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    /// Open an `http`/`https` address in the browser.
    OpenUrl(String),
}

/// One row of the state card: a variable and what it holds now.
#[derive(Clone, Debug, PartialEq)]
pub struct ValueRow {
    pub var: VarId,
    pub name: String,
    pub kind: VarKind,
    /// Its play value, else its value in the mode in force at the screen frame.
    pub value: Value,
    /// Whether play set it.
    pub played: bool,
    /// The kit it comes from, `None` for the document's own.
    pub kit: Option<String>,
}

/// One row of the state card's modes: a collection of two modes or more and
/// the mode play reads on the screen shown.
#[derive(Clone, Debug, PartialEq)]
pub struct ModeRow {
    pub name: String,
    /// The kit it comes from, by id; `None` for the document's own.
    pub kit: Option<String>,
    /// Its modes in order, by id and name.
    pub modes: Vec<(mastik_core::variable::ModeId, String)>,
    pub current: mastik_core::variable::ModeId,
    /// Whether the screen sets a mode of it itself, which a pick for every
    /// page does not reach.
    pub screen_sets: bool,
}

/// One data set in the state card's *Opened rows*.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenedRow {
    pub data: mastik_core::list::DataSetId,
    pub name: String,
    /// The first [`mastik_core::list::MAX_DRAWN`] rows, each by its first
    /// cell: what the dropdown lists.
    pub rows: Vec<String>,
    /// The row open now: 0 until a tap or a pick opens another.
    pub current: usize,
    /// The open row by its first cell, which may lie past `rows`.
    pub open: String,
}

/// Why a value from the state card was not taken.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum ValueError {
    #[error("the variable is not there")]
    NoVariable,
    #[error("the value is not of the variable's kind")]
    WrongKind,
}

/// An overlay open over the screen.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Overlay {
    pub(crate) frame: NodeId,
    pub(crate) settings: OverlaySettings,
    /// The top-left of the layer that opened it, in screen space as it was
    /// drawn then: where a manual position is measured from.
    pub(crate) anchor: Point,
    /// The transition it opened with, played in reverse when *Back* closes it.
    pub(crate) transition: Transition,
}

/// A frame *Back* returns to, and the transition that left it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Visit {
    pub(crate) frame: NodeId,
    pub(crate) transition: Transition,
    /// Whether the navigation that left it kept scroll, so *Back* does too.
    pub(crate) keep: bool,
}

/// An `After` reaction waiting for its time.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Timer {
    pub(crate) due: f64,
    pub(crate) holder: NodeId,
    pub(crate) reaction: ItemId,
    /// The shown frame that holds it; the timer goes when the frame closes.
    pub(crate) frame: NodeId,
}

/// How deep reactions may set each other off (a variable change firing a
/// reaction that changes a variable…) before the player stops following.
pub(crate) const MAX_DEPTH: u32 = 16;

/// How many visits *Back*'s history keeps; past it the oldest goes, so an
/// auto-advancing screen left running does not grow it for ever.
pub(crate) const MAX_HISTORY: usize = 1000;

/// How many overlays may stand open at once; one past it is not opened, with a
/// `Loop` notice, so an *After* that opens overlays cannot grow the stack for
/// ever.
pub(crate) const MAX_OVERLAYS: usize = 64;

/// The shortest wait of an *After* started by a change of state or by a frame
/// a timer opened, in milliseconds: two states or two screens each changing
/// to the other after nothing would otherwise fire forever without time
/// moving.
const MIN_LOOP_MS: f64 = 16.0;

/// How many timers one tick fires at most. A tick that spans many turns of a
/// loop (a hidden player catching up) stops there; the loop goes on from now.
const MAX_FIRES: usize = 1024;

/// A prototype being played: a copy of the document and everything that exists
/// only while it plays.
///
/// The copy changes only through [`Player::commit`] — `Document::apply` after
/// `propagate::owed`, as the editor's commit door — with no history; ids it
/// mints come from the player's own actor. Time comes in through
/// [`Player::tick`] alone, so a run is a function of its inputs and their times.
pub struct Player {
    /// The document as the editor holds it: every edit the shell passes lands
    /// here too, so a refused edit can re-clone from it.
    pub(crate) base: Document,
    pub(crate) doc: Document,
    pub(crate) res: Resolved,
    pub(crate) ids: IdSource,
    pub(crate) start: Start,
    pub(crate) page: NodeId,
    pub(crate) screen: NodeId,
    pub(crate) history: Vec<Visit>,
    /// The visits dropped off the history's front past [`MAX_HISTORY`]: with its
    /// length, how deep the run has navigated ([`Player::depth`]).
    pub(crate) trimmed: usize,
    pub(crate) overlays: Vec<Overlay>,
    pub(crate) values: BTreeMap<VarId, Value>,
    /// Scroll offsets by scrolling frame, each positive into the content.
    pub(crate) scroll: FxHashMap<NodeId, Vec2>,
    /// How far each layer that follows the drag has been moved from where it
    /// is drawn: play state, kept for the run like a scroll offset.
    pub(crate) moved: FxHashMap<NodeId, Vec2>,
    /// Layers whose settle finished, waiting for their *Drop* reactions.
    pub(crate) drops: Vec<(NodeId, prototype::DropAt)>,
    /// The offsets as the scroll triggers last saw them, to tell a crossing.
    pub(crate) scroll_seen: FxHashMap<NodeId, Vec2>,
    /// The variant main each instance play switched was switched to, carried
    /// across a re-clone.
    pub(crate) states: FxHashMap<NodeId, NodeId>,
    /// The modes *Set mode* gave each page or frame, one per collection it set
    /// and no other, given again after a live edit or a re-clone.
    pub(crate) modes: FxHashMap<NodeId, Vec<mastik_core::variable::ModeId>>,
    pub(crate) played: crate::rows::Played,
    /// The size each screen is laid out at in place of its own (a page's
    /// device, or the room under *Responsive*); `None` as drawn.
    pub(crate) play_size: Option<Size>,
    /// Instances showing an interaction state (hover, pressed) by themselves,
    /// with the main to return to.
    pub(crate) auto: FxHashMap<NodeId, NodeId>,
    /// The layers bound as inputs.
    pub(crate) inputs: Vec<(NodeId, prototype::Input)>,
    /// The layers with a scroll effect, found as play starts and after a live
    /// edit, so a frame's scene need not look for them.
    pub(crate) effects: Vec<NodeId>,
    pub(crate) hand: crate::input::Pointer,
    pub(crate) timers: Vec<Timer>,
    /// Set while a timer's reaction runs: an *After* a frame it opens starts
    /// waits at least [`MIN_LOOP_MS`], so two screens navigating to each other
    /// after nothing still let time move.
    timed: bool,
    /// Milliseconds since play started.
    pub(crate) now: f64,
    pub(crate) anims: Anims,
    /// The keyframe timelines: each shown owner's clock, kept by id.
    pub(crate) timelines: crate::timeline::Timelines,
    pub(crate) outbox: Outbox,
    pub(crate) recording: Option<Recording>,
    /// When a click on nothing last flashed the hints.
    pub(crate) flash: Option<f64>,
    pub(crate) depth: u32,
}

/// What play holds for the shell until it asks: notices, what scripts
/// printed, requests, and the nodes whose drawing changed.
#[derive(Default)]
pub(crate) struct Outbox {
    pub(crate) notices: Vec<Notice>,
    pub(crate) noticed: FxHashSet<(NodeId, ItemId)>,
    pub(crate) log: Vec<String>,
    pub(crate) requests: Vec<Request>,
    pub(crate) dirty: FxHashSet<NodeId>,
}

impl Player {
    /// Start playing `doc` from `start`, minting any id from `actor`, which must
    /// be the player's own.
    pub fn new(doc: &Document, start: Start, actor: u64) -> Result<Player, StartError> {
        let (page, frame, modes, cells) = resolve_start(doc, start)?;
        let mut ids = IdSource::new(actor);
        reserve_existing_ids(doc, &mut ids);
        let mut copy = doc.clone();
        let res = Resolved::settled(&mut copy);
        let mut p = Player {
            base: doc.clone(),
            doc: copy,
            res,
            ids,
            start,
            page,
            screen: frame,
            history: Vec::new(),
            trimmed: 0,
            overlays: Vec::new(),
            values: BTreeMap::new(),
            scroll: FxHashMap::default(),
            scroll_seen: FxHashMap::default(),
            moved: FxHashMap::default(),
            drops: Vec::new(),
            states: FxHashMap::default(),
            modes: FxHashMap::default(),
            played: Default::default(),
            play_size: None,
            auto: FxHashMap::default(),
            inputs: Vec::new(),
            effects: Vec::new(),
            hand: Default::default(),
            timers: Vec::new(),
            timed: false,
            now: 0.0,
            anims: Anims::default(),
            timelines: Default::default(),
            outbox: Default::default(),
            recording: None,
            flash: None,
            depth: 0,
        };
        p.prepare();
        // A flow's starting modes are set as *Set mode* sets them everywhere.
        for mode in modes {
            let at = p.everywhere(mode);
            p.set_mode_on(&at, mode);
        }
        for (var, cell) in cells {
            let value = match cell {
                Cell::Alias(to) => p.doc.resolve_var(frame, to),
                Cell::Not(to) => match p.doc.resolve_var(frame, to) {
                    Some(Value::Boolean(b)) => Some(Value::Boolean(!b)),
                    _ => None,
                },
                Cell::Color(c) => Some(Value::Color(c)),
                Cell::Number(n) => Some(Value::Number(n)),
                Cell::Boolean(b) => Some(Value::Boolean(b)),
                Cell::String(s) => Some(Value::String(s)),
            };
            if let Some(v) = value {
                p.values.insert(var, v);
            }
        }
        p.apply_values();
        p.sync_all_inputs();
        p.on_open(frame);
        Ok(p)
    }

    /// Play again from the start, on a fresh copy of the document as it now is.
    /// A recording in progress stops.
    pub fn restart(&mut self) {
        self.restarted();
    }

    /// [`Player::restart`], answering whether it did: not when the start no
    /// longer resolves, which a live edit prevents unless no frame is left.
    pub(crate) fn restarted(&mut self) -> bool {
        let actor = self.ids.actor();
        let (size, touch, reduce) = (self.play_size, self.hand.touch, self.timelines.reduce);
        let Ok(fresh) = Player::new(&self.base, self.start, actor) else {
            return false;
        };
        *self = fresh;
        self.set_play_size(size);
        // The pointer is the same hand, and motion as reduced, after a restart.
        self.hand.touch = touch;
        self.timelines.reduce = reduce;
        true
    }

    /// Lay each screen out at `size` from now on, in place of its own, through
    /// its frame's layout and width queries (a page's device, or the room
    /// under *Responsive*);
    /// `None` puts it back as drawn. The copy alone changes, never the
    /// document. Answers whether anything changed; a take being recorded
    /// records a change as [`Input::PlaySize`](crate::Input::PlaySize).
    pub fn set_play_size(&mut self, size: Option<Size>) -> bool {
        let size = size.filter(|s| {
            s.width.is_finite() && s.height.is_finite() && s.width >= 1.0 && s.height >= 1.0
        });
        if size == self.play_size {
            return false;
        }
        if let Some(r) = &mut self.recording {
            r.inputs.push((self.now, crate::Input::PlaySize(size)));
        }
        self.play_size = size;
        self.fit_screen(self.screen);
        self.rehover();
        true
    }

    /// The size each screen is laid out at, `None` as drawn.
    pub fn play_size(&self) -> Option<Size> {
        self.play_size
    }

    /// Give frame `id` of the copy the play size, or its own size back.
    pub(crate) fn fit_screen(&mut self, id: NodeId) {
        let own = self.base.get(id).and_then(|n| n.kind().box_size());
        let Some(want) = self.play_size.or(own) else {
            return;
        };
        let now = self.doc.get(id).and_then(|n| n.kind().box_size());
        if now.is_none() || now == Some(want) {
            return;
        }
        let tx = Transaction(vec![mastik_core::Operation::SetGeometry {
            id,
            geometry: mastik_core::op::GeometryPatch::Size(want),
        }]);
        let _ = self.commit(tx);
    }

    /// What play has made of the document — the copy to draw.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The copy's derived state, to draw with.
    pub fn resolved(&self) -> &Resolved {
        &self.res
    }

    /// Where play started.
    pub fn start(&self) -> Start {
        self.start
    }

    /// The frame on screen.
    pub fn screen(&self) -> NodeId {
        self.screen
    }

    /// The page the screen frame is on.
    pub fn page(&self) -> NodeId {
        self.page
    }

    /// The open overlays, bottom first.
    pub fn overlays(&self) -> Vec<NodeId> {
        self.overlays.iter().map(|o| o.frame).collect()
    }

    /// The frames *Back* walks, oldest first.
    pub fn history(&self) -> Vec<NodeId> {
        self.history.iter().map(|v| v.frame).collect()
    }

    /// A scrolling frame's offset into its content.
    pub fn scroll_offset(&self, frame: NodeId) -> Vec2 {
        self.scroll.get(&frame).copied().unwrap_or(Vec2::ZERO)
    }

    /// Milliseconds since play started.
    pub fn now(&self) -> f64 {
        self.now
    }

    /// The input holding focus, if any: a text being typed into, while plain
    /// keys are text, or an input instance, which Space and Enter flip. Escape
    /// leaves either; Tab and Shift+Tab move between the inputs.
    pub fn focused(&self) -> Option<NodeId> {
        self.hand.focus
    }

    /// Whether a drag is under way that nothing in the prototype took — no
    /// swipe, drag reaction, following layer or scrolling frame — so a shell
    /// scrolls its own stage with it, as a phone's finger expects.
    pub fn drag_left(&self) -> bool {
        self.hand
            .press
            .as_ref()
            .is_some_and(|p| p.dragging && !p.taken)
    }

    /// Whether anything will change without input: a transition, a timer, the
    /// hints' flash. A shell may stop ticking while this is false.
    pub fn is_moving(&self) -> bool {
        let (playing, due) = self.timelines_due();
        !self.anims.is_empty()
            || !self.timers.is_empty()
            || self.flash.is_some()
            || self.gesture_due().is_some()
            || playing
            || due.is_some()
    }

    /// Whether something changes every frame now: a transition, a timeline or
    /// the hints' flash. A shell draws continuously only while this is true.
    pub fn is_animating(&self) -> bool {
        self.scene_moves() || self.flash.is_some()
    }

    /// Whether the scene changes every frame now: a transition or a timeline.
    /// [`Self::is_animating`] without the hints' flash, which a shell draws
    /// on its own.
    pub fn scene_moves(&self) -> bool {
        !self.anims.is_empty() || self.timelines_due().0
    }

    /// When, in play's clock (`now()`), the next timer, held gesture or
    /// timeline start is due: between them a shell need not draw until then.
    pub fn next_due(&self) -> Option<f64> {
        let timer = self.timers.iter().map(|t| t.due).min_by(f64::total_cmp);
        [timer, self.gesture_due(), self.timelines_due().1]
            .into_iter()
            .flatten()
            .min_by(f64::total_cmp)
    }

    /// Whether the document holds a *Run script* action anywhere, so the shell
    /// can show the scripts disclosure when play starts.
    pub fn has_scripts(&self) -> bool {
        self.doc.node_ids().any(|id| {
            self.doc.get(id).is_some_and(|n| {
                n.reactions().iter().any(|r| {
                    let mut any = false;
                    each_action(&r.value.actions, &mut |a| {
                        any |= matches!(a, prototype::Action::RunScript { .. })
                    });
                    any
                })
            })
        })
    }

    /// The notices raised since last asked, oldest first.
    pub fn take_notices(&mut self) -> Vec<Notice> {
        std::mem::take(&mut self.outbox.notices)
    }

    /// What scripts printed and how they failed, oldest first.
    pub fn log(&self) -> &[String] {
        &self.outbox.log
    }

    /// The requests made since last asked.
    pub fn take_requests(&mut self) -> Vec<Request> {
        std::mem::take(&mut self.outbox.requests)
    }

    /// Every node of the copy whose drawing changed since last asked: what the
    /// shell's renderer must redraw. A transition's patches are not in it.
    pub fn take_dirty(&mut self) -> Vec<NodeId> {
        self.outbox.dirty.drain().collect()
    }

    /// Advance play's clock by `ms`: due timers and gestures (a held click, a
    /// long press) fire at their own times, and transitions move on.
    pub fn tick(&mut self, ms: f64) {
        let until = self.now + ms.max(0.0);
        for _ in 0..MAX_FIRES {
            let next = self
                .timers
                .iter()
                .enumerate()
                .filter(|(_, t)| t.due <= until)
                .min_by(|a, b| a.1.due.total_cmp(&b.1.due))
                .map(|(i, t)| (i, t.due));
            let gesture = self.gesture_due().filter(|d| *d <= until);
            match (next, gesture) {
                (None, None) => break,
                (Some((_, t)), Some(g)) if g <= t => {
                    self.now = self.now.max(g);
                    self.advance_anims();
                    self.fire_gestures();
                }
                (None, Some(g)) => {
                    self.now = self.now.max(g);
                    self.advance_anims();
                    self.fire_gestures();
                }
                (Some((i, _)), _) => {
                    let timer = self.timers.remove(i);
                    self.now = self.now.max(timer.due);
                    self.advance_anims();
                    self.fire_timer(timer);
                }
            }
            self.fire_drops();
            self.check_scrolls();
        }
        self.now = until;
        self.advance_anims();
        self.fire_drops();
        self.check_scrolls();
        self.start_shown();
        if self
            .flash
            .is_some_and(|f| self.now - f >= crate::anim::FLASH_MS)
        {
            self.flash = None;
        }
    }

    /// The state card's rows: every variable, its current value, and whether
    /// play set it.
    pub fn values(&self) -> Vec<ValueRow> {
        self.doc
            .variables()
            .iter()
            .filter_map(|v| {
                Some(ValueRow {
                    var: v.id,
                    name: v.name.clone(),
                    kind: v.kind,
                    value: self.doc.resolve_var(self.screen, v.id)?,
                    played: self.values.contains_key(&v.id),
                    kit: v.kit().map(str::to_owned),
                })
            })
            .collect()
    }

    /// The state card's modes: each collection with two modes or more, the
    /// document's then the kits', and the mode it reads on the screen shown.
    pub fn modes(&self) -> Vec<ModeRow> {
        let t = self.doc.variables();
        let screen_modes = self.doc.get(self.screen).map(|n| n.modes().to_vec());
        t.switchable()
            .into_iter()
            .filter_map(|s| {
                Some(ModeRow {
                    name: s.name.clone(),
                    kit: s.owner.kit().map(str::to_owned),
                    modes: s.modes.iter().map(|(m, n)| (*m, n.to_string())).collect(),
                    current: self.doc.mode_of_at(self.screen, s.owner)?,
                    screen_sets: screen_modes
                        .as_ref()
                        .is_some_and(|ms| ms.iter().any(|m| t.owner_of(*m) == Some(s.owner))),
                })
            })
            .collect()
    }

    /// The collection picked by width and the mode the screen's play width
    /// picks in it, by name, while that differs from the mode its drawn width
    /// picks: why a resized or turned screen changed. `None` when the screen
    /// does not pick by width (a pin, a component, no such collection).
    pub fn width_pick(&self) -> Option<(String, String)> {
        let picked = self.doc.width_pick(self.screen)?;
        if self.base.width_mode(self.screen) == Some(picked) {
            return None;
        }
        let c = self.doc.variables().by_width()?;
        let mode = c.modes.iter().find(|m| m.id == picked)?;
        Some((c.name.clone(), mode.name.clone()))
    }

    /// The state card's *Opened rows*: one per data set an *Opened row* list
    /// reads, in the document's order.
    pub fn opened_rows(&self) -> Vec<OpenedRow> {
        use mastik_core::list::{self, Rows};
        let lists: Vec<list::List> = list::lists(&self.doc)
            .into_iter()
            .filter_map(|l| self.doc.get(l)?.list().cloned())
            .filter(|l| l.rows == Rows::Opened)
            .collect();
        self.doc
            .data_sets()
            .iter()
            .filter_map(|d| {
                let l = lists.iter().find(|l| l.data == d.id)?;
                // The row by its first column, the cell a person reads it by.
                let label =
                    |r: &Vec<String>| r.first().map(|c| c.trim().to_string()).unwrap_or_default();
                let rows = d
                    .table
                    .rows
                    .iter()
                    .take(list::MAX_DRAWN)
                    .map(label)
                    .collect();
                let current = l.opened.min(d.table.rows.len().saturating_sub(1));
                Some(OpenedRow {
                    data: d.id,
                    name: d.name.clone(),
                    rows,
                    current,
                    open: d.table.rows.get(current).map(label).unwrap_or_default(),
                })
            })
            .collect()
    }

    /// Set a variable's play value from the state card. Reactions to the change
    /// fire, and a take being recorded records it.
    pub fn set_value(&mut self, var: VarId, value: Value) -> Result<(), ValueError> {
        let Some(kind) = self.doc.variables().kind_of(var) else {
            return Err(ValueError::NoVariable);
        };
        if kind_of(&value) != kind {
            return Err(ValueError::WrongKind);
        }
        self.input(crate::Input::SetValue { var, value });
        Ok(())
    }

    // ── The play door ────────────────────────────────────────────────────────

    /// Change the copy: what the components owe `tx` appended, then applied, and
    /// the derived state updated. No history, no autosave.
    pub(crate) fn commit(&mut self, mut tx: Transaction) -> Result<(), OpError> {
        mastik_core::propagate::owed(&self.doc, &mut tx, &mut self.ids);
        let out = self.doc.apply(&tx)?;
        // The editor's chart rule, so a chart the write itself touched (moved
        // onto a set, or dirtied while reading one) follows too.
        let charts = mastik_core::list::chart_follow_ops(&self.doc, &tx, &out.dirty);
        self.res.update(&self.doc, &out.dirty);
        self.outbox.dirty.extend(out.dirty.0);
        // Before the settle, which makes a chart's parts again once its
        // description changed.
        if !charts.is_empty()
            && let Ok(out) = self.doc.apply(&Transaction(charts))
        {
            self.res.update(&self.doc, &out.dirty);
            self.outbox.dirty.extend(out.dirty.0);
        }
        let settled = self.res.settle(&mut self.doc);
        self.outbox.dirty.extend(settled.0);
        self.follow_tables(&tables_written(&tx));
        Ok(())
    }

    /// Every chart over the tables `sets` brought onto its table and every list
    /// over them made again on the copy, as the editor follows a table edit:
    /// after a row action or a script writes one in play.
    pub(crate) fn follow_tables(&mut self, sets: &[mastik_core::list::DataSetId]) {
        use mastik_core::list;
        if sets.is_empty() {
            return;
        }
        // Whatever wrote it, a row action or a script, the first write of a run
        // remembers the document's table: the state card's *Tables*, and what a
        // live edit compares against to keep the played rows.
        for set in sets {
            if let Some(b) = self.base.data_set(*set) {
                self.played
                    .tables
                    .entry(*set)
                    .or_insert_with(|| b.table.clone());
            }
        }
        let mut charted = false;
        for &set in sets {
            if self.doc.data_set(set).is_none() {
                continue;
            }
            let charts: Vec<mastik_core::Operation> = list::charts_over(&self.doc, set)
                .into_iter()
                .filter_map(|id| list::chart_follow_op(&self.doc, id))
                .collect();
            if !charts.is_empty()
                && let Ok(out) = self.doc.apply(&Transaction(charts))
            {
                self.res.update(&self.doc, &out.dirty);
                self.outbox.dirty.extend(out.dirty.0);
                charted = true;
            }
            for l in mastik_core::verbs::readers(&self.doc, set).0 {
                self.regenerate_list(l);
            }
        }
        // A chart whose description changed is made again by a settle.
        if charted {
            let settled = self.res.settle(&mut self.doc);
            self.outbox.dirty.extend(settled.0);
        }
        // A list a write emptied hides its template, one it filled shows it.
        self.hide_empty_templates();
    }

    /// Make again each list in `lists` a script run left out of date (its
    /// template written, `list::touched`), but those over a table in `tables`,
    /// which [`Self::follow_tables`] already made again.
    #[cfg(feature = "scripts")]
    pub(crate) fn follow_lists(
        &mut self,
        lists: &[NodeId],
        tables: &[mastik_core::list::DataSetId],
    ) {
        let mut made = false;
        for &l in lists {
            let over = self.doc.get(l).and_then(|n| n.list()).map(|x| x.data);
            if over.is_none_or(|set| tables.contains(&set)) {
                continue;
            }
            self.regenerate_list(l);
            made = true;
        }
        if made {
            self.hide_empty_templates();
        }
    }

    /// A tap inside a list's row opens that row of its data set: every list
    /// over the same data set showing *Opened row* is made again on the copy to
    /// show it (`mastik_core::list`). Nothing for a layer in no list row.
    pub(crate) fn open_row(&mut self, id: NodeId) {
        use mastik_core::list;
        let Some((at, _, row)) = list::row_at(&self.doc, id) else {
            return;
        };
        let Some(data) = self.doc.get(at).and_then(|n| n.list()).map(|l| l.data) else {
            return;
        };
        self.open_data_row(data, row);
    }

    /// Row `row` of data set `data` opened: every list over it showing *Opened
    /// row* made again on the copy to show it.
    pub(crate) fn open_data_row(&mut self, data: mastik_core::list::DataSetId, row: usize) {
        use mastik_core::list::{self, Rows};
        self.played.opened.insert(data, row);
        let targets: Vec<(NodeId, list::List)> = list::lists(&self.doc)
            .into_iter()
            .filter_map(|l| {
                let x = self.doc.get(l)?.list()?;
                (x.data == data && x.rows == Rows::Opened && x.opened != row)
                    .then(|| (l, x.clone()))
            })
            .collect();
        for (l, x) in targets {
            let tx = Transaction(vec![mastik_core::Operation::SetList {
                id: l,
                list: Some(Box::new(list::List { opened: row, ..x })),
            }]);
            if self.commit(tx).is_err() {
                continue;
            }
            self.regenerate_list(l);
        }
    }

    /// List `l` made again on the copy from its description and data set.
    pub(crate) fn regenerate_list(&mut self, l: NodeId) {
        use mastik_core::list;
        self.played.remade += 1;
        let (doc, res, ids, dirty) = (
            &mut self.doc,
            &mut self.res,
            &mut self.ids,
            &mut self.outbox.dirty,
        );
        // A regeneration the rules refuse leaves the list showing its last rows.
        let _ = list::regenerate(doc, l, ids, |doc, tx| {
            let out = doc.apply(&tx)?;
            res.update(doc, &out.dirty);
            dirty.extend(out.dirty.0);
            Ok::<(), OpError>(())
        });
        let settled = self.res.settle(&mut self.doc);
        self.outbox.dirty.extend(settled.0);
        self.take_up_copies(l);
    }

    /// List `l`'s copies, just made again, taken up as `prepare` and a frame's
    /// opening take up a layer: what pointed into the old copies dropped, and
    /// the new ones' inputs, scroll effects and tracks found and, in a shown
    /// frame, their *After* reactions and clocks started, so a looping row
    /// state goes on looping and the rows stay on the timeline.
    fn take_up_copies(&mut self, l: NodeId) {
        let doc = &self.doc;
        self.timers.retain(|t| doc.get(t.holder).is_some());
        self.inputs.retain(|(id, _)| doc.get(*id).is_some());
        self.effects.retain(|id| doc.get(*id).is_some());
        let copies = doc
            .get(l)
            .and_then(|n| n.list())
            .map(|x| x.copies.clone())
            .unwrap_or_default();
        let frame = self.frame_of(l).filter(|f| self.shown().contains(f));
        for id in subtree_nodes(&self.doc, &copies) {
            let Some(n) = self.doc.get(id) else { continue };
            if let Some(input) = n.play().input.clone() {
                self.inputs.push((id, input));
            }
            if n.play().scroll_effect.is_some() {
                self.effects.push(id);
            }
            let Some(frame) = frame else { continue };
            for r in n.reactions() {
                if let Trigger::After { ms } = r.value.trigger {
                    // Floored as `rearm` floors: a row's *After* that writes its
                    // own table makes the list again, and would otherwise fire
                    // again at once, without time moving.
                    self.timers.push(Timer {
                        due: self.now + f64::from(ms).max(MIN_LOOP_MS),
                        holder: id,
                        reaction: r.id,
                        frame,
                    });
                }
            }
        }
        self.inputs.sort_by_key(|(id, _)| *id);
        self.inputs.dedup_by_key(|(id, _)| *id);
        self.effects.sort();
        self.effects.dedup();
        self.take_up_timelines(&copies, frame);
    }

    /// Every list whose filter reads `var` (any variable, for `None`: a mode
    /// changed) made again on the copy, so a chip or a search narrows it. An
    /// *Opened row* list keeps its row.
    pub(crate) fn refilter(&mut self, var: Option<VarId>) {
        use mastik_core::list;
        let lists: Vec<NodeId> = list::lists(&self.doc)
            .into_iter()
            .filter(|l| {
                self.doc.get(*l).and_then(|n| n.list()).is_some_and(|x| {
                    let vars = x.filter_vars();
                    !x.rows.is_one_row() && var.map_or(!vars.is_empty(), |v| vars.contains(&v))
                })
            })
            .collect();
        if lists.is_empty() {
            return;
        }
        for l in lists {
            self.regenerate_list(l);
        }
        self.hide_empty_templates();
    }

    /// Each row play opened, opened again on the copy; a data set the copy no
    /// longer has is forgotten.
    pub(crate) fn reopen_rows(&mut self) {
        self.played
            .opened
            .retain(|d, _| self.doc.data_set(*d).is_some());
        let opened: Vec<_> = self.played.opened.iter().map(|(d, r)| (*d, *r)).collect();
        for (data, row) in opened {
            self.open_data_row(data, row);
        }
    }

    /// Put the play values into the copy's table and lay out what reads them.
    pub(crate) fn apply_values(&mut self) {
        let dirty = self.doc.set_play_values(self.values.clone());
        self.res.update(&self.doc, &dirty);
        self.outbox.dirty.extend(dirty.0);
    }

    /// What the copy needs before play: the inputs found, and each input text
    /// layer's content bound to its variable so typing shows.
    pub(crate) fn prepare(&mut self) {
        self.inputs = self
            .doc
            .node_ids()
            .filter_map(|id| Some((id, self.doc.get(id)?.play().input.clone()?)))
            .collect();
        self.inputs.sort_by_key(|(id, _)| *id);
        self.effects = self
            .doc
            .node_ids()
            .filter(|id| {
                self.doc
                    .get(*id)
                    .is_some_and(|n| n.play().scroll_effect.is_some())
            })
            .collect();
        self.effects.sort();
        self.find_tracks();
        let mut binds = Vec::new();
        for (id, input) in &self.inputs {
            let Some(n) = self.doc.get(*id) else { continue };
            let text = matches!(n.kind(), NodeKind::Text { .. });
            let string = self.doc.variables().kind_of(input.var) == Some(VarKind::String);
            let mut vars = n.text_vars();
            let slot = mastik_core::variable::TEXT_CONTENT;
            if input.property.is_none() && text && string && vars[slot] != Some(input.var) {
                vars[slot] = Some(input.var);
                binds.push(mastik_core::Operation::SetTextVars { id: *id, vars });
            }
        }
        if !binds.is_empty() {
            // A binding the door refuses leaves the layer showing its own text.
            let _ = self.commit(Transaction(binds));
        }
        self.hide_empty_templates();
    }

    /// A list drawing no row — an empty table, or no row passing its filter —
    /// draws nothing in play: its template, kept on the canvas to be edited, is
    /// hidden on the copy, and shown again as the document has it once a row
    /// shows. A list whose data set is missing keeps the rows it has.
    fn hide_empty_templates(&mut self) {
        use mastik_core::list;
        let mut shows = Vec::new();
        for l in list::lists(&self.doc) {
            let Some(x) = self.doc.get(l).and_then(|n| n.list()) else {
                continue;
            };
            let Some(t) = list::template(&self.doc, l) else {
                continue;
            };
            if self.doc.data_set(x.data).is_none() {
                continue;
            }
            let want = !list::shown(&self.doc, l).is_empty()
                && self.base.get(t).is_none_or(|n| n.visible());
            if self.doc.get(t).is_some_and(|n| n.visible() != want) {
                shows.push(mastik_core::Operation::SetVisible {
                    id: t,
                    visible: want,
                });
            }
        }
        if !shows.is_empty() {
            // A refusal leaves the template drawn, as the canvas draws it.
            let _ = self.commit(Transaction(shows));
        }
    }

    /// Say `notice` about `action` on `layer` once.
    pub(crate) fn notice_once(&mut self, layer: NodeId, action: ItemId, notice: Notice) {
        if self.outbox.noticed.insert((layer, action)) {
            self.outbox.notices.push(notice);
        }
    }

    // ── Geometry ─────────────────────────────────────────────────────────────

    /// Whether `id` is a frame, which a navigation or an overlay can show.
    pub(crate) fn is_frame(&self, id: NodeId) -> bool {
        self.doc
            .get(id)
            .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
    }

    /// The size `frame` is drawn at.
    pub(crate) fn size(&self, frame: NodeId) -> Size {
        self.res
            .used_kind(&self.doc, frame)
            .and_then(NodeKind::box_size)
            .or_else(|| self.res.world_bounds(frame).map(|r| r.size()))
            .unwrap_or(Size::ZERO)
    }

    /// `id`'s top-left in world space.
    pub(crate) fn origin(&self, id: NodeId) -> Point {
        self.res
            .world_transform(id)
            .map_or(Point::ZERO, |t| t * Point::ZERO)
    }

    /// The box `id` takes in world space, before any scroll: its own box for a
    /// layer that has one, else its bounds.
    pub(crate) fn rect(&self, id: NodeId) -> Option<Rect> {
        let kind = self.res.used_kind(&self.doc, id)?;
        match kind.box_size() {
            Some(size) => Some(
                self.res
                    .world_transform(id)?
                    .transform_rect_bbox(Rect::from_origin_size(Point::ZERO, size)),
            ),
            None => self.res.world_bounds(id),
        }
    }

    /// Whether world point `w` lies in `id` as drawn: in its box, turned with
    /// it and at the size its tracks give it, for a layer with a box; in its
    /// bounds otherwise. `None` when the layer has neither.
    pub(crate) fn hits(&self, id: NodeId, w: Point) -> Option<bool> {
        let kind = self.res.used_kind(&self.doc, id)?;
        match kind.box_size() {
            Some(size) => {
                let size = self.size_now(id).unwrap_or(size);
                let t = self.res.world_transform(id)?;
                if t.determinant().abs() < 1e-9 {
                    return Some(false);
                }
                Some(Rect::from_origin_size(Point::ZERO, size).contains(t.inverse() * w))
            }
            None => Some(self.res.world_bounds(id)?.contains(w)),
        }
    }

    /// Where overlay `o` is drawn in screen space.
    pub(crate) fn overlay_at(&self, o: &Overlay) -> Point {
        use prototype::OverlayPosition as P;
        let (s, f) = (self.size(self.screen), self.size(o.frame));
        let (cx, cy) = ((s.width - f.width) / 2.0, (s.height - f.height) / 2.0);
        let (right, bottom) = (s.width - f.width, s.height - f.height);
        match o.settings.position {
            P::Centre => Point::new(cx, cy),
            P::TopLeft => Point::new(0.0, 0.0),
            P::TopCentre => Point::new(cx, 0.0),
            P::TopRight => Point::new(right, 0.0),
            P::BottomLeft => Point::new(0.0, bottom),
            P::BottomCentre => Point::new(cx, bottom),
            P::BottomRight => Point::new(right, bottom),
            P::Manual { x, y } => o.anchor + Vec2::new(x, y),
        }
    }

    /// `id`'s top-left in screen space as drawn now: in the shown frame holding
    /// it, moved by that frame's place (an overlay's), by any scroll above it
    /// and by the poses on it and above it. The screen's origin when no shown
    /// frame holds it.
    pub(crate) fn drawn_corner(&self, id: NodeId) -> Point {
        let Some(frame) = self.frame_of(id) else {
            return Point::ZERO;
        };
        let at = match self.overlays.iter().find(|o| o.frame == frame) {
            Some(o) => self.overlay_at(o),
            None => Point::ZERO,
        };
        let corner = self
            .drawn_rect(id)
            .map_or(self.origin(id) + self.drawn_shift(id), |r| r.origin());
        corner + (at - self.origin(frame))
    }

    /// The world box around `id` as drawn now: at the size its tracks give it,
    /// moved by the scrolls above it, and taken through its pose, its scroll
    /// effect and those of the layers above it, as hit testing takes a point
    /// back. `None` when it has no box or bounds.
    pub(crate) fn drawn_rect(&self, id: NodeId) -> Option<Rect> {
        let sized = self.size_now(id).and_then(|size| {
            let t = self.res.world_transform(id)?;
            Some(t.transform_rect_bbox(Rect::from_origin_size(Point::ZERO, size)))
        });
        let rect = sized.or_else(|| self.rect(id))? + self.drawn_shift(id);
        let mut posed = Affine::IDENTITY;
        for x in self.doc.self_and_ancestors(id) {
            let shift = self.drawn_shift(x);
            let delta = self.motion_delta(x, shift);
            if let Some(d) = delta {
                posed = d * posed;
            }
            if let Some(m) = self.effect_world(x, self.rect(x).map(|r| r + shift), shift, delta) {
                posed = m * posed;
            }
        }
        Some(posed.transform_rect_bbox(rect))
    }

    /// The frames shown and acted on, bottom first: the screen, then each overlay.
    pub(crate) fn shown(&self) -> Vec<NodeId> {
        std::iter::once(self.screen)
            .chain(self.overlays.iter().map(|o| o.frame))
            .collect()
    }

    /// The shown frame holding `id`.
    pub(crate) fn frame_of(&self, id: NodeId) -> Option<NodeId> {
        let shown = self.shown();
        self.doc.self_and_ancestors(id).find(|x| shown.contains(x))
    }

    // ── Opening and closing frames ───────────────────────────────────────────

    /// A frame has opened: its *frame opens* reactions run and its timers start.
    /// A timer a list's new copy already started (`take_up_copies`, as play
    /// sets its starting modes) is not started twice.
    pub(crate) fn on_open(&mut self, frame: NodeId) {
        self.start_timeline(frame);
        let nodes = subtree_nodes(&self.doc, &[frame]);
        let floor = if self.timed { MIN_LOOP_MS } else { 0.0 };
        let mut opens = Vec::new();
        for id in nodes {
            let Some(n) = self.doc.get(id) else { continue };
            for r in n.reactions() {
                let timed = |t: &Timer| t.holder == id && t.reaction == r.id;
                match r.value.trigger {
                    Trigger::FrameOpens => opens.push((id, r.id)),
                    Trigger::After { .. } if self.timers.iter().any(timed) => {}
                    Trigger::After { ms } => self.timers.push(Timer {
                        due: self.now + f64::from(ms).max(floor),
                        holder: id,
                        reaction: r.id,
                        frame,
                    }),
                    _ => {}
                }
            }
        }
        for (id, reaction) in opens {
            self.run_reaction(id, reaction, None);
        }
    }

    /// A frame has closed: its timers go and its timeline stops.
    pub(crate) fn on_close(&mut self, frame: NodeId) {
        self.timers.retain(|t| t.frame != frame);
        self.stop_timeline(frame);
    }

    /// `instance` has changed state: the timers its old state started go, and
    /// the *After* reactions of the state it shows now start. A variant whose
    /// *After* changes its instance to the next variant therefore loops for as
    /// long as its frame is shown.
    pub(crate) fn rearm(&mut self, instance: NodeId) {
        let nodes = subtree_nodes(&self.doc, &[instance]);
        self.timers.retain(|t| !nodes.contains(&t.holder));
        let Some(frame) = self.frame_of(instance) else {
            return;
        };
        for id in nodes {
            let Some(n) = self.doc.get(id) else { continue };
            for r in n.reactions() {
                if let Trigger::After { ms } = r.value.trigger {
                    self.timers.push(Timer {
                        due: self.now + f64::from(ms).max(MIN_LOOP_MS),
                        holder: id,
                        reaction: r.id,
                        frame,
                    });
                }
            }
        }
    }

    fn fire_timer(&mut self, timer: Timer) {
        if !self.shown().contains(&timer.frame) {
            return;
        }
        let was = std::mem::replace(&mut self.timed, true);
        self.run_reaction(timer.holder, timer.reaction, None);
        self.timed = was;
    }

    // ── Values ───────────────────────────────────────────────────────────────

    /// Set `var`'s play value. When it changes what the variable reads, the
    /// copy is laid out again, inputs bound to it follow, and *variable changes*
    /// reactions fire.
    pub(crate) fn set_play(&mut self, var: VarId, value: Value) {
        if self.doc.variables().kind_of(var) != Some(kind_of(&value)) {
            return;
        }
        let was = self.reading(var);
        self.values.insert(var, value.clone());
        self.apply_values();
        self.changed_since(was);
    }

    /// Put `var`'s play value back to `was` (none: its modes'), as a hover's end
    /// does.
    pub(crate) fn restore_value(&mut self, var: VarId, was: Option<Value>) {
        let before = self.reading(var);
        match was {
            Some(v) => self.values.insert(var, v),
            None => self.values.remove(&var),
        };
        self.apply_values();
        self.changed_since(before);
    }

    /// `var` and every variable reading it through aliases and opposites, each
    /// with what it reads now: what [`Self::changed_since`] compares against
    /// once a play value is written.
    fn reading(&self, var: VarId) -> Vec<(VarId, Option<Value>)> {
        self.readers(var)
            .into_iter()
            .map(|v| (v, self.doc.resolve_var(self.screen, v)))
            .collect()
    }

    /// [`readers`] in the copy.
    pub(crate) fn readers(&self, var: VarId) -> Vec<VarId> {
        readers(&self.doc, var)
    }

    /// [`Self::changed`] for each of `was` that reads otherwise now: a toggle
    /// of a boolean reaches its opposite's inputs, lists and reactions too.
    /// An input in a frame of another mode reads the variable there, so the
    /// inputs are brought up to date even when the screen reads no change.
    fn changed_since(&mut self, was: Vec<(VarId, Option<Value>)>) {
        for (v, before) in was {
            if self.doc.resolve_var(self.screen, v) != before {
                self.changed(v);
            } else {
                self.sync_inputs(v);
            }
        }
    }

    /// What follows a change to what `var` reads: inputs showing it, lists
    /// filtering on it, and *variable changes* reactions in the shown frames.
    pub(crate) fn changed(&mut self, var: VarId) {
        self.sync_inputs(var);
        self.refilter(Some(var));
        let mut fire = Vec::new();
        for frame in self.shown() {
            for id in subtree_nodes(&self.doc, &[frame]) {
                let Some(n) = self.doc.get(id) else { continue };
                for r in n.reactions() {
                    if r.value.trigger == (Trigger::VariableChanges { var }) {
                        fire.push((id, r.id));
                    }
                }
            }
        }
        for (id, reaction) in fire {
            self.run_reaction(id, reaction, None);
        }
    }

    /// Every input instance showing a variable switched to the variant for its
    /// value.
    pub(crate) fn sync_all_inputs(&mut self) {
        let vars: Vec<VarId> = self.inputs.iter().map(|(_, i)| i.var).collect();
        for var in vars {
            self.sync_inputs(var);
        }
    }
}

/// A start's page, its frame, and the cells its flow starts variables at.
type Started = (NodeId, NodeId, Vec<ModeId>, Vec<(VarId, Cell)>);

/// The page, the start frame and the starting cells of `start` in `doc`.
pub(crate) fn resolve_start(doc: &Document, start: Start) -> Result<Started, StartError> {
    let (frame, modes, cells) = match start {
        Start::Flow(r) => {
            let page = doc.page(r.page).ok_or(StartError::NoFlow)?;
            let flow = page
                .flows
                .iter()
                .find(|f| f.id == r.flow)
                .ok_or(StartError::NoFlow)?;
            let f = &flow.value;
            (f.start, f.modes.clone(), f.values.clone())
        }
        Start::Frame(f) => (f, Vec::new(), Vec::new()),
    };
    let is_frame = doc
        .get(frame)
        .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }));
    let page = doc.page_of(frame).filter(|_| is_frame);
    let page = page.ok_or(StartError::NoFrame)?;
    Ok((page, frame, modes, cells))
}

/// The data sets `tx` writes, each once, in the order it writes them.
pub(crate) fn tables_written(tx: &Transaction) -> Vec<mastik_core::list::DataSetId> {
    let mut out = Vec::new();
    for op in &tx.0 {
        let id = match op {
            mastik_core::Operation::SetDataSet { id, set: Some(_) } => id,
            mastik_core::Operation::InsertDataSet { set, .. } => &set.id,
            _ => continue,
        };
        if !out.contains(id) {
            out.push(*id);
        }
    }
    out
}

/// `var` and every variable of `doc` whose cells reach it through aliases and
/// opposites, in any mode, `var` first.
pub(crate) fn readers(doc: &Document, var: VarId) -> Vec<VarId> {
    let t = doc.variables();
    let mut out = vec![var];
    let mut i = 0;
    while i < out.len() {
        let at = out[i];
        for v in t.iter() {
            if !out.contains(&v.id) && v.cells.values().any(|c| c.target() == Some(at)) {
                out.push(v.id);
            }
        }
        i += 1;
    }
    out
}

/// The kind of variable `v` is a value of.
pub(crate) fn kind_of(v: &Value) -> VarKind {
    v.kind()
}

pub(crate) use mastik_core::prototype::each_action;
