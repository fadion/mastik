//! The tree's handlers: the vault, creating, deleting, inserting and moving
//! nodes, their transform and geometry, and a node's own flags and pivot.

use crate::document::{Document, apply_geometry_patch, bars_frames, check_child_kind};
use crate::id::NodeId;
use crate::io::MAX_TREE_DEPTH;
use crate::limits::{affine_is_finite, clamp_affine};
use crate::naming::Numbering;
use crate::node::{BlendMode, FillRule, MaskMode, Node, NodeKind, Paint, Pivot};
use crate::op::{DirtySet, GeometryPatch, OpError, Operation};
use kurbo::Affine;
use rustc_hash::{FxHashMap, FxHashSet};

impl Document {
    /// Open the vault as an empty parentless `Root` (§15 D1012). Refused when one
    /// is open or the id is taken. Nothing is dirtied: nothing in it is drawn.
    pub(in crate::document) fn op_open_vault(&mut self, id: NodeId) -> Result<Operation, OpError> {
        if self.vault.is_some() {
            return Err(OpError::Vault(id, crate::kit::VaultRule::State));
        }
        if self.nodes.contains_key(&id) {
            return Err(OpError::DuplicateId(id));
        }
        let mut vault = Document::new(id).nodes.remove(&id).expect("just made");
        vault.name = "Kits".to_string();
        self.nodes.insert(id, vault);
        self.vault = Some(id);
        Ok(Operation::CloseVault { id })
    }

    /// Close the vault — only when it is `id` and holds nothing, so the inverse of
    /// an open undoes exactly that.
    pub(in crate::document) fn op_close_vault(&mut self, id: NodeId) -> Result<Operation, OpError> {
        let empty = self.nodes.get(&id).is_some_and(|n| n.children.is_empty());
        if self.vault != Some(id) || !empty {
            return Err(OpError::Vault(id, crate::kit::VaultRule::State));
        }
        self.nodes.remove(&id);
        self.vault = None;
        Ok(Operation::OpenVault { id })
    }

    // --- operation implementations ---

    #[allow(clippy::too_many_arguments)]
    pub(in crate::document) fn op_create(
        &mut self,
        id: NodeId,
        parent: NodeId,
        index: usize,
        kind: &NodeKind,
        transform: Option<Affine>,
        name: &Option<String>,
        dirty: &mut DirtySet,
        numbering: &mut Numbering,
    ) -> Result<Operation, OpError> {
        if self.nodes.contains_key(&id) {
            return Err(OpError::DuplicateId(id));
        }
        if matches!(kind, NodeKind::Root) {
            return Err(OpError::WrongKindForOp);
        }
        // The check has to be here and not only at the loader: past this line the
        // value is in the document and the next autosave writes a file that never
        // opens again. See [`OpError::NonFinite`] and `NodeKind::geometry_is_finite`.
        if !kind.geometry_is_finite() || transform.is_some_and(|t| !affine_is_finite(t)) {
            return Err(OpError::NonFinite);
        }
        let parent_node = self.nodes.get(&parent).ok_or(OpError::NoSuchNode(parent))?;
        if index > parent_node.children.len() {
            return Err(OpError::IndexOutOfRange);
        }
        check_child_kind(&parent_node.kind, kind)?;
        if matches!(kind, NodeKind::Artboard { .. }) && !self.frame_may_sit_under(parent) {
            return Err(OpError::ArtboardPlacement);
        }
        if self.depth_of(parent)? + 1 > MAX_TREE_DEPTH {
            return Err(OpError::TooDeep);
        }

        // **`None` means "number me among my new siblings"**, resolved here
        // (§15 D127; §5.7b names the sites that pass `Some`) because this is the
        // chokepoint: a tool added later is numbered without knowing numbering
        // exists, where a name computed per builder would be silent to forget.
        //
        // The op's result thus depends on the document it lands in. Invariant 3's
        // determinism is about ids, which still ride inside the op; a name is not
        // structural, and multiplayer (§12) must resolve rename conflicts anyway.
        let name = match name {
            Some(name) => {
                numbering.add(parent, name);
                name.clone()
            }
            None => numbering.name(self, parent, kind),
        };

        let mut stored = kind.clone();
        stored.clamp_geometry();
        // A mirror axis lands only where it holds, as `GeometryPatch::Path` keeps it.
        if let NodeKind::Path {
            path,
            corner_radii,
            mirror,
            ..
        } = &mut stored
        {
            *mirror = crate::symmetry::kept(path, corner_radii, *mirror);
        }
        // Runs end on the content's character boundaries, as every other op that
        // writes them keeps them: shaping panics on one that splits a character.
        if let NodeKind::Text {
            content,
            style,
            spans,
            para_spans,
            paragraph,
            ..
        } = &mut stored
        {
            *spans = spans.clamped(content, style);
            *para_spans = para_spans.clamped(content, paragraph);
        }
        let node = Node {
            id,
            parent: Some(parent),
            children: Vec::new(),
            kind: stored,
            transform: transform.map_or(Affine::IDENTITY, clamp_affine),
            name,
            visible: true,
            locked: false,
            proportions_locked: false,
            opacity: 1.0,
            blend: BlendMode::default_for(kind),
            // Frames clip by default (Figma's "clip content", on); nothing else
            // has a frame to clip to, so the flag is inert for other kinds.
            clip: kind.clips_children(),
            fill_hidden_in_export: false,
            // Nothing is a mask until someone says so: a layer that started out
            // clipping its siblings would be a shape that draws nothing, which
            // reads as the tool having failed.
            mask: false,
            mask_mode: MaskMode::default(),
            mask_inverted: false,
            fill_rule: FillRule::default(),
            paint: Paint::default(),
            // A fresh node pivots on its own centre, which is what `None` says.
            pivot: None,
            // Nothing is exportable until someone says it is (§7).
            exports: Vec::new(),
            // And nothing carries an effect until someone adds one (§5.3a).
            effects: Vec::new(),
            // Nor a layout grid, which a frame gets only when a designer asks
            // for one (`crate::container::grid`).
            grids: Vec::new(),
            // Nor insets: a new layer is placed by its transform until it is
            // pinned (`crate::container`).
            insets: Default::default(),
            display: None,
            item: Default::default(),
            component: false,
            link: None,
            swap: None,
            lineage: None,
            set: None,
            variant: Vec::new(),
            props: Vec::new(),
            description: String::new(),
            doc_link: String::new(),
            note: String::new(),
            credit: None,
            chart: None,
            list: None,
            element: None,
            href: String::new(),
            reactions: Vec::new(),
            play: Default::default(),
            tracks: Vec::new(),
            timeline: None,
            clock: Default::default(),
            detached_from: None,
            brush: None,
            origin: None,
            modes: Vec::new(),
            queries: Vec::new(),
            corner_vars: Default::default(),
            spacing_vars: Default::default(),
            visible_var: None,
            size_vars: Default::default(),
            text_vars: Default::default(),
            opacity_var: None,
            styles: Default::default(),
        };
        self.nodes.insert(id, node);
        self.nodes
            .get_mut(&parent)
            .expect("parent existence checked above")
            .children
            .insert(index, id);
        dirty.0.insert(id);
        dirty.0.insert(parent); // parent's union bounds grow
        Ok(Operation::DeleteNode { id })
    }

    pub(in crate::document) fn op_delete(
        &mut self,
        id: NodeId,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.is_root(id) {
            return Err(OpError::CannotModifyRoot);
        }
        let node = self.nodes.get(&id).ok_or(OpError::NoSuchNode(id))?;
        let parent_id = node.parent.ok_or(OpError::CannotModifyRoot)?;

        // Capture the subtree (root first) and its position before removal so
        // the inverse can restore identical ids at the identical place.
        let ids = self.subtree_ids(id);
        let captured: Vec<Node> = ids
            .iter()
            .map(|i| self.nodes[i].clone())
            .collect::<Vec<_>>();
        let index = self.nodes[&parent_id]
            .children
            .iter()
            .position(|c| *c == id)
            .expect("child must be listed in its parent");

        for i in &ids {
            self.nodes.remove(i);
            dirty.0.insert(*i);
        }
        self.nodes
            .get_mut(&parent_id)
            .expect("parent still present")
            .children
            .retain(|c| *c != id);
        dirty.0.insert(parent_id); // parent's union bounds shrink

        Ok(Operation::InsertSubtree {
            nodes: captured,
            parent: parent_id,
            index,
        })
    }

    pub(in crate::document) fn op_insert_subtree(
        &mut self,
        nodes: &[Node],
        parent: NodeId,
        index: usize,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if nodes.is_empty() {
            return Err(OpError::MalformedSubtree);
        }
        let parent_kind = self
            .nodes
            .get(&parent)
            .ok_or(OpError::NoSuchNode(parent))?
            .kind
            .clone();
        if index > self.nodes[&parent].children.len() {
            return Err(OpError::IndexOutOfRange);
        }

        // Ids must be unique within the subtree and not already in the document.
        let set: FxHashSet<NodeId> = nodes.iter().map(|n| n.id).collect();
        if set.len() != nodes.len() {
            return Err(OpError::MalformedSubtree);
        }
        for n in nodes {
            if self.nodes.contains_key(&n.id) {
                return Err(OpError::DuplicateId(n.id));
            }
        }

        // Exactly one node is the subtree root: its parent is outside the set.
        let roots: Vec<&Node> = nodes
            .iter()
            .filter(|n| n.parent.is_none_or(|p| !set.contains(&p)))
            .collect();
        let [root] = roots.as_slice() else {
            return Err(OpError::MalformedSubtree);
        };
        let root_id = root.id;

        // Internal integrity: every referenced child exists in the set, names
        // this node as its parent, and is listed exactly once; every internal
        // parent/child pair obeys the same kind rules `CreateNode` enforces.
        let by_id: FxHashMap<NodeId, &Node> = nodes.iter().map(|n| (n.id, n)).collect();
        let mut claimed: FxHashSet<NodeId> = FxHashSet::default();

        // Per-node invariants first, in their own pass. A subtree may never
        // carry a second document root, and every node must satisfy the field
        // invariants `apply` upholds elsewhere. Checking these before the
        // structural pass is what makes the *reported* error the interesting
        // one: a stray `Root` would otherwise surface as its parent's
        // `InvalidParent`, which says nothing about the real problem.
        for n in nodes {
            if matches!(n.kind, NodeKind::Root) {
                return Err(OpError::WrongKindForOp);
            }
            if !(0.0..=1.0).contains(&n.opacity) {
                return Err(OpError::BadOpacity);
            }
            if !n.blend.allowed_on(&n.kind) {
                return Err(OpError::WrongKindForOp);
            }
            // The same field invariant `op_create` upholds one door over. This is
            // the door an MCP write tool, an importer or a paste (`io::clip`, OS
            // clipboard text) comes through — traffic the model cannot vouch for.
            // Every coordinate a node carries (geometry, transform, pivot, effects,
            // paint) must be checked at every door that writes it (§15 D639, D831);
            // `op_set_fills` and `op_set_strokes` hold the paint half (§15 D451).
            if !n.kind.geometry_is_finite()
                || !affine_is_finite(n.transform)
                || n.pivot.is_some_and(|p| !p.is_finite())
                || !n.effects.iter().all(|e| e.is_finite())
                || !n.paint.fills.iter().all(|f| f.brush.is_finite())
                || !n.paint.strokes.iter().all(|s| s.value.is_finite())
                || !n.grids.iter().all(|g| g.is_finite())
            {
                return Err(OpError::NonFinite);
            }
            // Not for a history step, as at `op_set_effects`.
            if !self.restoring && !n.effects.iter().all(|e| crate::effect::blur_within_cap(e)) {
                return Err(OpError::BlurTooLarge);
            }
        }

        for n in nodes {
            for c in &n.children {
                let child = by_id.get(c).ok_or(OpError::MalformedSubtree)?;
                if child.parent != Some(n.id) {
                    return Err(OpError::MalformedSubtree);
                }
                if !claimed.insert(*c) {
                    return Err(OpError::MalformedSubtree);
                }
                check_child_kind(&n.kind, &child.kind)?;
            }
        }

        // The converse of the loop above, which walks from each node to its listed
        // children: every non-root node must also **be** somebody's child, or it is
        // an orphan that panics `DeleteNode`, `Reparent` and `Reorder` and saves a
        // file whose load fails (§15 D423). Reachable from the public API alone
        // (two `capture_subtree` snapshots composed), and the loader's check (5)
        // already enforces it; the two doors into the tree must hold the same
        // standard (§5.11).
        //
        // A count is not a reachability check: a cycle among the nodes balances it
        // (§15 D832). So walk it, as the loader does. The depth rides along (the
        // loader's check (6)): a 300-deep payload arrives in one paste.
        //
        // The bound is absolute, so the parent's own depth is part of it. The
        // upward walk is bounded too: a cycle among existing nodes is an invariant
        // violation, but hanging on one is worse than refusing it.
        let parent_depth = self.depth_of(parent)?;

        let mut visited: FxHashSet<NodeId> = FxHashSet::default();
        visited.insert(root_id);
        let mut stack = vec![(root_id, parent_depth + 1)];
        while let Some((id, depth)) = stack.pop() {
            if depth > MAX_TREE_DEPTH {
                return Err(OpError::TooDeep);
            }
            for c in &by_id[&id].children {
                if visited.insert(*c) {
                    stack.push((*c, depth + 1));
                }
            }
        }
        if visited.len() != nodes.len() {
            return Err(OpError::MalformedSubtree);
        }

        check_child_kind(&parent_kind, &root.kind)?;

        // No frame under a boolean or a mask, inside the subtree or above it
        // (§15 D876) — carried down the walk as one flag, seeded from the chain
        // the subtree lands in. The pasted text is a template from outside the
        // process (`io::clip`), so its own inside is not vouched for either.
        let mut stack = vec![(root_id, !self.frame_may_sit_under(parent))];
        while let Some((id, barred)) = stack.pop() {
            let n = by_id[&id];
            if barred && matches!(n.kind, NodeKind::Artboard { .. }) {
                return Err(OpError::ArtboardPlacement);
            }
            let barred = barred || bars_frames(n);
            stack.extend(n.children.iter().map(|c| (*c, barred)));
        }

        // Held to the geometry and stroke limits as the operations that write
        // each field hold them; a history step's nodes are already within them.
        for n in nodes {
            let mut n = n.clone();
            n.kind.clamp_geometry();
            n.transform = clamp_affine(n.transform);
            n.pivot = n.pivot.map(Pivot::clamped);
            n.paint
                .strokes
                .iter_mut()
                .for_each(|s| s.value.clamp_lengths());
            n.insets.clamp_lengths();
            if let Some(d) = &mut n.display {
                d.clamp_lengths();
            }
            n.item.clamp_lengths();
            dirty.0.insert(n.id);
            self.nodes.insert(n.id, n);
        }
        // The root attaches to `parent` (a no-op for delete-undo, meaningful for
        // paste/duplicate where the caller retargets it).
        self.nodes.get_mut(&root_id).expect("just inserted").parent = Some(parent);
        self.nodes
            .get_mut(&parent)
            .expect("parent existence checked above")
            .children
            .insert(index, root_id);

        Ok(Operation::DeleteNode { id: root_id })
    }

    pub(in crate::document) fn op_set_transform(
        &mut self,
        id: NodeId,
        transform: Affine,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // `build::local_for_world` inverts the parent's world transform unguarded,
        // and `svg_in` accepts a singular parent (finite, not invertible), so a
        // `NaN` transform can arrive here. See [`OpError::NonFinite`].
        if !affine_is_finite(transform) {
            return Err(OpError::NonFinite);
        }
        let old = {
            let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
            let old = node.transform;
            node.transform = clamp_affine(transform);
            old
        };
        // **This node alone**: `Resolved::update` expands the subtree itself
        // (`collect_subtree`, §15 D590). Listing descendants here would repeat that
        // and stop `update` telling why a node was dirty, so its text pass would
        // re-shape every text under a nudged group, though a text layout depends on
        // nothing outside its own node.
        dirty.0.insert(id);
        Ok(Operation::SetTransform { id, transform: old })
    }

    /// How many ancestors `id` has, the root's depth being 0. The walk is
    /// bounded: a cycle among stored nodes is an invariant violation, but
    /// hanging on one is worse than refusing it.
    fn depth_of(&self, id: NodeId) -> Result<usize, OpError> {
        let mut depth = 0usize;
        let mut up = self.nodes.get(&id).and_then(|n| n.parent);
        while let Some(at) = up {
            depth += 1;
            if depth > MAX_TREE_DEPTH {
                return Err(OpError::TooDeep);
            }
            up = self.nodes.get(&at).and_then(|n| n.parent);
        }
        Ok(depth)
    }

    /// The levels in `id`'s subtree, `id` counting one; walked without
    /// recursion.
    fn height_of(&self, id: NodeId) -> usize {
        let mut deepest = 0;
        let mut stack = vec![(id, 1usize)];
        while let Some((at, level)) = stack.pop() {
            deepest = deepest.max(level);
            if let Some(n) = self.nodes.get(&at) {
                stack.extend(n.children.iter().map(|c| (*c, level + 1)));
            }
        }
        deepest
    }

    pub(in crate::document) fn op_reparent(
        &mut self,
        id: NodeId,
        new_parent: NodeId,
        index: usize,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.is_root(id) {
            return Err(OpError::CannotModifyRoot);
        }
        let old_parent = self
            .nodes
            .get(&id)
            .ok_or(OpError::NoSuchNode(id))?
            .parent
            .ok_or(OpError::CannotModifyRoot)?;
        if !self.nodes.contains_key(&new_parent) {
            return Err(OpError::NoSuchNode(new_parent));
        }
        // Reparenting a node into itself or one of its descendants would form a
        // cycle. `subtree_ids` includes `id` itself, covering the self case.
        let subtree = self.subtree_ids(id);
        if subtree.contains(&new_parent) {
            return Err(OpError::WouldCycle);
        }
        let child_kind = self.nodes[&id].kind.clone();
        let new_parent_kind = self.nodes[&new_parent].kind.clone();
        check_child_kind(&new_parent_kind, &child_kind)?;
        // The subtree already obeys the frame rule inside itself; what can break
        // it is the chain it is moving under (§15 D876).
        if !self.frame_may_sit_under(new_parent) && self.holds_a_frame(id) {
            return Err(OpError::ArtboardPlacement);
        }
        // The loader's depth bound: two chains each within it compose past it in
        // one drag.
        if self.depth_of(new_parent)? + self.height_of(id) > MAX_TREE_DEPTH {
            return Err(OpError::TooDeep);
        }

        let old_index = self.nodes[&old_parent]
            .children
            .iter()
            .position(|c| *c == id)
            .expect("child must be listed in its parent");
        self.nodes
            .get_mut(&old_parent)
            .expect("old parent present")
            .children
            .retain(|c| *c != id);

        // Index is validated against the target list as it stands at insertion
        // time (post-removal when reparenting within the same parent). Erroring
        // here is safe: `apply` restores every node written before an error.
        let new_len = self.nodes[&new_parent].children.len();
        if index > new_len {
            return Err(OpError::IndexOutOfRange);
        }
        self.nodes.get_mut(&id).expect("node present").parent = Some(new_parent);
        self.nodes
            .get_mut(&new_parent)
            .expect("new parent present")
            .children
            .insert(index, id);

        for d in subtree {
            dirty.0.insert(d);
        }
        // Both parents' union bounds change; the old parent is not an ancestor
        // of the moved node anymore, so it must be listed explicitly.
        dirty.0.insert(old_parent);
        dirty.0.insert(new_parent);
        Ok(Operation::Reparent {
            id,
            new_parent: old_parent,
            index: old_index,
        })
    }

    pub(in crate::document) fn op_reorder(
        &mut self,
        id: NodeId,
        index: usize,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        if self.is_root(id) {
            return Err(OpError::CannotModifyRoot);
        }
        let parent = self
            .nodes
            .get(&id)
            .ok_or(OpError::NoSuchNode(id))?
            .parent
            .ok_or(OpError::CannotModifyRoot)?;
        let old_index = self.nodes[&parent]
            .children
            .iter()
            .position(|c| *c == id)
            .expect("child must be listed in its parent");
        self.nodes
            .get_mut(&parent)
            .expect("parent present")
            .children
            .retain(|c| *c != id);
        let len = self.nodes[&parent].children.len();
        if index > len {
            return Err(OpError::IndexOutOfRange);
        }
        self.nodes
            .get_mut(&parent)
            .expect("parent present")
            .children
            .insert(index, id);
        dirty.0.insert(id);
        Ok(Operation::Reorder {
            id,
            index: old_index,
        })
    }

    pub(in crate::document) fn op_set_geometry(
        &mut self,
        id: NodeId,
        patch: &GeometryPatch,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let old = {
            let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
            apply_geometry_patch(&mut node.kind, patch)?
        };
        for d in self.subtree_ids(id) {
            dirty.0.insert(d);
        }
        Ok(Operation::SetGeometry { id, geometry: old })
    }

    pub(in crate::document) fn op_set_name(
        &mut self,
        id: NodeId,
        name: &str,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = std::mem::replace(&mut node.name, name.to_string());
        dirty.0.insert(id);
        Ok(Operation::SetName { id, name: old })
    }

    pub(in crate::document) fn op_set_visible(
        &mut self,
        id: NodeId,
        visible: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.visible;
        node.visible = visible;
        dirty.0.insert(id);
        Ok(Operation::SetVisible { id, visible: old })
    }

    pub(in crate::document) fn op_set_locked(
        &mut self,
        id: NodeId,
        locked: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.locked;
        node.locked = locked;
        dirty.0.insert(id);
        Ok(Operation::SetLocked { id, locked: old })
    }

    /// Nothing derived depends on the flag — no bounds, no spatial index, no
    /// paint — so only the node itself is dirtied. It changes what the *next*
    /// resize does, not anything already on screen.
    pub(in crate::document) fn op_set_proportions_locked(
        &mut self,
        id: NodeId,
        locked: bool,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.proportions_locked;
        node.proportions_locked = locked;
        dirty.0.insert(id);
        Ok(Operation::SetProportionsLocked { id, locked: old })
    }

    /// Like the proportion lock, nothing already drawn depends on it: the pivot is
    /// read by the next rotate or mirror. Only the node is dirtied, so the canvas
    /// redraws the marker.
    pub(in crate::document) fn op_set_pivot(
        &mut self,
        id: NodeId,
        pivot: Option<Pivot>,
        dirty: &mut DirtySet,
    ) -> Result<Operation, OpError> {
        // Invariant 8 (§15 D639): `serde_json` writes a non-finite pivot as `null`
        // and the file will not load. See [`Pivot::is_finite`] for why the
        // producers' own extent floors are not this check.
        if pivot.is_some_and(|p| !p.is_finite()) {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let old = node.pivot;
        node.pivot = pivot.map(Pivot::clamped);
        dirty.0.insert(id);
        Ok(Operation::SetPivot { id, pivot: old })
    }
}
