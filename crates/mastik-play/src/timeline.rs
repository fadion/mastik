//! Keyframe timelines in play (`docs/design/motion.md`): each shown owner's
//! clock, and the pose its tracks give a layer now, drawn as patches over the
//! copy the way scrolling is, never committed to it.
//!
//! A screen's timeline plays when the screen is shown and starts once the move
//! that showed it ends, unless its start is *with the transition*. Leaving stops
//! it where it stands, and showing the screen again replays it from the start.
//! Clocks are kept by owner id, so a re-clone of the copy keeps them running.

use crate::anim::{Look, Patches};
use crate::motion::{At, pose, timeline_at};
use crate::player::Player;
use mastik_core::kurbo::{Affine, Point};
use mastik_core::motion::{Pose, Repeat, Start, Timeline, Track, compose};
use mastik_core::variable::BrushSource;
use mastik_core::{Brush, Keyed, NodeId, Paint, geometry, local_box};
use rustc_hash::FxHashMap;
use std::borrow::Cow;

/// Where one owner's timeline stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Clock {
    /// Playing since `start` on play's clock, which lies ahead while the move
    /// that showed the owner still runs.
    Running { start: f64 },
    /// Stopped when its owner was left, `elapsed` ms in: the pose it holds
    /// while the owner is still drawn leaving.
    Left { elapsed: f64 },
}

/// Every timeline the player plays.
#[derive(Clone, Debug, Default)]
pub(crate) struct Timelines {
    /// Each shown (or leaving) owner's clock, by the owner's id.
    pub(crate) clocks: FxHashMap<NodeId, Clock>,
    /// Each layer with tracks the player plays: the owner whose timeline they
    /// belong to, and whether they are the tracks an instance root takes from
    /// the timeline around it.
    pub(crate) layers: FxHashMap<NodeId, (NodeId, bool)>,
    /// The person asked for reduced motion: every timeline shows the design.
    pub(crate) reduce: bool,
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

    /// Find the layers whose tracks play: each one's owner, a top-level frame.
    /// A layer inside an instance or a main plays its main's timeline, which
    /// play does not run yet, so it draws its design.
    pub(crate) fn find_tracks(&mut self) {
        let mut layers = FxHashMap::default();
        for id in self.doc.node_ids() {
            let Some(n) = self.doc.get(id) else { continue };
            if n.tracks().is_empty() {
                continue;
            }
            // An instance root's own tracks are the ones the timeline around it
            // gives it; any other layer's are its owner's.
            let by_parent = n.link().is_some() && n.tracks().iter().any(|t| t.by_parent);
            if n.link().is_some() && !by_parent {
                continue;
            }
            let mut at = match by_parent {
                true => n.parent(),
                false => Some(id),
            };
            let owner = loop {
                let Some(x) = at else { break None };
                let Some(node) = self.doc.get(x) else {
                    break None;
                };
                if node.link().is_some() || node.component() {
                    break None;
                }
                if node.parent().is_some() && self.doc.page_of(x) == node.parent() {
                    break self.is_frame(x).then_some(x);
                }
                at = node.parent();
            };
            if let Some(owner) = owner {
                layers.insert(id, (owner, by_parent));
            }
        }
        self.timelines.layers = layers;
    }

    /// `frame` has been shown: its timeline starts from the beginning, once
    /// the move showing it ends unless it starts with the transition.
    pub(crate) fn start_timeline(&mut self, frame: NodeId) {
        let with = self.timeline_of(frame).start == Start::WithTransition;
        let screen = self.anims.screen.as_ref().filter(|a| a.to == frame);
        let overlay = self.anims.overlays.iter().find(|a| a.frame == frame);
        let timing = match (screen, overlay) {
            (Some(a), _) => Some((a.start, a.transition.timing)),
            (None, Some(a)) => Some((a.start, a.transition.timing)),
            (None, None) => None,
        };
        let start = match timing {
            Some((from, t)) if !with => from + crate::motion::duration(&t),
            _ => self.now,
        };
        self.timelines
            .clocks
            .insert(frame, Clock::Running { start });
    }

    /// `frame` has been left: its timeline stops, holding the pose it had
    /// while a transition still draws it, and goes when none does.
    pub(crate) fn stop_timeline(&mut self, frame: NodeId) {
        if let Some(Clock::Running { start }) = self.timelines.clocks.get(&frame).copied() {
            let elapsed = self.now - start;
            self.timelines.clocks.insert(frame, Clock::Left { elapsed });
        }
        self.drop_left_timelines();
    }

    /// Drop the clocks of owners neither shown nor still drawn leaving, and of
    /// owners an edit took away.
    pub(crate) fn drop_left_timelines(&mut self) {
        let mut drawn = self.shown();
        drawn.extend(self.anims.screen.as_ref().map(|a| a.from));
        drawn.extend(self.anims.closing.iter().map(|c| c.overlay.frame));
        let doc = &self.doc;
        self.timelines.clocks.retain(|owner, clock| {
            doc.get(*owner).is_some()
                && match clock {
                    Clock::Running { .. } => true,
                    Clock::Left { .. } => drawn.contains(owner),
                }
        });
    }

    /// The timeline `owner` plays: its own, or the one a first key makes.
    fn timeline_of(&self, owner: NodeId) -> Timeline {
        self.doc
            .get(owner)
            .and_then(|n| n.timeline().copied())
            .unwrap_or_default()
    }

    /// Where `owner`'s timeline stands now, `None` while it draws its design:
    /// not shown, reduced motion, or outside the run under its fill mode.
    fn timeline_ms(&self, owner: NodeId) -> Option<(f64, f64)> {
        if self.timelines.reduce {
            return None;
        }
        let elapsed = match self.timelines.clocks.get(&owner)? {
            Clock::Running { start } => self.now - start,
            Clock::Left { elapsed } => *elapsed,
        };
        let timeline = self.timeline_of(owner);
        let length = f64::from(timeline.length_ms);
        match timeline_at(&timeline.clock(), length, elapsed) {
            At::Design => None,
            At::Ms(ms) => Some((ms, length)),
        }
    }

    /// The pose `id`'s tracks give it now, `None` when it draws its design.
    pub(crate) fn pose_now(&self, id: NodeId) -> Option<Pose> {
        let (owner, by_parent) = *self.timelines.layers.get(&id)?;
        let (ms, length) = self.timeline_ms(owner)?;
        let tracks = self.doc.get(id)?.tracks();
        Some(pose(&played(tracks, length), by_parent, ms))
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
    /// opacity and its keyed fill colours. A fill track whose fill is gone is
    /// skipped.
    pub(crate) fn motion_patches(&self, out: &mut Patches) {
        let mut ids: Vec<NodeId> = self.timelines.layers.keys().copied().collect();
        ids.sort();
        for id in ids {
            let Some(pose) = self.pose_now(id) else {
                continue;
            };
            let Some(n) = self.doc.get(id) else { continue };
            if !pose.transform_is_neutral()
                && let Some(t) = self.posed_local(id, &pose)
            {
                out.get(id).transform = Some(t);
            }
            if let Some(o) = pose.opacity {
                out.get(id).opacity = Some(o as f32);
            }
            if let Some(paint) = self.posed_paint(id, n.paint(), &pose) {
                out.get(id).paint = Some(paint);
            }
        }
    }

    /// `paint` resolved with `pose`'s fill colours over it; `None` when the
    /// pose keys no fill the layer still has.
    fn posed_paint(&self, id: NodeId, paint: &Paint, pose: &Pose) -> Option<Paint> {
        if pose.fills.is_empty() {
            return None;
        }
        let mut paint = self.doc.resolved_paint(id, paint).into_owned();
        let mut changed = false;
        for (item, colour) in &pose.fills {
            if let Some(f) = paint.fills.iter_mut().find(|f| f.id == *item) {
                f.value.brush = BrushSource::Literal(Brush::Solid(*colour));
                changed = true;
            }
        }
        changed.then_some(paint)
    }

    /// [`Self::look`] as `id` is drawn now, its pose and the poses above it
    /// included: where a smart animate leaving mid-timeline morphs from.
    pub(crate) fn look_drawn(&self, reference: NodeId, id: NodeId) -> Look {
        let mut look = self.look(reference, id);
        look.rel = self.drawn_rel(reference, id);
        if let Some(pose) = self.pose_now(id) {
            if let Some(o) = pose.opacity
                && look.opacity > 0.0
            {
                look.opacity = o as f32;
            }
            if let Some(n) = self.doc.get(id)
                && let Some(paint) = self.posed_paint(id, n.paint(), &pose)
            {
                look.paint = paint;
            }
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
            let Clock::Running { start } = *clock else {
                continue;
            };
            if !self.timelines.layers.values().any(|(o, _)| o == owner) {
                continue;
            }
            let timeline = self.timeline_of(*owner);
            let passes = match timeline.repeat {
                Repeat::Times(n) => f64::from(n.max(1)),
                Repeat::Forever => f64::INFINITY,
                Repeat::Once | Repeat::Hold => 1.0,
            };
            if self.now < start {
                due = Some(due.map_or(start, |d| d.min(start)));
            } else if self.now < start + f64::from(timeline.length_ms) * passes {
                playing = true;
            }
        }
        (playing, due)
    }
}

/// `tracks` with the keys past the timeline's `length` left out, since they
/// never play; a track with none left goes.
fn played(tracks: &[Keyed<Track>], length: f64) -> Cow<'_, [Keyed<Track>]> {
    let past = |t: &Keyed<Track>| t.keys.iter().any(|k| f64::from(k.ms) > length);
    if !tracks.iter().any(past) {
        return Cow::Borrowed(tracks);
    }
    let mut out = Vec::with_capacity(tracks.len());
    for t in tracks {
        let mut t = t.clone();
        t.value.keys.retain(|k| f64::from(k.ms) <= length);
        if !t.keys.is_empty() {
            out.push(t);
        }
    }
    Cow::Owned(out)
}
