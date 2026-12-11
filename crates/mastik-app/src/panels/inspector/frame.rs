//! The frame cards: Frame templates, Layout grid and Position (a layer's
//! insets inside its container), with the grid rows and the pin diagram.

use super::*;

impl MastikApp {
    /// The frame templates — a panel of named sizes, each drawn at its own
    /// proportions, that fills in W and H.
    ///
    /// The scroll box is capped at [`TEMPLATE_LIST_H`] and draws no bar. The template matching
    /// [`Self::shared_frame_size`] lights, orientation-sensitively, so a landscape
    /// frame lights nothing rather than a template applying would rotate.
    pub(super) fn inspector_frame_templates(&mut self, ui: &mut egui::Ui) {
        let subjects = self.frame_subjects();
        if subjects.is_empty() {
            return;
        }
        // A component part is never a page: any such frame hides the card.
        let doc = &self.session.doc;
        if subjects.iter().any(|id| {
            doc.get(*id)
                .is_some_and(|n| n.component() || n.set().is_some())
                || mastik_core::component::instance_root(doc, *id) == Some(*id)
        }) {
            return;
        }
        let size = self.shared_frame_size(&subjects);
        let current = size.and_then(preset_named);
        let mut pick: Option<Size> = None;
        self.panel(ui, Card::FrameTemplates, None, |_app, ui| {
            egui::ScrollArea::vertical()
                .max_height(TEMPLATE_LIST_H)
                .auto_shrink([false, true])
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // Measured outside the loop: inside a `horizontal` it shrinks per cell.
                    let cell = (ui.available_width() - TEMPLATE_CELL_GAP) / 2.0;
                    for (gi, (group, entries)) in FRAME_PRESETS.iter().enumerate() {
                        if gi > 0 {
                            ui.add_space(ui::CARD_ROW_GAP);
                        }
                        ui.scope(|ui| {
                            ui::block_eyebrow(ui, group);
                            ui.add_space(ui::SECTION_LABEL_GAP);
                            for (ri, pair) in entries.chunks(2).enumerate() {
                                if ri > 0 {
                                    ui.add_space(TEMPLATE_CELL_GAP);
                                }
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = TEMPLATE_CELL_GAP;
                                    for (name, w, h) in pair {
                                        if template_cell(
                                            ui,
                                            cell,
                                            name,
                                            *w,
                                            *h,
                                            current == Some(*name),
                                        ) {
                                            pick = Some(Size::new(*w, *h));
                                        }
                                    }
                                });
                            }
                        });
                    }
                    ui::keep_focus_in_view(ui);
                });
        });
        // A click on the lit cell writes nothing, so it is not an empty undo step.
        if let Some(next) = pick.filter(|next| Some(*next) != size) {
            self.apply_frame_template(&subjects, next);
        }
    }

    /// Set every subject's own box to `size`, as one undoable step.
    pub(super) fn apply_frame_template(&mut self, subjects: &[NodeId], size: Size) {
        let tx = Transaction(
            subjects
                .iter()
                .map(|id| Operation::SetGeometry {
                    id: *id,
                    geometry: GeometryPatch::Size(size),
                })
                .collect(),
        );
        if !tx.0.is_empty() {
            self.session.name_step("Resize", icon::ARROWS_OUT);
            self.commit_edit(tx);
        }
    }

    /// The size every selected frame already is, or `None` where they differ, so
    /// nothing lights. Reads the committed document, so no template lights mid-drag.
    pub(super) fn shared_frame_size(&self, subjects: &[NodeId]) -> Option<Size> {
        let mut sizes = subjects
            .iter()
            // Resolved: a bound width stores 0.
            .filter_map(|id| match self.session.doc.resolved_kind(*id).as_deref() {
                Some(NodeKind::Artboard { size, .. }) => Some(*size),
                _ => None,
            });
        let first = sizes.next()?;
        sizes.all(|s| s == first).then_some(first)
    }

    /// The frame's columns and rows (`mastik_core::container::grid`).
    ///
    /// A frame's panel though `Node::grids` is a layer's field: a grid is measured
    /// against an authored size, which only `NodeKind::Artboard` has. A whole-list
    /// edit, so every change is one undo step. Its colour goes through a
    /// [`PaintSlot`]; a grid is chrome, so it previews through [`MastikApp::preview_grid`].
    pub(super) fn inspector_layout_grids(&mut self, ui: &mut egui::Ui) {
        let subjects = self.frame_subjects();
        if subjects.is_empty() {
            return;
        }
        let shared = self.shared_grids_keyed(&subjects);
        // Closed when empty; a disagreement counts as not empty, so "Mixed" is seen.
        let fresh = self.grids_subject_changed();
        let ghosts = match subjects.as_slice() {
            [one] => self.has_ghosts(Some(*one), |n| n.grids()),
            _ => false,
        };
        self.sync_paint_collapse(
            Card::LayoutGrid,
            shared.as_ref().is_some_and(Vec::is_empty) && !ghosts,
            fresh,
        );
        let mixed = shared.is_none();
        let action = Some(ui::HeadAction::new(
            icon::PLUS,
            match (subjects.len(), mixed) {
                (1, _) => "Add a layout grid",
                (_, false) => "Add a layout grid to every selected frame",
                (_, true) => "Replace every selected frame's layout grids with one",
            },
        ));
        // Collected, not committed in the loop, which later rows are still reading.
        let mut next: Option<Vec<Keyed<LayoutGrid>>> = None;
        let add = self.panel(ui, Card::LayoutGrid, action, |app, ui| {
            let Some(grids) = shared.clone() else {
                ui::selection_note(
                    ui,
                    "These layers have different layout grids — add one to override them",
                );
                return;
            };
            let source = match subjects.as_slice() {
                [one] => app.source_list(*one, |n| n.grids()),
                _ => None,
            };
            if grids.is_empty() && source.as_ref().is_none_or(Vec::is_empty) {
                ui::empty_note(ui, "No layout grid");
                return;
            }
            let states = source
                .as_ref()
                .map(|s| mastik_core::reset::item_states(s, &grids));
            let mut reset = None;
            let mut restore = false;
            for (index, grid) in grids.iter().enumerate() {
                let item = states.as_ref().map(|s| s[index]);
                let out = app.grid_rows(ui, &subjects, index, grid.value, item);
                if out.reset {
                    reset = Some(grid.id);
                }
                if out.remove {
                    let mut list = grids.clone();
                    list.remove(index);
                    // Before the write, so the picker and hex buffer leave the row.
                    app.remap_grid_slots(subjects[0], index);
                    next = Some(list);
                } else if let Some(set) = out.set {
                    let mut list = grids.clone();
                    list[index].value = set;
                    next = Some(list);
                }
                if index + 1 < grids.len() {
                    ui.add_space(GRID_ROW_GAP);
                }
            }
            for gone in source
                .as_deref()
                .map(|s| mastik_core::reset::removed_items(s, &grids))
                .unwrap_or_default()
            {
                ui.add_space(GRID_ROW_GAP);
                let label = format!("{} · {}", grid_axis_word(gone.axis), gone.count);
                match super::super::component::ghost_row(
                    ui,
                    super::super::component::GhostLead::Plain,
                    &label,
                ) {
                    Some(ui::ResetOrPush::Reset) => restore = true,
                    Some(ui::ResetOrPush::Push) => {
                        if let [id] = subjects.as_slice() {
                            let list = Operation::SetLayoutGrids {
                                id: *id,
                                grids: Vec::new(),
                            };
                            app.push_item_removal(*id, &list, gone.id);
                        }
                    }
                    None => {}
                }
            }
            // Written whole, not through `retarget_grids`: a restored grid keeps the main's id.
            let list = match (restore, reset, source.as_deref()) {
                (true, _, Some(src)) => Some(src.to_vec()),
                (false, Some(item), Some(src)) => {
                    Some(mastik_core::reset::reset_item(src, &grids, item))
                }
                _ => None,
            };
            if let (Some(grids), [id]) = (list, subjects.as_slice()) {
                app.session.name_step("Layout grid", icon::COLUMNS);
                app.commit_edit(Transaction(vec![Operation::SetLayoutGrids {
                    id: *id,
                    grids,
                }]));
                next = None;
            }
        });
        if let Some(grids) = next {
            let anchor = shared.clone().unwrap_or_default();
            self.retarget_grids(&subjects, &anchor, &grids);
        }
        if add {
            let values = shared.as_deref().map(mastik_core::item::values);
            match grid_add(values.as_deref()) {
                GridAdd::Append(seed) => self.append_grid(&subjects, seed),
                GridAdd::Write(seed) => self.write_grids(&subjects, &[seed]),
            }
            self.open_paint_panel(Card::LayoutGrid);
        }
    }

    /// The Position card: where the selected layers are pinned inside their
    /// containers — a frame, or a group with a layout — as CSS insets and
    /// `margin: auto` (`mastik_core::container`).
    ///
    /// A pin diagram and four fields. Clicking a strut pins that edge at its current
    /// distance (`container::with_edge`), so a pin never moves anything. Applies to
    /// every [`Self::inset_subjects`] layer, each at its own distances. With none,
    /// a layer that could be pinned elsewhere gets the card disabled under the
    /// reason it cannot be pinned here ([`Self::inset_inert_reason`]).
    pub(super) fn inspector_insets(&mut self, ui: &mut egui::Ui) {
        let subjects = self.inset_subjects();
        let (anchor, place, inert) = match subjects.first() {
            Some(&anchor) => {
                let Some(place) = self.inset_placement(anchor) else {
                    return;
                };
                (Some(anchor), Some(place), None)
            }
            None => {
                let Some(why) = self.inset_inert_reason() else {
                    return;
                };
                (None, None, Some(why))
            }
        };
        let insets = anchor
            .and_then(|a| self.session.display_node(a))
            .map(|n| n.insets())
            .unwrap_or_default();
        let mixed = subjects
            .iter()
            .any(|id| self.session.display_node(*id).map(|n| n.insets()) != Some(insets));
        // Outside a layout every child is absolute, held at top and left when it has no insets.
        let laid = anchor
            .and_then(|a| self.session.doc.get(a))
            .and_then(|n| n.parent())
            .and_then(|p| self.session.doc.get(p))
            .is_some_and(|p| p.display().is_some());
        // Only inside a layout, where a pin takes the layer out of the flow.
        let badge = (laid && !mixed && insets.is_authored()).then_some("Absolute");
        // Outside a layout an axis with no inset is shown held, without writing one:
        // an authored inset would take the layer out of a future layout.
        let live = place.is_some();
        let held = (
            live && !laid && insets.left.is_none() && insets.right.is_none(),
            live && !laid && insets.top.is_none() && insets.bottom.is_none(),
        );
        self.panel_badged(ui, Card::Position, None, badge, |app, ui| {
            let note = match &inert {
                Some(why) => Some(why.as_str()),
                None => mixed
                    .then_some("These layers have different pins — a pin applies to every layer"),
            };
            if let Some(note) = note {
                ui::selection_note(ui, note);
            }
            ui::disable_unless(ui, live, |ui| {
                app.inset_controls(ui, &subjects, &insets, place.as_ref(), held)
            });
        });
    }

    /// The Position card's diagram, four fields and three buttons. With no
    /// `place` the card is inert: every field reads `auto` and nothing commits.
    fn inset_controls(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        insets: &mastik_core::Insets,
        place: Option<&InsetPlacement>,
        held: (bool, bool),
    ) {
        use mastik_core::container::Edge as Pin;
        let full = ui.available_width();
        let gap = ui::CARD_COL_GAP;
        let side = ui::CONTROL_H;
        // Three equal columns, so the diagram and the fields stand over the three
        // buttons below; the diagram is a little wider than tall.
        let column = (full - gap * 2.0) / 3.0;
        let field = egui::vec2(column, side);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let diagram = egui::vec2(column, 2.0 * side + ui::CARD_ROW_GAP);
            if let Some(edge) = inset_diagram(ui, diagram, insets, held)
                && place.is_some()
            {
                self.toggle_pin(subjects, edge, inset_of(insets, edge).is_none());
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                for pair in [[Pin::Left, Pin::Right], [Pin::Top, Pin::Bottom]] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = gap;
                        for edge in pair {
                            let is_held = match edge {
                                Pin::Left => held.0,
                                Pin::Top => held.1,
                                Pin::Right | Pin::Bottom => false,
                            };
                            self.inset_field(ui, subjects, edge, field, insets, place, is_held);
                        }
                    });
                }
            });
        });
        let button = egui::vec2(column, side);
        let [across, down, scaled] = self.inset_buttons_lit(subjects);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (horizontal, on) in [(true, across), (false, down)] {
                let (glyph, tip) = match (horizontal, on) {
                    (true, false) => (
                        icon::ALIGN_CENTER_HORIZONTAL,
                        "Centre in the container horizontally",
                    ),
                    (true, true) => (icon::ALIGN_CENTER_HORIZONTAL, "Stop centring horizontally"),
                    (false, false) => (
                        icon::ALIGN_CENTER_VERTICAL,
                        "Centre in the container vertically",
                    ),
                    (false, true) => (icon::ALIGN_CENTER_VERTICAL, "Stop centring vertically"),
                };
                let state = if on {
                    ui::FieldButton::On
                } else {
                    ui::FieldButton::Off
                };
                let mark = self.centre_mark(subjects, horizontal);
                let (resp, reset) = ui::field_button_marked(
                    ui,
                    glyph,
                    button,
                    state,
                    mark.as_ref().map(Mark::field),
                );
                let resp = tip_unless_marked(resp, &mark, tip);
                if reset {
                    self.reset_marked(true, &mark);
                } else if resp.clicked() && place.is_some() {
                    self.toggle_centre(subjects, horizontal, !on);
                }
            }
            // *Scale*: every side pinned by percentage, so the layer keeps its
            // share of the container as it resizes.
            let (state, tip) = match scaled {
                true => (ui::FieldButton::On, "Stop scaling with the container"),
                false => (
                    ui::FieldButton::Off,
                    "Scale with the container: pin every side by percentage",
                ),
            };
            let (resp, _) = ui::field_button_marked(ui, icon::RESIZE, button, state, None);
            if resp.on_hover_text(tip).clicked() && place.is_some() {
                self.toggle_scale(subjects, !scaled);
            }
        });
    }

    /// Whether the Position card's *Centre horizontally*, *Centre vertically* and
    /// *Scale* buttons are lit: each when every subject is in its state, never
    /// from one subject's insets, since two layers scaled at different places
    /// hold different percentages.
    fn inset_buttons_lit(&self, subjects: &[NodeId]) -> [bool; 3] {
        let every = |f: &dyn Fn(&mastik_core::Insets) -> bool| {
            !subjects.is_empty()
                && subjects.iter().all(|id| {
                    self.session
                        .display_node(*id)
                        .is_some_and(|n| f(&n.insets()))
                })
        };
        [
            every(&|i| i.margin_auto.left && i.margin_auto.right),
            every(&|i| i.margin_auto.top && i.margin_auto.bottom),
            every(&scales_with_container),
        ]
    }

    /// Pin every side of every subject by percentage at its current place, or
    /// unpin them all, as one commit. Neither moves anything.
    fn toggle_scale(&mut self, subjects: &[NodeId], on: bool) {
        let ops = subjects
            .iter()
            .filter_map(|id| {
                let p = self.inset_placement(*id)?;
                let insets = match on {
                    true => mastik_core::container::scale_pins(p.frame, p.local, p.bx),
                    false => mastik_core::Insets::default(),
                };
                let mut ops = self.baked_placement(*id, &p);
                ops.push(Operation::SetInsets { id: *id, insets });
                Some(ops)
            })
            .flatten()
            .collect();
        let ops = self.kept_in_place(ops, subjects);
        self.session.name_step(
            if on {
                "Scale with container"
            } else {
                "Stop scaling"
            },
            icon::RESIZE,
        );
        self.commit_edit(Transaction(ops));
    }

    /// The selected layers a container can pin: those whose parent is a frame or a
    /// group with a layout and whose kind takes insets (`container::takes_insets`),
    /// a plain group and a boolean among them, placed by their contents
    /// (`container::placed_by_contents`).
    fn inset_subjects(&self) -> Vec<NodeId> {
        let doc = &self.session.doc;
        self.session
            .selection
            .ids()
            .iter()
            .copied()
            .filter(|id| {
                doc.get(*id).is_some_and(|n| {
                    (mastik_core::container::takes_insets(n.kind())
                        || mastik_core::container::placed_by_contents(n.kind(), n.display()))
                        && n.parent().and_then(|p| doc.get(p)).is_some_and(|p| {
                            matches!(p.kind(), NodeKind::Artboard { .. })
                                || (matches!(p.kind(), NodeKind::Group) && p.display().is_some())
                        })
                })
            })
            .collect()
    }

    /// Why a selected layer the card could pin elsewhere cannot be pinned where
    /// it is, for the card to show disabled: inside a plain group or boolean it
    /// takes its share of the group, whose pins are on the outermost such group;
    /// with no frame or laid group above that, there is nothing to pin to. `None`
    /// for a top-level frame, which is the container rather than a layer in one.
    fn inset_inert_reason(&self) -> Option<String> {
        use mastik_core::container::{placed_by_contents, takes_insets};
        let doc = &self.session.doc;
        let id = self.session.selection.ids().iter().copied().find(|id| {
            doc.get(*id).is_some_and(|n| {
                (takes_insets(n.kind()) || placed_by_contents(n.kind(), n.display()))
                    && !(matches!(n.kind(), NodeKind::Artboard { .. })
                        && n.parent().is_none_or(|p| doc.is_page(p)))
            })
        })?;
        let top = doc
            .ancestors(id)
            .take_while(|p| {
                doc.get(*p)
                    .is_some_and(|g| placed_by_contents(g.kind(), g.display()))
            })
            .last()
            .unwrap_or(id);
        let in_frame = doc
            .get(top)?
            .parent()
            .and_then(|p| doc.get(p))
            .is_some_and(|p| {
                matches!(p.kind(), NodeKind::Artboard { .. })
                    || (matches!(p.kind(), NodeKind::Group) && p.display().is_some())
            });
        // Only a pinned group scales what it holds; an unpinned one only places it.
        let pinned = doc.get(top).is_some_and(|g| g.insets().is_authored());
        let name = crate::private::layer(doc, top);
        Some(match (top != id && in_frame, pinned) {
            (true, true) => {
                format!("Scales with its group “{name}”. Pin the group to change how it resizes.")
            }
            (true, false) => {
                format!("Placed by its group “{name}”. Pin the group to make it resize.")
            }
            (false, _) => "Not inside a frame, so there is nothing to pin it to.".to_owned(),
        })
    }

    /// Where `id` is drawn inside its container, all through the preview so the
    /// distances follow a drag in flight.
    fn inset_placement(&self, id: NodeId) -> Option<InsetPlacement> {
        let parent = self.session.doc.get(id)?.parent()?;
        let frame = match *self.session.display_node(parent)?.kind() {
            NodeKind::Artboard { size, .. } => size,
            NodeKind::Group => self.session.preview_frame(parent)?,
            _ => return None,
        };
        let local = self.session.preview_local_transform(id)?;
        let node = self.session.display_node(id)?;
        let kind = node.kind().clone();
        // A group or a boolean is pinned by its contents' box as drawn.
        let bx = match mastik_core::container::placed_by_contents(&kind, node.display().as_ref()) {
            true => self.session.resolved.contents_box(&self.session.doc, id)?,
            false => {
                mastik_core::geometry::local_bounds(&kind, self.session.preview_text_layout(id))?
            }
        };
        Some(InsetPlacement {
            frame,
            local,
            bx,
            kind,
        })
    }

    /// Pin or unpin `edge` on every subject, each at its own current distance, as
    /// one commit.
    fn toggle_pin(&mut self, subjects: &[NodeId], edge: mastik_core::container::Edge, pin: bool) {
        let ops = subjects
            .iter()
            .filter_map(|id| {
                let p = self.inset_placement(*id)?;
                let was = *self.session.doc.get(*id)?.insets();
                let insets = mastik_core::container::with_edge(
                    &was, edge, pin, p.frame, p.local, p.bx, &p.kind,
                );
                let mut ops = self.baked_placement(*id, &p);
                ops.push(Operation::SetInsets { id: *id, insets });
                Some(ops)
            })
            .flatten()
            .collect();
        let ops = self.kept_in_place(ops, subjects);
        self.session
            .name_step(if pin { "Pin" } else { "Unpin" }, icon::PIN);
        self.commit_edit(Transaction(ops));
    }

    /// `ops` — a pin or a centre from the card — with every subject it takes out of
    /// its container's flow re-pinned where it is drawn after the container re-lays
    /// without it, so a pin never moves anything even in a hugging container.
    ///
    /// Applies the edit to a scratch copy, resolves it, and re-derives each such
    /// layer's insets (`container::inverse`). One pass is exact: a layer out of the
    /// flow does not size its container.
    fn kept_in_place(&self, mut ops: Vec<Operation>, subjects: &[NodeId]) -> Vec<Operation> {
        let doc = &self.session.doc;
        let res = &self.session.resolved;
        let leaving: Vec<NodeId> = subjects
            .iter()
            .copied()
            .filter(|id| mastik_core::build::is_flex_item(doc, *id))
            .collect();
        if leaving.is_empty() {
            return ops;
        }
        let mut after = doc.clone();
        if after.apply(&Transaction(ops.clone())).is_err() {
            return ops;
        }
        let res_after = mastik_core::Resolved::rebuild(&after);
        for id in leaving {
            let Some(node) = after.get(id) else { continue };
            if !node.insets().is_authored() {
                continue;
            }
            let Some(parent) = node.parent() else {
                continue;
            };
            let frame = match res_after.used_kind(&after, parent) {
                Some(NodeKind::Artboard { size, .. }) => *size,
                Some(NodeKind::Group) => match res_after.used_frame(parent) {
                    Some(size) => size,
                    None => continue,
                },
                _ => continue,
            };
            let (Some(world), Some(parent_world), Some(kind)) = (
                res.world_transform(id),
                res_after.world_transform(parent),
                res.used_kind(doc, id).cloned(),
            ) else {
                continue;
            };
            let local = parent_world.inverse() * world;
            // A group or a boolean is pinned by its contents' box as drawn, and
            // read back as `place_group` places it.
            let insets = match mastik_core::container::placed_by_contents(&kind, node.display()) {
                true => {
                    let Some(bx) = res.contents_box(doc, id) else {
                        continue;
                    };
                    mastik_core::container::inverse_group(node.insets(), frame, local, bx)
                }
                false => {
                    let Some(bx) = mastik_core::geometry::local_bounds(&kind, None) else {
                        continue;
                    };
                    mastik_core::container::inverse(node.insets(), frame, local, bx, &kind)
                }
            };
            let mut placed = false;
            for op in ops.iter_mut() {
                match op {
                    Operation::SetInsets { id: i, insets: to } if *i == id => *to = insets,
                    Operation::SetTransform { id: i, transform } if *i == id => {
                        *transform = local;
                        placed = true;
                    }
                    _ => {}
                }
            }
            if !placed {
                ops.push(Operation::SetTransform {
                    id,
                    transform: local,
                });
            }
        }
        ops
    }

    /// The ops that write where `id` is drawn now into its stored transform and
    /// size — so a pin change never moves it. This makes unpinning safe: an axis
    /// that loses its insets falls back to the stored transform, which a frame
    /// resize since the pin may have left stale.
    ///
    /// A group or a boolean its insets stretch has its contents written where
    /// they are drawn too, at any depth: without the stretch they would go back
    /// to their specified size.
    fn baked_placement(&self, id: NodeId, p: &InsetPlacement) -> Vec<Operation> {
        let doc = &self.session.doc;
        let res = &self.session.resolved;
        let Some(node) = doc.get(id) else {
            return Vec::new();
        };
        let mut ops = build::baked_ops(id, node, p.local, &p.kind);
        if res.used_stretch(id).is_some_and(|s| !s.is_identity()) {
            for d in mastik_core::build::subtree_nodes(doc, &[id])
                .into_iter()
                .skip(1)
            {
                let Some(n) = doc.get(d) else { continue };
                let local = res.used_local(doc, d).unwrap_or(n.transform());
                let kind = res.used_kind(doc, d).unwrap_or(n.kind());
                ops.extend(build::baked_ops(d, n, local, kind));
            }
        }
        ops
    }

    /// The override mark on a centre button: an instance's layer centred where its
    /// main's is not, or the reverse. Reset as the whole axis, since auto margins
    /// between edges not both pinned centre nothing.
    fn centre_mark(&self, subjects: &[NodeId], horizontal: bool) -> Option<Mark> {
        use mastik_core::Insets;
        // Equal when both are centred or neither is, whatever the distances.
        #[derive(Clone)]
        struct Axis(Insets, bool);
        impl PartialEq for Axis {
            fn eq(&self, other: &Self) -> bool {
                self.centred() == other.centred()
            }
        }
        impl Axis {
            fn centred(&self) -> bool {
                let m = self.0.margin_auto;
                match self.1 {
                    true => m.left && m.right,
                    false => m.top && m.bottom,
                }
            }
        }
        self.sub_mark(
            subjects,
            |op| match op {
                Operation::SetInsets { insets, .. } => Some(*insets),
                _ => None,
            },
            |n| Some(*n.insets()),
            move |i| Axis(*i, horizontal),
            |i, Axis(from, h)| {
                if h {
                    i.left = from.left;
                    i.right = from.right;
                    i.margin_auto.left = from.margin_auto.left;
                    i.margin_auto.right = from.margin_auto.right;
                } else {
                    i.top = from.top;
                    i.bottom = from.bottom;
                    i.margin_auto.top = from.margin_auto.top;
                    i.margin_auto.bottom = from.margin_auto.bottom;
                }
            },
            |id, insets| Operation::SetInsets { id, insets },
            |a| match a.centred() {
                true => "centred".to_owned(),
                false => "not centred".to_owned(),
            },
        )
    }

    /// Centre every subject on an axis the CSS way — both insets, each at its
    /// current distance, and auto margins between them — or stop, which unpins
    /// the axis's end edge and its margins. Neither moves anything.
    fn toggle_centre(&mut self, subjects: &[NodeId], horizontal: bool, on: bool) {
        use mastik_core::container::Edge as Pin;
        let (start, end) = match horizontal {
            true => (Pin::Left, Pin::Right),
            false => (Pin::Top, Pin::Bottom),
        };
        let ops = subjects
            .iter()
            .filter_map(|id| {
                let p = self.inset_placement(*id)?;
                let was = *self.session.doc.get(*id)?.insets();
                let with = |i: &mastik_core::Insets, e, pin| {
                    mastik_core::container::with_edge(i, e, pin, p.frame, p.local, p.bx, &p.kind)
                };
                let insets = if on {
                    let mut i = with(&with(&was, start, true), end, true);
                    if horizontal {
                        i.margin_auto.left = true;
                        i.margin_auto.right = true;
                    } else {
                        i.margin_auto.top = true;
                        i.margin_auto.bottom = true;
                    }
                    i
                } else {
                    with(&was, end, false)
                };
                let mut ops = self.baked_placement(*id, &p);
                ops.push(Operation::SetInsets { id: *id, insets });
                Some(ops)
            })
            .flatten()
            .collect();
        let ops = self.kept_in_place(ops, subjects);
        self.session.name_step(
            if on { "Centre" } else { "Uncentre" },
            match horizontal {
                true => icon::ALIGN_CENTER_HORIZONTAL,
                false => icon::ALIGN_CENTER_VERTICAL,
            },
        );
        self.commit_edit(Transaction(ops));
    }

    /// One inset's field: its value in its own unit when pinned, with the accent
    /// edge; `auto` when not — except an edge `held` by default, which shows the
    /// distance it is kept at.
    ///
    /// A click through an unpinned field pins nothing until the number differs. The
    /// unit suffix commits directly, not through the valve. With no `place` (an
    /// inert card) it reads `auto` and commits nothing.
    #[allow(clippy::too_many_arguments)]
    fn inset_field(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        edge: mastik_core::container::Edge,
        size: egui::Vec2,
        insets: &mastik_core::Insets,
        place: Option<&InsetPlacement>,
        held: bool,
    ) {
        use mastik_core::LengthPct;
        let set = inset_of(insets, edge);
        let distance = place.map_or(0.0, |p| p.distance(edge));
        let shown = match set {
            Some(LengthPct::Px(v)) | Some(LengthPct::Percent(v)) => v,
            None => distance,
        };
        let mut v = shown;
        let unit = match set {
            Some(LengthPct::Px(_)) => Some(("px", "Switch to a percentage of the container")),
            Some(LengthPct::Percent(_)) => Some(("%", "Switch to px")),
            None => None,
        };
        let percent = matches!(set, Some(LengthPct::Percent(_)));
        let at = egui::Rect::from_min_size(ui.cursor().min, size);
        // Reads `auto` over the real distance, so a scrub starts from the edge.
        let unpinned = set.is_none() && !held;
        let mark = self.sub_mark(
            subjects,
            |op| match op {
                Operation::SetInsets { insets, .. } => Some(*insets),
                _ => None,
            },
            |n| Some(*n.insets()),
            move |i| inset_of(i, edge),
            move |i, v| {
                use mastik_core::container::Edge as Pin;
                *match edge {
                    Pin::Top => &mut i.top,
                    Pin::Right => &mut i.right,
                    Pin::Bottom => &mut i.bottom,
                    Pin::Left => &mut i.left,
                } = v;
            },
            |id, insets| Operation::SetInsets { id, insets },
            |v| match v {
                Some(LengthPct::Px(x)) => super::super::overrides::mark_num(*x),
                Some(LengthPct::Percent(x)) => {
                    format!("{}%", super::super::overrides::mark_num(*x))
                }
                None => "auto".to_owned(),
            },
        );
        let (resp, unit_resp, hit) = ui::value_field_unit_marked(
            ui,
            size,
            ui::Prefix::Text(inset_label(edge)),
            unit.map(|(text, tooltip)| ui::Suffix {
                text,
                clickable: true,
                tooltip,
            }),
            mark.as_ref().map(Mark::field),
            &mut v,
            if percent {
                ui::Scrub::fine(0.25, 1)
            } else {
                ui::Scrub::whole(0.5)
            },
            |d| {
                if unpinned {
                    d.custom_formatter(|_, _| "auto".into())
                } else {
                    d.custom_formatter(ui::number(usize::from(percent)))
                }
            },
        );
        let flip = unit_resp.is_some_and(|u| u.clicked());
        let resp = if unpinned {
            tip_unless_marked(
                resp,
                &mark,
                "Not pinned — type a value, drag, or click the diagram to pin",
            )
        } else if set.is_none() {
            tip_unless_marked(
                resp,
                &mark,
                "Held at this distance by default — nothing is pinned on this axis. \
                 Type or drag to pin it",
            )
        } else {
            // Pinned.
            ui::paint_set_ring(ui.painter(), at);
            resp
        };
        if place.is_none() {
            return;
        }
        // The valve is still told nothing moved, since it owns the engagement latch.
        if hit && let Some(m) = &mark {
            self.commit_reset(m.tx.clone());
            self.edit_valve(&resp, Transaction::default());
            return;
        }
        if flip && let Some(was) = set {
            let ops = self.inset_flip_ops(subjects, edge, matches!(was, LengthPct::Px(_)));
            self.session.name_step("Position", icon::PIN);
            self.commit_edit(Transaction(ops));
            return;
        }
        let ops = if set.is_none() && v == shown {
            Vec::new()
        } else {
            let value = if percent {
                LengthPct::Percent(v)
            } else {
                LengthPct::Px(v)
            };
            self.typed_inset_ops(subjects, edge, value)
        };
        self.named_valve("Position", icon::PIN, &resp, Transaction(ops));
    }

    /// The unit suffix's edit: every subject's pinned `edge` converted to `%` of
    /// its container (`to_percent`) or to px, so nothing moves. A switch never
    /// makes a pin, so a subject with the edge unpinned is left out.
    fn inset_flip_ops(
        &self,
        subjects: &[NodeId],
        edge: mastik_core::container::Edge,
        to_percent: bool,
    ) -> Vec<Operation> {
        use mastik_core::LengthPct;
        subjects
            .iter()
            .filter_map(|id| {
                let mut i = *self.session.doc.get(*id)?.insets();
                let own = inset_of(&i, edge)?;
                let extent = self.inset_placement(*id)?.extent(edge);
                let px = own.resolve(extent);
                *inset_mut(&mut i, edge) = Some(if to_percent {
                    LengthPct::Percent(0.0).rewritten(px, extent)
                } else {
                    LengthPct::Px(px)
                });
                Some(Operation::SetInsets { id: *id, insets: i })
            })
            .collect()
    }

    /// A typed or dragged inset's edit: `edge` pinned at `value` on every subject.
    ///
    /// An in-flow item this pins leaves its flow where it is drawn, so its drawn
    /// placement is written first (the unpinned axis would fall back to the stored
    /// transform).
    fn typed_inset_ops(
        &self,
        subjects: &[NodeId],
        edge: mastik_core::container::Edge,
        value: mastik_core::LengthPct,
    ) -> Vec<Operation> {
        subjects
            .iter()
            .filter_map(|id| {
                let mut i = self.session.display_node(*id)?.insets();
                *inset_mut(&mut i, edge) = Some(value);
                let mut ops = if mastik_core::build::is_flex_item(&self.session.doc, *id) {
                    self.inset_placement(*id)
                        .map(|p| self.baked_placement(*id, &p))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                ops.push(Operation::SetInsets { id: *id, insets: i });
                Some(ops)
            })
            .flatten()
            .collect()
    }

    /// The frames a frame panel is acting on: the selected artboards, in document
    /// order; empty gates the panel. `pub(crate)` for `picker_ui`'s orphan match.
    pub(crate) fn frame_subjects(&self) -> Vec<NodeId> {
        mastik_core::build::in_document_order(&self.session.doc, self.session.selection.ids())
            .into_iter()
            .filter(|id| {
                matches!(
                    self.session.doc.get(*id).map(|n| n.kind()),
                    Some(NodeKind::Artboard { .. })
                )
            })
            .collect()
    }

    /// Whether the selection has moved since the Layout grid panel last read it —
    /// the edge `sync_paint_collapse` re-asserts the resting state on.
    fn grids_subject_changed(&mut self) -> bool {
        self.subject_changed("Layout grid")
    }

    /// The grid list every subject agrees on, or `None` where they disagree.
    ///
    /// The committed document: `SetLayoutGrids` has no preview, so a scrub's value
    /// lives in `MastikApp::grid_scrub`. `pub(crate)` for `picker_ui`'s orphan match.
    pub(crate) fn shared_grids(&self, subjects: &[NodeId]) -> Option<Vec<LayoutGrid>> {
        self.shared_grids_keyed(subjects)
            .map(|l| mastik_core::item::values(&l))
    }

    /// [`Self::shared_grids`] with the first subject's item ids — the anchor a row
    /// edit is retargeted from. Agreement is by value: two frames given one grid
    /// separately carry different ids.
    pub(super) fn shared_grids_keyed(&self, subjects: &[NodeId]) -> Option<Vec<Keyed<LayoutGrid>>> {
        let mut nodes = subjects.iter().filter_map(|id| self.session.doc.get(*id));
        let first = nodes.next()?.grids().to_vec();
        nodes
            .all(|n| mastik_core::item::same_values(n.grids(), &first))
            .then_some(first)
    }

    /// A row **edit** of the list every subject shares, onto each subject's own
    /// item ids (`mastik_core::item::retarget`), as one step.
    pub(super) fn retarget_grids(
        &mut self,
        subjects: &[NodeId],
        anchor: &[Keyed<LayoutGrid>],
        edited: &[Keyed<LayoutGrid>],
    ) {
        let session = &mut self.session;
        let ops: Vec<Operation> = subjects
            .iter()
            .filter_map(|id| {
                let own = session.doc.get(*id)?.grids();
                let grids = mastik_core::item::retarget(anchor, own, edited, &mut session.ids);
                (grids != own).then_some(Operation::SetLayoutGrids { id: *id, grids })
            })
            .collect();
        if !ops.is_empty() {
            self.name_grid_step("Layout grid");
            self.commit_edit(Transaction(ops));
        }
    }

    /// Name the next step after the Layout grid card, unless the door that got here
    /// already named it more particularly.
    fn name_grid_step(&mut self, label: &'static str) {
        if !self.session.has_step_name() {
            self.session.name_step(label, icon::COLUMNS);
        }
    }

    /// Write one list to every subject, as a single undoable step.
    ///
    /// A wholesale replacement, so each subject keeps its own item ids by position
    /// (`mastik_core::item::rekey_by_position`); a row edit goes through
    /// [`Self::retarget_grids`].
    pub(super) fn write_grids(&mut self, subjects: &[NodeId], grids: &[LayoutGrid]) {
        let session = &mut self.session;
        let mut fresh = mastik_core::item::PastTheEnd::default();
        let tx = Transaction(
            subjects
                .iter()
                .map(|id| {
                    let own = session.doc.get(*id).map(|n| n.grids()).unwrap_or(&[]);
                    Operation::SetLayoutGrids {
                        id: *id,
                        grids: mastik_core::item::rekey_by_position(
                            own,
                            grids.iter().copied(),
                            &mut fresh,
                            &mut session.ids,
                        ),
                    }
                })
                .collect(),
        );
        if !tx.0.is_empty() {
            self.name_grid_step("Layout grid");
            self.commit_edit(tx);
        }
    }

    /// Append one grid to whatever each subject already has — the `+` over a
    /// selection that agrees; a disagreeing one goes through [`Self::write_grids`].
    pub(super) fn append_grid(&mut self, subjects: &[NodeId], grid: LayoutGrid) {
        let session = &mut self.session;
        // Minted once for every frame: per frame, a main and its instance given a
        // grid together would get two items.
        let added = Keyed::new(session.ids.mint_item(), grid);
        let ops: Vec<Operation> = subjects
            .iter()
            .filter_map(|id| {
                let node = session.doc.get(*id)?;
                let mut grids = node.grids().to_vec();
                grids.push(added);
                Some(Operation::SetLayoutGrids { id: *id, grids })
            })
            .collect();
        if !ops.is_empty() {
            self.name_grid_step("Add layout grid");
            self.commit_edit(Transaction(ops));
        }
    }

    /// One grid's controls: the axis and its two buttons, then its colour, then the
    /// numbers, then the alignment.
    ///
    /// Rows sit at [`ui::CARD_ROW_GAP`]; two grids are [`GRID_ROW_GAP`] apart. A
    /// hidden grid's controls go dead through [`ui::disable_unless`] rather than
    /// the paint rows' [`HIDDEN_OPACITY`] fade.
    ///
    /// The numeric fields are hand-wound, not valved: `SetLayoutGrids` has no
    /// preview, so the in-flight grid lives in `MastikApp::grid_scrub`, which the
    /// canvas reads too, and the release commits it once.
    fn grid_rows(
        &mut self,
        ui: &mut egui::Ui,
        subjects: &[NodeId],
        index: usize,
        committed: LayoutGrid,
        item: Option<mastik_core::reset::ItemState>,
    ) -> GridRowOut {
        let mut out = GridRowOut::default();
        // The panel draws only where the subjects agree, so the first names them all.
        let anchor = subjects[0];
        // Read before the buffer: on a cancel frame egui may still report `changed()`.
        let cancelled = self.gesture_cancelled;
        let held = match &self.in_flight.grid_scrub {
            Some((nodes, i, g)) if nodes.as_slice() == subjects && *i == index && !cancelled => {
                Some(*g)
            }
            _ => None,
        };
        let mut grid = held.unwrap_or(committed);
        let gap = ui::CARD_COL_GAP;
        let full = ui.available_width();
        let half = egui::vec2((full - gap) / 2.0, ui::CONTROL_H);
        let track = ui::SEGMENT_CELL_H;

        // Asked before the row is laid out (`component::item_slot`'s caveat).
        let hot = ui.rect_contains_pointer(egui::Rect::from_min_size(
            ui.cursor().min,
            egui::vec2(full, ui::CONTROL_H),
        ));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            let slot = match item {
                Some(_) => super::super::component::ITEM_SLOT_W + gap,
                None => 0.0,
            };
            let axis_w = full - 2.0 * (ui::CONTROL_H + gap) - slot;
            let current = GridAxis::ALL
                .iter()
                .position(|a| *a == grid.axis)
                .unwrap_or(0);
            // The eye and ✕ stay live, or the eye would have no way back.
            if let Some(i) = ui::disable_unless(ui, grid.visible, |ui| {
                ui::segmented(ui, axis_w, track, 2, current, |p, i, rect, on| {
                    grid_glyph(p, rect, axis_glyph(GridAxis::ALL[i]), on);
                })
            })
            .inner
            {
                grid.axis = GridAxis::ALL[i];
                out.set = Some(grid);
            }
            // `FieldButton::Off` in both states: the glyph carries the state.
            let eye = match grid.visible {
                true => icon::EYE,
                false => icon::EYE_SLASH,
            };
            if ui::field_button(ui, eye, ui::CONTROL_H, ui::FieldButton::Off)
                .on_hover_text(match grid.visible {
                    true => "Hide this grid",
                    false => "Show this grid",
                })
                .clicked()
            {
                grid.visible = !grid.visible;
                out.set = Some(grid);
            }
            if let Some(state) = item {
                out.reset = super::super::component::item_slot(ui, state, hot);
            }
            if ui::field_button(ui, icon::X, ui::CONTROL_H, ui::FieldButton::Off)
                .on_hover_text("Remove this grid")
                .clicked()
            {
                out.remove = true;
            }
        });

        let mut dragged = false;
        let mut changed = false;
        let mut focused = false;
        let mut escaped = false;
        let mut number = |ui: &mut egui::Ui,
                          size: egui::Vec2,
                          prefix: ui::Prefix,
                          value: &mut f64,
                          scrub: ui::Scrub,
                          decimals: usize| {
            let r = value_field(ui, size, prefix, value, scrub, |d| {
                d.custom_formatter(ui::number(decimals))
            });
            dragged |= r.dragged();
            changed |= r.changed();
            focused |= r.has_focus();
            // Notes an Escape that let the field go, which drops the typed number;
            // the commit itself waits on `focused` falling.
            // valve-gate-not-a-commit
            escaped |= r.lost_focus() && ui::escaped(&r);
        };
        let mut count = f64::from(grid.count);
        // The picker's drag colour (`MastikApp::grid_paint`), kept out of `grid`, or
        // the scrub machine below would commit it once a frame.
        let shown = match &self.in_flight.grid_paint {
            Some((nodes, i, color)) if nodes.as_slice() == subjects && *i == index => *color,
            _ => grid.color,
        };
        ui::disable_unless(ui, grid.visible, |ui| {
            self.slot_color_row(
                ui,
                anchor,
                PaintSlot::Grid(index),
                egui::vec2(full, ui::CONTROL_H),
                shown,
                true,
                "Edit this grid's colour",
            );
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                number(
                    ui,
                    half,
                    ui::Prefix::Text("N"),
                    &mut count,
                    // Floor of one: zero is legal in the model but draws nothing.
                    ui::Scrub::whole(0.25).range(1.0..=1000.0),
                    0,
                );
                number(
                    ui,
                    half,
                    ui::Prefix::Text("G"),
                    &mut grid.gutter,
                    ui::Scrub::whole(0.5).range(0.0..=f64::MAX),
                    0,
                );
            });
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                // Nested `disable_unless` does not fade twice.
                ui::disable_unless(ui, grid.align.reads_margin(), |ui| {
                    number(
                        ui,
                        half,
                        ui::Prefix::Text("M"),
                        &mut grid.margin,
                        ui::Scrub::whole(0.5).range(0.0..=f64::MAX),
                        0,
                    );
                });
                ui::disable_unless(ui, grid.align.reads_size(), |ui| {
                    number(
                        ui,
                        half,
                        ui::Prefix::Text("W"),
                        &mut grid.size,
                        ui::Scrub::whole(0.5).range(1.0..=f64::MAX),
                        0,
                    );
                });
            });
            let current = GridAlign::ALL
                .iter()
                .position(|a| *a == grid.align)
                .unwrap_or(0);
            let axis = grid.axis;
            if let Some(i) = ui::segmented(ui, full, track, 4, current, |p, rect_i, rect, on| {
                grid_glyph(p, rect, align_glyph(GridAlign::ALL[rect_i], axis), on);
            }) {
                grid.align = GridAlign::ALL[i];
                out.set = Some(grid);
            }
        });

        grid.count = count.round().clamp(0.0, 1000.0) as u32;
        // Only the numbers go through the scrub machine.
        if out.set.is_none() && !out.remove {
            match grid_step(
                GridScrub {
                    cancelled,
                    dragged,
                    focused,
                    escaped,
                    changed,
                    was_held: held.is_some(),
                },
                grid,
                committed,
            ) {
                GridStep::Hold => {
                    self.in_flight.grid_scrub = Some((subjects.to_vec(), index, grid))
                }
                GridStep::Commit(g) => {
                    self.in_flight.grid_scrub = None;
                    out.set = Some(g);
                }
                // A held edit that ended where it began, or was abandoned, lets go.
                GridStep::Nothing => {
                    if held.is_some() {
                        self.in_flight.grid_scrub = None;
                    }
                }
            }
        } else {
            // A click ends any scrub, or the buffer would be re-applied over it.
            self.in_flight.grid_scrub = None;
        }
        out
    }
    /// [`Self::remap_effect_slots`] for a removed layout grid ([`PaintSlot::Grid`]).
    /// Without it a picker on `Grid(1)` after grid 0 goes would silently edit the wrong grid.
    pub(super) fn remap_grid_slots(&mut self, anchor: NodeId, gone: usize) {
        self.remap_slots(anchor, |slot| match slot {
            PaintSlot::Grid(i) => paint::removed_index(gone, i).map(PaintSlot::Grid),
            untouched => Some(untouched),
        });
    }
}

/// The frame sizes the Frame templates panel offers, by group, two cells across
/// ([`MastikApp::inspector_frame_templates`]); kept in core, where the player
/// looks a page's device up. [`preset_named`] answers with the first match
/// (`frame_grid_tests` checks no two share a box).
pub(in crate::panels) use mastik_core::presets::FRAME_PRESETS;

/// How tall the Frame templates panel's scroll box may grow.
///
/// A cap, not a height: the full table would push Transform below the fold. It
/// lands between rows on purpose, so a cut-off cell says there is more.
const TEMPLATE_LIST_H: f32 = 184.0;
/// One template cell's height, and the gap between two of them.
///
/// Not [`ui::CARD_ROW_GAP`]: cells of one group are one control, and the card's
/// own pitch returns at the group boundary ([`MastikApp::inspector_frame_templates`]).
pub(super) const TEMPLATE_CELL_H: f32 = 38.0;
/// See [`TEMPLATE_CELL_H`].
const TEMPLATE_CELL_GAP: f32 = 4.0;
/// The box a template's proportional preview is fitted into, and the smallest a
/// side of that preview may be drawn.
///
/// The floor keeps extreme aspect ratios readable; the dimensions beside it stay exact.
const TEMPLATE_BOX: egui::Vec2 = egui::vec2(20.0, 28.0);
/// See [`TEMPLATE_BOX`].
const TEMPLATE_BOX_MIN: f32 = 5.0;

/// One template: its proportional picture, its name and its box, lit when the
/// frame already *is* that size.
///
/// Painted rather than built from [`ui::button_face`]: a resting cell has no
/// ground (a list, not a wall of buttons).
///
/// The name is elided to the space left after the picture, using the galley that
/// will be painted (`ui::action_button`'s trap).
fn template_cell(ui: &mut egui::Ui, width: f32, name: &str, w: f64, h: f64, on: bool) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(width, TEMPLATE_CELL_H), egui::Sense::click());
    ui::tile_ground(ui.painter(), rect, on, resp.hovered());
    // A fixed slot keeps every name in a column at the same x.
    let slot = egui::Rect::from_center_size(
        egui::pos2(
            rect.left() + ui::FIELD_PAD_X + TEMPLATE_BOX.x / 2.0,
            rect.center().y,
        ),
        TEMPLATE_BOX,
    );
    let k = (f64::from(TEMPLATE_BOX.x) / w).min(f64::from(TEMPLATE_BOX.y) / h);
    let picture = egui::vec2(
        ((w * k) as f32).max(TEMPLATE_BOX_MIN),
        ((h * k) as f32).max(TEMPLATE_BOX_MIN),
    );
    ui.painter().rect_filled(
        egui::Rect::from_center_size(slot.center(), picture),
        egui::CornerRadius::same(1),
        match on {
            true => color::accent_300(),
            false => theme::text::dim(),
        },
    );
    let ink = match on {
        true => color::accent_200(),
        false => theme::text::muted(),
    };
    let left = slot.right() + ui::CARD_COL_GAP;
    let galley = ui.ctx().fonts_mut(|f| {
        let mut job = egui::text::LayoutJob::simple_singleline(
            name.to_owned(),
            egui::FontId::proportional(TEMPLATE_NAME_PT),
            ink,
        );
        job.wrap = egui::text::TextWrapping::truncate_at_width(
            (rect.right() - ui::FIELD_PAD_X - left).max(0.0),
        );
        f.layout_job(job)
    });
    // Placed against the cell's centre so elided and whole names share a baseline.
    let p = ui.painter();
    p.galley(
        egui::pos2(
            left,
            rect.center().y - galley.size().y - TEMPLATE_LINE_GAP / 2.0,
        ),
        galley,
        ink,
    );
    p.text(
        egui::pos2(left, rect.center().y + TEMPLATE_LINE_GAP / 2.0),
        egui::Align2::LEFT_TOP,
        format!("{w} × {h}"),
        egui::FontId::proportional(TEMPLATE_DIMS_PT),
        theme::text::faint(),
    );
    // The name repeats in the tooltip because the longest entry is elided on the cell.
    resp.on_hover_text(format!("{name} — resize this frame to {w} × {h}"))
        .clicked()
}

/// A template's name, and the size under it.
const TEMPLATE_NAME_PT: f32 = ui::SMALL_PT;
/// See [`TEMPLATE_NAME_PT`].
const TEMPLATE_DIMS_PT: f32 = ui::CAPTION_PT;
/// Between a template's two lines.
const TEMPLATE_LINE_GAP: f32 = 2.0;

/// The preset a frame's box is, or `None` for one that matches nothing.
///
/// The comparison is on whole units: a frame dragged to 393.0000001 is the preset.
pub(super) fn preset_named(size: Size) -> Option<&'static str> {
    FRAME_PRESETS.iter().find_map(|(_, entries)| {
        entries
            .iter()
            .find(|(_, w, h)| (size.width - w).abs() < 0.5 && (size.height - h).abs() < 0.5)
            .map(|(name, _, _)| *name)
    })
}

/// What goes between one grid's block and the next, on top of the card's own
/// [`ui::CARD_ROW_GAP`], so two grids read as two blocks. Equal to the stroke
/// list's pitch (`paint_unit`).
const GRID_ROW_GAP: f32 = ui::CARD_ROW_GAP;

/// Where a layer is drawn inside its frame, as the Position card measures it
/// (`MastikApp::inset_placement`): everything `container::with_edge` needs to pin
/// an edge without moving anything.
struct InsetPlacement {
    frame: Size,
    local: Affine,
    bx: Rect,
    kind: NodeKind,
}

impl InsetPlacement {
    /// How far `edge` sits from the frame's matching edge, in the frame's own
    /// local units (the space its insets are in) — what an unpinned field shows,
    /// marked `auto`.
    fn distance(&self, edge: mastik_core::container::Edge) -> f64 {
        use mastik_core::container::Edge as Pin;
        let slot = mastik_core::container::slot_of(self.local, self.bx);
        match edge {
            Pin::Left => slot.x,
            Pin::Top => slot.y,
            Pin::Right => self.frame.width - slot.x - self.bx.width(),
            Pin::Bottom => self.frame.height - slot.y - self.bx.height(),
        }
    }

    /// The frame dimension `edge`'s percentage is a share of: its width for left
    /// and right, its height for top and bottom — CSS's rule.
    fn extent(&self, edge: mastik_core::container::Edge) -> f64 {
        use mastik_core::container::Edge as Pin;
        match edge {
            Pin::Left | Pin::Right => self.frame.width,
            Pin::Top | Pin::Bottom => self.frame.height,
        }
    }
}

/// The inset `insets` holds for `edge`.
fn inset_of(
    insets: &mastik_core::Insets,
    edge: mastik_core::container::Edge,
) -> Option<mastik_core::LengthPct> {
    use mastik_core::container::Edge as Pin;
    match edge {
        Pin::Top => insets.top,
        Pin::Right => insets.right,
        Pin::Bottom => insets.bottom,
        Pin::Left => insets.left,
    }
}

/// Whether `insets` scale a layer with its container: every side pinned by
/// percentage, as the Position card's *Scale* writes them.
fn scales_with_container(insets: &mastik_core::Insets) -> bool {
    [insets.top, insets.right, insets.bottom, insets.left]
        .iter()
        .all(|i| matches!(i, Some(mastik_core::LengthPct::Percent(_))))
}

/// The slot in `insets` that holds `edge`.
fn inset_mut(
    insets: &mut mastik_core::Insets,
    edge: mastik_core::container::Edge,
) -> &mut Option<mastik_core::LengthPct> {
    use mastik_core::container::Edge as Pin;
    match edge {
        Pin::Top => &mut insets.top,
        Pin::Right => &mut insets.right,
        Pin::Bottom => &mut insets.bottom,
        Pin::Left => &mut insets.left,
    }
}

/// A Position field's prefix: CSS's own initial for the inset it edits.
fn inset_label(edge: mastik_core::container::Edge) -> &'static str {
    use mastik_core::container::Edge as Pin;
    match edge {
        Pin::Top => "T",
        Pin::Right => "R",
        Pin::Bottom => "B",
        Pin::Left => "L",
    }
}

/// The Position card's pin diagram: a layer in a field-coloured well and a strut
/// from each of its edges out towards the well's. A pinned strut is solid accent,
/// an unpinned one dashed and faint, brighter under the pointer. Clicking a strut
/// answers its edge.
///
/// Drawn, not a widget per strut: four `interact` rects over one picture, each the
/// whole band between the layer's edge and the well's. A pinned strut between two
/// auto margins (centring) is solid in [`color::MEASURE`]. `held` is whether the
/// left and the top edge are held by default (an axis with no inset outside a
/// layout keeps its offset from the top-left); such a strut is drawn solid.
fn inset_diagram(
    ui: &mut egui::Ui,
    size: egui::Vec2,
    insets: &mastik_core::Insets,
    held: (bool, bool),
) -> Option<mastik_core::container::Edge> {
    use mastik_core::container::Edge as Pin;
    // Struts start 6 in from the well's edge, stop 3 short of the layer's, 2 wide;
    // the layer is 28 × 20.
    const INSET: f32 = 6.0;
    const CLEAR: f32 = 3.0;
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let painter = ui.painter_at(rect);
    ui::well_ground(&painter, rect);
    let layer = egui::Rect::from_center_size(rect.center(), egui::vec2(28.0, 20.0));
    let (fill, edge_colour) = if insets.is_authored() || held.0 || held.1 {
        (
            color::accent().gamma_multiply(0.14),
            color::accent().gamma_multiply(0.7),
        )
    } else {
        (theme::color::text_a(13), theme::color::text_a(64))
    };
    painter.rect_filled(layer, 3.0, fill);
    painter.rect_stroke(
        layer,
        3.0,
        egui::Stroke::new(1.0, edge_colour),
        egui::StrokeKind::Inside,
    );
    let well = rect.shrink(INSET);
    let near = layer.expand(CLEAR);
    let mid = layer.center();
    // Each band reaches from the well's edge to the layer's and a few points
    // either side of the strut, so a target is not a two-point line.
    const REACH: f32 = 5.0;
    let struts = [
        (
            Pin::Left,
            egui::pos2(well.left(), mid.y),
            egui::pos2(near.left(), mid.y),
            egui::Rect::from_min_max(
                egui::pos2(rect.left(), layer.top() - REACH),
                egui::pos2(layer.left(), layer.bottom() + REACH),
            ),
        ),
        (
            Pin::Right,
            egui::pos2(near.right(), mid.y),
            egui::pos2(well.right(), mid.y),
            egui::Rect::from_min_max(
                egui::pos2(layer.right(), layer.top() - REACH),
                egui::pos2(rect.right(), layer.bottom() + REACH),
            ),
        ),
        (
            Pin::Top,
            egui::pos2(mid.x, well.top()),
            egui::pos2(mid.x, near.top()),
            egui::Rect::from_min_max(
                egui::pos2(layer.left() - REACH, rect.top()),
                egui::pos2(layer.right() + REACH, layer.top()),
            ),
        ),
        (
            Pin::Bottom,
            egui::pos2(mid.x, near.bottom()),
            egui::pos2(mid.x, well.bottom()),
            egui::Rect::from_min_max(
                egui::pos2(layer.left() - REACH, layer.bottom()),
                egui::pos2(layer.right() + REACH, rect.bottom()),
            ),
        ),
    ];
    let centred_h = insets.margin_auto.left && insets.margin_auto.right;
    let centred_v = insets.margin_auto.top && insets.margin_auto.bottom;
    let mut clicked = None;
    for (edge, a, b, hit) in struts {
        let id = ui.scope_id().with(("inset-strut", inset_label(edge)));
        let resp = ui.interact(hit, id, egui::Sense::click());
        let pinned = inset_of(insets, edge).is_some();
        let by_default = match edge {
            Pin::Left => held.0,
            Pin::Top => held.1,
            Pin::Right | Pin::Bottom => false,
        };
        let centred = match edge {
            Pin::Left | Pin::Right => centred_h,
            Pin::Top | Pin::Bottom => centred_v,
        };
        let colour = if pinned && centred {
            color::MEASURE
        } else if pinned || by_default {
            color::accent_300()
        } else if resp.hovered() {
            theme::color::text_a(140)
        } else {
            theme::color::text_a(64)
        };
        let stroke = egui::Stroke::new(2.0, colour);
        if pinned || by_default {
            painter.line_segment([a, b], stroke);
        } else {
            painter.add(egui::Shape::dashed_line(&[a, b], stroke, 3.0, 2.0));
        }
        let tip = match (pinned, by_default, edge) {
            (true, _, Pin::Left) => "Unpin the left edge",
            (true, _, Pin::Right) => "Unpin the right edge",
            (true, _, Pin::Top) => "Unpin the top edge",
            (true, _, Pin::Bottom) => "Unpin the bottom edge",
            (false, true, Pin::Left) => {
                "Held at the left by default — click to pin it, or pin the right edge to \
                 follow that instead"
            }
            (false, true, _) => {
                "Held at the top by default — click to pin it, or pin the bottom edge to \
                 follow that instead"
            }
            (false, false, Pin::Left) => "Pin the left edge",
            (false, false, Pin::Right) => "Pin the right edge",
            (false, false, Pin::Top) => "Pin the top edge",
            (false, false, Pin::Bottom) => "Pin the bottom edge",
        };
        if resp.on_hover_text(tip).clicked() {
            clicked = Some(edge);
        }
    }
    clicked
}

/// What the Layout grid panel's `+` does to the frames it is over.
///
/// Two verbs rather than a bool and a grid: one adds to what is there, the other
/// throws it away.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum GridAdd {
    /// Add to whatever each frame already has — the selection agrees.
    Append(LayoutGrid),
    /// Replace every frame's list with this one grid — the selection disagrees.
    Write(LayoutGrid),
}

/// The `+`'s whole decision, as a function of the shared list and nothing else, so
/// a test exercises the rule itself.
///
/// Columns for the first grid, rows for the second, and a colour the frames are not
/// already using. Over a disagreement (`None`) the `+` overrides rather than
/// appends: appending leaves the frames disagreeing with no way out, as Export's
/// `+` knows.
pub(super) fn grid_add(shared: Option<&[LayoutGrid]>) -> GridAdd {
    let seen = shared.unwrap_or(&[]);
    let axis = match seen.iter().any(|g| g.axis == GridAxis::Columns) {
        true => GridAxis::Rows,
        false => GridAxis::Columns,
    };
    let seed = LayoutGrid {
        color: mastik_core::container::grid::next_grid_color(seen),
        ..LayoutGrid::new(axis)
    };
    match shared {
        Some(_) => GridAdd::Append(seed),
        None => GridAdd::Write(seed),
    }
}

/// What one grid's controls decided this frame.
#[derive(Default)]
struct GridRowOut {
    /// The grid as it should be committed, or `None` for "nothing settled".
    set: Option<LayoutGrid>,
    remove: bool,
    /// An instance's overridden grid asked for its main's back.
    reset: bool,
}

/// The inputs [`grid_step`] decides from.
///
/// A near-copy of `panels::export`'s `ScrubInput`, deliberately unshared.
struct GridScrub {
    cancelled: bool,
    dragged: bool,
    /// A field holds the keyboard: a typed number waits for the focus to go.
    focused: bool,
    /// `Escape` gave the focus up, which abandons what was typed.
    escaped: bool,
    changed: bool,
    was_held: bool,
}

/// What the frame should do about a grid's numeric fields.
#[derive(Clone, Copy, Debug, PartialEq)]
enum GridStep {
    /// Keep the value in `MastikApp::grid_scrub`; commit nothing.
    Hold,
    /// The edit is finished — commit this, once.
    Commit(LayoutGrid),
    Nothing,
}

/// The grid fields' whole decision, as `panels::export`'s `scrub_step` is.
///
/// The cancel is answered first: egui may still report that frame's motion as
/// `changed()`. A drag holds and never commits, since `cancel_gesture` undoes a
/// scrub by dropping what holds it. A typed number holds too, while its field has
/// the focus, so one edit is one step and `Escape` takes it back. The release is
/// recognised by the buffer, not `drag_stopped()` or `lost_focus()`, which are not
/// reported on every path out.
fn grid_step(input: GridScrub, value: LayoutGrid, current: LayoutGrid) -> GridStep {
    if input.cancelled || input.escaped {
        return GridStep::Nothing;
    }
    if input.dragged || (input.focused && (input.changed || input.was_held)) {
        return GridStep::Hold;
    }
    if input.was_held || input.changed {
        return match value == current {
            true => GridStep::Nothing,
            false => GridStep::Commit(value),
        };
    }
    GridStep::Nothing
}

/// The glyph a grid's axis switch shows: the dashboard's grid/list pair, the same
/// distinction.
fn axis_glyph(axis: GridAxis) -> &'static str {
    match axis {
        GridAxis::Columns => icon::COLUMNS,
        GridAxis::Rows => icon::ROWS,
    }
}

/// The glyph an alignment shows, per axis, because an edge is named differently on
/// each axis. The align glyphs are the Align panel's; *Stretch* takes out-arrows.
fn align_glyph(align: GridAlign, axis: GridAxis) -> &'static str {
    match (align, axis) {
        (GridAlign::Stretch, GridAxis::Columns) => icon::ARROWS_OUT_LINE_HORIZONTAL,
        (GridAlign::Stretch, GridAxis::Rows) => icon::ARROWS_OUT_LINE_VERTICAL,
        (GridAlign::Start, GridAxis::Columns) => icon::ALIGN_LEFT,
        (GridAlign::Start, GridAxis::Rows) => icon::ALIGN_TOP,
        (GridAlign::Center, GridAxis::Columns) => icon::ALIGN_CENTER_HORIZONTAL,
        (GridAlign::Center, GridAxis::Rows) => icon::ALIGN_CENTER_VERTICAL,
        (GridAlign::End, GridAxis::Columns) => icon::ALIGN_RIGHT,
        (GridAlign::End, GridAxis::Rows) => icon::ALIGN_BOTTOM,
    }
}

/// A layout grid's axis in words, for its ghost row: *Columns · 12*.
fn grid_axis_word(axis: GridAxis) -> &'static str {
    match axis {
        GridAxis::Columns => "Columns",
        GridAxis::Rows => "Rows",
    }
}

/// [`ui::segment_glyph`] at 13pt, for the layout grid rows' cells, in its ink.
fn grid_glyph(painter: &egui::Painter, rect: egui::Rect, glyph: &'static str, on: bool) {
    painter.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(13.0),
        ui::segment_ink(on),
    );
}

/// The two rules the Frame templates panel and the layout-grid rows are made of, checked without drawing.
#[cfg(test)]
mod frame_grid_tests {
    use super::*;

    /// Every template resolves to its own name, and a size that is nobody's resolves to nothing.
    #[test]
    fn every_preset_names_itself_and_anything_else_is_custom() {
        for (_, entries) in FRAME_PRESETS {
            for (name, w, h) in *entries {
                assert_eq!(
                    preset_named(Size::new(*w, *h)),
                    Some(*name),
                    "{name} does not answer to its own size"
                );
            }
        }
        assert_eq!(preset_named(Size::new(123.0, 456.0)), None);
        // A preset turned on its side is not that preset (either order would collide Full HD
        // and Story).
        assert_eq!(preset_named(Size::new(874.0, 402.0)), None);
        // The tolerance is small: a handle-dragged 402.2 is still an iPhone, a 403 is not.
        assert_eq!(preset_named(Size::new(402.2, 874.0)), Some("iPhone 18 Pro"));
        assert_eq!(preset_named(Size::new(403.0, 874.0)), None);
    }

    /// The grid scrub's state machine. The cancel case is asserted with `changed` set: egui can
    /// still report that frame's motion when a right-click lands.
    /// flip: `grid_step` ignoring `focused` → fails at "a typed digit holds".
    #[test]
    fn a_grid_scrub_holds_while_dragged_commits_once_and_obeys_a_cancel() {
        let base = LayoutGrid::new(GridAxis::Columns);
        let moved = LayoutGrid { count: 7, ..base };
        let input = |cancelled, dragged, changed, was_held| GridScrub {
            cancelled,
            dragged,
            focused: false,
            escaped: false,
            changed,
            was_held,
        };
        let typing = |changed, was_held| GridScrub {
            focused: true,
            ..input(false, false, changed, was_held)
        };
        assert_eq!(
            grid_step(typing(true, false), moved, base),
            GridStep::Hold,
            "a typed digit holds while its field has the focus"
        );
        assert_eq!(
            grid_step(
                GridScrub {
                    escaped: true,
                    ..input(false, false, false, true)
                },
                moved,
                base
            ),
            GridStep::Nothing,
            "Escape abandons what was typed"
        );

        assert_eq!(
            grid_step(input(true, false, true, true), moved, base),
            GridStep::Nothing,
            "a cancelled frame commits nothing, even carrying a change"
        );
        assert_eq!(
            grid_step(input(false, true, true, false), moved, base),
            GridStep::Hold,
            "a live drag holds"
        );
        assert_eq!(
            grid_step(input(false, false, false, true), moved, base),
            GridStep::Commit(moved),
            "and the release is recognised by the buffer, not by a drag-stopped flag"
        );
        assert_eq!(
            grid_step(input(false, false, true, false), moved, base),
            GridStep::Commit(moved),
            "a number changed with no field holding the focus commits at once"
        );
        assert_eq!(
            grid_step(input(false, false, true, true), base, base),
            GridStep::Nothing,
            "a scrub that ended where it started is not an edit"
        );
    }

    /// The alignment glyphs are distinct within an axis, so the four-cell strip reads without
    /// labels; they are not required to differ across axes (*Stretch* is the same arrows turned).
    #[test]
    fn each_axis_gets_four_distinct_alignment_glyphs() {
        for axis in GridAxis::ALL {
            let glyphs: Vec<&str> = GridAlign::ALL
                .iter()
                .map(|a| align_glyph(*a, axis))
                .collect();
            for (i, g) in glyphs.iter().enumerate() {
                assert!(
                    !glyphs[i + 1..].contains(g),
                    "{:?} reuses a glyph on {axis:?}: {glyphs:?}",
                    GridAlign::ALL[i]
                );
            }
        }
        assert_ne!(
            axis_glyph(GridAxis::Columns),
            axis_glyph(GridAxis::Rows),
            "the axis switch's two cells must differ"
        );
    }
}

/// `TEMPLATE_BOX_MIN`, the floor that keeps an extreme template a picture rather than a hairline.
/// A resting cell paints one `rect_filled`, the fitted picture.
#[cfg(test)]
mod template_cell_tests {
    use super::*;

    /// The picture a template of `w` × `h` is drawn as, in points.
    fn picture(w: f64, h: f64) -> egui::Vec2 {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(280.0, 200.0),
                )),
                ..Default::default()
            },
            |ui| {
                super::template_cell(ui, 240.0, "Probe", w, h, false);
            },
        );
        let rects: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.stroke.width == 0.0 => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(
            rects.len(),
            1,
            "a resting cell paints exactly one filled rect and it is the picture, \
             got {rects:?}"
        );
        rects[0].size()
    }

    /// An ordinary template (16:9) is fitted honestly; a 40:1 strip and a 1:40 tower stop at the floor of 5.
    ///
    /// flip: removing both `.max(TEMPLATE_BOX_MIN)` calls → fails at the strip's height (`0.5` against `5.0`).
    #[test]
    fn an_extreme_template_is_clamped_to_a_picture_rather_than_a_hairline() {
        let ordinary = picture(1600.0, 900.0);
        assert_eq!(
            (ordinary.x, ordinary.y),
            (20.0, 11.25),
            "the control: a 16:9 template is width-bound and needs no floor"
        );

        let strip = picture(40.0, 1.0);
        assert_eq!(
            (strip.x, strip.y),
            (20.0, 5.0),
            "a 40:1 strip fits to 0.5 tall and is held at the floor"
        );

        let tower = picture(1.0, 40.0);
        assert_eq!(
            (tower.x, tower.y),
            (5.0, 28.0),
            "and a 1:40 tower the same way on the other axis"
        );
    }
}

/// The Position card, driven through the app's own methods on a headless app. The fixture is a
/// 300×200 frame holding a 100×50 rect at (40, 30); assertions are on where the rect is drawn.
#[cfg(test)]
mod inset_card_tests {
    use super::*;
    use mastik_core::container::Edge as Pin;
    use mastik_core::kurbo::Rect as KRect;

    fn app_with_pinnable() -> (MastikApp, NodeId, NodeId) {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let root = ids.mint();
        let (frame, rect) = (ids.mint(), ids.mint());
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(300.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: rect,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(100.0, 50.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((40.0, 30.0))),
                name: None,
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![rect]);
        (app, frame, rect)
    }

    fn drawn(app: &MastikApp, id: NodeId) -> KRect {
        app.session.resolved.world_bounds(id).expect("measured")
    }

    fn resize_frame(app: &mut MastikApp, frame: NodeId, w: f64) {
        app.session.commit(Transaction(vec![Operation::SetGeometry {
            id: frame,
            geometry: GeometryPatch::Size(Size::new(w, 200.0)),
        }]));
    }

    fn create_rect(id: NodeId, parent: NodeId, index: usize, w: f64, at: (f64, f64)) -> Operation {
        Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        }
    }

    /// Typing an inset into an in-flow item leaves its other axis where it is drawn (`b` is stored at y 120, laid at y 0).
    ///
    /// flip: dropping `baked_placement` in `typed_inset_ops` → fails at "y kept" (120 against 0).
    #[test]
    fn a_typed_inset_on_an_in_flow_item_keeps_its_other_axis() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(7);
        let (root, frame, a, b) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            create_rect(a, frame, 0, 40.0, (0.0, 0.0)),
            create_rect(b, frame, 1, 60.0, (250.0, 120.0)),
            Operation::SetDisplay {
                id: frame,
                display: Some(mastik_core::container::Display::Flex(
                    mastik_core::container::Flex {
                        align_items: mastik_core::container::AlignItems::Start,
                        ..Default::default()
                    },
                )),
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        assert_eq!(drawn(&app, b).origin(), (40.0, 0.0).into(), "the fixture");
        let ops = app.typed_inset_ops(&[b], Pin::Left, mastik_core::LengthPct::Px(100.0));
        app.session.commit(Transaction(ops));
        assert_eq!(drawn(&app, b).x0, 100.0, "x as typed");
        assert_eq!(drawn(&app, b).y0, 0.0, "y kept");
    }

    /// The unit suffix over several layers converts each one's own distance and pins nothing.
    ///
    /// flip: writing the anchor's converted value to every subject → fails at "B stays" (x0 40 against 100).
    #[test]
    fn a_unit_switch_over_several_layers_converts_each_and_pins_nothing() {
        use mastik_core::LengthPct;
        for b_pinned in [true, false] {
            let (mut app, frame, a) = app_with_pinnable();
            let b = app.session.ids.mint();
            assert!(app.session.commit(Transaction(vec![create_rect(
                b,
                frame,
                1,
                50.0,
                (100.0, 100.0)
            )])));
            app.toggle_pin(&[a], Pin::Left, true);
            if b_pinned {
                app.toggle_pin(&[b], Pin::Left, true);
            }
            let (a0, b0) = (drawn(&app, a), drawn(&app, b));
            let ops = app.inset_flip_ops(&[a, b], Pin::Left, true);
            app.session.commit(Transaction(ops));
            let near =
                |r: KRect, s: KRect| (r.x0 - s.x0).abs() < 1e-9 && (r.x1 - s.x1).abs() < 1e-9;
            assert!(near(drawn(&app, a), a0), "A stays: {:?}", drawn(&app, a));
            assert!(near(drawn(&app, b), b0), "B stays: {:?}", drawn(&app, b));
            let left = |id| app.session.doc.get(id).unwrap().insets().left;
            assert!(
                matches!(left(a), Some(LengthPct::Percent(p)) if (p - 40.0 / 3.0).abs() < 1e-3)
            );
            if b_pinned {
                assert!(
                    matches!(left(b), Some(LengthPct::Percent(p)) if (p - 100.0 / 3.0).abs() < 1e-3),
                    "B converted at its own distance: {:?}",
                    left(b)
                );
            } else {
                assert_eq!(left(b), None, "an unpinned B is not pinned");
            }
        }
    }

    /// A pin keeps the layer where it is, then holds it to its edge when the frame is resized.
    #[test]
    fn a_pin_never_moves_the_layer_and_holds_it_through_a_frame_resize() {
        let (mut app, frame, rect) = app_with_pinnable();
        let before = drawn(&app, rect);
        app.toggle_pin(&[rect], Pin::Right, true);
        assert_eq!(drawn(&app, rect), before, "pinning moved it");
        assert_eq!(
            app.session.doc.get(rect).unwrap().insets().right,
            Some(mastik_core::LengthPct::Px(160.0)),
            "300 - 40 - 100"
        );
        resize_frame(&mut app, frame, 500.0);
        assert_eq!(
            drawn(&app, rect).x0,
            240.0,
            "and it followed the right edge"
        );
    }

    /// Unpinning after the frame has moved a pinned layer leaves it where it is drawn.
    ///
    /// flip: dropping `baked_placement` from `toggle_pin` → fails at the first assertion (40 against 240).
    #[test]
    fn unpinning_after_a_frame_resize_leaves_the_layer_where_it_is_drawn() {
        let (mut app, frame, rect) = app_with_pinnable();
        app.toggle_pin(&[rect], Pin::Right, true);
        resize_frame(&mut app, frame, 500.0);
        let pinned_at = drawn(&app, rect);
        app.toggle_pin(&[rect], Pin::Right, false);
        assert_eq!(drawn(&app, rect), pinned_at, "unpinning moved it");
        assert!(app.session.doc.get(rect).unwrap().insets().is_unset());
        app.session.undo();
        assert_eq!(
            app.session.doc.get(rect).unwrap().insets().right,
            Some(mastik_core::LengthPct::Px(160.0)),
            "and one undo brings the pin back"
        );
    }

    /// Unpinning one side of a stretch keeps the size the layer is drawn at.
    ///
    /// flip: removing `baked_placement` from `toggle_pin` → fails at the width assertion (100 against 300).
    #[test]
    fn unpinning_one_side_of_a_stretch_keeps_the_stretched_size() {
        let (mut app, frame, rect) = app_with_pinnable();
        app.toggle_pin(&[rect], Pin::Left, true);
        app.toggle_pin(&[rect], Pin::Right, true);
        resize_frame(&mut app, frame, 500.0);
        assert_eq!(drawn(&app, rect).width(), 300.0, "stretched by the frame");
        app.toggle_pin(&[rect], Pin::Right, false);
        assert_eq!(
            drawn(&app, rect).width(),
            300.0,
            "and still 300 wide with one side let go"
        );
    }

    /// The fixture's rect moved into a plain group in the frame, the group
    /// selected; the group.
    fn group_in_pinnable(app: &mut MastikApp, frame: NodeId, rect: NodeId) -> NodeId {
        let g = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: g,
                parent: frame,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::Reparent {
                id: rect,
                new_parent: g,
                index: 0,
            },
        ])));
        app.session.selection.set(vec![g]);
        g
    }

    /// *Scale* on a plain group in a hugging flex row moves nothing: the group
    /// leaves the flow, the row hugs what is left, and the group's insets are
    /// derived again against that, by its contents' box.
    /// flip: `kept_in_place` without its group arm → the rect jumps, failing
    /// at "scaling moved it".
    #[test]
    fn scale_on_a_group_in_a_hugging_row_moves_nothing() {
        use mastik_core::container::{Dimension, Display, Flex};
        let (mut app, frame, rect) = app_with_pinnable();
        let lead = app.session.ids.mint();
        let mut item = *app.session.doc.get(frame).unwrap().item();
        item.width = Dimension::FitContent;
        assert!(app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: lead,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 20.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetDisplay {
                id: frame,
                display: Some(Display::Flex(Flex {
                    padding: [10.0; 4],
                    column_gap: 10.0,
                    ..Default::default()
                })),
            },
            Operation::SetLayoutItem { id: frame, item },
        ])));
        let g = group_in_pinnable(&mut app, frame, rect);
        assert!(
            mastik_core::build::is_flex_item(&app.session.doc, g),
            "the fixture: the group is in the row"
        );
        let before = drawn(&app, rect);
        app.toggle_scale(&[g], true);
        assert_eq!(drawn(&app, rect), before, "scaling moved it");
    }

    /// *Scale* pins a plain group by percentages on every side without moving
    /// it, and its contents then scale with the frame; *Stop scaling* on the
    /// stretched group leaves them as drawn.
    /// flip: `inset_subjects` refusing a plain group → fails at "the card
    /// offers the group"; `baked_placement` without its contents → fails at
    /// "stopping moved it".
    #[test]
    fn scale_pins_a_group_by_percentages_and_stopping_moves_nothing() {
        let (mut app, frame, rect) = app_with_pinnable();
        let g = group_in_pinnable(&mut app, frame, rect);
        assert_eq!(app.inset_subjects(), vec![g], "the card offers the group");
        let before = drawn(&app, rect);
        app.toggle_scale(&[g], true);
        assert_eq!(drawn(&app, rect), before, "scaling moved it");
        let pins = *app.session.doc.get(g).unwrap().insets();
        assert!(scales_with_container(&pins), "{pins:?}");
        resize_frame(&mut app, frame, 600.0);
        assert_eq!(
            drawn(&app, rect),
            KRect::new(80.0, 30.0, 280.0, 80.0),
            "the rect scales across with the frame"
        );
        let stretched = drawn(&app, rect);
        app.toggle_scale(&[g], false);
        assert_eq!(drawn(&app, rect), stretched, "stopping moved it");
        assert!(app.session.doc.get(g).unwrap().insets().is_unset());
    }

    /// Centring keeps the layer where it is, then follows the frame by half of every change (`margin: auto`).
    #[test]
    fn centring_keeps_the_layer_put_and_follows_the_frame_by_half() {
        let (mut app, frame, rect) = app_with_pinnable();
        let before = drawn(&app, rect);
        app.toggle_centre(&[rect], true, true);
        assert_eq!(drawn(&app, rect), before, "centring moved it");
        let insets = *app.session.doc.get(rect).unwrap().insets();
        assert!(insets.margin_auto.left && insets.margin_auto.right);
        resize_frame(&mut app, frame, 500.0);
        assert_eq!(drawn(&app, rect).x0, 140.0, "40 plus half of 200");
        app.toggle_centre(&[rect], true, false);
        assert!(
            app.session
                .doc
                .get(rect)
                .unwrap()
                .insets()
                .margin_auto
                .is_none(),
            "and switching it off takes the margins away"
        );
    }

    /// The card is offered to a frame's own layers and not to a top-level frame, and draws without panicking.
    #[test]
    fn the_card_is_offered_to_a_frames_own_layers_only() {
        let (mut app, frame, rect) = app_with_pinnable();
        assert_eq!(app.inset_subjects(), vec![rect]);
        app.session.selection.set(vec![frame]);
        assert!(
            app.inset_subjects().is_empty(),
            "a top-level frame is not inside one"
        );

        app.session.selection.set(vec![rect]);
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(240.0);
            app.inspector_insets(ui);
        });
    }

    /// How tall the Position card draws for the current selection; 0 when it is not drawn.
    fn card_height(app: &mut MastikApp) -> f32 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut h = 0.0;
        let _ = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(240.0);
            let top = ui.cursor().top();
            app.inspector_insets(ui);
            h = ui.cursor().top() - top;
        });
        h
    }

    /// A layer inside a plain group, and one outside any frame, get the card
    /// disabled under the reason; a top-level frame gets none.
    /// flip: `inspector_insets` returning when there are no subjects → fails at
    /// "the card is drawn for a layer in a group".
    #[test]
    fn a_layer_the_card_cannot_pin_gets_it_disabled_with_the_reason() {
        let (mut app, frame, rect) = app_with_pinnable();
        let g = group_in_pinnable(&mut app, frame, rect);
        app.session.selection.set(vec![rect]);
        assert!(app.inset_subjects().is_empty(), "the rect is the group's");
        // An unpinned group places its layer; a pinned one scales it.
        // flip: `inset_inert_reason` ignoring the group's insets → fails at
        // "unpinned".
        let why = app.inset_inert_reason().unwrap_or_default();
        assert!(why.starts_with("Placed by its group"), "unpinned: {why}");
        assert!(
            card_height(&mut app) > 0.0,
            "the card is drawn for a layer in a group"
        );

        app.session.selection.set(vec![g]);
        assert_eq!(app.inset_subjects(), vec![g], "the group itself is pinned");
        app.toggle_scale(&[g], true);
        app.session.selection.set(vec![rect]);
        let why = app.inset_inert_reason().unwrap_or_default();
        assert!(why.starts_with("Scales with its group"), "pinned: {why}");
        app.toggle_scale(&[g], false);
        app.session.selection.set(vec![g]);

        app.session.selection.set(vec![frame]);
        assert_eq!(app.inset_inert_reason(), None, "a top-level frame");
        assert_eq!(card_height(&mut app), 0.0, "and no card for it");

        let page = app.session.doc.get(frame).unwrap().parent().unwrap();
        assert!(app.session.commit(Transaction(vec![Operation::Reparent {
            id: g,
            new_parent: page,
            index: 0,
        }])));
        for id in [g, rect] {
            app.session.selection.set(vec![id]);
            assert_eq!(
                app.inset_inert_reason().as_deref(),
                Some("Not inside a frame, so there is nothing to pin it to."),
                "outside a frame"
            );
        }
    }

    /// Two layers scaled or centred together light the button, though their
    /// percentages differ; one of the two centred lights nothing.
    /// flip: `inset_buttons_lit` reading the first subject's insets for the
    /// centre buttons → fails at "one centred of two"; *Scale* lit only when
    /// the insets are equal → fails at "both scaled".
    #[test]
    fn several_layers_light_a_button_only_when_every_one_is_in_its_state() {
        let (mut app, frame, rect) = app_with_pinnable();
        let other = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: other,
            parent: frame,
            index: 1,
            kind: NodeKind::Rect {
                size: Size::new(30.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((150.0, 120.0))),
            name: None,
        }])));
        let both = [rect, other];
        app.session.selection.set(both.to_vec());
        assert_eq!(app.inset_subjects(), both.to_vec(), "the fixture");
        assert_eq!(app.inset_buttons_lit(&both), [false; 3], "nothing pinned");

        app.toggle_centre(&both[..1], true, true);
        assert_eq!(
            app.inset_buttons_lit(&both),
            [false; 3],
            "one centred of two"
        );

        app.toggle_scale(&both, true);
        let pins = |id| *app.session.doc.get(id).unwrap().insets();
        assert_ne!(pins(rect), pins(other), "their percentages differ");
        assert_eq!(
            app.inset_buttons_lit(&both),
            [false, false, true],
            "both scaled"
        );

        app.toggle_centre(&both, false, true);
        assert!(app.inset_buttons_lit(&both)[1], "both centred vertically");
    }

    /// The card is offered to a child of a group with a layout and pins it against the group's box.
    ///
    /// flip: deleting `inset_subjects`' group arm → fails at the first assertion; `inset_placement`'s → fails at "the top is pinned where it is".
    #[test]
    fn a_laid_groups_child_gets_the_card_and_pins_against_the_groups_box() {
        use mastik_core::container::{Display, Flex};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xAB);
        let root = ids.mint();
        let (group, item, pinned) = (ids.mint(), ids.mint(), ids.mint());
        let rect = |id, index, w, at: (f64, f64)| Operation::CreateNode {
            id,
            parent: group,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((50.0, 50.0))),
                name: None,
            },
            rect(item, 0, 60.0, (0.0, 0.0)),
            rect(pinned, 1, 40.0, (0.0, 15.0)),
            Operation::SetDisplay {
                id: group,
                display: Some(Display::Flex(Flex {
                    padding: [20.0; 4],
                    ..Default::default()
                })),
            },
            Operation::SetInsets {
                id: pinned,
                insets: mastik_core::Insets {
                    right: Some(mastik_core::LengthPct::Px(0.0)),
                    ..Default::default()
                },
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![pinned]);
        assert_eq!(app.inset_subjects(), vec![pinned]);
        let before = drawn(&app, pinned);
        assert_eq!(
            before,
            KRect::new(110.0, 65.0, 150.0, 95.0),
            "the fixture: right 0 in a 100-wide box, y 15 from its transform"
        );

        app.toggle_pin(&[pinned], Pin::Top, true);
        assert_eq!(drawn(&app, pinned), before, "pinning moved it");
        assert_eq!(
            app.session.doc.get(pinned).unwrap().insets().top,
            Some(mastik_core::LengthPct::Px(15.0)),
            "the top is pinned where it is"
        );

        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_max_width(284.0);
            app.inspector_insets(ui);
        });
        // A pin takes the layer out of the flow, so the header says Absolute.
        assert!(
            out.shapes.iter().any(|cs| matches!(
                &cs.shape,
                egui::epaint::Shape::Text(t) if t.galley.text() == "Absolute"
            )),
            "the badge, in a container with a layout"
        );
    }

    /// Pinning an item out of a hugging container never moves it: the inset is measured against the group's future box (−20, not 20).
    ///
    /// flip: `toggle_pin` committing its ops without `MastikApp::kept_in_place` → fails at "pinning moved it" (x 90 against 130).
    #[test]
    fn pinning_out_of_a_hugging_container_leaves_the_item_where_it_is() {
        use mastik_core::container::{Display, Flex};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xAD);
        let root = ids.mint();
        let (group, first, second) = (ids.mint(), ids.mint(), ids.mint());
        let rect = |id, index, w| Operation::CreateNode {
            id,
            parent: group,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        };
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((50.0, 50.0))),
                name: None,
            },
            rect(first, 0, 60.0),
            rect(second, 1, 40.0),
            Operation::SetDisplay {
                id: group,
                display: Some(Display::Flex(Flex {
                    padding: [20.0; 4],
                    ..Default::default()
                })),
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        assert_eq!(drawn(&app, group).width(), 140.0, "the fixture hugs");
        let before = drawn(&app, second);
        assert_eq!(before.x0, 130.0, "and lays the second item at 50 + 20 + 60");

        app.toggle_pin(&[second], Pin::Right, true);
        assert_eq!(
            drawn(&app, group).width(),
            100.0,
            "the group shrank without it"
        );
        assert_eq!(drawn(&app, second), before, "pinning moved it");
        assert_eq!(
            app.session.doc.get(second).unwrap().insets().right,
            Some(mastik_core::LengthPct::Px(-20.0)),
            "measured against the box the group has now"
        );
    }

    /// Centring an item out of a hugging container never moves it either (the pinning test's group).
    ///
    /// flip: `toggle_centre` committing without `kept_in_place` → fails at "centring moved it".
    #[test]
    fn centring_out_of_a_hugging_container_leaves_the_item_where_it_is() {
        use mastik_core::container::{Display, Flex};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xB0);
        let root = ids.mint();
        let (group, first, second) = (ids.mint(), ids.mint(), ids.mint());
        let rect = |id, index, w| Operation::CreateNode {
            id,
            parent: group,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::IDENTITY),
            name: None,
        };
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((50.0, 50.0))),
                name: None,
            },
            rect(first, 0, 60.0),
            rect(second, 1, 40.0),
            Operation::SetDisplay {
                id: group,
                display: Some(Display::Flex(Flex {
                    padding: [20.0; 4],
                    ..Default::default()
                })),
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        let before = drawn(&app, second);
        assert_eq!(before.x0, 130.0, "the fixture");

        app.toggle_centre(&[second], true, true);
        assert_eq!(drawn(&app, group).width(), 100.0, "the group shrank");
        assert_eq!(drawn(&app, second), before, "centring moved it");
        let insets = *app.session.doc.get(second).unwrap().insets();
        assert!(
            insets.margin_auto.left && insets.margin_auto.right,
            "and it is centred the CSS way"
        );
    }

    /// The card layout: the diagram spanning the two field rows, four fields beside it, all
    /// three columns one width so they stand over the buttons,
    /// `auto` on unpinned fields, the top held at its distance, no Absolute badge in a plain frame.
    ///
    /// flip: the `auto` formatter off, or the top never held → fails at "left and bottom, unpinned"; the badge's `laid` dropped → fails at "no badge in a plain frame".
    #[test]
    fn unpinned_edges_read_auto_and_a_plain_frame_has_no_badge() {
        let (mut app, _frame, rect) = app_with_pinnable();
        app.toggle_pin(&[rect], Pin::Right, true);
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        for _ in 0..3 {
            out = ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(284.0);
                app.inspector_insets(ui);
            });
        }
        let texts: Vec<(String, egui::Rect)> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect();
        let grounds: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Rect(r) if r.fill == color::field() => Some(r.rect),
                _ => None,
            })
            .collect();
        let well = *grounds
            .iter()
            .find(|r| r.height() == 2.0 * ui::CONTROL_H + ui::CARD_ROW_GAP)
            .expect("the diagram's well");
        let fields: Vec<egui::Rect> = grounds
            .iter()
            .copied()
            // Beside the well: the second centre button is also a 28-tall ground.
            .filter(|r| {
                r.height() == ui::CONTROL_H && r.left() > well.right() && r.top() < well.bottom()
            })
            .collect();
        assert_eq!(
            fields.len(),
            4,
            "four fields beside the diagram: {fields:?}"
        );
        let top = fields.iter().map(|r| r.top()).fold(f32::MAX, f32::min);
        let bottom = fields.iter().map(|r| r.bottom()).fold(f32::MIN, f32::max);
        assert_eq!(
            (well.top(), well.bottom()),
            (top, bottom),
            "spanning both rows"
        );
        let mut columns: Vec<(f32, f32)> = std::iter::once(&well)
            .chain(fields.iter().filter(|r| r.top() == top))
            .map(|r| (r.left(), r.right()))
            .collect();
        columns.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut below: Vec<(f32, f32)> = grounds
            .iter()
            .filter(|r| r.height() == ui::CONTROL_H && r.top() > well.bottom())
            .map(|r| (r.left(), r.right()))
            .collect();
        below.sort_by(|a, b| a.0.total_cmp(&b.0));
        assert!(!below.is_empty(), "a button ground below the diagram");
        for b in &below {
            assert!(
                columns
                    .iter()
                    .any(|c| (c.0 - b.0).abs() < 0.01 && (c.1 - b.1).abs() < 0.01),
                "each button under a column: {b:?} in {columns:?}"
            );
        }
        let word = |w: &str| texts.iter().filter(|(t, _)| t == w).count();
        assert_eq!(word("auto"), 2, "left and bottom, unpinned");
        assert_eq!(
            word("30"),
            1,
            "the top, held by default at its distance (§15 D891)"
        );
        assert_eq!(
            (word("160"), word("px")),
            (1, 1),
            "the pinned right, 300 - 40 - 100"
        );
        assert_eq!(
            word("Absolute"),
            0,
            "no badge in a plain frame, where everything is absolute (§15 D891)"
        );
    }

    /// A point where nothing in the card is drawn; a click here takes focus away from a field.
    const AWAY: egui::Pos2 = egui::pos2(5.0, 850.0);

    /// One frame of the Position card at the inspector column's 284, with `events`; every text run painted, with its rect.
    fn card_frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        time: &mut f64,
        events: Vec<egui::Event>,
    ) -> Vec<(String, egui::Rect)> {
        *time += 0.1;
        let out = ctx.run_ui(
            egui::RawInput {
                time: Some(*time),
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(400.0, 900.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                ui.set_max_width(284.0);
                app.inspector_insets(ui);
            },
        );
        out.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect()
    }

    /// A press and a release at `at`, and a frame after for focus to settle.
    fn click_card(ctx: &egui::Context, app: &mut MastikApp, time: &mut f64, at: egui::Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        card_frame(ctx, app, time, vec![egui::Event::PointerMoved(at)]);
        card_frame(ctx, app, time, vec![button(true)]);
        card_frame(ctx, app, time, vec![button(false)]);
        card_frame(ctx, app, time, Vec::new());
    }

    /// The centre of the run reading `text` in the field whose prefix is `label`:
    /// on the prefix's row and right of it, the nearest such.
    fn in_field(runs: &[(String, egui::Rect)], label: &str, text: &str) -> egui::Pos2 {
        let prefix = runs
            .iter()
            .find(|(t, _)| t == label)
            .unwrap_or_else(|| panic!("no {label:?} prefix in {runs:?}"))
            .1;
        runs.iter()
            .filter(|(t, r)| {
                t == text
                    && (r.center().y - prefix.center().y).abs() < 3.0
                    && r.left() > prefix.right()
            })
            .min_by(|a, b| a.1.left().total_cmp(&b.1.left()))
            .unwrap_or_else(|| panic!("no {text:?} in the {label} field: {runs:?}"))
            .1
            .center()
    }

    /// An inset field only clicked through pins nothing (`inset_field`'s guard `set.is_none() && v == shown`).
    /// Each click is asserted to have focused the field, or a miss would pass with the guard gone.
    ///
    /// flip: guard made `false && set.is_none() && v == shown` → fails at "a click through R pinned nothing" (`right: Some(Px(160.0))`).
    #[test]
    fn clicking_through_an_unpinned_inset_field_pins_nothing() {
        let (mut app, _frame, rect) = app_with_pinnable();
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut time = 0.0;
        let before = drawn(&app, rect);
        let depth = app.session.history.undo_depth();
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs = card_frame(&ctx, &mut app, &mut time, Vec::new());
        }
        for (label, shown) in [("R", "auto"), ("L", "40")] {
            let at = in_field(&runs, label, shown);
            click_card(&ctx, &mut app, &mut time, at);
            assert!(
                ctx.memory(|m| m.focused()).is_some(),
                "the fixture: clicking {label} focused it"
            );
            click_card(&ctx, &mut app, &mut time, AWAY);
            assert!(
                ctx.memory(|m| m.focused()).is_none(),
                "the fixture: clicking away let {label} go"
            );
            let insets = *app.session.doc.get(rect).unwrap().insets();
            assert!(
                insets.is_unset(),
                "a click through {label} pinned nothing: {insets:?}"
            );
            assert_eq!(app.session.history.undo_depth(), depth, "and left no step");
            assert_eq!(drawn(&app, rect), before, "and moved nothing");
            runs = card_frame(&ctx, &mut app, &mut time, Vec::new());
        }
    }

    /// A number typed into an unpinned inset field pins it in one step, and the unit suffix then converts it in place.
    ///
    /// flip: guard cut to `set.is_none()` → fails at "typed into R"; the suffix arm made `if false && flip && …` → fails at "the suffix converted R".
    #[test]
    fn a_typed_inset_pins_it_and_its_unit_suffix_converts_it() {
        use mastik_core::LengthPct;
        let (mut app, _frame, rect) = app_with_pinnable();
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut time = 0.0;
        let depth = app.session.history.undo_depth();
        let mut runs = Vec::new();
        for _ in 0..3 {
            runs = card_frame(&ctx, &mut app, &mut time, Vec::new());
        }
        click_card(&ctx, &mut app, &mut time, in_field(&runs, "R", "auto"));
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "the fixture: clicking R focused it"
        );
        for ch in "20".chars() {
            card_frame(
                &ctx,
                &mut app,
                &mut time,
                vec![egui::Event::Text(ch.into())],
            );
        }
        click_card(&ctx, &mut app, &mut time, AWAY);
        let right = |app: &MastikApp| app.session.doc.get(rect).unwrap().insets().right;
        assert_eq!(right(&app), Some(LengthPct::Px(20.0)), "typed into R");
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        let pinned = drawn(&app, rect);
        assert_eq!(pinned.x0, 180.0, "and placed by it");

        for _ in 0..3 {
            runs = card_frame(&ctx, &mut app, &mut time, Vec::new());
        }
        click_card(&ctx, &mut app, &mut time, in_field(&runs, "R", "px"));
        assert!(
            matches!(right(&app), Some(LengthPct::Percent(p)) if (p - 20.0 / 3.0).abs() < 1e-9),
            "the suffix converted R: {:?}",
            right(&app)
        );
        assert_eq!(
            app.session.history.undo_depth(),
            depth + 2,
            "in one step of its own"
        );
        let after = drawn(&app, rect);
        assert!(
            (after.x0 - pinned.x0).abs() < 1e-9 && (after.x1 - pinned.x1).abs() < 1e-9,
            "and nothing moved: {after:?}"
        );
    }
}
