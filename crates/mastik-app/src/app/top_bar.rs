//! The editor's top bar: breadcrumb and save dot, the right-hand cluster, the zoom
//! readout, and the View, Snap and Tools dropdowns with the dropdown frame they share.

use super::*;

/// A row of the top bar's Tools menu ([`MastikApp::tools_menu`]), in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ToolsRow {
    Scripts,
    DataTables,
    CheckContrast,
    SimulateVision,
    ColourReview,
    SystemHealth,
    FindReplace,
    BatchRename,
    FillContent,
    CleanUp,
    RemoveUnusedImages,
}

impl ToolsRow {
    pub(super) const ALL: [ToolsRow; 11] = [
        ToolsRow::Scripts,
        ToolsRow::DataTables,
        ToolsRow::CheckContrast,
        ToolsRow::SimulateVision,
        ToolsRow::ColourReview,
        ToolsRow::SystemHealth,
        ToolsRow::FindReplace,
        ToolsRow::BatchRename,
        ToolsRow::FillContent,
        ToolsRow::CleanUp,
        ToolsRow::RemoveUnusedImages,
    ];

    /// Every label a row can wear, with its chord, for the menu's width: a check
    /// that is on renames its row (`STOP_CONTRAST`, `STOP_VISION`), and the menu
    /// must fit that too and keep one width as the checks toggle.
    pub(super) fn measured() -> Vec<(&'static str, Option<&'static str>)> {
        ToolsRow::ALL
            .iter()
            .map(|r| (r.label(), r.accel()))
            .chain([
                (crate::modes::contrast::STOP_CONTRAST, None),
                (crate::modes::vision::STOP_VISION, None),
                // The size it would free sits in the chord's slot.
                (ToolsRow::RemoveUnusedImages.label(), Some("999.9 MB")),
                // The document's coverage sits there too.
                (ToolsRow::SystemHealth.label(), Some("100%")),
            ])
            .collect()
    }

    /// The registry's label, except *Find and replace…*: the palette's two rows
    /// name the box's two doors, and here one row opens it.
    pub(super) fn label(self) -> &'static str {
        use crate::menu::Item;
        match self {
            ToolsRow::Scripts => Item::Scripts.spec().label,
            ToolsRow::DataTables => Item::DataTables.spec().label,
            ToolsRow::CheckContrast => Item::CheckContrast.spec().label,
            ToolsRow::SimulateVision => Item::SimulateVision.spec().label,
            ToolsRow::ColourReview => Item::ColourReview.spec().label,
            ToolsRow::SystemHealth => Item::SystemHealth.spec().label,
            ToolsRow::FindReplace => "Find and replace…",
            ToolsRow::BatchRename => Item::BatchRename.spec().label,
            ToolsRow::CleanUp => Item::CleanUp.spec().label,
            ToolsRow::FillContent => Item::FillContent.spec().label,
            ToolsRow::RemoveUnusedImages => Item::RemoveUnusedImages.spec().label,
        }
    }

    /// The chord a bulk edit shows, from the keymap; the checks have none.
    pub(super) fn accel(self) -> Option<&'static str> {
        use crate::menu::Item;
        match self {
            ToolsRow::FindReplace => Item::FindText.spec().accel,
            ToolsRow::BatchRename => Item::BatchRename.spec().accel,
            _ => None,
        }
    }
}

/// A zoom typed as `150`, `150%` or `37.5 %`; `None` for anything that is not a
/// positive finite number.
fn parse_zoom_percent(typed: &str) -> Option<f64> {
    let n: f64 = typed.trim().trim_end_matches('%').trim_end().parse().ok()?;
    (n.is_finite() && n > 0.0).then_some(n)
}

/// The save dot's tooltip. `ago` is `None` when nothing on disk matches the current
/// state. `saving` is a third label, not a third dot state.
pub(super) fn save_label(saving: bool, ago: Option<std::time::Duration>) -> String {
    if saving {
        return "Saving…".into();
    }
    let Some(ago) = ago else {
        return "Unsaved".into();
    };
    let secs = ago.as_secs();
    match secs {
        0..=44 => "Saved · just now".into(),
        // Each band rounds half-up, so it must open inside `[unit/2, 3·unit/2)` to be
        // able to print `1`.
        45..=2699 => format!("Saved · {}m ago", (secs + 30) / 60),
        2700..=79199 => format!("Saved · {}h ago", (secs + 1800) / 3600),
        _ => format!("Saved · {}d ago", (secs + 43200) / 86400),
    }
}

/// Height of the top bar; the floating inspector positions itself below it.
pub(crate) const TOP_BAR_H: f32 = 46.0;

/// Either screen's top bar: the bar's ground and its 14pt margins. It is no longer
/// the title bar, so it keeps clear of nothing the system draws.
pub(crate) fn top_bar_frame() -> egui::Frame {
    egui::Frame::NONE
        .fill(color::topbar())
        .inner_margin(egui::Margin::symmetric(14, 0))
}

/// The View menu's row that opens the panes beside it.
pub(super) const PANELS_ROW: &str = "Panels";

/// The gap between every control in the top bar's right-hand cluster, including a mark
/// and its own caret, so the gaps read equal. The rules get [`TOP_RULE_GAP`] on top. The
/// library's bar uses it between Settings and the update pill.
pub(crate) const TOP_GAP: f32 = 5.0;

/// Extra space on each side of a rule, over and above [`TOP_GAP`]: a 1px rule
/// between 26px boxes otherwise reads as stuck to the nearer icon.
const TOP_RULE_GAP: f32 = 3.0;

/// One of the top bar's dividers, with [`TOP_RULE_GAP`] on each side.
fn top_rule(ui: &mut egui::Ui) {
    ui.add_space(TOP_RULE_GAP);
    crate::ui::rule(ui, 16.0);
    ui.add_space(TOP_RULE_GAP);
}

impl MastikApp {
    /// The top bar, under the tab strip: breadcrumb, save dot, edit actions, zoom
    /// readout, the update chip and the Settings button. The library's tab is the way
    /// back, and the strip is the title bar.
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("topbar")
            .exact_size(TOP_BAR_H)
            .resizable(false)
            .frame(top_bar_frame())
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;

                    // `Project / Document`, the project half a link.
                    self.document_crumb(ui);

                    self.save_dot(ui);
                    // On a kit, its tag and *Publish N* follow the dot as one group.
                    if self.shared_kit().is_some() {
                        crate::kits::kit_tag(ui);
                        ui.add_space(-2.0);
                        self.publish_button(ui);
                    }
                    self.tokens_pill(ui);
                    self.chart_link_pill(ui);
                    self.list_link_pill(ui);
                    self.kit_update_pill(ui);
                    // In a kit opened by *Go to main*, the way back.
                    self.kit_back_link(ui);
                    if crate::private::pill(ui) {
                        self.set_private(false);
                    }

                    // Right cluster, reading the resource meter (when on) · undo/redo ·
                    // | Motion mode | Prototype mode · Play | View · Snap · Tools | zoom ·
                    // Settings;
                    // laid out `right_to_left`, so added in mirror order.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = TOP_GAP;

                        self.settings_button(ui);
                        if crate::platform::update::chip(ui, self.updater.state()) {
                            self.finish_text_first();
                            self.restart_to_update();
                        }
                        // Extra air separates the app's controls from the document's.
                        ui.add_space(10.0);

                        self.zoom_control(ui);
                        top_rule(ui);
                        self.view_snap_tools_menus(ui);
                        top_rule(ui);
                        // *Play*: the prototype over the canvas; lit while it plays.
                        let playing = self.playing.is_some();
                        if icon_button_as(ui, icon::PLAY, IconButton::Bar, playing, true)
                            .on_hover_text(match playing {
                                true => "Stop playing",
                                false => "Play prototype",
                            })
                            .clicked()
                        {
                            let ctx = ui.ctx().clone();
                            match playing {
                                true => self.stop_playing(&ctx),
                                false => self.dispatch(&ctx, crate::input::Action::Play),
                            }
                        }
                        // *Prototype mode*, left of Play: it swaps the inspector's
                        // cards and draws the connectors, so it sits over both.
                        let proto = self.prototype_mode();
                        if icon_button_as(ui, icon::PROTOTYPE, IconButton::Bar, proto, true)
                            .on_hover_text(match proto {
                                true => "Leave prototype mode",
                                false => "Prototype mode",
                            })
                            .clicked()
                        {
                            self.set_prototype_mode(!proto);
                        }
                        top_rule(ui);
                        // *Motion mode*, after undo and redo and ruled off from
                        // Prototype mode and Play: it adds to the design workspace.
                        let motion = self.motion_mode();
                        if icon_button_as(ui, icon::MOTION, IconButton::Bar, motion, true)
                            .on_hover_text(match motion {
                                true => "Leave motion mode",
                                false => "Motion mode",
                            })
                            .clicked()
                        {
                            self.set_motion_mode(!motion);
                        }
                        top_rule(ui);

                        // Only the buttons' enabled state; the arms finish the text
                        // session (itself an undo step) before acting.
                        // A compare is read-only, so it has nothing to undo.
                        let comparing = self.session.compare.is_some();
                        let dabs = self.retouch.as_ref().map(|r| r.dabs());
                        let (can_undo, can_redo) = self.undo_redo_enabled();
                        // Redo first: the mirror again.
                        if icon_button_as(
                            ui,
                            icon::ARROW_U_UP_RIGHT,
                            IconButton::Bar,
                            false,
                            can_redo,
                        )
                        .on_hover_text(match (comparing, dabs.is_some()) {
                            (true, _) => "Redo — not while comparing".into(),
                            (false, true) => "Redo — not while retouching".into(),
                            (false, false) => crate::input::keys("Redo (Ctrl+Shift+Z)"),
                        })
                        .clicked()
                            && can_redo
                        {
                            self.finish_text_first();
                            self.redo();
                        }
                        if icon_button_as(
                            ui,
                            icon::ARROW_U_UP_LEFT,
                            IconButton::Bar,
                            false,
                            can_undo,
                        )
                        .on_hover_text(match (comparing, dabs.is_some()) {
                            (true, _) => "Undo — not while comparing".into(),
                            (false, true) => crate::input::keys("Undo dab (Ctrl+Z)"),
                            (false, false) => crate::input::keys("Undo (Ctrl+Z)"),
                        })
                        .clicked()
                            && can_undo
                        {
                            self.finish_text_first();
                            self.undo();
                        }
                        if self.prefs.resource_meter {
                            top_rule(ui);
                            self.meter.show(ui);
                        } else {
                            self.meter.stop();
                        }
                    });
                });
            });
    }

    /// The zoom readout (`62% ⌄`) and the menu it opens; the actions are all on the
    /// keyboard, so the bar only makes them discoverable.
    pub(super) fn zoom_control(&mut self, ui: &mut egui::Ui) {
        const ITEM_H: f32 = crate::ui::MENU_ROW_H;
        use crate::input::{Action, accel};
        let rows = [
            (icon::MAGNIFYING_GLASS_PLUS, "Zoom in", Action::ZoomIn),
            (icon::MAGNIFYING_GLASS_MINUS, "Zoom out", Action::ZoomOut),
            (icon::NUMBER_SQUARE_ONE, "Zoom to 100%", Action::ZoomReset),
            (icon::ZOOM_FIT, "Zoom to fit", Action::ZoomFit),
            // `SELECTION`, not `CORNERS_IN`, which is *Fit frame to content*.
            (icon::SELECTION, "Zoom to selection", Action::ZoomSelection),
        ];

        let ctx = ui.ctx().clone();
        // As wide as its widest row and its chord, never under the old 150.
        let spelled: Vec<(&str, Option<&str>)> =
            rows.iter().map(|(_, t, a)| (*t, accel(*a))).collect();
        let menu_w = crate::ui::menu_card_width(&ctx, &spelled, true, crate::ui::MENU_PAD, 150.0);
        let zoom = (self.session.camera.zoom * 100.0).round() as i32;
        // A four-digit readout's width, so a zoom change up to 9999% moves nothing
        // else in the bar; five digits would leave a gap at the zooms in daily use.
        // The font's digits differ by a hair, so every digit is measured.
        let widest = ui.fonts_mut(|f| {
            ('0'..='9')
                .map(|d| {
                    let text = format!("{}%", d.to_string().repeat(4));
                    let font = egui::FontId::proportional(crate::ui::SMALL_PT);
                    f.layout_no_wrap(text, font, theme::text::muted()).size().x
                })
                .fold(0.0, f32::max)
        });
        // Readout and caret `TOP_GAP` apart, like the View and Snap heads.
        let head = crate::ui::menu_head_min(
            ui,
            egui::RichText::new(format!("{zoom}%"))
                .size(crate::ui::SMALL_PT)
                .color(theme::text::muted()),
            widest,
            TOP_GAP,
            self.open_menu == TopMenu::Zoom,
        )
        .on_hover_text("Zoom");
        if head.clicked() {
            self.toggle_menu(TopMenu::Zoom);
        }
        if self.open_menu != TopMenu::Zoom {
            self.zoom_entry = None;
            return;
        }
        // Right-aligned under the readout.
        let anchor = egui::pos2(
            head.rect.right() - menu_w,
            head.rect.bottom() + crate::ui::MENU_GAP,
        );
        self.dropdown(&ctx, "zoom-menu", anchor, menu_w, &head, |app, ui| {
            // The live zoom until the field is focused, then what is typed; Enter applies it.
            let shown = format!("{zoom}%");
            let mut text = app.zoom_entry.take().unwrap_or_else(|| shown.clone());
            let field = crate::ui::text_field(
                ui,
                egui::vec2(ui.available_width(), ITEM_H),
                &mut text,
                "Zoom",
            );
            if field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                // Untouched, it reads the rounded zoom: applying it would nudge the camera.
                if text != shown {
                    app.apply_typed_zoom(&text);
                }
                app.open_menu = TopMenu::None;
            }
            app.zoom_entry = field.has_focus().then_some(text);
            ui.add_space(3.0);
            for (glyph, text, action) in rows {
                let row = crate::ui::MenuRow::new(glyph, text).accel(accel(action));
                if crate::ui::menu_row(ui, row, ITEM_H).clicked() {
                    app.dispatch(&ctx, action);
                    app.open_menu = TopMenu::None;
                }
            }
        });
    }

    /// Whether the top bar's Undo and Redo apply: neither while comparing, and
    /// while retouching Undo takes back a dab and Redo is refused, as
    /// [`Self::undo`] and [`Self::redo`] answer.
    pub(crate) fn undo_redo_enabled(&self) -> (bool, bool) {
        if self.session.compare.is_some() {
            return (false, false);
        }
        match &self.retouch {
            Some(r) => (r.dabs() > 0, false),
            None => (
                self.session.history.can_undo(),
                self.session.history.can_redo(),
            ),
        }
    }

    /// Zoom to the percentage typed in the zoom dropdown, about the canvas's centre;
    /// clamped as every zoom is. Anything that does not read as a percentage says so.
    pub(crate) fn apply_typed_zoom(&mut self, typed: &str) {
        let Some(percent) = parse_zoom_percent(typed) else {
            if !typed.trim().is_empty() {
                self.session
                    .info("Type a zoom percentage, like 150".to_string());
            }
            return;
        };
        let factor = percent / 100.0 / self.session.camera.zoom;
        self.session
            .camera
            .zoom_by(factor, self.canvas_center(), self.canvas_px);
    }

    /// Open `which`, or close it if it is already showing; [`TopMenu`] holds one
    /// value, so two dropdowns never overlap.
    pub(crate) fn toggle_menu(&mut self, which: TopMenu) {
        self.open_menu = if self.open_menu == which {
            TopMenu::None
        } else {
            which
        };
    }

    /// A top-bar dropdown: the floating panel, closed by a click outside it or Escape.
    /// `width` is the painted width, border included ([`crate::ui::menu_inner_w`]
    /// derives the inner one). A submenu `body` opens in an area with the id
    /// [`Self::flyout_id`] counts as inside.
    pub(crate) fn dropdown(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        anchor: egui::Pos2,
        width: f32,
        head: &egui::Response,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        self.dropdown_padded(
            ctx,
            id,
            anchor,
            width,
            crate::ui::MENU_PAD,
            Some(head),
            body,
        );
    }

    /// [`Self::dropdown`] on a card padded by `pad`: [`crate::ui::POPOVER_PAD`]
    /// for one that holds prose and fields rather than menu rows. `head` is the
    /// control that toggles it, when it has one; one opened from a menu row or
    /// a chord has none.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dropdown_padded(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        anchor: egui::Pos2,
        width: f32,
        pad: f32,
        head: Option<&egui::Response>,
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        // The click that opened it — a menu row's — is not a click outside it.
        let shown = ctx.memory(|m| {
            m.areas().visible_last_frame(&egui::LayerId::new(
                egui::Order::Foreground,
                egui::Id::unique(id),
            ))
        });
        let menu = egui::Area::new(egui::Id::unique(id))
            .order(egui::Order::Foreground)
            .fixed_pos(anchor)
            .show(ctx, |ui| {
                crate::ui::menu_frame(pad).show(ui, |ui| {
                    ui.set_width(crate::ui::menu_inner_w(width, pad));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    body(self, ui);
                });
            })
            .response;

        let on_flyout = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.id == Self::flyout_id(id));
        // The head toggles on its own click; counting it here would reopen it.
        if shown
            && ctx.input(|i| i.pointer.any_click())
            && !menu.contains_pointer()
            && !head.is_some_and(|h| h.contains_pointer())
            && !on_flyout
        {
            self.open_menu = TopMenu::None;
        }
        // A popover, not a popup: a row menu or a list open inside it closes first.
        if crate::ui::popover_escaped(ctx) {
            self.open_menu = TopMenu::None;
        } else if self.open_menu != TopMenu::None {
            crate::ui::keep_popover_escape(ctx);
        }
    }

    /// The area id of the submenu a [`Self::dropdown`] named `id` opens beside a row.
    pub(crate) fn flyout_id(id: &str) -> egui::Id {
        egui::Id::unique(id).with("flyout")
    }

    /// The **View**, **Snap** and **Tools** dropdowns, each an icon and a caret over a
    /// column of rows. Focus mode is not a peer of the other switches: it hides all
    /// chrome and leaves them untouched, so Escape (this menu being hidden) restores them.
    ///
    /// View reads in three groups: what the canvas draws, the modes (with *Present
    /// mode* as a verb last), and *Panels ▸* opening the panes beside it on hover.
    /// Tools' rows are [`Self::tools_menu`]'s.
    fn view_snap_tools_menus(&mut self, ui: &mut egui::Ui) {
        const ITEM_H: f32 = crate::ui::MENU_ROW_H;
        const MENU_W: f32 = 160.0;

        let ctx = ui.ctx().clone();
        // No menu has anything a compare draws or a read-only document takes.
        let comparing = self.session.compare.is_some();
        if comparing
            && matches!(
                self.open_menu,
                TopMenu::View | TopMenu::Snap | TopMenu::Tools
            )
        {
            self.open_menu = TopMenu::None;
        }

        // Mirror order: in the `right_to_left` cluster they read View · Snap · Tools.
        for which in [TopMenu::Tools, TopMenu::Snap, TopMenu::View] {
            let (glyph, tip) = match which {
                TopMenu::View => (icon::EYE, "View"),
                TopMenu::Tools => (icon::TOOLBOX, "Tools"),
                _ => (icon::MAGNET, "Snap"),
            };
            // `TOP_GAP` before the caret, matching the zoom readout's.
            let head = ui
                .add_enabled_ui(!comparing, |ui| {
                    crate::ui::menu_head(
                        ui,
                        theme::icon_text(glyph, IconButton::Bar.glyph_pt(), theme::text::muted()),
                        TOP_GAP,
                        self.open_menu == which,
                    )
                })
                .inner
                .on_hover_text(tip)
                .on_disabled_hover_text(format!("{tip} — not while comparing"));
            if head.clicked() {
                self.toggle_menu(which);
            }
            let id = match which {
                TopMenu::View => "view-menu",
                TopMenu::Tools => "tools-menu",
                _ => "snap-menu",
            };
            // Where the open flyout's row is, kept across frames while it stays open.
            let flyout_at = Self::flyout_id(id).with("row");
            if self.open_menu != which {
                ctx.data_mut(|d| d.remove::<egui::Rect>(flyout_at));
                continue;
            }
            // 160, or wider when a label (and its chord) needs it.
            let rows: Vec<(&str, Option<&str>)> = match which {
                TopMenu::View => ViewSwitch::VIEW_CANVAS
                    .iter()
                    .chain(&ViewSwitch::VIEW_MODES)
                    .map(|s| s.label())
                    .chain([crate::menu::Item::Present.spec().label, PANELS_ROW])
                    .map(|l| (l, None))
                    .collect(),
                TopMenu::Tools => ToolsRow::measured(),
                _ => ViewSwitch::SNAP_MENU
                    .iter()
                    .map(|s| (s.label(), None))
                    .collect(),
            };
            // Tools ticks nothing, so its rows are bare and it sizes to them alone.
            let tools = which == TopMenu::Tools;
            let floor = if tools { 0.0 } else { MENU_W };
            let width = crate::ui::menu_card_width(&ctx, &rows, !tools, crate::ui::MENU_PAD, floor);
            // Left edges together, 8 out from the icon, or right edges where the
            // menu would reach the window's edge; `SCREEN_MARGIN` in from it either
            // way. Only the width matters: the bar is at the top.
            let anchor = crate::ui::dropdown_place(
                &ctx,
                head.rect.expand2(egui::vec2(8.0, 0.0)),
                egui::vec2(width, 0.0),
                crate::ui::PopupGap::Menu,
            );
            self.dropdown(&ctx, id, anchor, width, &head, |app, ui| {
                if which == TopMenu::Tools {
                    app.tools_menu(ui);
                    return;
                }
                // From [`ViewSwitch`], which the chords resolve to.
                let switch = |app: &mut Self, ui: &mut egui::Ui, sw: ViewSwitch, label: &str| {
                    let on = app.view_switch(sw);
                    let row = crate::ui::menu_check_response(ui, label, on, ITEM_H);
                    if row.clicked() {
                        app.set_view_switch(sw, !on);
                    }
                    row
                };
                if which != TopMenu::View {
                    for sw in ViewSwitch::SNAP_MENU {
                        switch(app, ui, sw, sw.label());
                    }
                    return;
                }
                let mut flyout = ui.ctx().data(|d| d.get_temp::<egui::Rect>(flyout_at));
                // Any row but *Panels* hovered closes its flyout.
                let mut elsewhere = false;
                for sw in ViewSwitch::VIEW_CANVAS {
                    elsewhere |= switch(app, ui, sw, sw.label()).hovered();
                }
                crate::ui::menu_sep(ui);
                for sw in ViewSwitch::VIEW_MODES {
                    elsewhere |= switch(app, ui, sw, sw.label()).hovered();
                }
                // A verb in the switches' column: no tick, ever.
                let label = crate::menu::Item::Present.spec().label;
                let present = crate::ui::menu_check_response(ui, label, false, ITEM_H);
                elsewhere |= present.hovered();
                if present.clicked() {
                    app.open_menu = TopMenu::None;
                    let ctx = ui.ctx().clone();
                    app.dispatch(&ctx, crate::input::Action::Present);
                }
                crate::ui::menu_sep(ui);
                // Lit while its list is open, as the context menu holds its rows.
                let held = flyout.is_some() && !elsewhere;
                let panels = crate::ui::submenu_check_row(ui, PANELS_ROW, held, ITEM_H);
                if panels.hovered() || panels.clicked() {
                    flyout = Some(panels.rect);
                }
                if elsewhere {
                    flyout = None;
                }
                if let Some(row) = flyout {
                    app.panels_flyout(ui.ctx(), Self::flyout_id(id), row);
                }
                ui.ctx().data_mut(|d| match flyout {
                    Some(row) => {
                        d.insert_temp(flyout_at, row);
                    }
                    None => d.remove::<egui::Rect>(flyout_at),
                });
            });
        }
    }

    /// The **Tools** dropdown's rows: *Scripts…* and *Data tables…*, the windows
    /// over the document's own things, the checks, which change nothing,
    /// then a hairline and the bulk edits, each opening its box with its chord beside it,
    /// then a hairline and the two that clean the file up.
    /// Bare rows with no tick column: a check that is on says so in its own bar
    /// over the canvas. A pick closes the menu before it acts.
    fn tools_menu(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        let (unused, freed) = self.unused_pictures();
        let freed = crate::settings::human_bytes(freed);
        let coverage = self.document_coverage().map(|p| format!("{p}%"));
        for row in ToolsRow::ALL {
            if matches!(row, ToolsRow::FindReplace | ToolsRow::CleanUp) {
                crate::ui::menu_sep(ui);
            }
            let dim = match row {
                ToolsRow::BatchRename => {
                    crate::private::on().then_some(crate::private::DECLINE_RENAME)
                }
                ToolsRow::RemoveUnusedImages => unused
                    .is_empty()
                    .then_some(crate::pictures::ALL_PICTURES_USED),
                _ => None,
            };
            let accel = match row {
                ToolsRow::RemoveUnusedImages if !unused.is_empty() => Some(freed.as_str()),
                ToolsRow::SystemHealth => coverage.as_deref(),
                _ => row.accel(),
            };
            // A check that is on is named by what the click does, as the palette names it.
            let label = match row {
                ToolsRow::CheckContrast if self.doc_now.contrast.is_some() => {
                    crate::modes::contrast::STOP_CONTRAST
                }
                ToolsRow::SimulateVision if self.doc_now.vision.is_some() => {
                    crate::modes::vision::STOP_VISION
                }
                _ => row.label(),
            };
            let style = crate::ui::MenuRow::new("", label)
                .accel(accel)
                .enabled(dim.is_none());
            let resp = crate::ui::menu_row(ui, style, crate::ui::MENU_ROW_H);
            if let Some(why) = dim {
                resp.on_hover_text(why);
                continue;
            }
            if !resp.clicked() {
                continue;
            }
            self.open_menu = TopMenu::None;
            match row {
                ToolsRow::Scripts => self.open_scripts(),
                ToolsRow::DataTables => self.open_data_tables(),
                ToolsRow::CheckContrast => self.toggle_contrast(),
                ToolsRow::SimulateVision => self.toggle_vision(),
                ToolsRow::ColourReview => self.open_colour_review(),
                ToolsRow::SystemHealth => self.open_system_health(),
                ToolsRow::FindReplace => {
                    self.dispatch(&ctx, crate::input::Action::FindText { replace: false });
                }
                ToolsRow::BatchRename => self.dispatch(&ctx, crate::input::Action::BatchRename),
                ToolsRow::CleanUp => self.dispatch(&ctx, crate::input::Action::CleanUp),
                ToolsRow::FillContent => {
                    self.dispatch(&ctx, crate::input::Action::FillContent);
                }
                ToolsRow::RemoveUnusedImages => {
                    self.dispatch(&ctx, crate::input::Action::RemoveUnusedImages);
                }
            }
        }
    }

    /// The View menu's *Panels ▸* list beside `row`: a switch per pane, labelled
    /// without the "Show" the palette and the cheatsheet need out of this context.
    fn panels_flyout(&mut self, ctx: &egui::Context, id: egui::Id, row: egui::Rect) {
        const ITEM_H: f32 = crate::ui::MENU_ROW_H;
        let label = |sw: ViewSwitch| match sw {
            ViewSwitch::Layers => "Layers",
            ViewSwitch::History => "History",
            ViewSwitch::Minimap => "Minimap",
            ViewSwitch::SizePreview => "Size preview",
            ViewSwitch::Toolbar => "Toolbar",
            ViewSwitch::StatusMessages => "Messages",
            _ => sw.label(),
        };
        let labels: Vec<&str> = ViewSwitch::VIEW_PANELS.iter().map(|s| label(*s)).collect();
        let w = crate::ui::menu_check_width(ctx, &labels, crate::ui::MENU_PAD, 120.0);
        crate::ui::flyout(id, row, w)
            .pad(crate::ui::MENU_PAD)
            .order(egui::Order::Foreground)
            .show(ctx, (labels.len(), 0), |ui| {
                for sw in ViewSwitch::VIEW_PANELS {
                    let on = self.view_switch(sw);
                    if crate::ui::menu_check(ui, label(sw), on, ITEM_H) {
                        self.set_view_switch(sw, !on);
                    }
                }
            });
    }

    /// The breadcrumb: `Project / Document`, or just the document. The project segment
    /// opens the library on that project, a [`crate::ui::label_act`] like every
    /// label that is its own door.
    fn document_crumb(&mut self, ui: &mut egui::Ui) {
        let title = self.shown_title();
        // From the document's own meta, not the library entry, which an unsaved or
        // just-moved document lacks or has stale.
        let project = self
            .session
            .doc
            .meta()
            .project
            .clone()
            .and_then(|id| self.library.projects.get(&id).cloned());

        if let Some(mut project) = project {
            if let Some(shown) = self.shown_project_name(&project.id) {
                project.name = shown;
            }
            let resp = crate::ui::label_act(
                ui,
                egui::RichText::new(&project.name)
                    .size(crate::ui::HEAD_PT)
                    .color(theme::text::muted()),
                crate::ui::LabelCut::Quiet,
            );
            if resp
                .on_hover_text(format!("Open “{}” in the library", project.name))
                .clicked()
            {
                self.dash
                    .go_to(crate::panels::dashboard::Nav::Project(project.id.clone()));
                self.go_to_dashboard();
            }
            ui.label(
                egui::RichText::new("/")
                    .size(crate::ui::HEAD_PT)
                    .color(theme::text::faint()),
            );
        }

        self.document_menu(ui, title);
    }

    /// The save dot beside the document name: red while the document differs from its
    /// file (including during a save), green once it matches; the tooltip is
    /// [`save_label`]. The dot sits at the left edge of a larger hover target, so the gap
    /// to the name stays the row's 8pt.
    fn save_dot(&self, ui: &mut egui::Ui) {
        const HIT: f32 = 14.0;

        let ago = self.session.saved_ago();
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(HIT, HIT), egui::Sense::hover());
        let r = crate::ui::UNSAVED_DOT_R;
        let at = egui::pos2(rect.left() + r, rect.center().y);
        match ago {
            None => crate::ui::unsaved_dot(ui.painter(), at),
            Some(_) => {
                ui.painter().circle_filled(at, r, color::saved());
            }
        }
        // Formatted only while hovered.
        if resp.hovered() {
            resp.on_hover_text(save_label(self.session.is_saving(), ago));
        }
    }
}

#[cfg(test)]
mod zoom_entry_tests {
    use super::{MastikApp, parse_zoom_percent};

    /// The zoom field reads a bare number or a percentage and refuses the rest.
    #[test]
    fn a_typed_zoom_reads_as_a_percentage() {
        assert_eq!(parse_zoom_percent("150"), Some(150.0));
        assert_eq!(parse_zoom_percent(" 37.5 % "), Some(37.5));
        assert_eq!(parse_zoom_percent("0"), None);
        assert_eq!(parse_zoom_percent("-20%"), None);
        assert_eq!(parse_zoom_percent("big"), None);
    }

    /// Applying a typed zoom lands the camera on it, clamped at the ceiling.
    #[test]
    fn a_typed_zoom_lands_the_camera_there() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.apply_typed_zoom("250%");
        assert!((app.session.camera.zoom - 2.5).abs() < 1e-9);
        app.apply_typed_zoom("1000000");
        assert_eq!(app.session.camera.zoom, crate::view::MAX_ZOOM);
        app.apply_typed_zoom("nonsense");
        assert_eq!(app.session.camera.zoom, crate::view::MAX_ZOOM, "unchanged");
    }

    /// Retouching, Undo is live once a dab is laid, whatever the document's
    /// history holds, and Redo is not.
    /// flip: `undo_redo_enabled` reading the document's history while retouching
    /// → fails at "no dab yet" (the fixture's history has a step) or at "a dab
    /// to take back".
    #[test]
    fn retouching_the_history_doors_answer_for_the_dabs() {
        use mastik_core::kurbo::Point;
        let ctx = crate::theme::test_context();
        let (mut app, _) = crate::cards::retouch::tests::retouching(&ctx);
        assert_eq!(app.undo_redo_enabled(), (false, false), "no dab yet");
        app.set_clone_source(Point::new(15.0, 15.0));
        app.begin_dab(Point::new(35.0, 15.0));
        app.end_dab();
        assert_eq!(app.undo_redo_enabled(), (true, false), "a dab to take back");
    }
}
