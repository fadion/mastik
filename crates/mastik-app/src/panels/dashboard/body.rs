//! The library's body: which documents a page shows and in what order, the
//! heading and its controls (view, sort, project filter), the drop hint and the
//! empty state.

use super::*;

impl MastikApp {
    /// The heading, the controls beside it, and the documents.
    pub(super) fn dashboard_body(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        let mut entries = self.visible_entries();
        // The document the continue card offers is not a card a second time.
        let continuing = self.continue_entry();
        if let Some(c) = &continuing {
            entries.retain(|e| e.path != c.path);
        }
        // A selection that names nothing is cleared here, against the list on screen: the
        // keys act on it and a filtered-off one cannot be dismissed.
        if self
            .dash
            .selected
            .as_ref()
            .is_some_and(|p| !entries.iter().any(|e| &e.path == p))
        {
            self.dash.selected = None;
        }
        // Before anything draws, so a card the arrows moved onto scrolls into view the
        // same frame; after the clear, so the index is into the list on screen.
        self.dashboard_keys(&ui.ctx().clone(), &entries, act);
        // Registered before the cards so the cards win: egui's hit test takes the last
        // widget at a point, and a later background would swallow every card click.
        let background = ui.interact(
            ui.max_rect(),
            egui::Id::unique("library-body-background"),
            egui::Sense::click(),
        );
        self.dashboard_header(ui, entries.len());
        ui.add_space(14.0);

        // The same predicate the cards are drawn from, or the heading appears over nothing.
        let show_projects = self.dash.nav == Nav::Recent
            && self.dash.search_page.is_none()
            && !self.recent_projects().is_empty();
        // A project's grid ends in a *New file* card, so it needs no empty state, except
        // while the library's folder is missing (`new_file_into`).
        let new_file = self.new_file_into();

        if entries.is_empty() && !show_projects && new_file.is_none() && continuing.is_none() {
            self.empty_state(ui);
        } else {
            egui::ScrollArea::vertical()
                .auto_shrink([false; 2])
                .show(ui, |ui| {
                    let lead = match &continuing {
                        Some(entry) => {
                            let lead = self.continue_row(ui, entry, &entries, act);
                            ui.add_space(20.0);
                            lead
                        }
                        None => (0, Vec::new()),
                    };
                    // Files left over once the continue row has laid its own.
                    let rest = entries.len() > lead.0 || new_file.is_some();
                    if show_projects {
                        self.project_cards(ui);
                        if rest || continuing.is_none() {
                            ui.add_space(20.0);
                            section_label(ui, "Files");
                            ui.add_space(6.0);
                        }
                    }
                    if entries.is_empty() && new_file.is_none() {
                        if continuing.is_none() {
                            self.empty_state(ui);
                        }
                    } else if self.dash.list_view {
                        self.file_list(ui, &entries, new_file.as_deref(), act);
                    } else {
                        self.file_grid(ui, &entries, lead, new_file.as_deref(), act);
                    }
                });
        }
        if background.clicked() {
            self.dash.selected = None;
        }
    }

    /// *Drop to import* — the outline and the words, while files are over the window.
    /// It borrows the canvas drop indicator's colour. The outline marks only the body
    /// while [`Self::take_dropped_documents`] takes a drop anywhere: under-promising.
    pub(super) fn library_drop_hint(&self, ui: &egui::Ui, rect: egui::Rect) {
        let files = ui.input(|i| i.raw.hovered_files.len());
        if files == 0 {
            return;
        }
        let p = ui.painter();
        p.rect_stroke(
            rect,
            egui::CornerRadius::ZERO,
            egui::Stroke::new(2.0, theme::color::SELECT),
            egui::StrokeKind::Inside,
        );
        let into = match &self.dash.nav {
            Nav::Project(id) => self
                .library
                .projects
                // `destination`, as the card files: an archived project files as none.
                .destination(id)
                .map(|p| format!("Drop to import into {}", self.library.shown_project(p))),
            _ => None,
        };
        p.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            into.unwrap_or_else(|| "Drop to import".into()),
            egui::FontId::proportional(ui::TITLE_PT),
            theme::color::select_ink(),
        );
    }

    /// The documents the current nav and filter select, sorted. Cloned rather than
    /// borrowed so the drawing code can call back into `&mut self` (see [`Act`]).
    pub(super) fn visible_entries(&self) -> Vec<Entry> {
        let mut out = match (&self.dash.search_page, &self.dash.nav) {
            // Ranked, which *Best match* keeps; nothing while names are masked.
            (Some(_), _) if crate::private::on() => Vec::new(),
            (Some(q), _) => self
                .search_matches(&search::words(q))
                .iter()
                .map(|m| m.entry.clone())
                .collect(),
            (None, nav) => self.nav_entries(nav),
        };
        // A scoped *Show all* lists its project's matches whether or not the
        // header offers the filter: with every project archived it does not, and
        // the page would list more than the dropdown counted.
        let filter = match self.filter_applies() {
            true => self.dash.filter.as_ref(),
            false => self
                .dash
                .search_page
                .as_ref()
                .and(self.dash.scope_filter.as_ref()),
        };
        if let Some(filter) = filter {
            out.retain(|e| e.meta.project.as_deref() == Some(filter.as_str()));
        }
        if self.sort_applies() {
            let index = &self.index;
            self.library
                .sort_entries_with(&mut out, self.sort_by(), |e| {
                    index.get(e).map(|f| f.pages.len())
                });
        }
        out
    }

    /// The documents a sidebar entry holds, before the filter and the sort.
    fn nav_entries(&self, nav: &Nav) -> Vec<Entry> {
        match nav {
            Nav::Recent => self.library.recent(),
            Nav::All => self.library.entries.clone(),
            Nav::Starred => self
                .library
                .entries
                .iter()
                .filter(|e| self.is_starred(e))
                .cloned()
                .collect(),
            Nav::Kits => self
                .library
                .entries
                .iter()
                .filter(|e| is_kit(&self.library, e))
                .cloned()
                .collect(),
            // The cache, for `nav_count`'s reason.
            Nav::Trash => self.library.trashed().to_vec(),
            Nav::Project(id) => self
                .library
                .entries
                .iter()
                .filter(|e| e.meta.project.as_deref() == Some(id.as_str()))
                .cloned()
                .collect(),
        }
    }

    /// Whether the sort control is offered, and so whether
    /// [`MastikApp::visible_entries`] applies it.
    ///
    /// False on *Recent*, whose order (when this machine opened each document) is
    /// the page's point and which no `Sort` reproduces; true on the results page,
    /// whichever page it was opened over.
    pub(super) fn sort_applies(&self) -> bool {
        self.dash.search_page.is_some() || self.dash.nav != Nav::Recent
    }

    /// The fields the sort menu and the list headers offer on this page, in the
    /// menu's order, so every list column sorts. *Best match* only on the results
    /// page, where it leads; *Last opened* leads on *Starred* and *Kits*, lists
    /// you return to; *Project* not inside a project, where it sorts nothing.
    pub(super) fn sort_fields(&self) -> Vec<Sort> {
        let mut out = Vec::new();
        let page = self.dash.search_page.is_some();
        if page {
            out.push(Sort::Best);
        }
        match !page && matches!(self.dash.nav, Nav::Starred | Nav::Kits) {
            true => out.extend([Sort::Opened, Sort::Edited]),
            false => out.extend([Sort::Edited, Sort::Opened]),
        }
        out.push(Sort::Name);
        if page || !matches!(self.dash.nav, Nav::Project(_)) {
            out.push(Sort::Project);
        }
        out.extend([Sort::Created, Sort::Size, Sort::Pages]);
        out
    }

    /// The sort in force on this page: the results page and *Starred* and *Kits*
    /// keep their own (*Best match* and *Last opened* until one is picked), and a
    /// field this page does not offer falls back to *Last edited* without
    /// forgetting the choice.
    pub(crate) fn sort_by(&self) -> SortBy {
        let by = match (&self.dash.search_page, &self.dash.nav) {
            (Some(_), _) => self.dash.page_sort.unwrap_or(SortBy::natural(Sort::Best)),
            (None, Nav::Starred | Nav::Kits) => {
                self.dash.list_sort.unwrap_or(SortBy::natural(Sort::Opened))
            }
            _ => self.dash.sort,
        };
        match self.sort_fields().contains(&by.field) {
            true => by,
            false => SortBy::natural(Sort::Edited),
        }
    }

    /// Put `by` in force on this page, into the slot [`Self::sort_by`] reads.
    /// Session state: the default lives in Settings. A change redoes the frame:
    /// the entries were sorted before the control was drawn, and the day headings
    /// read the new sort, so this frame would show the old order grouped by the new.
    pub(super) fn set_sort(&mut self, ctx: &egui::Context, by: SortBy) {
        if by != self.sort_by() {
            ctx.request_discard("library sort changed");
        }
        match (&self.dash.search_page, &self.dash.nav) {
            (Some(_), _) => self.dash.page_sort = Some(by),
            (None, Nav::Starred | Nav::Kits) => self.dash.list_sort = Some(by),
            _ => self.dash.sort = by,
        }
    }

    /// The projects *Recent* shows cards for — the active ones that have a file
    /// in them. Narrower than [`project::Projects::active`], which the sidebar uses:
    /// an empty project needs a page but not a "0 files" card.
    pub(super) fn recent_projects(&self) -> Vec<project::Project> {
        self.library
            .projects
            .active()
            .filter(|p| self.library.file_count(&p.id) > 0)
            .cloned()
            .collect()
    }

    // No `act` parameter: the two things this commits (`dash.deleting_project`,
    // `dash.edit_project`) open a card and mutate no list, so they bypass `Act`.
    fn dashboard_header(&mut self, ui: &mut egui::Ui, count: usize) {
        if let (Nav::Project(id), None) = (&self.dash.nav, &self.dash.search_page)
            && let Some(p) = self.library.projects.get(id).cloned()
        {
            self.project_header(ui, &p, count);
            return;
        }
        let (heading, subheading) = self.heading(count);
        ui.horizontal(|ui| {
            // The tall item first: a `horizontal` row centres each item against the
            // height known when it is placed.
            ui.vertical(|ui| {
                ui.label(
                    egui::RichText::new(&heading)
                        .size(ui::HEADING_PT)
                        .color(theme::text::strong()),
                );
                // On the results page a matching project is no card but a link in
                // the line: *14 files and 1 project*.
                let project = self.page_project();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.label(
                        egui::RichText::new(subheading)
                            .size(ui::SMALL_PT)
                            .color(theme::text::dim()),
                    );
                    if let Some((id, n)) = project {
                        ui.label(
                            egui::RichText::new(" and ")
                                .size(ui::SMALL_PT)
                                .color(theme::text::dim()),
                        );
                        let link = ui::word_link(ui, &ui::count(n, "project"), false);
                        if link.clicked() && !self.dash.menu_was_up {
                            self.dash.go_to(Nav::Project(id));
                        }
                    }
                });
            });

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.header_controls(ui);
            });
        });
    }

    /// A project's page header: its *Recent* mosaic of the five newest files
    /// ([`Self::project_mosaic`]), then its colour and name, its description when
    /// it has one, and the counts; the body header's controls sit under it,
    /// right-aligned. An empty project shows no mosaic.
    fn project_header(&mut self, ui: &mut egui::Ui, p: &project::Project, count: usize) {
        let dot = swatch(&p.color);
        let (_, counts) = self.heading(count);
        // Private mode masks it as it masks the name: it is left out.
        let description = p.description.clone().filter(|_| !crate::private::on());
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 16.0;
            if self.library.file_count(&p.id) > 0 {
                let (rect, _) = ui.allocate_exact_size(
                    egui::vec2(PROJECT_HEADER_MOSAIC_W, MOSAIC_H),
                    egui::Sense::hover(),
                );
                self.project_mosaic(ui, &p.id, rect, dot);
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (rect, _) =
                        ui.allocate_exact_size(egui::Vec2::splat(DOT), egui::Sense::hover());
                    project_dot(ui.painter(), rect.center(), dot);
                    ui.label(
                        egui::RichText::new(self.library.shown_project(p))
                            .size(ui::HEADING_PT)
                            .color(theme::text::strong()),
                    );
                });
                if let Some(d) = description {
                    ui.label(
                        egui::RichText::new(d)
                            .size(ui::CONTROL_PT)
                            .color(theme::text::muted()),
                    );
                }
                ui.label(
                    egui::RichText::new(counts)
                        .size(ui::SMALL_PT)
                        .color(theme::text::dim()),
                );
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.header_controls(ui);
            });
        });
    }

    /// The body header's controls, laid right to left from the right margin: a
    /// project's *Delete* and *Edit*, the view switch, the sort and the filter.
    fn header_controls(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 8.0;
        // Two plain buttons rather than a ⋮ menu: the destructive one is a glyph to aim at.
        if let (Nav::Project(id), None) = (self.dash.nav.clone(), &self.dash.search_page) {
            if delete_project_button(ui).clicked() && !self.dash.menu_was_up {
                self.dash.deleting_project = Some(DeleteProject {
                    id: id.clone(),
                    keep_files: true,
                    transfer_to: None,
                });
            }
            // After *Delete project*: a right-to-left row places the first item at
            // the right margin. Drawn only when the project resolves, unlike
            // *Delete project*, which stays useful for one `projects.json` lost.
            if let Some(p) = self.library.projects.get(&id).cloned()
                && ui::action_button(
                    ui,
                    icon::PENCIL_SIMPLE,
                    "Edit project",
                    FieldButton::Off,
                    egui::vec2(
                        ui::action_button_w(ui.ctx(), "Edit project"),
                        HEADER_CONTROL_H,
                    ),
                )
                .clicked()
                && !self.dash.menu_was_up
            {
                // Its name field shows the real name.
                if crate::private::on() {
                    self.session.info(crate::private::DECLINE_RENAME);
                } else {
                    self.dash.edit_project = Some(EditProject::of(&p));
                }
            }
        }
        // A segmented track, not two icon buttons: one of grid and list is always on.
        let selected = usize::from(self.dash.list_view);
        let picked = ui::segmented_tipped(
            ui,
            VIEW_TRACK_W,
            VIEW_CELL_H,
            2,
            selected,
            |_| true,
            |i| if i == 0 { "Grid view" } else { "List view" },
            |p, i, rect, on| {
                let glyph = if i == 0 {
                    icon::SQUARES_FOUR
                } else {
                    icon::ROWS
                };
                ui::segment_glyph(p, rect, glyph, on);
            },
        );
        // Writes no preference: the `dashboard_*` defaults are set only in Settings.
        // A change redoes the frame: the continue card and the entries beside it
        // were settled for the old view before this control was drawn.
        if let Some(i) = picked
            && self.dash.list_view != (i == 1)
        {
            self.dash.list_view = i == 1;
            ui.ctx().request_discard("library view changed");
        }
        self.sort_control(ui);
        self.project_filter(ui);
    }

    /// Whether the project filter is offered, and so whether
    /// [`MastikApp::visible_entries`] applies it: one predicate for the control and
    /// the selection, or a filter set on *All files* would keep selecting on
    /// *Recent* with no control to unset it. Not on *Recent*, not inside a project,
    /// and not without an active project to filter by.
    pub(super) fn filter_applies(&self) -> bool {
        (self.dash.search_page.is_some()
            || matches!(
                self.dash.nav,
                Nav::All | Nav::Starred | Nav::Kits | Nav::Trash
            ))
            && self.library.projects.active().next().is_some()
    }

    /// Whether a click on the sort or the filter button toggles its menu: always
    /// while either of the two is open, so a second click closes it and a click on
    /// the other swaps them, and otherwise not on a click that dismissed another
    /// library menu.
    fn header_menu_may_toggle(&self) -> bool {
        self.dash.sort_open || self.dash.filter_open || !self.dash.menu_was_up
    }

    /// *All projects ⌄* — the body header's project filter: a button and an `Area`, not
    /// a `ComboBox`, because the closed state carries a colour dot. The ground is
    /// [`ui::button_face`]'s; [`FieldButton::Set`] lights while open or filtering.
    fn project_filter(&mut self, ui: &mut egui::Ui) {
        // A filter naming a vanished project is no filter. Above the early return on
        // purpose: deleting the last project is exactly when the control is not drawn.
        let current = self
            .dash
            .filter
            .as_ref()
            .and_then(|id| self.library.projects.projects.iter().find(|p| &p.id == id))
            .map(|p| (self.library.shown_project(p), swatch(&p.color)));
        if self.dash.filter.is_some() && current.is_none() {
            self.dash.filter = None;
        }
        if !self.filter_applies() {
            // Closed as well as hidden, or the dropdown reappears on the next screen.
            self.dash.filter_open = false;
            return;
        }
        let (label, dot) = current.unwrap_or_else(|| (ALL_PROJECTS.to_owned(), theme::text::dim()));

        let w = FILTER_W;
        let (rect, resp, fg) = ui::button_face(
            ui,
            egui::vec2(w, HEADER_CONTROL_H),
            if self.dash.filter_open || self.dash.filter.is_some() {
                FieldButton::Set
            } else {
                FieldButton::Off
            },
        );
        let p = ui.painter();
        project_dot(
            p,
            egui::pos2(rect.left() + FILTER_PAD_X + DOT / 2.0, rect.center().y),
            dot,
        );
        let (_, cut) = cut_text(
            p,
            egui::pos2(rect.left() + FILTER_PAD_X + DOT + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            &label,
            ui::CONTROL_PT,
            fg,
            w - FILTER_PAD_X * 2.0 - DOT - 7.0 - ui::COMBO_CHEVRON_PT - 5.0,
        );
        let resp = ui::say_whole_if_cut(resp, cut, &label);
        ui.painter().text(
            egui::pos2(rect.right() - FILTER_PAD_X, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            icon::CARET_DOWN,
            theme::icon_font(ui::COMBO_CHEVRON_PT),
            ui::combo_chevron_ink(),
        );
        if resp.clicked() && self.header_menu_may_toggle() {
            self.dash.filter_open = !self.dash.filter_open;
            self.dash.sort_open = false;
            self.dash.menu_keys = MenuKeys::default();
        }
        if self.dash.filter_open {
            self.project_filter_menu(ui, rect);
        }
    }

    /// The body header's sort control: the field in force behind the sort glyph,
    /// opening [`Self::sort_menu`]. Built as the project filter beside it is, a
    /// [`ui::button_face`] and an [`anchored_menu`](menus::anchored_menu), so the two
    /// dropdowns open, light and close alike. Its width is the widest field's, so it
    /// never twitches.
    fn sort_control(&mut self, ui: &mut egui::Ui) {
        if !self.sort_applies() {
            self.dash.sort_open = false;
            return;
        }
        let fields = self.sort_fields();
        let w = sort_button_w(ui.ctx(), &fields);
        let (rect, resp, fg) = ui::button_face(
            ui,
            egui::vec2(w, HEADER_CONTROL_H),
            if self.dash.sort_open {
                FieldButton::Set
            } else {
                FieldButton::Off
            },
        );
        let p = ui.painter();
        p.text(
            egui::pos2(rect.left() + FILTER_PAD_X, rect.center().y),
            egui::Align2::LEFT_CENTER,
            icon::ARROWS_DOWN_UP,
            theme::icon_font(ui::CONTROL_GLYPH_PT),
            fg,
        );
        p.text(
            egui::pos2(
                rect.left() + FILTER_PAD_X + ui::CONTROL_GLYPH_PT + SORT_GLYPH_GAP,
                rect.center().y,
            ),
            egui::Align2::LEFT_CENTER,
            self.sort_by().field.label(),
            egui::FontId::proportional(ui::CONTROL_PT),
            fg,
        );
        p.text(
            egui::pos2(rect.right() - FILTER_PAD_X, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            icon::CARET_DOWN,
            theme::icon_font(ui::COMBO_CHEVRON_PT),
            ui::combo_chevron_ink(),
        );
        if resp.on_hover_text("Sort").clicked() && self.header_menu_may_toggle() {
            self.dash.sort_open = !self.dash.sort_open;
            self.dash.filter_open = false;
            self.dash.menu_keys = MenuKeys::default();
        }
        if self.dash.sort_open {
            self.sort_menu(ui, rect, &fields);
        }
    }

    /// The title and the line under it, for the current nav, the line counting the
    /// `n` items shown.
    fn heading(&self, n: usize) -> (String, String) {
        let nav = &self.dash.nav;
        let files = ui::count(n, "file");
        if let Some(q) = &self.dash.search_page {
            // The query may name what private mode hides.
            let shown = match crate::private::on() {
                true => "Results".to_string(),
                false => format!("Results for “{}”", q.trim()),
            };
            return (shown, files);
        }
        match nav {
            Nav::Recent => (nav.label().into(), "Picked up where you left off".into()),
            Nav::All | Nav::Starred => (nav.label().into(), files),
            Nav::Kits => (nav.label().into(), ui::count(n, "kit")),
            Nav::Trash => (
                nav.label().into(),
                match self.prefs.trash_keep_days {
                    // The zero case says the opposite of "kept for 0 days".
                    0 => format!("{files} · deleted straight away"),
                    d => format!("{files} · kept for {d} days"),
                },
            ),
            Nav::Project(id) => match self.library.projects.get(id) {
                Some(p) => {
                    let touched = self
                        .library
                        .project_touched(id)
                        .map(|t| clock::relative_label(clock::since(t)).to_lowercase())
                        .unwrap_or_else(|| "never".into());
                    (
                        self.library.shown_project(p),
                        format!("{files} · updated {touched}"),
                    )
                }
                None => ("Project".into(), files),
            },
        }
    }

    /// Why `entry` is on the results page, when its name does not say: the
    /// reason its content matched. `None` off the page and for a name match.
    pub(super) fn page_reason(&self, entry: &Entry) -> Option<index::Reason> {
        let q = self.dash.search_page.as_deref()?;
        self.search_matches(&search::words(q))
            .of(&entry.path)?
            .reason
            .clone()
    }

    /// The results page's matching projects, as the header's link: the best
    /// one's id, which the link opens, and how many match.
    fn page_project(&self) -> Option<(String, usize)> {
        let q = self.dash.search_page.as_deref()?;
        if crate::private::on() {
            return None;
        }
        let projects = self.ranked_projects(&search::words(q));
        let best = projects.first()?.0.id.clone();
        Some((best, projects.len()))
    }

    fn empty_state(&mut self, ui: &mut egui::Ui) {
        ui.add_space(60.0);
        // A missing folder (`library::state::Library::root_unavailable`) answers
        // every nav, first: the other sentences would lie.
        let unavailable = self.library.root_unavailable;
        let page = self.dash.search_page.is_some();
        let (glyph, head, sub) = match &self.dash.nav {
            // No path under the sentence: the base folder lives in Settings.
            _ if unavailable => (
                icon::FOLDER_SIMPLE,
                "The library's folder is not available",
                "Check the base folder in Settings",
            ),
            _ if page && crate::private::on() => {
                (icon::MAGNIFYING_GLASS, crate::private::DECLINE_SEARCH, "")
            }
            _ if page => (icon::MAGNIFYING_GLASS, "No files match", "Try other words"),
            Nav::Recent => (
                icon::CLOCK_COUNTER_CLOCKWISE,
                "Nothing opened yet",
                "Files you open on this computer show up here",
            ),
            Nav::Starred => (
                icon::STAR,
                "No starred files",
                "Star a file and it shows up here",
            ),
            Nav::Kits => (
                icon::PACKAGE,
                "No kits yet",
                "Make a file a kit from its menu to share its components",
            ),
            Nav::Trash => (
                icon::TRASH_SIMPLE,
                "The trash is empty",
                "Files you delete wait here",
            ),
            _ => (icon::FILES, "No files here yet", "Make a new file to start"),
        };
        let ink = match unavailable {
            true => color::warn(),
            false => theme::text::dim(),
        };
        ui::empty_state_ink(ui, Some(glyph), ink, head, sub, |_| ());
    }
}
