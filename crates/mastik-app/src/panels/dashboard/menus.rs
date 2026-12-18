//! The library's floating menus: the shared anchored shell and its keyboard half,
//! the sort and project-filter dropdowns, and a document's ⋮ menu.

use super::*;

/// A library menu's keyboard state: the highlighted row and the key read with the
/// frame's keys (`MastikApp::dashboard_keys`), for [`anchored_menu`] to act on.
#[derive(Default)]
pub(crate) struct MenuKeys {
    pub(crate) highlight: Option<usize>,
    pub(crate) nav: Option<MenuNav>,
    /// How many rows the menu had last frame. The highlight is a row's place, so
    /// rows arriving under it (a kit's *Used in*) drop it rather than move it
    /// onto another row.
    rows: usize,
}

/// How many of a kit's users its ⋮ menu lists before *and N more*.
const KIT_USERS_SHOWN: usize = 4;

/// One row of a document's ⋮ menu.
pub(super) enum FileRow {
    Verb(&'static str, Act),
    /// An inert eyebrow over a group: *Used in*.
    Head(&'static str),
    /// A document using this kit: its name, the version it took, and where it is.
    User(String, u32, PathBuf),
    /// *and N more*, dim and inert.
    More(usize),
    /// A verb that does not apply to this document, faint and inert, with the
    /// reason at the row's end.
    Off(&'static str, &'static str),
}

/// An [`anchored_menu`]'s rows: how many, which a rule goes before, which are
/// inert, and which hold the value in force (lit on the selection ground, as a
/// dropdown's chosen row is, never ticked).
#[derive(Clone, Copy, Default)]
pub(super) struct MenuShape<'a> {
    rows: usize,
    seps: &'a [usize],
    inert: &'a [usize],
    chosen: &'a [usize],
}

impl MenuShape<'_> {
    /// `rows` plain rows, no rule and nothing inert.
    pub(super) fn plain(rows: usize) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }
}

/// What one frame of an [`anchored_menu`] came to.
pub(super) struct MenuOutcome {
    /// The row chosen, by a click or `Enter`, if one was.
    pub(super) chosen: Option<usize>,
    /// Whether a click landed outside both the menu and the control it hangs
    /// from — i.e. whether the caller should close it.
    dismissed: bool,
}

/// A floating menu hung under `anchor` (above it short of room), right edges together, or opened at it
/// when `anchor` is a point (a right-click's press, flipped off the screen's
/// edges): a [`ui::menu_frame`] card of [`ui::MENU_ROW_H`] rows, their hover ground
/// (a menu row's) and the click-away test. `paint` draws a row's contents into the
/// rect it is given, told whether the row is lit. Escape is handled in
/// `dashboard_keys` behind `library_menu_open()`, since a keyboard rule in a
/// drawing helper only runs on frames the menu is drawn.
///
/// `keys` is the menu's keyboard half (`context-menus.md` §8): the key read with
/// the frame's keys moves the highlight or runs it, and a pointer move hands the
/// highlight back to the pointer. `shape` holds the row count, the rows a
/// [`ui::menu_sep`] is drawn before, and the inert rows (a heading, a count),
/// which take no hover, no click and no keyboard stop.
pub(super) fn anchored_menu(
    ui: &mut egui::Ui,
    id: egui::Id,
    anchor: egui::Rect,
    w: f32,
    shape: MenuShape<'_>,
    keys: &mut MenuKeys,
    paint: impl Fn(&egui::Painter, usize, egui::Rect, bool),
) -> MenuOutcome {
    let MenuShape {
        rows,
        seps,
        inert,
        chosen: in_force,
    } = shape;
    if keys.rows != rows {
        keys.rows = rows;
        keys.highlight = None;
    }
    let mut chosen = None;
    match keys.nav.take() {
        Some(MenuNav::Move(step)) => {
            let mut at = keys.highlight.filter(|i| *i < rows);
            // Past the inert rows, bounded so a menu of nothing but them ends.
            for _ in 0..=rows {
                at = navigate_index(rows, at, step);
                if at.is_none_or(|i| !inert.contains(&i)) {
                    break;
                }
            }
            keys.highlight = at;
        }
        Some(MenuNav::Activate) => {
            chosen = keys.highlight.filter(|i| *i < rows && !inert.contains(i));
        }
        // No submenus here.
        Some(MenuNav::Open | MenuNav::Back) => {}
        None if pointer_moved(ui.ctx()) => keys.highlight = None,
        None => {}
    }
    let highlight = keys.highlight;
    let h = rows as f32 * ui::MENU_ROW_H
        + seps.len() as f32 * ui::MENU_SEP_H
        + 2.0 * ui::MENU_PAD
        + 2.0 * ui::MENU_BORDER;
    let pos = if anchor.size() == egui::Vec2::ZERO {
        ui::menu_place(ui.ctx(), anchor.min, egui::vec2(w, h))
    } else {
        // Right edges together, above the anchor when below has no room.
        let span =
            egui::Rect::from_x_y_ranges(anchor.right() - w..=anchor.right(), anchor.y_range());
        ui::dropdown_place(ui.ctx(), span, egui::vec2(w, h), ui::PopupGap::Menu)
    };
    let area = egui::Area::new(id)
        .order(egui::Order::Foreground)
        .fixed_pos(pos);
    let inner = area.show(ui.ctx(), |ui| {
        let card = ui::menu_frame(ui::MENU_PAD).show(ui, |ui| {
            // Held to the card's width: a rule takes the width it is offered, and
            // an `Area` offers the screen's.
            ui.set_width(ui::menu_inner_w(w, ui::MENU_PAD));
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut clicked = None;
            for i in 0..rows {
                if seps.contains(&i) {
                    ui::menu_sep(ui);
                }
                let (row, _) = ui.allocate_exact_size(
                    egui::vec2(ui::menu_inner_w(w, ui::MENU_PAD), ui::MENU_ROW_H),
                    egui::Sense::hover(),
                );
                let live = !inert.contains(&i);
                let sense = match live {
                    true => egui::Sense::click(),
                    false => egui::Sense::hover(),
                };
                let r = ui.interact(row, ui.scope_id().with(i), sense);
                // One ground: the keyboard's while it holds a highlight, else the hover.
                let lit = live
                    && match highlight {
                        Some(hl) => hl == i,
                        None => r.hovered(),
                    };
                match in_force.contains(&i) {
                    true => ui::menu_selected_ground(ui, ui.painter(), row),
                    false => ui::list_row_ground(ui.painter(), row, false, lit),
                }
                paint(ui.painter(), i, row, lit);
                if r.clicked() {
                    clicked = Some(i);
                }
            }
            clicked
        });
        (card.response.rect, card.inner)
    });
    let (rect, clicked) = inner.inner;
    let chosen = chosen.or(clicked);
    let at = |r: egui::Rect| ui.ctx().pointer_interact_pos().unwrap_or(r.center());
    MenuOutcome {
        chosen,
        // Anchor as well as menu: a click on the opener is its own toggle, and
        // dismissing on it would close and reopen in one frame.
        dismissed: chosen.is_none()
            && ui.ctx().input(|i| i.pointer.any_click())
            && !rect.contains(at(rect))
            && !anchor.contains(at(anchor)),
    }
}

impl MastikApp {
    /// The sort menu: the page's fields, a rule, then the two directions worded for
    /// the field in force, each list lighting its choice. A field picked starts in
    /// its natural direction. [`Sort::Best`] has no direction rows.
    pub(super) fn sort_menu(&mut self, ui: &mut egui::Ui, anchor: egui::Rect, fields: &[Sort]) {
        let by = self.sort_by();
        let directions = by.field.directions();
        let rows = fields.len() + directions.map_or(0, |d| d.len());
        let seps = [fields.len()];
        let mut in_force: Vec<usize> = fields
            .iter()
            .position(|f| *f == by.field)
            .into_iter()
            .collect();
        if directions.is_some() {
            in_force.push(fields.len() + usize::from(by.reversed));
        }
        let chosen_ink = ui::menu_selected_ink(ui);
        let out = anchored_menu(
            ui,
            egui::Id::unique("library-sort-menu"),
            anchor,
            SORT_MENU_W,
            MenuShape {
                rows,
                seps: if directions.is_some() { &seps } else { &[] },
                inert: &[],
                chosen: &in_force,
            },
            &mut self.dash.menu_keys,
            |p, i, row, lit| {
                let label = match fields.get(i) {
                    Some(f) => f.label(),
                    None => {
                        let words = directions.expect("a direction row has directions");
                        words[i - fields.len()]
                    }
                };
                p.text(
                    egui::pos2(row.left() + ui::MENU_ROW_INSET, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    label,
                    egui::FontId::proportional(ui::CONTROL_PT),
                    match () {
                        _ if in_force.contains(&i) => chosen_ink,
                        _ if lit => color::text(),
                        _ => theme::text::muted(),
                    },
                );
            },
        );
        if let Some(i) = out.chosen {
            let next = match fields.get(i) {
                Some(f) if *f == by.field => by,
                Some(f) => SortBy::natural(*f),
                None => SortBy {
                    field: by.field,
                    reversed: i - fields.len() == 1,
                },
            };
            self.set_sort(ui.ctx(), next);
            self.dash.sort_open = false;
        } else if out.dismissed {
            self.dash.sort_open = false;
        }
    }

    /// The filter's dropdown: *All projects* and then every project, each with its
    /// swatch, the one in force lit.
    pub(super) fn project_filter_menu(&mut self, ui: &mut egui::Ui, anchor: egui::Rect) {
        let mut rows: Vec<(Option<String>, String, egui::Color32)> =
            vec![(None, ALL_PROJECTS.to_owned(), theme::text::dim())];
        rows.extend(self.library.projects.active().map(|p| {
            let name = self.library.shown_project(p);
            (Some(p.id.clone()), name, swatch(&p.color))
        }));

        let w = FILTER_MENU_W;
        let current = self.dash.filter.clone();
        let in_force: Vec<usize> = rows
            .iter()
            .position(|r| r.0 == current)
            .into_iter()
            .collect();
        let chosen_ink = ui::menu_selected_ink(ui);
        let out = anchored_menu(
            ui,
            egui::Id::unique("library-filter-menu"),
            anchor,
            w,
            MenuShape {
                chosen: &in_force,
                ..MenuShape::plain(rows.len())
            },
            &mut self.dash.menu_keys,
            |p, i, row, lit| {
                let (_, name, dot) = &rows[i];
                // The dot in a menu row's glyph column, the name at its label's x.
                let x = row.left() + ui::MENU_ROW_INSET + ui::CONTROL_GLYPH_PT / 2.0;
                project_dot(p, egui::pos2(x, row.center().y), *dot);
                cut_text(
                    p,
                    egui::pos2(row.left() + ui::MENU_LABEL_X, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    name,
                    ui::CONTROL_PT,
                    match () {
                        _ if in_force.contains(&i) => chosen_ink,
                        _ if lit => color::text(),
                        _ => theme::text::muted(),
                    },
                    row.width() - ui::MENU_LABEL_X - ui::MENU_ROW_INSET,
                );
            },
        );

        if let Some(i) = out.chosen {
            self.dash.filter = rows.into_iter().nth(i).expect("index from the list").0;
            self.dash.filter_open = false;
        } else if out.dismissed {
            self.dash.filter_open = false;
        }
    }

    /// The ⋮ and the menu behind it — the one place every per-document action lives.
    pub(super) fn file_menu_button(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        centre: egui::Pos2,
        act: &mut Option<Act>,
    ) {
        let hit = egui::Rect::from_center_size(centre, egui::vec2(22.0, 22.0));
        let resp = ui
            .interact(
                hit,
                egui::Id::unique(("file-menu", &entry.path)),
                egui::Sense::click(),
            )
            .on_hover_text("More");
        let open = self.dash.menu_for.as_ref() == Some(&entry.path);
        ui.painter().text(
            centre,
            egui::Align2::CENTER_CENTER,
            icon::DOTS_THREE_VERTICAL,
            theme::icon_font(ui::CONTROL_GLYPH_PT),
            if open || resp.hovered() {
                color::text()
            } else {
                theme::text::dim()
            },
        );
        if resp.clicked() {
            // Open from a right-click, the dots move the menu under them.
            let shut = open && self.dash.menu_at.is_none();
            self.dash.menu_for = (!shut).then(|| entry.path.clone());
            self.dash.menu_at = None;
            self.dash.menu_keys = MenuKeys::default();
            self.dash.moving = None;
        }
        if self.dash.menu_for.as_ref() == Some(&entry.path) {
            let anchor = match self.dash.menu_at {
                Some(at) => egui::Rect::from_min_size(at, egui::Vec2::ZERO),
                None => hit,
            };
            self.file_menu_popup(ui, entry, anchor, act);
        }
    }

    /// The file menu's kit rows: *Make a kit*, or on a kit *Show in Icons tab*
    /// / *Hide from Icons tab* and *Stop sharing as kit*, the document menu's
    /// toggles worded as this menu's *Star* / *Unstar* are. None on a conflict
    /// copy, which carries the original's id; one left as its kit's only file is
    /// the kit and gets the rows.
    pub(super) fn kit_rows(&self, entry: &Entry) -> Vec<(&'static str, Act)> {
        if !stands_for_its_kit(&self.library, entry) {
            return Vec::new();
        }
        let path = || entry.path.clone();
        if !is_kit(&self.library, entry) {
            return vec![("Make a kit", Act::SetKit(path(), true))];
        }
        let icons = entry.meta.kit.as_ref().is_some_and(|k| k.icons);
        vec![
            match icons {
                true => ("Hide from Icons tab", Act::SetIconPack(path(), false)),
                false => ("Show in Icons tab", Act::SetIconPack(path(), true)),
            },
            ("Stop sharing as kit", Act::SetKit(path(), false)),
        ]
    }

    /// A kit's *Used in* rows for its ⋮ menu: the documents using it, most
    /// recently edited first, each with the version it took, four of them and
    /// then *and N more*, so the menu's size is bounded. Empty for a document
    /// that is not a kit, one nobody uses, and until the index has read them all.
    pub(super) fn kit_users_rows(&self, entry: &Entry) -> Vec<FileRow> {
        let Some(id) = entry
            .meta
            .id
            .as_deref()
            .filter(|_| is_kit(&self.library, entry))
        else {
            return Vec::new();
        };
        let Some(mut users) = self.index.kit_users(id, &self.library.entries) else {
            return Vec::new();
        };
        users.sort_by_key(|(e, _)| std::cmp::Reverse(e.modified));
        let more = users.len().saturating_sub(KIT_USERS_SHOWN);
        let mut out: Vec<FileRow> = users
            .into_iter()
            .take(KIT_USERS_SHOWN)
            .map(|(e, v)| FileRow::User(self.library.shown_entry(e), v, e.path.clone()))
            .collect();
        if more > 0 {
            out.push(FileRow::More(more));
        }
        out
    }

    /// The ⋮ menu's rows for `entry`, the rows a hairline goes before, and the
    /// inert rows: the document's verbs, then a kit's *Used in* block and its own
    /// verbs, spliced before *Delete*.
    pub(super) fn file_menu_rows(&self, entry: &Entry) -> (Vec<FileRow>, Vec<usize>, Vec<usize>) {
        let trashed = self.in_trash();
        let starred = self.is_starred(entry);
        let rows: Vec<(&str, Act)> = if trashed {
            // A trashed document gets two rows and neither is *Open* (`can_open`).
            vec![
                ("Restore", Act::Restore(entry.path.clone())),
                ("Delete permanently", Act::Trash(entry.path.clone())),
            ]
        } else {
            vec![
                ("Open", Act::Open(entry.path.clone())),
                (
                    "Rename",
                    Act::StartRename(entry.path.clone(), entry.display_name()),
                ),
                ("Duplicate", Act::Duplicate(entry.path.clone())),
                (
                    if starred { "Unstar" } else { "Star" },
                    Act::ToggleStar(entry.meta.id.clone().unwrap_or_default()),
                ),
                ("Move to project", Act::MoveTo(entry.path.clone(), None)),
                ("Delete", Act::Trash(entry.path.clone())),
            ]
        };
        let mut rows: Vec<FileRow> = rows
            .into_iter()
            .map(|(l, a)| match a {
                // A document from before the library has no id to star it by.
                Act::ToggleStar(id) if id.is_empty() => FileRow::Off(l, "Not in the library yet"),
                a => FileRow::Verb(l, a),
            })
            .collect();
        let mut seps = Vec::new();
        if !trashed {
            let at = rows.len() - 1;
            let kit = self.kit_rows(entry);
            // A kit's users, between the document's verbs and the kit's own, so a
            // row behind the kit's version shows who has not updated.
            let users = self.kit_users_rows(entry);
            let mut block: Vec<FileRow> = Vec::new();
            if !users.is_empty() {
                seps.push(at);
                block.push(FileRow::Head("Used in"));
                block.extend(users);
                seps.push(at + block.len());
            }
            block.extend(kit.into_iter().map(|(l, a)| FileRow::Verb(l, a)));
            rows.splice(at..at, block);
        }
        let inert: Vec<usize> = (0..rows.len())
            .filter(|i| {
                matches!(
                    rows[*i],
                    FileRow::Head(_) | FileRow::More(_) | FileRow::Off(..)
                )
            })
            .collect();
        (rows, seps, inert)
    }

    fn file_menu_popup(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        anchor: egui::Rect,
        act: &mut Option<Act>,
    ) {
        let trashed = self.in_trash();
        let (rows, seps, inert) = self.file_menu_rows(entry);
        let w = FILE_MENU_W;
        let out = anchored_menu(
            ui,
            egui::Id::unique(("file-menu-popup", &entry.path)),
            anchor,
            w,
            MenuShape {
                rows: rows.len(),
                seps: &seps,
                inert: &inert,
                chosen: &[],
            },
            &mut self.dash.menu_keys,
            |p, i, row, lit| {
                let font = egui::FontId::proportional(ui::CONTROL_PT);
                let at = egui::pos2(row.left() + ui::MENU_ROW_INSET, row.center().y);
                match &rows[i] {
                    FileRow::Verb(label, _) => {
                        // *Delete* alone is not the ordinary ink: it cannot be undone.
                        let danger = label.starts_with("Delete");
                        p.text(
                            at,
                            egui::Align2::LEFT_CENTER,
                            *label,
                            font,
                            match () {
                                _ if danger => theme::color::danger(),
                                _ if lit => color::text(),
                                _ => theme::text::muted(),
                            },
                        );
                    }
                    FileRow::Head(label) => {
                        ui::paint_eyebrow(p, at, egui::Align2::LEFT_CENTER, label);
                    }
                    FileRow::User(name, version, _) => {
                        let v = format!("v{version}");
                        let meta = egui::FontId::proportional(ui::SMALL_PT);
                        let vg = p.layout_no_wrap(v, meta, theme::text::faint());
                        let vw = vg.size().x;
                        let vx = row.right() - ui::MENU_ROW_INSET - vw;
                        p.galley(
                            egui::pos2(vx, row.center().y - vg.size().y / 2.0),
                            vg,
                            theme::text::faint(),
                        );
                        let room = vx - at.x - ui::MENU_ACCEL_GAP;
                        cut_text(
                            p,
                            at,
                            egui::Align2::LEFT_CENTER,
                            name,
                            ui::CONTROL_PT,
                            if lit {
                                color::text()
                            } else {
                                theme::text::muted()
                            },
                            room,
                        );
                    }
                    FileRow::More(n) => {
                        p.text(
                            at,
                            egui::Align2::LEFT_CENTER,
                            format!("and {n} more"),
                            font,
                            theme::text::faint(),
                        );
                    }
                    FileRow::Off(label, why) => {
                        p.text(
                            egui::pos2(row.right() - ui::MENU_ROW_INSET, row.center().y),
                            egui::Align2::RIGHT_CENTER,
                            *why,
                            egui::FontId::proportional(ui::SMALL_PT),
                            theme::text::faint(),
                        );
                        p.text(
                            at,
                            egui::Align2::LEFT_CENTER,
                            *label,
                            font,
                            theme::text::disabled(),
                        );
                    }
                }
            },
        );

        if let Some(i) = out.chosen {
            let action = match rows.into_iter().nth(i).expect("index from the same list") {
                FileRow::Verb(_, a) => a,
                FileRow::User(_, _, path) => Act::Open(path),
                FileRow::Head(_) | FileRow::More(_) | FileRow::Off(..) => return,
            };
            self.dash.menu_for = None;
            if let Some(a) = self.file_menu_chose(action, trashed) {
                *act = Some(a);
            }
        } else if out.dismissed {
            self.dash.menu_for = None;
        }
    }

    /// What a chosen ⋯ row does: a row that opens a card sets its state and
    /// answers `None`; any other becomes the frame's act.
    ///
    /// A row that opens a card gives up a file still loading too, as
    /// [`Self::dashboard_act`] does for the rest, or the load would land under the card.
    pub(super) fn file_menu_chose(&mut self, action: Act, trashed: bool) -> Option<Act> {
        if matches!(action, Act::MoveTo(_, None) | Act::SetKit(_, false))
            || matches!(action, Act::Trash(_) if !trashed)
        {
            self.opening = None;
        }
        match action {
            // These open a card, so they set state instead of becoming an act.
            Act::MoveTo(path, None) => self.dash.moving = Some(path),
            Act::Trash(path) if !trashed => self.dash.deleting = Some(path),
            Act::SetKit(path, false) => self.modals.unsharing_kit = Some(Some(path)),
            other => return Some(other),
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The keyboard steps over a menu's inert rows (a heading, a count), and
    /// `Enter` on one runs nothing.
    /// flip: `anchored_menu`'s step without its inert skip → fails at "lands on 3".
    #[test]
    fn a_menus_keys_step_over_its_inert_rows() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let anchor = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(20.0, 20.0));
        let inert = [2, 5];
        let run = |keys: &mut MenuKeys, nav: Option<MenuNav>| {
            keys.nav = nav;
            let mut chosen = None;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                let shape = MenuShape {
                    inert: &inert,
                    ..MenuShape::plain(8)
                };
                let id = egui::Id::unique("menu-inert");
                chosen = anchored_menu(ui, id, anchor, 170.0, shape, keys, |_, _, _, _| {}).chosen;
            });
            chosen
        };
        let mut keys = MenuKeys::default();
        run(&mut keys, None);
        keys.highlight = Some(1);
        run(&mut keys, Some(MenuNav::Move(crate::ui::Step::Next)));
        assert_eq!(keys.highlight, Some(3), "lands on 3");
        keys.highlight = Some(5);
        assert_eq!(
            run(&mut keys, Some(MenuNav::Activate)),
            None,
            "an inert row runs nothing"
        );
    }

    /// A click on an inert row chooses nothing; the same click on a live row
    /// chooses it.
    /// flip: `anchored_menu` sensing clicks on inert rows → fails at "an inert
    /// row ignores a click".
    #[test]
    fn a_click_on_an_inert_row_chooses_nothing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let anchor = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(20.0, 20.0));
        let inert = [2, 5];
        let mut keys = MenuKeys::default();
        let rects = std::cell::RefCell::new(vec![egui::Rect::NOTHING; 8]);
        // One frame of the menu under `events`: the row chosen, if any.
        let mut run = |events: Vec<egui::Event>| {
            let mut chosen = None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let shape = MenuShape {
                    inert: &inert,
                    ..MenuShape::plain(8)
                };
                let id = egui::Id::unique("menu-inert-click");
                let paint =
                    |_: &egui::Painter, i: usize, r: egui::Rect, _| rects.borrow_mut()[i] = r;
                chosen = anchored_menu(ui, id, anchor, 170.0, shape, &mut keys, paint).chosen;
            });
            chosen
        };
        for _ in 0..2 {
            run(Vec::new());
        }
        // Move onto the row, press, release: what the release chose.
        let mut click = |at: egui::Pos2| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            run(vec![egui::Event::PointerMoved(at)]);
            run(vec![button(true)]);
            run(vec![button(false)])
        };
        let row = |i: usize| rects.borrow()[i].center();
        let (head, live) = (row(2), row(3));
        assert!(
            head.y < live.y && head.x.is_finite(),
            "the fixture: both rows drawn"
        );
        assert_eq!(click(head), None, "an inert row ignores a click");
        assert_eq!(click(live), Some(3), "control: a live row takes it");
    }
}
