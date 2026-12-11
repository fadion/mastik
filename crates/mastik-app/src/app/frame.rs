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
        let canvas_tab = self.view != View::Dashboard
            && (self.doc_now.text.is_some() || self.edited_path().is_some());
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
        let pref = match (&self.modals.settings, &self.library_settings) {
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
        self.layers.hover = None;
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
        crate::platform::chrome::resize_zones(ctx, crate::platform::chrome::Chrome::current());
        #[cfg(target_os = "macos")]
        crate::platform::traffic_lights::place(_frame);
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
            crate::platform::one_window::asking_to_close(self.modals.confirming_close);
            if crate::platform::opens::take_raise() {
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
                for path in crate::platform::opens::take() {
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
            crate::platform::chrome::above_modal(
                ui.ctx(),
                crate::platform::chrome::Chrome::current(),
            );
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
                if let Some(p) = self.kits.picker.as_mut() {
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
                .is_some_and(|p| p.place == crate::modes::player::Place::Fullscreen)
        {
            self.place_player(ctx, crate::modes::player::Place::Over);
        }
        if self
            .playing
            .as_ref()
            .is_some_and(|p| p.place == crate::modes::player::Place::Fullscreen)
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
        let took_tab = (self.edited_path().is_some() || self.doc_now.text.is_some())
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
            if self.switches.layers {
                self.layers_panel(ui);
            }
            // A compare has no tools to choose.
            if self.switches.toolbar && self.session.compare.is_none() {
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
            crate::platform::chrome::focus_strip(ctx, crate::platform::chrome::Chrome::current());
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
        crate::platform::chrome::above_modal(ctx, crate::platform::chrome::Chrome::current());

        // After the `Tab` surrender, or the next `Escape` would think a field had the keyboard.
        self.chrome_focus = ctx.memory(|m| m.focused()).is_some();
    }
}

#[cfg(test)]
mod context_menu_rule_tests {
    //! The four context-menu rules of `context-menus.md` §10: R1's spent click, R4's
    //! replacement, R3's single rung, and no document action while a menu is open.
    //! They span frames and subsystems, so they live here, not in `menu.rs`.
    use super::MastikApp;
    use crate::app::library_wiring_tests::whole_frame;
    use crate::app::verbs::ungroup_tests::app_with_two_groups;
    use crate::tools::Tool;
    use mastik_core::{Document, NodeId};

    /// A secondary press or release as one event.
    fn secondary(at: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A key press with no modifiers.
    fn key(k: egui::Key) -> egui::Event {
        egui::Event::Key {
            key: k,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    /// Right-click the canvas at `at`, one event per frame, and leave the menu up.
    ///
    /// The warm-up frame matters: egui resolves a press against last frame's widget rects.
    fn right_click(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        whole_frame(ctx, app, Vec::new());
        whole_frame(ctx, app, vec![egui::Event::PointerMoved(at)]);
        whole_frame(ctx, app, vec![secondary(at, true)]);
        whole_frame(ctx, app, vec![secondary(at, false)]);
    }

    /// R1: a right-click opens its menu on the release, not the press (`context-menus.md` §1).
    ///
    /// flip: `canvas_context_menu` reading `button_pressed(Secondary)` instead of `secondary_clicked()` → fails at the press assertion
    #[test]
    fn a_right_click_opens_its_menu_on_the_release_and_not_on_the_press() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _, _) = app_with_two_groups(&ctx);
        let at = egui::pos2(660.0, 410.0);

        whole_frame(&ctx, &mut app, Vec::new());
        whole_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
        assert!(
            app.context_menu.is_none(),
            "the fixture is not in the state this test is about"
        );

        whole_frame(&ctx, &mut app, vec![secondary(at, true)]);
        assert!(
            app.context_menu.is_none(),
            "R1: the press cancels, it does not open — a menu here is one the \
             release would land inside of"
        );

        whole_frame(&ctx, &mut app, vec![secondary(at, false)]);
        let menu = app.context_menu.as_ref().expect("R1: the release opens it");
        assert_eq!(
            menu.at, at,
            "and it opens at the press position, which is why `secondary_press` \
             is recorded on the way past"
        );
    }

    /// Under *Right-click to pan* a right-button drag pans the canvas and opens no
    /// menu; with the setting off the same drag leaves the camera where it was.
    ///
    /// flip: `right_pan` ignoring `CanvasPrefs::right_pan` → fails at "off, a right
    /// drag does not pan".
    #[test]
    fn a_right_drag_pans_only_under_the_setting() {
        let drag = |on: bool| {
            let ctx = crate::theme::test_context();
            let (mut app, _, _, _) = app_with_two_groups(&ctx);
            app.prefs.canvas.right_pan = on;
            let at = egui::pos2(660.0, 410.0);
            whole_frame(&ctx, &mut app, Vec::new());
            whole_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
            let before = app.session.camera.center;
            whole_frame(&ctx, &mut app, vec![secondary(at, true)]);
            for step in 1..=6 {
                let p = at + egui::vec2(20.0 * step as f32, 0.0);
                whole_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(p)]);
            }
            whole_frame(
                &ctx,
                &mut app,
                vec![secondary(at + egui::vec2(120.0, 0.0), false)],
            );
            (
                before,
                app.session.camera.center,
                app.context_menu.is_some(),
            )
        };
        let (before, after, menu) = drag(true);
        assert!(
            after.x < before.x - 1.0,
            "on, a right drag to the right moves the view's centre left: {before:?} → {after:?}"
        );
        assert!(!menu, "and a drag opens no menu");
        let (before, after, _) = drag(false);
        assert_eq!(before, after, "off, a right drag does not pan");
    }

    /// R1's other half: a right-click that cancels a gesture is spent (opens no menu
    /// and selects nothing), and the next one opens a menu. The marquee leaves the
    /// pointer over the first group while the second is selected.
    ///
    /// flip: deleting `canvas_context_menu`'s `if self.gesture_cancelled { return; }` → fails at "and it selected nothing"
    #[test]
    fn a_right_click_that_cancels_a_gesture_is_spent_and_the_next_one_opens() {
        let primary = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let ctx = crate::theme::test_context();
        let (mut app, g1, g2, made) = app_with_two_groups(&ctx);
        whole_frame(&ctx, &mut app, Vec::new());
        app.session.selection.set(vec![g2]);
        let ppp = ctx.pixels_per_point();
        let canvas = app.canvas_rect;
        let empty = app.to_screen(mastik_core::kurbo::Point::new(200.0, 200.0), canvas, ppp);
        let over_g1 = app.to_screen(
            app.session
                .preview_world_bounds(made[0])
                .expect("a rect")
                .center(),
            canvas,
            ppp,
        );
        assert!(
            canvas.contains(empty) && canvas.contains(over_g1),
            "the fixture's points are on the canvas: {empty:?} {over_g1:?} in {canvas:?}"
        );

        whole_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(empty)]);
        whole_frame(&ctx, &mut app, vec![primary(empty, true)]);
        for step in 1..=4 {
            let t = step as f32 / 4.0;
            whole_frame(
                &ctx,
                &mut app,
                vec![egui::Event::PointerMoved(empty.lerp(over_g1, t))],
            );
        }
        assert!(
            !matches!(app.doc_now.drag, crate::gesture::Drag::None),
            "the fixture reached the state: a marquee is in flight"
        );

        whole_frame(&ctx, &mut app, vec![secondary(over_g1, true)]);
        whole_frame(&ctx, &mut app, vec![secondary(over_g1, false)]);
        assert!(
            app.context_menu.is_none(),
            "the cancelling click opens no menu"
        );
        assert_eq!(
            app.session.selection.ids(),
            &[g2],
            "and it selected nothing — not the group it landed on ({g1:?})"
        );

        whole_frame(&ctx, &mut app, vec![primary(over_g1, false)]);
        whole_frame(&ctx, &mut app, vec![secondary(over_g1, true)]);
        whole_frame(&ctx, &mut app, vec![secondary(over_g1, false)]);
        assert!(
            app.context_menu.is_some(),
            "and the next right-click, with nothing in flight, opens one"
        );
    }

    /// R1 for a pencil stroke: the right-click that drops the stroke is spent, so
    /// its release opens no menu and selects nothing.
    ///
    /// flip: `cancel_gesture`'s pencil arm returning without `gesture_cancelled`
    /// → fails at "the dropping click opens no menu".
    #[test]
    fn a_right_click_that_drops_a_pencil_stroke_opens_no_menu() {
        let primary = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let ctx = crate::theme::test_context();
        let (mut app, _, g2, made) = app_with_two_groups(&ctx);
        whole_frame(&ctx, &mut app, Vec::new());
        app.choose_tool(Tool::Pencil);
        app.session.selection.set(vec![g2]);
        whole_frame(&ctx, &mut app, Vec::new());
        let ppp = ctx.pixels_per_point();
        let canvas = app.canvas_rect;
        let empty = app.to_screen(mastik_core::kurbo::Point::new(200.0, 200.0), canvas, ppp);
        let over_g1 = app.to_screen(
            app.session
                .preview_world_bounds(made[0])
                .expect("a rect")
                .center(),
            canvas,
            ppp,
        );
        whole_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(empty)]);
        whole_frame(&ctx, &mut app, vec![primary(empty, true)]);
        for step in 1..=4 {
            let t = step as f32 / 4.0;
            whole_frame(
                &ctx,
                &mut app,
                vec![egui::Event::PointerMoved(empty.lerp(over_g1, t))],
            );
        }
        assert!(
            app.doc_now.pencil.is_some(),
            "fixture: a stroke is in flight"
        );
        whole_frame(&ctx, &mut app, vec![secondary(over_g1, true)]);
        whole_frame(&ctx, &mut app, vec![secondary(over_g1, false)]);
        assert!(app.doc_now.pencil.is_none(), "the stroke was dropped");
        assert!(
            app.context_menu.is_none(),
            "the dropping click opens no menu"
        );
        assert_eq!(app.session.selection.ids(), &[g2], "and selects nothing");
    }

    /// R4: the right-click that opens the next menu replaces the last one; the
    /// dismissal and the open run in one frame, and the wrong order leaves no menu.
    ///
    /// flip: an early `if self.context_menu.is_some() { return; }` in `open_context_menu` → fails at the `expect` with `None`
    #[test]
    fn a_second_right_click_replaces_the_open_menu_rather_than_closing_it() {
        let ctx = crate::theme::test_context();
        let (mut app, _, _, _) = app_with_two_groups(&ctx);
        let first = egui::pos2(400.0, 300.0);
        let second = egui::pos2(900.0, 200.0);

        right_click(&ctx, &mut app, first);
        assert_eq!(
            app.context_menu.as_ref().map(|m| m.at),
            Some(first),
            "the fixture is not in the state this test is about"
        );

        right_click(&ctx, &mut app, second);
        let menu = app
            .context_menu
            .as_ref()
            .expect("R4: the second right-click replaces the menu, it does not cancel it");
        assert_eq!(
            menu.at, second,
            "and the menu that is up is the new one — the slot holds one, ever"
        );
    }

    /// R3: one Escape over a menu opened by a real right-click closes the menu and
    /// keeps the selection underneath.
    ///
    /// flip: running `input::resolve` in the menu arm after `self.context_menu = None` → fails at the selection assertion (the menu closes either way)
    #[test]
    fn escape_over_a_menu_closes_the_menu_and_keeps_the_selection() {
        let ctx = crate::theme::test_context();
        let (mut app, g1, g2, _) = app_with_two_groups(&ctx);
        let before = app.session.selection.ids().to_vec();
        assert_eq!(
            before,
            vec![g1, g2],
            "the fixture is not in the state this test is about — an empty \
             selection would make the assertion below true of nothing"
        );

        right_click(&ctx, &mut app, egui::pos2(660.0, 410.0));
        assert!(app.context_menu.is_some(), "a menu to escape from");

        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(app.context_menu.is_none(), "R3: the press closed the menu");
        assert_eq!(
            app.session.selection.ids(),
            before.as_slice(),
            "R3: and it closed only the menu — the selection is the rung \
             underneath and one press does not pay out two"
        );
    }

    /// R3 with the whole ladder underneath: one Escape over a menu leaves the
    /// selection, `entered_group` and the tool untouched.
    ///
    /// flip: the dispatch loop over `input::resolve` in the menu arm after `self.context_menu = None` → fails at the `entered_group` assertion
    #[test]
    fn escape_over_a_menu_keeps_the_entered_group_and_the_tool_as_well() {
        let ctx = crate::theme::test_context();
        let (mut app, g1, _, _) = app_with_two_groups(&ctx);
        app.enter_container(g1, None);
        app.choose_tool(Tool::Node);
        let selection = app.session.selection.ids().to_vec();
        assert_eq!(
            app.entered_group,
            Some(g1),
            "the fixture is not in the state this test is about — with no group \
             entered the assertion below is true of nothing"
        );
        assert_eq!(app.tool, Tool::Node, "nor with the tool left on Select");
        assert!(
            !selection.is_empty(),
            "and entering a group selects something inside it"
        );

        right_click(&ctx, &mut app, egui::pos2(660.0, 410.0));
        assert!(app.context_menu.is_some(), "a menu to escape from");

        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(app.context_menu.is_none(), "R3: the press closed the menu");
        assert_eq!(
            app.entered_group,
            Some(g1),
            "R3: and it closed only the menu — the group scope is the rung \
             directly underneath and one press does not pay out two"
        );
        assert_eq!(
            app.tool,
            Tool::Node,
            "R3: the tool is a rung below that and is not reached either"
        );
        assert_eq!(
            app.session.selection.ids(),
            selection.as_slice(),
            "R3: and the selection, which is the bottom of the ladder"
        );
    }

    /// No document action fires while a menu is open: `Delete` over a menu leaves
    /// the node set and the dirty flag unchanged (the flag covers an undone edit).
    ///
    /// flip: running `input::resolve` in the menu arm's `else` → fails at the node-count assertion
    #[test]
    fn a_keystroke_does_not_reach_the_document_while_a_menu_is_open() {
        let ctx = crate::theme::test_context();
        let (mut app, g1, _, made) = app_with_two_groups(&ctx);
        app.session.selection.set(vec![g1]);
        let before = node_count(&app);
        let dirty = app.session.is_dirty();

        right_click(&ctx, &mut app, egui::pos2(660.0, 410.0));
        assert!(
            app.context_menu.is_some(),
            "the fixture is not in the state this test is about"
        );

        whole_frame(&ctx, &mut app, vec![key(egui::Key::Delete)]);
        assert_eq!(
            node_count(&app),
            before,
            "the menu holds the keyboard: `Delete` must not reach the document \
             while a menu is offering its own row for the same verb"
        );
        assert_eq!(
            app.session.is_dirty(),
            dirty,
            "and nothing else reached it either — a delete undone before this \
             line would leave the count alone and move this"
        );
        assert!(
            app.session.doc.get(made[0]).is_some(),
            "the layer the menu was pointing at is still there"
        );
    }

    /// Every node reachable from the document's root, counted by walking.
    fn node_count(app: &MastikApp) -> usize {
        fn walk(doc: &Document, id: NodeId, n: &mut usize) {
            let Some(node) = doc.get(id) else { return };
            *n += 1;
            for c in node.children() {
                walk(doc, *c, n);
            }
        }
        let mut n = 0;
        walk(&app.session.doc, app.session.doc.first_page(), &mut n);
        n
    }

    fn probe_app(ctx: &egui::Context) -> (MastikApp, NodeId) {
        use mastik_core::{NodeKind, Operation, Stroke, Transaction};
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session
            .try_commit(Transaction(vec![
                Operation::SetStrokes {
                    id,
                    strokes: mastik_core::item::keyed_by_position([Stroke {
                        width: 2.0,
                        ..Default::default()
                    }]),
                },
                Operation::SetEffects {
                    id,
                    effects: mastik_core::item::keyed_by_position([mastik_core::Effect::new(
                        mastik_core::EffectKind::DropShadow(Default::default()),
                    )]),
                },
                Operation::SetExports {
                    id,
                    exports: mastik_core::item::keyed_by_position([mastik_core::ExportSpec::new(
                        mastik_core::ExportFormat::Png,
                        mastik_core::ExportScale::Times(1.0),
                    )]),
                },
            ]))
            .expect("a stroke, an effect and an export to draw");
        app.session.selection.set_one(id);
        (app, id)
    }

    /// A text node, for the one popover a shape cannot reach.
    fn probe_text_app(ctx: &egui::Context) -> MastikApp {
        use mastik_core::{NodeKind, Operation, Transaction};
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Text {
                content: "hello".into(),
                style: Box::default(),
                spans: Default::default(),
                para_spans: Default::default(),
                paragraph: Default::default(),
                block: Default::default(),
                sizing: mastik_core::TextSizing::Auto,
                on_path: None,
                on_path_flip: false,
                on_path_offset: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("a text node");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app
    }

    /// One `Escape` closes each of the five popovers and pays out no rung of the
    /// ladder; the no-popover control proves `Escape` still pays out.
    ///
    /// flip: removing the `ui::popover_escaped` arm from `route_keys` → fails at `stroke_menu`'s tool assertion
    /// flip: the arm swallowing every key → fails at "a tool letter still reaches the keymap"
    #[test]
    fn escape_over_a_popover_closes_it_and_pays_out_no_rung() {
        use crate::tools::Tool;

        let case = |name: &str,
                    mut app: MastikApp,
                    ctx: &egui::Context,
                    open: &dyn Fn(&mut MastikApp),
                    up: &dyn Fn(&MastikApp) -> bool| {
            app.tool = Tool::Rect;
            // Rects resolve a frame late, so an unsettled frame dismisses the popover early.
            whole_frame(ctx, &mut app, Vec::new());
            open(&mut app);
            whole_frame(ctx, &mut app, Vec::new());
            assert!(
                up(&app),
                "{name}: the fixture is not in the state this case is about — a \
                 popover nothing draws answers every key the same way"
            );

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(!up(&app), "{name}: Escape closes the popover");
            assert_eq!(
                app.tool,
                Tool::Rect,
                "{name}: and the press is spent on it — the tool is the rung \
                 underneath and one press does not pay out two"
            );

            open(&mut app);
            whole_frame(ctx, &mut app, Vec::new());
            assert!(up(&app), "{name}: reopened for the second half");
            whole_frame(ctx, &mut app, vec![key(egui::Key::E)]);
            assert_eq!(
                app.tool,
                Tool::Ellipse,
                "{name}: a tool letter still reaches the keymap over an open popover"
            );
        };

        let ctx = crate::theme::test_context();
        case(
            "stroke_menu",
            probe_app(&ctx).0,
            &ctx,
            &|a| a.popovers.stroke_menu = Some(0),
            &|a| a.popovers.stroke_menu.is_some(),
        );
        case(
            "effect_menu",
            probe_app(&ctx).0,
            &ctx,
            &|a| {
                let id = a.session.selection.ids()[0];
                a.popovers.effect_menu = Some((id, 0));
            },
            &|a| a.popovers.effect_menu.is_some(),
        );
        case(
            "type_menu",
            probe_text_app(&ctx),
            &ctx,
            &|a| a.popovers.type_menu = Some(crate::app::TypeTab::Character),
            &|a| a.popovers.type_menu.is_some(),
        );
        case(
            "export_menu",
            probe_app(&ctx).0,
            &ctx,
            &|a| a.popovers.export_menu = true,
            &|a| a.popovers.export_menu,
        );
        case(
            "export_row_open",
            probe_app(&ctx).0,
            &ctx,
            &|a| a.popovers.export_row = Some(0),
            &|a| a.popovers.export_row.is_some(),
        );

        let mut app = probe_app(&ctx).0;
        app.tool = Tool::Rect;
        whole_frame(&ctx, &mut app, Vec::new());
        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert_eq!(
            app.tool,
            Tool::Select,
            "with nothing open the press reaches the ladder and drops the tool — \
             without this the five cases above pass against an `escape` that has \
             stopped working entirely"
        );
    }

    /// A popover flag nothing is drawing does not own `Escape` (B: the selection
    /// leaves the text layer; A: focus mode hides the inspector).
    ///
    /// flip: `claim_popup_escape` giving a popover the press without its `keep_popover_escape` → fails case B at "the press reaches the ladder"
    /// flip: dropping the dead-flag clearing → fails at "and the dead flag is cleared"
    #[test]
    fn a_popover_flag_nothing_draws_does_not_own_escape() {
        use crate::input::ViewSwitch;
        use crate::tools::Tool;
        let ctx = crate::theme::test_context();

        let mut app = probe_text_app(&ctx);
        app.tool = Tool::Rect;
        whole_frame(&ctx, &mut app, Vec::new());
        app.popovers.type_menu = Some(crate::app::TypeTab::Character);
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            app.popovers.type_menu.is_some(),
            "the popover is up over the text"
        );
        app.session.selection.clear();
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            app.popovers.type_menu.is_some(),
            "the fixture reached the state: the flag survives with nothing drawing it"
        );
        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert_eq!(app.tool, Tool::Select, "the press reaches the ladder");
        assert!(
            app.popovers.type_menu.is_none(),
            "and the dead flag is cleared"
        );

        let mut app = probe_text_app(&ctx);
        whole_frame(&ctx, &mut app, Vec::new());
        app.popovers.type_menu = Some(crate::app::TypeTab::Character);
        whole_frame(&ctx, &mut app, Vec::new());
        app.set_view_switch(ViewSwitch::Focus, true);
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            app.focus && app.popovers.type_menu.is_some(),
            "the fixture reached the state: in focus mode, with the flag still set"
        );
        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(
            !app.focus,
            "one Escape leaves focus mode, as its toast says"
        );
    }

    /// The type popover is drawn in its new place on the very frame its height
    /// changes, not one frame later.
    ///
    /// flip: `type_menu_popup` without its `ui::settle_size` → fails at "the first frame already has it"
    #[test]
    fn the_type_popover_takes_its_new_height_on_the_frame_its_rows_change() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = probe_text_app(&ctx);
        let area = egui::Id::unique("type-menu");
        let rect = |ctx: &egui::Context| {
            ctx.memory(|m| m.area_rect(area))
                .unwrap_or(egui::Rect::NOTHING)
        };
        app.popovers.type_menu = Some(crate::app::TypeTab::Character);
        for _ in 0..4 {
            whole_frame(&ctx, &mut app, Vec::new());
        }
        let before = rect(&ctx);
        app.popovers.type_menu = Some(crate::app::TypeTab::Block);
        whole_frame(&ctx, &mut app, Vec::new());
        let first = rect(&ctx);
        for _ in 0..3 {
            whole_frame(&ctx, &mut app, Vec::new());
        }
        let settled = rect(&ctx);
        assert!(
            (before.height() - settled.height()).abs() > 4.0,
            "the fixture reached the state: the tabs differ in height ({before:?} vs {settled:?})"
        );
        assert!(
            (first.min - settled.min).length() < 0.5
                && (first.height() - settled.height()).abs() < 0.5,
            "the first frame already has it: {first:?} vs {settled:?}"
        );
    }

    /// With an inspector dropdown open, one `Escape` closes the dropdown and keeps
    /// the selection; the next press deselects as usual.
    ///
    /// flip: `frame_body` not calling `ui::claim_popup_escape` → fails at "the selection stays"
    #[test]
    fn escape_over_an_inspector_dropdown_closes_only_the_dropdown() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = probe_app(&ctx);
        whole_frame(&ctx, &mut app, Vec::new());
        whole_frame(&ctx, &mut app, Vec::new());
        let menu = egui::Id::unique("blend-menu");
        egui::Popup::open_id(&ctx, menu);
        whole_frame(&ctx, &mut app, Vec::new());
        whole_frame(&ctx, &mut app, Vec::new());
        assert!(
            egui::Popup::is_id_open(&ctx, menu),
            "fixture: the Layer card's blend dropdown is drawn and open"
        );

        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(
            !egui::Popup::is_id_open(&ctx, menu),
            "Escape closes the dropdown"
        );
        assert_eq!(app.session.selection.ids(), [id], "the selection stays");

        whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
        assert!(
            app.session.selection.is_empty(),
            "with nothing open the next press deselects"
        );
    }

    /// One frame of the whole app, answering what it drew.
    fn drawn_frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1320.0, 820.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    /// Where the text run `face` (a dropdown's glyph and word) was drawn.
    fn face_at(out: &egui::FullOutput, glyph: &str, word: &str) -> Option<egui::Pos2> {
        out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t)
                if t.galley.job.text.starts_with(glyph) && t.galley.job.text.ends_with(word) =>
            {
                Some(t.galley.rect.translate(t.pos.to_vec2()).center())
            }
            _ => None,
        })
    }

    /// The middle of the first control drawn under the eyebrow `label`: the stroke
    /// popover's start dropdown under *ENDS*, whose face is a drawing, not words.
    fn first_under(out: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
        let below = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.job.text == label => Some(t.pos.y),
            _ => None,
        })?;
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if r.rect.top() > below && r.rect.height() >= 24.0 => {
                    Some(r.rect)
                }
                _ => None,
            })
            .min_by(|a, b| {
                a.top()
                    .total_cmp(&b.top())
                    .then(a.left().total_cmp(&b.left()))
            })
            .map(|r| r.center())
    }

    /// `probe_app`'s layer as an open line, so the stroke popover has ends.
    fn probe_line_app(ctx: &egui::Context) -> (MastikApp, NodeId) {
        use mastik_core::{NodeKind, Operation, Stroke, Transaction};
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind: NodeKind::Line {
                    end: mastik_core::kurbo::Point::new(100.0, 0.0),
                },
                transform: None,
                name: None,
            },
            Operation::SetStrokes {
                id,
                strokes: mastik_core::item::keyed_by_position([Stroke {
                    width: 2.0,
                    ..Default::default()
                }]),
            },
        ]))
        .expect("a stroked line");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        (app, id)
    }

    /// Escape over the stroke and the type popover closes the popover and keeps the
    /// selection; the next press deselects.
    /// flip: the popovers' end not closing on `ui::popover_escaped` → fails at "Escape
    /// closes the popover".
    /// flip: `route_keys` without its `ui::popover_escaped` arm → fails at "the
    /// selection stays".
    #[test]
    fn escape_over_a_popover_closes_it_and_keeps_the_selection() {
        let case = |name: &str,
                    (mut app, id): (MastikApp, NodeId),
                    ctx: &egui::Context,
                    open: &dyn Fn(&mut MastikApp),
                    up: &dyn Fn(&MastikApp) -> bool| {
            whole_frame(ctx, &mut app, Vec::new());
            open(&mut app);
            whole_frame(ctx, &mut app, Vec::new());
            whole_frame(ctx, &mut app, Vec::new());
            assert!(up(&app), "{name}: fixture: the popover is drawn open");

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(!up(&app), "{name}: Escape closes the popover");
            assert_eq!(
                app.session.selection.ids(),
                [id],
                "{name}: the selection stays"
            );

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(
                app.session.selection.is_empty(),
                "{name}: with nothing open the next press deselects"
            );
        };
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        case(
            "stroke",
            probe_app(&ctx),
            &ctx,
            &|a| a.popovers.stroke_menu = Some(0),
            &|a| a.popovers.stroke_menu.is_some(),
        );
        let text = probe_text_app(&ctx);
        let id = text.session.selection.ids()[0];
        case(
            "type",
            (text, id),
            &ctx,
            &|a| a.popovers.type_menu = Some(crate::app::TypeTab::Character),
            &|a| a.popovers.type_menu.is_some(),
        );
    }

    /// With a dropdown open inside the stroke or the type popover, one Escape closes
    /// the dropdown alone; the next closes the popover, and only the third deselects.
    /// flip: `claim_popup_escape` giving a popover the press while a popup is open →
    /// fails at "the popover stays".
    #[test]
    fn escape_over_a_dropdown_in_a_popover_closes_only_the_dropdown() {
        use crate::theme::icon;
        let case = |name: &str,
                    (mut app, id): (MastikApp, NodeId),
                    ctx: &egui::Context,
                    open: &dyn Fn(&mut MastikApp),
                    up: &dyn Fn(&MastikApp) -> bool,
                    find: &dyn Fn(&egui::FullOutput) -> Option<egui::Pos2>| {
            whole_frame(ctx, &mut app, Vec::new());
            open(&mut app);
            whole_frame(ctx, &mut app, Vec::new());
            whole_frame(ctx, &mut app, Vec::new());
            let out = drawn_frame(ctx, &mut app, Vec::new());
            let at = find(&out).unwrap_or_else(|| panic!("{name}: fixture: the dropdown is drawn"));
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            whole_frame(ctx, &mut app, vec![egui::Event::PointerMoved(at)]);
            whole_frame(ctx, &mut app, vec![press(true)]);
            whole_frame(ctx, &mut app, vec![press(false)]);
            whole_frame(ctx, &mut app, Vec::new());
            assert!(
                up(&app) && egui::Popup::is_any_open(ctx),
                "{name}: fixture: the dropdown is open inside the popover"
            );

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(
                !egui::Popup::is_any_open(ctx),
                "{name}: Escape closes the dropdown"
            );
            assert!(up(&app), "{name}: the popover stays");
            assert_eq!(
                app.session.selection.ids(),
                [id],
                "{name}: the selection stays"
            );

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(!up(&app), "{name}: the next press closes the popover");
            assert_eq!(app.session.selection.ids(), [id], "{name}: and only it");

            whole_frame(ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(
                app.session.selection.is_empty(),
                "{name}: the third press deselects"
            );
        };
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        case(
            "stroke",
            probe_line_app(&ctx),
            &ctx,
            &|a| a.popovers.stroke_menu = Some(0),
            &|a| a.popovers.stroke_menu.is_some(),
            &|out| first_under(out, "ENDS"),
        );
        let text = probe_text_app(&ctx);
        let id = text.session.selection.ids()[0];
        case(
            "type",
            (text, id),
            &ctx,
            &|a| a.popovers.type_menu = Some(crate::app::TypeTab::Character),
            &|a| a.popovers.type_menu.is_some(),
            &|out| face_at(out, icon::TRANSLATE, "None"),
        );
    }

    /// Escape over a surface standing above an open popover (the palette, the command
    /// bar, a modal dialog) closes that surface alone; the popover and the selection
    /// stay, and the next press closes the popover.
    /// flip: `frame_body` not asking `ui::keep_modal_escape` for `dialog_is_up` →
    /// fails at "the popover under it stays" for the dialog (for the palette, likewise).
    /// flip: `command_bar_ui` not calling `ui::keep_modal_escape` → fails there for the
    /// command bar; calling it on the frame the bar closes → fails at "the next press".
    #[test]
    fn escape_over_a_surface_above_a_popover_closes_only_the_surface() {
        let case = |name: &str,
                    open: &dyn Fn(&mut MastikApp, &egui::Context),
                    up: &dyn Fn(&MastikApp) -> bool| {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, id) = probe_app(&ctx);
            whole_frame(&ctx, &mut app, Vec::new());
            open(&mut app, &ctx);
            // Opening one closes the popovers; one left open is the case asked about.
            app.popovers.stroke_menu = Some(0);
            for _ in 0..3 {
                whole_frame(&ctx, &mut app, Vec::new());
            }
            assert!(
                up(&app) && app.popovers.stroke_menu.is_some(),
                "{name}: fixture: the surface stands over the open popover"
            );

            whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(!up(&app), "{name}: Escape closes the surface");
            assert!(
                app.popovers.stroke_menu.is_some(),
                "{name}: the popover under it stays"
            );
            assert_eq!(
                app.session.selection.ids(),
                [id],
                "{name}: the selection stays"
            );

            whole_frame(&ctx, &mut app, vec![key(egui::Key::Escape)]);
            assert!(
                app.popovers.stroke_menu.is_none(),
                "{name}: the next press closes the popover"
            );
            assert_eq!(app.session.selection.ids(), [id], "{name}: and only it");
        };
        case("palette", &|a, ctx| a.toggle_palette(ctx), &|a| {
            a.palette.is_some()
        });
        case("command bar", &|a, _| a.open_command_bar(), &|a| {
            a.command_bar.is_some()
        });
        case("dialog", &|a, _| a.modals.confirming_close = true, &|a| {
            a.modals.confirming_close
        });
    }
}
