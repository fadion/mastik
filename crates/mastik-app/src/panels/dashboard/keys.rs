//! The library's keyboard: which keys are free, the keymap itself, the arrows'
//! targets in the grid and the list, and the scroll that follows the cursor.

use super::*;

impl MastikApp {
    /// Whether one of the library's floating menus is on screen: the ⋮ file menu,
    /// the *All projects ⌄* dropdown and the sort menu (the modals stop the pointer
    /// themselves). [`MastikApp::dashboard_keys`] asks it too, so the keymap and the
    /// pointer-side doors agree about what is on screen.
    ///
    /// # Where `menu_was_up` is read
    ///
    /// Every door a click can reach gates on it, so the click that dismisses a menu
    /// does nothing else: [`MastikApp::pick_or_open`] (file card and row), the dashed
    /// *New file* card and list row, the sidebar's hand-rolled *New file* button,
    /// [`Self::nav_row`], [`Self::project_row`] (both hits), `project_cards`' call of
    /// [`Self::project_card`], the continue card and its button, the list headers,
    /// the body header's controls, the results page's project link, and the top
    /// bar's search, settings, update chip, caption buttons and drag strip.
    ///
    /// Not gated: [`Self::file_menu_button`] (the ⋮ anchor the dismissals exempt),
    /// rows inside a menu, and `dashboard_act`, where gating would swallow the ⋮
    /// menu's own rows. The body background dismisses a menu on purpose.
    pub(crate) fn library_menu_open(&self) -> bool {
        self.dash.menu_for.is_some() || self.dash.filter_open || self.dash.sort_open
    }

    /// Whether a document in the list on screen may be opened: false in the trash,
    /// where opening would put the editor on a file the purge will delete. Read by
    /// the card click and by `Enter`.
    pub(super) fn can_open(&self) -> bool {
        !self.in_trash()
    }

    /// Whether the list on screen is the trash — the one fact behind
    /// [`MastikApp::can_open`], [`MastikApp::file_menu_popup`]'s two-row menu and the
    /// keymap's `F2` and `Ctrl+D`. A results page opened over the Trash lists
    /// live documents, so it is not the trash.
    pub(super) fn in_trash(&self) -> bool {
        self.dash.nav == Nav::Trash && self.dash.search_page.is_none()
    }

    /// Bring the card or row the keyboard just moved onto into view.
    ///
    /// Called by the card, not the keymap: the scroll needs a rect that exists only
    /// once the card is laid out, and clearing the flag here stops later frames
    /// fighting a scrollbar drag. No alignment and
    /// [`egui::style::ScrollAnimation::none`], so a held arrow does not chase an animation.
    pub(super) fn follow_selection(&mut self, ui: &egui::Ui, picked: bool, rect: egui::Rect) {
        if picked && self.dash.scroll_to_selected {
            ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
            self.dash.scroll_to_selected = false;
        }
    }

    /// Whether the library screen's own keys may be read this frame — nothing on
    /// screen owns the keyboard.
    ///
    /// One predicate for every library reader no modal can intercept: the keys
    /// [`MastikApp::dashboard_keys`] and [`MastikApp::search_field`] read off
    /// `egui::Context`, and in `dashboard_ui` the tab keys and file drops. A state
    /// added here blocks all four. `egui_wants_keyboard_input` is deliberately absent: it asks
    /// about a live text cursor, and `search_field` reads its chord before drawing
    /// its own `TextEdit`.
    pub(crate) fn library_keys_are_free(&self) -> bool {
        // The recovery, *Unsaved changes* and *Changed on disk* cards are drawn by
        // `MastikApp::ui` above the view branch, so this file lists them by name.
        self.recovery.pending.is_empty()
            && !self.modals.confirming_close
            && self.modals.closing_tabs.is_empty()
            && self.session.clash != crate::session::Clash::Ask
            && self.dash.moving.is_none()
            && self.dash.deleting.is_none()
            && self.dash.missing.is_none()
            && self.dash.deleting_project.is_none()
            && self.dash.new_project.is_none()
            && self.dash.edit_project.is_none()
            && self.dash.import.is_none()
            && self.library_settings.is_none()
            && self.rename_entry.is_none()
            && self.modals.unsharing_kit.is_none()
            && self.modals.cheatsheet.is_none()
            && self.tabs.menu.is_none()
    }

    /// The library's own keymap — arrows, `Enter`, `Delete`, `Escape`, `F2`,
    /// `Ctrl+R`, `Ctrl+N` and `Ctrl+D` (`shortcuts.md` §8a).
    ///
    /// Read straight off the context, as `input::resolve` does not run while the
    /// library is up. The guards are the things that own the keyboard: the floating
    /// menus ([`MastikApp::library_menu_open`], which also handle `Escape`), then
    /// [`MastikApp::library_keys_are_free`] and `egui_wants_keyboard_input`.
    /// `search.is_some()` is not redundant: on the frame the overlay closes, the
    /// field is never drawn and egui has already dropped focus. `modifiers.is_none()`
    /// is the last gate, so the modified chords are read above it.
    pub(super) fn dashboard_keys(
        &mut self,
        ctx: &egui::Context,
        entries: &[Entry],
        act: &mut Option<Act>,
    ) {
        // The ⋮ popup and the filter dropdown are `Area`s, not modals, so nothing else
        // gives them an `Escape`. Handled before the guard list.
        if self.library_menu_open() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.dash.menu_for = None;
                self.dash.filter_open = false;
                self.dash.sort_open = false;
            } else {
                // For the menu to act on as it draws, later this frame.
                self.dash.menu_keys.nav = crate::ui::read_nav(ctx);
            }
            return;
        }
        if self.dash.search.is_some()
            || !self.library_keys_are_free()
            || ctx.egui_wants_keyboard_input()
        {
            return;
        }
        // The editor's chord, read here because `input::resolve` is not.
        if crate::input::cheatsheet_chord(ctx) {
            self.open_cheatsheet(crate::cheatsheet::Opened::Library);
            return;
        }
        // Private mode, as in the editor: a shared screen often starts here.
        if ctx.input(|i| {
            i.modifiers.command
                && i.modifiers.shift
                && !i.modifiers.alt
                && i.key_pressed(egui::Key::N)
        }) {
            self.set_private(!self.prefs.private);
            return;
        }
        let (arrow, enter, delete, escape, rename, new_file, duplicate, rename_chord, plain, chord) =
            ctx.input(|i| {
                let arrow = [
                    egui::Key::ArrowLeft,
                    egui::Key::ArrowRight,
                    egui::Key::ArrowUp,
                    egui::Key::ArrowDown,
                ]
                .into_iter()
                .find(|k| i.key_pressed(*k));
                (
                    arrow,
                    i.key_pressed(egui::Key::Enter),
                    // Backspace as well as Delete, the key a Mac keyboard has.
                    i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace),
                    i.key_pressed(egui::Key::Escape),
                    i.key_pressed(egui::Key::F2),
                    i.key_pressed(egui::Key::N),
                    i.key_pressed(egui::Key::D),
                    // `Ctrl+R`, the editor's other rename; `F2` is read on the plain side.
                    i.key_pressed(egui::Key::R),
                    i.modifiers.is_none(),
                    // Spelled as `input::normal_mode` spells it, so `Ctrl+Alt+N` and
                    // `Ctrl+Shift+D` stay unbound here as there.
                    i.modifiers.command && !i.modifiers.alt && !i.modifiers.shift,
                )
            });
        // The chords come before `plain` closes the door on everything modified.
        if chord {
            if new_file {
                *act = Some(Act::NewFile);
            } else if rename_chord {
                self.start_rename(entries, act);
            } else if duplicate
                && !self.in_trash()
                && let Some(path) = self.dash.selected.clone()
            {
                *act = Some(Act::Duplicate(path));
            }
            return;
        }
        // A printable key opens search with that letter typed. Text events only,
        // never key events, so `Delete` and `Backspace` stay the delete card's and
        // `Space` and the arrows keep their jobs; Shift still types a capital.
        let typed = ctx.input(|i| {
            let free = !i.modifiers.command && !i.modifiers.ctrl && !i.modifiers.alt;
            i.events.iter().find_map(|e| match e {
                egui::Event::Text(t) if free && !t.trim().is_empty() => Some(t.clone()),
                _ => None,
            })
        });
        if let Some(text) = typed {
            self.dash.search = Some(text);
            self.dash.search_row = None;
            self.dash.search_scope = None;
            return;
        }
        if !plain {
            return;
        }
        if let Some(key) = arrow {
            // The index is found by path every frame: re-scans make a stored one stale.
            let at = self
                .dash
                .selected
                .as_ref()
                .and_then(|p| entries.iter().position(|e| &e.path == p));
            if let Some(to) = arrow_target(
                at,
                key,
                self.dash.list_view,
                self.dash.grid_cols,
                &self.dash.grid_rows,
                entries.len(),
            ) {
                self.dash.selected = Some(entries[to].path.clone());
                self.dash.scroll_to_selected = true;
            }
            return;
        }
        if escape {
            self.dash.selected = None;
            return;
        }
        let Some(path) = self.dash.selected.clone() else {
            return;
        };
        if enter && self.can_open() {
            *act = Some(Act::Open(path));
        } else if rename {
            self.start_rename(entries, act);
        } else if delete {
            // Through the confirmation: a key can be the tail of a mistyped chord.
            self.dash.deleting = Some(path);
        }
    }

    /// Open the rename field over the keyboard's selection (`F2`, `Ctrl+R`).
    ///
    /// The name comes from `entries` like the ⋮'s *Rename*: `Entry::display_name`
    /// drops the conflict suffix a sync client may have added. Nothing happens with
    /// no selection, in the trash ([`MastikApp::in_trash`]), or when the selected
    /// path is no longer in `entries`.
    fn start_rename(&self, entries: &[Entry], act: &mut Option<Act>) {
        if self.in_trash() {
            return;
        }
        let Some(path) = self.dash.selected.clone() else {
            return;
        };
        if let Some(entry) = entries.iter().find(|e| e.path == path) {
            *act = Some(Act::StartRename(path, entry.display_name()));
        }
    }
}

/// Where an arrow key moves the selection: the new index, or `None` for a key
/// this view does not move on.
///
/// Linear order: the grid wraps at the ends of its rows. `Up` and `Down` step by
/// the rows as laid, keeping the column on screen: `rows` holds each laid row's
/// first index and the column it starts in (as [`DashboardState::grid_rows`]);
/// empty is one flat run of `grid_cols`. A column past a short row's end lands
/// on its last card, as Explorer does, and one short of a row's start on its
/// first; `Down` on the last row and `Up` on the first clamp to the ends and
/// still return `Some`, which is why the caller sets rather than toggles.
/// `Left`/`Right` are dead in the list view. Always under `len`: `rows` is last
/// frame's layout, which a list that has since shrunk outruns.
pub(super) fn arrow_target(
    current: Option<usize>,
    key: egui::Key,
    list_view: bool,
    grid_cols: usize,
    rows: &[(usize, usize)],
    len: usize,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    let down = match key {
        egui::Key::ArrowLeft | egui::Key::ArrowRight if list_view => return None,
        egui::Key::ArrowLeft | egui::Key::ArrowUp => false,
        egui::Key::ArrowRight | egui::Key::ArrowDown => true,
        _ => return None,
    };
    let Some(at) = current else {
        // Nothing selected: a downward or rightward key takes the first item, an
        // upward or leftward one the last.
        return Some(if down { 0 } else { len - 1 });
    };
    if matches!(key, egui::Key::ArrowLeft | egui::Key::ArrowRight) {
        return Some(if down {
            (at + 1).min(len - 1)
        } else {
            at.saturating_sub(1)
        });
    }
    // The caller passes the grid's column count; `0` is one.
    let cols = if list_view { 1 } else { grid_cols.max(1) };
    // Rows starting past the list's end were laid for a longer one.
    let mut rows: Vec<(usize, usize)> = rows.iter().copied().filter(|r| r.0 < len).collect();
    if rows.is_empty() || list_view {
        rows = (0..len).step_by(cols).map(|s| (s, 0)).collect();
    }
    let r = rows.iter().rposition(|&(s, _)| s <= at).unwrap_or(0);
    let col = rows[r].1 + at.saturating_sub(rows[r].0);
    let to = match down {
        true if r + 1 >= rows.len() => return Some(len - 1),
        false if r == 0 => return Some(0),
        true => r + 1,
        false => r - 1,
    };
    let (start, lead) = rows[to];
    let end = rows.get(to + 1).map_or(len, |r| r.0);
    Some((start + col.saturating_sub(lead)).min(end - 1))
}
