//! *Kits used…* (§5.3e) and *Make all local* (§15 D1016).
//!
//! From the document menu: one row per kit the document vendors from, with where
//! it lives, how many instances use it, and its status — *v9 waiting*, *Up to
//! date · v16*, *Unavailable* — and per row *Open kit*, *Accept update* where one
//! waits, and *Make all local…*, the way out when a kit is gone or no longer
//! wanted. The footer repeats *Accept all*, so the notice can always be found
//! here. There is no *Locate…* (D1011 (8)): a kit is found by its id through the
//! library scan, so *Unavailable* means it is not in the library folder or its
//! file there no longer shares, and the row's location says which.

use super::index::{KitEntry, kits_in};
use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use eframe::egui;
use mastik_core::NodeId;

/// One kit the document uses, as *Kits used…* lists it.
#[derive(Clone, Debug)]
pub(crate) struct Used {
    pub kit: String,
    pub name: String,
    /// *Library / Atlas Design System*, *Library · no longer shared*, or *Not in
    /// your library folder*.
    pub location: String,
    /// The kit's file in the library, shared or not: what *Open kit* opens.
    pub path: Option<std::path::PathBuf>,
    pub instances: usize,
    /// The vault children of this kit — what *Make all local* reveals.
    pub tops: Vec<NodeId>,
    /// The version the copies are at, and the library's, when it is found.
    pub held: u32,
    pub latest: Option<u32>,
}

impl Used {
    /// The row's status on the right.
    pub(crate) fn status(&self) -> String {
        match self.latest {
            None => "Unavailable".into(),
            Some(v) if v > self.held => format!("v{v} waiting"),
            Some(v) => format!("Up to date · v{v}"),
        }
    }
}

/// What a row of the dialog asked for.
enum Act {
    Open(std::path::PathBuf),
    Accept(String),
    AcceptAll,
    MakeAllLocal(String),
    Close,
}

impl MastikApp {
    /// Every kit this document vendors from, by name.
    pub(crate) fn kits_used(&self) -> Vec<Used> {
        let doc = &self.session.doc;
        let tops: &[NodeId] = doc
            .vault()
            .and_then(|v| doc.get(v))
            .map_or(&[], |v| v.children());
        let library = kits_in(&self.library, doc.meta().id.as_deref());
        let mut out: Vec<Used> = Vec::new();
        for top in tops {
            let Some(o) = doc.get(*top).and_then(|n| n.origin()) else {
                continue;
            };
            let mains: Vec<NodeId> = match doc.get(*top) {
                Some(n) if n.set().is_some() => mastik_core::variant::variants(doc, *top),
                _ => vec![*top],
            };
            let instances: usize = mains
                .iter()
                .map(|m| mastik_core::component::instances_of(doc, *m).len())
                .sum();
            match out.iter_mut().find(|u| u.kit == o.kit) {
                Some(u) => {
                    u.instances += instances;
                    u.tops.push(*top);
                    u.held = u.held.min(o.version);
                }
                None => {
                    let mut row = self.used_row(&library, &o.kit, o.version, o.name.as_deref());
                    row.instances = instances;
                    row.tops.push(*top);
                    out.push(row);
                }
            }
        }
        // A kit that gave only variables or styles is used too, and its update
        // is offered as any kit's is.
        let tokens = (doc.variables().iter().filter_map(|v| v.origin.as_ref()))
            .map(|o| (o.kit.as_str(), o.version))
            .chain(
                (doc.styles().iter().filter_map(|s| s.origin.as_ref()))
                    .map(|o| (o.kit.as_str(), o.version)),
            );
        for (kit, version) in tokens {
            match out.iter_mut().find(|u| u.kit == kit) {
                Some(u) if u.tops.is_empty() => u.held = u.held.min(version),
                Some(_) => {}
                None => out.push(self.used_row(&library, kit, version, None)),
            }
        }
        out.sort_by_key(|u| u.name.to_lowercase());
        out
    }

    /// A row for `kit` held at `held`, before its instances and tops: its name
    /// (the library's, else the one it was vendored under, else *Kit*), where it
    /// is filed, and its latest version. The one place a row is labelled.
    fn used_row(
        &self,
        library: &[KitEntry],
        kit: &str,
        held: u32,
        vendored_name: Option<&str>,
    ) -> Used {
        let found = library.iter().find(|k| k.id == kit);
        // A file that stopped sharing is still in the folder: said as that, and
        // still opened, as the picker's note says it.
        let path = match found {
            Some(k) => Some(k.path.clone()),
            None => super::index::kit_file(&self.library, kit).map(|e| e.path.clone()),
        };
        let location = match (found, &path) {
            (Some(k), _) => self
                .library
                .entry_at(&k.path)
                .and_then(|e| e.meta.project.as_deref())
                .and_then(|p| self.library.projects.get(p))
                .map(|p| format!("Library / {}", self.library.shown_project(p)))
                .unwrap_or_else(|| "Library".into()),
            (None, Some(_)) => "Library · no longer shared".into(),
            (None, None) => "Not in your library folder".into(),
        };
        Used {
            kit: kit.to_owned(),
            name: found
                .map(|k| k.name.clone())
                .or_else(|| Some(crate::private::document(vendored_name?, 0).into_owned()))
                .unwrap_or_else(|| "Kit".into()),
            location,
            path,
            instances: 0,
            tops: Vec::new(),
            held,
            latest: found.map(|k| k.version),
        }
    }

    /// The *Kits used* dialog, while it is open.
    pub(crate) fn kits_used_dialog(&mut self, ctx: &egui::Context) {
        if !self.modals.kits_used {
            return;
        }
        let used = self.kits_used();
        let title = format!("Kits used in {}", self.shown_title());
        let mut act: Option<Act> = None;
        let modal = crate::ui::movable_card("kits-used", ctx, |ui| {
            // A list of kits with their versions and paths, not a confirmation:
            // wider than `CARD_W` so a row's path fits.
            ui.set_width(crate::ui::menu_inner_w(420.0, crate::ui::CANVAS_CARD_PAD));
            if crate::ui::modal_title(ui, &title) {
                act = Some(Act::Close);
            }
            crate::ui::title_gap(ui);
            if used.is_empty() {
                crate::ui::empty_note(ui, super::USES_NO_KIT);
            }
            for u in &used {
                ui.horizontal(|ui| {
                    ui.label(theme::icon_text(icon::PACKAGE, 14.0, theme::text::muted()));
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        ui.label(
                            egui::RichText::new(&u.name)
                                .size(crate::ui::CONTROL_PT)
                                .color(color::text()),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {}",
                                u.location,
                                crate::ui::count(u.instances, "instance")
                            ))
                            .size(crate::ui::SMALL_PT)
                            .color(theme::text::dim()),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let more = crate::ui::field_button(
                            ui,
                            icon::DOTS_THREE_VERTICAL,
                            crate::ui::CONTROL_H,
                            crate::ui::FieldButton::Off,
                        )
                        .on_hover_text("More");
                        egui::Popup::menu(&more)
                            .align(egui::RectAlign::BOTTOM_END)
                            .gap(crate::ui::MENU_GAP)
                            .show(|ui| {
                                crate::ui::popup_rows(ui);
                                const H: f32 = crate::ui::MENU_ROW_H;
                                if let Some(path) = &u.path
                                    && crate::ui::menu_item(
                                        ui,
                                        icon::ARROW_SQUARE_OUT,
                                        "Open kit",
                                        H,
                                    )
                                    .clicked()
                                {
                                    act = Some(Act::Open(path.clone()));
                                }
                                if u.latest.is_some_and(|v| v > u.held)
                                    && crate::ui::menu_item(
                                        ui,
                                        icon::ARROW_CIRCLE_DOWN,
                                        "Accept update",
                                        H,
                                    )
                                    .clicked()
                                {
                                    act = Some(Act::Accept(u.kit.clone()));
                                }
                                let any = !u.tops.is_empty();
                                let row =
                                    crate::ui::MenuRow::new(icon::LINK_BREAK, "Make all local…")
                                        .enabled(any);
                                // A dimmed row's response stays enabled: its reason
                                // is a hover text.
                                let resp = crate::ui::menu_row(ui, row, H);
                                let resp = match any {
                                    true => resp,
                                    false => resp.on_hover_text(
                                        "This kit gave only variables or styles, no components",
                                    ),
                                };
                                if resp.clicked() && any {
                                    act = Some(Act::MakeAllLocal(u.kit.clone()));
                                }
                            });
                        let waiting = u.latest.is_some_and(|v| v > u.held);
                        ui.label(
                            egui::RichText::new(u.status())
                                .size(crate::ui::SMALL_PT)
                                .color(if waiting {
                                    color::text()
                                } else {
                                    theme::text::faint()
                                }),
                        );
                    });
                });
                ui.add_space(6.0);
            }
            let mut buttons = vec![("Close", crate::ui::FieldButton::Off)];
            if used.iter().any(|u| u.latest.is_some_and(|v| v > u.held)) {
                buttons.push(("Accept all", crate::ui::FieldButton::Primary));
            }
            match crate::ui::footer_buttons(ui, &buttons) {
                Some(0) => act = Some(Act::Close),
                Some(_) => act = Some(Act::AcceptAll),
                None => {}
            }
        });
        if modal.should_close() && act.is_none() {
            act = Some(Act::Close);
        }
        match act {
            None => {}
            Some(Act::Close) => self.modals.kits_used = false,
            Some(Act::Open(path)) => {
                self.modals.kits_used = false;
                self.open_path(&path);
            }
            Some(Act::Accept(kit)) => self.accept_kit_updates(Some(&kit)),
            Some(Act::AcceptAll) => self.accept_kit_updates(None),
            Some(Act::MakeAllLocal(kit)) => self.modals.making_all_local = Some(kit),
        }
        self.make_all_local_dialog(ctx);
    }

    /// *Make all Marketing components local?*: the whole kit at once, every
    /// instance and override kept, undoable. The kit then leaves the list and the
    /// picker's used group.
    pub(crate) fn make_all_local_dialog(&mut self, ctx: &egui::Context) {
        let Some(kit) = self.modals.making_all_local.clone() else {
            return;
        };
        let Some(u) = self.kits_used().into_iter().find(|u| u.kit == kit) else {
            self.modals.making_all_local = None;
            return;
        };
        let mut decision: Option<bool> = None;
        let n = u.tops.len();
        let modal = crate::ui::modal_card("make-all-local", ctx, |ui| {
            ui.set_width(crate::ui::menu_inner_w(
                crate::ui::CARD_W,
                crate::ui::CANVAS_CARD_PAD,
            ));
            if crate::ui::modal_title(ui, &format!("Make all {} components local?", u.name)) {
                decision = Some(false);
            }
            crate::ui::title_gap(ui);
            ui.label(
                egui::RichText::new(format!(
                    "{} become{} mains in this document that you can edit. They \
                     stop receiving updates from {}.",
                    crate::ui::count(n, "component"),
                    if n == 1 { "s" } else { "" },
                    u.name
                ))
                .size(crate::ui::CONTROL_PT)
                .color(theme::text::muted()),
            );
            ui.add_space(6.0);
            ui.label(
                egui::RichText::new(format!(
                    "{}. Overrides stay. You can undo this.",
                    crate::ui::count(u.instances, "instance")
                ))
                .size(crate::ui::CONTROL_PT)
                .color(theme::text::dim()),
            );
            if let Some(d) = crate::ui::modal_footer(ui, "Make all local", true) {
                decision = Some(matches!(d, crate::ui::Decision::Save));
            }
        });
        if modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                self.modals.making_all_local = None;
                self.make_local_now(&u.tops);
            }
            Some(false) => self.modals.making_all_local = None,
            None => {}
        }
    }
}
