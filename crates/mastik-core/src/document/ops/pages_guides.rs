//! The page, guide and image tables' handlers, and the guide-owner rule the
//! commit checks.

use crate::document::{Document, root_node};
use crate::guide::{Guide, GuideId};
use crate::id::NodeId;
use crate::image::{ImageEntry, ImageId};
use crate::item::Keyed;
use crate::limits::color_is_finite;
use crate::node::NodeKind;
use crate::op::{DirtySet, OpError, Operation};
use peniko::Color;

impl Document {
    // --- pages --------------------------------------------------------------

    fn page_mut(&mut self, id: NodeId) -> Result<&mut crate::page::Page, OpError> {
        self.pages
            .iter_mut()
            .find(|p| p.id == id)
            .ok_or(OpError::NoSuchPage(id))
    }

    /// The ground is not a node, so this dirties nothing: `Resolved` holds
    /// transforms and bounds, and neither depends on what colour is behind the
    /// frames.
    pub(in crate::document) fn op_set_page_ground(
        &mut self,
        id: NodeId,
        ground: Option<Color>,
    ) -> Result<Operation, OpError> {
        if ground.is_some_and(|c| !color_is_finite(c)) {
            return Err(OpError::NonFinite);
        }
        let old = std::mem::replace(&mut self.page_mut(id)?.ground, ground);
        Ok(Operation::SetPageGround { id, ground: old })
    }

    pub(in crate::document) fn op_set_page_draft(
        &mut self,
        id: NodeId,
        draft: bool,
    ) -> Result<Operation, OpError> {
        let old = std::mem::replace(&mut self.page_mut(id)?.draft, draft);
        Ok(Operation::SetPageDraft { id, draft: old })
    }

    pub(in crate::document) fn op_set_flows(
        &mut self,
        id: NodeId,
        flows: &[Keyed<crate::prototype::Flow>],
    ) -> Result<Operation, OpError> {
        if let Some(item) = crate::item::first_duplicate(flows) {
            return Err(OpError::DuplicateItemId(id, item));
        }
        let old = std::mem::replace(&mut self.page_mut(id)?.flows, flows.to_vec());
        Ok(Operation::SetFlows { id, flows: old })
    }

    pub(in crate::document) fn op_set_page_play(
        &mut self,
        id: NodeId,
        play: &crate::prototype::PagePlay,
    ) -> Result<Operation, OpError> {
        if !play.transition.timing.is_usable() {
            return Err(OpError::BadPlay);
        }
        let old = std::mem::replace(&mut self.page_mut(id)?.play, play.clone());
        Ok(Operation::SetPagePlay { id, play: old })
    }

    /// Dirties the new root so `Resolved::update` places it as `rebuild` would.
    #[allow(clippy::too_many_arguments)]
    pub(in crate::document) fn op_add_page(
        &mut self,
        id: NodeId,
        index: usize,
        name: &str,
        ground: Option<Color>,
        draft: bool,
        modes: &[crate::variable::ModeId],
        flows: &[Keyed<crate::prototype::Flow>],
        play: &crate::prototype::PagePlay,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.nodes.contains_key(&id) {
            return Err(OpError::DuplicateId(id));
        }
        if index > self.pages.len() {
            return Err(OpError::IndexOutOfRange);
        }
        if let Some(item) = crate::item::first_duplicate(flows) {
            return Err(OpError::DuplicateItemId(id, item));
        }
        if !play.transition.timing.is_usable() {
            return Err(OpError::BadPlay);
        }
        if ground.is_some_and(|c| !color_is_finite(c)) {
            return Err(OpError::NonFinite);
        }
        let mut root = root_node(id, name.to_string());
        root.modes = modes.to_vec();
        self.nodes.insert(id, root);
        self.pages.insert(
            index,
            crate::page::Page {
                id,
                ground,
                draft,
                flows: flows.to_vec(),
                play: play.clone(),
            },
        );
        dirty.0.insert(id);
        Ok(Operation::RemovePage { id })
    }

    /// Dirties the root so `Resolved::update` drops its entries.
    pub(in crate::document) fn op_remove_page(
        &mut self,
        id: NodeId,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let index = self.page_index(id).ok_or(OpError::NoSuchPage(id))?;
        let empty = self.nodes.get(&id).is_some_and(|n| n.children.is_empty());
        let guided = self.guides.iter().any(|g| g.owner == id);
        if self.pages.len() == 1 || !empty || guided {
            return Err(OpError::PageNotRemovable(id));
        }
        let page = self.pages.remove(index);
        let root = self.nodes.remove(&id).expect("a page's root is a node");
        dirty.0.insert(id);
        Ok(Operation::AddPage {
            id,
            index,
            name: root.name,
            ground: page.ground,
            draft: page.draft,
            modes: root.modes,
            flows: page.flows,
            play: page.play,
        })
    }

    pub(in crate::document) fn op_move_page(
        &mut self,
        id: NodeId,
        index: usize,
    ) -> Result<Operation, OpError> {
        let old = self.page_index(id).ok_or(OpError::NoSuchPage(id))?;
        if index >= self.pages.len() {
            return Err(OpError::IndexOutOfRange);
        }
        let page = self.pages.remove(old);
        self.pages.insert(index, page);
        Ok(Operation::MovePage { id, index: old })
    }

    // --- guides -----------------------------------------------------------
    //
    // None of these touch `dirty`: a guide is egui chrome over the canvas, not
    // drawn by the renderer, so there is nothing cached to invalidate.

    pub(in crate::document) fn op_add_guide(&mut self, guide: Guide) -> Result<Operation, OpError> {
        if self.guides.iter().any(|g| g.id == guide.id) {
            return Err(OpError::DuplicateGuide(guide.id));
        }
        // All three writers of a guide's position check it (this,
        // `op_set_guide_position`, `op_set_guide_scope`): the loader refuses a
        // non-finite one, so any door that does not saves a file that will not
        // reopen.
        if !guide.position.is_finite() || guide.color.is_some_and(|c| !color_is_finite(c)) {
            return Err(OpError::NonFinite);
        }
        self.check_guide_owner(guide.owner)?;
        let at = self.guides.partition_point(|g| g.id < guide.id);
        self.guides.insert(at, guide);
        Ok(Operation::RemoveGuide { id: guide.id })
    }

    /// A guide may only be scoped to a frame or a page that is in the document.
    ///
    /// **The check makes op order inside a delete transaction load-bearing.**
    /// `apply` inverts `[a, b]` to `[b⁻¹, a⁻¹]`, so deleting a frame *before*
    /// removing its guides would invert to `[AddGuide, InsertSubtree]`, which this
    /// refuses and takes the whole undo with it. [`crate::build::guides_of`]
    /// establishes the order, and `undoing_a_frame_delete_restores_its_guides`
    /// holds it.
    pub(in crate::document) fn check_guide_owner(&self, owner: NodeId) -> Result<(), OpError> {
        if self.is_page(owner) {
            return Ok(());
        }
        let node = self
            .nodes
            .get(&owner)
            .ok_or(OpError::BadGuideOwner(owner))?;
        // A frame, not any container: the scope is a box to clip the line to and
        // measure the offset from, and a group has neither.
        match node.kind() {
            NodeKind::Artboard { .. } => Ok(()),
            _ => Err(OpError::BadGuideOwner(owner)),
        }
    }

    /// Removing a guide inverts to adding *the whole guide back*, not just its
    /// id — its position and colour go with it, so undoing a delete restores
    /// the guide the user had rather than a default one in the same place.
    pub(in crate::document) fn op_remove_guide(
        &mut self,
        id: GuideId,
    ) -> Result<Operation, OpError> {
        let i = self
            .guides
            .iter()
            .position(|g| g.id == id)
            .ok_or(OpError::NoSuchGuide(id))?;
        Ok(Operation::AddGuide {
            guide: self.guides.remove(i),
        })
    }

    // --- images -------------------------------------------------------------
    //
    // Neither touches `dirty`: an image is drawn but changes nothing `Resolved`
    // caches, since bounds come from the shape and the scene is walked afresh
    // every frame.

    pub(in crate::document) fn op_add_image(
        &mut self,
        id: ImageId,
        entry: ImageEntry,
    ) -> Result<Operation, OpError> {
        if self.images.contains_key(&id) {
            return Err(OpError::DuplicateImage(id));
        }
        self.images.insert(id.clone(), entry);
        Ok(Operation::RemoveImage { id })
    }

    /// **The removed entry travels in the inverse**, which is the whole reason
    /// this returns one rather than just an id: undoing a purge has to put the
    /// bytes back, and nothing else in the document is holding them.
    pub(in crate::document) fn op_remove_image(
        &mut self,
        id: ImageId,
    ) -> Result<Operation, OpError> {
        let entry = self
            .images
            .remove(&id)
            .ok_or_else(|| OpError::NoSuchImage(id.clone()))?;
        Ok(Operation::AddImage { id, entry })
    }

    pub(in crate::document) fn op_set_guide_position(
        &mut self,
        id: GuideId,
        position: f64,
    ) -> Result<Operation, OpError> {
        // The loader refuses a non-finite guide position (`io::schema`), so the
        // operation must too.
        if !position.is_finite() {
            return Err(OpError::NonFinite);
        }
        let guide = self.guide_mut(id)?;
        let old = std::mem::replace(&mut guide.position, position);
        Ok(Operation::SetGuidePosition { id, position: old })
    }

    pub(in crate::document) fn op_set_guide_color(
        &mut self,
        id: GuideId,
        color: Option<Color>,
    ) -> Result<Operation, OpError> {
        if color.is_some_and(|c| !color_is_finite(c)) {
            return Err(OpError::NonFinite);
        }
        let guide = self.guide_mut(id)?;
        let old = std::mem::replace(&mut guide.color, color);
        Ok(Operation::SetGuideColor { id, color: old })
    }

    /// Rescope a guide, moving its owner and its position together — see
    /// [`Operation::SetGuideScope`] for why they cannot be two operations.
    ///
    /// Inverts to itself carrying the old pair, so a guide dragged into a frame
    /// and undone is back where it was in the space it was in.
    pub(in crate::document) fn op_set_guide_scope(
        &mut self,
        id: GuideId,
        owner: NodeId,
        position: f64,
    ) -> Result<Operation, OpError> {
        // Validated before the guide is looked up mutably, so a rejected scope
        // leaves nothing half-changed.
        if !position.is_finite() {
            return Err(OpError::NonFinite);
        }
        self.check_guide_owner(owner)?;
        let guide = self.guide_mut(id)?;
        let old = (
            std::mem::replace(&mut guide.owner, owner),
            std::mem::replace(&mut guide.position, position),
        );
        Ok(Operation::SetGuideScope {
            id,
            owner: old.0,
            position: old.1,
        })
    }

    fn guide_mut(&mut self, id: GuideId) -> Result<&mut Guide, OpError> {
        self.guides
            .iter_mut()
            .find(|g| g.id == id)
            .ok_or(OpError::NoSuchGuide(id))
    }
}
