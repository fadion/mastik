//! The per-frame body: everything the app draws and decides once per pass, in order,
//! with the keyboard-owner ladder that decides who reads this frame's keys.

use super::*;

/// What [`MastikApp::route_keys`] read off this frame's keys for the steps after it.
struct RoutedKeys {
    /// Whether this frame's `Tab` was ours, handed back at [`MastikApp::end_frame`].
    took_tab: bool,
    /// An open context menu's navigation keys.
    nav: Option<crate::ui::Nav>,
    palette_keys: crate::palette::Keys,
    bar_keys: crate::command::Keys,
}

impl MastikApp {
    /// The frame body: everything the app draws and decides, once per pass, as ordered
    /// steps. The keyboard-focus guard is held across all of them and dropped on every
    /// return.
    pub(super) fn frame_body(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // Before any widget runs; dropped after the last, on every return below. A
        // text session's or a path's `Tab` stays the canvas's under an open popover.
        let canvas_tab =
            self.view != View::Dashboard && (self.text.is_some() || self.edited_path().is_some());
        let _focus = crate::ui::KeyboardFocus::begin(&ctx, canvas_tab);
        if !self.begin_frame(ui, &ctx, _frame) {
            return;
        }
        self.merge_font_results(&ctx);
        if self.fullscreen_frame(ui, &ctx) {
            return;
        }
        let keys = self.route_keys(&ctx);
        // A key that brought forward a tab still to be read (`Ctrl+Tab`, `Ctrl+W`
        // onto one) left the scratch session in the fields; it is never drawn.
        if self.placeholder_frame(ui, false, true) {
            return;
        }
        let Some(canvas) = self.draw_editor(ui, &ctx) else {
            return;
        };
        self.draw_overlays(&ctx, canvas, keys.nav, keys.palette_keys, keys.bar_keys);
        self.end_frame(&ctx, keys.took_tab);
    }

    /// The frame's opening, on either screen: `Escape`'s first claims, the theme, the
    /// status pass, the cards above the view branch, the opens from outside, and the
    /// library's whole frame. Whether the editor's frame goes on.
    fn begin_frame(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        _frame: &mut eframe::Frame,
    ) -> bool {
        // A modal or the palette left up by last frame stands over every popover.
        // Every flag read here is drawn, so none is left set behind a skipped panel.
        if self.dialog_is_up() || self.palette.is_some() {
            crate::ui::keep_modal_escape(ctx);
        }
        // A live gesture takes `Escape` before any popup or surface: with a button
        // held, the press cancels what a right-click would (a trackpad has no
        // right button mid-drag) and is spent, so the card hosting the field stays.
        if ctx.input(|i| i.key_pressed(egui::Key::Escape) && i.pointer.any_down())
            && self.cancel_gesture(ctx)
        {
            crate::ui::spend_escape(ctx);
        }
        // Before every key reader: an open popup takes `Escape` and nothing behind it.
        crate::ui::claim_popup_escape(ctx);
        // A push asked for by a menu is this frame's reset's to take; one no door
        // took must not turn a later reset into a push.
        crate::ui::take_push(ctx);
        // Before anything draws a name.
        crate::private::set(self.prefs.private);
        // Before anything paints: an open Settings modal, on either screen, previews
        // its own pick.
        let pref = match (&self.settings, &self.library_settings) {
            (Some(s), _) => s.theme(),
            (None, Some(l)) => l.theme,
            (None, None) => self.prefs.theme,
        };
        // The root `Ui` copied the style before this pass reached here, and every
        // panel inherits it: restyle it too, or this frame's stock widgets keep
        // the old theme.
        if theme::follow(ctx, pref) {
            ui.set_style(ctx.global_style());
        }
        // First: this frame's status writes join one another, not the last frame's.
        self.session.next_status_pass();
        self.session.forget_step_name();
        self.history_pane.hover.clear();
        self.layers_hover = None;
        self.remember_view_switches();
        self.remember_tabs();

        // Before any card: the editor's cards centre on the canvas short of the
        // inspector's column, which floats over the canvas's right.
        let lane = (self.view != View::Dashboard && self.canvas_rect.is_positive())
            .then(|| self.card_lane(ctx));
        crate::ui::set_card_lane(ctx, lane);

        // Above the view branch: a launch can land on either screen.
        self.recovery_modal(ctx);

        // Above the view branch too: the library screen can hold a dirty session.
        self.handle_close_request(ctx);
        self.close_confirmation(ctx);
        // After the close card: a save it asked for can be the one held.
        self.disk_clash_card(ctx);
        self.value_delete_confirmation(ctx);
        self.page_delete_confirmation(ctx);

        // Both screens are the same window, and the updater reports to both bars.
        crate::chrome::resize_zones(ctx, crate::chrome::Chrome::current());
        #[cfg(target_os = "macos")]
        crate::traffic_lights::place(_frame);
        self.updater.poll();

        // Before the dashboard's early return, so a font installed while the library
        // was up is found; the scan lands at the editor's font poll.
        let focused = ui.ctx().input(|i| i.focused);
        if focused && !self.window_focused {
            self.fonts.rescan_system(ui.ctx());
        }
        self.window_focused = focused;

        // The dashboard returns early: no keyboard routing, no panels, no font poll,
        // `disk_results` or ticks (`go_to_dashboard` compensates one). A library file
        // read off the frame lands here, before the screen it switches to is drawn.
        self.poll_open(ui.ctx());
        // Files asked for from outside while the window runs (the OS, a later
        // launch), on either screen, as `mastik <file>` opens them; a modal holds
        // them back, as it does a drop. A later launch also brings the window
        // forward, modal or not.
        if self.os_opens {
            if crate::opens::take_raise() {
                let ctx = ui.ctx();
                if ctx.input(|i| i.viewport().minimized) == Some(true) {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                // Wayland lets no window focus itself without the launch's
                // activation token, which winit cannot use on a running window;
                // the panel's flag at least shows where the file went.
                #[cfg(target_os = "linux")]
                ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                    egui::UserAttentionType::Informational,
                ));
            }
            if !self.modal_is_up() {
                for path in crate::opens::take() {
                    self.open_path(&path);
                }
            }
        }
        // Before every early return, so an export landing behind the library, a
        // tab still being read or present mode is reported when it lands.
        self.poll_exports();
        if self.view == View::Dashboard {
            // The palette is the editor's; one left open must not greet the next file.
            self.palette = None;
            // So is present mode, and the fullscreen it took.
            self.stop_presenting(ui.ctx());
            // No size preview renders behind the library.
            self.size_preview.drop_copy();
            self.dashboard_ui(ui);
            self.cheatsheet_ui(ui.ctx());
            // Last of the library's frame, after every card (the editor's twin is at
            // the end of `end_frame`).
            crate::chrome::above_modal(ui.ctx(), crate::chrome::Chrome::current());
            // Written here too, or the first editor frame would read a stale value.
            self.chrome_focus = ui.ctx().memory(|m| m.focused()).is_some();
            return false;
        }

        // The tab in front is still being read, or could not be: its place, over the
        // active tab's state, which nothing this frame may touch.
        !self.placeholder_frame(ui, false, false)
    }

    /// The background font results, merged before anything shapes text.
    fn merge_font_results(&mut self, ctx: &egui::Context) {
        // Merge background font results; only font data invalidates the shaped-text
        // cache. A bound family is requested when the document changes, since a
        // variable can name a family the open-time walk missed, and so are the fonts
        // for a script the text did not use before. The script walk reads every text
        // layer's content once per revision.
        if self.bound_fonts_at != Some(self.session.revision()) {
            self.bound_fonts_at = Some(self.session.revision());
            let strings = self
                .session
                .doc
                .variables()
                .iter()
                .any(|v| v.kind == mastik_core::VarKind::String);
            let scripts = mastik_core::fallback_fonts::subsets_of(&self.session.doc);
            if strings || scripts != *self.fonts.document_subsets() {
                self.ensure_document_fonts();
            }
        }
        let fonts = self.fonts.poll();
        add_ui_fallbacks(ctx, &fonts.ui_fallbacks);
        if fonts.fonts_registered {
            // Re-shape only when the document names a landed family: the picker
            // fetches preview faces continuously while scrolled.
            if fonts.touches(&self.document_families()) {
                self.session.fonts_changed();
                // The picker's pictures were laid out in the fallback too.
                if let Some(p) = self.kit_picker.as_mut() {
                    p.fonts_changed();
                }
            }
            self.kit_shelf
                .fonts_changed(|families| fonts.touches(families));
            // Not narrowed: a preview miss waits for exactly this face.
            self.previews.retry_misses();
        }
        if fonts.families_changed {
            // A document opened before the font scan landed could not resolve its families.
            self.ensure_document_fonts();
            self.ensure_default_font();
        }
        for family in self.fonts.take_evicted() {
            self.previews.forget(&family);
        }
        if fonts.any() {
            ctx.request_repaint();
        }
    }

    /// Present mode, or the player filling the window: either draws the whole frame and
    /// reads its own keys. Whether one did.
    fn fullscreen_frame(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> bool {
        // Present mode draws its frame and reads its own keys, nothing else. A modal
        // (closing the window asks one) ends it: a modal holds every key.
        if self.presenting.is_some() && self.modal_is_up() {
            self.stop_presenting(ctx);
        }
        if self.presenting.is_some() {
            self.rail.flyout = None;
            self.disk_results();
            self.autosave_tick(ctx);
            self.recovery_tick(ctx);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| self.present_ui(ui));
            return true;
        }
        // The player filling the window is present mode's other branch. A modal
        // (its bar's Export, a disk clash) is drawn over the editor, so the player
        // goes back over the canvas for it, its takes kept.
        if self.modal_is_up()
            && self
                .playing
                .as_ref()
                .is_some_and(|p| p.place == crate::player::Place::Fullscreen)
        {
            self.place_player(ctx, crate::player::Place::Over);
        }
        if self
            .playing
            .as_ref()
            .is_some_and(|p| p.place == crate::player::Place::Fullscreen)
        {
            self.rail.flyout = None;
            self.disk_results();
            self.autosave_tick(ctx);
            self.recovery_tick(ctx);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| self.player_fullscreen_ui(ui));
            return true;
        }
        false
    }

    /// The keyboard-owner ladder: who reads this frame's keys, in order of precedence,
    /// after the edit-run, page and script chores every key reader must follow.
    fn route_keys(&mut self, ctx: &egui::Context) -> RoutedKeys {
        // A pointer press ends any run of coalescing edits: a click is a new intent.
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.session.end_edit_run();
        }
        // An undo or redo that followed its step to another page, last frame.
        self.notice_page_change();
        self.leave_a_scope_the_selection_left();
        // Before every key reader: while a script runs, Escape stops it.
        self.tend_script_run(ctx);
        self.store_held_script_edit();

        // Whether this frame's `Tab` was ours (point editing or a live text session),
        // read before the panels change focus and acted on at the end of the frame.
        let took_tab = (self.edited_path().is_some() || self.text.is_some())
            && !ctx.egui_wants_keyboard_input()
            && ctx.input(|i| i.key_pressed(egui::Key::Tab));

        // Keyboard first, only what the mode admits and no chrome widget owns (see
        // `input::resolve`). An open context menu holds the keyboard
        // (`docs/context-menus.md` §0 R3): Escape closes only the menu, and its
        // navigation keys travel to it as a value.
        let mut nav = None;
        // Before the keymap, which would read the fix card's Enter as "edit the text".
        self.contrast_claim_keys(ctx);
        let mut palette_keys = crate::palette::Keys::default();
        let mut bar_keys = crate::command::Keys::default();
        if self.picking() && !self.modal_is_up() {
            // The bar's Pick focus: the labels take the letters, then its keymap
            // the rest; every other editor key rests.
            let passed = self.leap_keys(ctx);
            for action in input::resolve(ctx, self.keymap_mode(), self.prefs.nudge) {
                self.dispatch(ctx, action);
            }
            self.pick_keys_read(passed);
        } else if let Some(bar) = self.command_bar.as_ref()
            && !self.modal_is_up()
        {
            // The bar's Type focus owns the keyboard as the palette does.
            bar_keys = crate::command::read_keys(ctx, &bar.text);
        } else if self.palette.is_some() && !self.modal_is_up() {
            // The palette owns the keyboard: its keys leave `Events` before its
            // field can read them, and nothing reaches `input::resolve`.
            palette_keys = crate::palette::read_keys(ctx);
        } else if let Some(menu) = self.context_menu.as_mut() {
            if crate::ui::popup_escaped(ctx) {
                if menu.escape() {
                    self.context_menu = None;
                }
            } else {
                nav = crate::ui::read_nav(ctx);
            }
        } else if self.tabs.menu.is_some() {
            // The tab menu holds the keyboard; `Escape` closes only it.
            if crate::ui::popup_escaped(ctx) {
                self.tabs.menu = None;
            } else {
                self.tabs.menu_nav = crate::ui::read_nav(ctx);
            }
        } else if self.modal_is_up() {
            // A modal owns every key; `input::resolve` is no second guard, since a modal
            // of buttons does not make egui want the keyboard.
        } else if self.player_holds_keys() {
            // The player, pressed on last, takes plain and Shift-ed keys; the
            // editor's chords pass to the keymap.
            self.player_keys(ctx);
        } else if self.scripts.holds_keys() {
            // The Scripts window, pressed on last, keeps the keys from the canvas;
            // its open menu holds them as a context menu does.
            self.scripts_keys(ctx);
        } else if crate::ui::modal_escaped(ctx) {
            // The press is a surface's holding the keyboard as a modal does (the
            // chart data grid); it answers the press as it draws.
        } else if crate::ui::popover_escaped(ctx) {
            // The press is a popover's, which closes itself as it draws; no rung pays out.
        } else {
            // A popover or dropdown drawn last frame took its `Escape` before this
            // (`ui::claim_popup_escape`), so a press still here found none: a flag left
            // set behind a skipped panel is dead. Clear it, and let the press pay out.
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.close_inspector_popovers();
                self.open_menu = TopMenu::None;
            }
            // Before the keymap: a tab key moves every key after it to another document.
            if let Some(key) = crate::tabs::read_keys(ctx) {
                self.tab_key(key);
            } else {
                self.compare_overlay_key(ctx);
                // Motion mode's keys are spent first, so the brackets, `Delete` in
                // the focused panel and the arrows over picked keys never also
                // reach the keymap's layer actions.
                if self.motion_mode() {
                    self.motion_keys(ctx);
                }
                for action in input::resolve(ctx, self.keymap_mode(), self.prefs.nudge) {
                    self.dispatch(ctx, action);
                }
            }
        }
        RoutedKeys {
            took_tab,
            nav,
            palette_keys,
            bar_keys,
        }
    }

    /// The editor itself: drops, the right-click cancel, the disk ticks, the side
    /// panels, the canvas and its status bar, the watches, and the inspector's column.
    /// The canvas's rect, or `None` when a tab still being read took the frame.
    fn draw_editor(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) -> Option<egui::Rect> {
        // Dropped files bypass the `egui::Modal` backdrop, so a modal blocks them here.
        if !self.modal_is_up() {
            self.take_dropped_images(ctx);
        }

        // Right-click abandons whatever is in flight, before the UI runs so this
        // frame's widgets know; a strict no-op when nothing is, which leaves the
        // right-click that removes a gradient stop alone.
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary)) {
            self.secondary_press = ctx.pointer_interact_pos();
            // A right-click calls off an armed eyedropper and is spent on it.
            if self.disarm_dropper() {
                self.gesture_cancelled = true;
            }
            self.cancel_gesture(ctx);
        }

        // Before anything reads the state the background writer changes.
        self.disk_results();
        // After this frame's edits, before the panels draw the save dot.
        self.autosave_tick(ctx);
        // After `disk_results`, so a landed save drops the snapshot before a new one.
        self.recovery_tick(ctx);

        // Focus mode overrides the chrome switches without changing them.
        if !self.focus {
            self.tab_strip(ui, true, false);
            // The same for a click on such a tab, under the strip just drawn.
            if self.placeholder_frame(ui, true, true) {
                return None;
            }
            self.top_bar(ui);
            if self.show_layers {
                self.layers_panel(ui);
            }
            // A compare has no tools to choose.
            if self.show_toolbar && self.session.compare.is_none() {
                self.tool_rail(ui);
            } else {
                self.rail.flyout = None;
            }
        } else {
            // A members row the rail is not here to draw closes rather than waits.
            self.rail.flyout = None;
            // No strip, so no tab menu, nor its latch for the canvas to read.
            self.tabs.menu = None;
            self.tabs.menu_was_up = false;
            // The tab strip is the title bar; this brings the window's buttons
            // back on hover at the top edge.
            crate::chrome::focus_strip(ctx, crate::chrome::Chrome::current());
        }

        // Before the canvas, which reads the answer; the note was left by the
        // previous frame's inspector.
        self.fold_chrome_hold(ctx);
        self.fold_opacity_entry(ctx);

        // Before the canvas, placed from last frame's canvas rect, so a pan the map
        // makes reaches this frame's render. Outside the `focus` guard: focus mode keeps
        // it.
        self.minimap_ui(ctx);
        self.size_preview_ui(ctx);
        self.contrast_tick(ctx);

        // Motion mode's scope, clock, keys and playhead, then its timeline under the
        // canvas: after the side panels, so it spans the canvas alone.
        self.motion_tick(ctx);
        self.timeline_rect = None;
        if !self.focus && self.session.compare.is_none() {
            self.timeline_panel(ui);
        }

        // The canvas takes the remaining area; the inspector and picker float over it.
        let canvas = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(color::bg()))
            .show(ui, |ui| {
                self.canvas_ui(ui);
                // After the canvas's own widget, so a badge wins the pointer over it.
                // Chrome on the artwork, so a peek hides them.
                if !self.peeking {
                    self.contrast_badges(ui);
                }
            })
            .response
            .rect;
        match self.status_bar(ctx, canvas, false) {
            Some(StatusAct::CancelExports) => self.cancel_exports(),
            Some(StatusAct::StopScript) => self.stop_script_run(),
            None => {}
        }
        self.contrast_chrome(ctx);
        self.vision_chrome(ctx);

        self.watch_kits(ctx);
        self.watch_disk(ctx);
        self.watch_tokens(ctx);
        self.watch_chart_links(ctx);
        self.poll_chart_read();
        self.poll_imports();
        self.poll_pictures();
        self.tend_retouch();
        // Before the bar and the canvas's next frame read the envelope.
        self.tend_warp();
        if !self.focus {
            // While comparing, the changes card takes the inspector's place.
            if self.session.compare.is_some() {
                self.compare_card(ctx);
            } else {
                self.inspector_panel(ctx);
            }
            self.path_bar(ctx);
            self.picker_ui(ctx);
            self.kit_picker_ui(ctx);
            self.assets_ui(ctx);
            self.assistant_ui(ctx);
            self.assistant_canvas_ui(ctx);
            self.var_browser_ui(ctx);
            self.field_menu_ui(ctx);
            self.var_complete_ui(ctx);
            self.mode_menu_ui(ctx);
            self.style_popups_ui(ctx);
        }
        Some(canvas)
    }

    /// Everything drawn over the editor whatever focus mode hides: the kit dialogs, the
    /// context menu, the palette and the command bar, the boxes and windows, the player
    /// and Settings, then *Copy as PNG*'s hand-off.
    fn draw_overlays(
        &mut self,
        ctx: &egui::Context,
        canvas: egui::Rect,
        nav: Option<crate::ui::Nav>,
        palette_keys: crate::palette::Keys,
        bar_keys: crate::command::Keys,
    ) {
        // Outside the `!focus` guard: shortcuts and the canvas menu open the kit
        // dialogs in focus mode, and every flag `modal_is_up` reads must be drawn.
        self.publish_popover(ctx);
        self.make_local_dialog(ctx);
        self.kits_used_dialog(ctx);
        self.version_history_dialog(ctx);
        self.stop_sharing_dialog(ctx);
        // After every door, so a right-click that replaced the open menu has already
        // written the slot (R4); unguarded, a context menu opens in focus mode.
        self.context_menu_ui(ctx, nav);
        // Unguarded: its chord works in focus mode, over the canvas alone.
        self.palette_ui(ctx, canvas, palette_keys);
        crate::command::log::Log::watch(&mut self.session);
        // Unguarded, as the palette: `:` works in focus mode.
        self.command_bar_ui(ctx, canvas, bar_keys);
        self.scripts_ui(ctx, canvas);
        // Unguarded: it is not in a panel, so it works in focus mode.
        self.batch_rename_ui(ctx, canvas);
        self.clean_up_ui(ctx, canvas);
        self.fill_content_ui(ctx, canvas);
        self.tokens_import_ui(ctx, canvas);
        self.chart_import_ui(ctx, canvas);
        self.chart_data_ui(ctx, canvas);
        self.trace_ui(ctx, canvas);
        self.reduce_ui(ctx, canvas);
        // Unguarded too: in focus mode it keeps to the canvas's own corner.
        self.find_ui(ctx);
        self.colour_review_ui(ctx);
        self.system_health_ui(ctx, canvas);
        self.credits_ui(ctx);
        // Unguarded: a photo asked for before focus mode lands in it.
        self.assets_pass(ctx);
        // Unguarded: a turn keeps running in focus mode.
        self.assistant_pass(ctx);
        self.repeat_ui(ctx);
        self.blend_ui(ctx);
        self.brush_ui(ctx);
        // Unguarded: a prototype plays on over the canvas in focus mode.
        self.player_ui(ctx);
        self.prototype_export_ui(ctx, canvas);
        // After the canvas, whose first visit to a page a step's reveal must follow.
        self.compare_bar(ctx);
        // Last, and unguarded: `Ctrl+,` and the palette open it in focus mode too.
        self.settings_ui(ctx);
        self.cheatsheet_ui(ctx);
        // Last, once every field and verb that copies text this frame has.
        self.poll_png_copy(ctx);
    }

    /// The frame's close: the repaint a click's commit owes, released gestures, the
    /// `Tab` handed back, the window's own controls over a modal, and the focus answer.
    fn end_frame(&mut self, ctx: &egui::Context, took_tab: bool) {
        // A button click's commit requests no repaint of its own.
        if self.pending_edit.is_some() {
            ctx.request_repaint();
        }

        // End of frame, because the release is the event the suppression swallows.
        if ctx.input(|i| !i.pointer.any_down()) {
            self.end_released_gestures();
        }

        // Hand focus back from egui's focus ring after a `Tab` that was ours, or the
        // next `Tab` would be dropped as chrome-focused. Not consumable earlier: egui
        // moves focus while the panels are built.
        if took_tab && let Some(focused) = ctx.memory(|m| m.focused()) {
            ctx.memory_mut(|m| m.surrender_focus(focused));
        }

        // Last, once every card and the bar are laid: a modal otherwise leaves no way
        // to move, resize or close the window.
        crate::chrome::above_modal(ctx, crate::chrome::Chrome::current());

        // After the `Tab` surrender, or the next `Escape` would think a field had the keyboard.
        self.chrome_focus = ctx.memory(|m| m.focused()).is_some();
    }
}
