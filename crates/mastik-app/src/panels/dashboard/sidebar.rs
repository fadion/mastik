//! The library's sidebar: *New file*, the fixed entries, the projects and the
//! archived group, and *Import files* at its foot.

use super::*;

/// Where the unarchive glyph's centre sits, in from a sidebar row's right edge: the
/// count's own margin plus half a glyph, so both trailing marks share a right edge.
const UNARCHIVE_X: f32 = 12.0 + 13.0 / 2.0;

/// Which of the sidebar's two project groups a row belongs to, which decides what
/// the row carries at its trailing edge.
enum ProjectRowKind {
    /// An ordinary project, with its file count.
    Active(usize),
    /// An archived one, with the way back out.
    Archived,
}

/// What a click on a sidebar project row asked for.
#[derive(PartialEq, Eq)]
enum ProjectRowHit {
    None,
    Select,
    Unarchive,
}

impl MastikApp {
    pub(super) fn dashboard_sidebar(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        ui.spacing_mut().item_spacing.y = 4.0;
        ui.add_space(2.0);

        let resp = ui::action_button(
            ui,
            icon::PLUS,
            "New file",
            FieldButton::Primary,
            egui::vec2(ui.available_width(), ui::CONTROL_H),
        );
        // Not a `nav_row`, so that row's menu gate does not reach it.
        if resp.clicked() && !self.dash.menu_was_up {
            *act = Some(Act::NewFile);
        }

        ui.add_space(10.0);
        for (nav, glyph) in [
            (Nav::Recent, icon::CLOCK_COUNTER_CLOCKWISE),
            (Nav::All, icon::FILES),
            (Nav::Starred, icon::STAR),
            (Nav::Kits, icon::PACKAGE),
            (Nav::Trash, icon::TRASH_SIMPLE),
        ] {
            let count = self.nav_count(&nav);
            let label = nav.label();
            // The results page lights no entry, and any entry leaves it.
            let page = self.dash.search_page.is_some();
            if self.nav_row(ui, glyph, label, Some(count), !page && self.dash.nav == nav) {
                self.dash.go_to(nav);
            }
        }

        ui.add_space(12.0);
        section_label(ui, "Projects");
        // Cloned because the row draws while `self` is borrowed.
        let projects: Vec<project::Project> = self.library.projects.active().cloned().collect();
        let page = self.dash.search_page.is_some();
        for p in &projects {
            let selected = !page && self.dash.nav == Nav::Project(p.id.clone());
            let count = self.library.file_count(&p.id);
            if self.project_row(ui, p, ProjectRowKind::Active(count), selected)
                == ProjectRowHit::Select
            {
                self.dash.go_to(Nav::Project(p.id.clone()));
            }
        }
        if self.nav_row(ui, icon::PLUS, "New project", None, false) {
            self.dash.new_project = Some(NewProject::default());
        }

        let archived: Vec<project::Project> = self.library.projects.archived().cloned().collect();
        if !archived.is_empty() {
            ui.add_space(12.0);
            if archived_header(ui, self.dash.archived_open, archived.len()) {
                self.dash.archived_open = !self.dash.archived_open;
            }
            if self.dash.archived_open {
                for p in &archived {
                    let selected = !page && self.dash.nav == Nav::Project(p.id.clone());
                    match self.project_row(ui, p, ProjectRowKind::Archived, selected) {
                        ProjectRowHit::Select => {
                            self.dash.go_to(Nav::Project(p.id.clone()));
                        }
                        ProjectRowHit::Unarchive => {
                            *act = Some(Act::SetArchived(p.id.clone(), false));
                        }
                        ProjectRowHit::None => {}
                    }
                }
            }
        }

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            if self.nav_row(ui, icon::IMPORT, "Import files", None, false) {
                *act = Some(Act::Import);
            }
        });
    }

    /// How many documents an entry would show, drawn beside its label.
    pub(super) fn nav_count(&self, nav: &Nav) -> usize {
        match nav {
            Nav::Recent => self.library.recent().len(),
            Nav::All => self.library.entries.len(),
            Nav::Starred => self
                .library
                .entries
                .iter()
                .filter(|e| self.is_starred(e))
                .count(),
            Nav::Kits => self
                .library
                .entries
                .iter()
                .filter(|e| is_kit(&self.library, e))
                .count(),
            // The cache, not the scan: the sidebar paints this count every frame
            // (`Library::trashed`).
            Nav::Trash => self.library.trashed().len(),
            Nav::Project(id) => self.library.file_count(id),
        }
    }

    fn nav_row(
        &mut self,
        ui: &mut egui::Ui,
        glyph: &str,
        label: &str,
        count: Option<usize>,
        selected: bool,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), NAV_H),
            egui::Sense::click(),
        );
        let lit = resp.hovered();
        let fg = if selected {
            color::text()
        } else if lit {
            theme::text::strong()
        } else {
            theme::text::muted()
        };
        let p = ui.painter();
        ui::list_row_ground(p, rect, selected, lit);
        p.text(
            egui::pos2(rect.left() + 12.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            glyph,
            theme::icon_font(ui::CONTROL_GLYPH_PT),
            fg,
        );
        p.text(
            egui::pos2(rect.left() + 34.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(ui::CONTROL_PT),
            fg,
        );
        if let Some(n) = count {
            p.text(
                egui::pos2(rect.right() - 12.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                n.to_string(),
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::faint(),
            );
        }
        resp.clicked() && !self.dash.menu_was_up
    }

    /// One project in the sidebar, in either of the two groups. The archived row is
    /// the same row a tier quieter: it selects the same way.
    fn project_row(
        &mut self,
        ui: &mut egui::Ui,
        p: &project::Project,
        kind: ProjectRowKind,
        selected: bool,
    ) -> ProjectRowHit {
        let archived = matches!(kind, ProjectRowKind::Archived);
        let shown = self.library.shown_project(p);
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), NAV_H),
            egui::Sense::click(),
        );
        // Registered after the row, so on top of it (as `file_menu_button` does).
        let undo = archived.then(|| {
            ui.interact(
                egui::Rect::from_center_size(
                    egui::pos2(rect.right() - UNARCHIVE_X, rect.center().y),
                    egui::Vec2::splat(22.0),
                ),
                egui::Id::unique(("unarchive", &p.id)),
                egui::Sense::click(),
            )
        });
        let lit = resp.hovered();
        let fg = if selected {
            color::text()
        } else if lit {
            theme::text::strong()
        } else if archived {
            theme::text::dim()
        } else {
            theme::text::muted()
        };
        let painter = ui.painter();
        ui::list_row_ground(painter, rect, selected, lit);
        project_dot(
            painter,
            egui::pos2(rect.left() + 18.0, rect.center().y),
            // An archived project's dot at 45% opacity.
            if archived {
                swatch(&p.color).gamma_multiply(0.45)
            } else {
                swatch(&p.color)
            },
        );
        let tail = match kind {
            ProjectRowKind::Active(n) => painter.text(
                egui::pos2(rect.right() - 12.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                n.to_string(),
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::faint(),
            ),
            ProjectRowKind::Archived => painter.text(
                egui::pos2(rect.right() - UNARCHIVE_X, rect.center().y),
                egui::Align2::CENTER_CENTER,
                icon::ARROW_COUNTER_CLOCKWISE,
                theme::icon_font(ui::CONTROL_GLYPH_PT),
                if undo.as_ref().is_some_and(egui::Response::hovered) {
                    color::text()
                } else {
                    theme::text::faint()
                },
            ),
        };
        // Short of the count or the unarchive glyph, so a long name never runs under it.
        let x = rect.left() + 34.0;
        let font = egui::FontId::proportional(ui::CONTROL_PT);
        let (name, cut) = ui::cut_line(painter, &shown, font, fg, tail.left() - 8.0 - x);
        painter.galley(
            egui::pos2(x, rect.center().y - name.size().y / 2.0),
            name,
            fg,
        );
        let resp = ui::say_whole_if_cut(resp, cut, &shown);
        if let Some(undo) = undo {
            // The tooltip needs the glyph's own `Response`; a `Ui::scope` shows none.
            let undo = undo.on_hover_text("Unarchive");
            if undo.clicked() && !self.dash.menu_was_up {
                return ProjectRowHit::Unarchive;
            }
        }
        // A click spent dismissing a menu must not also re-nav; *Unarchive* shares this rect.
        if resp.clicked() && !self.dash.menu_was_up {
            ProjectRowHit::Select
        } else {
            ProjectRowHit::None
        }
    }
}

/// The sidebar's *Archived projects* heading: a caret, the words, and how many.
/// Returns whether it was clicked.
///
/// The whole row is the control; it is not a [`section_label`] with additions, since
/// that one is inert.
fn archived_header(ui: &mut egui::Ui, open: bool, count: usize) -> bool {
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::click());
    let fg = if resp.hovered() {
        theme::text::muted()
    } else {
        theme::text::faint()
    };
    let p = ui.painter();
    ui::fold_caret(p, egui::pos2(rect.left() + 12.0, rect.center().y), open, fg);
    p.text(
        egui::pos2(rect.left() + 26.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Archived projects",
        egui::FontId::proportional(ui::CAPTION_PT),
        fg,
    );
    p.text(
        egui::pos2(rect.right() - 12.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count.to_string(),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
    resp.clicked()
}
