//! The library's grid: the continue card and its row, the project cards and their
//! mosaics, the file grid and its day groups, and a file card with its covers.

use super::*;

impl MastikApp {
    /// The document *Recent*'s continue card offers: the one last opened here,
    /// only while no tab holds it (its tab is a click away) and it is still in
    /// the library. Never on the results page, and never in the list view, which
    /// has no room for a card.
    pub(crate) fn continue_entry(&self) -> Option<Entry> {
        if self.dash.nav != Nav::Recent || self.dash.search_page.is_some() || self.dash.list_view {
            return None;
        }
        let entry = self.library.recent().into_iter().next()?;
        self.tab_of_path(&entry.path).is_none().then_some(entry)
    }

    /// Where `entry` was left here, as the continue card draws and names it: the
    /// camera's shot, and *Cart · at 140%*. The page's name comes from the
    /// index; with no camera recorded, the rest cover and no line.
    pub(super) fn left_at(&self, entry: &Entry) -> (cover::Shot, Option<String>) {
        let view = entry
            .meta
            .id
            .as_ref()
            .and_then(|id| self.library.local.last_view.get(id));
        let Some(v) = view else {
            return (cover::Shot::Rest, None);
        };
        let shot = cover::Shot::View {
            page: v.page.clone(),
            x: v.x,
            y: v.y,
            zoom: v.zoom,
        };
        let page = self.index.get(entry).and_then(|f| {
            let at = f.pages.iter().position(|p| p.id == v.page)?;
            Some(crate::private::page_named(&f.pages[at].name, at).into_owned())
        });
        let zoom = format!("at {}%", (v.zoom * 100.0).round() as i64);
        let line = match page {
            Some(page) => format!("{page} · {zoom}"),
            None => zoom,
        };
        (shot, Some(line))
    }

    /// *Continue* at the top of *Recent*: the last document, its cover drawn at
    /// the camera it was left on, cropped to the card rather than framed on the
    /// page, so it shows what you were looking at; then its name, where it was
    /// left, its project and age, and a *Continue* button. A click anywhere on it
    /// opens the document, as every card does. `w` wide.
    fn continue_card(&mut self, ui: &mut egui::Ui, entry: &Entry, w: f32, act: &mut Option<Act>) {
        let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, CONTINUE_H), egui::Sense::click());
        let opacity = ui.opacity();
        ui.multiply_opacity(self.opening_alpha(entry));
        let dot = self
            .library
            .project_of(entry)
            .map(|p| swatch(&p.color))
            .unwrap_or(theme::text::faint());
        // Lit over the *Continue* button too, which `resp.hovered()` is not.
        card_ground(ui.painter(), rect, false, ui.rect_contains_pointer(rect));
        let plate = egui::Rect::from_min_size(
            rect.min + egui::Vec2::splat(PROJECT_PAD),
            egui::vec2(
                (w * CONTINUE_COVER_SHARE).max(1.0),
                CONTINUE_H - PROJECT_PAD * 2.0,
            ),
        );
        ui.painter()
            .rect_filled(plate, egui::CornerRadius::same(6), dot.gamma_multiply(0.14));
        let (shot, line) = self.left_at(entry);
        let texture = match ui.is_rect_visible(plate) {
            true => self.covers.get_shot(ui.ctx(), entry, &shot).cloned(),
            false => None,
        };
        if let Some(texture) = texture {
            fit_cover(ui.painter(), &texture, plate, 6.0);
        }
        let x = plate.right() + 20.0;
        let text_w = (rect.right() - x - 20.0).max(0.0);
        let p = ui.painter();
        let mut y = plate.top() + 14.0;
        p.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            elide(ui, &self.library.shown_entry(entry), ui::TITLE_PT, text_w),
            egui::FontId::proportional(ui::TITLE_PT),
            theme::text::strong(),
        );
        if let Some(line) = line {
            y += 22.0;
            p.text(
                egui::pos2(x, y),
                egui::Align2::LEFT_CENTER,
                elide(ui, &line, ui::SMALL_PT, text_w),
                egui::FontId::proportional(ui::SMALL_PT),
                theme::text::dim(),
            );
        }
        let project = self
            .library
            .project_of(entry)
            .map(|p| self.library.shown_project(p))
            .unwrap_or_else(|| "Unfiled".into());
        let age = clock::relative_label(clock::since(entry.modified)).to_lowercase();
        y += 18.0;
        p.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            elide(
                ui,
                &format!("{project} · edited {age}"),
                ui::SMALL_PT,
                text_w,
            ),
            egui::FontId::proportional(ui::SMALL_PT),
            theme::text::faint(),
        );
        let button = egui::Rect::from_min_size(
            egui::pos2(x, plate.bottom() - ui::CONTROL_H),
            egui::vec2(ui::action_button_w(ui.ctx(), "Continue"), ui::CONTROL_H),
        );
        // A child, not a scope: a scope would move the row's cursor to the button's
        // end, and the cards beside the continue card would start there.
        let pressed = ui::action_button(
            &mut ui.new_child(egui::UiBuilder::new().max_rect(button)),
            icon::ARROW_RIGHT,
            "Continue",
            FieldButton::Primary,
            button.size(),
        )
        .clicked();
        if (pressed || resp.clicked()) && !self.dash.menu_was_up && self.can_open() {
            *act = Some(Act::Open(entry.path.clone()));
        }
        ui.set_opacity(opacity);
    }

    /// The *Continue* row: the continue card across the grid's columns up to
    /// [`continue_span`], and the first of `entries` in two rows of cards beside
    /// it in the columns left. Returns how many of `entries` it laid and the rows
    /// it laid them in, as [`DashboardState::grid_rows`] holds them, for
    /// [`Self::file_grid`] to go on from.
    pub(super) fn continue_row(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        entries: &[Entry],
        act: &mut Option<Act>,
    ) -> (usize, Vec<(usize, usize)>) {
        section_label(ui, "Continue");
        ui.add_space(6.0);
        let width = ui.available_width();
        let cols = grid_cols(width);
        let span = continue_span(width);
        let card_w = card_width(width);
        let beside = cols - span;
        let w = match beside {
            0 => width,
            _ => span as f32 * card_w + (span - 1) as f32 * GRID_GAP,
        };
        let laid = entries.len().min(beside * 2);
        let rows: Vec<(usize, usize)> = (0..laid)
            .step_by(beside.max(1))
            .map(|s| (s, span))
            .collect();
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = GRID_GAP;
            self.continue_card(ui, entry, w, act);
            if laid == 0 {
                return;
            }
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (r, &(start, _)) in rows.iter().enumerate() {
                    if r > 0 {
                        ui.add_space(GRID_GAP);
                    }
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = GRID_GAP;
                        for e in &entries[start..(start + beside).min(laid)] {
                            self.file_card(ui, e, card_w, act);
                        }
                    });
                }
            });
        });
        (laid, rows)
    }

    /// The row of project cards at the top of *Recent*.
    pub(super) fn project_cards(&mut self, ui: &mut egui::Ui) {
        section_label(ui, "Projects");
        ui.add_space(6.0);
        let gap = GRID_GAP;
        let cols = grid_cols(ui.available_width());
        let card_w = card_width(ui.available_width());
        let projects = self.recent_projects();
        let mut go: Option<String> = None;
        for row in projects.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for p in row {
                    let count = self.library.file_count(&p.id);
                    let touched = self
                        .library
                        .project_touched(&p.id)
                        .map(|t| clock::relative_label(clock::since(t)))
                        .unwrap_or_else(|| "Empty".into());
                    if self.project_card(ui, p, card_w, count, &touched) && !self.dash.menu_was_up {
                        go = Some(p.id.clone());
                    }
                }
            });
            ui.add_space(gap);
        }
        if let Some(id) = go {
            self.dash.go_to(Nav::Project(id));
        }
    }

    /// One project card: a mosaic of its files, then its name, then its two facts.
    /// Returns whether it was clicked.
    fn project_card(
        &mut self,
        ui: &mut egui::Ui,
        p: &project::Project,
        w: f32,
        count: usize,
        touched: &str,
    ) -> bool {
        let shown = self.library.shown_project(p);
        let (rect, resp) =
            ui.allocate_exact_size(egui::vec2(w, PROJECT_CARD_H), egui::Sense::click());
        let dot = swatch(&p.color);
        card_ground(ui.painter(), rect, false, resp.hovered());
        let mosaic = egui::Rect::from_min_size(
            rect.min + egui::Vec2::splat(PROJECT_PAD),
            egui::vec2(w - PROJECT_PAD * 2.0, MOSAIC_H),
        );
        self.project_mosaic(ui, &p.id, mosaic, dot);

        let name_y = mosaic.bottom() + PROJECT_ROW_GAP + 8.0;
        let painter = ui.painter();
        project_dot(
            painter,
            egui::pos2(rect.left() + PROJECT_PAD + DOT / 2.0, name_y),
            dot,
        );
        painter.text(
            egui::pos2(rect.left() + PROJECT_PAD + DOT + 7.0, name_y),
            egui::Align2::LEFT_CENTER,
            elide(
                ui,
                &shown,
                ui::CONTROL_PT,
                w - PROJECT_PAD * 2.0 - DOT - 7.0,
            ),
            egui::FontId::proportional(ui::CONTROL_PT),
            theme::text::strong(),
        );
        ui.painter().text(
            egui::pos2(rect.left() + PROJECT_PAD, rect.bottom() - PROJECT_PAD - 6.0),
            egui::Align2::LEFT_CENTER,
            format!("{} · {touched}", ui::count(count, "file")),
            egui::FontId::proportional(ui::SMALL_PT),
            theme::text::faint(),
        );
        resp.clicked()
    }

    /// The project card's picture: up to [`MOSAIC_MAX`] of its files' covers, newest
    /// first by `Entry::modified`, so the big cell is the file most recently touched.
    /// The layout rule is stated and tested in the free [`mosaic_cells`].
    pub(super) fn project_mosaic(
        &mut self,
        ui: &mut egui::Ui,
        id: &str,
        rect: egui::Rect,
        dot: egui::Color32,
    ) {
        if !ui.is_rect_visible(rect) {
            return;
        }
        let mut files: Vec<Entry> = self
            .library
            .entries
            .iter()
            .filter(|e| e.meta.project.as_deref() == Some(id))
            .cloned()
            .collect();
        files.sort_by_key(|e| std::cmp::Reverse(e.modified));
        files.truncate(MOSAIC_MAX);
        if files.is_empty() {
            return;
        }
        for (entry, cell) in files.iter().zip(mosaic_cells(files.len(), rect)) {
            ui.painter()
                .rect_filled(cell, egui::CornerRadius::same(4), dot.gamma_multiply(0.14));
            if let Some(texture) = self.covers.get(ui.ctx(), entry).cloned() {
                fit_cover(ui.painter(), &texture, cell, 4.0);
            }
        }
    }

    /// The project a *New file* card can promise to file into, by name.
    ///
    /// `None` unless the nav's project resolves and may receive a document
    /// ([`project::Projects::destination`] refuses an archived one) and the library
    /// folder is there ([`MastikApp::library_writable`]); `None` also lets the empty
    /// state through. `pub(crate)` so a test in `app.rs` can check card and act agree.
    pub(crate) fn new_file_into(&self) -> Option<String> {
        if self.library.root_unavailable || self.dash.search_page.is_some() {
            return None;
        }
        match &self.dash.nav {
            Nav::Project(id) => self
                .library
                .projects
                .destination(id)
                .map(|p| self.library.shown_project(p)),
            _ => None,
        }
    }

    /// The grid of file cards, with the dashed *New file* card after the last one
    /// when there is a project to put it in.
    ///
    /// Slots are counted by index, not `chunks`, so the *New file* card can finish a
    /// short last row. The first `lead` of `entries` were laid already, in the
    /// rows `lead_rows` starts ([`Self::continue_row`]); the grid goes on after them.
    pub(super) fn file_grid(
        &mut self,
        ui: &mut egui::Ui,
        entries: &[Entry],
        (lead, lead_rows): (usize, Vec<(usize, usize)>),
        new_file: Option<&str>,
        act: &mut Option<Act>,
    ) {
        let gap = GRID_GAP;
        let cols = grid_cols(ui.available_width());
        let card_w = card_width(ui.available_width());
        self.dash.grid_cols = cols;
        let groups: Vec<_> = self
            .day_groups(entries)
            .into_iter()
            .map(|(b, r)| (b, r.start.max(lead)..r.end))
            // A group the lead used up is gone, heading and all.
            .filter(|(_, r)| lead == 0 || r.end > r.start)
            .collect();
        let last = groups.len().saturating_sub(1);
        let mut rows = lead_rows;
        for (g, (bucket, range)) in groups.into_iter().enumerate() {
            if let Some(b) = bucket {
                day_label(ui, b);
                ui.add_space(6.0);
            }
            // Each group starts a row of its own; the *New file* card ends the last.
            let slots = range.len() + usize::from(new_file.is_some() && g == last);
            for start in (0..slots).step_by(cols) {
                if range.start + start < entries.len() {
                    rows.push((range.start + start, 0));
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for i in start..(start + cols).min(slots) {
                        match entries.get(range.start + i).filter(|_| i < range.len()) {
                            Some(entry) => self.file_card(ui, entry, card_w, act),
                            None => {
                                if self.new_file_card(ui, card_w, new_file.unwrap_or_default())
                                    && !self.dash.menu_was_up
                                {
                                    *act = Some(Act::NewFile);
                                }
                            }
                        }
                    }
                });
                ui.add_space(gap);
            }
        }
        self.dash.grid_rows = rows;
    }

    /// The list on screen cut into its day headings' groups, in order: one group
    /// with no heading unless the sort in force is by a date ([`Sort::by_day`]).
    /// `entries` is sorted by that date, so a bucket is one run and an empty one
    /// is never drawn; reversed, the buckets come oldest first.
    pub(super) fn day_groups(
        &self,
        entries: &[Entry],
    ) -> Vec<(Option<clock::DayBucket>, std::ops::Range<usize>)> {
        let by = self.sort_by();
        if !self.sort_applies() || !by.field.by_day() || entries.is_empty() {
            return vec![(None, 0..entries.len())];
        }
        let today = clock::local_day(clock::now());
        let mut out: Vec<(Option<clock::DayBucket>, std::ops::Range<usize>)> = Vec::new();
        for (i, e) in entries.iter().enumerate() {
            let date = match by.field {
                Sort::Created => e.meta.created,
                Sort::Opened => self.library.local.opened_at(e.meta.id.as_deref()),
                _ => Some(e.modified),
            };
            let bucket = Some(clock::DayBucket::of(date, today));
            match out.last_mut() {
                Some((b, range)) if *b == bucket => range.end = i + 1,
                _ => out.push((bucket, i..i + 1)),
            }
        }
        out
    }

    /// The dashed *New file in {project}* card at the end of a project's grid
    /// — the sidebar button's [`Act::NewFile`] offered where the eye is, only where
    /// the nav names a project to land in.
    ///
    /// The arrows cannot reach it, deliberately: a selection on a verb would make
    /// `Delete` and `Enter` ambiguous; the keyboard's route is `Ctrl+N`. Returns
    /// whether it was clicked.
    fn new_file_card(&self, ui: &mut egui::Ui, w: f32, into: &str) -> bool {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(w, CARD_THUMB_H + CARD_CAPTION_H),
            egui::Sense::click(),
        );
        let lit = resp.hovered();
        let ink = if lit {
            color::accent_200()
        } else {
            theme::text::faint()
        };
        let p = ui.painter();
        // A shade under [`color::card()`] (`text 12%` against `15%`): reads as an empty slot.
        p.rect_filled(
            rect,
            egui::CornerRadius::same(GHOST_R as u8),
            theme::color::text_a(8),
        );
        // `rect_stroke` has no dash pattern, so the dashes follow a polyline of the
        // fill's corners; `rounded_rect_path` repeats the first point to close the last edge.
        let closed = rounded_rect_path(rect.shrink(0.5), GHOST_R, 6);
        let stroke = egui::Stroke::new(
            1.0,
            if lit {
                color::accent_700()
            } else {
                color::card_border()
            },
        );
        for shape in egui::Shape::dashed_line(&closed, stroke, 5.0, 4.0) {
            p.add(shape);
        }
        p.text(
            rect.center() - egui::vec2(0.0, 13.0),
            egui::Align2::CENTER_CENTER,
            icon::PLUS,
            theme::icon_font(18.0),
            ink,
        );
        p.text(
            rect.center() + egui::vec2(0.0, 12.0),
            egui::Align2::CENTER_CENTER,
            elide(ui, &format!("New file in {into}"), ui::SMALL_PT, w - 20.0),
            egui::FontId::proportional(ui::SMALL_PT),
            ink,
        );
        resp.clicked()
    }

    /// The one chip a card or a row wears, or none, most severe first.
    ///
    /// `Unreadable` has two sources: `Entry::unread`, the scan's cheap answer for a
    /// file whose first 4 KB will not parse, and `Covers::unreadable`, the loader's
    /// verdict on the whole file, which alone catches a document from a newer build.
    pub(super) fn mark_of(&self, entry: &Entry) -> Option<Mark> {
        if entry.unread || self.covers.unreadable(entry) {
            return Some(Mark::Unreadable);
        }
        self.library
            .conflict(entry)
            .is_some()
            .then_some(Mark::Conflict)
    }

    pub(super) fn file_card(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        w: f32,
        act: &mut Option<Act>,
    ) {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(w, CARD_THUMB_H + CARD_CAPTION_H),
            egui::Sense::click(),
        );
        let opacity = ui.opacity();
        ui.multiply_opacity(self.opening_alpha(entry));
        // Lit anywhere over the card, its ⋮ included (`resp.hovered()` is not,
        // the ⋮ being a widget of its own), and while its menu is up.
        let menu_up = self.dash.menu_for.as_deref() == Some(entry.path.as_path());
        let lit = ui.rect_contains_pointer(rect) || menu_up;
        let picked = self.dash.selected.as_deref() == Some(entry.path.as_path());
        self.follow_selection(ui, picked, rect);
        let dot = self
            .library
            .project_of(entry)
            .map(|p| swatch(&p.color))
            .unwrap_or(theme::text::faint());
        let thumb = egui::Rect::from_min_size(rect.min, egui::vec2(w, CARD_THUMB_H));
        let p = ui.painter();
        card_ground(p, rect, picked, lit);
        // The plate the cover sits on, also shown for a document with no cover yet
        // (`library::cover::Covers::get` does not distinguish the cases).
        let plate_radius = egui::CornerRadius {
            nw: 8,
            ne: 8,
            sw: 0,
            se: 0,
        };
        p.rect_filled(thumb.shrink(1.0), plate_radius, dot.gamma_multiply(0.14));
        // Only while the plate is on screen: the grid is not virtualised, so an
        // unconditional `get` would render the whole library on the first frame. So
        // `Covers::unreadable` is known only for documents the grid has shown.
        // Under the pointer, a document of several pages steps through them: the
        // cover is cut into one strip per page, drafts left out, and the pointer's
        // strip picks the page. The first strip is the rest cover. Only the cover
        // steps: over the caption or with the menu up, the page holds. Read only
        // for the card that can step, as the grid draws every card every frame.
        let stepped = self
            .dash
            .card_step
            .as_ref()
            .is_some_and(|(p, _)| *p == entry.path);
        let pages = match lit || stepped {
            true => self.hover_pages(entry),
            false => Vec::new(),
        };
        let held = |s: &Option<(PathBuf, usize)>| {
            s.as_ref()
                .filter(|(p, i)| *p == entry.path && *i < pages.len())
                .map(|(_, i)| *i)
        };
        let step = match lit && pages.len() > 1 {
            true => match ui
                .ctx()
                .pointer_hover_pos()
                .filter(|_| ui.rect_contains_pointer(thumb))
            {
                Some(at) => {
                    let t = ((at.x - thumb.left()) / thumb.width()).clamp(0.0, 0.999);
                    let i = (t * pages.len() as f32) as usize;
                    self.dash.card_step = Some((entry.path.clone(), i));
                    Some(i)
                }
                None => held(&self.dash.card_step),
            },
            false => {
                if held(&self.dash.card_step).is_some() {
                    self.dash.card_step = None;
                }
                None
            }
        };
        let shot = match step {
            Some(i) if i > 0 => cover::Shot::Page(pages[i].id.clone()),
            _ => cover::Shot::Rest,
        };
        let cover = if ui.is_rect_visible(thumb) {
            self.covers.get_shot(ui.ctx(), entry, &shot).cloned()
        } else {
            None
        };
        match cover {
            Some(texture) => fit_cover(ui.painter(), &texture, thumb, 10.0),
            // A page whose cover is still being drawn turns the small spinner; an
            // empty page answers with no picture and shows the bare plate.
            None if shot != cover::Shot::Rest && !self.covers.pending(entry, &shot) => {}
            None if shot != cover::Shot::Rest => {
                let now = ui.input(|i| i.time);
                ui::paint_spinner(
                    ui.painter(),
                    thumb.center(),
                    16.0,
                    theme::text::faint(),
                    now,
                );
                ui.ctx().request_repaint();
            }
            None => {
                ui.painter().text(
                    thumb.center(),
                    egui::Align2::CENTER_CENTER,
                    icon::FILES,
                    theme::icon_font(22.0),
                    theme::color::text_a(40), // text-ink: a placeholder mark on the cover plate
                );
            }
        }
        // While stepping, the bar says how many pages and which is up, and the
        // page's name takes the top-left; the chips step aside until the pointer
        // leaves.
        if let Some(i) = step {
            page_bar(ui.painter(), thumb, pages.len(), i);
            ui::canvas_pill(
                ui.painter(),
                thumb.left_top() + egui::vec2(7.0, 7.0),
                egui::Align2::LEFT_TOP,
                &crate::private::page_named(&pages[i].name, i),
                color::accent(),
            );
            self.file_card_tail(ui, entry, rect, thumb, &resp, act);
            ui.set_opacity(opacity);
            return;
        }
        let mut corner = egui::pos2(thumb.left() + 8.0, thumb.bottom() - 8.0);
        if let Some(mark) = self.mark_of(entry) {
            let took = mark_chip(ui, corner, egui::Align2::LEFT_BOTTOM, mark);
            corner.x = took.right() + 5.0;
        }
        // The *Kit* chip shares the corner (§5.3e), after a mark when there is one.
        if marks_kit(entry) {
            kit_chip(ui, corner);
        }
        if let Some(chip) = self.state_chip(entry) {
            open_chip(
                ui,
                chip,
                thumb.left_top() + egui::vec2(7.0, 7.0),
                egui::Align2::LEFT_TOP,
            );
        }
        // The star sits on the cover's top-right corner so a grid can be scanned for
        // it. Filled and gold, `star_shape`, since the star is the state.
        if self.is_starred(entry) {
            let at = egui::pos2(thumb.right() - 14.0, thumb.top() + 14.0);
            let p = ui.painter();
            // A drop shadow, as a second pass one point down.
            p.add(star_shape(
                at + egui::vec2(0.0, 1.0),
                STAR_R,
                egui::Color32::from_black_alpha(110),
            ));
            p.add(star_shape(at, STAR_R, theme::color::star()));
        }
        self.file_card_tail(ui, entry, rect, thumb, &resp, act);
        ui.set_opacity(opacity);
    }

    /// A card's caption and its doors, under the cover: the name (or the rename
    /// field over it), the second line, the click and the ⋮.
    fn file_card_tail(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        rect: egui::Rect,
        thumb: egui::Rect,
        resp: &egui::Response,
        act: &mut Option<Act>,
    ) {
        let w = rect.width();
        // The field's text lands on the painted name: the inset to its left, and the
        // box centred on the name's line.
        let name_box = egui::Rect::from_min_size(
            egui::pos2(
                rect.left() + 12.0 - ui::INLINE_EDIT_PAD_X,
                thumb.bottom() + 5.0,
            ),
            egui::vec2(w - 42.0, 20.0),
        );
        if !self.rename_field(ui, entry, name_box, act) {
            ui.painter().text(
                egui::pos2(rect.left() + 12.0, thumb.bottom() + 15.0),
                egui::Align2::LEFT_CENTER,
                elide(
                    ui,
                    &self.library.shown_entry(entry),
                    ui::CONTROL_PT,
                    w - 46.0,
                ),
                egui::FontId::proportional(ui::CONTROL_PT),
                theme::text::strong(),
            );
        }
        let p = ui.painter();
        let line_at = egui::pos2(rect.left() + 12.0, thumb.bottom() + 31.0);
        // On the results page a content match says why where the age would be.
        match self.page_reason(entry) {
            Some(reason) => {
                let g = p.layout_job(reason_job(
                    &reason,
                    egui::FontId::proportional(ui::SMALL_PT),
                    w - 46.0,
                ));
                p.galley(
                    line_at - egui::vec2(0.0, g.size().y / 2.0),
                    g,
                    theme::text::faint(),
                );
            }
            None => {
                p.text(
                    line_at,
                    egui::Align2::LEFT_CENTER,
                    elide(ui, &self.card_line(entry), ui::SMALL_PT, w - 46.0),
                    egui::FontId::proportional(ui::SMALL_PT),
                    theme::text::faint(),
                );
            }
        }

        self.pick_or_open(resp, entry, act);
        self.file_menu_button(
            ui,
            entry,
            egui::pos2(rect.right() - 20.0, thumb.bottom() + 22.0),
            act,
        );
    }

    /// The pages a card steps through under the pointer: the first
    /// [`HOVER_PAGES_MAX`] of its pages that are not drafts, once the index has
    /// read it; fewer than two and nothing steps.
    pub(super) fn hover_pages(&self, entry: &Entry) -> Vec<index::PageFact> {
        self.index
            .get(entry)
            .map(|f| {
                f.pages
                    .iter()
                    .filter(|p| !p.draft)
                    .take(HOVER_PAGES_MAX)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// How opaque `entry`'s card or row draws: the open pulse's value while
    /// [`MastikApp::begin_open`] is reading it, and whole otherwise.
    pub(super) fn opening_alpha(&self, entry: &Entry) -> f32 {
        self.opening
            .as_ref()
            .filter(|o| o.path == entry.path)
            .map_or(1.0, |o| {
                crate::ui::pulse_alpha(o.at.elapsed().as_secs_f32())
            })
    }

    /// What a click on a card or a row means: it opens the document, and a
    /// right-click opens the ⋮ menu at the press. A click does not select and no
    /// card reads a double-click. The keyboard's cursor is separate: arrows move it,
    /// `Enter` opens it, `Delete` asks, `Escape` clears it.
    pub(super) fn pick_or_open(
        &mut self,
        resp: &egui::Response,
        entry: &Entry,
        act: &mut Option<Act>,
    ) {
        // Above the gate: a second right-click replaces the menu (§0 R4).
        if resp.secondary_clicked() {
            self.dash.menu_for = Some(entry.path.clone());
            self.dash.menu_at = resp.interact_pointer_pos();
            self.dash.menu_keys = MenuKeys::default();
            self.dash.moving = None;
            self.dash.filter_open = false;
            self.dash.sort_open = false;
            self.tabs.menu = None;
            return;
        }
        // A click that dismisses a menu is spent doing so (`context-menus.md` §0 R4), as
        // in `canvas_ui`. Reads the latched `menu_was_up`: `library_menu_open()` is
        // already false for cards drawn after the anchor's.
        if self.dash.menu_was_up {
            return;
        }
        if resp.clicked() && self.can_open() {
            *act = Some(Act::Open(entry.path.clone()));
        }
    }
}
