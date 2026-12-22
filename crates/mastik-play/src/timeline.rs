//! Keyframe timelines in play (`docs/design/motion.md`): each shown owner's
//! clock, and the pose its tracks give a layer now, drawn as patches over the
//! copy the way scrolling is, never committed to it.
//!
//! A screen's timeline plays when the screen is shown and starts once the move
//! that showed it ends, unless its start is *with the transition*. Leaving stops
//! it where it stands, and showing the screen again replays it from the start.
//! Clocks are kept by owner id, so a re-clone of the copy keeps them running.
//! Each instance is an owner too: it plays the timeline of the main it shows on
//! its own clock, from when its frame is shown or it switches variant, or, when it
//! starts on entering the view, from when it next shows in its scroller's view.

use crate::anim::{Look, Patches};
use crate::motion::{At, played, pose, timeline_at};
use crate::player::Player;
use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::motion::{Drive, Pose, Property, Repeat, Start, Timeline, Value, compose};
use mastik_core::op::{GeometryPatch, Operation};
use mastik_core::prototype::ScrollAxis;
use mastik_core::{Effect, Keyed, NodeId, Paint, geometry, keying, query::local_box};
use rustc_hash::FxHashMap;

/// Where one owner's timeline stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Clock {
    /// Playing since `start` on play's clock, which lies ahead while the move
    /// that showed the owner still runs.
    Running { start: f64 },
    /// Standing at its start until its owner shows in the view, looked for from
    /// `from` on. `missed` once a look found it out of view, so it starts when it
    /// enters rather than at `from`.
    Waiting { from: f64, missed: bool },
    /// Stopped when its owner was left, `elapsed` ms in: the pose it holds
    /// while the owner is still drawn leaving.
    Left { elapsed: f64 },
}

/// Every timeline the player plays.
#[derive(Clone, Debug, Default)]
pub(crate) struct Timelines {
    /// Each shown (or leaving) owner's clock, by the owner's id.
    pub(crate) clocks: FxHashMap<NodeId, Clock>,
    /// Each layer with tracks the player plays: the owner of each timeline that
    /// keys it, and whether those are the tracks an instance root takes from the
    /// timeline around it. An instance root keyed by both has two.
    pub(crate) layers: FxHashMap<NodeId, Vec<(NodeId, bool)>>,
    /// The person asked for reduced motion: every timeline shows the design.
    pub(crate) reduce: bool,
    /// How far the stage has scrolled the shown screen, and how tall the room
    /// it shows is, both in the screen's units: a screen's own scroll, which a
    /// timeline following it reads. The window sets them each frame.
    pub(crate) stage: (f64, f64),
    /// Whether the window has told the stage since the screen was shown. Until
    /// then `stage` is the last screen's, or none, and says nothing of what
    /// shows.
    pub(crate) stage_told: bool,
}

/// What a scroll-driven timeline reads its offset from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Scroller {
    /// The screen's own scroll on the stage.
    Stage,
    /// A scrolling frame's.
    Frame(NodeId),
}

impl Player {
    /// Whether timelines are held at their design, as a browser asked for
    /// reduced motion shows them.
    pub fn reduce_motion(&self) -> bool {
        self.timelines.reduce
    }

    /// Whether any layer has a track play runs: what a *Reduce motion*
    /// switch has to act on.
    pub fn has_timelines(&self) -> bool {
        !self.timelines.layers.is_empty()
    }

    /// The stage's scroll of the shown screen, `offset` down from its top, and
    /// the height of the room it shows, in the screen's units: what a timeline
    /// following the screen's own scroll reads. Under *Fit* the offset is 0. A
    /// take being recorded records a change, and the first of each screen shown,
    /// as [`Input::StageScroll`](crate::Input::StageScroll).
    pub fn set_stage_scroll(&mut self, offset: f64, view: f64) {
        let stage = (offset.max(0.0), view.max(0.0));
        if stage == self.timelines.stage && self.timelines.stage_told {
            return;
        }
        if let Some(r) = &mut self.recording {
            let (offset, view) = stage;
            r.inputs
                .push((self.now, crate::Input::StageScroll { offset, view }));
        }
        self.timelines.stage = stage;
        // No height is no window yet: a take opens with what it had.
        self.timelines.stage_told = stage.1 > 0.0;
        self.start_shown();
    }

    /// Start each clock whose owner has come into view. Asked whenever time, an
    /// input or the stage moves, so an entrance starts where a take replays it.
    pub(crate) fn start_shown(&mut self) {
        let waiting: Vec<(NodeId, f64, bool)> = self
            .timelines
            .clocks
            .iter()
            .filter_map(|(owner, clock)| match clock {
                Clock::Waiting { from, missed } if self.now >= *from => {
                    Some((*owner, *from, *missed))
                }
                _ => None,
            })
            .collect();
        for (owner, from, missed) in waiting {
            let clock = match (self.shows(owner), missed) {
                (None, _) => continue,
                (Some(false), _) => Clock::Waiting { from, missed: true },
                (Some(true), true) => Clock::Running { start: self.now },
                (Some(true), false) => Clock::Running { start: from },
            };
            self.timelines.clocks.insert(owner, clock);
        }
    }

    /// Whether the use `owner` shows in its scroller's view, `None` until the
    /// window has told the stage it is measured against. An overlay lies over
    /// the stage, which never scrolls it, so what it holds outside a scrolling
    /// frame shows at once.
    fn shows(&self, owner: NodeId) -> Option<bool> {
        if self.scroller_above(owner) == Scroller::Stage {
            if self.top_frame(owner) != Some(self.screen) {
                return Some(true);
            }
            if !self.timelines.stage_told {
                return None;
            }
        }
        Some(
            self.in_view(owner)
                .is_none_or(|(top, height, view)| mastik_core::motion::shows(top, height, view)),
        )
    }

    /// The clock `owner` starts on, the move that shows it ending at `moved`.
    fn first_clock(&self, owner: NodeId, moved: Option<f64>) -> Clock {
        let from = match (self.played_by(owner).2, moved) {
            (Start::WithTransition, _) | (_, None) => self.now,
            (_, Some(end)) => end,
        };
        match self.waits_for_view(owner) {
            true => Clock::Waiting {
                from,
                missed: false,
            },
            false => Clock::Running { start: from },
        }
    }

    /// Whether `owner` is a use whose timeline starts on entering the view.
    fn waits_for_view(&self, owner: NodeId) -> bool {
        self.is_instance_root(owner)
            && self
                .doc
                .get(owner)
                .is_some_and(|n| n.clock().waits_for_view(&self.played_by(owner).0))
    }

    /// Find the layers whose tracks play, each with its owners: a top-level
    /// frame, or the nearest instance root, which plays its main's timeline on
    /// its own clock. An instance root's `by_parent` tracks belong to the
    /// timeline around it. A main's own layers draw their design.
    pub(crate) fn find_tracks(&mut self) {
        let mut layers: FxHashMap<NodeId, Vec<(NodeId, bool)>> = FxHashMap::default();
        for id in self.doc.node_ids() {
            let Some(n) = self.doc.get(id) else { continue };
            if n.tracks().is_empty() {
                continue;
            }
            let root = self.is_instance_root(id);
            for by_parent in [false, true] {
                if !n.tracks().iter().any(|t| t.by_parent == by_parent) {
                    continue;
                }
                // A `by_parent` track on anything but an instance root is never
                // played; the door keeps such tracks off other layers.
                if by_parent && !root {
                    continue;
                }
                let from = match by_parent {
                    true => n.parent(),
                    false => Some(id),
                };
                if let Some(owner) = from.and_then(|x| self.owner_from(x)) {
                    layers.entry(id).or_default().push((owner, by_parent));
                }
            }
        }
        self.timelines.layers = layers;
    }

    /// The owner of the timeline `x` sits in: the nearest instance root at or
    /// above it, else its top-level frame; `None` inside a main.
    fn owner_from(&self, x: NodeId) -> Option<NodeId> {
        for x in self.doc.self_and_ancestors(x) {
            let node = self.doc.get(x)?;
            if self.is_instance_root(x) {
                return Some(x);
            }
            if node.component() {
                return None;
            }
            if node.parent().is_some() && self.doc.page_of(x) == node.parent() {
                return self.is_frame(x).then_some(x);
            }
        }
        None
    }

    fn is_instance_root(&self, id: NodeId) -> bool {
        self.doc.get(id).is_some_and(|n| n.link().is_some())
            && mastik_core::component::instance_root(&self.doc, id) == Some(id)
    }

    /// `frame` has been shown: its timeline, and every instance's in it, starts
    /// from the beginning, once the move showing it ends unless it starts with
    /// the transition.
    pub(crate) fn start_timeline(&mut self, frame: NodeId) {
        let screen = self.anims.screen.as_ref().filter(|a| a.to == frame);
        let overlay = self.anims.overlays.iter().find(|a| a.frame == frame);
        let timing = match (screen, overlay) {
            (Some(a), _) => Some((a.start, a.transition.timing)),
            (None, Some(a)) => Some((a.start, a.transition.timing)),
            (None, None) => None,
        };
        let moved = timing.map(|(from, t)| from + crate::motion::duration(&t));
        for owner in self.owners_in(frame) {
            let clock = self.first_clock(owner, moved);
            self.timelines.clocks.insert(owner, clock);
        }
    }

    /// `instance` has switched variant: its clock, and those of the instances
    /// in it, start again — after `morph` when one shows the switch, unless
    /// they start with it.
    pub(crate) fn restart_instance(&mut self, instance: NodeId, morph: Option<f64>) {
        self.find_tracks();
        for owner in self.owners_in(instance) {
            let clock = self.first_clock(owner, morph.map(|ms| self.now + ms));
            self.timelines.clocks.insert(owner, clock);
        }
    }

    /// A list in `frame` has been made again in play: its new `copies` are
    /// posed, and while `frame` is shown each instance among them runs on the
    /// frame's clock, so the rows stay in step with the timeline around them. One
    /// that starts on entering the view and already shows is taken to have
    /// entered with the frame, so an edit of the table never replays a row on
    /// screen; one out of view waits.
    pub(crate) fn take_up_timelines(&mut self, copies: &[NodeId], frame: Option<NodeId>) {
        let doc = &self.doc;
        self.timelines.clocks.retain(|id, _| doc.get(*id).is_some());
        self.find_tracks();
        let Some(frame) = frame else { return };
        let clock = self
            .timelines
            .clocks
            .get(&frame)
            .copied()
            .unwrap_or(Clock::Running { start: self.now });
        for &copy in copies {
            for owner in self.owners_in(copy) {
                let clock = match (clock, self.waits_for_view(owner)) {
                    (Clock::Running { start: from }, true) => Clock::Waiting {
                        from,
                        missed: false,
                    },
                    (Clock::Waiting { from, .. }, false) => Clock::Running { start: from },
                    (clock, _) => clock,
                };
                self.timelines.clocks.insert(owner, clock);
            }
        }
    }

    /// `root` if it owns a timeline, and every instance root under it.
    fn owners_in(&self, root: NodeId) -> Vec<NodeId> {
        mastik_core::build::subtree_nodes(&self.doc, &[root])
            .into_iter()
            .filter(|x| *x == root || self.is_instance_root(*x))
            .collect()
    }

    /// `frame` has been left: its timeline and its instances' stop, holding
    /// the pose they had while a transition still draws it, and go when none does.
    pub(crate) fn stop_timeline(&mut self, frame: NodeId) {
        for owner in self.owners_in(frame) {
            let elapsed = match self.timelines.clocks.get(&owner) {
                Some(Clock::Running { start }) => self.now - start,
                Some(Clock::Waiting { from, .. }) => (self.now - from).min(0.0),
                Some(Clock::Left { .. }) | None => continue,
            };
            self.timelines.clocks.insert(owner, Clock::Left { elapsed });
        }
        self.drop_left_timelines();
    }

    /// Drop the clocks of owners neither shown nor still drawn leaving, and of
    /// owners an edit took away.
    pub(crate) fn drop_left_timelines(&mut self) {
        let mut drawn = self.shown();
        drawn.extend(self.anims.screen.as_ref().map(|a| a.from));
        drawn.extend(self.anims.closing.iter().map(|c| c.overlay.frame));
        let left: Vec<NodeId> = self
            .timelines
            .clocks
            .iter()
            .filter(|(owner, clock)| match clock {
                _ if self.doc.get(**owner).is_none() => true,
                Clock::Running { .. } | Clock::Waiting { .. } => false,
                Clock::Left { .. } => !self.top_frame(**owner).is_some_and(|f| drawn.contains(&f)),
            })
            .map(|(owner, _)| *owner)
            .collect();
        for owner in left {
            self.timelines.clocks.remove(&owner);
        }
    }

    /// The top-level frame holding `id`, itself included.
    fn top_frame(&self, id: NodeId) -> Option<NodeId> {
        for x in self.doc.self_and_ancestors(id) {
            let node = self.doc.get(x)?;
            if node.parent().is_some() && self.doc.page_of(x) == node.parent() {
                return Some(x);
            }
        }
        None
    }

    /// The timeline `owner` plays — a frame's own, an instance's main's, or the
    /// one a first key makes — with the clock it plays on and when it starts.
    fn played_by(&self, owner: NodeId) -> (Timeline, mastik_core::motion::Clock, Start) {
        let own = |id: NodeId| {
            self.doc
                .get(id)
                .and_then(|n| n.timeline().copied())
                .unwrap_or_default()
        };
        match self.is_instance_root(owner) {
            true => {
                let main = mastik_core::component::main_of(&self.doc, owner).unwrap_or(owner);
                let timeline = own(main);
                let clock = self.doc.get(owner).map(|n| *n.clock()).unwrap_or_default();
                (timeline, clock.over(&timeline), clock.start_over(&timeline))
            }
            false => {
                let timeline = own(owner);
                (timeline, timeline.clock(), timeline.start)
            }
        }
    }

    /// Where `owner`'s timeline stands now for a layer playing it `late` ms
    /// behind (a list row's stagger), `None` while it draws its design: not
    /// shown, reduced motion, or outside the run under its fill mode.
    fn timeline_ms(&self, owner: NodeId, late: f64) -> Option<(f64, f64)> {
        if self.timelines.reduce {
            return None;
        }
        let clock_now = self.timelines.clocks.get(&owner)?;
        let (timeline, clock, _) = self.played_by(owner);
        let length = f64::from(timeline.length_ms);
        // A scroll is the clock: the length laid over the range, as CSS lays
        // keyframe percentages over `animation-range`.
        if !timeline.drive.is_time() {
            let share = self.scrolled_share(owner, timeline.drive)?;
            return Some((length * share, length));
        }
        let elapsed = match clock_now {
            Clock::Running { start } => self.now - start,
            // CSS pauses an untriggered animation at time 0: its delay is still
            // ahead, and a negative one shows its frame part-way in.
            Clock::Waiting { from, .. } => (self.now - from).min(0.0),
            Clock::Left { elapsed } => *elapsed,
        } - late;
        match timeline_at(&clock, length, elapsed) {
            At::Design => None,
            At::Ms(ms) => Some((ms, length)),
        }
    }

    /// How far through its range a scroll-driven `owner` stands, 0–1: its
    /// scroller's offset over `from`–`to`, or in view the share of its range
    /// the use has crossed. `None` holds the design: a named frame gone or no
    /// longer scrolling, or in view on anything but a main's use.
    fn scrolled_share(&self, owner: NodeId, drive: Drive) -> Option<f64> {
        let root = self.is_instance_root(owner);
        match drive {
            Drive::Time => None,
            Drive::Scroll { frame, from, to } => {
                let scroller = match frame {
                    Some(f) => {
                        let f = match root {
                            true => mastik_core::prototype::resolve_target(&self.doc, owner, f),
                            false => f,
                        };
                        (self.scrolls(f) != ScrollAxis::None).then_some(Scroller::Frame(f))?
                    }
                    None if root => self.scroller_above(owner),
                    None => Scroller::Stage,
                };
                let along = self.offset_along(scroller);
                Some(match to - from {
                    span if span <= f64::EPSILON => f64::from(u8::from(along >= to)),
                    span => ((along - from) / span).clamp(0.0, 1.0),
                })
            }
            Drive::View(range) => {
                if !root {
                    return None;
                }
                let (top, height, view) = self.in_view(owner)?;
                Some(range.progress(top, height, view))
            }
        }
    }

    /// The nearest scrolling frame above `id`, else the screen's own scroll.
    fn scroller_above(&self, id: NodeId) -> Scroller {
        mastik_core::prototype::scroller_above(&self.doc, id)
            .map_or(Scroller::Stage, Scroller::Frame)
    }

    /// The offset `scroller` has scrolled along its axis: down, or across for
    /// a frame that scrolls only sideways.
    fn offset_along(&self, scroller: Scroller) -> f64 {
        match scroller {
            Scroller::Stage => self.timelines.stage.0,
            Scroller::Frame(f) => {
                let offset = self.scroll_offset(f);
                match self.scrolls(f) {
                    ScrollAxis::Horizontal => offset.x,
                    _ => offset.y,
                }
            }
        }
    }

    /// Where the use `root` sits in its scroller's view now, down from the
    /// view's top, its height, and the view's height, all in world units. Each
    /// is measured by its box (`rect`), strokes left out, as CSS measures a
    /// view timeline's subject and scroller by their border boxes.
    fn in_view(&self, root: NodeId) -> Option<(f64, f64, f64)> {
        let drawn = self.rect(root)?;
        match self.scroller_above(root) {
            Scroller::Frame(f) => {
                let frame = self.rect(f)?;
                let top = drawn.min_y() - frame.min_y() - self.scroll_offset(f).y;
                Some((top, drawn.height(), frame.height()))
            }
            Scroller::Stage => {
                let screen = self.top_frame(root).and_then(|s| self.rect(s))?;
                let (offset, room) = self.timelines.stage;
                let view = if room > 0.0 { room } else { screen.height() };
                Some((
                    drawn.min_y() - screen.min_y() - offset,
                    drawn.height(),
                    view,
                ))
            }
        }
    }

    /// The pose `id`'s tracks give it now, `None` when it draws its design: an
    /// instance root keyed by both of its timelines takes both, combined, and a
    /// path's distance folded into the transform.
    pub(crate) fn pose_now(&self, id: NodeId) -> Option<Pose> {
        let tracks = self.doc.get(id)?.tracks();
        let mut pose = self
            .timelines
            .layers
            .get(&id)?
            .iter()
            .filter_map(|(owner, by_parent)| {
                // A list row plays late by its stagger: the tracks it takes from
                // the timeline around it, and everything on its own clock.
                let stagger = |x| mastik_core::list::stagger_of(&self.doc, x);
                let late = stagger(*owner) + if *by_parent { stagger(id) } else { 0.0 };
                let (ms, length) = self.timeline_ms(*owner, late)?;
                Some(pose(&played(tracks, length), *by_parent, ms))
            })
            .reduce(|a, b| a.combine(&b))?;
        mastik_core::keying::follow(&self.doc, &self.res, id, tracks, &mut pose);
        Some(pose)
    }

    /// The box size `id`'s width and height tracks give it now, as the scene
    /// draws it; `None` when it keeps its laid-out size.
    pub(crate) fn size_now(&self, id: NodeId) -> Option<Size> {
        let pose = self.pose_now(id)?;
        let sized = |p: &Property| matches!(p, Property::Width | Property::Height);
        if !pose.values.iter().any(|(p, _)| sized(p)) {
            return None;
        }
        self.posed(id, &pose).size
    }

    /// Whether `id`'s visibility track shows it now; `None` when it has none
    /// playing, so it is shown as designed.
    pub(crate) fn shown_now(&self, id: NodeId) -> Option<bool> {
        self.pose_now(id)?
            .values
            .iter()
            .find_map(|(p, v)| match (p, v) {
                (Property::Visible, Value::Number(v)) => Some(*v >= 0.5),
                _ => None,
            })
    }

    /// `id`'s local transform under `pose`: about its pivot, over where layout
    /// placed it.
    fn posed_local(&self, id: NodeId, pose: &Pose) -> Option<Affine> {
        let placed = self.res.used_local(&self.doc, id)?;
        if pose.transform_is_neutral() {
            return Some(placed);
        }
        let n = self.doc.get(id)?;
        let pivot = local_box(&self.doc, &self.res, id)
            .map_or(Point::ZERO, |b| geometry::pivot_point(n.pivot(), b));
        Some(compose(placed, pivot, pose))
    }

    /// How `id`'s pose moves it, in world space beneath the scrolls above it
    /// (`shift`): what hit testing takes a point back through. `None` when its
    /// transform is as designed.
    pub(crate) fn motion_delta(
        &self,
        id: NodeId,
        shift: mastik_core::kurbo::Vec2,
    ) -> Option<Affine> {
        let pose = self.pose_now(id).filter(|p| !p.transform_is_neutral())?;
        let placed = self.res.used_local(&self.doc, id)?;
        let posed = self.posed_local(id, &pose)?;
        let parent = self
            .doc
            .get(id)?
            .parent()
            .and_then(|p| self.res.world_transform(p))
            .unwrap_or(Affine::IDENTITY);
        let world = Affine::translate(shift) * parent;
        Some(world * posed * placed.inverse() * world.inverse())
    }

    /// Each played layer's pose as patches: its transform about its pivot, its
    /// opacity, and every keyed field it still has (`Posed`).
    pub(crate) fn motion_patches(&self, out: &mut Patches) {
        let mut ids: Vec<NodeId> = self.timelines.layers.keys().copied().collect();
        ids.sort();
        for id in ids {
            let Some(pose) = self.pose_now(id) else {
                continue;
            };
            if !pose.transform_is_neutral()
                && let Some(t) = self.posed_local(id, &pose)
            {
                out.get(id).transform = Some(t);
            }
            if let Some(o) = pose.opacity {
                out.get(id).opacity = Some(o as f32);
            }
            let posed = self.posed(id, &pose);
            let patch = out.get(id);
            patch.paint = posed.paint.or(patch.paint.take());
            patch.effects = posed.effects.or(patch.effects.take());
            patch.size = posed.size.or(patch.size);
            patch.radii = posed.radii.or(patch.radii);
            patch.visible = posed.visible.or(patch.visible);
        }
    }

    /// `pose`'s absolute values over `id`'s fields as drawn (paint and effects
    /// resolved, size and radii as laid out), written by the same
    /// `keying::value_ops` the editor settles with. A field the pose leaves as
    /// it is, or a track whose item is gone, stays `None`.
    fn posed(&self, id: NodeId, pose: &Pose) -> Posed {
        let mut out = Posed::default();
        let (Some(n), Some(kind)) = (self.doc.get(id), self.res.used_kind(&self.doc, id)) else {
            return out;
        };
        if pose.values.is_empty() {
            return out;
        }
        let paint = self.doc.resolved_paint(id, n.paint()).into_owned();
        let base = keying::Fields {
            opacity: n.opacity(),
            visible: n.visible(),
            fills: paint.fills,
            strokes: paint.strokes,
            effects: self.doc.resolved_effects(id, n.effects()).into_owned(),
            kind: kind.clone(),
        };
        let ops = keying::value_ops(id, &base, None, &pose.values);
        let after = base.clone().with(id, &ops);
        for op in &ops {
            match op {
                Operation::SetFills { .. } | Operation::SetStrokes { .. } => {
                    out.paint = Some(Paint {
                        fills: after.fills.clone(),
                        strokes: after.strokes.clone(),
                    });
                }
                Operation::SetEffects { .. } => out.effects = Some(after.effects.clone()),
                Operation::SetGeometry { geometry, .. } => match geometry {
                    GeometryPatch::Size(_) => out.size = after.kind.box_size(),
                    _ => out.radii = after.kind.corner_radii(),
                },
                Operation::SetVisible { visible, .. } => out.visible = Some(*visible),
                _ => {}
            }
        }
        out
    }

    /// [`Self::look`] as `id` is drawn now, its pose and the poses above it
    /// included: where a smart animate leaving mid-timeline morphs from.
    pub(crate) fn look_drawn(&self, reference: NodeId, id: NodeId) -> Look {
        let mut look = self.look(reference, id);
        look.rel = self.drawn_rel(reference, id);
        if let Some(pose) = self.pose_now(id) {
            let posed = self.posed(id, &pose);
            match posed.visible {
                Some(false) => look.opacity = 0.0,
                Some(true) if look.opacity == 0.0 => {
                    look.opacity = self.doc.get(id).map_or(1.0, |n| n.opacity());
                }
                _ => {}
            }
            if let Some(o) = pose.opacity
                && look.opacity > 0.0
            {
                look.opacity = o as f32;
            }
            look.paint = posed.paint.unwrap_or(look.paint);
            look.effects = posed.effects.unwrap_or(look.effects);
            look.size = posed.size.or(look.size);
            look.radii = posed.radii.or(look.radii);
        }
        look
    }

    /// `id`'s transform measured from `reference` as drawn under the poses on
    /// the way down; [`Self::rel`]'s where none moves anything.
    fn drawn_rel(&self, reference: NodeId, id: NodeId) -> Affine {
        let moved = |x: NodeId| self.pose_now(x).is_some_and(|p| !p.transform_is_neutral());
        let mut chain = Vec::new();
        let mut at = Some(id);
        while let Some(x) = at.filter(|x| *x != reference) {
            chain.push(x);
            at = self.doc.get(x).and_then(|n| n.parent());
        }
        if at.is_none() || !chain.iter().any(|x| moved(*x)) {
            return self.rel(reference, id);
        }
        let mut rel = Affine::IDENTITY;
        for x in chain.into_iter().rev() {
            let local = match self.pose_now(x) {
                Some(p) => self.posed_local(x, &p),
                None => self.res.used_local(&self.doc, x),
            };
            rel *= local.unwrap_or(Affine::IDENTITY);
        }
        rel
    }

    /// Whether a timeline plays now, and when the first one still waiting for
    /// its move to end starts.
    pub(crate) fn timelines_due(&self) -> (bool, Option<f64>) {
        if self.timelines.reduce {
            return (false, None);
        }
        let mut playing = false;
        let mut due: Option<f64> = None;
        for (owner, clock) in &self.timelines.clocks {
            let (start, waiting) = match *clock {
                Clock::Running { start } => (start, false),
                // One look at `from`; after a miss only a scroll brings it in.
                Clock::Waiting {
                    from,
                    missed: false,
                } => (from, true),
                Clock::Waiting { missed: true, .. } | Clock::Left { .. } => continue,
            };
            // The latest any layer it poses plays: a list row runs late by its
            // stagger, as `pose_now` applies it.
            let stagger = |x| mastik_core::list::stagger_of(&self.doc, x);
            let Some(late) = self
                .timelines
                .layers
                .iter()
                .flat_map(|(id, o)| o.iter().map(move |o| (*id, o)))
                .filter(|(_, (o, _))| o == owner)
                .map(|(id, (_, by_parent))| {
                    stagger(*owner) + if *by_parent { stagger(id) } else { 0.0 }
                })
                .reduce(f64::max)
            else {
                continue;
            };
            if waiting {
                due = Some(due.map_or(start, |d| d.min(start)));
                continue;
            }
            let (timeline, clock, _) = self.played_by(*owner);
            // A scroll redraws what follows it; time asks for nothing.
            if !timeline.drive.is_time() {
                continue;
            }
            let passes = match clock.repeat {
                Repeat::Times(n) => f64::from(n.max(1)),
                Repeat::Forever => f64::INFINITY,
                // Held, one frame shows from the start: nothing to redraw.
                Repeat::Hold => 0.0,
                Repeat::Once => 1.0,
            };
            let run = f64::from(timeline.length_ms) * passes / clock.speed;
            let waits = f64::from(clock.delay_ms).max(0.0);
            // A held clock changes when its delay runs out. The evaluator
            // pauses it at its start, so a list's stagger never moves it and
            // its rows ask for no frames over the `late` after that.
            let held = clock.repeat == Repeat::Hold;
            let next = match held {
                true if self.now >= start => start + waits,
                _ => start,
            };
            if self.now < next {
                due = Some(due.map_or(next, |d| d.min(next)));
            } else if !held && self.now < start + waits + run + late {
                playing = true;
            }
        }
        (playing, due)
    }
}

/// The fields a pose changes on one layer, each `None` where it keeps the
/// layer's own.
#[derive(Default)]
struct Posed {
    paint: Option<Paint>,
    effects: Option<Vec<Keyed<Effect>>>,
    size: Option<Size>,
    radii: Option<RoundedRectRadii>,
    visible: Option<bool>,
}
