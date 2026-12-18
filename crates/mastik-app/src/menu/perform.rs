//! Running a chosen row: [`MastikApp::perform_menu_item`], which hands a row with a
//! chord to `dispatch` and answers the rest by where the menu was opened.

use super::*;

impl MastikApp {
    /// Run one row. Anything with a chord goes straight to `dispatch`, so row and
    /// key cannot diverge; the rest are about where the menu was opened or a target
    /// the keymap cannot name.
    pub(crate) fn perform_menu_item(
        &mut self,
        ctx: &egui::Context,
        item: Item,
        target: Target,
        world: Option<Point>,
    ) {
        use crate::input::Action;
        let hit = match target {
            Target::Layer { id, .. } => Some(id),
            _ => None,
        };
        let in_text = matches!(target, Target::TextSession);
        // The step this row makes, if it makes one, reads as the row does.
        let spec = item.spec();
        self.session.name_step(spec.label, spec.glyph);
        match item {
            // --- the text session's four, which act on the editor ----------
            // First and guarded: in a session these chords are the editor's
            // (`input::resolve` resolves nothing in `Mode::TextInsert`), and
            // without the guard they fall through to the layer arms.
            Item::Cut if in_text => self.cut_text_selection(ctx),
            Item::Copy if in_text => self.copy_text_selection(ctx),
            Item::PasteHere if in_text => self.paste_text_selection(),
            Item::SelectAll if in_text => self.select_all_text(),
            // Answered by `context_menu_ui`, which holds the misspelled word.
            Item::Suggestion(_) | Item::AddToDictionary => {}

            // --- a flow chip's menu: its flow, not the page's first -----------
            Item::Play | Item::ExportPrototype | Item::ExportFlowMap
                if matches!(target, Target::Flow(_)) =>
            {
                let Target::Flow(flow) = target else {
                    return;
                };
                self.act_on_flow(ctx, item, flow);
            }

            // --- pages (`crate::pages`) -------------------------------------
            // The page menu's rows act on its page; the rest are the palette's.
            Item::RenamePage | Item::DuplicatePage | Item::PageDraft | Item::DeletePage => {
                let Target::Page(page) = target else {
                    return;
                };
                match item {
                    Item::RenamePage => self.start_page_rename(page),
                    Item::DuplicatePage => self.duplicate_page(page),
                    Item::PageDraft => self.toggle_page_draft(page),
                    _ => self.delete_page(page),
                }
            }
            Item::NewPage => self.add_page(),
            Item::GoToPage(page) => self.go_to_page(page),
            Item::MoveTo(page) => self.move_selection_to_page(page),
            // Submenus: each opens its rows beside it (`context_menu_ui`) and runs nothing.
            Item::MoveToPage
            | Item::CopyPasteAs
            | Item::ExportMenu
            | Item::Arrange
            | Item::AlignMenu
            | Item::BooleanMenu => {}

            // `Action::Delete` already resolves guide, point or layer selection.
            Item::DeleteGuide | Item::DeletePoints => self.dispatch(ctx, Action::Delete),
            // The target, not the selection: a right-click on an unselected path
            // must act on that path.
            Item::EvenOdd => {
                if let Some(id) = hit {
                    let rule = match self.session.doc.get(id).map(|n| n.fill_rule()) {
                        Some(mastik_core::FillRule::EvenOdd) => mastik_core::FillRule::NonZero,
                        _ => mastik_core::FillRule::EvenOdd,
                    };
                    self.commit_edit(Transaction(vec![Operation::SetFillRule { id, rule }]));
                }
            }
            // No chord, so no `Action`.
            Item::DuplicateAsComponent => self.duplicate_as_component(),
            Item::SelectAllInstances => self.select_all_instances(),
            // On a kit instance the row reads *Go to main in Atlas* and goes there.
            Item::GoToMain => {
                let kit = self
                    .session
                    .selection
                    .single()
                    .and_then(|id| mastik_core::component::main_of(&self.session.doc, id))
                    .is_some_and(|m| self.session.doc.in_vault(m));
                if kit {
                    self.go_to_kit_main();
                } else {
                    self.go_to_main();
                }
            }
            Item::AcceptKitUpdates | Item::MakeLocal => {
                let line = self
                    .session
                    .selection
                    .single()
                    .and_then(|id| mastik_core::component::main_of(&self.session.doc, id))
                    .and_then(|m| self.kit_line(m));
                if let Some(k) = line {
                    if item == Item::MakeLocal {
                        self.modals.making_local = Some(k.top);
                    } else {
                        self.accept_kit_updates(Some(&k.kit));
                    }
                }
            }
            // Offered on one selected layer, which `reset_selection` scopes to.
            Item::ResetInstance | Item::ResetChild => {
                self.reset_selection(mastik_core::reset::Kind::All)
            }
            Item::PushToMain => self.push_selection(mastik_core::push::Kind::All),
            Item::RestoreChildren => self.restore_selected_children(),
            Item::ResetProperty => self.reset_selected_property(),
            Item::CombineAsVariants => self.combine_as_variants(),
            Item::AddVariant => self.add_variant(),
            Item::Divide => self.divide_selection(),
            Item::BlendShapes => self.open_blend(),
            Item::ApplyBrush => self.open_brush(),
            Item::EditBrush => self.open_edit_brush(),
            Item::BakeBrush => self.bake_brushes(),
            Item::RemoveBrush => self.remove_brushes(),
            Item::Warp => self.open_warp(),
            // No chord, so no `Action`. `hit` rather than the selection (C3); the
            // verb re-checks its own kind, so a stale row refuses.
            Item::OutlineText => {
                if let Some(id) = hit {
                    self.outline_text(id);
                }
            }
            // The selection, not `hit`: the pointer can be over only one of the two
            // layers a rail needs. Both verbs re-derive their subjects.
            Item::DetachTextPath => self.detach_text_path(),
            Item::FlipTextPath => self.flip_text_path(),
            // The panel's own verb, which re-reads the node's kind and cell.
            Item::TextSizing(i) => {
                if let Some(id) = hit {
                    self.set_text_sizing(id, usize::from(i));
                }
            }
            Item::OutlineShape => {
                if let Some(id) = hit {
                    self.outline_shape(id);
                }
            }
            Item::OutlineStroke => {
                if let Some(id) = hit {
                    self.outline_stroke(id);
                }
            }
            Item::PixelFit => self.pixel_fit(),
            Item::JoinPaths => self.join_layers(),
            // No chord, so straight to the canvas verb rather than an `Action`.
            Item::SetSmooth(smooth) => self.set_point_smoothness(smooth),
            // The stored open position: `insert_point` needs a point on the ink and
            // a keyboard has none. `add_point_at` re-asks `segment_at`.
            Item::AddPointHere => {
                if let Some(p) = world {
                    self.add_point_at(p);
                }
            }
            // No chord; the verb re-asks its own subject.
            Item::Join => self.join_points(),
            Item::RemoveMeshRow | Item::RemoveMeshColumn => {
                if let Target::MeshPoint { id, slot, point } = target {
                    let row = item == Item::RemoveMeshRow;
                    self.remove_mesh_line(id, slot, point, row);
                }
            }
            // The open position picks which of the two new ends stays selected.
            Item::SplitAtPoint => self.split_points(world),
            Item::CopyInteractions => self.copy_interactions(),
            Item::PasteInteractions => self.paste_interactions(),
            Item::CopyAsSvg => self.copy_as_svg(ctx),
            Item::CopyAsCss => self.copy_as_css(ctx),
            Item::CopyAsPng(scale) => self.copy_as_png(scale),
            Item::SliceSelection => self.slice_selection(),
            Item::ExportFrames => self.export_frames(),
            Item::ExportFramesAllPages => self.export_frames_all_pages(),
            Item::ExportFramesPdf => self.export_frames_pdf(),

            // --- the ones a keyboard cannot express ------------------------
            // Paste at the pointer (`MastikApp::paste_at`); the chord is deliberately
            // position-free. The panel door means a slot (a sibling above the clicked
            // row), so the match is on the target, not on `world`, which is `None` there.
            Item::PasteHere => match target {
                Target::Layer {
                    id,
                    door: Door::Panel,
                } => self.paste_beside(id),
                _ => match world {
                    Some(p) => self.paste_at(p),
                    None => self.dispatch(ctx, Action::Paste),
                },
            },
            // The same two steps as `double_click_pick`'s group arm; `Enter` is the
            // second door onto `enter_container`.
            Item::EnterGroup | Item::EnterBoolean => {
                if let Some(id) = hit {
                    self.enter_container(id, world);
                }
            }
            // A selection of charts flattens each, as `Ctrl+E` does, when the menu
            // was opened over one of them or from the palette.
            Item::FlattenChart
                if self.session.selection.ids().len() > 1
                    && hit.is_none_or(|h| self.session.selection.ids().contains(&h))
                    && self.session.selection.ids().iter().all(|id| {
                        self.session
                            .doc
                            .get(*id)
                            .is_some_and(|n| n.chart().is_some())
                    }) =>
            {
                let ids = self.session.selection.ids().to_vec();
                self.flatten_charts(&ids);
            }
            // The instance under the menu (from the palette, its key or topmost
            // selected layer), else the one selected layer.
            Item::MakeList | Item::MakeListFile => match self.list_instance(hit) {
                Some(id) => self.make_list_dialog(id),
                None => self.session.info("Select an instance"),
            },
            Item::MakeListFrom(set) => match self.list_instance(hit) {
                Some(id) => self.make_list_over(id, set),
                None => self.session.info("Select an instance"),
            },
            Item::MakeListNewTable => match self.list_instance(hit) {
                Some(id) => self.make_list_new_table(id),
                None => self.session.info("Select an instance"),
            },
            // Every selected list when the menu was opened over one of them or from
            // the palette (whose target is the key or topmost selected layer,
            // `palette_target`), as *Flatten chart* does; else the list under the menu.
            Item::DetachList => {
                let doc = &self.session.doc;
                let is_list = |id: &NodeId| doc.get(*id).is_some_and(|n| n.list().is_some());
                let selected = self.session.selection.ids();
                let ids: Vec<NodeId> = match hit {
                    Some(h) if !selected.contains(&h) => vec![h],
                    _ => selected.iter().copied().collect(),
                };
                let ids: Vec<NodeId> = ids.into_iter().filter(is_list).collect();
                if ids.is_empty() {
                    return self.session.info("Select a list");
                }
                self.detach_lists(&ids);
            }
            // The chart under the menu, by the mark under its pointer.
            Item::HighlightCategory | Item::HighlightSeries | Item::ClearHighlight => {
                let chart = hit.or(self.session.selection.single()).filter(|id| {
                    self.session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.chart().is_some())
                });
                let Some(id) = chart else {
                    return self.session.info("Select a chart");
                };
                let (cat, series) = match world {
                    Some(w) => crate::panels::chart_mark_names(self, id, w),
                    None => (None, None),
                };
                use mastik_core::chart::Highlighted;
                let target = match item {
                    Item::HighlightCategory => cat.map(|c| Highlighted::Categories(vec![c])),
                    Item::HighlightSeries => series.map(|s| Highlighted::Series(vec![s])),
                    _ => Some(Highlighted::None),
                };
                if let Some(target) = target {
                    self.highlight_chart(id, target);
                }
            }
            // The chart under the menu (from the palette, its key or topmost
            // selected layer), else the one selected chart.
            Item::EditChartData
            | Item::ImportChartData
            | Item::UpdateChartData
            | Item::UnlinkChartData
            | Item::FlattenChart => {
                // *Edit data…* on a list opens its data set's table.
                if matches!(item, Item::EditChartData)
                    && let Some(l) = hit.or(self.session.selection.single()).filter(|id| {
                        self.session
                            .doc
                            .get(*id)
                            .is_some_and(|n| n.list().is_some())
                    })
                {
                    return self.open_list_data(l);
                }
                let chart = hit.or(self.session.selection.single()).filter(|id| {
                    self.session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.chart().is_some())
                });
                let Some(id) = chart else {
                    return self.session.info("Select a chart");
                };
                match item {
                    Item::EditChartData => self.open_chart_data(id, (0, 0)),
                    Item::ImportChartData => self.import_chart_data_dialog(id),
                    Item::UpdateChartData => {
                        let path = self
                            .session
                            .doc
                            .get(id)
                            .and_then(|n| n.chart())
                            .and_then(|c| c.source.as_ref())
                            .map(|s| s.path.clone());
                        if let Some(path) = path {
                            self.update_linked_charts(&path);
                        }
                    }
                    Item::UnlinkChartData => self.unlink_chart_data(id),
                    _ => self.flatten_charts(&[id]),
                }
            }
            // Inside a boolean the key is child order (a reorder to index 0);
            // elsewhere a designation on the selection (`designate_key`).
            Item::MakeBaseOperand | Item::MakeKeyLayer => {
                if let Some(id) = hit {
                    self.designate_key(id);
                }
            }
            Item::ClipContent => {
                if let Some(id) = hit
                    && let Some(clip) = self.session.doc.get(id).map(|n| !n.clip())
                    && self
                        .session
                        .commit(Transaction(vec![Operation::SetClip { id, clip }]))
                {
                    self.session
                        .info(if clip { "Clipping" } else { "Not clipping" });
                }
            }
            // "Not moved": a state the model can say and a resolved pivot cannot. A
            // set's origin is the session's, so its reset records no step.
            Item::ResetOrigin if self.session.selection.pivot().is_some() => {
                self.session.selection.set_pivot(None);
                self.session.info("Origin reset");
            }
            Item::ResetOrigin => {
                let ops: Vec<Operation> = self
                    .session
                    .selection
                    .ids()
                    .iter()
                    .map(|id| Operation::SetPivot {
                        id: *id,
                        pivot: None,
                    })
                    .collect();
                if self.session.commit(Transaction(ops)) {
                    self.session.info("Origin reset");
                }
            }
            Item::EditText => {
                if let Some(id) = hit {
                    // `world` straight through: the panel door has no caret point and
                    // selects the whole string, as `Enter` does.
                    self.begin_edit_text(Some(id), world);
                }
            }
            Item::EditPoints => {
                if let Some(id) = hit {
                    self.session.selection.set_one(id);
                    self.points.clear();
                    self.choose_tool(Tool::Node);
                }
            }
            // `begin_image_edit` is shared with the other doors.
            Item::EditImage => {
                if let Some(id) = hit {
                    self.begin_image_edit(id);
                }
            }
            // Enters image editing first; `begin_retouch` carries the refusals.
            Item::RetouchImage => {
                if let Some(id) = hit
                    && let Some(fill) = self
                        .session
                        .doc
                        .get(id)
                        .and_then(|n| mastik_core::edit::croppable_fill(n.paint()))
                {
                    self.begin_retouch(id, fill);
                }
            }
            // The box the picture fills at one unit per pixel; a quarter turn swaps it.
            Item::OriginalSize => {
                if let Some((id, slot, brush)) = hit.and_then(|id| self.picture_slot(id))
                    && let Some((px, py)) = self.image_pixels(slot, &brush)
                    && let Some(img) = paint::image_of(&brush)
                {
                    let (w, h) = img.oriented_size(px, py);
                    self.resize_to_original(id, w, h);
                }
            }
            // The selection: the row is offered on one picture, which the click selected.
            Item::TraceImage => self.open_trace(),
            // `build::guides_of` covers a subtree; this is the whole page.
            Item::ClearGuides => {
                let ops: Vec<Operation> = self
                    .page_guides()
                    .map(|g| Operation::RemoveGuide { id: g.id })
                    .collect();
                let n = ops.len();
                if self.session.commit(Transaction(ops)) {
                    self.session.selection.clear_guides();
                    self.session
                        .info(format!("Cleared {}", crate::ui::count(n, "guide")));
                }
            }
            Item::ShowCard(card) => self.reveal_card = Some(card),
            // Straight to the keymap's own verb: the rows whose run is their chord's
            // `Action`, then the app verbs.
            Item::Cut
            | Item::Copy
            | Item::PasteInPlace
            | Item::PasteToReplace
            | Item::CopyProperties
            | Item::PasteProperties
            | Item::Duplicate
            | Item::Delete
            | Item::SelectAll
            | Item::Group
            | Item::Ungroup
            | Item::FrameSelection
            | Item::AddLayout
            | Item::CreateComponent
            | Item::DetachInstance
            | Item::Mask
            | Item::Boolean(_)
            | Item::Flatten
            | Item::ReverseSubpaths
            | Item::Restack(_)
            | Item::Flip(_)
            | Item::ToggleHidden
            | Item::ToggleLocked
            | Item::Rename
            | Item::BatchRename
            | Item::CleanUp
            | Item::RemoveUnusedImages
            | Item::FillContent
            | Item::FindText
            | Item::ReplaceText
            | Item::ZoomSelection
            | Item::ZoomFit
            | Item::ViewSwitch(_)
            | Item::ExportAll
            | Item::StepPage(_)
            | Item::Undo
            | Item::Redo
            | Item::Save
            | Item::NewDocument
            | Item::CloseDocument
            | Item::NextTab
            | Item::PreviousTab
            | Item::ReopenTab
            | Item::Library
            | Item::Settings
            | Item::ExportCode(_)
            | Item::ExportEditable(_)
            | Item::ExportPrototype
            | Item::ExportFlowMap
            | Item::Present
            | Item::Play
            | Item::CheckContrast
            | Item::SimulateVision
            | Item::Navigate
            | Item::CommandBar
            | Item::Scripts
            | Item::DataTables
            | Item::RunScript(_)
            | Item::Tool(_)
            | Item::PlaceImage
            | Item::ZoomIn
            | Item::ZoomOut
            | Item::ZoomReset
            | Item::Align(..)
            | Item::Distribute(_)
            | Item::TidyUp
            | Item::InsertPicker
            | Item::AssetsBrowser
            | Item::Assistant
            | Item::AskAssistant
            | Item::ScopeAssistant
            | Item::Credits
            | Item::VariablesBrowser
            | Item::ImportTokens
            | Item::ExportTokens
            | Item::UnlinkTokens
            | Item::PublishKit
            | Item::MakeKit
            | Item::KitsUsed
            | Item::IconPack
            | Item::StopSharingKit
            | Item::ShowInLibrary
            | Item::VersionHistory
            | Item::CompareVersion
            | Item::SaveNamedVersion
            | Item::ColourReview
            | Item::SystemHealth
            | Item::RotateQuarter(_)
            | Item::TransformAgain
            | Item::Repeat(_)
            | Item::SelectSame(_)
            | Item::SelectMatching
            | Item::SelectInverse
            | Item::TextChord(_)
            | Item::Palette
            | Item::Cheatsheet
            | Item::GoToDocument => {
                if let Some(action) = item.action() {
                    self.dispatch(ctx, action);
                }
            }
        }
        ctx.request_repaint();
    }

    /// The first visible image fill of `id`, as *Original size* needs it, asked
    /// through `croppable_fill` like image editing and `double_click_pick`.
    fn picture_slot(&self, id: NodeId) -> Option<(NodeId, PaintSlot, mastik_core::Brush)> {
        let node = self.session.doc.get(id)?;
        let i = edit::croppable_fill(node.paint())?;
        Some((
            id,
            PaintSlot::Fill(i),
            // `croppable_fill` answers an image fill, which is never bound.
            node.paint().fills.get(i)?.brush.literal()?.clone(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row that runs its chord's `Action` names its undo step as the chord does:
    /// `perform_menu_item` names the step from the row's spec, the keymap from
    /// `Item::step_name`, and the two agree for every row with an action.
    ///
    /// flip: `Item::step_name` mapping `Action::Flatten` to `Item::Ungroup` →
    /// fails at "Flatten".
    #[test]
    fn every_row_with_an_action_names_its_step_as_its_chord_does() {
        let mut named = 0;
        for &item in Item::ALL {
            let Some(action) = item.action() else {
                continue;
            };
            let spec = item.spec();
            if let Some(step) = Item::step_name(action) {
                assert_eq!(step, (spec.label, spec.glyph), "{}", spec.label);
                named += 1;
            }
        }
        assert!(named > 0, "no row with an action names a step at all");
    }
}
