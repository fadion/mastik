//! The selection and arrangement verbs that live on the app: select all, same and
//! inverse, nudge and size steps, restack, group and ungroup, frame, the component
//! verbs, duplicate and delete.

use super::*;

impl MastikApp {
    /// Ctrl+D: a copy in place, then — for a copy of a copy ([`CloneChain`]) — a copy
    /// that repeats however far the last one was moved, so repeated presses lay out a row.
    pub(crate) fn duplicate_selection(&mut self) {
        if self.duplicate_guides() {
            return;
        }
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        let step = self.clone_step(&ids);
        let placements = build::duplicate_placements(&self.session.doc, &ids);
        // A duplicate lands in its own document: no pictures or kits to carry.
        self.insert_all(
            placements,
            "Duplicated",
            step,
            &[],
            &[],
            &Default::default(),
            &[],
        );

        let mut made = build::outermost(&self.session.doc, self.session.selection.ids());
        made.sort();
        self.clones = made
            .first()
            .and_then(|&first| self.origin_of(first))
            .map(|at| CloneChain {
                last: made,
                placed_at: at,
                step,
            });
    }

    /// How far the next duplicate of `ids` is offset: zero unless they are the chain's
    /// last clones, then how far they have moved since (or, if unmoved, the step
    /// already being repeated).
    pub(super) fn clone_step(&self, ids: &[NodeId]) -> Vec2 {
        let mut ids = ids.to_vec();
        ids.sort();
        let Some(chain) = self.clones.as_ref().filter(|c| c.last == ids) else {
            return Vec2::ZERO;
        };
        let Some(now) = ids.first().and_then(|&id| self.origin_of(id)) else {
            return Vec2::ZERO;
        };
        let moved = now - chain.placed_at;
        if moved.hypot() > 1e-6 {
            moved
        } else {
            chain.step
        }
    }

    /// A node's origin in world space, which the clone chain measures movement against.
    pub(super) fn origin_of(&self, id: NodeId) -> Option<Point> {
        Some(self.session.resolved.world_transform(id)? * Point::ZERO)
    }

    pub(crate) fn delete_selection(&mut self) {
        if !self.session.selection.guides().is_empty() {
            self.remove_selected_guides();
            return;
        }
        // Counted before the delete, which bakes them (`live_brush::orphaned`).
        let baked = mastik_core::live_brush::orphaned(
            &self.session.doc,
            &build::outermost(&self.session.doc, self.session.selection.ids()),
        )
        .len();
        // Likewise the pattern fills that tile what goes.
        let unsourced = mastik_core::pattern::orphaned(
            &self.session.doc,
            &build::outermost(&self.session.doc, self.session.selection.ids()),
        );
        let Some(d) = self.delete_layers() else {
            return;
        };
        // What the two early sentences add of the rest: a main's instances the
        // delete detached, the motion they dropped, and the guides that went.
        let rest = {
            let mut rest = String::new();
            if d.detached > 0 {
                rest.push_str(&format!(
                    " · {} detached{}",
                    crate::ui::count(d.detached, "instance"),
                    playing_without(&d.lost)
                ));
            }
            if d.guides > 0 {
                rest.push_str(&format!(
                    " · {} removed",
                    crate::ui::count(d.guides, "guide")
                ));
            }
            rest
        };
        if unsourced > 0 {
            let what = match &d.name {
                Some(name) => format!("“{name}”"),
                None => crate::ui::count(d.count, "layer"),
            };
            let fills = match unsourced {
                1 => "1 pattern fill lost its source".to_string(),
                n => format!("{n} pattern fills lost their source"),
            };
            let baked = match baked {
                0 => String::new(),
                n => format!(" · baked the {} it brushed", crate::ui::count(n, "layer")),
            };
            return self.session.info(format!(
                "Deleted {what} — {fills}{baked}{rest} · Ctrl+Z to undo"
            ));
        }
        if baked > 0 {
            let what = match &d.name {
                Some(name) => name.clone(),
                None => crate::ui::count(d.count, "layer"),
            };
            return self.session.info(format!(
                "Deleted {what} · baked the {} it brushed{rest}",
                crate::ui::count(baked, "layer")
            ));
        }
        // A detach leads the clauses: the instances, then the guides.
        let detached = rest.trim_start_matches(" · ");
        self.session.info(match (d.guides, d.detached, d.name) {
            (_, 1.., Some(name)) => format!("Deleted “{name}” — {detached} · Ctrl+Z to undo"),
            (_, 1.., None) => format!(
                "Deleted {} — {detached} · Ctrl+Z to undo",
                crate::ui::count(d.count, "layer"),
            ),
            (0, _, _) => format!("Deleted {}", crate::ui::count(d.count, "layer")),
            (n, _, _) => format!(
                "Deleted {} and {}",
                crate::ui::count(d.count, "layer"),
                crate::ui::count(n, "guide")
            ),
        });
    }

    /// Delete the selected layers in one commit and say what that did; `None` when
    /// nothing was selected or the commit refused. Shared by [`Self::delete_selection`]
    /// and [`Self::cut_selection`].
    pub(super) fn delete_layers(&mut self) -> Option<Deleted> {
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        if ids.is_empty() {
            return None;
        }
        // The registry's `delete_node` edit: the frames' guides, the layers, and the
        // relinks that detach a deleted main's instances. Counted for the status line.
        let tx = build::delete(&self.session.doc, &ids);
        let guides =
            tx.0.iter()
                .filter(|op| matches!(op, Operation::RemoveGuide { .. }))
                .count();
        let detached =
            tx.0.iter()
                .filter(|op| {
                    matches!(op, Operation::SetLink { id, link: None }
                    if mastik_core::component::instance_root(&self.session.doc, *id) == Some(*id))
                })
                .count();
        let lost = mastik_core::keying::stranded_dropped(&self.session.doc, &tx);
        // For the message, so as drawn.
        let name = match ids.as_slice() {
            [one] => (self.session.doc.get(*one).is_some())
                .then(|| crate::private::layer(&self.session.doc, *one).into_owned()),
            _ => None,
        };
        // Every link into what goes, read before the commit, so a cut can give them back.
        let doc = &self.session.doc;
        let going: HashSet<NodeId> = build::subtree_nodes(doc, &ids).into_iter().collect();
        let pages: Vec<NodeId> = doc.page_ids().collect();
        let held: Vec<(NodeId, NodeId, Option<NodeId>)> = build::subtree_nodes(doc, &pages)
            .into_iter()
            .filter(|id| !going.contains(id))
            .filter_map(|id| {
                let n = doc.get(id)?;
                Some((id, n.link()?, n.swap()))
            })
            .filter(|(_, src, _)| going.contains(src))
            .collect();
        if !self.session.commit(tx) {
            return None;
        }
        self.session.selection.clear();
        let links = held
            .into_iter()
            .filter_map(|(id, src, swap)| {
                let n = self.session.doc.get(id)?;
                (n.link() != Some(src)).then(|| TakenLink {
                    id,
                    was: (src, swap),
                    left: (n.link(), n.swap()),
                })
            })
            .collect();
        Some(Deleted {
            count: ids.len(),
            guides,
            detached,
            lost,
            name,
            links,
        })
    }

    pub(crate) fn child_count(&self, parent: NodeId) -> usize {
        self.session
            .doc
            .get(parent)
            .map(|n| n.children().len())
            .unwrap_or(0)
    }

    pub(crate) fn select_all(&mut self) {
        // Everything inside artboards plus loose layers, replacing a guide selection.
        // The frames fallback asks the unfiltered range: frames whose contents are all
        // locked must select nothing, or `Delete` would take the frames with them.
        let range = self.marquee_range();
        let ids = if range.is_empty() {
            self.root_artboards()
        } else {
            range
        };
        self.session.selection.set(
            ids.into_iter()
                .filter(|id| self.may_select_in_bulk(*id))
                .collect(),
        );
    }

    /// The layer *Select same* compares against: the key layer, else a lone selected
    /// one, when it has the property `same` names — else the sentence the palette
    /// dims the row with.
    pub(crate) fn select_same_source(&self, same: Same) -> Result<NodeId, &'static str> {
        let sel = &self.session.selection;
        let Some(id) = sel.key().or_else(|| sel.single()) else {
            return Err(if sel.is_empty() {
                crate::menu::NEEDS_SELECTION
            } else {
                "Make one of these the key layer to match it"
            });
        };
        let doc = &self.session.doc;
        doc.get(id).ok_or(crate::menu::NEEDS_SELECTION)?;
        if same.has(doc, id) {
            return Ok(id);
        }
        Err(match same {
            Same::Fill => "This layer has no fill",
            Same::Stroke => "This layer has no stroke",
            Same::Font => "This is not a text layer",
            Same::Effect => "This layer has no effects",
        })
    }

    /// Replace the selection with every layer on the current page sharing the source
    /// layer's fills, strokes, font or effects ([`Self::select_same_source`]),
    /// the source included. Locked layers are left out and counted, as
    /// `select_by_color` does.
    pub(crate) fn select_same(&mut self, same: Same) {
        let Ok(source) = self.select_same_source(same) else {
            return;
        };
        let doc = &self.session.doc;
        let matches = |id: NodeId| same.shared(doc, source, id);
        let mut found = Vec::new();
        let mut stack: Vec<NodeId> = doc
            .get(self.session.page)
            .map(|r| r.children().iter().rev().copied().collect())
            .unwrap_or_default();
        while let Some(id) = stack.pop() {
            // The vault's vendored mains are never selected.
            if Some(id) == doc.vault() {
                continue;
            }
            let Some(node) = doc.get(id) else { continue };
            if matches(id) {
                found.push(id);
            }
            stack.extend(node.children().iter().rev().copied());
        }
        let (found, counted, locked) = self.bulk_pick(found);
        let what = match same {
            Same::Fill => "fill",
            Same::Stroke => "stroke",
            Same::Font => "font",
            Same::Effect => "effects",
        };
        let n = found.len();
        self.entered_group = None;
        self.session.selection.set(found);
        self.session.info(match (n, locked) {
            (1, 0) => format!("Selected 1 layer with this {what}"),
            (n, 0) => format!("Selected {n} layers with the same {what}"),
            (n, l) => format!("Selected {n} of {counted} layers with the same {what} — {l} locked"),
        });
    }

    /// The layers *Select matching layers* matches from: the selected ones inside a
    /// frame or group, since a top-level layer has no place to match by — else the
    /// sentence the palette dims the row with.
    pub(crate) fn select_matching_sources(&self) -> Result<Vec<NodeId>, &'static str> {
        let sel = &self.session.selection;
        if sel.is_empty() {
            return Err(crate::menu::NEEDS_SELECTION);
        }
        let doc = &self.session.doc;
        let inside: Vec<NodeId> = sel
            .ids()
            .iter()
            .copied()
            .filter(|id| {
                doc.get(*id)
                    .and_then(|n| n.parent())
                    .is_some_and(|p| !doc.is_page(p))
            })
            .collect();
        if inside.is_empty() {
            Err("Select a layer inside a frame or group")
        } else {
            Ok(inside)
        }
    }

    /// Replace the selection with the same layer in each copy of its repeated
    /// blocks on the current page (`mastik_core::matching::matching_layers`), the sources
    /// included. Locked layers are left out and counted, as `select_same` does.
    pub(crate) fn select_matching(&mut self) {
        let Ok(sources) = self.select_matching_sources() else {
            return;
        };
        let mut found =
            mastik_core::matching::matching_layers(&self.session.doc, self.session.page, &sources);
        let counted = found.len();
        found.retain(|id| self.may_select_in_bulk(*id));
        let locked = counted - found.len();
        let n = found.len();
        self.entered_group = None;
        self.session.selection.set(found);
        self.session.info(match locked {
            _ if counted <= sources.len() => "No other layer matches".to_string(),
            0 => format!("Selected {n} matching layers"),
            l => format!("Selected {n} of {counted} matching layers — {l} locked"),
        });
    }

    /// Replace the selection with the layers beside it that it leaves out: every child
    /// of each selected layer's parent that is not selected, locked ones skipped.
    pub(crate) fn select_inverse(&mut self) {
        let doc = &self.session.doc;
        let ids = build::outermost(doc, self.session.selection.ids());
        if ids.is_empty() {
            return;
        }
        let mut parents: Vec<NodeId> = Vec::new();
        for p in ids
            .iter()
            .filter_map(|id| doc.get(*id).and_then(|n| n.parent()))
        {
            if !parents.contains(&p) {
                parents.push(p);
            }
        }
        let others: Vec<NodeId> = parents
            .iter()
            .filter_map(|p| doc.get(*p))
            .flat_map(|p| p.children().iter().copied())
            .filter(|c| !ids.contains(c) && Some(*c) != doc.vault())
            .filter(|c| self.may_select_in_bulk(*c))
            .collect();
        if others.is_empty() {
            self.session
                .info("Nothing else to select beside these layers");
            return;
        }
        self.session.selection.set(others);
    }

    /// The layers a marquee or Ctrl+A can pick: the direct children of every frame and
    /// the root's own non-frame children. A chart on the page is picked whole, never
    /// its parts.
    ///
    /// Locked layers are filtered here, once for every caller: the lock is enforced only
    /// at selection time. A row click or a frame's tag can still select one.
    pub(crate) fn marquee_candidates(&self) -> Vec<NodeId> {
        let mut ids = self.marquee_range();
        ids.retain(|id| self.may_select_in_bulk(*id));
        ids
    }

    /// Whether a door that selects a set may put `id` in it: the one statement for
    /// [`Self::marquee_candidates`], [`Self::select_all`], [`Self::select_all_instances`]
    /// and `inspector::select_by_color`.
    ///
    /// The effective lock, so a layer inside a locked group is refused too. Visibility is
    /// deliberately not part of it: a hidden layer is editable.
    pub(crate) fn may_select_in_bulk(&self, id: NodeId) -> bool {
        !mastik_core::query::is_effectively_locked(&self.session.doc, id) && !self.never_in_bulk(id)
    }

    /// Whether `id` is never in a bulk pick, locked or not. A slice is picked on its
    /// own (`crate::tools::slice`), never swept up with the art; a chart's part
    /// never, as a chart selects whole; a list's copy never, as a list picks whole
    /// and its copies are remade.
    fn never_in_bulk(&self, id: NodeId) -> bool {
        let doc = &self.session.doc;
        mastik_core::chart::owner(doc, id).is_some()
            || mastik_core::list::copy_owner(doc, id).is_some()
            || doc
                .get(id)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Slice { .. }))
    }

    /// `ids` as a bulk pick takes them, the ones never picked dropped unsaid, and
    /// how many of the rest it left out for their lock: the count a status line
    /// calls "locked".
    pub(crate) fn bulk_pick(&self, mut ids: Vec<NodeId>) -> (Vec<NodeId>, usize, usize) {
        ids.retain(|id| !self.never_in_bulk(*id));
        let counted = ids.len();
        ids.retain(|id| self.may_select_in_bulk(*id));
        let locked = counted - ids.len();
        (ids, counted, locked)
    }

    /// [`Self::marquee_candidates`] before the lock filter. Never select from it: it only
    /// tells `select_all`'s fallback whether the range was empty, not all locked.
    fn marquee_range(&self) -> Vec<NodeId> {
        let mut ids = Vec::new();
        for artboard in self.root_artboards() {
            match self.session.doc.get(artboard) {
                Some(node) if node.chart().is_some() => ids.push(artboard),
                Some(node) => ids.extend(node.children().iter().copied()),
                None => {}
            }
        }
        if let Some(root) = self.session.doc.get(self.session.page) {
            ids.extend(root.children().iter().copied().filter(|c| {
                !matches!(
                    self.session.doc.get(*c).map(|n| n.kind()),
                    Some(NodeKind::Artboard { .. })
                )
            }));
        }
        ids
    }

    pub(super) fn nudge(&mut self, delta: Vec2) {
        // A guide nudges along its one axis; the cross-axis arrow is silently inert.
        if !self.session.selection.guides().is_empty() {
            self.nudge_guides(delta);
            return;
        }
        if self.session.selection.is_empty() {
            return;
        }
        let ids = self.session.selection.ids().to_vec();
        let tx = build::move_by_world(&self.session.doc, &self.session.resolved, &ids, delta);
        match tx {
            // A burst of taps is one undo step, under its own verb so it never
            // merges with a point nudge. The camera stays put: zoomed in to align
            // by the pixel, any pan to show the selection moves what is being
            // lined up.
            Ok(tx) => {
                self.session.commit_run(tx, "nudge-layers");
            }
            Err(e) => self.session.fail(format!("Nudge failed: {e}")),
        }
    }

    /// Grow or shrink the selection's box by `delta` points per axis —
    /// `Ctrl`+arrows. Positive is wider and taller.
    ///
    /// Held by its top-left corner. The arithmetic is the inspector's W/H fields': one
    /// layer through [`mastik_core::edit::resize_box_to`], several through
    /// [`mastik_core::edit::resize_selection`] over the world union.
    ///
    /// A 1pt floor per axis stops the ask going negative (which would reflect the layer
    /// across its anchored edge). A proportion-locked selection
    /// ([`mastik_core::edit::proportions_locked`]) scales both axes, the arrow naming the
    /// driver. Guides are inert.
    pub(super) fn size_step(&mut self, delta: Vec2) {
        if self.session.selection.is_empty() {
            return;
        }
        let Some((roots, union)) = self.selection_union() else {
            return;
        };
        let want = |extent: f64, d: f64| (extent + d).max(1.0);
        // Read across the whole selection, as `canvas::keep_ratio` does.
        let locked =
            mastik_core::edit::proportions_locked(&self.session.doc, self.session.selection.ids());
        // Which arrow was pressed; the keymap never sets both.
        let drove_x = delta.x != 0.0;
        let paired = |now: mastik_core::kurbo::Size, asked: mastik_core::kurbo::Size| {
            if locked {
                mastik_core::edit::paired_size(now, asked, drove_x)
            } else {
                asked
            }
        };
        let tx = match roots.as_slice() {
            [id] => {
                let Some(local) =
                    mastik_core::query::local_box(&self.session.doc, &self.session.resolved, *id)
                else {
                    return;
                };
                let now = mastik_core::kurbo::Size::new(local.width(), local.height());
                let asked = mastik_core::kurbo::Size::new(
                    want(local.width(), delta.x),
                    want(local.height(), delta.y),
                );
                mastik_core::edit::resize_box_to(
                    &self.session.doc,
                    &self.session.resolved,
                    *id,
                    paired(now, asked),
                )
            }
            _ => {
                let now = mastik_core::kurbo::Size::new(union.width(), union.height());
                let asked = mastik_core::kurbo::Size::new(
                    want(union.width(), delta.x),
                    want(union.height(), delta.y),
                );
                let size = paired(now, asked);
                mastik_core::edit::resize_selection(
                    &self.session.doc,
                    &self.session.resolved,
                    &roots,
                    mastik_core::edit::SelectionBox::upright(union),
                    mastik_core::edit::Handle::BottomRight,
                    // Both from `min`: the far edge stops being "unchanged" once paired.
                    Point::new(union.min_x() + size.width, union.min_y() + size.height),
                    // Never `keep_ratio`: it takes the larger factor, so a one-axis shrink
                    // would compare against 1.0 and refuse to shrink.
                    mastik_core::edit::Resize::geometry(false, false),
                )
            }
        };
        if tx.0.is_empty() {
            return;
        }
        // Its own verb, so a nudge and a resize never coalesce.
        self.session.commit_run(tx, "resize-layers");
    }

    /// Restack the selection. Reported when nothing moved, or a layer already at the
    /// front would look like a shortcut that failed to fire.
    pub(crate) fn restack(&mut self, mv: build::ZMove) {
        if self.session.selection.is_empty() {
            return;
        }
        let ids = self.session.selection.ids().to_vec();
        let tx = build::z_order(&self.session.doc, &ids, mv);
        if tx.0.is_empty() {
            self.session.info(match mv {
                build::ZMove::Forward | build::ZMove::Front => "Already at the front",
                build::ZMove::Backward | build::ZMove::Back => "Already at the back",
            });
            return;
        }
        if self.session.commit(tx) {
            self.session.info(match mv {
                build::ZMove::Forward => "Brought forward",
                build::ZMove::Backward => "Sent backward",
                build::ZMove::Front => "Brought to front",
                build::ZMove::Back => "Sent to back",
            });
        }
    }

    /// *Group selection* (`Ctrl+G`) and the identity row's group button.
    pub(crate) fn group_selection(&mut self) {
        let ids = self.session.selection.ids().to_vec();
        if ids.len() < 2 {
            self.session.info("Select two or more layers to group");
            return;
        }
        match build::group(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            &ids,
        ) {
            Ok((tx, group_id)) => {
                self.name_step_as(crate::menu::Item::Group);
                if self.session.commit(tx) {
                    self.finish_grouping(group_id);
                }
            }
            Err(e) => self.session.fail(format!("Cannot group: {e}")),
        }
    }

    /// *Frame selection*: wrap the selection in a new frame sized to its union.
    /// One layer is enough, unlike grouping. The frame is left open in the layers tree,
    /// where grouping leaves its group shut.
    pub(crate) fn frame_selection(&mut self) {
        let ids = self.session.selection.ids().to_vec();
        if ids.is_empty() {
            self.session.info("Select a layer to frame");
            return;
        }
        match build::frame(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            &ids,
        ) {
            Ok((tx, frame_id)) => {
                if self.session.commit(tx) {
                    self.session.selection.set_one(frame_id);
                    self.session.info("Framed");
                }
            }
            Err(e) => self.session.fail(format!("Cannot frame: {e}")),
        }
    }

    /// *Add flex layout* (`Shift+A`): a flex layout read from where the children
    /// sit (`build::flex_from_placement`) on every selected frame and group without
    /// one, or — when the selection holds anything else — on a frame wrapped around
    /// it, in one undo step.
    pub(crate) fn add_layout(&mut self) {
        let doc = &self.session.doc;
        let res = &self.session.resolved;
        let ids = build::outermost(doc, self.session.selection.ids());
        if ids.is_empty() {
            self.session.info("Select a layer to add a layout");
            return;
        }
        let containers = ids.iter().all(|id| {
            doc.get(*id)
                .is_some_and(|n| mastik_core::container::is_container(n.kind()))
        });
        if containers {
            let ops: Vec<Operation> = ids
                .iter()
                .filter_map(|id| build::flex_from_placement(doc, res, *id))
                .flatten()
                .collect();
            if ops.is_empty() {
                self.session.info("Already laid out");
            } else {
                self.name_step_as(crate::menu::Item::AddLayout);
                self.commit_edit(Transaction(ops));
            }
            return;
        }
        let (mut tx, frame) = match build::frame(doc, res, &mut self.session.ids, &ids) {
            Ok(framed) => framed,
            Err(e) => return self.session.fail(format!("Cannot frame: {e}")),
        };
        // The layout is read from the framed document, the frame's children in it,
        // laid out by updating a copy rather than rebuilding every node.
        let mut after = doc.clone();
        let Ok(outcome) = after.apply(&tx) else {
            return self.session.fail("Cannot frame the selection");
        };
        let mut laid = res.clone();
        laid.update(&after, &outcome.dirty);
        tx.0.extend(build::flex_from_placement(&after, &laid, frame).unwrap_or_default());
        self.name_step_as(crate::menu::Item::AddLayout);
        if self.commit_edit(tx) {
            self.session.selection.set_one(frame);
        }
    }

    /// *Create component* (`Ctrl+Alt+K`): make the selected frame or group a main
    /// component, or wrap anything else in a frame first and make that the main, in
    /// one undo step. Only the wrap speaks (the tree changed shape).
    ///
    /// A refusal names its rule ([`crate::menu::create_refusal`]), asked through
    /// [`Self::create_component_refusal`] so the row, the chord and the commit agree.
    pub(crate) fn create_component(&mut self) {
        use mastik_core::component::NotMain;
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        let made = build::make_component(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            &ids,
        );
        match made {
            Err(build::MakeError::Nothing) => {
                self.session.info("Select a layer to make a component")
            }
            Err(build::MakeError::Not(NotMain::Already)) => {
                self.session.info("Already a component")
            }
            Err(build::MakeError::Not(why)) => self.session.fail(crate::menu::create_refusal(why)),
            Err(build::MakeError::Frame(e)) => {
                self.session.fail(format!("Cannot make a component: {e}"))
            }
            // In place: no toast, since the tree kept its shape.
            Ok((tx, main)) if ids == [main] => {
                self.session.commit(tx);
            }
            Ok((tx, main)) => {
                if self.session.commit(tx) {
                    self.session.selection.set_one(main);
                    let name = crate::private::layer(&self.session.doc, main).into_owned();
                    self.session.info(format!(
                        "Created “{name}” — {} wrapped in a frame · Ctrl+Z to undo",
                        crate::ui::count(ids.len(), "layer")
                    ));
                }
            }
        }
    }

    /// Why *Create component* would refuse the selection, or `None` when it would commit
    /// — asked by [`Self::create_component`] and the menu row's dimming alike
    /// (`component::why_not_make`).
    pub(crate) fn create_component_refusal(&self) -> Option<mastik_core::component::NotMain> {
        let doc = &self.session.doc;
        mastik_core::component::why_not_make(
            doc,
            &build::outermost(doc, self.session.selection.ids()),
        )
    }

    /// *Detach instance* (`Ctrl+Alt+B`): every instance the selection sits in becomes
    /// ordinary layers that keep their look (`component::detach`). No toast; the
    /// status line says what of its motion could not be carried onto the
    /// timeline around it (`keying::detach_tracks`).
    pub(crate) fn detach_instances(&mut self) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let mut roots: Vec<NodeId> = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| mastik_core::component::instance_root(doc, *id))
            .collect();
        roots.sort();
        roots.dedup();
        // Only the outermost are acted on.
        let roots = build::outermost(doc, &roots);
        if roots.is_empty() {
            self.session.info("Select an instance to detach");
            return;
        }
        let ops: Vec<Operation> = roots
            .iter()
            .filter_map(|r| mastik_core::component::detach(doc, res, *r))
            .flat_map(|tx| tx.0)
            .collect();
        let mut dropped: Vec<String> = Vec::new();
        for r in &roots {
            for d in mastik_core::keying::detach_tracks(doc, res, *r).1 {
                if !dropped.contains(&d) {
                    dropped.push(d);
                }
            }
        }
        self.name_step_as(crate::menu::Item::DetachInstance);
        if self.session.commit(Transaction(ops)) && !dropped.is_empty() {
            self.session.info(format!(
                "Detached; its motion plays without {}",
                dropped.join(", ")
            ));
        }
    }

    /// *Go to main component*: select what the selected layer was copied from (the main
    /// for an instance, the counterpart inside it for a child) and bring it into view.
    pub(crate) fn go_to_main(&mut self) {
        let Some(id) = self.session.selection.single() else {
            return;
        };
        let doc = &self.session.doc;
        let target = match doc.get(id).and_then(|n| n.link()) {
            Some(src) if mastik_core::component::instance_root(doc, id) == Some(id) => {
                mastik_core::component::main_of(doc, id).unwrap_or(src)
            }
            Some(src) => src,
            None => return,
        };
        self.select_main(target);
    }

    /// Select `main` (a main or a node inside one) and bring it into view — on its
    /// own page, which becomes current — unless it is a vendored kit main: that
    /// lives in the vault and is never selected. *Go to main in the kit* is the
    /// kit's own verb.
    pub(crate) fn select_main(&mut self, main: NodeId) {
        if self.session.doc.in_vault(main) {
            self.session
                .info("Its main is in a kit, not in this document");
            return;
        }
        if let Some(page) = self.session.doc.page_of(main) {
            self.go_to_page(page);
        }
        self.session.selection.set_one(main);
        self.reveal_selection();
    }

    /// What the one selected layer is to the components machinery, for the menu
    /// rows — [`crate::menu::Role::Plain`] for several layers or none.
    pub(crate) fn component_role(&self) -> crate::menu::Role {
        use crate::menu::Role;
        let doc = &self.session.doc;
        let Some(id) = self.session.selection.single() else {
            return Role::Plain;
        };
        let Some(node) = doc.get(id) else {
            return Role::Plain;
        };
        if node.set().is_some() {
            return Role::Set;
        }
        if node.component() {
            return Role::Main;
        }
        match mastik_core::component::instance_root(doc, id) {
            Some(root) if root == id => Role::Instance,
            Some(_) if node.link().is_some() => Role::Member,
            Some(_) => Role::Local,
            None => Role::Plain,
        }
    }

    /// *Duplicate as component*: a copy of the selected main that is a new, independent
    /// main rather than an instance, or of a layer holding mains with new mains in it.
    pub(crate) fn duplicate_as_component(&mut self) {
        let Some(id) = self.session.selection.single() else {
            return;
        };
        let doc = &self.session.doc;
        let (Some(template), Some(parent)) = (
            doc.capture_subtree(id),
            doc.get(id).and_then(|n| n.parent()),
        ) else {
            return;
        };
        let after = doc
            .get(parent)
            .and_then(|p| p.children().iter().position(|c| *c == id))
            .map(|i| i + 1);
        let step = self.clone_step(&[id]);
        let placements = [build::Placement {
            nodes: template,
            parent,
            index: after,
        }];
        let (tx, created) = build::insert_subtrees_as(
            &self.session.doc,
            &mut self.session.ids,
            &placements,
            step,
            mastik_core::component::MainCopy::NewMain,
        );
        self.name_step_as(crate::menu::Item::DuplicateAsComponent);
        let main = self.session.doc.get(id).is_some_and(|n| n.component());
        if self.session.commit(tx) && !created.is_empty() {
            self.session.info(if main {
                "Duplicated as a new component"
            } else {
                "Duplicated with new components"
            });
            self.session.selection.set(created);
        }
    }

    /// *Select all instances* of the selected main — or, on a set, of every
    /// variant in it — on the current page: a selection never spans pages, so
    /// the status line counts the ones elsewhere.
    pub(crate) fn select_all_instances(&mut self) {
        let Some(main) = self.session.selection.single() else {
            return;
        };
        let doc = &self.session.doc;
        let mains = if mastik_core::variant::is_set(doc, main) {
            mastik_core::variant::variants(doc, main)
        } else {
            vec![main]
        };
        let (mut here, elsewhere): (Vec<NodeId>, Vec<NodeId>) = mains
            .iter()
            .flat_map(|m| mastik_core::component::instances_of(doc, *m))
            .partition(|i| doc.page_of(*i) == Some(self.session.page));
        here.retain(|i| self.may_select_in_bulk(*i));
        let away = match elsewhere.len() {
            0 => String::new(),
            1 => " — 1 more on other pages".to_string(),
            n => format!(" — {n} more on other pages"),
        };
        if here.is_empty() {
            self.session.info(match away.is_empty() {
                true => "No instances of this component".to_string(),
                false => format!("No instances on this page{away}"),
            });
            return;
        }
        if !away.is_empty() {
            self.session.info(format!(
                "Selected {}{away}",
                crate::ui::count(here.len(), "instance")
            ));
        }
        self.session.selection.set(here);
    }

    /// The selected mains, when *Combine as variants* could take them: two or
    /// more, every one a main not already a variant, all under one parent
    /// (`build::frame`'s rule, which the verb wraps them with).
    pub(crate) fn combinable_mains(&self) -> Option<Vec<NodeId>> {
        let doc = &self.session.doc;
        let ids = self.session.selection.ids();
        let parent = doc.get(*ids.first()?)?.parent();
        let ok = ids.len() >= 2
            && ids.iter().all(|id| {
                doc.get(*id)
                    .is_some_and(|n| n.component() && n.parent() == parent)
                    && mastik_core::variant::set_of(doc, *id).is_none()
            });
        ok.then(|| ids.to_vec())
    }

    /// Why *Combine as variants* would refuse the mains [`Self::combinable_mains`]
    /// offers it (a frame main and a group main cannot be one set): the menu row's
    /// dimmed reason and the verb's message.
    pub(crate) fn combine_refusal(&self) -> Option<&'static str> {
        let mains = self.combinable_mains()?;
        (!mastik_core::variant::one_kind(&self.session.doc, &mains))
            .then_some(crate::menu::COMBINE_MIXED)
    }

    /// *Combine as variants*: the selected mains wrapped in a set, one property
    /// whose values are their names. The toast speaks because the tree changed
    /// shape.
    pub(crate) fn combine_as_variants(&mut self) {
        let mains = self.combinable_mains().or_else(|| {
            // A lone main from the Properties card's *Variant* offer.
            let one = self.session.selection.single()?;
            let doc = &self.session.doc;
            (doc.get(one)?.component() && mastik_core::variant::set_of(doc, one).is_none())
                .then(|| vec![one])
        });
        let Some(mains) = mains else {
            self.session.info("Select main components to combine");
            return;
        };
        if crate::private::on() {
            self.session.info(crate::private::DECLINE_COMBINE);
            return;
        }
        // Said before `variant::combine` refuses it as a bare `WrongKindForOp`.
        if !mastik_core::variant::one_kind(&self.session.doc, &mains) {
            self.session.fail(crate::menu::COMBINE_MIXED);
            return;
        }
        match mastik_core::variant::combine(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            &mains,
        ) {
            Ok((tx, set)) => {
                self.name_step_as(crate::menu::Item::CombineAsVariants);
                if self.session.commit(tx) {
                    self.session.selection.set_one(set);
                    let name = crate::private::layer(&self.session.doc, set).into_owned();
                    self.session.info(format!(
                        "Combined {} into set “{name}” · Ctrl+Z to undo",
                        crate::ui::count(mains.len(), "main")
                    ));
                }
            }
            Err(e) => self.session.fail(format!("Cannot combine: {e}")),
        }
    }

    /// *Add variant*, on a set or a variant: a copy of the selected variant (or the set's
    /// last) taking the first free combination, selected.
    pub(crate) fn add_variant(&mut self) {
        let Some(id) = self.session.selection.single() else {
            return;
        };
        let doc = &self.session.doc;
        let (set, from) = if mastik_core::variant::is_set(doc, id) {
            (id, None)
        } else if let Some(set) = mastik_core::variant::set_of(doc, id) {
            (set, Some(id))
        } else {
            self.session.info("Select a component set or a variant");
            return;
        };
        let Some((tx, new)) = mastik_core::variant::add_variant(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            set,
            from,
        ) else {
            self.session.info("This set has no variant to copy");
            return;
        };
        self.name_step_as(crate::menu::Item::AddVariant);
        if self.session.commit(tx) {
            self.session.selection.set_one(new);
        }
    }

    /// The component property the one selected linked layer drives whose field differs
    /// from the main's — what *Reset Label text* resets.
    pub(crate) fn overridden_property_of_selection(
        &self,
    ) -> Option<mastik_core::variant::Property> {
        self.overridden_property_and_root().map(|(p, _)| p)
    }

    /// [`Self::overridden_property_of_selection`] with the instance whose property it is,
    /// climbing outward: a swap property's counterpart is a nested copy, itself an
    /// instance root, so its property is its outer instance's.
    fn overridden_property_and_root(&self) -> Option<(mastik_core::variant::Property, NodeId)> {
        let doc = &self.session.doc;
        let id = self.session.selection.single()?;
        let mut root = mastik_core::component::instance_root(doc, id);
        while let Some(r) = root {
            let found = mastik_core::variant::instance_properties(doc, r)
                .into_iter()
                .find(|p| {
                    let v = &p.value;
                    mastik_core::variant::counterparts(doc, r, v).contains(&id)
                        && mastik_core::variant::property_state(doc, r, v).is_some_and(|(_, o)| o)
                        // A list fills it on its template: a reset would be undone at once.
                        && crate::panels::variants::filled_column(
                            doc,
                            &[r],
                            &mastik_core::list::Target::Prop(p.id),
                        )
                        .is_none()
                })
                .map(|p| p.value);
            if let Some(p) = found {
                return Some((p, r));
            }
            root = doc
                .get(r)
                .and_then(|n| n.parent())
                .and_then(|p| mastik_core::component::instance_root(doc, p));
        }
        None
    }

    /// *Reset Label text* (named for the property) from the context menu: that property
    /// back to the main's value on the instance the selected layer sits in.
    pub(crate) fn reset_selected_property(&mut self) {
        let Some((p, root)) = self.overridden_property_and_root() else {
            return;
        };
        let ops = mastik_core::variant::reset_property(&self.session.doc, &[root], &p);
        self.past_rewrite(|app| app.session.commit(Transaction(ops)));
    }

    /// `commit` run past the commit-door rewrite, as every reset and push is: it
    /// puts stated values back, which in Motion mode are never a key at the
    /// playhead.
    pub(crate) fn past_rewrite<R>(&mut self, commit: impl FnOnce(&mut Self) -> R) -> R {
        self.session.set_past_rewrite(true);
        let out = commit(self);
        self.session.set_past_rewrite(false);
        out
    }

    /// *Restore children* from the context menu. Scoped by the row's fold (`row_folded`):
    /// expanded, its own removed children and their order
    /// (`reset::restore_own_children`); collapsed, everything inside it
    /// (`reset::restore_structure`). One transaction; no toast.
    pub(crate) fn restore_selected_children(&mut self) {
        let Some(p) = self.session.selection.single() else {
            return;
        };
        let ops = if self.row_folded(p) {
            mastik_core::reset::restore_structure(&self.session.doc, &[p], &mut self.session.ids)
        } else {
            mastik_core::reset::restore_own_children(&self.session.doc, p, &mut self.session.ids)
        };
        if ops.is_empty() {
            self.session
                .info("Nothing here differs from the main component");
            return;
        }
        // As in `reset_tx`, so a restore is never read as the hand's placement or resize.
        let tx = self.placement_stated(Transaction(ops));
        let tx = self.items_stated(tx);
        if let Err(e) = self.past_rewrite(|app| app.session.try_commit(tx)) {
            self.session.fail(format!("Cannot restore: {e}"));
        }
    }

    /// A reset of everything selected that sits in an instance: each selected layer is
    /// the scope of its own reset. One transaction. No toast.
    pub(crate) fn reset_selection(&mut self, kind: mastik_core::reset::Kind) {
        if let Some(tx) = self.reset_tx(kind)
            && let Err(e) = self.past_rewrite(|app| app.session.try_commit(tx))
        {
            self.session.fail(format!("Cannot reset: {e}"));
        }
    }

    /// The transaction [`Self::reset_selection`] commits, or `None` (having said why)
    /// when there is nothing to reset. Split out so the inspector's Component card can
    /// commit it through [`Self::commit_edit`] and arm the chrome hide.
    pub(crate) fn reset_tx(&mut self, kind: mastik_core::reset::Kind) -> Option<Transaction> {
        let doc = &self.session.doc;
        let scopes: Vec<NodeId> = build::outermost(doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| mastik_core::component::instance_root(doc, *id).is_some())
            .collect();
        if scopes.is_empty() {
            self.session.info("Select an instance to reset");
            return None;
        }
        // A reset is neither a resize nor the hand placing a pinned or laid-out layer;
        // `reset::stated` says so beside it, so the commit door does not re-pin or drop it.
        let ops = mastik_core::reset::stated(doc, kind, &scopes, &mut self.session.ids);
        if ops.is_empty() {
            // The card's *Reset all* tooltip's words.
            self.session
                .info("Nothing here differs from the main component");
            return None;
        }
        Some(Transaction(ops))
    }

    /// Select a freshly made group, and leave it shut in the layers tree.
    pub(crate) fn finish_grouping(&mut self, group: NodeId) {
        self.layers.collapsed.insert(group);
        self.session.selection.set_one(group);
        self.session.info("Grouped");
    }

    /// Dissolve every group, boolean or bare frame in the selection
    /// (`Ctrl+Shift+G`, `build::ungroups`).
    ///
    /// A boolean's operands are kept intact, so releasing one is the same splice. One
    /// press is one transaction ([`build::ungroup_all`]). Also the identity row's door.
    pub(crate) fn ungroup_selection(&mut self) {
        let groups: Vec<NodeId> = self
            .session
            .selection
            .ids()
            .iter()
            .copied()
            .filter(|id| build::ungroups(&self.session.doc, *id))
            .collect();
        if groups.is_empty() {
            self.session
                .info("Select a group, a boolean or a frame with nothing of its own to ungroup");
            return;
        }
        // Read before the commit removes the containers; dissolved children are filtered below.
        let children: Vec<NodeId> = groups
            .iter()
            .filter_map(|g| self.session.doc.get(*g))
            .flat_map(|n| n.children().to_vec())
            .collect();
        let tx = match build::ungroup_all(&self.session.doc, &self.session.resolved, &groups) {
            Ok(tx) => tx,
            Err(e) => {
                self.session.fail(format!("Cannot ungroup: {e}"));
                return;
            }
        };
        let lost = mastik_core::keying::stranded_dropped(&self.session.doc, &tx);
        self.name_step_as(crate::menu::Item::Ungroup);
        if !self.session.commit(tx) {
            return;
        }
        let freed: Vec<NodeId> = children
            .into_iter()
            .filter(|id| self.session.doc.contains(*id))
            .collect();
        if !freed.is_empty() {
            self.session.selection.set(freed);
            self.session.info(match lost.is_empty() {
                true => "Ungrouped".to_string(),
                false => format!(
                    "Ungrouped — its instances detached{}",
                    playing_without(&lost)
                ),
            });
        }
    }
}

/// `Ctrl`+`←`/`→` widen and narrow the selection; the keymap test only proves the
/// chord resolves to `Action::SizeStep`, so the shape behaviour is pinned here.
#[cfg(test)]
mod size_step_tests {
    use super::MastikApp;
    use mastik_core::kurbo::{Affine, Rect, Size, Vec2};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// A headless app holding one 80×60 rect at (10, 20), selected.
    fn app_with_a_rect(ctx: &egui::Context, transform: Option<Affine>) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x51E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(80.0, 60.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: transform.or(Some(Affine::translate((10.0, 20.0)))),
            name: None,
        }]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, rect)
    }

    /// Two 20×20 rects, at (0, 0) and (80, 40), both selected: a 100×60 union box.
    fn app_with_two_rects(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x52E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let square = |id, at: (f64, f64)| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        doc.apply(&Transaction(vec![
            square(a, (0.0, 0.0)),
            square(b, (80.0, 40.0)),
        ]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a, b]);
        (app, a, b)
    }

    /// A width step, as `Ctrl`+`→`/`←` resolves one.
    fn wide(d: f64) -> Vec2 {
        Vec2::new(d, 0.0)
    }

    /// A height step, as `Ctrl`+`↓`/`↑` resolves one.
    fn tall(d: f64) -> Vec2 {
        Vec2::new(0.0, d)
    }

    fn world(app: &MastikApp, id: NodeId) -> Rect {
        app.session
            .resolved
            .world_bounds(id)
            .expect("the rect has bounds")
    }

    /// Bigger and smaller on both axes, top-left held still. flip: `local.width()` in
    /// place of `want(local.width(), delta.x)` → fails at the first width assertion
    #[test]
    fn ctrl_arrows_size_the_box_from_its_top_left_corner() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = app_with_a_rect(&ctx, None);
        let before = world(&app, rect);
        assert_eq!(
            (before.width(), before.min_x()),
            (80.0, 10.0),
            "the fixture"
        );

        app.size_step(wide(1.0));
        let wider = world(&app, rect);
        assert_eq!(wider.width(), 81.0, "Ctrl+Right adds a point of width");
        assert_eq!(wider.min_x(), before.min_x(), "and holds the left edge");
        assert_eq!(wider.min_y(), before.min_y(), "and does not touch y");
        assert_eq!(wider.height(), before.height(), "or the height");

        app.size_step(wide(-10.0));
        let narrower = world(&app, rect);
        assert_eq!(narrower.width(), 71.0, "Ctrl+Shift+Left takes ten off");
        assert_eq!(narrower.min_x(), before.min_x(), "from the same edge");

        let mid = world(&app, rect);
        app.size_step(tall(6.0));
        let taller = world(&app, rect);
        assert_eq!(taller.height(), mid.height() + 6.0, "Ctrl+Down is taller");
        assert_eq!(taller.min_y(), before.min_y(), "and holds the top edge");
        assert_eq!(taller.width(), mid.width(), "leaving the width alone");

        app.size_step(tall(-2.0));
        let shorter = world(&app, rect);
        assert_eq!(
            shorter.height(),
            taller.height() - 2.0,
            "Ctrl+Up is shorter"
        );
        assert_eq!(shorter.min_y(), before.min_y(), "from the same edge");
    }

    /// A width cannot be pressed away: the floor is 1, as in the W field. flip: drop
    /// the `.max(1.0)` → fails at the `min_x` assertion (the width lands on 1 by
    /// coincidence after reflecting across the edge)
    #[test]
    fn narrowing_stops_at_a_point_rather_than_passing_through_zero() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = app_with_a_rect(&ctx, None);
        for _ in 0..10 {
            app.size_step(wide(-10.0));
        }
        let floored = world(&app, rect);
        assert_eq!(floored.width(), 1.0, "ten coarse presses stop at a point");
        assert_eq!(floored.min_x(), 10.0, "still anchored where it started");
        app.size_step(wide(10.0));
        assert_eq!(world(&app, rect).width(), 11.0, "and it comes back");

        for _ in 0..10 {
            app.size_step(tall(-10.0));
        }
        let flat = world(&app, rect);
        assert_eq!(flat.height(), 1.0, "the same floor on the other axis");
        assert_eq!(flat.min_y(), 20.0, "anchored at the top edge it started on");
    }

    /// A rotated shape grows along its own axes: `edit::resize_box_to` works on the
    /// local box, so a world-union resize would diverge on the world box.
    #[test]
    fn a_rotated_layer_grows_along_its_own_axes() {
        let ctx = crate::theme::test_context();
        let quarter = Affine::translate((10.0, 20.0)) * Affine::rotate(std::f64::consts::FRAC_PI_2);
        let (mut app, rect) = app_with_a_rect(&ctx, Some(quarter));
        let before = world(&app, rect);
        assert!(
            (before.width() - 60.0).abs() < 1e-6 && (before.height() - 80.0).abs() < 1e-6,
            "the fixture: turned a quarter, the 80×60 rect reads 60×80 on screen, \
             not {before:?}"
        );

        app.size_step(wide(4.0));
        let after = world(&app, rect);
        assert!(
            (after.height() - 84.0).abs() < 1e-6,
            "four points of the layer's own width land on the world height: {after:?}"
        );
        assert!(
            (after.width() - before.width()).abs() < 1e-6,
            "and the world width is untouched: {after:?}"
        );

        app.size_step(tall(5.0));
        let both = world(&app, rect);
        assert!(
            (both.width() - (after.width() + 5.0)).abs() < 1e-6,
            "and five points of its own height land on the world width: {both:?}"
        );
        assert!(
            (both.height() - after.height()).abs() < 1e-6,
            "leaving the world height where the last press put it: {both:?}"
        );
    }

    /// A vertical `Line` has a zero-wide local box, which the floor cannot help: it
    /// must stay finite and be left exactly alone.
    #[test]
    fn an_axis_with_no_extent_survives_being_asked_to_grow() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x11E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let line = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: line,
            parent: root,
            index: 0,
            kind: NodeKind::Line {
                end: mastik_core::kurbo::Point::new(0.0, 40.0),
            },
            transform: Some(Affine::translate((10.0, 20.0))),
            name: None,
        }]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(line);

        let before = world(&app, line);
        assert_eq!(
            before.width(),
            0.0,
            "the fixture: a vertical line is 0 wide"
        );
        app.size_step(wide(1.0));
        let after = world(&app, line);
        assert_eq!(
            after, before,
            "the line is left exactly alone — not scaled to infinity, and \
             not floored up to a point of width it never had"
        );
    }

    /// A locked layer scales both axes whichever arrow drives, keeping the 0.75
    /// aspect and the top-left corner. flip: drop the `locked` test → fails at the `w_driven.height()` assertion
    #[test]
    fn a_locked_layer_keeps_its_proportions_under_either_arrow() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = app_with_a_rect(&ctx, None);
        app.session
            .commit(Transaction(vec![Operation::SetProportionsLocked {
                id: rect,
                locked: true,
            }]));
        let before = world(&app, rect);
        assert_eq!(
            (before.width(), before.height()),
            (80.0, 60.0),
            "the fixture"
        );

        app.size_step(wide(4.0));
        let w_driven = world(&app, rect);
        assert_eq!(
            w_driven.width(),
            84.0,
            "the arrow's own axis takes the step"
        );
        assert_eq!(w_driven.height(), 63.0, "and the other follows the aspect");
        assert_eq!(w_driven.min_x(), 10.0, "still held at the top-left");
        assert_eq!(w_driven.min_y(), 20.0);

        app.size_step(tall(3.0));
        let h_driven = world(&app, rect);
        assert_eq!(
            h_driven.height(),
            66.0,
            "the other arrow drives the other way"
        );
        assert_eq!(h_driven.width(), 88.0, "carrying the width with it");
        assert_eq!(h_driven.min_x(), 10.0, "from the same corner");
        assert_eq!(h_driven.min_y(), 20.0);

        assert!(
            (h_driven.height() / h_driven.width() - 0.75).abs() < 1e-9,
            "the aspect survived the pair of presses: {h_driven:?}"
        );
    }

    /// Unlocked, one arrow moves one axis — the control for the test above.
    #[test]
    fn an_unlocked_layer_moves_only_the_axis_the_arrow_names() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = app_with_a_rect(&ctx, None);
        assert!(
            !app.session
                .doc
                .get(rect)
                .expect("the rect")
                .proportions_locked(),
            "the fixture: a new layer is unlocked"
        );
        app.size_step(wide(4.0));
        let after = world(&app, rect);
        assert_eq!(after.width(), 84.0);
        assert_eq!(
            after.height(),
            60.0,
            "the height must not follow when nothing is locking it"
        );
    }

    /// Lock the proportions of every id given, as one transaction.
    fn lock(app: &mut MastikApp, ids: &[NodeId]) {
        app.session.commit(Transaction(
            ids.iter()
                .map(|id| Operation::SetProportionsLocked {
                    id: *id,
                    locked: true,
                })
                .collect(),
        ));
    }

    /// A set is locked when every member is, and then the keyboard pairs the union
    /// (100 × 60, aspect 0.6); a mixed set does not. flip: `any` for `all` in
    /// `edit::proportions_locked` → fails at the mixed-set height assertion
    #[test]
    fn a_set_pairs_only_when_every_member_is_locked() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        let span = |app: &MastikApp| world(app, a).union(world(app, b));
        assert_eq!((span(&app).width(), span(&app).height()), (100.0, 60.0));

        lock(&mut app, &[a, b]);
        app.size_step(wide(50.0));
        let both = span(&app);
        assert_eq!(both.width(), 150.0, "the arrow's own axis takes the step");
        assert_eq!(both.height(), 90.0, "and the union's height follows at 0.6");
        assert_eq!((both.min_x(), both.min_y()), (0.0, 0.0), "same corner held");

        let (mut app, a, b) = app_with_two_rects(&ctx);
        lock(&mut app, &[a]);
        app.size_step(wide(50.0));
        let mixed = span(&app);
        assert_eq!(mixed.width(), 150.0, "the driven axis still steps");
        assert_eq!(
            mixed.height(),
            60.0,
            "but a set with one unlocked member is not a locked set — the height stays"
        );
        let _ = b;
    }

    /// Several selected resize as one box (`resize_selection`) anchored at the union's
    /// top-left, keeping their arrangement. flip: resize from `Handle::TopLeft` →
    /// fails at the `near.min_x()` assertion
    #[test]
    fn several_selected_resize_as_one_box_from_the_unions_corner() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = app_with_two_rects(&ctx);
        let union = world(&app, a).union(world(&app, b));
        assert_eq!(
            (union.min_x(), union.min_y(), union.width(), union.height()),
            (0.0, 0.0, 100.0, 60.0),
            "the fixture"
        );

        app.size_step(wide(50.0));
        let (near, far) = (world(&app, a), world(&app, b));
        assert_eq!(
            near.min_x(),
            0.0,
            "the layer on the union's corner stays put"
        );
        assert_eq!(
            near.width(),
            30.0,
            "and is scaled by the box, not translated"
        );
        assert_eq!(
            far.max_x(),
            150.0,
            "the far layer's outer edge is where the box's new one is"
        );
        assert_eq!(near.height(), 20.0, "the untouched axis is untouched");
        assert_eq!(far.min_y(), 40.0, "on both layers");
    }

    /// Nothing selected: no change, no panic, no undo entry.
    #[test]
    fn an_empty_selection_is_inert() {
        let ctx = crate::theme::test_context();
        let (mut app, rect) = app_with_a_rect(&ctx, None);
        app.session.selection.clear();
        let depth = app.session.history.undo_depth();
        let before = world(&app, rect);
        app.size_step(wide(5.0));
        assert_eq!(
            world(&app, rect),
            before,
            "an empty selection leaves the shapes alone"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth,
            "and puts nothing on the undo stack"
        );
    }
}

/// `Ctrl+Shift+G` over more than one container.
#[cfg(test)]
pub(super) mod ungroup_tests {
    use super::MastikApp;
    use mastik_core::build;
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// Four 20×20 rects in a row on the root, grouped into two pairs, with both
    /// groups selected.
    pub(crate) fn app_with_two_groups(
        ctx: &egui::Context,
    ) -> (MastikApp, NodeId, NodeId, Vec<NodeId>) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x6E0);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let made: Vec<NodeId> = (0..4)
            .map(|i| {
                let id = ids.mint();
                doc.apply(&Transaction(vec![Operation::CreateNode {
                    id,
                    parent: root,
                    index: i,
                    kind: NodeKind::Rect {
                        size: Size::new(20.0, 20.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: Some(Affine::translate((40.0 * i as f64, 0.0))),
                    name: None,
                }]))
                .expect("a rect");
                id
            })
            .collect();
        app.session.adopt_document(doc, None);
        let (tx, g1) = build::group(
            &app.session.doc,
            &app.session.resolved,
            &mut app.session.ids,
            &made[0..2],
        )
        .expect("a group");
        app.session.commit(tx);
        let (tx, g2) = build::group(
            &app.session.doc,
            &app.session.resolved,
            &mut app.session.ids,
            &made[2..4],
        )
        .expect("a group");
        app.session.commit(tx);
        app.session.selection.set(vec![g1, g2]);
        (app, g1, g2, made)
    }

    /// Groups reachable from the root, counted by walking: an undone `DeleteNode`
    /// need not hand back the same `NodeId`.
    fn groups_left(app: &MastikApp) -> usize {
        fn walk(doc: &Document, id: NodeId, n: &mut usize) {
            let Some(node) = doc.get(id) else { return };
            if matches!(node.kind(), NodeKind::Group) {
                *n += 1;
            }
            for c in node.children() {
                walk(doc, *c, n);
            }
        }
        let mut n = 0;
        walk(&app.session.doc, app.session.doc.first_page(), &mut n);
        n
    }

    /// One press of `Ctrl+Shift+G` is one undo step however many containers it
    /// dissolves (`build::ungroup_all` accumulates). flip: commit inside a per-container loop → fails at the first assertion
    #[test]
    fn one_ungroup_of_two_groups_is_one_undo_step() {
        let ctx = crate::theme::test_context();
        let (mut app, _g1, _g2, made) = app_with_two_groups(&ctx);
        let depth0 = app.session.history.undo_depth();
        assert_eq!(groups_left(&app), 2, "the fixture has two groups");

        app.ungroup_selection();

        assert_eq!(
            app.session.history.undo_depth() - depth0,
            1,
            "one press is one step"
        );
        assert_eq!(groups_left(&app), 0, "and both dissolved");
        assert_eq!(
            app.session
                .doc
                .get(app.session.doc.first_page())
                .unwrap()
                .children(),
            &made[..],
            "the four children landed back in their own order"
        );
        assert_eq!(
            app.session.selection.ids(),
            &made[..],
            "and the freed children are what is selected"
        );

        app.session.undo();
        assert_eq!(
            groups_left(&app),
            2,
            "one Ctrl+Z brings back both, not one of them"
        );
    }

    /// Ungrouping selects the freed layer and says "Ungrouped". One group of one rect,
    /// so an empty selection afterwards would read as an ordinary deselect. flip: drop `session.info("Ungrouped")` → fails at the status assertion
    #[test]
    fn ungrouping_selects_the_freed_layer_and_says_so() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x6E1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        let (tx, group) = build::group(
            &app.session.doc,
            &app.session.resolved,
            &mut app.session.ids,
            &[rect],
        )
        .expect("a group");
        app.session.commit(tx);
        app.session.selection.set_one(group);
        assert_eq!(groups_left(&app), 1);
        assert_eq!(app.session.selection.ids(), &[group]);

        app.ungroup_selection();

        assert_eq!(groups_left(&app), 0, "the container is gone");
        assert_eq!(
            app.session.selection.ids(),
            &[rect],
            "and the freed layer is selected, not nothing"
        );
        assert_eq!(
            app.session.status().text,
            "Ungrouped",
            "the status says Ungrouped"
        );
    }

    /// A nested frame with nothing of its own (as *Frame* makes it) is offered
    /// *Ungroup* on its menu, and `Ctrl+Shift+G` releases it, its layer selected.
    /// flip: the menu's `ungroups_frame` left false → fails at "offered";
    /// `ungroup_selection` filtering groups and booleans alone → fails at
    /// "the frame is gone".
    #[test]
    fn a_bare_frame_ungroups_from_its_menu_and_the_chord() {
        use crate::menu::{Door, Target};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x6E2);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (page_frame, rect) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: page_frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 200.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: rect,
                parent: page_frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(20.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .expect("a frame holding a rect");
        app.session.adopt_document(doc, None);
        let (tx, frame) = build::frame(
            &app.session.doc,
            &app.session.resolved,
            &mut app.session.ids,
            &[rect],
        )
        .expect("a frame");
        app.session.commit(tx);
        app.session.selection.set_one(frame);
        app.open_context_menu(
            &ctx,
            Target::Layer {
                id: frame,
                door: Door::Panel,
            },
            None,
        );
        let offered = app
            .open_menu_rows()
            .iter()
            .flatten()
            .any(|r| r.item == crate::menu::Item::Ungroup && r.enabled);
        app.context_menu = None;
        assert!(offered, "offered");

        app.ungroup_selection();
        assert!(!app.session.doc.contains(frame), "the frame is gone");
        assert_eq!(app.session.selection.ids(), &[rect], "its layer selected");
    }

    // No half-applied-failure test: `ungroup_selection` filters out every
    // `build::ungroup` error, and `ungroup_all` builds nothing on `Err`.
}

#[cfg(test)]
mod select_all_tests {
    //! What `Ctrl+A` selects, one test per decision: the candidate set (inside
    //! artboards plus loose non-artboard layers), the empty-set fallback to the
    //! frames, and a locked layer left alone while a hidden one is taken.

    use super::MastikApp;
    use mastik_core::kurbo::{Affine, Size};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// A rect of `size` under `parent`, at `index`.
    fn rect(doc: &mut Document, ids: &mut IdSource, parent: NodeId, index: usize) -> NodeId {
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0 * index as f64, 0.0))),
            name: None,
        }]))
        .expect("a rect");
        id
    }

    /// An artboard on the root at `index`.
    fn artboard(doc: &mut Document, ids: &mut IdSource, root: NodeId, index: usize) -> NodeId {
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(200.0, 200.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((300.0 * index as f64, 0.0))),
            name: None,
        }]))
        .expect("an artboard");
        id
    }

    fn app(ctx: &egui::Context) -> (MastikApp, IdSource, Document, NodeId) {
        let app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5A11);
        let root = ids.mint();
        let doc = Document::new(root);
        (app, ids, doc, root)
    }

    fn sorted(mut v: Vec<NodeId>) -> Vec<NodeId> {
        v.sort();
        v
    }

    /// Everything inside artboards plus loose non-artboard layers, and not the
    /// artboards, which would make a following nudge move the whole canvas.
    ///
    /// flip: dropping the `!matches!(… Artboard …)` filter from `marquee_range` → fails at the set equality (the `!contains` assertion never runs)
    #[test]
    fn ctrl_a_takes_the_contents_of_frames_and_the_loose_layers_but_not_the_frames() {
        let ctx = crate::theme::test_context();
        let (mut app, mut ids, mut doc, root) = app(&ctx);

        let board_a = artboard(&mut doc, &mut ids, root, 0);
        let board_b = artboard(&mut doc, &mut ids, root, 1);
        let inside_a = rect(&mut doc, &mut ids, board_a, 0);
        let inside_b = rect(&mut doc, &mut ids, board_b, 0);
        let loose = rect(&mut doc, &mut ids, root, 2);
        app.session.adopt_document(doc, None);

        app.select_all();
        let got = sorted(app.session.selection.ids().to_vec());

        assert_eq!(
            got,
            sorted(vec![inside_a, inside_b, loose]),
            "the contents of both frames and the loose layer, and nothing else"
        );
        assert!(
            !got.contains(&board_a) && !got.contains(&board_b),
            "and never the frames themselves — a nudge afterwards would move the \
             whole canvas, which is the reason `select_all`'s own comment gives"
        );
    }

    /// A document whose frames are empty selects the frames (the fallback arm).
    ///
    /// flip: replacing `self.root_artboards()` with `Vec::new()` → fails here; the test above never reaches the fallback
    #[test]
    fn ctrl_a_on_a_document_of_empty_frames_takes_the_frames() {
        let ctx = crate::theme::test_context();
        let (mut app, mut ids, mut doc, root) = app(&ctx);

        let board_a = artboard(&mut doc, &mut ids, root, 0);
        let board_b = artboard(&mut doc, &mut ids, root, 1);
        app.session.adopt_document(doc, None);

        app.select_all();
        assert_eq!(
            sorted(app.session.selection.ids().to_vec()),
            sorted(vec![board_a, board_b]),
            "with nothing inside them the frames are what there is to select"
        );
    }

    /// A locked layer is left alone and a hidden one is taken: a hidden-but-unlocked
    /// layer is fully editable (`context-menus.md` §5.9), so `visible()` must not filter.
    #[test]
    fn ctrl_a_skips_locked_layers_and_still_takes_hidden_ones() {
        let ctx = crate::theme::test_context();
        let (mut app, mut ids, mut doc, root) = app(&ctx);

        let board = artboard(&mut doc, &mut ids, root, 0);
        let plain = rect(&mut doc, &mut ids, board, 0);
        let locked = rect(&mut doc, &mut ids, board, 1);
        let hidden = rect(&mut doc, &mut ids, board, 2);
        doc.apply(&Transaction(vec![
            Operation::SetLocked {
                id: locked,
                locked: true,
            },
            Operation::SetVisible {
                id: hidden,
                visible: false,
            },
        ]))
        .expect("lock one and hide one");
        app.session.adopt_document(doc, None);

        // The fixture must reach the state, or this asserts nothing at all.
        assert!(
            mastik_core::query::is_effectively_locked(&app.session.doc, locked),
            "the fixture's locked layer really is locked"
        );
        assert!(
            !app.session.doc.get(hidden).expect("still there").visible(),
            "and its hidden layer really is hidden"
        );

        app.select_all();
        let got = sorted(app.session.selection.ids().to_vec());
        assert_eq!(
            got,
            sorted(vec![plain, hidden]),
            "Ctrl+A takes the plain layer and the hidden one and leaves the locked \
             one alone (§15 D746)"
        );
        assert!(
            !got.contains(&locked),
            "the locked layer is not in the selection at all — this is the half \
             that arms Delete, and it is why the set equality above is not enough \
             on its own to say what changed"
        );
    }

    /// `Ctrl+A` then `Delete` leaves a locked layer where it was, on a document whose
    /// whole range is locked.
    ///
    /// flip: `select_all` asking `marquee_candidates()` for its emptiness test instead of `marquee_range()` → fails only here
    #[test]
    fn ctrl_a_then_delete_leaves_a_locked_layer_where_it_was() {
        let ctx = crate::theme::test_context();
        let (mut app, mut ids, mut doc, root) = app(&ctx);

        let board = artboard(&mut doc, &mut ids, root, 0);
        let locked = rect(&mut doc, &mut ids, board, 0);
        doc.apply(&Transaction(vec![Operation::SetLocked {
            id: locked,
            locked: true,
        }]))
        .expect("lock it");
        app.session.adopt_document(doc, None);

        // The fixture must reach the state, or this asserts nothing at all.
        assert!(
            mastik_core::query::is_effectively_locked(&app.session.doc, locked),
            "the fixture's layer really is locked"
        );

        app.select_all();
        app.delete_selection();

        assert!(
            app.session.doc.get(locked).is_some(),
            "the locked layer is still in the document — no keyboard verb re-checks \
             the lock, so a door that selects it has already armed Delete"
        );
    }
}

#[cfg(test)]
mod select_same_tests {
    use super::MastikApp;
    use crate::input::{Action, Same};
    use mastik_core::kurbo::Size;
    use mastik_core::peniko::Color;
    use mastik_core::{Fill, IdSource, NodeId, NodeKind, Operation, Transaction};

    struct F {
        app: MastikApp,
        ctx: eframe::egui::Context,
        frame: NodeId,
        /// Red, red, blue inside the frame; red loose at the root; red and locked.
        r: [NodeId; 5],
    }

    fn fixture() -> F {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x5A3E);
        let root = app.session.doc.first_page();
        let frame = ids.mint();
        let r = [(); 5].map(|_| ids.mint());
        let mut ops = vec![Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 400.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }];
        let red = Color::from_rgba8(255, 0, 0, 255);
        let blue = Color::from_rgba8(0, 0, 255, 255);
        for (i, id) in r.iter().enumerate() {
            let parent = if i == 3 { root } else { frame };
            ops.push(Operation::CreateNode {
                id: *id,
                parent,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
            let colour = if i == 2 { blue } else { red };
            ops.push(Operation::SetFills {
                id: *id,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::Brush::Solid(colour).into(),
                    visible: true,
                }]),
            });
        }
        ops.push(Operation::SetLocked {
            id: r[4],
            locked: true,
        });
        assert!(app.session.commit(Transaction(ops)));
        F { app, ctx, frame, r }
    }

    fn selected(app: &MastikApp) -> Vec<NodeId> {
        let mut ids = app.session.selection.ids().to_vec();
        ids.sort();
        ids
    }

    /// *Select same fill* finds every layer with the key's fill list, inside frames and
    /// out, and leaves a locked match out.
    /// flip: `select_same` dropping its `may_select_in_bulk` filter → fails at the
    /// selection holding the locked rect.
    #[test]
    fn select_same_fill_reaches_across_the_document_and_skips_the_locked() {
        let F {
            mut app, ctx, r, ..
        } = fixture();
        app.session.selection.set_one(r[0]);
        app.dispatch(&ctx, Action::SelectSame(Same::Fill));
        let mut want = vec![r[0], r[1], r[3]];
        want.sort();
        assert_eq!(selected(&app), want);
    }

    /// *Select same font* past a chart's labels, which are never picked, does not
    /// call them locked.
    /// flip: `bulk_pick` counting the never-picked with the locked → fails at "no
    /// lock".
    #[test]
    fn select_same_calls_only_a_lock_locked() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.insert_chart_at(
            mastik_core::kurbo::Point::new(400.0, 0.0),
            mastik_core::chart::Chart::sample(mastik_core::chart::ChartKind::Column),
        );
        let text = app.session.ids.mint();
        let page = app.session.page;
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: text,
            parent: page,
            index: 0,
            kind: crate::control_audit::text_kind("Hi"),
            transform: None,
            name: None,
        }])));
        app.session.selection.set_one(text);
        app.dispatch(&ctx, Action::SelectSame(Same::Font));
        let said = app.session.status().text.clone();
        assert!(said.starts_with("Selected"), "fixture: {said}");
        assert!(!said.contains("locked"), "no lock: {said}");
    }

    /// The palette dims *Select same stroke* on a layer with no stroke, with the reason.
    #[test]
    fn select_same_names_what_the_source_lacks() {
        let F { mut app, r, .. } = fixture();
        app.session.selection.set_one(r[0]);
        assert_eq!(
            app.select_same_source(Same::Stroke),
            Err("This layer has no stroke")
        );
        assert_eq!(app.select_same_source(Same::Fill), Ok(r[0]));
    }

    /// *Select matching layers* takes the same rect in each copy of a group, leaves
    /// a locked copy's out, and dims on a top-level layer with the reason.
    /// flip: `select_matching` dropping its `may_select_in_bulk` filter → fails at
    /// the selection holding the locked copy's rect.
    #[test]
    fn select_matching_takes_each_copys_layer_and_skips_the_locked() {
        let F {
            mut app,
            ctx,
            frame,
            ..
        } = fixture();
        let mut ids = IdSource::new(0x3A7D);
        let mut ops = Vec::new();
        let mut dots = Vec::new();
        for i in 0..3 {
            let (card, dot) = (ids.mint(), ids.mint());
            for (id, parent, kind) in [
                (card, frame, NodeKind::Group),
                (
                    dot,
                    card,
                    NodeKind::Rect {
                        size: Size::new(4.0, 4.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                ),
            ] {
                ops.push(Operation::CreateNode {
                    id,
                    parent,
                    index: 0,
                    kind,
                    transform: None,
                    name: Some(if id == card { "Card" } else { "Dot" }.into()),
                });
            }
            if i == 2 {
                ops.push(Operation::SetLocked {
                    id: card,
                    locked: true,
                });
            }
            dots.push(dot);
        }
        assert!(app.session.commit(Transaction(ops)));

        app.session.selection.set_one(frame);
        assert_eq!(
            app.select_matching_sources(),
            Err("Select a layer inside a frame or group")
        );
        app.session.selection.set_one(dots[1]);
        app.dispatch(&ctx, Action::SelectMatching);
        let mut want = dots[..2].to_vec();
        want.sort();
        assert_eq!(selected(&app), want);
    }

    /// *Select inverse* takes the selection's unselected siblings, not the whole
    /// document, and skips a locked one.
    /// flip: `select_inverse` dropping its `may_select_in_bulk` filter → fails at the
    /// selection holding the locked rect.
    #[test]
    fn select_inverse_takes_the_siblings_left_out() {
        let F {
            mut app,
            ctx,
            frame,
            r,
        } = fixture();
        app.session.selection.set_one(r[0]);
        app.dispatch(&ctx, Action::SelectInverse);
        let mut want = vec![r[1], r[2]];
        want.sort();
        assert_eq!(selected(&app), want);
        assert!(!selected(&app).contains(&frame));
    }
}

#[cfg(test)]
mod clone_chain_tests {
    use super::MastikApp;
    use mastik_core::kurbo::{Affine, Point, Size};
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    /// `Ctrl+D` over two layers, the copies moved, then `Ctrl+D` again: the third pair
    /// repeats the move, as a lone layer's run does.
    /// flip: `clone_step` answering zero for more than one id → fails at the third pair.
    #[test]
    fn a_run_of_duplicates_repeats_its_step_for_several_layers() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xD0D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [a, b] = [(); 2].map(|_| ids.mint());
        for (i, id) in [a, b].into_iter().enumerate() {
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent: root,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((40.0 * i as f64, 0.0))),
                name: None,
            }]))
            .expect("a rect");
        }
        app.session.adopt_document(doc, None);
        let origins = |app: &MastikApp| {
            let mut at: Vec<Point> = app
                .session
                .selection
                .ids()
                .iter()
                .map(|&id| app.origin_of(id).expect("placed"))
                .collect();
            at.sort_by(|p, q| p.x.total_cmp(&q.x));
            at
        };
        app.session.selection.set(vec![a, b]);
        app.duplicate_selection();
        assert_eq!(
            origins(&app),
            vec![Point::new(0.0, 0.0), Point::new(40.0, 0.0)],
            "the first copies land in place"
        );
        let moved: Vec<Operation> = app
            .session
            .selection
            .ids()
            .iter()
            .map(|&id| Operation::SetTransform {
                id,
                transform: Affine::translate((5.0, 15.0))
                    * app.session.doc.get(id).unwrap().transform(),
            })
            .collect();
        assert!(app.session.commit(Transaction(moved)));
        app.duplicate_selection();
        assert_eq!(
            origins(&app),
            vec![Point::new(10.0, 30.0), Point::new(50.0, 30.0)],
            "the third pair repeats the move"
        );
    }
}
