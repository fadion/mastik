//! The library's search: the field in the top bar, its dropdown, and the matches
//! and kit counts memoised across frames. The ranking itself is `library::search`.

use super::*;

/// One document a search found: by its name (`hit` lights it) or, with a
/// `reason`, by what it holds.
#[derive(Clone)]
pub(crate) struct SearchMatch {
    pub(crate) entry: Entry,
    pub(crate) hit: search::Hit,
    pub(crate) reason: Option<index::Reason>,
}

/// A search dropdown row by what it offers rather than where it sits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SearchRowKey {
    Recent(String),
    /// By id.
    Project(String),
    File(PathBuf),
    ShowAll,
    /// *Search the whole library*.
    Widen,
}

/// One query's matches in order, and where each document sits among them, so a
/// card on the results page finds its reason without ranking again.
pub(crate) struct Matches {
    list: Vec<SearchMatch>,
    at: std::collections::HashMap<PathBuf, usize>,
}

impl Matches {
    fn new(list: Vec<SearchMatch>) -> Self {
        let at = list
            .iter()
            .enumerate()
            .map(|(i, m)| (m.entry.path.clone(), i))
            .collect();
        Self { list, at }
    }

    /// `path`'s match, if it is one.
    pub(super) fn of(&self, path: &Path) -> Option<&SearchMatch> {
        self.at.get(path).map(|&i| &self.list[i])
    }
}

impl std::ops::Deref for Matches {
    type Target = [SearchMatch];
    fn deref(&self) -> &[SearchMatch] {
        &self.list
    }
}

/// What the search and the *Kits* cards derive from the whole library, kept
/// across frames: the per-frame cost is one comparison of the list, however
/// many cards ask, and the work is redone only when the list, the content index
/// or the query changes.
#[derive(Default)]
pub(crate) struct LibraryMemo {
    /// The library's list and the index's generation the rest was derived from.
    entries: Vec<Entry>,
    index: u64,
    /// The pass the list was last compared in; later asks in that pass compare
    /// only its length, since every card on the page asks.
    checked: Option<u64>,
    /// The two queries asked most recently and what they matched, the newest
    /// last: the `Ctrl+K` dropdown over the results page asks for two every
    /// frame.
    search: Vec<(Vec<String>, std::sync::Arc<Matches>)>,
    /// How many documents use each kit; the inner `None` until the index has
    /// read them all, the outer until it is asked.
    kit_counts: Option<Option<std::collections::HashMap<String, usize>>>,
}

#[cfg(test)]
thread_local! {
    /// How many times this thread's `LibraryMemo` compared the whole list.
    pub(super) static LIST_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// What a search row says in its meta slot at the right edge.
#[derive(Clone, Copy)]
enum Meta<'a> {
    /// A kind, faint: *Project*, *File*.
    Plain(&'a str),
    /// Why a document matched by what it holds: the kind dim, the matched words
    /// in full ink.
    Reason(&'a index::Reason),
}

/// The most of a search row its reason may take, so the name keeps the rest.
const REASON_SHARE: f32 = 0.55;

/// A content match's reason as one line, `page: Checkout`: the kind and the text
/// dim, the matched words in full ink, cut with an ellipsis at `max_w`.
pub(super) fn reason_job(
    reason: &index::Reason,
    font: egui::FontId,
    max_w: f32,
) -> egui::text::LayoutJob {
    let dim = egui::TextFormat::simple(font.clone(), theme::text::dim());
    let mut job = egui::text::LayoutJob::default();
    job.append(&format!("{}: ", reason.kind.word()), 0.0, dim);
    let words = crate::ui::card_row::lit_label(
        &reason.text,
        &reason.hit.lit,
        font,
        theme::text::dim(),
        theme::text::strong(),
    );
    job.sections.extend(words.sections.into_iter().map(|mut s| {
        s.byte_range = s.byte_range.start + job.text.len()..s.byte_range.end + job.text.len();
        s
    }));
    job.text.push_str(&words.text);
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    job
}

/// A search row's texts: the label from the glyph column on, its matched letters
/// lit as the palette lights them, and the `meta` at the right edge. A reason
/// takes up to [`REASON_SHARE`] of the row, elided, never a second line; the
/// label is cut to leave the meta its room.
fn search_row_texts(
    p: &egui::Painter,
    row: egui::Rect,
    label: &str,
    lit: &[std::ops::Range<usize>],
    meta: Meta<'_>,
) {
    let meta_font = egui::FontId::proportional(ui::CAPTION_PT);
    let mut right = row.right() - ui::MENU_ROW_INSET;
    let g = match meta {
        Meta::Plain("") => None,
        Meta::Plain(word) => {
            Some(p.layout_no_wrap(word.to_owned(), meta_font, theme::text::faint()))
        }
        Meta::Reason(r) => Some(p.layout_job(reason_job(r, meta_font, row.width() * REASON_SHARE))),
    };
    if let Some(g) = g {
        right -= g.size().x;
        p.galley(
            egui::pos2(right, row.center().y - g.size().y / 2.0),
            g,
            theme::text::faint(),
        );
        right -= 12.0;
    }
    let left = row.left() + ui::MENU_LABEL_X;
    let mut job = crate::ui::card_row::lit_label(
        label,
        lit,
        egui::FontId::proportional(ui::CONTROL_PT),
        theme::text::strong(),
        color::accent_300(),
    );
    job.wrap.max_width = (right - left).max(0.0);
    let g = p.layout_job(job);
    p.galley(
        egui::pos2(left, row.center().y - g.size().y / 2.0),
        g,
        theme::text::strong(),
    );
}

impl MastikApp {
    /// The search box, and the results under it while it is open.
    pub(super) fn search_field(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        act: &mut Option<Act>,
    ) {
        let ctx = ui.ctx().clone();
        // `Ctrl+K`/`Ctrl+P` are read here, not through `input::resolve`. Ctrl without
        // Alt or Shift, so `Ctrl+Shift+K` (*Place image* in the editor) opens nothing.
        // Not under a library menu, which reads the same `Enter` for its own row.
        let chord = self.library_keys_are_free()
            && !self.library_menu_open()
            && ctx.input(|i| {
                let cmd_only = i.modifiers.command && !i.modifiers.alt && !i.modifiers.shift;
                cmd_only && (i.key_pressed(egui::Key::K) || i.key_pressed(egui::Key::P))
            });
        if chord && self.dash.search.is_none() {
            self.dash.search = Some(String::new());
            self.dash.search_row = None;
            // Inside a project the chord searches it, with a chip to widen.
            self.dash.search_scope = match (&self.dash.nav, &self.dash.search_page) {
                (Nav::Project(id), None) => Some(id.clone()),
                _ => None,
            };
        }

        let id = egui::Id::unique("library-search-edit");
        // The project the open search is narrowed to, as its chip names it.
        let scope = self
            .dash
            .search_scope
            .as_ref()
            .filter(|_| self.dash.search.is_some())
            .and_then(|s| self.library.projects.get(s))
            .map(|p| self.library.shown_project(p));
        let hint = match scope {
            Some(_) => "Search this project",
            None => "Search files and projects",
        };
        // One field in every state, so the placeholder cannot move when it opens.
        let field = |ui: &mut egui::Ui, text: &mut String| {
            ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
                ui::search_box_scoped(
                    ui,
                    rect.size(),
                    text,
                    hint,
                    id,
                    scope
                        .as_deref()
                        .map(|name| (icon::FOLDER_SIMPLE, name, "Search the whole library")),
                )
            })
            .inner
        };

        // On the results page the field holds its query and edits it in place: typing
        // narrows the page live, and `Escape` or clearing it leaves.
        if self.dash.search.is_none()
            && let Some(mut query) = self.dash.search_page.clone()
        {
            let focused = ctx.memory(|m| m.has_focus(id));
            if focused && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
            {
                self.dash.leave_results();
                ctx.memory_mut(|m| m.surrender_focus(id));
                return;
            }
            let (edit, _) = field(ui, &mut query);
            if std::mem::take(&mut self.dash.page_focus) {
                edit.request_focus();
            }
            if edit.changed() {
                self.dash.selected = None;
                match query.trim().is_empty() {
                    true => self.dash.leave_results(),
                    false => self.dash.search_page = Some(query),
                }
            }
            return;
        }
        if self.dash.search.is_none() {
            let mut idle = String::new();
            let (edit, _) = field(ui, &mut idle);
            // The chord as the dropdown under the field shows its keys: a keycap.
            let right = rect.right() - ui::FIELD_PAD_X;
            ui::chord_caps(ui.painter(), right, rect.center().y, "Ctrl+K", true);
            // A click or a Tab into the field opens the overlay; focus left over from
            // a close, or taken while a menu was up, is handed back.
            if (edit.gained_focus() || edit.clicked()) && !self.dash.menu_was_up {
                self.dash.search = Some(idle);
                self.dash.search_row = None;
                self.dash.search_scope = None;
            } else if edit.has_focus() {
                ctx.memory_mut(|m| m.surrender_focus(id));
            }
            return;
        }

        // Escape is consumed, not read: this branch shuts the overlay before the body, so
        // `dashboard_keys` would otherwise clear `dash.selected` with the same press.
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) {
            self.dash.search = None;
            return;
        }
        // Arrows are consumed before the `TextEdit` is added, or it would also move its caret.
        let step = ctx.input_mut(|i| {
            i32::from(i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown))
                - i32::from(i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp))
        });
        // Backspace on the empty query widens a project's search to the library;
        // read before the field, which would see nothing to delete.
        let widen_key = self.dash.search_scope.is_some()
            && self.dash.search.as_deref() == Some("")
            && ctx.input(|i| i.key_pressed(egui::Key::Backspace));
        let Some(query) = self.dash.search.as_mut() else {
            return;
        };
        let (edit, widened) = field(ui, query);
        // Requested every frame, for `rename_field`'s reason; the dismissal below makes that safe.
        if !edit.has_focus() {
            edit.request_focus();
        }
        if edit.changed() {
            self.dash.search_row = None;
        }
        if widened || widen_key {
            self.dash.search_scope = None;
            self.dash.search_row = None;
        }
        let panel = self.search_results(ui, rect, step, act);
        // Read as a press so it lands before whatever is underneath acts on the release.
        let outside = ui.ctx().input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && !panel.is_some_and(|r| r.contains(p)))
        });
        if outside {
            self.dash.search = None;
        }
    }

    /// The dropdown under the search field: matching projects, then documents, both
    /// capped; a project match is the likelier intent.
    fn search_results(
        &mut self,
        ui: &mut egui::Ui,
        anchor: egui::Rect,
        step: i32,
        act: &mut Option<Act>,
    ) -> Option<egui::Rect> {
        // A search over names finds nothing while they are masked, and the
        // searches remembered from before may name what is hidden.
        let private = crate::private::on();
        let query = match private {
            true => String::new(),
            false => self.dash.search.clone().unwrap_or_default(),
        };
        let typed = self
            .dash
            .search
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        let words = search::words(&query);
        let needle = words.join(" ");
        let recents: Vec<String> = if private {
            Vec::new()
        } else if needle.is_empty() {
            self.library.local.recent_searches.clone()
        } else {
            Vec::new()
        };
        let mut projects = self.ranked_projects(&words);
        // A project's own search lists its files and, last, the way out to the library.
        let scope = self
            .dash
            .search_scope
            .clone()
            .filter(|s| self.library.projects.get(s).is_some());
        if scope.is_some() {
            projects.clear();
        }
        let matches = self.search_matches(&words);
        let in_scope = |m: &&SearchMatch| {
            scope
                .as_deref()
                .is_none_or(|s| m.entry.meta.project.as_deref() == Some(s))
        };
        let matched = matches.iter().filter(in_scope).count();
        let files: Vec<SearchMatch> = matches
            .iter()
            .filter(in_scope)
            .take(SEARCH_MAX)
            .cloned()
            .collect();
        // Past the cap, a row opens every matching file on the results page.
        // Projects past it are not counted: the page lists files, and offers
        // only the best project, so more typing is what finds the rest.
        let show_all = (matched > SEARCH_MAX).then_some(matched);
        projects.truncate(SEARCH_MAX);
        // Names lead; a rule parts them from content matches when both are there.
        let by_name = files.iter().filter(|m| m.reason.is_none()).count();
        let rule = by_name > 0 && by_name < files.len();
        // While the index fills, the foot says so and unread documents are found
        // by name alone.
        let (read, total) = self.index.progress(&self.library.entries);
        let reading = !needle.is_empty() && read < total;
        let rows = recents.len()
            + projects.len()
            + files.len()
            + usize::from(show_all.is_some())
            + usize::from(scope.is_some());
        if rows == 0 && (!needle.is_empty() || (private && typed)) {
            return Some(Self::search_panel(ui, anchor, 36.0, |ui, rect| {
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    if private {
                        crate::private::DECLINE_SEARCH
                    } else {
                        "No files or projects match"
                    },
                    egui::FontId::proportional(ui::SMALL_PT),
                    theme::text::dim(),
                );
            }));
        }
        if rows == 0 {
            return None;
        }

        // `Enter` takes the highlighted row, whatever its kind. Unsteered, it sits on
        // *Show all* when there is one, else the first document match, recomputed
        // as the groups above change length.
        let default = if show_all.is_some() {
            rows - 1 - usize::from(scope.is_some())
        } else if files.is_empty() {
            0
        } else {
            recents.len() + projects.len()
        };
        // Steered, it follows the row it was steered onto: a document the index
        // reads meanwhile can sort in above it.
        let keys: Vec<SearchRowKey> = recents
            .iter()
            .map(|q| SearchRowKey::Recent(q.clone()))
            .chain(
                projects
                    .iter()
                    .map(|(p, _)| SearchRowKey::Project(p.id.clone())),
            )
            .chain(
                files
                    .iter()
                    .map(|m| SearchRowKey::File(m.entry.path.clone())),
            )
            .chain(show_all.map(|_| SearchRowKey::ShowAll))
            .chain(scope.as_ref().map(|_| SearchRowKey::Widen))
            .collect();
        // A row whose document has left the capped list is no longer steered:
        // its old number now names another document.
        let steered = self
            .dash
            .search_row
            .and_then(|row| match &self.dash.search_steered {
                Some(k) => keys.iter().position(|x| x == k),
                None => Some(row),
            });
        if steered.is_none() {
            self.dash.search_row = None;
            self.dash.search_steered = None;
        }
        let mut sel = steered.unwrap_or(default).min(rows - 1);
        if step != 0 {
            // Clamped rather than wrapping, as `arrow_target` does for the grid.
            sel = (sel as i32 + step).clamp(0, rows as i32 - 1) as usize;
        }
        if step != 0 || steered.is_some() {
            self.dash.search_row = Some(sel);
            self.dash.search_steered = keys.get(sel).cloned();
        }
        let enter = ui.ctx().input(|i| i.key_pressed(egui::Key::Enter));
        let mut chosen: Option<Act> = None;
        let mut nav_to: Option<Nav> = None;
        let mut refill: Option<String> = None;
        let mut open_page = false;
        let mut widen = false;
        let h = rows as f32 * ui::MENU_ROW_H
            + if rule { ui::MENU_SEP_H } else { 0.0 }
            + if reading { ui::MENU_ROW_H } else { 0.0 };
        let panel = Self::search_panel(ui, anchor, h, |ui, rect| {
            let mut y = rect.top();
            // Answers whether the row was taken, and its centre line.
            let mut row = |ui: &mut egui::Ui,
                           i: usize,
                           glyph: &str,
                           ink: egui::Color32,
                           label: &str,
                           lit: &[std::ops::Range<usize>],
                           meta: Meta<'_>,
                           rule_above: bool|
             -> (bool, f32) {
                if rule_above {
                    let band = egui::Rect::from_x_y_ranges(rect.x_range(), y..=y + ui::MENU_SEP_H);
                    ui::paint_menu_sep(ui.painter(), band, ui.ctx().pixels_per_point());
                    y += ui::MENU_SEP_H;
                }
                let r = egui::Rect::from_min_size(
                    egui::pos2(rect.left(), y),
                    egui::vec2(rect.width(), ui::MENU_ROW_H),
                );
                y += ui::MENU_ROW_H;
                let resp = ui.interact(
                    r,
                    ui.scope_id().with(("search-row", i)),
                    egui::Sense::click(),
                );
                // Pointer and keyboard can be on different rows; the `Enter` row is lit.
                let p = ui.painter();
                ui::list_row_ground(p, r, i == sel, resp.hovered());
                // No glyph is a project, which wears its colour dot as the sidebar does.
                if glyph.is_empty() {
                    // Centred in the glyph column.
                    let x = r.left() + ui::MENU_ROW_INSET + ui::CONTROL_GLYPH_PT / 2.0;
                    project_dot(p, egui::pos2(x, r.center().y), ink);
                } else {
                    p.text(
                        egui::pos2(r.left() + ui::MENU_ROW_INSET, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        glyph,
                        theme::icon_font(ui::CONTROL_GLYPH_PT),
                        ink,
                    );
                }
                search_row_texts(p, r, label, lit, meta);
                (resp.clicked() || (enter && i == sel), r.center().y)
            };
            let mut i = 0;
            for q in &recents {
                let icon = icon::CLOCK_COUNTER_CLOCKWISE;
                let none = Meta::Plain("");
                if row(ui, i, icon, theme::text::faint(), q, &[], none, false).0 {
                    refill = Some(q.clone());
                }
                i += 1;
            }
            for (p, hit) in &projects {
                let name = self.library.shown_project(p);
                let meta = Meta::Plain("Project");
                if row(ui, i, "", swatch(&p.color), &name, &hit.lit, meta, false).0 {
                    nav_to = Some(Nav::Project(p.id.clone()));
                }
                i += 1;
            }
            for (n, m) in files.iter().enumerate() {
                let meta = match &m.reason {
                    Some(r) => Meta::Reason(r),
                    None => Meta::Plain("File"),
                };
                let name = self.library.shown_entry(&m.entry);
                let ink = theme::text::dim();
                let above = rule && n == by_name;
                if row(ui, i, icon::DOCUMENT, ink, &name, &m.hit.lit, meta, above).0 {
                    chosen = Some(Act::Open(m.entry.path.clone()));
                }
                i += 1;
            }
            if let Some(n) = show_all {
                let label = format!("Show all {}", ui::count(n, "result"));
                let ink = theme::text::faint();
                let none = Meta::Plain("");
                let (hit, cy) = row(ui, i, icon::MAGNIFYING_GLASS, ink, &label, &[], none, false);
                open_page = hit;
                ui::chord_caps(ui.painter(), rect.right() - 8.0, cy, "Enter", true);
                i += 1;
            }
            if scope.is_some() {
                let label = "Search the whole library";
                let ink = theme::text::faint();
                let none = Meta::Plain("");
                let (hit, cy) = row(ui, i, icon::FILES, ink, label, &[], none, false);
                widen = hit;
                ui::chord_caps(ui.painter(), rect.right() - 8.0, cy, "Backspace", true);
            }
            if reading {
                let cy = rect.bottom() - ui::MENU_ROW_H / 2.0;
                let p = ui.painter();
                let at = egui::pos2(rect.left() + 10.0 + 6.5, cy);
                ui::paint_spinner(p, at, 13.0, theme::text::faint(), ui.input(|i| i.time));
                ui.ctx().request_repaint();
                p.text(
                    egui::pos2(rect.left() + 30.0, cy),
                    egui::Align2::LEFT_CENTER,
                    format!("Reading {read} of {}", ui::count(total, "document")),
                    egui::FontId::proportional(ui::CAPTION_PT),
                    theme::text::faint(),
                );
            }
        });

        if widen {
            self.dash.search_scope = None;
            self.dash.search_row = None;
            return Some(panel);
        }
        if open_page {
            self.open_results(&query);
            return Some(panel);
        }
        if let Some(q) = refill {
            self.dash.search = Some(q);
            self.dash.search_row = None;
            return Some(panel);
        }
        if let Some(nav) = nav_to {
            self.remember_search(&query);
            self.dash.go_to(nav);
            return Some(panel);
        }
        if let Some(a) = chosen {
            self.remember_search(&query);
            self.dash.search = None;
            *act = Some(a);
        }
        Some(panel)
    }

    /// The [`ui::menu_frame`] card the results are drawn into, the field's width and
    /// a dropdown's gap under it; `body` gets the `height`-tall content rect. Returns
    /// the card's rect, so the field can tell a press on a result row from one that
    /// means *shut this*.
    fn search_panel(
        ui: &mut egui::Ui,
        anchor: egui::Rect,
        height: f32,
        body: impl FnOnce(&mut egui::Ui, egui::Rect),
    ) -> egui::Rect {
        egui::Area::new(egui::Id::unique("library-search-results"))
            .order(egui::Order::Foreground)
            .fixed_pos(egui::pos2(
                anchor.left(),
                anchor.bottom() + ui::DROPDOWN_GAP,
            ))
            .show(ui.ctx(), |ui| {
                ui::menu_frame(ui::MENU_PAD)
                    .show(ui, |ui| {
                        let (rect, _) = ui.allocate_exact_size(
                            egui::vec2(ui::menu_inner_w(anchor.width(), ui::MENU_PAD), height),
                            egui::Sense::empty(),
                        );
                        body(ui, rect);
                    })
                    .response
                    .rect
            })
            .inner
    }

    /// Make the results page for `query` the body, over the page the search
    /// started on, in *Best match* order.
    pub(super) fn open_results(&mut self, query: &str) {
        self.remember_search(query);
        // A project's own search opens filtered to it; an unscoped one over a
        // scoped page takes that page's filter back first.
        match self.dash.search_scope.take() {
            Some(scope) => {
                self.dash.filter = Some(scope.clone());
                self.dash.scope_filter = Some(scope);
            }
            None => self.dash.leave_results(),
        }
        self.dash.search_page = Some(query.trim().to_string());
        self.dash.page_sort = None;
        self.dash.page_focus = true;
        self.dash.search = None;
        self.dash.selected = None;
    }

    /// Push a query onto the per-machine recent-search list, only when it led
    /// somewhere, or every prefix of a typed word would fill the list.
    pub(super) fn remember_search(&mut self, query: &str) {
        let q = query.trim();
        if q.is_empty() {
            return;
        }
        let recents = &mut self.library.local.recent_searches;
        recents.retain(|r| r != q);
        recents.insert(0, q.to_string());
        recents.truncate(SEARCH_RECENTS);
        self.library.local.save();
    }

    /// The projects whose names answer `words` ([`search::rank`]), best first and
    /// then most recently touched. Archived ones are included, unlike
    /// `Projects::active`: the name is typed already.
    pub(crate) fn ranked_projects(&self, words: &[String]) -> Vec<(project::Project, search::Hit)> {
        let mut out: Vec<(project::Project, search::Hit, Option<u64>)> = self
            .library
            .projects
            .projects
            .iter()
            .filter_map(|p| {
                let hit = search::rank(&p.name, words)?;
                Some((p.clone(), hit, self.library.project_touched(&p.id)))
            })
            .collect();
        out.sort_by(|a, b| {
            (a.1.tier, std::cmp::Reverse(a.2), a.0.name.to_lowercase()).cmp(&(
                b.1.tier,
                std::cmp::Reverse(b.2),
                b.0.name.to_lowercase(),
            ))
        });
        out.into_iter().map(|(p, h, _)| (p, h)).collect()
    }

    /// Every document answering `words`, for the dropdown and the results page:
    /// those whose names match first ([`Self::ranked_files`]), then those that
    /// match only by what they hold, each with its reason, by tier and then most
    /// recently edited. A name always outranks content, whatever the tiers.
    /// Memoised: ranked again only when the query, the list or the index moves.
    pub(crate) fn search_matches(&self, words: &[String]) -> std::sync::Arc<Matches> {
        let mut memo = self.memo();
        if let Some(at) = memo
            .search
            .iter()
            .position(|(asked, _)| asked.as_slice() == words)
        {
            let hit = memo.search.remove(at);
            let found = std::sync::Arc::clone(&hit.1);
            memo.search.push(hit);
            return found;
        }
        let found = std::sync::Arc::new(Matches::new(self.rank_documents(words)));
        if memo.search.len() == 2 {
            memo.search.remove(0);
        }
        memo.search
            .push((words.to_vec(), std::sync::Arc::clone(&found)));
        found
    }

    /// The derived state [`LibraryMemo`] keeps, emptied first when the library's
    /// list or the content index has moved since it was filled. The list is
    /// compared in full once a pass; a list that moves later in the same pass
    /// is caught only by its length.
    fn memo(&self) -> std::cell::RefMut<'_, LibraryMemo> {
        let pass = self.egui_ctx.cumulative_pass_nr();
        let mut memo = self.dash.memo.borrow_mut();
        let generation = self.index.generation();
        let moved = memo.entries.len() != self.library.entries.len()
            || (memo.checked != Some(pass) && {
                #[cfg(test)]
                LIST_CHECKS.with(|n| n.set(n.get() + 1));
                memo.entries != self.library.entries
            });
        if memo.index != generation || moved {
            *memo = LibraryMemo {
                entries: self.library.entries.clone(),
                index: generation,
                ..LibraryMemo::default()
            };
        }
        memo.checked = Some(pass);
        memo
    }

    /// How many documents use the kit `kit` (its `meta.id`); `None` until the
    /// index has read every document, so a count is never a part-count.
    pub(super) fn kit_user_count(&self, kit: &str) -> Option<usize> {
        let mut memo = self.memo();
        let counts = memo
            .kit_counts
            .get_or_insert_with(|| self.index.kit_counts(&self.library.entries));
        counts.as_ref().map(|c| c.get(kit).copied().unwrap_or(0))
    }

    /// [`Self::search_matches`]'s work, done when the memo is stale.
    fn rank_documents(&self, words: &[String]) -> Vec<SearchMatch> {
        let mut out: Vec<SearchMatch> = self
            .ranked_files(words)
            .into_iter()
            .map(|(entry, hit)| SearchMatch {
                entry,
                hit,
                reason: None,
            })
            .collect();
        let named: std::collections::HashSet<&Path> =
            out.iter().map(|m| m.entry.path.as_path()).collect();
        let mut by_content: Vec<SearchMatch> = self
            .library
            .entries
            .iter()
            .filter(|e| !named.contains(e.path.as_path()))
            .filter_map(|e| {
                let reason = self.index.reason(e, words)?;
                Some(SearchMatch {
                    entry: e.clone(),
                    hit: search::Hit {
                        tier: reason.hit.tier,
                        lit: Vec::new(),
                    },
                    reason: Some(reason),
                })
            })
            .collect();
        by_content.sort_by(|a, b| {
            a.hit
                .tier
                .cmp(&b.hit.tier)
                .then_with(|| b.entry.modified.cmp(&a.entry.modified))
                .then_with(|| a.entry.stem.cmp(&b.entry.stem))
        });
        out.extend(by_content);
        out
    }

    /// The documents whose names answer `words`, best first and then most
    /// recently edited, ties by name: `Library::entries` is in directory order,
    /// which differs by platform.
    pub(crate) fn ranked_files(&self, words: &[String]) -> Vec<(Entry, search::Hit)> {
        let mut out: Vec<(Entry, search::Hit)> = self
            .library
            .entries
            .iter()
            .filter_map(|e| Some((e.clone(), search::rank(&e.display_name(), words)?)))
            .collect();
        out.sort_by(|a, b| {
            a.1.tier
                .cmp(&b.1.tier)
                .then_with(|| b.0.modified.cmp(&a.0.modified))
                .then_with(|| {
                    a.0.display_name()
                        .to_lowercase()
                        .cmp(&b.0.display_name().to_lowercase())
                })
                .then_with(|| a.0.stem.cmp(&b.0.stem))
        });
        out
    }
}
