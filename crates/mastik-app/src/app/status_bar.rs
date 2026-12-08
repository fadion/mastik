//! The floating status bar: how long a message holds, its colour, and the card that
//! carries a text session's mode, the message, and the export and script words.

use super::*;

/// How long the floating status bar holds `status`: a base plus a reading allowance per
/// character, and longer for a failure.
pub(crate) fn status_hold(status: &crate::session::Status) -> std::time::Duration {
    let chars = status.text.chars().count() as f32;
    let secs = (2.0 + chars * 0.05).clamp(3.0, 8.0);
    let secs = if status.kind == StatusKind::Error {
        (secs * 1.5).max(5.0)
    } else {
        secs
    };
    std::time::Duration::from_secs_f32(secs)
}

/// The fade at the end of [`status_hold`].
pub(super) const STATUS_FADE: f32 = 0.3;

impl MastikApp {
    /// While a canvas pick waits, say `wait` again before it fades or once
    /// another message has replaced it: the status line is all that says how to
    /// get out. An error and the pick's own refusals, `kept`, stay up for their
    /// hold.
    pub(crate) fn keep_wait_status(&mut self, wait: &str, kept: &[&str]) {
        let status = self.session.status();
        let fading = status.at.elapsed() + std::time::Duration::from_secs(1) >= status_hold(status);
        let other = status.text != wait
            && status.kind != StatusKind::Error
            && !kept.contains(&status.text.as_str());
        if other || fading {
            self.session.info(wait);
        }
    }
}

/// What a click on [`MastikApp::status_bar`]'s word asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum StatusAct {
    /// *Cancel*: every export running.
    CancelExports,
    /// *Stop*: the script running.
    StopScript,
}

/// The colour [`MastikApp::status_bar`] draws a status message in.
pub(crate) fn status_color(status: &crate::session::Status) -> egui::Color32 {
    if status.kind == StatusKind::Error {
        theme::color::error()
    } else {
        theme::text::faint()
    }
}

impl MastikApp {
    /// The floating status bar at the canvas's bottom left, to the minimap's right when
    /// that shows: a text session's mode, and the last status message for
    /// [`status_hold`], then a fade. The bar's Pick focus is no mode here: the bar
    /// itself says it.
    /// *View ▸ Show messages* hides the message, never the mode. Drawn in focus
    /// mode too (its Escape hint). Truncated so it never runs under the inspector.
    /// The library draws it too (`library`), at its body's corner, with no mode,
    /// the message wrapped across the body rather than truncated: nothing there
    /// can be hovered, and a failure must be readable whole.
    ///
    /// While exports run it also says so ([`Self::exporting`]) with *Cancel*, and
    /// while a script runs ([`Self::running_said`]) with *Stop*, and answers which
    /// was clicked. **Interactable only then**: the rest of the time every click
    /// and drop passes through it to the canvas.
    pub(crate) fn status_bar(
        &self,
        ctx: &egui::Context,
        canvas: egui::Rect,
        library: bool,
    ) -> Option<StatusAct> {
        let status = self.session.status();
        let mode = if library {
            Mode::Normal
        } else {
            self.keymap_mode()
        };
        let moded = mode == Mode::TextInsert;
        let exporting = self.exporting();
        let running = (!library).then(|| self.running_said()).flatten();
        let age = status.at.elapsed().as_secs_f32();
        let hold = status_hold(status).as_secs_f32();
        let message = self.switches.status && !status.text.is_empty() && age < hold;
        if !moded && !message && exporting.is_none() && running.is_none() {
            return None;
        }
        // A card that stays (a mode, an export, a run) does not fade with the message.
        let stays = moded || exporting.is_some() || running.is_some();
        let mut act = None;
        let fade = if message {
            ((hold - age) / STATUS_FADE).clamp(0.0, 1.0)
        } else {
            1.0
        };
        if message {
            // Wake for the fade, and for the frame the bar goes.
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(if fade < 1.0 {
                1.0 / 60.0
            } else {
                hold - age - STATUS_FADE
            }));
        }
        let max_w = if library {
            (canvas.width() - 2.0 * crate::ui::SCREEN_MARGIN).min(560.0)
        } else {
            (canvas.width() * 0.6).min(560.0)
        };
        // Beside the minimap, which holds the corner.
        let beside = if library {
            0.0
        } else {
            self.minimap_clearance()
        };
        egui::Area::new(egui::Id::unique("status-bar"))
            .order(egui::Order::Middle)
            .interactable(exporting.is_some() || running.is_some())
            // Its own fade only: egui's appear fade would dim the mode.
            .fade_in(false)
            .pivot(egui::Align2::LEFT_BOTTOM)
            .fixed_pos(
                canvas.left_bottom()
                    + egui::vec2(crate::ui::SCREEN_MARGIN + beside, -crate::ui::SCREEN_MARGIN),
            )
            .show(ctx, |ui| {
                // The card fades only when the message is all it holds.
                let message_fade = if stays {
                    fade
                } else {
                    ui.set_opacity(fade);
                    1.0
                };
                crate::ui::menu_frame(0.0)
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_max_width(max_w);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if moded {
                                ui.label(
                                    crate::ui::eyebrow(mode.label()).color(color::accent_300()),
                                );
                            }
                            if message {
                                let label = egui::Label::new(
                                    egui::RichText::new(crate::input::keys(&status.text))
                                        .size(crate::ui::SMALL_PT)
                                        .color(status_color(status).gamma_multiply(message_fade)),
                                );
                                ui.add(if library {
                                    label.wrap()
                                } else {
                                    label.truncate()
                                });
                            }
                            if let Some(exporting) = &exporting {
                                ui.label(
                                    egui::RichText::new(exporting)
                                        .size(crate::ui::SMALL_PT)
                                        .color(theme::text::muted()),
                                );
                                if crate::ui::word_link(ui, "Cancel", false).clicked() {
                                    act = Some(StatusAct::CancelExports);
                                }
                            }
                            if let Some(running) = &running {
                                ui.label(
                                    egui::RichText::new(running)
                                        .size(crate::ui::SMALL_PT)
                                        .color(theme::text::muted()),
                                );
                                let stop = crate::ui::word_link(ui, "Stop", false)
                                    .on_hover_text(crate::input::keys("Stop the script (Esc)"));
                                if stop.clicked() {
                                    act = Some(StatusAct::StopScript);
                                }
                            }
                        });
                    });
            });
        act
    }
}
