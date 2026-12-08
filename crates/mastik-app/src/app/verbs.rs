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
            return self
                .session
                .info(format!("Deleted {what} — {fills}{baked} · Ctrl+Z to undo"));
        }
        if baked > 0 {
            let what = match &d.name {
                Some(name) => name.clone(),
                None => crate::ui::count(d.count, "layer"),
            };
            return self.session.info(format!(
                "Deleted {what} · baked the {} it brushed",
                crate::ui::count(baked, "layer")
            ));
        }
        let lost = playing_without(&d.lost);
        self.session.info(match (d.guides, d.detached, d.name) {
            (_, n @ 1.., Some(name)) => format!(
                "Deleted “{name}” — {} detached{lost} · Ctrl+Z to undo",
                crate::ui::count(n, "instance")
            ),
            (_, n @ 1.., None) => format!(
                "Deleted {} — {} detached{lost} · Ctrl+Z to undo",
                crate::ui::count(d.count, "layer"),
                crate::ui::count(n, "instance")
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
        if has_same(doc, id, same) {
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
        let matches = |id: NodeId| shares(doc, source, id, same);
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
        let counted = found.len();
        found.retain(|id| self.may_select_in_bulk(*id));
        let locked = counted - found.len();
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
    /// blocks on the current page (`mastik_core::matching_layers`), the sources
    /// included. Locked layers are left out and counted, as `select_same` does.
    pub(crate) fn select_matching(&mut self) {
        let Ok(sources) = self.select_matching_sources() else {
            return;
        };
        let mut found =
            mastik_core::matching_layers(&self.session.doc, self.session.page, &sources);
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
    /// [`Self::marquee_candidates`], [`Self::select_all`] and `inspector::select_by_color`.
    ///
    /// The effective lock, so a layer inside a locked group is refused too. Visibility is
    /// deliberately not part of it: a hidden layer is editable.
    pub(crate) fn may_select_in_bulk(&self, id: NodeId) -> bool {
        // A slice is picked on its own (`crate::slice`), never swept up with the
        // art; a chart's part never, as a chart selects whole.
        !mastik_core::is_effectively_locked(&self.session.doc, id)
            && mastik_core::chart::owner(&self.session.doc, id).is_none()
            && !self
                .session
                .doc
                .get(id)
                .is_some_and(|n| matches!(n.kind(), NodeKind::Slice { .. }))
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
    /// layer through [`crate::tools::resize_box_to`], several through
    /// [`crate::tools::resize_selection`] over the world union.
    ///
    /// A 1pt floor per axis stops the ask going negative (which would reflect the layer
    /// across its anchored edge). A proportion-locked selection
    /// ([`crate::tools::proportions_locked`]) scales both axes, the arrow naming the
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
            crate::tools::proportions_locked(&self.session.doc, self.session.selection.ids());
        // Which arrow was pressed; the keymap never sets both.
        let drove_x = delta.x != 0.0;
        let paired = |now: mastik_core::kurbo::Size, asked: mastik_core::kurbo::Size| {
            if locked {
                crate::tools::paired_size(now, asked, drove_x)
            } else {
                asked
            }
        };
        let tx = match roots.as_slice() {
            [id] => {
                let Some(local) =
                    mastik_core::local_box(&self.session.doc, &self.session.resolved, *id)
                else {
                    return;
                };
                let now = mastik_core::kurbo::Size::new(local.width(), local.height());
                let asked = mastik_core::kurbo::Size::new(
                    want(local.width(), delta.x),
                    want(local.height(), delta.y),
                );
                crate::tools::resize_box_to(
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
                crate::tools::resize_selection(
                    &self.session.doc,
                    &self.session.resolved,
                    &roots,
                    crate::tools::SelectionBox::upright(union),
                    crate::preview::Handle::BottomRight,
                    // Both from `min`: the far edge stops being "unchanged" once paired.
                    Point::new(union.min_x() + size.width, union.min_y() + size.height),
                    // Never `keep_ratio`: it takes the larger factor, so a one-axis shrink
                    // would compare against 1.0 and refuse to shrink.
                    crate::tools::Resize::geometry(false, false),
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
        let (here, elsewhere): (Vec<NodeId>, Vec<NodeId>) = mains
            .iter()
            .flat_map(|m| mastik_core::component::instances_of(doc, *m))
            .partition(|i| doc.page_of(*i) == Some(self.session.page));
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
        self.collapsed.insert(group);
        self.session.selection.set_one(group);
        self.session.info("Grouped");
    }

    /// Dissolve every group **or boolean** in the selection (`Ctrl+Shift+G`).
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
            .filter(|id| {
                matches!(
                    self.session.doc.get(*id).map(|n| n.kind()),
                    Some(NodeKind::Group | NodeKind::Boolean { .. })
                )
            })
            .collect();
        if groups.is_empty() {
            self.session.info("Select a group or a boolean to ungroup");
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
