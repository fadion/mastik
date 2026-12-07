//! The *Motion path* card: in Motion mode, the outline a selected layer travels
//! along and whether it turns with it (`docs/design/motion.md`, *Motion along
//! a path*). Its keys, the distance in percent, are edited in the timeline
//! panel's *path* row and the Key popover like any other track's.

use crate::app::MastikApp;
use crate::theme::icon;
use crate::ui;
use mastik_core::{NodeId, keying};

/// What the *Motion path* card offers a layer, decided apart from drawing it.
pub(crate) struct PathCard {
    /// The path it travels and whether it turns with it.
    pub now: Option<(NodeId, bool)>,
    /// Why the layer takes no path, in the words after *Not keyable:*: its own
    /// refusal, or code export's.
    pub why: Option<String>,
    /// The disabled controls' hover.
    pub tip: String,
    /// The outlines it may travel, with their names.
    pub choices: Vec<(NodeId, String)>,
    /// Whether the path it travels has no outline any more.
    pub gone: bool,
}

impl PathCard {
    /// Whether the combo opens: something to pick, or a path to take off. A
    /// refused layer keeps *None* live, to take its path off.
    pub fn combo_live(&self) -> bool {
        (self.why.is_none() && !self.choices.is_empty()) || self.now.is_some()
    }

    /// Whether the combo's path rows take a click.
    pub fn rows_live(&self) -> bool {
        self.why.is_none()
    }

    /// Why *Turn with the path* is disabled, `None` when it is live.
    pub fn switch_off(&self) -> Option<&str> {
        match (&self.why, self.gone) {
            (Some(_), _) => Some(self.tip.as_str()),
            (None, true) => Some("Its path is gone: pick another, or undo the delete"),
            (None, false) => None,
        }
    }
}

impl MastikApp {
    /// What the *Motion path* card offers `id`, `None` when it shows no card:
    /// outside Motion mode, or for a layer off the scope's timeline.
    pub(crate) fn path_card(&self, id: NodeId) -> Option<PathCard> {
        let scope = self.session.motion.scope?;
        let doc = &self.session.doc;
        if !crate::motion::on_scope(doc, id, scope) || id == scope {
            return None;
        }
        let track = crate::motion::path_track(doc, scope, id);
        let now = track.as_ref().and_then(|t| t.property.path());
        // The layer's own refusal: a probe naming the layer itself as its path
        // passes every check but the path's, which a pick fills.
        let probe = mastik_core::motion::Property::Path {
            layer: id,
            turn: false,
        };
        let why = match keying::keyable(doc, id, probe) {
            Err(keying::Refusal::NoPath) => None,
            Err(why) => Some(why.reason().to_string()),
            Ok(_) => None,
        }
        // Code export's own refusal, as the key marks show it.
        .or_else(|| mastik_export::code::motion_blocker(doc, &self.session.resolved, id));
        let choices: Vec<(NodeId, String)> = crate::motion::path_choices(doc, scope, id)
            .into_iter()
            .filter_map(|p| Some((p, doc.get(p)?.name().to_string())))
            .collect();
        let tip = match (&why, choices.is_empty()) {
            (Some(why), _) => format!("Not keyable: {why}"),
            (None, true) => "Draw a path or a shape on this timeline to move along it".into(),
            (None, false) => String::new(),
        };
        let gone =
            now.is_some_and(|(p, _)| keying::route(doc, &self.session.resolved, id, p).is_none());
        Some(PathCard {
            now,
            why,
            tip,
            choices,
            gone,
        })
    }

    /// The *Motion path* card over a layer on the scope's timeline.
    pub(crate) fn motion_path_card(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let Some(card) = self.path_card(id) else {
            return;
        };
        let doc = &self.session.doc;
        let now = card.now;
        let name_of = |p: NodeId| {
            doc.get(p)
                .map_or_else(|| "Missing layer".to_string(), |n| n.name().to_string())
        };
        let shown = now.map_or_else(|| "None".to_string(), |(p, _)| name_of(p));
        let tip = card.tip.as_str();
        // A refused layer says why on the combo too, which stays live for *None*.
        let hover = match card.why {
            Some(_) => tip,
            None => "The outline this layer travels; its keys say how far",
        };
        let mut next: Option<(Option<(NodeId, bool)>, &'static str)> = None;
        self.panel(ui, "Motion path", None, |_, ui| {
            let w = ui.available_width();
            ui::labelled(ui, "Path", |ui| {
                ui::disable_unless(ui, card.combo_live(), |ui| {
                    ui::fitted_combo(ui, "motion-path", w, ui::combo_text(&shown), &shown, |ui| {
                        ui::menu_rows(ui);
                        if ui.selectable_label(now.is_none(), "None").clicked() && now.is_some() {
                            next = Some((None, "Remove path"));
                        }
                        ui::disable_unless(ui, card.rows_live(), |ui| {
                            for (p, name) in &card.choices {
                                let on = now.is_some_and(|(q, _)| q == *p);
                                if ui
                                    .selectable_label(on, name)
                                    .on_disabled_hover_text(tip)
                                    .clicked()
                                    && !on
                                {
                                    let turn = now.is_some_and(|(_, t)| t);
                                    next = Some((Some((*p, turn)), "Move along path"));
                                }
                            }
                        });
                    })
                    .response
                    .on_hover_text(hover)
                    .on_disabled_hover_text(tip);
                });
            });
            if let Some((path, turn)) = now {
                let off = card.switch_off();
                let clicked = ui::disable_unless(ui, off.is_none(), |ui| {
                    ui::switch_row(ui, "Turn with the path", turn, crate::settings::SWITCH_H)
                        .on_hover_text("Turn the layer as the path turns, from how it is designed")
                        .on_disabled_hover_text(off.unwrap_or_default())
                        .clicked()
                })
                .inner;
                if clicked {
                    next = Some((Some((path, !turn)), "Turn with path"));
                }
            }
            if card.gone {
                ui::selection_note(ui, "Its path is gone, so it stands still");
            }
        });
        let Some((to, step)) = next else { return };
        let Some(cx) = crate::motion::Ctx::of(&self.session.doc, &self.session.motion) else {
            return;
        };
        let Some(tx) = crate::motion::set_path(
            &self.session.doc,
            &self.session.resolved,
            &mut self.session.ids,
            cx,
            id,
            to,
        ) else {
            return;
        };
        self.session.name_step(step, icon::KEYFRAME);
        self.commit_edit(tx);
    }
}
