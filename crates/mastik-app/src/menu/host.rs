//! The app half of the context menu: opening it, the snapshot it reads, drawing
//! it with its submenus and keyboard, and the [`Context`] read off the app.

use super::*;

/// The card's painted width, border included; `crate::ui::menu_inner_w` takes the
/// border and padding back off for the rows. The command log's menu wears it too.
pub(crate) const MENU_W: f32 = 210.0;
/// The row height, shared with the View menu.
pub(super) const ROW_H: f32 = crate::ui::MENU_ROW_H;
/// One separator as `ui::menu_sep` allocates it; agreeing with it keeps [`height`] exact.
pub(super) const SEP_H: f32 = crate::ui::MENU_SEP_H;

/// Whether a pointer move from `from` to `to` heads into the submenu `fly`: `to`
/// lies in the triangle from `from` to the submenu's near edge, the menus' usual
/// aim test. A move down the card leaves the triangle at once.
fn heads_into(from: egui::Pos2, to: egui::Pos2, fly: egui::Rect) -> bool {
    let x = if fly.center().x >= from.x {
        fly.left()
    } else {
        fly.right()
    };
    let (a, b, c) = (from, egui::pos2(x, fly.top()), egui::pos2(x, fly.bottom()));
    let side = |p: egui::Pos2, q: egui::Pos2| (q - p).x * (to - p).y - (q - p).y * (to - p).x;
    let (ab, bc, ca) = (side(a, b), side(b, c), side(c, a));
    (ab >= 0.0 && bc >= 0.0 && ca >= 0.0) || (ab <= 0.0 && bc <= 0.0 && ca <= 0.0)
}

/// Paint one registry row, its reason as the tooltip of a dim one. `lit` is the
/// keyboard's row, which takes the highlight from the pointer for every row; `held`
/// is an open submenu's row, lit whatever the pointer does while the others still
/// light on hover, so it stays lit across the gap to its submenu.
fn menu_row_of(
    ui: &mut egui::Ui,
    row: &Row,
    lit: Option<Item>,
    held: Option<Item>,
) -> egui::Response {
    let spec = row.item.spec();
    let mut style = crate::ui::MenuRow::new(spec.glyph, &row.label)
        .accel(spec.accel)
        .danger(spec.danger)
        .enabled(row.enabled);
    if let Some(on) = row.checked {
        style = style.checked(on);
    }
    // Set on every row once on any: a row told `false` ignores the pointer, so no
    // hover paints beside the keyboard's.
    if let Some(lit) = lit {
        style = style.highlight(row.item == lit);
    }
    // A live row with a submenu wears its caret and stays lit while it is `held` open.
    let resp = match !row.sub.is_empty() && row.enabled {
        true => crate::ui::submenu_row(ui, style, held == Some(row.item)),
        false => crate::ui::menu_row(ui, style, ROW_H),
    };
    // Hung off the row's own response: a `disable()`d `Ui` or `Ui::scope` is
    // silently dead (`ui::menu_action`).
    match row.why {
        Some(why) => resp.on_hover_text(crate::input::keys(why)),
        None => resp,
    }
}

impl MastikApp {
    /// Open a context menu on `target` (`docs/context-menus.md` §0).
    ///
    /// Called from a region's `secondary_clicked()`, which egui delivers on the
    /// release (R2).
    ///
    /// A press that cancelled a gesture spends the click (R1): one right-click
    /// cancels or opens a menu, never both. The menu must open on the release,
    /// otherwise that release would land inside it and pick a row. Focus mode
    /// does not refuse a menu; R3 gives an open menu the keyboard before `escape`.
    pub(crate) fn open_context_menu(
        &mut self,
        ctx: &egui::Context,
        target: Target,
        world: Option<Point>,
    ) {
        if self.gesture_cancelled {
            return;
        }
        let at = self
            .secondary_press
            .or_else(|| ctx.pointer_interact_pos())
            .unwrap_or_default();
        // R4: one slot across every floating thing drawn over the canvas. Spelled
        // out rather than routed through `MastikApp::a_popover_is_open`, since the
        // two sets differ both ways: a menu keeps image editing's card and the lane
        // cards (Repeat, Blend, Apply brush), which stay up beside it as beside the
        // canvas, and also closes the top-bar dropdown, the picker and the palette,
        // which that question does not ask about.
        self.open_menu = TopMenu::None;
        // A mesh point's menu belongs to the picker editing the mesh, which stays.
        if !matches!(target, Target::MeshPoint { .. }) {
            self.doc_now.picker = None;
        }
        // Every inspector popover. Image editing's card is not cleared: it is the
        // mode's own chrome, and clearing it would half-leave the mode.
        self.close_inspector_popovers();
        self.palette = None;
        self.context_menu = Some(self.menu_snapshot(at, target, world));
    }

    /// The state a menu open on `target` reads once rather than per frame: the
    /// clipboards and the outline question. The command palette takes one too.
    pub(crate) fn menu_snapshot(
        &self,
        at: egui::Pos2,
        target: Target,
        world: Option<Point>,
    ) -> ContextMenu {
        let system_text = crate::app::system_clipboard_text();
        ContextMenu {
            at,
            target,
            world,
            just_opened: true,
            // One OS clipboard text read per open, shared by both answers below.
            system_text: system_text.is_some(),
            // Asked once and answered with a `bool`; see `system_clipboard_has_image`.
            system_image: crate::app::system_clipboard_has_image(),
            payload_current: self.owns_the_clipboard(system_text.as_deref()),
            // Asked at open rather than per frame, and only of a layer target.
            text_outlineable: match target {
                Target::Layer { id, .. } => build::can_outline_text(&self.session.resolved, id),
                _ => false,
            },
            spelling: match (target, world) {
                (Target::TextSession, Some(p)) => self.misspelling_at(p),
                _ => None,
            },
            // A fresh menu belongs to the pointer; the first `↓` takes it (§8).
            highlight: None,
            flyout: None,
            leaving: None,
            shut: None,
        }
    }

    /// Draw the open menu, and close it the two ways every menu closes.
    ///
    /// Runs after every door, so a right-click that replaced the menu has already
    /// written the slot before the click-away test. `nav` is this frame's keypress,
    /// taken out of `Events` by [`crate::ui::read_nav`] and applied here because the row a `↓`
    /// lands on does not exist until `build` has run.
    pub(crate) fn context_menu_ui(&mut self, ctx: &egui::Context, nav: Option<Nav>) {
        let Some(menu) = self.context_menu.as_ref() else {
            return;
        };
        let (at, target, world, just_opened) = (menu.at, menu.target, menu.world, menu.just_opened);
        let mut highlight = menu.highlight;
        let mut flyout = menu.flyout;
        let mut leaving = menu.leaving;
        let mut shut = menu.shut;

        // Rebuilt from live state every frame so checkable rows update; the
        // clipboard is the snapshot `menu` carries.
        let kinds: Vec<Kind> = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.doc.get(*id).map(|n| Kind::of(n.kind())))
            .collect();
        let groups = build(&self.menu_context(menu, &kinds));
        if groups.is_empty() {
            self.context_menu = None;
            return;
        }
        // The card paints exactly `MENU_W`; the height adds its border in [`height`].
        let size = egui::vec2(
            MENU_W,
            height(&groups, ROW_H, 1.0, SEP_H, crate::ui::MENU_PAD),
        );
        let pos = crate::ui::menu_place(ctx, at, size);

        let mut chosen = None;
        // The submenu rows of a live row, `None` for a row that runs its item.
        let sub_of = |item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item && r.enabled && !r.sub.is_empty())
                .map(|r| &r.sub)
        };
        // The open submenu goes with its row if a rebuild took or dimmed it.
        flyout = flyout.filter(|f| sub_of(f.parent).is_some());
        // Open `item`'s submenu, its first live row highlighted for the keyboard.
        let open = |item: Item, keyboard: bool| {
            sub_of(item).map(|sub| Flyout {
                parent: item,
                row: egui::Rect::NOTHING,
                highlight: keyboard.then(|| navigate(sub, None, Step::First)).flatten(),
            })
        };

        // The keyboard half (§8): an arrow moves the highlight, `Enter` runs it or
        // opens its submenu, `→`/`←` open and close one, and a pointer move gives
        // the highlight back to the pointer. The keyboard wins a frame carrying both.
        // Inside a submenu the keys walk its rows.
        let moved = pointer_moved(ctx);
        let in_sub = flyout.and_then(|f| f.highlight.map(|_| f.parent));
        match (nav, in_sub) {
            (Some(Nav::Move(step)), Some(parent)) => {
                if let (Some(f), Some(sub)) = (flyout.as_mut(), sub_of(parent)) {
                    f.highlight = navigate(sub, f.highlight, step);
                }
            }
            // Re-checked against this frame's build in case the row went dim.
            (Some(Nav::Activate), Some(parent)) => {
                chosen = sub_of(parent).and_then(|sub| {
                    sub.iter()
                        .flatten()
                        .find(|r| Some(r.item) == flyout.and_then(|f| f.highlight) && r.enabled)
                        .map(|r| r.item)
                });
            }
            (Some(Nav::Back), Some(parent)) => {
                flyout = None;
                shut = Some(parent);
            }
            (Some(Nav::Open), Some(_)) => {}
            (Some(Nav::Move(step)), None) => {
                highlight = navigate(&groups, highlight, step);
                flyout = None;
            }
            (Some(Nav::Activate | Nav::Open), None) => {
                if let Some(hl) = highlight
                    && let Some(f) = open(hl, true)
                {
                    flyout = Some(f);
                } else if nav == Some(Nav::Activate) {
                    chosen = groups
                        .iter()
                        .flatten()
                        .find(|r| Some(r.item) == highlight && r.enabled)
                        .map(|r| r.item);
                }
            }
            (Some(Nav::Back), None) => {}
            (None, _) if moved => {
                highlight = None;
                if let Some(f) = flyout.as_mut() {
                    f.highlight = None;
                }
            }
            (None, _) => {}
        }

        let sub_id = egui::Id::unique("context-menu-sub");
        let parent = flyout.map(|f| f.parent);
        let mut hovered = None;
        let mut row_rect = None;
        let area = egui::Area::new(egui::Id::unique("context-menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                crate::ui::menu_frame(crate::ui::MENU_PAD).show(ui, |ui| {
                    ui.set_width(crate::ui::menu_inner_w(MENU_W, crate::ui::MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (i, group) in groups.iter().enumerate() {
                        if i > 0 {
                            crate::ui::menu_sep(ui);
                        }
                        for row in group {
                            let resp = menu_row_of(ui, row, highlight, parent);
                            if Some(row.item) == parent {
                                row_rect = Some(resp.rect);
                            }
                            if resp.hovered() {
                                hovered = Some((row.item, resp.rect));
                            }
                            if resp.clicked() {
                                if row.sub.is_empty() {
                                    chosen = Some(row.item);
                                } else if let Some(f) = open(row.item, false) {
                                    // A click opens a submenu at once, grace or not.
                                    flyout = Some(Flyout {
                                        row: resp.rect,
                                        ..f
                                    });
                                    leaving = None;
                                }
                            }
                        }
                    }
                });
            })
            .response;
        if let (Some(f), Some(rect)) = (flyout.as_mut(), row_rect) {
            f.row = rect;
        }

        // The open submenu, beside its row.
        let mut in_flyout = false;
        let mut fly_rect = None;
        if let Some(f) = flyout
            && let Some(sub) = sub_of(f.parent)
        {
            let rows = sub.iter().map(Vec::len).sum();
            let seps = sub.len().saturating_sub(1);
            let fly = crate::ui::flyout(sub_id, f.row, MENU_W)
                .pad(crate::ui::MENU_PAD)
                .order(egui::Order::Foreground)
                .show(ctx, (rows, seps), |ui| {
                    for (i, group) in sub.iter().enumerate() {
                        if i > 0 {
                            crate::ui::menu_sep(ui);
                        }
                        for row in group {
                            if menu_row_of(ui, row, f.highlight, None).clicked() {
                                chosen = Some(row.item);
                            }
                        }
                    }
                });
            in_flyout = fly.contains_pointer();
            fly_rect = Some(fly.rect);
        }

        // The pointer half: a live submenu row opens on hover when none is open. With
        // one open, another row the pointer has just moved onto takes over at once,
        // unless the move is heading into the submenu: then it waits `AIM_GRACE`, so
        // the run can cross it, and reaching the submenu cancels the wait.
        let now = ctx.input(|i| i.time);
        let (pointer, delta) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.delta()));
        let moved_away = moved
            && delta != egui::Vec2::ZERO
            && !pointer
                .zip(fly_rect)
                .is_some_and(|(p, fly)| heads_into(p - delta, p, fly));
        // A row whose submenu a key shut stays shut under the pointer until it
        // leaves the row; a click or a key opens it again.
        if flyout.is_some() || hovered.map(|(item, _)| item) != shut {
            shut = None;
        }
        match (hovered, flyout) {
            _ if in_flyout || highlight.is_some() => leaving = None,
            (Some((item, _)), None) if shut == Some(item) => leaving = None,
            (Some((item, rect)), None) => {
                flyout = open(item, false).map(|f| Flyout { row: rect, ..f });
            }
            (Some((item, _)), Some(f)) if item == f.parent => leaving = None,
            (Some((item, rect)), Some(_)) if moved_away => {
                flyout = open(item, false).map(|f| Flyout { row: rect, ..f });
                leaving = None;
            }
            (Some((item, rect)), Some(_)) => match leaving {
                Some((was, since)) if was == item => {
                    if now - since >= AIM_GRACE {
                        flyout = open(item, false).map(|f| Flyout { row: rect, ..f });
                        leaving = None;
                    } else {
                        ctx.request_repaint_after(std::time::Duration::from_secs_f64(
                            AIM_GRACE - (now - since),
                        ));
                    }
                }
                _ => {
                    leaving = Some((item, now));
                    ctx.request_repaint_after(std::time::Duration::from_secs_f64(AIM_GRACE));
                }
            },
            (None, _) => leaving = None,
        }
        if let Some(m) = self.context_menu.as_mut() {
            m.highlight = highlight;
            m.flyout = flyout;
            m.leaving = leaving;
            m.shut = shut;
        }

        if let Some(item) = chosen {
            let spelling = self.context_menu.take().and_then(|m| m.spelling);
            match spelling {
                // The word is the menu's, which closes here.
                Some(m) if matches!(item, Item::Suggestion(_) | Item::AddToDictionary) => {
                    self.spelling_row(item, m);
                }
                _ => self.perform_menu_item(ctx, item, target, world),
            }
            ctx.request_repaint();
            return;
        }

        // Not on the frame that opened it; see [`ContextMenu::just_opened`].
        if !just_opened
            && ctx.input(|i| i.pointer.any_click())
            && !area.contains_pointer()
            && !in_flyout
        {
            self.context_menu = None;
        } else if let Some(menu) = self.context_menu.as_mut() {
            menu.just_opened = false;
            // `update` closes its submenu, else it, on the press this claims.
            crate::ui::keep_escape(ctx);
        }
    }

    /// The rows the open menu draws this frame, for a test that wants the menu a
    /// user sees rather than a synthetic `Context`.
    #[cfg(test)]
    pub(crate) fn open_menu_rows(&self) -> Vec<Vec<Row>> {
        let menu = self.context_menu.as_ref().expect("a menu is open");
        let kinds: Vec<Kind> = self
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| self.session.doc.get(*id).map(|n| Kind::of(n.kind())))
            .collect();
        build(&self.menu_context(menu, &kinds))
    }

    /// Everything the registry needs to know about the app, read once.
    ///
    /// `open` is the snapshot taken when the menu was opened, not live state: the
    /// clipboard questions are all in it (see [`ContextMenu::system_text`] and
    /// [`ContextMenu::system_image`]).
    pub(crate) fn menu_context<'a>(
        &'a self,
        open: &'a ContextMenu,
        kinds: &'a [Kind],
    ) -> Context<'a> {
        let target = open.target;
        let state = match target {
            Target::Layer { id, .. } => self.layer_menu_state(id),
            _ => LayerState::default(),
        };
        Context {
            target,
            selection: self.session.selection.ids(),
            // Three payloads in the order both paste paths try them: a picture, the
            // app's own subtrees while the OS clipboard still describes them, then
            // text. A copy from another `mastik` window arrives as text (`io::clip`),
            // so `system_text` already covers it; a non-text channel would break this.
            can_paste: open.system_image
                || (self.clipboard.layers.is_some() || self.clipboard.guides.is_some())
                    && open.payload_current
                || open.system_text,
            can_replace: self.clipboard.layers.is_some() && open.payload_current,
            kinds,
            state,
            any_guides: self.page_guides().next().is_some(),
            view: ViewState {
                rulers: self.view_switch(ViewSwitch::Rulers),
                guides: self.view_switch(ViewSwitch::Guides),
                guide_lock: self.view_switch(ViewSwitch::GuideLock),
                grid: self.view_switch(ViewSwitch::Grid),
                layout_grid: self.view_switch(ViewSwitch::LayoutGrid),
                outline: self.view_switch(ViewSwitch::Outline),
                pixel_preview: self.view_switch(ViewSwitch::PixelPreview),
                pause_animations: self.view_switch(ViewSwitch::PauseAnimations),
            },
            focus: self.focus,
            assistant_on: self.prefs.assistant.harness().is_some(),
            // The menu acts on the selection, which a right-click selects first.
            scope_row: match target {
                Target::Layer { id, .. } if self.scope_candidate() == Some(id) => {
                    Some(match self.scoped_to(id) {
                        true => ScopeRow::Remove,
                        false => ScopeRow::Offer,
                    })
                }
                _ => None,
            },
            segment_selected: self
                .edited_path()
                .is_some_and(|id| self.points.segments(id).next().is_some()),
            // The open's world point, not this frame's pointer, which would let the
            // row go dark as the hand travels down the menu.
            on_segment: open.world.is_some_and(|p| self.segment_at(p).is_some()),
            can_join: self.join_subject().is_some(),
            split_refused: self.split_subject().err(),
            mesh_lines: match target {
                Target::MeshPoint { id, slot, .. } => match self.slot_brush(id, slot) {
                    Some(mastik_core::Brush::Mesh(m)) => Some((m.rows, m.cols)),
                    _ => None,
                },
                _ => None,
            },
            join_paths_refused: self.join_layers_subject().err(),
            can_copy_props: self.properties_source().is_some(),
            has_key: self.session.selection.key().is_some(),
            has_props: self.clipboard.properties.is_some(),
            prototype: self.prototype_mode(),
            can_copy_interactions: self.interactions_source().is_some(),
            has_interactions: self.interactions_copied(),
            text_outlineable: open.text_outlineable,
            on_a_rail: self
                .session
                .selection
                .single()
                .and_then(|id| self.session.display_node(id))
                .is_some_and(|n| {
                    matches!(
                        n.kind(),
                        mastik_core::NodeKind::Text {
                            on_path: Some(_),
                            ..
                        }
                    )
                }),
            rail_flipped: self
                .session
                .selection
                .single()
                .and_then(|id| self.session.display_node(id))
                .is_some_and(|n| {
                    matches!(
                        n.kind(),
                        mastik_core::NodeKind::Text {
                            on_path_flip: true,
                            ..
                        }
                    )
                }),
            system_text: open.system_text,
            text_selection: self
                .doc_now
                .text
                .as_ref()
                .is_some_and(|s| s.editor.has_selection()),
            text_empty: self
                .doc_now
                .text
                .as_ref()
                .is_some_and(|s| s.editor.content().is_empty()),
            spelling: open.spelling.as_ref(),
            can_frame: build::can_frame(&self.session.doc, self.session.selection.ids()),
            ungroups_frame: self.session.selection.ids().iter().any(|id| {
                let doc = &self.session.doc;
                doc.get(*id)
                    .is_some_and(|n| Kind::of(n.kind()) == Kind::Frame)
                    && build::ungroups(doc, *id)
            }),
            mask_refused: self.mask_refusal(),
            role: self.component_role(),
            // From the Component card's cache when current, else computed
            // (`MastikApp::drift_of` wants `&mut`).
            drifted: self.session.selection.single().is_some_and(|id| {
                (self.caches.drift.0 == self.session.revision())
                    .then(|| self.caches.drift.1.get(&id).copied())
                    .flatten()
                    .unwrap_or_else(|| mastik_core::reset::drift(&self.session.doc, id))
                    .any()
            }),
            // The layers panel's cache, on the row's fold, from either door (`row_folded`).
            children_differ: self
                .session
                .selection
                .single()
                .is_some_and(|id| self.child_drift_read(id).any()),
            pushable: self.session.selection.single().is_some_and(|id| {
                let doc = &self.session.doc;
                mastik_core::component::instance_root(doc, id) == Some(id)
                    && mastik_core::push::pushable(doc, id).any()
            }),
            push_refused: self
                .session
                .selection
                .single()
                .and_then(|id| push_refused(&self.session.doc, id)),
            layer_name: self
                .session
                .selection
                .single()
                .filter(|id| self.session.doc.get(*id).is_some())
                .map(|id| crate::private::layer(&self.session.doc, id).into_owned())
                .unwrap_or_default(),
            kit: self
                .session
                .selection
                .single()
                .filter(|id| {
                    mastik_core::component::instance_root(&self.session.doc, *id) == Some(*id)
                })
                .and_then(|id| mastik_core::component::main_of(&self.session.doc, id))
                .and_then(|m| self.kit_line(m))
                .map(|k| (k.kit_name, k.waiting.is_some())),
            combinable: self.combinable_mains().is_some(),
            combine_refused: self.combine_refusal(),
            create_refused: self.create_component_refusal().map(create_refusal),
            in_set: self
                .session
                .selection
                .single()
                .is_some_and(|id| mastik_core::variant::set_of(&self.session.doc, id).is_some()),
            property_reset: self.overridden_property_of_selection().map(|p| p.name),
            holds_main: self.session.selection.ids().iter().any(|id| {
                self.session
                    .doc
                    .get(*id)
                    .is_some_and(|n| n.component() || n.set().is_some())
            }),
            // A walk of the one selected layer's subtree, only for a plain layer.
            copies_mains: matches!(self.component_role(), Role::Plain | Role::Local)
                && self
                    .session
                    .selection
                    .single()
                    .is_some_and(|id| mastik_core::component::holds_mains(&self.session.doc, id)),
            // A tree walk per frame that stops at the first layer with a spec.
            any_exports: self.document_exports_anything(),
            any_frames: !self.exported_frames().is_empty(),
            page_draft: match target {
                Target::Page(p) => self.session.doc.page(p).is_some_and(|p| p.draft),
                _ => false,
            },
            one_page: self.session.doc.pages().len() == 1,
            other_pages: self
                .session
                .doc
                .page_ids()
                .filter(|p| *p != self.session.page)
                .map(|p| (p, self.shown_page_name(p)))
                .collect(),
            can_align: self.align_target().is_some(),
            chart_mark: match (open.target, open.world) {
                (Target::Layer { id, .. }, Some(world)) => {
                    crate::panels::chart_mark_names(self, id, world)
                }
                _ => (None, None),
            },
            all_charts: self.session.selection.ids().len() > 1
                && self.session.selection.ids().iter().all(|id| {
                    self.session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.chart().is_some())
                }),
            all_lists: self.session.selection.ids().len() > 1
                && self.session.selection.ids().iter().all(|id| {
                    self.session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.list().is_some())
                }),
            list_refused: self
                .session
                .selection
                .single()
                .and_then(|id| mastik_core::list::why_not(&self.session.doc, id)),
            data_sets: self
                .session
                .doc
                .data_sets()
                .iter()
                .map(|d| (d.id, crate::data::lists::table_words(&self.session.doc, d)))
                .collect(),
        }
    }

    /// The parts of one layer that decide a row's label or its presence.
    fn layer_menu_state(&self, id: NodeId) -> LayerState {
        let Some(node) = self.session.doc.get(id) else {
            return LayerState::default();
        };
        let picture = edit::croppable_fill(node.paint());
        LayerState {
            all_hidden: self.hide_switch_shows(),
            all_locked: !self.lock_switch_locks(),
            locked: node.locked(),
            // Asked of the parent so this node's own flag is not folded in twice.
            locked_by_ancestor: node
                .parent()
                .is_some_and(|p| mastik_core::query::is_effectively_locked(&self.session.doc, p)),
            clips: node.clip(),
            chart: node.chart().map(|c| ChartLink {
                linked: self.chart_link_state(id).is_some(),
                changed: self.chart_link_state(id)
                    == Some(crate::data::import_box::LinkState::Changed),
                highlighted: c.highlight.target != mastik_core::chart::Highlighted::None,
            }),
            list: node.list().is_some(),
            masked: node.mask()
                || node
                    .children()
                    .iter()
                    .any(|c| self.session.doc.get(*c).is_some_and(|n| n.mask())),
            even_odd: node.fill_rule() == mastik_core::FillRule::EvenOdd,
            has_picture: picture.is_some(),
            // Over several layers, the set's own origin, which the session holds.
            pivot_moved: match self.session.selection.len() >= 2 {
                true => self.session.selection.pivot().is_some(),
                false => node.pivot().is_some(),
            },
            in_boolean: node.parent().is_some_and(|p| {
                matches!(
                    self.session.doc.get(p).map(|n| n.kind()),
                    Some(NodeKind::Boolean { .. })
                )
            }),
            // Core's own predicate, so the row never offers what `build::outline` refuses.
            outlineable: build::can_outline(node.kind()),
            stroke_outlineable: build::can_outline_stroke(&self.session.doc, id),
            divisible: mastik_core::shape_builder::can_arrange(
                &self.session.doc,
                self.session.selection.ids(),
            ),
            blend_refusal: mastik_core::blend::refusal(
                &self.session.doc,
                &self.session.resolved,
                self.session.selection.ids(),
            )
            .map(|r| r.says()),
            brush_refusal: self.brush_refusal(),
            brushed: self.edit_brush_refusal().is_none(),
            runs_along: mastik_core::live_brush::runs_along(node.kind()),
            warp_refusal: self.warp_refusal(),
            trace_refusal: mastik_core::trace::refusal(&self.session.doc, id),
            // The row dims on the picture already being retouched, whose dabs a
            // fresh start would throw away.
            retouch_refusal: picture.and_then(|i| match self.retouch_on(id) {
                Some(r) if r.fill == i => Some(crate::cards::retouch::ALREADY_RETOUCHING),
                _ => self.retouch_refusal(id, i),
            }),
            mirrored: build::is_mirrored_path(&self.session.doc, id),
            all_slices: self.session.selection.ids().iter().all(|s| {
                matches!(
                    self.session.doc.get(*s).map(|n| n.kind()),
                    Some(NodeKind::Slice { .. })
                )
            }),
            // The display node, so a live text session's uncommitted mode is what
            // the ticks report, as `set_text_sizing` reads it.
            text_sizing: match self.session.display_node(id).map(|n| n.kind()) {
                Some(NodeKind::Text { sizing, .. }) => {
                    Some(u8::try_from(sizing.cell()).unwrap_or(0))
                }
                _ => None,
            },
        }
    }
}
