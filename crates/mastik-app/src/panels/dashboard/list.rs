//! The library's list view: its columns and sortable headers, the rows and their
//! cells, a card's second line, and the inline rename field both views share.

use super::*;

/// Where a right-aligned list column (*Size*) ends: clear of the ⋮ at the row's end.
const LIST_RIGHT_PAD: f32 = 34.0;
/// Where a right-aligned column inside the row (*Pages*) ends.
const LIST_INNER_PAD: f32 = 18.0;
/// The narrowest the list's *Name* column is left before a column goes: first
/// *Created*, then *Opened*, rather than every column eliding.
pub(super) const LIST_NAME_MIN_W: f32 = 180.0;

/// A column of the list view, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum ListCol {
    Name,
    Project,
    Pages,
    Edited,
    Opened,
    Created,
    Size,
}

impl ListCol {
    /// The header's word.
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Name => "Name",
            Self::Project => "Project",
            Self::Pages => "Pages",
            Self::Edited => "Edited",
            Self::Opened => "Opened",
            Self::Created => "Created",
            Self::Size => "Size",
        }
    }

    /// The sort a click on its header asks for.
    pub(super) fn field(self) -> Sort {
        match self {
            Self::Name => Sort::Name,
            Self::Project => Sort::Project,
            Self::Pages => Sort::Pages,
            Self::Edited => Sort::Edited,
            Self::Opened => Sort::Opened,
            Self::Created => Sort::Created,
            Self::Size => Sort::Size,
        }
    }

    /// A number's column sits against its right edge, this far in; `None` for
    /// words, which start at its left.
    fn right_inset(self) -> Option<f32> {
        match self {
            Self::Pages => Some(LIST_INNER_PAD),
            Self::Size => Some(LIST_RIGHT_PAD),
            _ => None,
        }
    }

    /// Its fixed width; *Name* takes what the others leave.
    fn width(self) -> f32 {
        match self {
            Self::Name => 0.0,
            Self::Project => 150.0,
            Self::Pages => 64.0,
            Self::Edited | Self::Opened | Self::Created => 106.0,
            Self::Size => 90.0,
        }
    }
}

/// The list's columns and their widths in a list `full` wide: every column while
/// *Name* keeps [`LIST_NAME_MIN_W`], dropping *Created* and then *Opened* below.
pub(super) fn list_columns(full: f32) -> Vec<(ListCol, f32)> {
    use ListCol::*;
    let mut cols = vec![Name, Project, Pages, Edited, Opened, Created, Size];
    for drop in [Created, Opened] {
        let fixed: f32 = cols.iter().map(|c| c.width()).sum();
        if full - fixed >= LIST_NAME_MIN_W {
            break;
        }
        cols.retain(|c| *c != drop);
    }
    let fixed: f32 = cols.iter().map(|c| c.width()).sum();
    cols.into_iter()
        .map(|c| {
            (
                c,
                if c == Name {
                    (full - fixed).max(0.0)
                } else {
                    c.width()
                },
            )
        })
        .collect()
}
/// A list header's direction arrow.
const LIST_ARROW_PT: f32 = 10.0;

/// One list header in `cell`: its word, full ink when it is the sort in force and
/// faint otherwise, with the direction arrow after it (`Some((ascending, ink))`).
/// A numeric column (`right`, its right inset) sits against the column's right
/// edge, as its values do.
fn list_head(
    ui: &egui::Ui,
    cell: egui::Rect,
    label: &str,
    right: Option<f32>,
    on: bool,
    arrow: Option<(bool, egui::Color32)>,
) {
    let p = ui.painter();
    let ink = if on {
        theme::text::strong()
    } else {
        theme::text::faint()
    };
    let g = p.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(ui::SMALL_PT),
        ink,
    );
    let arrow_w = LIST_ARROW_PT + 3.0;
    let left = match right {
        Some(inset) => cell.right() - inset - g.size().x,
        None => cell.left() + 10.0,
    };
    let y = cell.center().y;
    let text_w = g.size().x;
    p.galley(egui::pos2(left, y - g.size().y / 2.0), g, ink);
    if let Some((up, ink)) = arrow {
        // Right of the word, or left of it in a right-aligned column, so the word
        // stays over its values.
        let x = match right {
            Some(_) => left - arrow_w,
            None => left + text_w + 3.0,
        };
        p.text(
            egui::pos2(x, y),
            egui::Align2::LEFT_CENTER,
            if up { icon::ARROW_UP } else { icon::ARROW_DOWN },
            theme::icon_font(LIST_ARROW_PT),
            ink,
        );
    }
}

impl MastikApp {
    pub(super) fn file_list(
        &mut self,
        ui: &mut egui::Ui,
        entries: &[Entry],
        new_file: Option<&str>,
        act: &mut Option<Act>,
    ) {
        let full = ui.available_width();
        let cols = list_columns(full);
        let offered = match self.sort_applies() {
            true => self.sort_fields(),
            false => Vec::new(),
        };
        let by = self.sort_by();
        let mut picked: Option<Sort> = None;
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(full, 26.0), egui::Sense::empty());
            let mut x = rect.left();
            for &(col, w) in &cols {
                let cell = egui::Rect::from_x_y_ranges(x..=x + w, rect.y_range());
                x += w;
                let field = col.field();
                let live = offered.contains(&field);
                let resp = ui.interact(
                    cell,
                    egui::Id::unique(("list-head", col.label())),
                    if live {
                        egui::Sense::click()
                    } else {
                        egui::Sense::hover()
                    },
                );
                let on = live && field == by.field;
                // The arrow says the direction in force, or on hover the one a
                // click would give.
                let arrow = match (on, live && resp.hovered()) {
                    (true, _) => Some((by.ascending(), color::accent())),
                    (false, true) => {
                        Some((SortBy::natural(field).ascending(), theme::text::faint()))
                    }
                    _ => None,
                };
                list_head(ui, cell, col.label(), col.right_inset(), on, arrow);
                if live && resp.clicked() && !self.dash.menu_was_up {
                    picked = Some(field);
                }
            }
            // The hairline that closes the header off from the rows, 2 under the
            // header's foot, in the air above the first row.
            let ppp = ui.ctx().pixels_per_point();
            let weight = (ppp.round().max(1.0)) / ppp;
            let y = ((rect.bottom() + 2.0) * ppp).round() / ppp;
            ui.painter().rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(rect.left(), y - weight),
                    egui::pos2(rect.right(), y),
                ),
                0,
                ui::sep_ink(),
            );
        });
        if let Some(field) = picked {
            self.set_sort(ui.ctx(), by.clicked(field));
        }
        for (bucket, range) in self.day_groups(entries) {
            if let Some(b) = bucket {
                ui.add_space(6.0);
                day_label(ui, b);
            }
            for entry in &entries[range] {
                self.file_row(ui, entry, &cols, act);
            }
        }
        // The row says only *New file*, where the card says *New file in X*.
        if new_file.is_some() && self.new_file_row(ui) && !self.dash.menu_was_up {
            *act = Some(Act::NewFile);
        }
    }

    /// The *New file* row at the end of a project's list. Returns whether it was
    /// clicked. See [`MastikApp::new_file_card`] for why it is gated on a project.
    fn new_file_row(&self, ui: &mut egui::Ui) -> bool {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ROW_H),
            egui::Sense::click(),
        );
        let lit = resp.hovered();
        let ink = if lit {
            color::accent_200()
        } else {
            theme::text::faint()
        };
        let p = ui.painter();
        if lit {
            p.rect_filled(
                rect,
                egui::CornerRadius::same(ui::LIST_ROW_RADIUS),
                color::hover(),
            );
        }
        // The 20pt plate under the glyph keeps the left edge in line with the names.
        let badge = egui::Rect::from_center_size(
            egui::pos2(rect.left() + 16.0, rect.center().y),
            egui::Vec2::splat(20.0),
        );
        p.rect_filled(badge, egui::CornerRadius::same(5), theme::color::text_a(7));
        p.text(
            badge.center(),
            egui::Align2::CENTER_CENTER,
            icon::PLUS,
            theme::icon_font(12.0),
            ink,
        );
        p.text(
            egui::pos2(badge.right() + 9.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            "New file",
            egui::FontId::proportional(ui::CONTROL_PT),
            ink,
        );
        resp.clicked()
    }

    fn file_row(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        cols: &[(ListCol, f32)],
        act: &mut Option<Act>,
    ) {
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(ui.available_width(), ROW_H),
            egui::Sense::click(),
        );
        let opacity = ui.opacity();
        ui.multiply_opacity(self.opening_alpha(entry));
        // As a card is lit: over its ⋮ too, and while its menu is up.
        let lit = ui.rect_contains_pointer(rect)
            || self.dash.menu_for.as_deref() == Some(entry.path.as_path());
        let picked = self.dash.selected.as_deref() == Some(entry.path.as_path());
        self.follow_selection(ui, picked, rect);
        // A wash rather than a border marks a row.
        if picked || lit {
            ui.painter().rect_filled(
                rect,
                egui::CornerRadius::same(ui::LIST_ROW_RADIUS),
                if picked {
                    color::accent_900()
                } else {
                    color::hover()
                },
            );
        }
        let cells: Vec<String> = cols
            .iter()
            .map(|(c, _)| self.list_cell(entry, *c))
            .collect();
        // The field's text lands where the painted name starts.
        let name_box = egui::Rect::from_min_size(
            egui::pos2(
                rect.left() + 10.0 - ui::INLINE_EDIT_PAD_X,
                rect.center().y - 11.0,
            ),
            egui::vec2(cols[0].1 - 20.0, 22.0),
        );
        let renaming = self.rename_field(ui, entry, name_box, act);
        // The chips take their width out of the *Name* column before the name is elided.
        let chip = self.mark_of(entry).filter(|_| !renaming);
        let open = self.state_chip(entry).filter(|_| !renaming);
        let chip_room = chip.map_or(0.0, |m| mark_chip_size(ui, m).x + 8.0)
            + open.map_or(0.0, |s| open_chip_size(ui, s).x + 8.0);
        let mut x = rect.left();
        for (i, (text, &(col, w))) in cells.iter().zip(cols).enumerate() {
            if i == 0 && renaming {
                x += w;
                continue;
            }
            let room = w - LIST_RIGHT_PAD - if i == 0 { chip_room } else { 0.0 };
            let shown = elide(ui, text, ui::CONTROL_PT, room);
            // A number sits against its column's right edge.
            let (at, align) = match col.right_inset() {
                Some(inset) => (x + w - inset, egui::Align2::RIGHT_CENTER),
                None => (x + 10.0, egui::Align2::LEFT_CENTER),
            };
            ui.painter().text(
                egui::pos2(at, rect.center().y),
                align,
                &shown,
                egui::FontId::proportional(ui::CONTROL_PT),
                if i == 0 {
                    theme::text::strong()
                } else {
                    theme::text::dim()
                },
            );
            if i == 0 && (chip.is_some() || open.is_some()) {
                let name_w = ui
                    .ctx()
                    .fonts_mut(|f| {
                        f.layout_no_wrap(
                            shown.clone(),
                            egui::FontId::proportional(ui::CONTROL_PT),
                            theme::text::strong(),
                        )
                    })
                    .size()
                    .x;
                let mut at = egui::pos2(x + 18.0 + name_w, rect.center().y);
                if let Some(mark) = chip {
                    at.x = mark_chip(ui, at, egui::Align2::LEFT_CENTER, mark).right() + 8.0;
                }
                if let Some(s) = open {
                    open_chip(ui, s, at, egui::Align2::LEFT_CENTER);
                }
            }
            x += w;
        }
        self.pick_or_open(&resp, entry, act);
        self.file_menu_button(
            ui,
            entry,
            egui::pos2(rect.right() - 16.0, rect.center().y),
            act,
        );
        ui.set_opacity(opacity);
    }

    /// What `entry`'s row says in `col`. *Pages* is a dash until the index has
    /// read the document, so nothing shows a wrong number; *Opened* is this
    /// machine's last open, *Never* for one not opened here.
    pub(super) fn list_cell(&self, entry: &Entry, col: ListCol) -> String {
        let dash = || "—".to_string();
        match col {
            ListCol::Name => self.library.shown_entry(entry),
            ListCol::Project => self
                .library
                .project_of(entry)
                .map(|p| self.library.shown_project(p))
                .unwrap_or_else(dash),
            ListCol::Pages => self
                .index
                .get(entry)
                .map(|f| f.pages.len().to_string())
                .unwrap_or_else(dash),
            ListCol::Edited => clock::relative_label(clock::since(entry.modified)),
            ListCol::Opened => self
                .library
                .local
                .opened_at(entry.meta.id.as_deref())
                .map(|t| clock::relative_label(clock::since(t)))
                .unwrap_or_else(|| "Never".into()),
            ListCol::Created => entry
                .meta
                .created
                .map(clock::date_label)
                .unwrap_or_else(dash),
            ListCol::Size => crate::settings::human_bytes(entry.size),
        }
    }

    /// A card's second line: a kit's published version, the page count once the
    /// index has read the document (drafts counted), then the age —
    /// *v3 · 2 pages · 6d ago*. Until it is read, the version and the age alone.
    /// On *Kits*, once every document is read, a kit's usage replaces the rest:
    /// *v3 · Used in 6 documents*, *Not used yet*.
    pub(super) fn card_line(&self, entry: &Entry) -> String {
        let mut parts = Vec::new();
        if is_kit(&self.library, entry)
            && let Some(v) = entry
                .meta
                .kit
                .as_ref()
                .map(|k| k.version)
                .filter(|v| *v > 0)
        {
            parts.push(format!("v{v}"));
        }
        // On *Kits* a kit's usage takes the page count's and the age's place.
        let usage = (self.dash.nav == Nav::Kits && self.dash.search_page.is_none())
            .then_some(entry.meta.id.as_deref())
            .flatten()
            .filter(|_| is_kit(&self.library, entry))
            .and_then(|id| self.kit_user_count(id));
        if let Some(users) = usage {
            parts.push(match users {
                0 => "Not used yet".to_string(),
                n => format!("Used in {}", ui::count(n, "document")),
            });
            return parts.join(" · ");
        }
        if let Some(facts) = self.index.get(entry) {
            parts.push(ui::count(facts.pages.len(), "page"));
        }
        parts.push(clock::relative_label(clock::since(entry.modified)));
        parts.join(" · ")
    }

    /// Draw the inline rename field, if this is the document being renamed.
    ///
    /// Returns whether it drew, so the caller knows to skip painting the name.
    ///
    /// Commits on `lost_focus`, not only Enter, so clicking elsewhere keeps the typed
    /// name; Escape clears the buffer before the focus loss can be read.
    pub(super) fn rename_field(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        rect: egui::Rect,
        act: &mut Option<Act>,
    ) -> bool {
        let Some((path, buffer, focused)) = self.rename_entry.as_mut() else {
            return false;
        };
        if path != &entry.path {
            return false;
        }
        if ui.ctx().input(|i| i.key_pressed(egui::Key::Escape)) {
            self.rename_entry = None;
            return false;
        }
        let id = egui::Id::unique(("rename", &entry.path));
        // In a child, since `inline_edit` places with `Ui::put`, which would advance this
        // `Ui`'s cursor to the rect's right edge and lay the next card on top of this one.
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .scope_id(id.with("ui"))
                .max_rect(rect),
        );
        let resp = ui::inline_edit(&mut child, rect, buffer, id);
        // Once, through the latch: requesting focus every pass re-takes the caret in the
        // frame that surrendered it, so `lost_focus()` would never be true.
        if !*focused {
            resp.request_focus();
            *focused = true;
        }
        if resp.lost_focus() {
            *act = Some(Act::CommitRename);
        }
        self.dash.rename_drawn = true;
        true
    }
}
