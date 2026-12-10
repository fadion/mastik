//! A layer's prototype and motion handlers: reactions, play settings, tracks,
//! its timeline and an instance's clock.

use crate::document::Document;
use crate::id::NodeId;
use crate::item::Keyed;
use crate::op::{DirtySet, OpError, Operation};

impl Document {
    /// Replace a layer's reactions (`crate::prototype`), returning the inverse.
    pub(in crate::document) fn op_set_reactions(
        &mut self,
        id: NodeId,
        reactions: &[Keyed<crate::prototype::Reaction>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        crate::prototype::check(reactions).map_err(OpError::BadReaction)?;
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.reactions, reactions.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetReactions { id, reactions: old })
    }

    /// Replace a layer's prototype settings, returning the inverse.
    pub(in crate::document) fn op_set_play(
        &mut self,
        id: NodeId,
        play: &crate::prototype::LayerPlay,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if !play.is_usable() {
            return Err(OpError::BadPlay);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.play, play.clone());
        dirty.0.insert(id);
        Ok(Operation::SetPlay { id, play: old })
    }

    /// Replace a layer's tracks (`crate::motion`), returning the inverse.
    pub(in crate::document) fn op_set_tracks(
        &mut self,
        id: NodeId,
        tracks: &[Keyed<crate::motion::Track>],
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        crate::motion::check(tracks).map_err(OpError::BadMotion)?;
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.tracks, tracks.to_vec());
        dirty.0.insert(id);
        Ok(Operation::SetTracks { id, tracks: old })
    }

    /// Replace the settings of the timeline a layer owns, returning the inverse.
    pub(in crate::document) fn op_set_timeline(
        &mut self,
        id: NodeId,
        timeline: &Option<crate::motion::Timeline>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if let Some(t) = timeline {
            t.check().map_err(OpError::BadMotion)?;
            let main = self.nodes.get(&id).is_some_and(|n| n.component());
            // Not while restoring: an undo puts back the timeline a file or an
            // import left on a frame, or the step could never be undone.
            if !self.restoring && matches!(t.drive, crate::motion::Drive::View(_)) && !main {
                return Err(OpError::BadMotion(crate::motion::MotionError::ViewOnScreen));
            }
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.timeline, *timeline);
        dirty.0.insert(id);
        Ok(Operation::SetTimeline { id, timeline: old })
    }

    /// Replace how an instance plays its main's timeline, returning the inverse.
    pub(in crate::document) fn op_set_clock(
        &mut self,
        id: NodeId,
        clock: &crate::motion::InstanceClock,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        clock.check().map_err(OpError::BadMotion)?;
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.clock, *clock);
        dirty.0.insert(id);
        Ok(Operation::SetClock { id, clock: old })
    }
}
