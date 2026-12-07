//! The library screen — what the app opens on (§9.5).
//!
//! A whole window, not a panel: `MastikApp::ui` returns after calling
//! [`MastikApp::dashboard_ui`], so there is no canvas, tool or document selection here.
//! The arrows, `Enter`, `Delete` and `Escape` act on a picked card through
//! [`MastikApp::dashboard_keys`], as `input::resolve` never runs here.
//!
//! Every action goes to disk at once and the library is re-scanned, so the screen
//! cannot disagree with a folder a sync client writes into. A refresh reads every
//! document's prefix (`library::state::Library::refresh`): never call it from inside
//! a layout loop.

use crate::app::MastikApp;
use crate::library::scan::Entry;
use crate::library::state::{Sort, SortBy};
use crate::library::{clock, cover, ids, index, naming, project, search, store};
use crate::menu::{Nav as MenuNav, navigate_index, pointer_moved};
use crate::settings;
use crate::theme;
use crate::theme::{color, icon};
use crate::ui::{self, FieldButton, icon_button};
use eframe::egui;
use std::path::{Path, PathBuf};

/// The sidebar's width.
const SIDEBAR_W: f32 = 266.0;
/// The top bar's height — the same as the editor's, so the two screens do not
/// shift their chrome when you move between them.
const TOP_H: f32 = 46.0;
/// A file row in the list view.
const ROW_H: f32 = 38.0;
/// A sidebar entry.
const NAV_H: f32 = 30.0;
/// Where the unarchive glyph's centre sits, in from a sidebar row's right edge: the
/// count's own margin plus half a glyph, so both trailing marks share a right edge.
const UNARCHIVE_X: f32 = 12.0 + 13.0 / 2.0;
/// A card in the grid view: the thumbnail's height, plus its caption.
const CARD_THUMB_H: f32 = 116.0;
/// The caption band under the thumbnail: name centred 15 below it, date 31, the
/// rest padding the date to match the name.
const CARD_CAPTION_H: f32 = 46.0;
/// A project card's mosaic: 118 tall, two rows, a 7pt gutter, and at most five of the
/// project's files in it.
const MOSAIC_H: f32 = 118.0;
const MOSAIC_GAP: f32 = 7.0;
/// The continue card's height: two grid cards and the gap between, so two rows
/// of cards stand beside it.
const CONTINUE_H: f32 = (CARD_THUMB_H + CARD_CAPTION_H) * 2.0 + GRID_GAP;
/// The widest the continue card stretches across the body; past it, it spans the
/// grid columns that keep it this wide or narrower and cards fill the rest.
const CONTINUE_MAX_W: f32 = 800.0;
/// How much of the continue card's width its cover takes.
const CONTINUE_COVER_SHARE: f32 = 0.55;
/// A project page header's mosaic: [`MOSAIC_H`] tall and as wide as a project
/// card's mosaic at the grid's widest card.
const PROJECT_HEADER_MOSAIC_W: f32 = CARD_MAX_W - PROJECT_PAD * 2.0;
/// Five: the largest the three-column rule in [`MastikApp::project_mosaic`] fills
/// without a column growing a third row.
const MOSAIC_MAX: usize = 5;
/// How many stranded filenames the Settings modal lists before "and N more": that
/// card has no scroll area, so an uncapped list would push *Save changes* off screen.
const STRANDED_ROWS: usize = 6;
/// What a project card keeps clear of its own edges.
const PROJECT_PAD: f32 = 10.0;
/// Between the mosaic, the name and the two facts under it.
const PROJECT_ROW_GAP: f32 = 9.0;
/// A project card on *Recent*: taller than a file card, carrying a picture of up to
/// five documents.
const PROJECT_CARD_H: f32 = PROJECT_PAD * 2.0 + MOSAIC_H + PROJECT_ROW_GAP * 2.0 + 16.0 + 13.0;
/// The most pages a card steps through under the pointer; the rest are left out,
/// or a long document's strips would be too thin to aim at.
const HOVER_PAGES_MAX: usize = 5;
/// The widest a card on the grid may be; a row holds as many cards as keep each
/// this wide or narrower.
const CARD_MAX_W: f32 = 300.0;
/// Between two cards on the grid, across and down.
const GRID_GAP: f32 = 14.0;

/// How many columns the grid lays in `width`: the fewest that keep every card at
/// [`CARD_MAX_W`] or narrower, never fewer than one. The cards fill the row exactly
/// ([`card_width`]), so a wider window adds a column rather than a gutter.
fn grid_cols(width: f32) -> usize {
    (((width + GRID_GAP) / (CARD_MAX_W + GRID_GAP)).ceil() as usize).max(1)
}

/// A card's width in a grid `width` wide, at [`grid_cols`] columns.
fn card_width(width: f32) -> f32 {
    let cols = grid_cols(width) as f32;
    ((width - GRID_GAP * (cols - 1.0)) / cols).max(1.0)
}

/// How many of the grid's columns the continue card spans in a body `width`
/// wide: every one up to [`CONTINUE_MAX_W`], then the most that keep it that
/// wide or narrower, never fewer than one, so the cards beside it keep the
/// grid's columns.
fn continue_span(width: f32) -> usize {
    let cols = grid_cols(width);
    if width <= CONTINUE_MAX_W {
        return cols;
    }
    let card = card_width(width);
    (((CONTINUE_MAX_W + GRID_GAP) / (card + GRID_GAP)).floor() as usize).clamp(1, cols)
}
/// The search field's width.
const SEARCH_W: f32 = 440.0;

/// The narrowest the search field is squeezed to before it is allowed to
/// overlap — wide enough for its glyph and a few letters of a query.
const SEARCH_MIN_W: f32 = 120.0;

/// The search field's rectangle in the top bar: [`SEARCH_W`] wide, centred on the
/// window's `centre_x`, clear of the brand (`left`) and the right cluster (`right`) —
/// slid off centre first, then narrowed to [`SEARCH_MIN_W`]. The centre is the
/// window's, not the bar's `max_rect`, which its margins narrow.
fn search_rect(centre_x: f32, centre_y: f32, left: f32, right: f32) -> egui::Rect {
    const GAP: f32 = 12.0;
    let (lo, hi) = (left + GAP, right - GAP);
    let w = SEARCH_W.min(hi - lo).max(SEARCH_MIN_W);
    // Centred if it fits there; else as near the centre as the room allows —
    // and on a window too narrow even for the minimum, against the brand.
    let x = centre_x.min(hi - w / 2.0).max(lo + w / 2.0);
    egui::Rect::from_center_size(egui::pos2(x, centre_y), egui::vec2(w, ui::CONTROL_H))
}
/// Where a right-aligned list column (*Size*) ends: clear of the ⋮ at the row's end.
const LIST_RIGHT_PAD: f32 = 34.0;
/// Where a right-aligned column inside the row (*Pages*) ends.
const LIST_INNER_PAD: f32 = 18.0;
/// The narrowest the list's *Name* column is left before a column goes: first
/// *Created*, then *Opened*, rather than every column eliding.
const LIST_NAME_MIN_W: f32 = 180.0;

/// A column of the list view, in its order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ListCol {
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
    fn label(self) -> &'static str {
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
    fn field(self) -> Sort {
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
fn list_columns(full: f32) -> Vec<(ListCol, f32)> {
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
    fn of(&self, path: &Path) -> Option<&SearchMatch> {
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
    static LIST_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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
fn reason_job(reason: &index::Reason, font: egui::FontId, max_w: f32) -> egui::text::LayoutJob {
    let dim = egui::TextFormat::simple(font.clone(), theme::text::dim());
    let mut job = egui::text::LayoutJob::default();
    job.append(&format!("{}: ", reason.kind.word()), 0.0, dim);
    let words = crate::palette::lit_label(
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
    let mut right = row.right() - 10.0;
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
    let left = row.left() + 30.0;
    let mut job = crate::palette::lit_label(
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

/// The row a [`field_label`] is allocated: its galley and nothing else.
const FIELD_LABEL_H: f32 = 12.0;
/// What the project filter says when nothing is filtered, and the first row of
/// its own menu (which is how it is unset); the two must be the same words.
const ALL_PROJECTS: &str = "All projects";
/// The project filter's closed button; longer project names elide.
const FILTER_W: f32 = 132.0;
/// The filter's dropdown, wider than the button.
const FILTER_MENU_W: f32 = 190.0;
/// A project's colour chip, in the filter and its menu: 7×7.
const DOT: f32 = 7.0;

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
enum FileRow {
    Verb(&'static str, Act),
    /// An inert eyebrow over a group: *Used in*.
    Head(&'static str),
    /// A document using this kit: its name, the version it took, and where it is.
    User(String, u32, PathBuf),
    /// *and N more*, dim and inert.
    More(usize),
}

/// An [`anchored_menu`]'s rows: how many, which a rule goes before, which are
/// inert, and which hold the value in force (lit on the selection ground, as a
/// dropdown's chosen row is, never ticked).
#[derive(Clone, Copy, Default)]
struct MenuShape<'a> {
    rows: usize,
    seps: &'a [usize],
    inert: &'a [usize],
    chosen: &'a [usize],
}

impl MenuShape<'_> {
    /// `rows` plain rows, no rule and nothing inert.
    fn plain(rows: usize) -> Self {
        Self {
            rows,
            ..Self::default()
        }
    }
}

/// What one frame of an [`anchored_menu`] came to.
struct MenuOutcome {
    /// The row chosen, by a click or `Enter`, if one was.
    chosen: Option<usize>,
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
fn anchored_menu(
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
        ui::dropdown_place(ui.ctx(), span, egui::vec2(w, h), ui::MENU_GAP)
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
/// What the filter button's content keeps clear of its own corners.
const FILTER_PAD_X: f32 = 10.0;
/// A Settings dropdown's closed width, so the three rows line up as a column.
const PICKER_W: f32 = 132.0;
/// Between a [`field_label`] and the box it names.
const FIELD_LABEL_GAP: f32 = 4.0;
/// How many projects and how many documents a search offers, so a query matching
/// thirty files still shows the project it probably meant.
const SEARCH_MAX: usize = 6;
/// How many past queries the empty search offers.
const SEARCH_RECENTS: usize = 5;
/// Every control on the body header's right-hand cluster — the sort button, the
/// view track and *Delete project*.
const HEADER_CONTROL_H: f32 = ui::CONTROL_H;
/// A cell of the grid/list track: [`HEADER_CONTROL_H`] less the two points
/// [`ui::segmented`] pads its track by on each side.
const VIEW_CELL_H: f32 = HEADER_CONTROL_H - 4.0;
/// The grid/list track: two 26pt cells, the 2pt gap and 2pt padding at each end,
/// because [`ui::segmented`] takes the outer width.
const VIEW_TRACK_W: f32 = 26.0 * 2.0 + 2.0 + 4.0;
/// *Delete project*, 32 wide — wider than [`HEADER_CONTROL_H`] so the one
/// wordless control still reads as a button.
const DELETE_W: f32 = 32.0;

/// Between the sort control's glyph and its label, and its label and the chevron.
const SORT_GLYPH_GAP: f32 = 6.0;
/// The sort menu's width: the longest direction, *Smallest first*, with air
/// after it.
const SORT_MENU_W: f32 = 170.0;

/// How wide the sort control must be: the widest of the page's `fields`, not the
/// one showing, or it would twitch sideways as the sort changes.
fn sort_button_w(ctx: &egui::Context, fields: &[Sort]) -> f32 {
    let widest = fields
        .iter()
        .map(|s| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.label().to_owned(),
                    egui::FontId::proportional(ui::CONTROL_PT),
                    theme::text::muted(),
                )
            })
            .size()
            .x
        })
        .fold(0.0, f32::max);
    FILTER_PAD_X * 2.0 + ui::CONTROL_GLYPH_PT + SORT_GLYPH_GAP * 2.0 + widest + ui::COMBO_CHEVRON_PT
}

/// Which sidebar entry is showing.
///
/// `Project` carries an id, not an index: the project list is rebuilt from
/// `projects.json` on every refresh and an index can name another project.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(crate) enum Nav {
    #[default]
    Recent,
    All,
    Starred,
    /// The library's kits that are sharing (§5.3e) — a filter, not a section.
    Kits,
    Trash,
    Project(String),
}

impl Nav {
    /// The preference key, with the same degrade-to-default rule as `Sort`.
    pub(crate) fn id(&self) -> &str {
        match self {
            Nav::Recent => "recent",
            Nav::All => "all",
            Nav::Starred => "starred",
            Nav::Kits => "kits",
            Nav::Trash => "trash",
            Nav::Project(id) => id,
        }
    }

    /// What the sidebar and the Settings picker call it. A project's label comes
    /// from the project list, which this cannot reach, so it names the kind.
    pub(crate) fn label(&self) -> &'static str {
        match self {
            Nav::Recent => "Recent",
            Nav::All => "All files",
            Nav::Starred => "Starred",
            Nav::Kits => "Kits",
            Nav::Trash => "Trash",
            Nav::Project(_) => "Project",
        }
    }

    /// Read a preference back. Only the fixed entries Settings offers: a remembered
    /// project may have been deleted between launches, and *Kits* is never written,
    /// so both land on *Recent*.
    pub(crate) fn from_id(id: &str) -> Nav {
        match id {
            "all" => Nav::All,
            "starred" => Nav::Starred,
            "trash" => Nav::Trash,
            _ => Nav::Recent,
        }
    }
}

/// Everything the dashboard needs between frames.
///
/// On `MastikApp` rather than in egui's temp storage, because code outside the layout
/// reads it. None of it is a preference or outlives the process: the `dashboard_*`
/// preferences are defaults chosen in Settings, while `nav`, `sort` and `list_view`
/// here are what is showing now.
#[derive(Default)]
pub(crate) struct DashboardState {
    pub(crate) nav: Nav,
    /// The sort on every page but *Starred* and *Kits*; read it through
    /// [`MastikApp::sort_by`], which falls back where a field is not offered.
    pub(crate) sort: SortBy,
    /// *Starred* and *Kits*' own sort, lists you return to; `None` is their
    /// default, *Last opened*.
    pub(crate) list_sort: Option<SortBy>,
    /// Whether the body header's sort menu is showing.
    pub(crate) sort_open: bool,
    /// The results page's query while it is the body: a state of the body over
    /// whatever page the search started on, not a sidebar entry, so it is never a
    /// preference and never what a launch opens on. Leaving it is setting `None`.
    pub(crate) search_page: Option<String>,
    /// The results page's sort; `None` is *Best match*.
    pub(crate) page_sort: Option<SortBy>,
    /// Set when the results page opens, so its field takes the caret once.
    pub(crate) page_focus: bool,
    /// The project the open search is narrowed to (`Ctrl+K` inside a project),
    /// shown as a chip; set by each door that opens the search.
    pub(crate) search_scope: Option<String>,
    pub(crate) list_view: bool,
    /// How many columns the file grid was last laid in, for the arrow keys; `0`
    /// before the first frame, which `arrow_target` reads as one.
    pub(crate) grid_cols: usize,
    /// Each row the file grid last laid: its first index, which a day heading
    /// can start short of [`Self::grid_cols`], and the column that card stands in,
    /// past the continue card beside it; empty before the first grid frame.
    pub(crate) grid_rows: Vec<(usize, usize)>,
    /// Where the keyboard's cursor is, by path; only `MastikApp::dashboard_keys`
    /// writes it. A click opens the document instead, so empty is the ordinary state.
    ///
    /// The path can name a file that is gone, since every action re-scans.
    /// [`MastikApp::dashboard_body`] clears it, and that must run before
    /// [`MastikApp::dashboard_keys`] because `Enter` and `Delete` act on it.
    pub(crate) selected: Option<PathBuf>,
    /// Set when the keyboard moved [`DashboardState::selected`], cleared by the card
    /// or row that scrolled into view; a scroll on every picked card would jerk the
    /// grid under a pointer click.
    pub(crate) scroll_to_selected: bool,
    /// The document whose ⋮ menu is open, by path.
    pub(crate) menu_for: Option<PathBuf>,
    /// Where a right-click opened that menu; `None` hangs it under the ⋮.
    pub(crate) menu_at: Option<egui::Pos2>,
    /// The card stepped through its pages and the page it was left on, so the
    /// page holds while the pointer is in the card's caption or its menu is open.
    pub(crate) card_step: Option<(PathBuf, usize)>,
    /// The keyboard half of whichever floating menu is up: the ⋮ menu, the
    /// project dropdown or the sort menu, one at a time. Cleared by each door that
    /// opens one.
    pub(crate) menu_keys: MenuKeys,
    /// Whether either floating menu was on screen when this frame began.
    ///
    /// Latched at the top of `dashboard_ui`, because the live flags are cleared
    /// mid-frame by the dismissal whose click has to be spent: a menu on a card that
    /// sorts first is already closed when later cards are drawn. Never persisted.
    pub(crate) menu_was_up: bool,
    /// The document whose *Move to project* submenu is open.
    pub(crate) moving: Option<PathBuf>,
    /// The document awaiting delete confirmation.
    pub(crate) deleting: Option<PathBuf>,
    /// A document opened from the library whose file is gone from disk, while the
    /// card saying so is up.
    pub(crate) missing: Option<PathBuf>,
    /// The New project modal's fields, while it is open.
    pub(crate) new_project: Option<NewProject>,
    /// The Edit project modal's fields, while it is open.
    pub(crate) edit_project: Option<EditProject>,
    /// The *Import files* card, while it is open.
    pub(crate) import: Option<super::import_files::ImportCard>,
    /// Copies whose card was cancelled or closed while they were being made; what
    /// each wrote is taken back out when it answers (`MastikApp::poll_import`).
    pub(crate) import_abandoned: Vec<crate::job::Job<super::import_files::Landed>>,
    /// Whether the sidebar's *Archived projects* group is showing its rows.
    /// Collapsed on every launch, deliberately not a preference.
    pub(crate) archived_open: bool,
    /// The project filter in the header, by id. `None` is *All projects*.
    pub(crate) filter: Option<String>,
    /// Whether the filter's dropdown is showing.
    pub(crate) filter_open: bool,
    /// The project awaiting delete confirmation, and what to do with its files.
    pub(crate) deleting_project: Option<DeleteProject>,
    /// The search query while the overlay is open; `None` when it is closed.
    pub(crate) search: Option<String>,
    /// Which row of the search dropdown the arrows have moved to, if any.
    ///
    /// `None` is "not steered yet", not row zero: the highlight then sits on the
    /// first document match, which the groups above can push down as the query
    /// changes. Cleared when the query changes, when the overlay opens and when
    /// the row it was steered onto leaves the dropdown.
    pub(crate) search_row: Option<usize>,
    /// The row [`Self::search_row`] was steered onto, by what it offers, so the
    /// highlight stays on it when rows sort in above it; read only while
    /// `search_row` is set.
    pub(crate) search_steered: Option<SearchRowKey>,
    /// The search's matches and the kits' usage, derived across frames; read
    /// through `MastikApp::memo`, which drops it when it is stale.
    pub(crate) memo: std::cell::RefCell<LibraryMemo>,
}

impl DashboardState {
    /// Show the sidebar entry `nav`, leaving the results page and closing the
    /// search: every door to a page goes through here, the sidebar's and those
    /// from outside the library alike, so none lands on an old search.
    pub(crate) fn go_to(&mut self, nav: Nav) {
        self.nav = nav;
        self.search_page = None;
        self.search = None;
    }
}

/// A migration that did not move everything, kept so the modal can report it and
/// offer the run again (`MastikApp::stranded`): which files are still in the old
/// folder, and where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Stranded {
    /// The folder the files are still in.
    pub(crate) from: PathBuf,
    /// The folder they were going to, which is where the library now points.
    pub(crate) to: PathBuf,
    /// Every source path that did not move, in `relocate`'s own order.
    pub(crate) failed: Vec<PathBuf>,
}

/// The Settings modal's draft — see [`MastikApp::library_settings_modal`] for why
/// it is a draft. `PartialEq` lights *Save changes* when it differs from
/// [`LibrarySettings::from_prefs`]; the derive hides an unread field from
/// `dead_code`, so read the struct against the modal after removing a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct LibrarySettings {
    /// The chrome's theme; the same preference the editor's Settings writes.
    pub(crate) theme: crate::prefs::ThemePref,
    /// As typed. Empty means "the default", not "nothing".
    pub(crate) base_folder: String,
    /// Whether Save should move the existing library to the new folder. Defaults
    /// off: moving a whole library must be something the user turned on.
    pub(crate) migrate: bool,
    pub(crate) autosave_secs: u64,
    pub(crate) trash_keep_days: u64,
    pub(crate) version_history: bool,
    pub(crate) history_size: u64,
    pub(crate) default_page: Nav,
    pub(crate) default_list_view: bool,
    pub(crate) default_sort: Sort,
    pub(crate) reopen_last: bool,
}

impl LibrarySettings {
    /// Seed the draft from what is in force. `base_folder` comes from the resolved
    /// root, not the raw preference, which is `None` until one is set.
    pub(crate) fn from_prefs(prefs: &crate::prefs::Prefs, root: &Path) -> Self {
        Self {
            theme: prefs.theme,
            base_folder: root.display().to_string(),
            migrate: false,
            autosave_secs: prefs.autosave_secs,
            trash_keep_days: prefs.trash_keep_days,
            version_history: prefs.version_history,
            history_size: prefs.history_size,
            default_page: Nav::from_id(&prefs.dashboard_page),
            default_list_view: prefs.dashboard_list_view,
            default_sort: Sort::from_id(&prefs.dashboard_sort),
            reopen_last: prefs.reopen_last,
        }
    }

    /// The draft's scrubbable numbers, as a scrub's start snapshots them.
    pub(crate) fn numbers(&self) -> LibraryNumbers {
        LibraryNumbers {
            autosave_secs: self.autosave_secs,
            trash_keep_days: self.trash_keep_days,
            history_size: self.history_size,
        }
    }

    /// Put the scrubbable numbers back: a right-clicked scrub's cancel.
    pub(crate) fn restore(&mut self, n: LibraryNumbers) {
        self.autosave_secs = n.autosave_secs;
        self.trash_keep_days = n.trash_keep_days;
        self.history_size = n.history_size;
    }
}

/// The library rows' scrubbable numbers as they were when a scrub began: what a
/// right-click cancel puts back, on the dashboard's card (`InFlight::library_scrub`)
/// and on the editor Settings' *Library* tab (`settings::Scrubbed`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct LibraryNumbers {
    autosave_secs: u64,
    trash_keep_days: u64,
    history_size: u64,
}

/// What [`MastikApp::library_rows`] reports back to the card drawing it.
pub(crate) struct LibraryRows {
    /// *Try again* was pressed: the caller runs the retry after its card.
    pub(crate) retry: bool,
    /// A number is being scrubbed: the caller snapshots it for a right-click cancel.
    pub(crate) scrubbing: bool,
}

/// The Delete project modal's own state.
///
/// `keep_files` defaults to true and the modal's toggle ("Delete files too") is its
/// inverse, so the field reads in the direction the code has to be safe in.
pub(crate) struct DeleteProject {
    pub(crate) id: String,
    pub(crate) keep_files: bool,
    /// Which project the files move to when they are kept. `None` is "no
    /// project", which is a real destination rather than a missing answer.
    pub(crate) transfer_to: Option<String>,
}

/// The New project modal's own state.
pub(crate) struct NewProject {
    pub(crate) name: String,
    /// Index into `project::PROJECT_COLORS`.
    pub(crate) color: usize,
    /// Whether to create a matching folder on disk — the user's choice alone
    /// (`library::project`).
    pub(crate) folder: bool,
    /// Whether the name field has been handed the caret: a latch, since asking every
    /// frame would make the field impossible to leave.
    pub(crate) name_focused: bool,
}

impl Default for NewProject {
    fn default() -> Self {
        Self {
            name: String::new(),
            color: 0,
            // On: a project visible in Explorer needs no explanation.
            folder: true,
            name_focused: false,
        }
    }
}

/// The Edit project modal's own state — the New project card again, with
/// *Create folder* replaced by *Archive project* and *Create* by *Save changes*.
///
/// It holds the project's id and a copy of its fields, for [`Nav`]'s reason; Save
/// looks the id up again and does nothing if it has gone.
pub(crate) struct EditProject {
    pub(crate) id: String,
    pub(crate) name: String,
    /// The colour as it will be written: a hex string, unlike [`NewProject::color`],
    /// so a colour this build does not know survives an edit of the name and no
    /// swatch is ringed.
    pub(crate) color: String,
    /// Whether the project is to be archived (`library::project`).
    pub(crate) archived: bool,
    /// The one-line description as typed; empty is none.
    pub(crate) description: String,
    /// [`NewProject::name_focused`]'s latch.
    pub(crate) name_focused: bool,
}

impl EditProject {
    /// Seed the card from the project as it stands.
    fn of(p: &project::Project) -> Self {
        Self {
            id: p.id.clone(),
            name: p.name.clone(),
            color: p.color.clone(),
            archived: p.archived,
            description: p.description.clone().unwrap_or_default(),
            name_focused: false,
        }
    }

    /// The description as it will be written: trimmed, capped at
    /// [`project::DESCRIPTION_MAX`] characters, `None` when empty.
    fn description(&self) -> Option<String> {
        let d: String = self
            .description
            .trim()
            .chars()
            .take(project::DESCRIPTION_MAX)
            .collect();
        (!d.is_empty()).then_some(d)
    }

    /// Whether this card holds anything [`Self::of`] did not seed it with.
    ///
    /// The mirror of `of`: every field it copies as content is compared here
    /// (`id` and `name_focused` are not content). `name` and `description` are
    /// compared as `save_project` stores them, trimmed.
    fn differs_from(&self, p: &project::Project) -> bool {
        self.name.trim() != p.name
            || self.color != p.color
            || self.archived != p.archived
            || self.description() != p.description
    }
}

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

/// What a frame of the dashboard decided to do, acted on after the layout.
///
/// Deferred rather than done in place, because each of these mutates the entry list
/// the layout is iterating.
enum Act {
    Open(PathBuf),
    NewFile,
    Duplicate(PathBuf),
    MoveTo(PathBuf, Option<String>),
    Trash(PathBuf),
    Restore(PathBuf),
    StartRename(PathBuf, String),
    CommitRename,
    CreateProject,
    /// Write the Edit project card back, read from `DashboardState::edit_project`.
    SaveProject,
    /// Archive or unarchive a project outright (the sidebar's unarchive button);
    /// unlike [`Act::SaveProject`] it touches only the flag and cannot rename a folder.
    SetArchived(String, bool),
    ToggleStar(String),
    /// *Make a kit* (`true`) or *Stop sharing as kit* (`false`) on a file; the
    /// second asks first, so the menu sets `MastikApp::unsharing_kit` instead.
    SetKit(PathBuf, bool),
    /// *Show in Icons tab* (`true`) or *Hide from Icons tab* on a kit's file.
    SetIconPack(PathBuf, bool),
    Import,
    /// Delete a project. `Some(id)` transfers its files to another project;
    /// `None` leaves them unfiled; `keep_files: false` trashes them.
    DeleteProject {
        id: String,
        transfer_to: Option<String>,
        keep_files: bool,
    },
}

impl MastikApp {
    /// Draw the library screen.
    pub(crate) fn dashboard_ui(&mut self, ui: &mut egui::Ui) {
        let mut act: Option<Act> = None;

        // Before anything is drawn: the dismissals run from inside the cards. The tab
        // menu counts, as its click-away is spent here too.
        let library_menu = self.library_menu_open();
        self.dash.menu_was_up = library_menu || self.tabs.menu.is_some();

        // Before any card asks: take the worker's finished answers and drop unwanted covers.
        self.covers.pass(ui.ctx());
        // Every document, on or off screen: a search reads the whole library.
        self.index.pass(ui.ctx(), &self.library.entries);

        // Taken here, not in the editor's `take_dropped_images`, which sits below the
        // `View::Dashboard` return. A modal backdrop does not stop a drop, so
        // `library_keys_are_free` gates it, not the editor's `modal_is_up` — the
        // *Import files* card excepted, since a drop on it refills its field.
        if self.library_keys_are_free() || self.dash.import.is_some() {
            self.take_dropped_documents(ui.ctx());
        }
        if self.library_keys_are_free()
            && let Some(key) = crate::tabs::read_keys(ui.ctx())
        {
            self.tab_key(key);
        }
        // The tab menu holds the keyboard (`library_keys_are_free`); `Escape` closes
        // only it, claimed before `dashboard_keys` could clear the cursor with it.
        if self.tabs.menu.is_some() {
            if crate::ui::popup_escaped(ui.ctx()) {
                self.tabs.menu = None;
            } else {
                self.tabs.menu_nav = crate::menu::read_nav(ui.ctx());
            }
        }
        // A click that dismisses a library menu is spent doing so; the strip latches
        // its own menu.
        self.tab_strip(ui, true, library_menu);
        self.dashboard_top_bar(ui, &mut act);
        egui::Panel::left("library-sidebar")
            .exact_size(SIDEBAR_W)
            .resizable(false)
            .frame(ui::panel_frame(color::panel(), 10, 14))
            .show(ui, |ui| self.dashboard_sidebar(ui, &mut act));
        // The drop hint uses the panel's own rect; `dashboard_body`'s is less its 20pt margin.
        let body = egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(color::bg()).inner_margin(20))
            .show(ui, |ui| self.dashboard_body(ui, &mut act));
        self.library_drop_hint(ui, body.response.rect);
        // The library shows no run: a run's document is in a tab.
        if self.status_bar(ui.ctx(), body.response.rect, true)
            == Some(crate::app::StatusAct::CancelExports)
        {
            self.cancel_exports();
        }

        self.new_project_modal(ui.ctx(), &mut act);
        self.edit_project_modal(ui.ctx(), &mut act);
        self.delete_project_modal(ui.ctx(), &mut act);
        self.move_modal(ui.ctx(), &mut act);
        self.delete_modal(ui.ctx(), &mut act);
        self.missing_modal(ui.ctx());
        self.stop_sharing_dialog(ui.ctx());
        self.library_settings_modal(ui.ctx());
        self.import_modal(ui.ctx());

        if let Some(act) = act {
            self.dashboard_act(act);
        }
    }

    /// The app's name, search, the update chip and the Settings door, under the tab
    /// strip, which is the window's title bar.
    fn dashboard_top_bar(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
        egui::Panel::top("library-topbar")
            .exact_size(TOP_H)
            .resizable(false)
            .frame(crate::app::top_bar_frame())
            .show(ui, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    // The name alone: the library's tab right above wears the mark.
                    let brand = ui
                        .label(
                            egui::RichText::new("Mastik")
                                .size(ui::HEAD_PT)
                                .color(theme::text::strong()),
                        )
                        .rect;

                    let cluster = ui
                        .with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            // The gap to the update pill is `TOP_GAP`, set here because
                            // egui adds an item's gap when the item is placed; with no
                            // pill the private pill follows and keeps the row's 12.
                            let pill = self.updater.state().label().is_some();
                            ui.spacing_mut().item_spacing.x =
                                if pill { crate::app::TOP_GAP } else { 12.0 };
                            if icon_button(
                                ui,
                                icon::SLIDERS,
                                crate::settings::SETTINGS_BOX,
                                crate::settings::SETTINGS_GLYPH,
                                false,
                                true,
                            )
                            .on_hover_text("Library settings")
                            .clicked()
                                && !self.dash.menu_was_up
                            {
                                self.library_settings = Some(LibrarySettings::from_prefs(
                                    &self.prefs,
                                    &self.library.root,
                                ));
                            }
                            ui.spacing_mut().item_spacing.x = 12.0;
                            if crate::update::chip(ui, self.updater.state())
                                && !self.dash.menu_was_up
                            {
                                self.restart_to_update();
                            }
                            if crate::private::pill(ui) && !self.dash.menu_was_up {
                                self.set_private(false);
                            }
                        })
                        .response
                        .rect;

                    // Painted, not laid out between the clusters, so it is window-centred.
                    let field = search_rect(
                        ui.ctx().content_rect().center().x,
                        ui.max_rect().center().y,
                        brand.right(),
                        cluster.left(),
                    );
                    self.search_field(ui, field, act);
                });
            });
    }

    /// The search box, and the results under it while it is open.
    fn search_field(&mut self, ui: &mut egui::Ui, rect: egui::Rect, act: &mut Option<Act>) {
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
                self.dash.search_page = None;
                ctx.memory_mut(|m| m.surrender_focus(id));
                return;
            }
            let (edit, _) = field(ui, &mut query);
            if std::mem::take(&mut self.dash.page_focus) {
                edit.request_focus();
            }
            if edit.changed() {
                self.dash.selected = None;
                self.dash.search_page = (!query.trim().is_empty()).then_some(query);
            }
            return;
        }
        if self.dash.search.is_none() {
            let mut idle = String::new();
            let (edit, _) = field(ui, &mut idle);
            ui.painter().text(
                egui::pos2(rect.right() - ui::FIELD_PAD_X, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                crate::input::keys("Ctrl+K").replace('+', " + "),
                egui::FontId::proportional(ui::CAPTION_PT),
                theme::text::faint(),
            );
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
        // Past the cap, a row opens every match on the results page.
        let show_all = (matched > SEARCH_MAX || projects.len() > SEARCH_MAX).then_some(matched);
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
                    let at = y + ui::SEP_ABOVE;
                    ui.painter()
                        .hline(rect.x_range(), at, egui::Stroke::new(1.0, ui::sep_ink()));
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
                    p.circle_filled(egui::pos2(r.left() + 16.5, r.center().y), 4.0, ink);
                } else {
                    p.text(
                        egui::pos2(r.left() + 10.0, r.center().y),
                        egui::Align2::LEFT_CENTER,
                        glyph,
                        theme::icon_font(13.0),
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
                crate::palette::chip(ui, rect.right() - 8.0, cy, "Enter", true);
                i += 1;
            }
            if scope.is_some() {
                let label = "Search the whole library";
                let ink = theme::text::faint();
                let none = Meta::Plain("");
                let (hit, cy) = row(ui, i, icon::FILES, ink, label, &[], none, false);
                widen = hit;
                crate::palette::chip(ui, rect.right() - 8.0, cy, "Backspace", true);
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
    fn open_results(&mut self, query: &str) {
        self.remember_search(query);
        // A project's own search opens filtered to it.
        if let Some(scope) = self.dash.search_scope.take() {
            self.dash.filter = Some(scope);
        }
        self.dash.search_page = Some(query.trim().to_string());
        self.dash.page_sort = None;
        self.dash.page_focus = true;
        self.dash.search = None;
        self.dash.selected = None;
    }

    /// Push a query onto the per-machine recent-search list, only when it led
    /// somewhere, or every prefix of a typed word would fill the list.
    fn remember_search(&mut self, query: &str) {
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
    fn kit_user_count(&self, kit: &str) -> Option<usize> {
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

    fn dashboard_sidebar(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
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
    fn nav_count(&self, nav: &Nav) -> usize {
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
            theme::icon_font(15.0),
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
        painter.circle_filled(
            egui::pos2(rect.left() + 18.0, rect.center().y),
            4.0,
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
                theme::icon_font(13.0),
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

    /// The heading, the controls beside it, and the documents.
    fn dashboard_body(&mut self, ui: &mut egui::Ui, act: &mut Option<Act>) {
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
    fn library_drop_hint(&self, ui: &egui::Ui, rect: egui::Rect) {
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
    fn visible_entries(&self) -> Vec<Entry> {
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
        if self.filter_applies()
            && let Some(filter) = &self.dash.filter
        {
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
    fn sort_applies(&self) -> bool {
        self.dash.search_page.is_some() || self.dash.nav != Nav::Recent
    }

    /// The fields the sort menu and the list headers offer on this page, in the
    /// menu's order, so every list column sorts. *Best match* only on the results
    /// page, where it leads; *Last opened* leads on *Starred* and *Kits*, lists
    /// you return to; *Project* not inside a project, where it sorts nothing.
    fn sort_fields(&self) -> Vec<Sort> {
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
    fn set_sort(&mut self, ctx: &egui::Context, by: SortBy) {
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
    fn recent_projects(&self) -> Vec<project::Project> {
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
                        ui.allocate_exact_size(egui::Vec2::splat(DOT + 2.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, egui::CornerRadius::same(2), dot);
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
    fn filter_applies(&self) -> bool {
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
        p.rect_filled(
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + FILTER_PAD_X + DOT / 2.0, rect.center().y),
                egui::vec2(DOT, DOT),
            ),
            egui::CornerRadius::same(2),
            dot,
        );
        p.text(
            egui::pos2(rect.left() + FILTER_PAD_X + DOT + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            elide(
                ui,
                &label,
                ui::CONTROL_PT,
                w - FILTER_PAD_X * 2.0 - DOT - 7.0 - ui::COMBO_CHEVRON_PT - 5.0,
            ),
            egui::FontId::proportional(ui::CONTROL_PT),
            fg,
        );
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
    /// [`ui::button_face`] and an [`anchored_menu`], so the two dropdowns open,
    /// light and close alike. Its width is the widest field's, so it never twitches.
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

    /// The sort menu: the page's fields, a rule, then the two directions worded for
    /// the field in force, each list lighting its choice. A field picked starts in
    /// its natural direction. [`Sort::Best`] has no direction rows.
    fn sort_menu(&mut self, ui: &mut egui::Ui, anchor: egui::Rect, fields: &[Sort]) {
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
                    egui::pos2(row.left() + 10.0, row.center().y),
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
    fn project_filter_menu(&mut self, ui: &mut egui::Ui, anchor: egui::Rect) {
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
                p.rect_filled(
                    egui::Rect::from_center_size(
                        egui::pos2(row.left() + 8.0 + DOT / 2.0, row.center().y),
                        egui::vec2(DOT, DOT),
                    ),
                    egui::CornerRadius::same(2),
                    *dot,
                );
                p.text(
                    egui::pos2(row.left() + 8.0 + DOT + 8.0, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    elide(p.ctx(), name, ui::CONTROL_PT, w - 60.0),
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
            self.dash.filter = rows.into_iter().nth(i).expect("index from the list").0;
            self.dash.filter_open = false;
        } else if out.dismissed {
            self.dash.filter_open = false;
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
    fn page_reason(&self, entry: &Entry) -> Option<index::Reason> {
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
        ui.vertical_centered(|ui| {
            // A missing folder (`library::state::Library::root_unavailable`) answers
            // every nav, first: the other sentences would lie.
            let unavailable = self.library.root_unavailable;
            let page = self.dash.search_page.is_some();
            let (glyph, line) = match &self.dash.nav {
                _ if unavailable => (
                    icon::FOLDER_SIMPLE,
                    "This library's folder isn't available. Check the base folder in Settings.",
                ),
                _ if page && crate::private::on() => {
                    (icon::MAGNIFYING_GLASS, crate::private::DECLINE_SEARCH)
                }
                _ if page => (icon::MAGNIFYING_GLASS, "No files match"),
                Nav::Recent => (
                    icon::CLOCK_COUNTER_CLOCKWISE,
                    "Nothing opened on this computer yet.",
                ),
                Nav::Starred => (icon::STAR, "Star a file and it will show up here."),
                Nav::Kits => (
                    icon::PACKAGE,
                    "No kits yet. Make a file a kit from its menu to share its components.",
                ),
                Nav::Trash => (icon::TRASH_SIMPLE, "The trash is empty."),
                _ => (icon::FILES, "No files here yet."),
            };
            ui.label(
                egui::RichText::new(glyph)
                    .font(theme::icon_font(28.0))
                    .color(if unavailable {
                        color::warn()
                    } else {
                        theme::text::faint()
                    }),
            );
            ui.add_space(8.0);
            ui.label(
                egui::RichText::new(line)
                    .size(ui::CONTROL_PT)
                    .color(theme::text::dim()),
            );
            // No path under the sentence: the base folder lives in Settings.
        });
    }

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
    fn left_at(&self, entry: &Entry) -> (cover::Shot, Option<String>) {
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
    fn continue_row(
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
    fn project_cards(&mut self, ui: &mut egui::Ui) {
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
        painter.rect_filled(
            egui::Rect::from_center_size(
                egui::pos2(rect.left() + PROJECT_PAD + DOT / 2.0, name_y),
                egui::Vec2::splat(DOT),
            ),
            egui::CornerRadius::same(2),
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
    fn project_mosaic(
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
    fn file_grid(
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
    fn day_groups(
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
    fn mark_of(&self, entry: &Entry) -> Option<Mark> {
        if entry.unread || self.covers.unreadable(entry) {
            return Some(Mark::Unreadable);
        }
        self.library
            .conflict(entry)
            .is_some()
            .then_some(Mark::Conflict)
    }

    fn file_card(&mut self, ui: &mut egui::Ui, entry: &Entry, w: f32, act: &mut Option<Act>) {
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
    fn hover_pages(&self, entry: &Entry) -> Vec<index::PageFact> {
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
    fn opening_alpha(&self, entry: &Entry) -> f32 {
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
    fn pick_or_open(&mut self, resp: &egui::Response, entry: &Entry, act: &mut Option<Act>) {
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
    fn can_open(&self) -> bool {
        !self.in_trash()
    }

    /// Whether the list on screen is the trash — the one fact behind
    /// [`MastikApp::can_open`], [`MastikApp::file_menu_popup`]'s two-row menu and the
    /// keymap's `F2` and `Ctrl+D`.
    fn in_trash(&self) -> bool {
        self.dash.nav == Nav::Trash
    }

    /// Bring the card or row the keyboard just moved onto into view.
    ///
    /// Called by the card, not the keymap: the scroll needs a rect that exists only
    /// once the card is laid out, and clearing the flag here stops later frames
    /// fighting a scrollbar drag. No alignment and
    /// [`egui::style::ScrollAnimation::none`], so a held arrow does not chase an animation.
    fn follow_selection(&mut self, ui: &egui::Ui, picked: bool, rect: egui::Rect) {
        if picked && self.dash.scroll_to_selected {
            ui.scroll_to_rect_animation(rect, None, egui::style::ScrollAnimation::none());
            self.dash.scroll_to_selected = false;
        }
    }

    /// Whether the library screen's own keys may be read this frame — nothing on
    /// screen owns the keyboard.
    ///
    /// One predicate for the two sites that read `egui::Context` directly,
    /// [`MastikApp::dashboard_keys`] and [`MastikApp::search_field`], which no modal
    /// can intercept. `egui_wants_keyboard_input` is deliberately absent: it asks
    /// about a live text cursor, and `search_field` reads its chord before drawing
    /// its own `TextEdit`.
    pub(crate) fn library_keys_are_free(&self) -> bool {
        // The recovery, *Unsaved changes* and *Changed on disk* cards are drawn by
        // `MastikApp::ui` above the view branch, so this file lists them by name.
        self.recovery.pending.is_empty()
            && !self.confirming_close
            && self.closing_tabs.is_empty()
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
            && self.unsharing_kit.is_none()
            && self.cheatsheet.is_none()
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
    fn dashboard_keys(&mut self, ctx: &egui::Context, entries: &[Entry], act: &mut Option<Act>) {
        // The ⋮ popup and the filter dropdown are `Area`s, not modals, so nothing else
        // gives them an `Escape`. Handled before the guard list.
        if self.library_menu_open() {
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                self.dash.menu_for = None;
                self.dash.filter_open = false;
                self.dash.sort_open = false;
            } else {
                // For the menu to act on as it draws, later this frame.
                self.dash.menu_keys.nav = crate::menu::read_nav(ctx);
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

    fn file_list(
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
            p.rect_filled(rect, egui::CornerRadius::same(6), color::hover());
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
                egui::CornerRadius::same(6),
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
    fn list_cell(&self, entry: &Entry, col: ListCol) -> String {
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
    fn card_line(&self, entry: &Entry) -> String {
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
    fn rename_field(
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
        true
    }

    /// The ⋮ and the menu behind it — the one place every per-document action lives.
    fn file_menu_button(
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
            theme::icon_font(15.0),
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
    fn kit_rows(&self, entry: &Entry) -> Vec<(&'static str, Act)> {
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
    fn kit_users_rows(&self, entry: &Entry) -> Vec<FileRow> {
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

    fn file_menu_popup(
        &mut self,
        ui: &mut egui::Ui,
        entry: &Entry,
        anchor: egui::Rect,
        act: &mut Option<Act>,
    ) {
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
        let mut rows: Vec<FileRow> = rows.into_iter().map(|(l, a)| FileRow::Verb(l, a)).collect();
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
            .filter(|i| matches!(rows[*i], FileRow::Head(_) | FileRow::More(_)))
            .collect();

        // Narrower than the filter's `FILTER_MENU_W`: these are verbs, those project names.
        let w = 170.0;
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
                let font = egui::FontId::proportional(ui::SMALL_PT);
                let at = egui::pos2(row.left() + 8.0, row.center().y);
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
                        let vg = p.layout_no_wrap(v, font.clone(), theme::text::faint());
                        let vw = vg.size().x;
                        p.galley(
                            egui::pos2(row.right() - 8.0 - vw, row.center().y - vg.size().y / 2.0),
                            vg,
                            theme::text::faint(),
                        );
                        p.text(
                            at,
                            egui::Align2::LEFT_CENTER,
                            elide(p.ctx(), name, ui::SMALL_PT, row.width() - vw - 28.0),
                            font,
                            if lit {
                                color::text()
                            } else {
                                theme::text::muted()
                            },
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
                }
            },
        );

        if let Some(i) = out.chosen {
            let action = match rows.into_iter().nth(i).expect("index from the same list") {
                FileRow::Verb(_, a) => a,
                FileRow::User(_, _, path) => Act::Open(path),
                FileRow::Head(_) | FileRow::More(_) => return,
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
    fn file_menu_chose(&mut self, action: Act, trashed: bool) -> Option<Act> {
        if matches!(action, Act::MoveTo(_, None) | Act::SetKit(_, false))
            || matches!(action, Act::Trash(_) if !trashed)
        {
            self.opening = None;
        }
        match action {
            // These open a card, so they set state instead of becoming an act.
            Act::MoveTo(path, None) => self.dash.moving = Some(path),
            Act::Trash(path) if !trashed => self.dash.deleting = Some(path),
            Act::SetKit(path, false) => self.unsharing_kit = Some(Some(path)),
            other => return Some(other),
        }
        None
    }

    /// Apply what the frame decided. See [`Act`] for why this is deferred.
    fn dashboard_act(&mut self, act: Act) {
        let root = self.library.root.clone();
        // Any other act gives up a file still loading, or a trash, rename or move
        // would see it adopted at its old path.
        if !matches!(act, Act::Open(_)) {
            self.opening = None;
        }
        match act {
            // The card is kept from the last scan, which a file deleted outside
            // Mastik since has not reached.
            Act::Open(path) if !path.exists() && self.tab_of_path(&path).is_none() => {
                self.dash.missing = Some(path)
            }
            Act::Open(path) => self.begin_open(&path),
            Act::NewFile => {
                let project = self.nav_project();
                self.new_library_document(project);
            }
            Act::Duplicate(path) => {
                if let Some(entry) = self.library.entry_at(&path).cloned() {
                    let project = self.library.project_of(&entry).cloned();
                    match store::duplicate(&root, &entry, project.as_ref()) {
                        Ok(copy) => {
                            self.library.refresh();
                            // Stamped as touched: *Recent* lists documents this machine
                            // has opened, so the copy would be invisible there.
                            if let Some(id) =
                                self.library.entry_at(&copy).and_then(|e| e.meta.id.clone())
                            {
                                self.library.local.mark_opened(&id);
                                self.library.local.save();
                            }
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Duplicate failed: {e}"))
                        }
                    }
                }
            }
            Act::MoveTo(path, project_id) => {
                if let Some(entry) = self.library.entry_at(&path).cloned() {
                    let project = project_id.and_then(|id| self.library.projects.get(&id).cloned());
                    match store::move_to_project(&root, &entry, project.as_ref()) {
                        Ok(moved) => {
                            // The open document follows its file and its
                            // `meta.project`, or the next autosave recreates it.
                            let id = project.as_ref().map(|p| p.id.clone());
                            self.open_document_follows(&path, moved, |m| m.project = id);
                            self.library.refresh();
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Move failed: {e}"))
                        }
                    }
                }
                self.dash.moving = None;
            }
            Act::Trash(path) => self.trash_or_purge(&path),
            Act::Restore(path) => {
                if let Some(entry) = store::trashed(&root).into_iter().find(|e| e.path == path) {
                    let project = self.library.project_of(&entry).cloned();
                    match store::move_to_project(&root, &entry, project.as_ref()) {
                        // Unreachable today, since `trash_or_purge` clears `session.path`;
                        // written so this arm cannot become the rename bug if that stops.
                        Ok(moved) => {
                            let id = project.as_ref().map(|p| p.id.clone());
                            self.open_document_follows(&path, moved, |m| m.project = id);
                            self.library.refresh();
                        }
                        Err(e) => {
                            let e = crate::private::io_error(&e);
                            self.session.fail(format!("Restore failed: {e}"))
                        }
                    }
                }
            }
            // The field opens on the real name.
            Act::StartRename(..) if crate::private::on() => {
                self.session.info(crate::private::DECLINE_RENAME);
            }
            Act::StartRename(path, name) => self.rename_entry = Some((path, name, false)),
            Act::CommitRename => self.commit_rename(),
            Act::CreateProject => self.create_project(),
            Act::SaveProject => self.save_project(),
            Act::SetArchived(id, archived) => self.set_archived(&id, archived),
            Act::ToggleStar(id) => {
                if !id.is_empty() {
                    self.library.local.toggle_star(&id);
                    self.library.local.save();
                }
            }
            Act::SetKit(path, sharing) => self.set_kit_at(&path, sharing),
            Act::SetIconPack(path, on) => self.set_icon_pack_at(&path, on),
            Act::Import => self.open_import_card(),
            Act::DeleteProject {
                id,
                transfer_to,
                keep_files,
            } => self.delete_project(&id, transfer_to.as_deref(), keep_files),
        }
    }

    /// Remove a project and settle its files.
    ///
    /// The files go first and the project row last, and only when every member moved:
    /// a partial failure leaves the project standing with what could not be moved,
    /// and pressing *Delete project* again retries exactly those.
    pub(crate) fn delete_project(&mut self, id: &str, transfer_to: Option<&str>, keep_files: bool) {
        // Before a single file moves: a later check would protect the bytes, not the files.
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not deleting anything");
            self.dash.deleting_project = None;
            return;
        }
        let root = self.library.root.clone();
        let members: Vec<Entry> = self
            .library
            .entries
            .iter()
            .filter(|e| e.meta.project.as_deref() == Some(id))
            .cloned()
            .collect();
        let target = transfer_to.and_then(|t| self.library.projects.get(t).cloned());
        let mut failed = 0usize;
        for entry in &members {
            // The open document follows its file, as a single move does; a transfer
            // must also re-point the session's path and project id.
            if keep_files {
                match store::move_to_project(&root, entry, target.as_ref()) {
                    Ok(moved) => {
                        let to = target.as_ref().map(|p| p.id.clone());
                        self.open_document_follows(&entry.path, moved, |m| m.project = to);
                    }
                    Err(_) => failed += 1,
                }
            } else {
                match store::trash(&root, entry) {
                    // Its file is in the trash now, so there is nowhere to save
                    // to — the same answer `trash_or_purge` gives.
                    Ok(_) => self.open_file_trashed(&entry.path),
                    Err(_) => failed += 1,
                }
            }
        }
        // Only when every member moved. `save_projects` runs either way, so an
        // unwritable `projects.json` is reported before the retry.
        if failed == 0 {
            self.library.projects.projects.retain(|p| p.id != id);
        }
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        self.library.refresh();
        // Gated on the removal: a reset on failure would take the user off the heading
        // that holds the files to retry.
        if failed == 0 && self.dash.nav == Nav::Project(id.to_string()) {
            self.dash.go_to(Nav::All);
        }
        self.dash.deleting_project = None;
        if failed > 0 {
            self.session.fail(format!(
                "{} could not be moved — the project has been kept",
                ui::count(failed, "file")
            ));
        }
    }

    /// Files dropped on the library window open the *Import files* card with them
    /// in its field, or refill the open card. Only files with a `path` count: the
    /// card reads from disk, so a bytes-only drop (from a browser) is refused.
    fn take_dropped_documents(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        if dropped.is_empty() {
            return;
        }
        // After the emptiness check, or the refusal fires every frame while the folder is missing.
        if !self.library_writable() {
            return;
        }
        let paths: Vec<PathBuf> = dropped
            .iter()
            .map(|f| f.path())
            .filter(|p| p.is_absolute())
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            self.session
                .fail("Drop files from a folder to import them — these came without one");
            return;
        }
        self.fill_import(ctx, paths);
    }

    /// Whether a document is starred here. Per-machine, in the cache: a star in the
    /// document's metadata would rewrite the whole `.mastik` file and trigger a sync
    /// upload.
    fn is_starred(&self, entry: &Entry) -> bool {
        entry
            .meta
            .id
            .as_deref()
            .is_some_and(|id| self.library.local.is_starred(id))
    }

    /// The state chip `entry` wears, if any: *Open* while a tab holds it, else
    /// *New* while it was imported here and not opened since.
    fn state_chip(&self, entry: &Entry) -> Option<StateChip> {
        if self.tab_of_path(&entry.path).is_some() {
            Some(StateChip::Open)
        } else if entry
            .meta
            .id
            .as_deref()
            .is_some_and(|id| self.library.local.is_new(id))
        {
            Some(StateChip::New)
        } else {
            None
        }
    }

    /// Trash a document, or delete it for good if it is already in the trash.
    pub(crate) fn trash_or_purge(&mut self, path: &std::path::Path) {
        let root = self.library.root.clone();
        if self.dash.nav == Nav::Trash {
            // Read before the file goes: its id names the kept undo history.
            let id = crate::library::scan::read_meta(path).and_then(|(meta, _)| meta.id);
            match std::fs::remove_file(path) {
                Ok(()) => {
                    if let Some(id) = id {
                        crate::library::history::forget_purged(&root, &id);
                    }
                }
                Err(e) => self.session.fail(format!("Delete failed: {e}")),
            }
            // The permanent delete bypasses `store` and the trash listing is cached, so it
            // must announce itself. Unconditional, and not a full `refresh`: nothing
            // outside `.trash` moved.
            self.library.refresh_trash();
            self.dash.deleting = None;
            return;
        }
        let Some(entry) = self.library.entry_at(path).cloned() else {
            return;
        };
        match store::trash(&root, &entry) {
            Ok(_) => {
                // The next autosave would otherwise write the open document back out
                // of the trash.
                self.open_file_trashed(path);
                self.library.refresh();
            }
            Err(e) => self.session.fail(format!("Delete failed: {e}")),
        }
        self.dash.deleting = None;
    }

    /// Create a document, filed immediately, and open it.
    ///
    /// The destination is an argument so one function answers four doors: the sidebar
    /// button, the dashed card, `Ctrl+N` here and in the editor
    /// ([`crate::input::Action::NewDocument`]); see [`MastikApp::nav_project`] and
    /// [`MastikApp::open_document_project`].
    pub(crate) fn new_library_document(&mut self, project: Option<project::Project>) {
        if !self.library_writable() {
            return;
        }
        let root = self.library.root.clone();
        let mut doc = mastik_core::Document::new(self.session.ids.mint());
        match store::file_document(&root, project.as_ref(), "Untitled", &mut doc) {
            Ok(path) => {
                self.library.refresh();
                self.open_path(&path);
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Could not create the file: {e}"))
            }
        }
    }

    /// Refuse, out loud, to create anything while the base folder is missing.
    ///
    /// *New file*, *New project* and an import ask, as each ends in a `create_dir_all`
    /// that would put an empty folder where the offline library belongs
    /// (`library::state::Library::may_write`). A message, not a disabled button.
    pub(super) fn library_writable(&mut self) -> bool {
        if self.library.may_write() {
            return true;
        }
        self.session
            .fail("The library folder isn't available. Check the base folder in Settings.");
        false
    }

    /// The project in front of you, as the dashboard spells it: the nav being
    /// viewed. `None` (unfiled) for *Recent*, *All files*, *Starred* and the trash.
    ///
    /// `destination`, not `get`: the same gate as [`Self::new_file_into`], or the card
    /// and the act it fires disagree; an archived project answers *no project*.
    pub(crate) fn nav_project(&self) -> Option<project::Project> {
        match &self.dash.nav {
            Nav::Project(id) => self.library.projects.destination(id).cloned(),
            _ => None,
        }
    }

    /// The same rule as [`MastikApp::nav_project`], as the editor spells it: the open
    /// document's own project. Reading [`Nav`] from the editor would file into
    /// whichever nav the dashboard was left on. Neither reads `MastikApp::view`, which
    /// starts as [`crate::app::View::Editor`] under `MastikApp::headless`. `None` for
    /// a document not in the library — the never-filed starter the app opens on.
    pub(crate) fn open_document_project(&self) -> Option<project::Project> {
        self.session
            .path
            .as_deref()
            .and_then(|p| self.library.entry_at(p))
            .and_then(|e| self.library.project_of(e))
            .cloned()
    }

    /// An open document follows a library file that has just moved — its path and
    /// the metadata the move wrote to disk, together: re-pointing the path alone
    /// would let the next save write the old `meta.name` or `meta.project` back. A
    /// tab that only names the file follows by its path. A no-op when no tab holds it.
    fn open_document_follows(
        &mut self,
        was: &Path,
        now: PathBuf,
        patch: impl FnOnce(&mut mastik_core::meta::DocumentMeta),
    ) {
        for path in self.unloaded_paths() {
            if path == was {
                *path = now.clone();
            }
        }
        let Some(session) = self
            .open_sessions()
            .into_iter()
            .find(|s| s.path.as_deref() == Some(was))
        else {
            return;
        };
        session.path = Some(now);
        let mut meta = session.doc.meta().clone();
        patch(&mut meta);
        session.doc.set_meta(meta);
    }

    pub(crate) fn commit_rename(&mut self) {
        let Some((path, name, _)) = self.rename_entry.take() else {
            return;
        };
        let name = name.trim();
        if name.is_empty() {
            return;
        }
        let Some(entry) = self.library.entry_at(&path).cloned() else {
            return;
        };
        match store::rename(&self.library.root, &entry, name) {
            Ok(moved) => {
                self.open_document_follows(&path, moved, |m| m.name = Some(name.to_string()));
                self.library.refresh();
            }
            Err(e) => {
                let e = crate::private::io_error(&e);
                self.session.fail(format!("Rename failed: {e}"))
            }
        }
    }

    fn create_project(&mut self) {
        let Some(np) = self.dash.new_project.take() else {
            return;
        };
        let name = np.name.trim();
        if name.is_empty() {
            return;
        }
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        // After the `take` above, so a refusal closes the card.
        if !self.library_writable() {
            return;
        }
        let folder = np.folder.then(|| {
            let root = self.library.root.clone();
            naming::unique_stem(name, &|stem| root.join(stem).exists())
        });
        self.library.projects.projects.push(project::Project {
            id: ids::mint(),
            name: name.to_string(),
            color: project::PROJECT_COLORS[np.color.min(project::PROJECT_COLORS.len() - 1)].into(),
            folder,
            created: clock::now(),
            archived: false,
            description: None,
        });
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
    }

    /// Write the *Edit project* card back: the name, the colour, the archived
    /// flag, and the folder that follows the name.
    ///
    /// The folder moves before `projects.json` is written, and the stem recorded is
    /// the one the move produced (the slug may step around a collision). A failed
    /// rename is reported and the project keeps its folder; the name change stands.
    fn save_project(&mut self) {
        let Some(ep) = self.dash.edit_project.take() else {
            return;
        };
        let name = ep.name.trim().to_string();
        if name.is_empty() {
            return;
        }
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        let Some(before) = self.library.projects.get(&ep.id).cloned() else {
            return;
        };
        // Nothing edited, nothing written: a write rewrites `projects.json` and rescans.
        // The footer dims the button with the same `differs_from`; this also refuses
        // when Enter dismissed the card.
        if !ep.differs_from(&before) {
            return;
        }
        let root = self.library.root.clone();
        let folder = if before.name == name {
            before.folder.clone()
        } else {
            match project::rename_folder(&root, &before, &name) {
                Ok(f) => f,
                Err(e) => {
                    self.session
                        .fail(format!("The project's folder could not be renamed: {e}"));
                    before.folder.clone()
                }
            }
        };
        if let (Some(old), Some(new)) = (before.folder.as_deref(), folder.as_deref())
            && old != new
        {
            let (from, to) = (root.join(old), root.join(new));
            let rebase = |path: &mut PathBuf| {
                if let Ok(rest) = path.strip_prefix(&from) {
                    *path = to.join(rest);
                }
            };
            for session in self.open_sessions() {
                if let Some(path) = session.path.as_mut() {
                    rebase(path);
                }
            }
            for path in self.unloaded_paths() {
                rebase(path);
            }
        }
        if let Some(p) = self
            .library
            .projects
            .projects
            .iter_mut()
            .find(|p| p.id == ep.id)
        {
            p.name = name;
            p.description = ep.description();
            p.color = ep.color;
            p.archived = ep.archived;
            p.folder = folder;
        }
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        // A folder rename leaves every entry holding a stale path.
        self.library.refresh();
        self.forget_archived_filter(&ep.id, ep.archived);
    }

    /// Archive or unarchive a project without a card in the way.
    fn set_archived(&mut self, id: &str, archived: bool) {
        if !self.library.may_write_projects() {
            self.session
                .fail("projects.json could not be read — not overwriting it");
            return;
        }
        let Some(p) = self
            .library
            .projects
            .projects
            .iter_mut()
            .find(|p| p.id == id)
        else {
            return;
        };
        if p.archived == archived {
            return;
        }
        p.archived = archived;
        if !self.library.save_projects() {
            self.session.fail("Could not write projects.json");
        }
        self.library.reload_projects();
        self.forget_archived_filter(id, archived);
    }

    /// Drop the header's project filter when the project it names has just been
    /// archived: the dropdown lists only active projects and
    /// [`MastikApp::filter_applies`] may hide the control, so it could not be unset.
    fn forget_archived_filter(&mut self, id: &str, archived: bool) {
        if archived && self.dash.filter.as_deref() == Some(id) {
            self.dash.filter = None;
        }
    }

    // The `dashboard_*` preferences are written only by `apply_library_settings`.

    fn new_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        if self.dash.new_project.is_none() {
            return;
        }
        let mut cancel = false;
        let mut create = false;
        let modal = settings::card("new-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            // Zero, so every gap is written out (`settings::SECTION_AIR`).
            ui.spacing_mut().item_spacing.y = 0.0;
            if settings::modal_title(ui, "New project") {
                cancel = true;
            }
            let Some(np) = self.dash.new_project.as_mut() else {
                return;
            };

            ui.add_space(settings::TITLE_GAP);
            field_label(ui, "Project name");
            let field = ui::text_field(
                ui,
                egui::vec2(ui.available_width(), settings::FIELD_H),
                &mut np.name,
                "Your awesome project",
            );
            // Once, when the modal opens: a per-frame `request_focus` would keep the caret
            // from ever leaving. Not guarded on `Memory::focused()` being empty, as
            // something behind the backdrop may still hold the caret on the opening frame.
            if !np.name_focused {
                field.request_focus();
                np.name_focused = true;
            }

            ui.add_space(settings::ROW_GAP);
            field_label(ui, "Colour");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for (i, hex) in project::PROJECT_COLORS.iter().enumerate() {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                    ui.painter().circle_filled(rect.center(), 8.0, swatch(hex));
                    if np.color == i {
                        ui.painter().circle_stroke(
                            rect.center(),
                            10.0,
                            egui::Stroke::new(2.0, theme::color::text_a(140)),
                        );
                    }
                    if resp.clicked() {
                        np.color = i;
                    }
                }
            });

            ui.add_space(settings::ROW_GAP);
            if ui::switch_row(
                ui,
                "Add a matching folder on disk",
                np.folder,
                settings::SWITCH_H,
            )
            .clicked()
            {
                np.folder = !np.folder;
            }
            settings::caption(
                ui,
                "Files stay in the project either way — the folder is only for looking at.",
            );

            match settings::modal_footer(ui, "Create project", !np.name.trim().is_empty()) {
                Some(settings::Decision::Save) => create = true,
                Some(settings::Decision::Cancel) => cancel = true,
                None => {}
            }
        });
        // Escape and a backdrop click both cancel; `should_close` makes Escape answer
        // only the topmost modal. Read after the body, because it consumes the press.
        if modal.should_close() {
            cancel = true;
        }
        // Enter needs a name, as the disabled button does, or it would close the
        // card and silently drop the colour and folder chosen.
        if ui::card_enter(ctx)
            && self
                .dash
                .new_project
                .as_ref()
                .is_some_and(|np| !np.name.trim().is_empty())
        {
            create = true;
        }
        if cancel {
            self.dash.new_project = None;
        } else if create {
            *act = Some(Act::CreateProject);
        }
    }

    /// *Edit project* — the New project card with two rows swapped.
    ///
    /// Spelled out again rather than sharing [`MastikApp::new_project_modal`], which
    /// would branch on a flag three times. There is no *Create folder* row: the
    /// folder is decided at creation, and a rename takes it along
    /// (`library::project::rename_folder`).
    fn edit_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        if self.dash.edit_project.is_none() {
            return;
        }
        let mut cancel = false;
        let mut save = false;
        // The project as stored, cloned before the closure, which borrows `self` mutably.
        let stored = self
            .dash
            .edit_project
            .as_ref()
            .and_then(|ep| self.library.projects.get(&ep.id).cloned());
        let modal = settings::card("edit-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            ui.spacing_mut().item_spacing.y = 0.0;
            if settings::modal_title(ui, "Edit project") {
                cancel = true;
            }
            let Some(ep) = self.dash.edit_project.as_mut() else {
                return;
            };

            ui.add_space(settings::TITLE_GAP);
            field_label(ui, "Project name");
            let field = ui::text_field(
                ui,
                egui::vec2(ui.available_width(), settings::FIELD_H),
                &mut ep.name,
                "Your awesome project",
            );
            // The latch, for `NewProject::name_focused`'s reason.
            if !ep.name_focused {
                field.request_focus();
                ep.name_focused = true;
            }

            // One line, in *Edit project* only: *New project* keeps its three rows.
            ui.add_space(settings::ROW_GAP);
            field_label(ui, "Description");
            ui::text_field(
                ui,
                egui::vec2(ui.available_width(), settings::FIELD_H),
                &mut ep.description,
                "Optional",
            );
            if ep.description.chars().count() > project::DESCRIPTION_MAX {
                ep.description = ep
                    .description
                    .chars()
                    .take(project::DESCRIPTION_MAX)
                    .collect();
            }

            ui.add_space(settings::ROW_GAP);
            field_label(ui, "Colour");
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                for hex in project::PROJECT_COLORS {
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                    ui.painter().circle_filled(rect.center(), 8.0, swatch(hex));
                    // Matched on the value, not an index (see [`EditProject::color`]).
                    if ep.color.eq_ignore_ascii_case(hex) {
                        ui.painter().circle_stroke(
                            rect.center(),
                            10.0,
                            egui::Stroke::new(2.0, theme::color::text_a(140)),
                        );
                    }
                    if resp.clicked() {
                        ep.color = hex.to_string();
                    }
                }
            });

            ui.add_space(settings::ROW_GAP);
            if ui::switch_row(ui, "Archive project", ep.archived, settings::SWITCH_H).clicked() {
                ep.archived = !ep.archived;
            }
            settings::caption(
                ui,
                "Hidden from the sidebar and from every project list. Its files stay where they are.",
            );

            // Lit only when there is something to save; a vanished project dims it.
            let enabled = !ep.name.trim().is_empty()
                && stored
                    .as_ref()
                    .is_some_and(|before| ep.differs_from(before));
            match settings::modal_footer(ui, "Save changes", enabled) {
                Some(settings::Decision::Save) => save = true,
                Some(settings::Decision::Cancel) => cancel = true,
                None => {}
            }
        });
        if modal.should_close() {
            cancel = true;
        }
        // Enter needs a name, or it would close the card and silently drop the edits.
        if ui::card_enter(ctx)
            && self
                .dash
                .edit_project
                .as_ref()
                .is_some_and(|ep| !ep.name.trim().is_empty())
        {
            save = true;
        }
        if cancel {
            self.dash.edit_project = None;
        } else if save {
            *act = Some(Act::SaveProject);
        }
    }

    /// *Delete project* — and, more importantly, what happens to its files.
    ///
    /// A project has no trash: deleting one removes a row from `projects.json`, so
    /// this modal is the whole confirmation.
    fn delete_project_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(dp) = self.dash.deleting_project.as_ref() else {
            return;
        };
        let id = dp.id.clone();
        let Some(project) = self.library.projects.get(&id).cloned() else {
            // Vanished under us (another window or a synced `projects.json`).
            self.dash.deleting_project = None;
            return;
        };
        let count = self.library.file_count(&id);
        let shown = self.library.shown_project(&project);
        // `active`, for `move_modal`'s reason: an archived project is not a destination.
        let others: Vec<(String, String, String)> = self
            .library
            .projects
            .active()
            .filter(|p| p.id != id)
            .map(|p| (p.id.clone(), self.library.shown_project(p), p.color.clone()))
            .collect();
        let mut cancel = false;
        let mut confirm = false;

        let modal = settings::card("delete-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            if settings::modal_title(ui, "Delete project") {
                cancel = true;
            }
            settings::title_gap(ui);
            ui.label(
                egui::RichText::new(format!("“{shown}” can't be brought back."))
                    .size(ui::CONTROL_PT)
                    .color(theme::text::muted()),
            );
            let Some(dp) = self.dash.deleting_project.as_mut() else {
                return;
            };

            if count > 0 {
                ui.add_space(12.0);
                // The inverse of `keep_files` (see [`DeleteProject`]). The row does not say
                // the files go to the trash, which would soften the loudest control.
                if ui::switch_row(
                    ui,
                    &format!("Delete its {} too", ui::count(count, "file")),
                    !dp.keep_files,
                    settings::SWITCH_H,
                )
                .clicked()
                {
                    dp.keep_files = !dp.keep_files;
                }
                if dp.keep_files {
                    ui.add_space(8.0);
                    settings::choice_row(
                        ui,
                        "Otherwise move them to",
                        "transfer-to",
                        PICKER_W,
                        &dp.transfer_to
                            .as_ref()
                            .and_then(|t| others.iter().find(|(oid, ..)| oid == t))
                            .map(|(_, name, _)| name.clone())
                            .unwrap_or_else(|| "No project".into()),
                        |ui| {
                            ui.selectable_value(&mut dp.transfer_to, None, "No project");
                            for (oid, name, _) in &others {
                                ui.selectable_value(&mut dp.transfer_to, Some(oid.clone()), name);
                            }
                        },
                    );
                }
            } else {
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new("It has no files in it.")
                        .size(ui::SMALL_PT)
                        .color(theme::text::faint()),
                );
            }

            // The folder is kept and the card does not say so: a confirmation spends
            // its words on what it destroys (see `library::project`).

            match settings::danger_footer(ui, "Delete project") {
                Some(settings::Decision::Save) => confirm = true,
                Some(settings::Decision::Cancel) => cancel = true,
                None => {}
            }
        });

        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            cancel = true;
        }
        if cancel {
            self.dash.deleting_project = None;
        } else if confirm {
            let dp = self
                .dash
                .deleting_project
                .as_ref()
                .expect("checked at the top");
            *act = Some(Act::DeleteProject {
                id: dp.id.clone(),
                transfer_to: dp.transfer_to.clone(),
                keep_files: dp.keep_files,
            });
        }
    }

    /// *Move to project* — the projects plus *No project*, a modal rather than a submenu.
    fn move_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(path) = self.dash.moving.clone() else {
            return;
        };
        let current = self
            .library
            .entry_at(&path)
            .and_then(|e| e.meta.project.clone());
        let name = self
            .library
            .entry_at(&path)
            .map(|e| self.library.shown_entry(e))
            .unwrap_or_default();
        // Archived projects are not destinations, except the one this document is
        // already in, or the sheet would show it as unfiled.
        let mut projects: Vec<project::Project> = self.library.projects.active().cloned().collect();
        if let Some(home) = current
            .as_deref()
            .and_then(|id| self.library.projects.get(id))
            && home.archived
        {
            projects.push(home.clone());
        }
        // Copies, read only for their rows: named as drawn.
        for p in &mut projects {
            p.name = self.library.shown_project(p);
        }
        let mut chosen: Option<Option<String>> = None;
        let mut cancel = false;
        let modal = settings::card("move-to-project", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            if settings::modal_title_noted(ui, "Move to project", Some(&format!("“{name}”"))) {
                cancel = true;
            }
            settings::title_gap(ui);
            egui::ScrollArea::vertical()
                .max_height(240.0)
                .show(ui, |ui| {
                    let row =
                        |ui: &mut egui::Ui, label: &str, dot: Option<&str>, id: Option<String>| {
                            let selected = current == id;
                            let (rect, resp) = ui.allocate_exact_size(
                                egui::vec2(ui.available_width(), NAV_H),
                                egui::Sense::click(),
                            );
                            let p = ui.painter();
                            ui::list_row_ground(p, rect, selected, resp.hovered());
                            if let Some(hex) = dot {
                                p.circle_filled(
                                    egui::pos2(rect.left() + 14.0, rect.center().y),
                                    4.0,
                                    swatch(hex),
                                );
                            }
                            let check = egui::pos2(rect.right() - 12.0, rect.center().y);
                            let check_w = ui::CONTROL_GLYPH_PT;
                            if selected {
                                p.text(
                                    check,
                                    egui::Align2::RIGHT_CENTER,
                                    icon::CHECK,
                                    theme::icon_font(ui::CONTROL_GLYPH_PT),
                                    color::accent(),
                                );
                            }
                            // Short of the check, so a long name never runs under it.
                            let x = rect.left() + 28.0;
                            let font = egui::FontId::proportional(ui::CONTROL_PT);
                            let ink = theme::text::strong();
                            let room = check.x - check_w - 8.0 - x;
                            let (name, cut) = ui::cut_line(p, label, font, ink, room);
                            let at = egui::pos2(x, rect.center().y - name.size().y / 2.0);
                            p.galley(at, name, ink);
                            ui::say_whole_if_cut(resp, cut, label).clicked()
                        };
                    if row(ui, "No project", None, None) {
                        chosen = Some(None);
                    }
                    for p in &projects {
                        if row(ui, &p.name, Some(&p.color), Some(p.id.clone())) {
                            chosen = Some(Some(p.id.clone()));
                        }
                    }
                });
            if settings::cancel_footer(ui) {
                cancel = true;
            }
        });
        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            cancel = true;
        }
        if cancel {
            self.dash.moving = None;
        } else if let Some(target) = chosen {
            // Clicking the project it is already in still moves it, a no-op in
            // `store::move_to_project`.
            *act = Some(Act::MoveTo(path, target));
        }
    }

    /// The library's own Settings — storage, and how the dashboard opens.
    ///
    /// A draft that applies on Save: a base folder plus *Move my files there* is an
    /// operation on every document, which must not start while the path is half
    /// typed. Built from the editor's Settings kit ([`settings::card_modal`],
    /// [`settings::section`], [`settings::modal_footer`]).
    fn library_settings_modal(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.library_settings.clone() else {
            return;
        };
        let saved = LibrarySettings::from_prefs(&self.prefs, &self.library.root);
        let mut decision: Option<settings::Decision> = None;
        let mut retry = false;
        // The editor's right-click cancel does not run behind the library, so the card
        // answers its own: a scrubbed number goes back to where the scrub began, and
        // the drag ends so the held button scrubs no further.
        if ctx.input(|i| i.pointer.button_pressed(egui::PointerButton::Secondary))
            && let Some(n) = self.in_flight.library_scrub.take()
        {
            d.restore(n);
            ctx.stop_dragging();
        }
        let before = d.numbers();

        let modal = settings::movable_card("library-settings", ctx, |ui| {
            // The editor's Settings width, so the rows' value column is the same one.
            ui.set_width(ui::menu_inner_w(settings::SETTINGS_W, settings::PAD));
            // Zero, so every vertical gap is written out (`settings::SECTION_AIR`).
            ui.spacing_mut().item_spacing.y = 0.0;

            if settings::modal_title(ui, "Settings") {
                decision = Some(settings::Decision::Cancel);
            }

            settings::theme_section(ui, &mut d.theme);
            let rows = self.library_rows(ui, &mut d);
            retry = rows.retry;
            if rows.scrubbing && self.in_flight.library_scrub.is_none() {
                self.in_flight.library_scrub = Some(before);
            }

            if let Some(x) = settings::modal_footer(ui, "Save changes", d != saved) {
                decision = Some(x);
            }
        });
        // A release ends the scrub, and a cancel's hold on the press; nothing runs
        // `end_released_gestures` here.
        if ctx.input(|i| !i.pointer.any_down()) {
            self.in_flight.library_scrub = None;
            self.gesture_cancelled = false;
        }

        // The backdrop and Escape both cancel; read after the body, which they consume.
        if modal.should_close() {
            decision = Some(settings::Decision::Cancel);
        }

        match decision {
            Some(settings::Decision::Cancel) => {
                self.library_settings = None;
                self.in_flight.library_scrub = None;
            }
            Some(settings::Decision::Save) => {
                self.library_settings = Some(d);
                self.in_flight.library_scrub = None;
                self.apply_library_settings();
            }
            // Still open: keep whatever was typed into it this frame.
            None => self.library_settings = Some(d),
        }
        // After the match, so a retry cannot race a Save that re-points the library.
        // Cancel leaves the report standing.
        if retry {
            self.retry_migration();
        }
    }

    /// The library's rows, below the theme: storage, how the dashboard opens, and
    /// what launch reopens. Shared by the dashboard's card and the editor Settings'
    /// *Library* tab, both `settings::SETTINGS_W` wide, and built from the editor
    /// Settings' rows ([`settings::labelled_row`], [`settings::whole_row`],
    /// [`settings::choice_row`]) so every control sits in its value column.
    pub(crate) fn library_rows(&self, ui: &mut egui::Ui, d: &mut LibrarySettings) -> LibraryRows {
        let resolved_now = self.library.root.display().to_string();
        let stranded = &self.stranded;
        let mut retry = false;
        let mut scrubbing = false;
        let col = settings::PREF_CONTROL_W;
        {
            settings::section(ui, "Storage");
            // The open button against the margin and the path beside it, inside the
            // value column, as a colour row's reset and swatch are. Disabled while the
            // typed path is no folder.
            let open_dir = PathBuf::from(d.base_folder.trim());
            let can_open = !d.base_folder.trim().is_empty() && open_dir.is_dir();
            settings::labelled_row(ui, "Base folder", |ui| {
                if ui::field_button(
                    ui,
                    icon::FOLDER_OPEN,
                    settings::FIELD_H,
                    FieldButton::enabled_if(can_open),
                )
                .on_hover_text(match can_open {
                    true => "Open the library folder",
                    false => "No folder at this path",
                })
                .clicked()
                    && can_open
                {
                    crate::panels::show_in_file_browser(&open_dir);
                }
                let w = col - settings::FIELD_H - settings::COL_GAP;
                ui::text_field(
                    ui,
                    egui::vec2(w, settings::FIELD_H),
                    &mut d.base_folder,
                    &resolved_now,
                )
                .on_hover_text("Where the library keeps its documents");
            });
            // The migrate switch exists only once the path has changed; its caption
            // changes with it so *off* is stated.
            if d.base_folder.trim() != resolved_now && !d.base_folder.trim().is_empty() {
                ui.add_space(settings::ROW_GAP);
                if ui::switch_row(
                    ui,
                    "Move my existing files there",
                    d.migrate,
                    settings::SWITCH_H,
                )
                .clicked()
                {
                    d.migrate = !d.migrate;
                }
                settings::caption(
                    ui,
                    if d.migrate {
                        "Documents, version history, the trash and the project list \
                         all move. Nothing is overwritten."
                    } else {
                        "Your files stay where they are; the new folder starts empty."
                    },
                );
            }

            // What the last migration left behind: named files and the folder, which a
            // status line cannot hold. Below the switch, which is about the next move.
            if let Some(report) = stranded {
                ui.add_space(settings::ROW_GAP);
                settings::warn_caption(
                    ui,
                    &match report.failed.len() {
                        1 => "1 file could not be moved and is still in:".to_string(),
                        n => format!("{n} files could not be moved and are still in:"),
                    },
                );
                settings::caption(ui, &report.from.display().to_string());
                // Capped ([`STRANDED_ROWS`]) and the remainder counted, not scrolled.
                for (i, path) in report.failed.iter().take(STRANDED_ROWS).enumerate() {
                    let name = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| path.display().to_string());
                    let name = crate::private::document(&name, i);
                    settings::caption(ui, &format!("• {name}"));
                }
                if let Some(rest) = report.failed.len().checked_sub(STRANDED_ROWS)
                    && rest > 0
                {
                    settings::caption(ui, &format!("…and {rest} more"));
                }
                ui.add_space(settings::ROW_GAP);
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        retry = settings::text_button(ui, "Try again", FieldButton::Off)
                            .on_hover_text("Move what is left of the old library across")
                            .clicked();
                    });
                });
            }

            ui.add_space(settings::ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Autosave",
                "sec",
                "How often an open document saves itself; 0 turns autosave off",
                &mut d.autosave_secs,
                3600,
            );
            // Zero is a real setting in all three fields and means something alarming,
            // so it is said out loud, under its own field.
            if d.autosave_secs == 0 {
                settings::warn_caption(ui, "Autosave is off.");
            }
            ui.add_space(settings::ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Trash",
                "days",
                "How long a deleted file stays in the trash; 0 deletes it straight away",
                &mut d.trash_keep_days,
                365,
            );
            if d.trash_keep_days == 0 {
                settings::warn_caption(ui, "Deleted files are removed straight away.");
            }

            ui.add_space(settings::ROW_GAP);
            if ui::switch_row(
                ui,
                "Keep version history",
                d.version_history,
                settings::SWITCH_H,
            )
            .on_hover_text(crate::input::keys(
                "Ctrl+S pins a version you can go back to",
            ))
            .clicked()
            {
                d.version_history = !d.version_history;
            }
            ui.add_space(settings::ROW_GAP);
            scrubbing |= whole_count(
                ui,
                "Undo history",
                "steps",
                "How many undo steps a closed document keeps",
                &mut d.history_size,
                1000,
            );
            if d.history_size == 0 {
                settings::warn_caption(ui, "Undo history is cleared when a document is closed.");
            }

            settings::section(ui, "Library");
            settings::choice_row(
                ui,
                "Default page on open",
                "default-page",
                col,
                d.default_page.label(),
                |ui| {
                    // Only the three that always exist: not *Trash*, a project (it can be
                    // deleted between launches, `Nav::from_id`) or *Kits*.
                    for nav in [Nav::Recent, Nav::All, Nav::Starred] {
                        let label = nav.label();
                        ui.selectable_value(&mut d.default_page, nav, label);
                    }
                },
            );
            ui.add_space(settings::ROW_GAP);
            settings::choice_row(
                ui,
                "Default view on open",
                "default-view",
                col,
                if d.default_list_view { "List" } else { "Grid" },
                |ui| {
                    ui.selectable_value(&mut d.default_list_view, false, "Grid");
                    ui.selectable_value(&mut d.default_list_view, true, "List");
                },
            );
            ui.add_space(settings::ROW_GAP);
            settings::choice_row(
                ui,
                "Default sort",
                "default-sort",
                col,
                d.default_sort.label(),
                |ui| {
                    for s in Sort::ALL {
                        ui.selectable_value(&mut d.default_sort, s, s.label());
                    }
                },
            );

            // Not *General*: in the editor this sits on the *Library* tab, beside a
            // *General* tab.
            settings::section(ui, "Launch");
            if ui::switch_row(
                ui,
                "Reopen the last file on launch",
                d.reopen_last,
                settings::SWITCH_H,
            )
            .clicked()
            {
                d.reopen_last = !d.reopen_last;
            }
        }
        LibraryRows { retry, scrubbing }
    }

    /// Re-point the open document, and *reopen last*, at where a migration put them.
    ///
    /// Without this `session.path` still names the abandoned folder and the next
    /// save forks the document under one `meta.id`. The path is looked up in the
    /// map, not re-joined under the new root, as `relocate` renames into a
    /// collision. `prefs.last_document` travels with it. Shared by the retry.
    fn follow_moved_documents(&mut self, moved: &crate::library::relocate::Moved) {
        let follow = |path: &mut PathBuf| {
            if let Some(now) = moved.destination_of(path) {
                *path = now.to_path_buf();
            }
        };
        for session in self.open_sessions() {
            if let Some(path) = session.path.as_mut() {
                follow(path);
            }
        }
        for path in self.unloaded_paths() {
            follow(path);
        }
        if let Some(path) = self.prefs.last_document.as_mut() {
            follow(path);
        }
    }

    /// Run the stranded half of the last migration again.
    ///
    /// Not idempotent and need not be: a successful move deletes its source, so the
    /// walk meets only what was left behind. It owes `follow_moved_documents`, a
    /// `refresh` and the same `disk_settle` as the first run.
    ///
    /// Three refusals, each keeping the report: the report is answerable only against
    /// the library it was made for; an unreachable old folder is not an empty one
    /// (`relocate` says "Nothing to move" for a missing source); and an unreachable
    /// library folder would make `relocate` record the root itself as the one
    /// failure and resurrect an offline library (`Library::may_write`).
    pub(crate) fn retry_migration(&mut self) {
        let Some(stranded) = self.stranded.clone() else {
            return;
        };
        if stranded.to != self.library.root {
            self.session.fail(format!(
                "That list is from a move into {}, which is not the library folder any more — \
                 nothing was moved.",
                stranded.to.display()
            ));
            return;
        }
        if !crate::library::scan::readable(&stranded.from) {
            self.session.fail(format!(
                "Could not reach {} — nothing was moved, and the list is kept.",
                stranded.from.display()
            ));
            return;
        }
        if !crate::library::scan::readable(&self.library.root) {
            self.session.fail(format!(
                "Could not reach the library folder {} — nothing was moved, and the list is kept.",
                self.library.root.display()
            ));
            return;
        }
        self.disk_settle();
        let moved = crate::library::relocate::relocate(&stranded.from, &stranded.to);
        self.follow_moved_documents(&moved);
        self.session.info(moved.summary());
        self.stranded = (!moved.failed.is_empty()).then(|| Stranded {
            failed: moved.failed.clone(),
            ..stranded
        });
        self.library.refresh();
        self.prefs.save();
    }

    /// Write the settings draft into preferences, moving the library if asked.
    pub(crate) fn apply_library_settings(&mut self) {
        let Some(d) = self.library_settings.take() else {
            return;
        };
        self.prefs.theme = d.theme;
        self.prefs.autosave_secs = d.autosave_secs;
        self.prefs.trash_keep_days = d.trash_keep_days;
        self.prefs.version_history = d.version_history;
        self.prefs.history_size = d.history_size;
        self.prefs.dashboard_page = d.default_page.id().to_string();
        self.prefs.dashboard_list_view = d.default_list_view;
        self.prefs.dashboard_sort = d.default_sort.id().to_string();
        self.prefs.reopen_last = d.reopen_last;

        let typed = d.base_folder.trim();
        let requested = if typed.is_empty() {
            None
        } else {
            Some(PathBuf::from(typed))
        };
        let new_root =
            crate::library::root(requested.as_deref()).unwrap_or_else(|| self.library.root.clone());
        // The folder is made first and its failure refuses the change: a path naming an
        // existing file must be adopted neither by the migration nor by `prefs.base_folder`.
        let creatable = new_root == self.library.root || std::fs::create_dir_all(&new_root).is_ok();
        if !creatable {
            // Only the base folder is refused; the other settings were applied above.
            self.session.fail(format!(
                "Could not use {} as the library folder — it is a file, or could not be created. \
                 The library folder is unchanged.",
                new_root.display()
            ));
        } else if new_root != self.library.root {
            let old_root = self.library.root.clone();
            self.prefs.base_folder = requested;
            // `clear` ends the cover renderer, a second worker aimed at the old root, so
            // it runs before the migration and cancels rather than waits: a job queued
            // before the move would cache `Unreadable` for a healthy moved document.
            self.covers.clear();
            self.index.clear();
            if d.migrate {
                // Drain the snapshot writer first: `relocate` carries `.recovery/` across,
                // and a write in flight to the old root would be copied then deleted.
                self.disk_settle();
                let moved = crate::library::relocate::relocate(&old_root, &new_root);
                self.follow_moved_documents(&moved);
                self.session.info(moved.summary());
                // Kept as a list, which the status line cannot hold; assigned both ways
                // so a clean migration clears a previous report.
                self.stranded = (!moved.failed.is_empty()).then(|| Stranded {
                    from: old_root.clone(),
                    to: new_root.clone(),
                    failed: moved.failed.clone(),
                });
            } else {
                // A change that does not migrate clears the report too, or *Try again*
                // would relocate into a folder that is no longer the library.
                self.stranded = None;
            }
            // The folder is created because `Library::root_unavailable` is "could not be
            // listed and this machine has documents recorded", so a new root that does
            // not exist yet would be a library the app refuses to write into.
            //
            // Re-opened rather than refreshed: `Library` caches its root. The per-machine
            // index is handed across, bar the exceptions `Library::open_with_index` names.
            let local = std::mem::take(&mut self.library.local);
            self.library = crate::library::state::Library::open_with_index(new_root, local);
            // A nav naming a project of the old library names nothing in the new one.
            self.dash.go_to(Nav::from_id(&self.prefs.dashboard_page));
        }
        self.prefs.save();
        // The retention window may have just shrunk; sweeping applies it now.
        crate::library::store::purge_trash(&self.library.root, self.prefs.trash_keep_days);
        self.library.refresh_trash();
    }

    fn delete_modal(&mut self, ctx: &egui::Context, act: &mut Option<Act>) {
        let Some(path) = self.dash.deleting.clone() else {
            return;
        };
        // In the trash the fallback is the only branch: `entry_at` searches the library,
        // and re-reading `.trash` is not allowed inside a layout.
        let name = self
            .library
            .entry_at(&path)
            .map(|e| self.library.shown_entry(e))
            .or_else(|| {
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .map(|stem| crate::library::scan::display_name(&Default::default(), stem))
                    .map(|name| crate::private::document(&name, 0).into_owned())
            })
            .unwrap_or_else(|| "this file".into());
        let mut decision: Option<bool> = None;
        // In the trash `Act::Trash` deletes outright, so the copy must not say "moves to Trash".
        let purge = self.dash.nav == Nav::Trash;
        let modal = settings::card("delete-file", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            if settings::modal_title(
                ui,
                if purge {
                    "Delete permanently"
                } else {
                    "Delete file"
                },
            ) {
                decision = Some(false);
            }
            settings::title_gap(ui);
            ui.label(
                egui::RichText::new(if purge {
                    format!("“{name}” is deleted for good. This cannot be undone.")
                } else {
                    format!("“{name}” moves to Trash.")
                })
                .size(ui::CONTROL_PT)
                .color(theme::text::muted()),
            );
            match settings::danger_footer(ui, "Delete") {
                Some(settings::Decision::Save) => decision = Some(true),
                Some(settings::Decision::Cancel) => decision = Some(false),
                None => {}
            }
        });
        // Escape and the backdrop, both Cancel — see `new_project_modal`.
        if modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => *act = Some(Act::Trash(path)),
            Some(false) => self.dash.deleting = None,
            None => {}
        }
    }

    /// The card for a document whose file is gone: it says so, and however it is
    /// closed the library is read again, which drops the document's card.
    fn missing_modal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.dash.missing.as_ref() else {
            return;
        };
        let name = self
            .library
            .entry_at(path)
            .map(|e| self.library.shown_entry(e))
            .unwrap_or_else(|| "This document".into());
        let mut done = false;
        let modal = settings::card("missing-file", ctx, |ui| {
            ui.set_width(ui::menu_inner_w(settings::CARD_W, settings::PAD));
            done |= settings::modal_title(ui, "File not found");
            settings::title_gap(ui);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "“{name}” is no longer on disk, so it is removed from the library."
                    ))
                    .size(ui::CONTROL_PT)
                    .color(theme::text::muted()),
                )
                .wrap(),
            );
            done |= settings::footer_buttons(ui, &[("Close", FieldButton::Primary)]).is_some();
        });
        if done || modal.should_close() || ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.dash.missing = None;
            self.library.refresh();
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
fn arrow_target(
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

/// The small grey word above a field — *Project name*, *Base folder*, *Autosave*.
///
/// A caption over the field, unlike the nudge pair, whose two-character labels fit a
/// [`ui::value_field`] prefix. Allocated at exactly the galley's height for
/// `settings::section`'s reason: a `ui.horizontal` would add `interact_size.y` slack.
pub(super) fn field_label(ui: &mut egui::Ui, text: &str) {
    ui.allocate_ui_with_layout(
        egui::vec2(ui.available_width(), FIELD_LABEL_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.label(
                egui::RichText::new(text)
                    .size(settings::CAPTION_PT)
                    .color(theme::text::dim()),
            );
        },
    );
    ui.add_space(FIELD_LABEL_GAP);
}

/// A [`settings::whole_row`] holding a count — seconds of autosave, days of trash,
/// undo steps — from 0, which means *off*, to `max`, at the usual scrub rate for a
/// long range. Returns whether it is being scrubbed.
fn whole_count(
    ui: &mut egui::Ui,
    label: &str,
    unit: &'static str,
    tooltip: &str,
    value: &mut u64,
    max: u64,
) -> bool {
    let mut v = *value as f64;
    let scrubbing = settings::whole_row(ui, label, unit, tooltip, &mut v, (0.0, max as f64), 0.5);
    *value = v as u64;
    scrubbing
}

/// A section heading in the sidebar and over the *Recent* grids: an eyebrow.
fn section_label(ui: &mut egui::Ui, text: &str) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::empty());
    ui::paint_eyebrow(
        ui.painter(),
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
    );
}

/// A library card's ground and hairline, the file, project and continue cards
/// alike: the full accent for the keyboard's cursor (`picked`), the muted
/// `accent_700()` under the pointer (`lit`), since the two can coexist.
fn card_ground(p: &egui::Painter, rect: egui::Rect, picked: bool, lit: bool) {
    let corner = egui::CornerRadius::same(9);
    p.rect_filled(rect, corner, color::card());
    let ink = match (picked, lit) {
        (true, _) => color::accent(),
        (false, true) => color::accent_700(),
        (false, false) => color::card_border(),
    };
    p.rect_stroke(
        rect,
        corner,
        egui::Stroke::new(1.0, ink),
        egui::StrokeKind::Inside,
    );
}

/// A cover drawn into `plate` less `inset` all round, centred: fitted, never
/// filled, since bleeding to the edges would show square corners over a rounded
/// plate, and never scaled up past its own pixels.
fn fit_cover(p: &egui::Painter, texture: &egui::TextureHandle, plate: egui::Rect, inset: f32) {
    let size = texture.resolution_vec2();
    let room = plate.shrink(inset);
    let scale = (room.width() / size.x).min(room.height() / size.y).min(1.0);
    p.image(
        texture.id(),
        egui::Rect::from_center_size(room.center(), size * scale),
        egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)),
        egui::Color32::WHITE,
    );
}

/// The bar under a card's cover while the pointer steps it through its pages:
/// one segment per page across the cover's foot, the one showing in the accent.
fn page_bar(p: &egui::Painter, thumb: egui::Rect, pages: usize, on: usize) {
    const INSET: f32 = 10.0;
    const GAP: f32 = 3.0;
    const H: f32 = 3.0;
    let span = thumb.width() - INSET * 2.0;
    let seg = (span - GAP * (pages as f32 - 1.0)) / pages as f32;
    for i in 0..pages {
        let x = thumb.left() + INSET + i as f32 * (seg + GAP);
        let r =
            egui::Rect::from_min_size(egui::pos2(x, thumb.bottom() - 8.0 - H), egui::vec2(seg, H));
        let ink = match i == on {
            true => color::accent(),
            false => theme::color::text_a(60),
        };
        p.rect_filled(r, egui::CornerRadius::same(2), ink);
    }
}

/// The air a [`day_label`] adds above itself, past the gap the rows before it
/// end in, so a heading reads as starting a group rather than ending the last.
const DAY_LABEL_TOP: f32 = 5.0;

/// A day heading over a date sort's group: a [`section_label`]'s eyebrow, and
/// beside *Today* and *Yesterday* their date, dim, as the version history's day
/// headings carry it. It keeps [`DAY_LABEL_TOP`] clear above itself, in the grid
/// and the list alike.
fn day_label(ui: &mut egui::Ui, bucket: clock::DayBucket) {
    ui.add_space(DAY_LABEL_TOP);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::empty());
    let p = ui.painter();
    let head = ui::paint_eyebrow(
        p,
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        bucket.label(),
    );
    if let Some(date) = bucket.date(clock::local_day(clock::now())) {
        p.text(
            egui::pos2(head.right() + 7.0, rect.center().y),
            egui::Align2::LEFT_CENTER,
            date,
            egui::FontId::proportional(ui::CAPTION_PT),
            theme::text::faint(),
        );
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

/// The circumradius of the star a starred card wears.
const STAR_R: f32 = 7.5;
/// How far in the valleys between a star's arms sit, as a fraction of [`STAR_R`];
/// near 0.35 the arms are needles, past 0.6 the shape is a pentagon with dents.
const STAR_INNER: f32 = 0.5;
/// The fillet at every corner, as a fraction of [`STAR_R`]; see [`star_shape`].
const STAR_ROUND: f32 = 0.16;

/// The *New file in {project}* card's corner radius, shared by the fill and the
/// dashed outline so the ground does not curve away under a square outline.
const GHOST_R: f32 = 9.0;

/// Where each of a project mosaic's `n` cells goes inside `rect`.
///
/// The first cell takes a column at full height; the rest fill the following
/// columns two at a time, top then bottom; a column holding only one cell runs full
/// height. All columns are equal width.
fn mosaic_cells(n: usize, rect: egui::Rect) -> Vec<egui::Rect> {
    if n == 0 {
        return Vec::new();
    }
    let cols = 1 + (n - 1).div_ceil(2);
    let cell_w = (rect.width() - MOSAIC_GAP * (cols - 1) as f32) / cols as f32;
    let half_h = (rect.height() - MOSAIC_GAP) / 2.0;
    (0..n)
        .map(|i| {
            let col = if i == 0 { 0 } else { 1 + (i - 1) / 2 };
            // The lower cell of column `col` is index `2 * col`; if the list stops
            // short of it, that column's one cell takes the whole height.
            let alone = col == 0 || 2 * col >= n;
            let lower = i > 0 && (i - 1) % 2 == 1;
            let (y, h) = match (alone, lower) {
                (true, _) => (rect.top(), rect.height()),
                (false, true) => (rect.top() + half_h + MOSAIC_GAP, half_h),
                (false, false) => (rect.top(), half_h),
            };
            egui::Rect::from_min_size(
                egui::pos2(rect.left() + col as f32 * (cell_w + MOSAIC_GAP), y),
                egui::vec2(cell_w, h),
            )
        })
        .collect()
}

/// The outline of a rounded rectangle as a closed polyline, for dashing along.
///
/// `per_corner` is how many segments each quarter-turn is sampled at; the first point
/// is repeated at the end to close it. `Shape::dashed_line` carries its dash phase
/// across the whole polyline, which this relies on.
fn rounded_rect_path(rect: egui::Rect, r: f32, per_corner: usize) -> Vec<egui::Pos2> {
    use std::f32::consts::{FRAC_PI_2, PI};
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut pts = Vec::with_capacity(per_corner * 4 + 6);
    // Clockwise from just past the top-left corner so the dash phase never doubles back.
    pts.push(rect.left_top() + egui::vec2(r, 0.0));
    for (centre, from) in [
        (rect.right_top() + egui::vec2(-r, r), -FRAC_PI_2),
        (rect.right_bottom() + egui::vec2(-r, -r), 0.0),
        (rect.left_bottom() + egui::vec2(r, -r), FRAC_PI_2),
        (rect.left_top() + egui::vec2(r, r), PI),
    ] {
        for i in 0..=per_corner {
            let a = from + FRAC_PI_2 * i as f32 / per_corner as f32;
            pts.push(centre + egui::vec2(a.cos(), a.sin()) * r);
        }
    }
    pts.push(pts[0]);
    pts
}

/// A filled five-pointed star, as a polygon.
///
/// Drawn because the icon font has no filled star; a `star-fill` glyph would
/// replace it. [`STAR_INNER`] sets the arm fatness and
/// [`STAR_ROUND`] fillets every vertex so no needle remains at 15pt.
fn star_shape(centre: egui::Pos2, r: f32, fill: egui::Color32) -> egui::Shape {
    const POINTS: usize = 5;
    let corner = |i: usize| {
        let radius = if i.is_multiple_of(2) {
            r
        } else {
            r * STAR_INNER
        };
        // Half a step per vertex, starting at −90° so a point is at the top.
        let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / POINTS as f32;
        centre + egui::vec2(a.cos(), a.sin()) * radius
    };
    let n = POINTS * 2;
    let mut pts = Vec::with_capacity(n * 4);
    for i in 0..n {
        let (prev, here, next) = (corner((i + n - 1) % n), corner(i), corner((i + 1) % n));
        // The fillet is capped at half the shorter edge, or the outline crosses itself.
        let (a, b) = (prev - here, next - here);
        let cut = (r * STAR_ROUND).min(a.length() / 2.0).min(b.length() / 2.0);
        let (from, to) = (here + a.normalized() * cut, here + b.normalized() * cut);
        // Three points along a quadratic through the corner; the mid one avoids a bevel.
        for t in [0.0, 0.5, 1.0] {
            let u = 1.0 - t;
            pts.push(
                ((from.to_vec2() * u + here.to_vec2() * t) * u
                    + (here.to_vec2() * u + to.to_vec2() * t) * t)
                    .to_pos2(),
            );
        }
    }
    // Not convex, but star-shaped about its centre, which is all the triangle fan needs.
    egui::Shape::convex_polygon(pts, fill, egui::Stroke::NONE)
}

/// *Delete project* — an icon button; its click removes something with no trash.
///
/// The tooltip is attached here so a caller cannot drop it: it is the only thing
/// saying *project* rather than *file*. An ordinary [`FieldButton::Off`] face: the
/// click only opens the confirm card, whose footer carries the danger.
fn delete_project_button(ui: &mut egui::Ui) -> egui::Response {
    ui::field_button_sized(
        ui,
        icon::TRASH,
        egui::vec2(DELETE_W, HEADER_CONTROL_H),
        FieldButton::Off,
    )
    .on_hover_text("Delete project")
}

/// The pill a [`Mark`] wears on a card or row, drawn rather than a tooltip so it is
/// visible while scanning. Returns the rect it took, for laying the row out after it.
fn mark_chip(ui: &egui::Ui, at: egui::Pos2, align: egui::Align2, mark: Mark) -> egui::Rect {
    let rect = align.anchor_size(at, mark_chip_size(ui, mark));
    let color = theme::color::on_scrim(|| mark.color());
    let p = ui.painter();
    // The black pass first: over arbitrary artwork a translucent tint alone could vanish.
    p.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        egui::Color32::from_black_alpha(150),
    );
    p.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        color.gamma_multiply(0.26),
    );
    p.text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        mark.label(),
        egui::FontId::proportional(MARK_PT),
        color,
    );
    rect
}

/// Whether a library file is a kit that is sharing — the *Kits* filter's and the
/// file menu's question. A mark that stopped sharing is not one, nor is
/// a conflict copy unless it is the kit's only file left.
fn is_kit(lib: &crate::library::state::Library, entry: &Entry) -> bool {
    marks_kit(entry) && stands_for_its_kit(lib, entry)
}

/// Whether `entry` is the file that stands for the kit id it carries —
/// `kits::index::kit_file`'s answer, the picker's. A file with no kit mark stands
/// for none and may become one, unless it is a conflict copy.
fn stands_for_its_kit(lib: &crate::library::state::Library, entry: &Entry) -> bool {
    let (Some(id), Some(_)) = (entry.meta.id.as_deref(), entry.meta.kit.as_ref()) else {
        return lib.conflict(entry).is_none();
    };
    crate::kits::index::kit_file(lib, id).is_some_and(|k| k.path == entry.path)
}

/// Whether a file carries a sharing kit mark — the card's *Kit* chip, which a
/// conflict copy of a kit wears beside its conflict mark.
fn marks_kit(entry: &Entry) -> bool {
    entry
        .meta
        .kit
        .as_ref()
        .is_some_and(mastik_core::meta::KitMark::is_shared)
}

/// The *Kit* chip on a card's cover, its bottom-left at `at`: the package glyph and
/// the word. Returns its rect. A dark pass sits under the ground, for [`mark_chip`]'s
/// reason.
fn kit_chip(ui: &egui::Ui, at: egui::Pos2) -> egui::Rect {
    const H: f32 = 20.0;
    const PAD: f32 = 7.0;
    const GAP: f32 = 5.0;
    const GLYPH: f32 = 11.0;
    let ink = theme::color::on_scrim(|| theme::color::text_a(179)); // text-ink: on the cover scrim
    let word = ui.ctx().fonts_mut(|f| {
        f.layout_no_wrap(
            "Kit".into(),
            egui::FontId::proportional(ui::CAPTION_PT),
            ink,
        )
    });
    let w = PAD + GLYPH + GAP + word.size().x + PAD;
    let rect = egui::Align2::LEFT_BOTTOM.anchor_size(at, egui::vec2(w, H));
    let p = ui.painter();
    let r = egui::CornerRadius::same(5);
    p.rect_filled(rect, r, egui::Color32::from_black_alpha(150));
    p.rect_filled(rect, r, theme::color::on_scrim(|| theme::color::text_a(20)));
    p.text(
        egui::pos2(rect.left() + PAD + GLYPH / 2.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        icon::PACKAGE,
        theme::icon_font(GLYPH),
        ink,
    );
    p.galley(
        egui::pos2(
            rect.left() + PAD + GLYPH + GAP,
            rect.center().y - word.size().y / 2.0,
        ),
        word,
        ink,
    );
    rect
}

/// The chip a card or row wears for its state in this window.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StateChip {
    /// Open in a tab, so a click brings that tab forward rather than opening the
    /// document again. Accent.
    Open,
    /// Imported here and not opened since. Green.
    New,
}

impl StateChip {
    fn word(self) -> &'static str {
        match self {
            Self::Open => "Open",
            Self::New => "New",
        }
    }

    /// *Open* leads with its tab glyph; *New* is the word alone.
    fn glyph(self) -> Option<&'static str> {
        match self {
            Self::Open => Some(icon::BROWSERS),
            Self::New => None,
        }
    }

    /// The width the glyph and its gap take before the word.
    fn lead(self) -> f32 {
        self.glyph().map_or(0.0, |_| OPEN_GLYPH + OPEN_GAP)
    }

    /// Ink, ground and hairline.
    fn colors(self) -> (egui::Color32, egui::Color32, egui::Color32) {
        match self {
            Self::Open => (
                color::accent_100(),
                color::accent_900(),
                color::accent().gamma_multiply(0.45),
            ),
            Self::New => (
                theme::color::saved_100(),
                theme::color::saved_900(),
                theme::color::saved().gamma_multiply(0.45),
            ),
        }
    }
}

/// The chip `chip`, anchored at `at` by `align`. A document open in a tab wears
/// *Open*, which outranks *New*.
fn open_chip(ui: &egui::Ui, chip: StateChip, at: egui::Pos2, align: egui::Align2) -> egui::Rect {
    let (ink, ground, line) = chip.colors();
    let word = open_word(ui, chip);
    let rect = align.anchor_size(at, open_chip_size(ui, chip));
    let p = ui.painter();
    let r = egui::CornerRadius::same(4);
    p.rect_filled(rect, r, ground);
    p.rect_stroke(
        rect,
        r,
        egui::Stroke::new(1.0, line),
        egui::StrokeKind::Inside,
    );
    if let Some(glyph) = chip.glyph() {
        p.text(
            egui::pos2(rect.left() + OPEN_PAD + OPEN_GLYPH / 2.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            glyph,
            theme::icon_font(OPEN_GLYPH),
            ink,
        );
    }
    p.galley(
        egui::pos2(
            rect.left() + OPEN_PAD + chip.lead(),
            rect.center().y - word.size().y / 2.0,
        ),
        word,
        ink,
    );
    rect
}

const OPEN_PAD: f32 = 7.0;
const OPEN_GAP: f32 = 4.0;
const OPEN_GLYPH: f32 = 11.0;

/// A state chip's word, laid out once for both its size and its drawing.
fn open_word(ui: &egui::Ui, chip: StateChip) -> std::sync::Arc<egui::Galley> {
    ui.ctx().fonts_mut(|f| {
        f.layout_no_wrap(
            chip.word().into(),
            egui::FontId::proportional(ui::CAPTION_PT),
            chip.colors().0,
        )
    })
}

/// How much room [`open_chip`] needs; the list view takes it out of the *Name*
/// column before eliding.
fn open_chip_size(ui: &egui::Ui, chip: StateChip) -> egui::Vec2 {
    egui::vec2(
        OPEN_PAD + chip.lead() + open_word(ui, chip).size().x + OPEN_PAD,
        18.0,
    )
}

/// What a card or a row can be marked with — at most one, most severe first
/// ([`MastikApp::mark_of`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mark {
    /// This build cannot load the file.
    ///
    /// The card's *Open* stays live over this mark: the file is often merely written
    /// by a newer build, so the mark warns and the click is still the user's.
    Unreadable,
    /// A sync client's copy.
    Conflict,
}

impl Mark {
    fn label(self) -> &'static str {
        match self {
            Self::Unreadable => "UNREADABLE",
            Self::Conflict => "CONFLICT",
        }
    }

    /// Amber for a conflict (nothing is broken, the user picks which to keep), red
    /// for a file this build cannot open.
    fn color(self) -> egui::Color32 {
        match self {
            Self::Unreadable => theme::color::danger(),
            Self::Conflict => theme::color::warn(),
        }
    }
}

const MARK_PT: f32 = ui::EYEBROW_PT;

/// How much room [`mark_chip`] needs.
///
/// Measured per mark: the list view takes it out of the *Name* column before eliding.
fn mark_chip_size(ui: &egui::Ui, mark: Mark) -> egui::Vec2 {
    ui.ctx()
        .fonts_mut(|f| {
            f.layout_no_wrap(
                mark.label().to_owned(),
                egui::FontId::proportional(MARK_PT),
                mark.color(),
            )
        })
        .size()
        + egui::vec2(10.0, 5.0)
}

/// Parse a `#rrggbb` from `projects.json` into a colour, falling back to the
/// accent on a malformed value (the file is hand-editable).
///
/// The guard checks bytes are hex digits, not only length, so a non-ASCII value
/// cannot reach the parse.
pub(super) fn swatch(hex: &str) -> egui::Color32 {
    let h = hex.trim_start_matches('#');
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return color::accent();
    }
    match u32::from_str_radix(h, 16) {
        Ok(v) => egui::Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8),
        Err(_) => color::accent(),
    }
}

/// Cut a string to fit `max_w`, with an ellipsis. Hand-rolled because cards and
/// rows paint text with `Painter::text` into an allocated box.
fn elide(ctx: &egui::Context, text: &str, size: f32, max_w: f32) -> String {
    let width = |s: &str| {
        ctx.fonts_mut(|f| {
            f.layout_no_wrap(
                s.to_owned(),
                egui::FontId::proportional(size),
                theme::text::strong(),
            )
        })
        .size()
        .x
    };
    if max_w <= 0.0 || width(text) <= max_w {
        return text.to_string();
    }
    let mut cut = text.to_string();
    while !cut.is_empty() && width(&format!("{cut}…")) > max_w {
        cut.pop();
    }
    format!("{cut}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Short of room below, a menu hung from a control opens above it, right
    /// edges together.
    /// flip: `anchored_menu` placing at `anchor.bottom() + MENU_GAP` unplaced → fails at "above".
    #[test]
    fn an_anchored_menu_near_the_bottom_opens_above_its_control() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let anchor = egui::Rect::from_min_size(egui::pos2(600.0, 770.0), egui::vec2(24.0, 24.0));
        let id = egui::Id::unique("anchored-probe");
        let mut keys = MenuKeys::default();
        for _ in 0..2 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1200.0, 800.0),
                )),
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let shape = MenuShape::plain(4);
                let _ = anchored_menu(ui, id, anchor, 180.0, shape, &mut keys, |_, _, _, _| {});
            });
        }
        let card = ctx.memory(|m| m.area_rect(id)).expect("drawn");
        assert!(card.bottom() <= anchor.top(), "above: {card:?}");
        assert_eq!(card.right(), anchor.right(), "right edges together");
    }

    #[test]
    fn a_nav_preference_round_trips_and_a_stale_project_degrades() {
        for nav in [Nav::Recent, Nav::All, Nav::Starred, Nav::Trash] {
            assert_eq!(Nav::from_id(nav.id()), nav);
        }
        // A project id is never read back: the project may be gone by next launch.
        let p = Nav::Project("0f9c2b7a4e".into());
        assert_eq!(p.id(), "0f9c2b7a4e");
        assert_eq!(Nav::from_id(p.id()), Nav::Recent);
    }

    /// A hand-editable colour must never crash the sidebar; multi-byte values reach
    /// past the length guard. flip: drop `is_ascii_hexdigit` from `swatch` → panics
    /// at the `"#€abc"` slice.
    #[test]
    fn a_malformed_swatch_falls_back_to_the_accent() {
        assert_eq!(swatch("#6d8cd9"), egui::Color32::from_rgb(0x6d, 0x8c, 0xd9));
        assert_eq!(swatch("6d8cd9"), egui::Color32::from_rgb(0x6d, 0x8c, 0xd9));
        for bad in [
            "",
            "#fff",
            "#gggggg",
            "rebeccapurple",
            "#6d8cd9ff",
            // Six bytes, four characters.
            "#€abc",
            // Six bytes, two characters.
            "#€€",
            // Six bytes, three two-byte characters.
            "#ééé",
            // Six bytes, five characters.
            "#éa0b1",
        ] {
            assert_eq!(swatch(bad), color::accent(), "{bad}");
        }
    }

    /// The window the screen lays itself out in.
    const SCREEN: egui::Vec2 = egui::vec2(1320.0, 820.0);

    /// A headless app on an empty temp library.
    fn app(ctx: &egui::Context, tag: &str) -> (MastikApp, PathBuf) {
        let root = std::env::temp_dir().join(format!("mastik-dash-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut app = MastikApp::headless(ctx);
        app.prefs.base_folder = Some(root.clone());
        app.library = crate::library::state::Library::open(root.clone());
        (app, root)
    }

    /// The colour the library's status bar painted the session's message in this
    /// frame, or `None` when the message is not on screen.
    fn status_message_color(app: &mut MastikApp, ctx: &egui::Context) -> Option<egui::Color32> {
        fn walk(s: &egui::Shape, want: &str, out: &mut Vec<egui::Color32>) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == want => {
                    out.push(t.galley.job.sections[0].format.color);
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, want, out)),
                _ => {}
            }
        }
        let want = crate::input::keys(&app.session.status().text).to_string();
        if want.is_empty() {
            return None;
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let mut found = Vec::new();
        for _ in 0..4 {
            let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
            found.clear();
            full.shapes
                .iter()
                .for_each(|cs| walk(&cs.shape, &want, &mut found));
        }
        assert!(found.len() < 2, "one status message at most, got {found:?}");
        found.first().copied()
    }

    /// Every text run the dashboard painted, as `(top-left, size, text)`, the
    /// top-left where it is drawn: rounded to the pixel grid (`ui::drawn_text`).
    ///
    /// Several passes, because interaction state and `TextEdit` focus lag a frame.
    fn galleys(app: &mut MastikApp, ctx: &egui::Context) -> Vec<(egui::Pos2, egui::Vec2, String)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let mut out = Vec::new();
        for _ in 0..4 {
            let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
            out = full
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) => Some((
                        egui::emath::GuiRounding::round_to_pixels(t.pos, full.pixels_per_point),
                        t.galley.size(),
                        t.galley.text().to_owned(),
                    )),
                    _ => None,
                })
                .collect();
        }
        out
    }

    /// Whether `text` was painted in the body, right of the sidebar (which has its
    /// own *New file* button).
    fn in_body(runs: &[(egui::Pos2, egui::Vec2, String)], text: &str) -> bool {
        runs.iter()
            .any(|(pos, _, t)| t == text && pos.x > SIDEBAR_W)
    }

    /// Where a run of `text` was painted, as `(left, centre y)`.
    fn run_at(runs: &[(egui::Pos2, egui::Vec2, String)], text: &str) -> (f32, f32) {
        let (pos, size, _) = runs
            .iter()
            .find(|(_, _, t)| t == text)
            .unwrap_or_else(|| panic!("no run for {text:?}"));
        (pos.x, pos.y + size.y / 2.0)
    }

    /// The search field's placeholder sits at the same spot at rest and once the
    /// field is open.
    #[test]
    fn the_search_placeholder_does_not_move_when_the_field_takes_focus() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-align");

        let resting = run_at(&galleys(&mut app, &ctx), "Search files and projects");
        // Open the field, or the test compares a run to itself.
        app.dash.search = Some(String::new());
        let live = run_at(&galleys(&mut app, &ctx), "Search files and projects");

        assert!(
            (resting.0 - live.0).abs() < 0.5,
            "the placeholder starts at {:.1} at rest and {:.1} once focused",
            resting.0,
            live.0
        );
        assert!(
            (resting.1 - live.1).abs() < 0.5,
            "the placeholder's centre is {:.1} at rest and {:.1} once focused",
            resting.1,
            live.1
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every row of the Settings card fits the card's own column, and the commit is
    /// dim until something has been edited. Sees only painted text escaping (wrapping
    /// labels absorb a squeeze). flip: lengthen the *Reopen the last file* label →
    /// fails at the overflow assertion.
    #[test]
    fn every_settings_row_fits_the_card_and_the_commit_starts_dim() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "settings-fit");
        app.library_settings = Some(LibrarySettings::from_prefs(&app.prefs, &app.library.root));

        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
        for _ in 1..4 {
            full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
        }
        // The card is the rect containing its first eyebrow; the dashboard still paints behind.
        let eyebrow = full
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == "STORAGE" => Some(t.pos),
                _ => None,
            })
            .expect("the modal is open and painting its first section header");
        // Descends into `Shape::Vec`: a shadowed `Frame` paints `Vec([shadow, rect])`.
        fn rects(shape: &egui::Shape, out: &mut Vec<egui::Rect>) {
            match shape {
                egui::Shape::Rect(r) => out.push(r.rect),
                egui::Shape::Vec(v) => v.iter().for_each(|s| rects(s, out)),
                _ => {}
            }
        }
        let mut card = None;
        let mut card_at = 0;
        for (i, cs) in full.shapes.iter().enumerate() {
            let mut here = Vec::new();
            rects(&cs.shape, &mut here);
            // Bounded above too, or the backdrop and central panel match.
            if let Some(r) = here
                .into_iter()
                .filter(|r| r.contains(eyebrow) && (400.0..560.0).contains(&r.width()))
                .max_by(|a, b| a.height().total_cmp(&b.height()))
            {
                card = Some(r);
                card_at = i;
                break;
            }
        }
        let card = card.expect("the settings card");
        // The eyebrow starts at the content's left edge; the column is `set_width`'s.
        let column = ui::menu_inner_w(settings::SETTINGS_W, settings::PAD);
        assert_eq!(
            column, 450.0,
            "the editor Settings' 480 across, less 14 of padding and a hairline"
        );
        // Paint order separates the modal's own text from the empty state behind it.
        for cs in full.shapes.iter().skip(card_at + 1) {
            let egui::Shape::Text(t) = &cs.shape else {
                continue;
            };
            if !card.contains(t.pos) {
                continue;
            }
            // Against the clipped right edge: a singleline field scrolls, so its galley overruns.
            let ink = (t.pos.x + t.galley.size().x).min(cs.clip_rect.right());
            let over = ink - (eyebrow.x + column);
            assert!(
                over <= 0.5,
                "{:?} runs {over:.1}pt past the card's own column",
                t.galley.text()
            );
        }

        // Asserted on the form state, not a ground colour: the screen is live behind.
        let saved = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        assert!(
            app.library_settings.as_ref() == Some(&saved),
            "an untouched form equals what is saved, which is what dims the commit"
        );
        let mut edited = saved.clone();
        edited.reopen_last = !edited.reopen_last;
        assert!(edited != saved, "and one moved row is what lights it");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A right-click during a scrub of the card's numbers puts them back where the
    /// scrub began and spends the snapshot; one with no scrub changes nothing.
    /// flip: drop the `library_scrub` arm from `library_settings_modal` → fails at
    /// "back where the scrub began".
    #[test]
    fn a_right_click_winds_a_library_scrub_back() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "settings-scrub");
        let saved = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        let mut scrubbed = saved.clone();
        scrubbed.autosave_secs = 900;
        scrubbed.history_size = 7;
        let right_click = |app: &mut MastikApp| {
            let at = egui::pos2(10.0, 10.0);
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events: vec![
                    egui::Event::PointerMoved(at),
                    egui::Event::PointerButton {
                        pos: at,
                        button: egui::PointerButton::Secondary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        };

        app.library_settings = Some(scrubbed.clone());
        right_click(&mut app);
        assert_eq!(
            app.library_settings.as_ref(),
            Some(&scrubbed),
            "no scrub, nothing to put back"
        );

        app.in_flight.library_scrub = Some(saved.numbers());
        right_click(&mut app);
        let d = app.library_settings.as_ref().expect("the card stays open");
        assert_eq!(d.numbers(), saved.numbers(), "back where the scrub began");
        assert!(
            app.in_flight.library_scrub.is_none(),
            "the snapshot is spent"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Escape mid-scrub on the library's Settings card (`cancel_gesture`, which
    /// the live-gesture Escape reaches behind the dashboard) puts the number back
    /// as the right-click does, and keeps the card.
    /// flip: `cancel_gesture` without its `library_scrub` arm → fails at "back
    /// where the scrub began".
    #[test]
    fn escape_winds_a_library_scrub_back() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "settings-scrub-escape");
        let saved = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        let mut scrubbed = saved.clone();
        scrubbed.autosave_secs = 900;
        app.library_settings = Some(scrubbed);
        app.in_flight.library_scrub = Some(saved.numbers());
        assert!(app.cancel_gesture(&ctx), "a gesture to cancel");
        let d = app.library_settings.as_ref().expect("the card stays open");
        assert_eq!(d.numbers(), saved.numbers(), "back where the scrub began");
        assert!(
            app.in_flight.library_scrub.is_none(),
            "the snapshot is spent"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A starred document's card carries the star (a gold and a dark `Shape::Path`),
    /// and an unstarred one carries nothing. flip: invert the condition to
    /// `!self.is_starred(entry)` → fails at the unstarred assertion.
    #[test]
    fn only_a_starred_card_wears_the_star() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "card-star");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Landing v4", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = false;
        let entry = app.library.entries.first().cloned().expect("one document");
        let id = entry.meta.id.clone().expect("a filed document has an id");

        // Counted by fill: the sidebar's *Starred* row wears an outline glyph.
        let stars = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                ..Default::default()
            };
            let mut out = (0usize, 0usize);
            for _ in 0..4 {
                let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
                out = (0, 0);
                for cs in &full.shapes {
                    // Thirty vertices: ten corners, each cut into three by its fillet.
                    if let egui::Shape::Path(path) = &cs.shape
                        && path.points.len() == 30
                    {
                        if path.fill == theme::color::star() {
                            out.0 += 1;
                        } else if path.fill.a() > 0 {
                            out.1 += 1;
                        }
                    }
                }
            }
            out
        };
        assert_eq!(stars(&mut app), (0, 0), "nothing is starred yet");

        app.library.local.toggle_star(&id);
        assert!(app.library.local.is_starred(&id), "the fixture is starred");
        // One gold, and one dark pass under it as the drop shadow.
        assert_eq!(
            stars(&mut app),
            (1, 1),
            "the gold star and the dark pass under it"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The New project name field takes the caret when the modal opens and does not
    /// take it back once something else has it. flip: drop the `name_focused` latch
    /// → fails at the second assertion.
    #[test]
    fn the_new_project_name_field_asks_for_focus_once() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "np-focus");
        app.dash.new_project = Some(NewProject::default());

        let _ = galleys(&mut app, &ctx);
        let focused = ctx.memory(|m| m.focused());
        assert!(
            focused.is_some(),
            "opening the modal puts the caret in the name field"
        );

        // Stands in for a click elsewhere in the card: the caret goes.
        ctx.memory_mut(|m| m.surrender_focus(focused.expect("checked above")));
        let _ = galleys(&mut app, &ctx);
        assert_eq!(
            ctx.memory(|m| m.focused()),
            None,
            "the field asks once, so once it has been left it stays left"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Enter in *New project* with no name keeps the card and what was chosen on
    /// it, as the disabled *Create project* button does.
    /// flip: `new_project_modal`'s Enter not checking the name → fails here.
    #[test]
    fn enter_with_no_name_keeps_the_new_project_card() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "np-enter");
        app.dash.new_project = Some(NewProject {
            color: 3,
            ..NewProject::default()
        });
        let _ = galleys(&mut app, &ctx);
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.dash.new_project.as_ref().map(|np| np.color),
            Some(3),
            "the card and its colour stay"
        );
        assert!(app.library.projects.projects.is_empty(), "nothing created");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Enter on a focused swatch in *New project* picks that colour and creates
    /// nothing: it is the swatch's click, not the card's *Create project*.
    /// flip: `new_project_modal` reading a raw `key_pressed(Enter)` → fails at
    /// "nothing created".
    #[test]
    fn enter_on_a_focused_swatch_does_not_create_the_project() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "np-enter-swatch");
        app.dash.new_project = Some(NewProject {
            name: "Marketing".into(),
            color: 3,
            folder: false,
            ..NewProject::default()
        });
        let _ = galleys(&mut app, &ctx);
        let in_text = |ctx: &egui::Context| {
            let id = ctx.memory(|m| m.focused());
            id.is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
        };
        assert!(in_text(&ctx), "the fixture: the name field has the caret");
        press(&mut app, &ctx, egui::Key::Tab);
        let _ = galleys(&mut app, &ctx);
        let focused = ctx.memory(|m| m.focused());
        assert!(
            focused.is_some() && !in_text(&ctx),
            "the fixture: Tab reached the first swatch"
        );
        press(&mut app, &ctx, egui::Key::Enter);
        let _ = galleys(&mut app, &ctx);
        assert!(app.library.projects.projects.is_empty(), "nothing created");
        assert_eq!(
            app.dash.new_project.as_ref().map(|np| np.color),
            Some(0),
            "the swatch took the click"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The project filter is offered exactly where it acts, and a filter naming a
    /// project that has gone stops filtering. flip: drop `self.filter_applies() &&`
    /// from the retain in `visible_entries` → fails at the *Recent* assertion.
    #[test]
    fn the_filter_selects_only_where_it_is_offered() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "filter");
        app.library.projects.projects.push(project::Project {
            id: "p-1".into(),
            name: "Kestrel".into(),
            color: project::PROJECT_COLORS[0].into(),
            folder: None,
            created: 0,
            archived: false,
            description: None,
        });
        let kestrel = app.library.projects.projects[0].clone();
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, Some(&kestrel), "Landing v4", &mut a).unwrap();
        let mut b = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Loose sketch", &mut b).unwrap();
        app.library.refresh();
        assert_eq!(
            app.library.entries.len(),
            2,
            "the fixture has two documents"
        );
        // Recent is what was opened, so mark both or that arm reads 0 either way.
        for id in app
            .library
            .entries
            .iter()
            .filter_map(|e| e.meta.id.clone())
            .collect::<Vec<_>>()
        {
            app.library.local.mark_opened(&id);
        }

        app.dash.nav = Nav::All;
        assert!(app.filter_applies(), "All files offers the filter");
        let painted = |app: &mut MastikApp| {
            galleys(app, &ctx)
                .into_iter()
                .any(|(_, _, t)| t == ALL_PROJECTS)
        };
        assert!(painted(&mut app), "the button is on screen on All files");
        assert_eq!(app.visible_entries().len(), 2, "unfiltered, both show");
        app.dash.filter = Some("p-1".into());
        assert_eq!(
            app.visible_entries().len(),
            1,
            "filtered to Kestrel, only the filed one"
        );

        // Recent does not offer the control, so it must not obey the setting.
        app.dash.nav = Nav::Recent;
        assert!(
            !app.filter_applies(),
            "Recent is a landing page, not a list"
        );
        assert!(
            !painted(&mut app),
            "and the control is not drawn there, which is what makes the next \
             assertion the whole point"
        );
        assert_eq!(
            app.visible_entries().len(),
            2,
            "a filter with no control on screen selects nothing"
        );

        app.dash.nav = Nav::All;
        app.library.projects.projects.clear();
        app.library.refresh();
        let _ = galleys(&mut app, &ctx);
        assert_eq!(
            app.dash.filter, None,
            "a filter naming a project that has gone is cleared rather than left \
             selecting nothing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Drive one full click at `at`, press and release on separate frames.
    fn click_at(app: &mut MastikApp, ctx: &egui::Context, at: egui::Pos2) {
        click_with(app, ctx, at, egui::PointerButton::Primary);
    }

    /// `click_at` with `button`.
    fn click_with(
        app: &mut MastikApp,
        ctx: &egui::Context,
        at: egui::Pos2,
        button: egui::PointerButton,
    ) {
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: Default::default(),
        };
        frame(app, vec![egui::Event::PointerMoved(at)]);
        frame(app, vec![button(true)]);
        frame(app, vec![button(false)]);
        frame(app, vec![]);
        app.settle_open();
    }

    /// The centre of the card or row whose name is `name`, from the last frame.
    fn card_centre(app: &mut MastikApp, ctx: &egui::Context, name: &str) -> egui::Pos2 {
        let (pos, size, _) = galleys(app, ctx)
            .into_iter()
            .find(|(_, _, t)| t == name)
            .unwrap_or_else(|| panic!("no card named {name:?}"));
        pos + size / 2.0
    }

    /// A right-click on a card or a row opens the ⋮ menu's rows at the press, opens
    /// no document, and a row chosen from it runs; a second right-click moves the
    /// menu to its own card.
    /// flip: `pick_or_open` not reading `secondary_clicked` → fails at "the menu opens".
    #[test]
    fn a_right_click_opens_the_file_menu_at_the_press() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "right-click");
        let mut alpha_doc = mastik_core::Document::new(app.session.ids.mint());
        let alpha = store::file_document(&root, None, "Alpha", &mut alpha_doc).unwrap();
        let mut bravo_doc = mastik_core::Document::new(app.session.ids.mint());
        let bravo = store::file_document(&root, None, "Bravo", &mut bravo_doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;

        for list in [false, true] {
            app.dash.list_view = list;
            app.dash.menu_for = None;
            let on_alpha = card_centre(&mut app, &ctx, "Alpha");
            click_with(&mut app, &ctx, on_alpha, egui::PointerButton::Secondary);
            assert_eq!(app.dash.menu_for.as_ref(), Some(&alpha), "the menu opens");
            assert_eq!(app.session.path, None, "and opens no document");
            let (rename, _, _) = galleys(&mut app, &ctx)
                .into_iter()
                .find(|(_, _, t)| t == "Rename")
                .expect("the ⋮ menu's rows");
            assert!(
                rename.x > on_alpha.x && rename.y > on_alpha.y,
                "at the press, not under the dots (list: {list})"
            );

            // Clear of the menu, which hangs over Bravo's name: its cover, or its row's
            // far side.
            let on_bravo = card_centre(&mut app, &ctx, "Bravo")
                + if list {
                    egui::vec2(250.0, 0.0)
                } else {
                    egui::vec2(0.0, -40.0)
                };
            click_with(&mut app, &ctx, on_bravo, egui::PointerButton::Secondary);
            assert_eq!(
                app.dash.menu_for.as_ref(),
                Some(&bravo),
                "a second one moves it"
            );
        }

        let rename = card_centre(&mut app, &ctx, "Rename");
        click_at(&mut app, &ctx, rename);
        assert_eq!(
            app.rename_entry.as_ref().map(|r| &r.0),
            Some(&bravo),
            "a row chosen from it runs"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A click that dismisses a floating library menu (⋮ popup, project dropdown) at
    /// any click site is spent doing so; the menu closes, and the same clicks work
    /// with no menu up. flip: remove the `menu_was_up` early return from
    /// `pick_or_open` → fails at the first "must not have opened" assertion;
    /// `library_menu_open()` in its place fails there too.
    #[test]
    fn a_click_that_dismisses_a_library_menu_does_not_also_open_a_document() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "dismiss");
        let mut alpha_doc = mastik_core::Document::new(app.session.ids.mint());
        let alpha = store::file_document(&root, None, "Alpha", &mut alpha_doc).unwrap();
        let mut bravo_doc = mastik_core::Document::new(app.session.ids.mint());
        let bravo = store::file_document(&root, None, "Bravo", &mut bravo_doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;

        // The control, first: with nothing floating, a click on Bravo opens it.
        let on_bravo = card_centre(&mut app, &ctx, "Bravo");
        click_at(&mut app, &ctx, on_bravo);
        assert_eq!(
            app.session.path.as_deref(),
            Some(bravo.as_path()),
            "control: a card with no menu open still opens on one click, which is \
             what this gate must not take away"
        );

        // The ⋮ menu on Alpha, dismissed by a click on Bravo.
        app.go_to_dashboard();
        app.dash.nav = Nav::All;
        app.session.path = None;
        let on_bravo = card_centre(&mut app, &ctx, "Bravo");
        app.dash.menu_for = Some(alpha.clone());
        click_at(&mut app, &ctx, on_bravo);
        assert_eq!(
            app.session.path, None,
            "a click aimed at getting rid of the ⋮ menu must not have opened the \
             document it landed on — the library is gone and the editor is up on a \
             file nobody asked for"
        );
        assert!(
            app.dash.menu_for.is_none(),
            "and it still has to have closed the menu, or there is no pointer \
             route out of it"
        );

        // The *All projects ⌄* dropdown; `project_filter` clears `filter_open` without a project.
        app.library
            .projects
            .projects
            .push(crate::library::project::Project {
                id: "p-1".into(),
                name: "Kestrel".into(),
                color: crate::library::project::PROJECT_COLORS[0].into(),
                folder: None,
                created: 0,
                archived: false,
                description: None,
            });
        app.library.save_projects();
        app.library.refresh();
        app.dash.filter_open = true;
        let on_bravo = card_centre(&mut app, &ctx, "Bravo");
        assert!(
            app.dash.filter_open,
            "the fixture has to keep the dropdown open through the layout frame, \
             or this row is a click with nothing floating"
        );
        click_at(&mut app, &ctx, on_bravo);
        assert_eq!(
            app.session.path, None,
            "the same for the project-filter dropdown, which is a second \
             independent dismissal"
        );
        assert!(!app.dash.filter_open, "and it closed too");

        // The menu anchor must be shown on this nav, or `menu_for` is never drawn nor
        // dismissed, so file Charlie in Kestrel.
        let mut charlie_doc = mastik_core::Document::new(app.session.ids.mint());
        let kestrel = app.library.projects.get("p-1").cloned().unwrap();
        let charlie =
            store::file_document(&root, Some(&kestrel), "Charlie", &mut charlie_doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::Project("p-1".into());
        let before = crate::library::scan::scan(&root).len();
        let card = card_centre(&mut app, &ctx, "New file in Kestrel");
        app.dash.menu_for = Some(charlie.clone());
        click_at(&mut app, &ctx, card);
        assert_eq!(
            crate::library::scan::scan(&root).len(),
            before,
            "a click spent getting rid of a menu created a document — the worst of \
             R4's three doors on this screen, because the other two merely navigate"
        );
        assert!(app.dash.menu_for.is_none(), "and the menu still closed");

        app.dash.nav = Nav::All;
        let row = card_centre(&mut app, &ctx, "Kestrel");
        app.dash.menu_for = Some(alpha.clone());
        click_at(&mut app, &ctx, row);
        assert_eq!(
            app.dash.nav,
            Nav::All,
            "nor may it move the sidebar off the screen the user was reading"
        );

        // `nav_row`, the sidebar's other rows, carries a copy of the predicate.
        app.dash.nav = Nav::Project("p-1".into());
        let all_files = card_centre(&mut app, &ctx, "All files");
        app.dash.menu_for = Some(charlie.clone());
        click_at(&mut app, &ctx, all_files);
        assert_eq!(
            app.dash.nav,
            Nav::Project("p-1".into()),
            "a dismissing click on a sidebar *nav* row must not re-nav either — \
             `nav_row` carries the same predicate as `project_row` and nothing \
             was watching it"
        );

        // The body header's controls, the search being the visible one.
        app.dash.nav = Nav::All;
        let search = card_centre(&mut app, &ctx, "Search files and projects");
        app.dash.menu_for = Some(alpha.clone());
        click_at(&mut app, &ctx, search);
        assert!(
            app.dash.search.is_none(),
            "nor may it open the search overlay — the header's controls are the \
             eighth door and were the last to be found"
        );

        // The control for all of them: the same clicks with nothing floating.
        let row = card_centre(&mut app, &ctx, "Kestrel");
        click_at(&mut app, &ctx, row);
        assert_eq!(
            app.dash.nav,
            Nav::Project("p-1".into()),
            "control: a sidebar row with no menu open still navigates"
        );
        let card = card_centre(&mut app, &ctx, "New file in Kestrel");
        click_at(&mut app, &ctx, card);
        assert_eq!(
            crate::library::scan::scan(&root).len(),
            before + 1,
            "control: and the New file card still creates one"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A clicked card pulses until its document lands, and only that card. flip:
    /// `opening_alpha` answering `1.0` → fails at "the clicked card dims".
    #[test]
    fn a_card_pulses_while_its_document_opens() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "pulse");
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Pulsing", &mut a).unwrap();
        let mut b = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Resting", &mut b).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;

        let grounds = |app: &mut MastikApp| -> Vec<u8> {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                    ..Default::default()
                },
                |ui| app.dashboard_ui(ui),
            );
            let mut alphas: Vec<u8> = out
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    // Premultiplied: the card's red is `card()`'s scaled by its alpha.
                    egui::Shape::Rect(r)
                        if r.corner_radius == egui::CornerRadius::same(9)
                            && r.fill.a() > 0
                            && (r.fill.r() as i32
                                - (color::card().r() as i32 * r.fill.a() as i32 / 255))
                                .abs()
                                <= 1 =>
                    {
                        Some(r.fill.a())
                    }
                    _ => None,
                })
                .collect();
            alphas.sort();
            alphas
        };
        assert_eq!(grounds(&mut app), vec![255, 255], "the control: both whole");

        app.begin_open(&path);
        assert!(app.opening.is_some(), "the read is off the frame");
        // Into the held half of the pulse.
        app.opening.as_mut().unwrap().at =
            std::time::Instant::now() - std::time::Duration::from_secs_f32(0.4);
        let dimmed = grounds(&mut app);
        assert_eq!(dimmed.len(), 2, "{dimmed:?}");
        assert!(dimmed[0] < 160, "the clicked card dims: {dimmed:?}");
        assert_eq!(dimmed[1], 255, "and only it: {dimmed:?}");

        app.settle_open();
        assert_eq!(app.session.path.as_deref(), Some(path.as_path()));
        assert!(app.opening.is_none());
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A library act made while a file loads gives the load up. flip: drop
    /// `dashboard_act`'s clear → fails at "the move gave the open up".
    #[test]
    fn a_library_act_mid_load_gives_the_open_up() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "stale-open");
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Moving", &mut a).unwrap();
        app.library.refresh();
        app.begin_open(&path);
        assert!(app.opening.is_some(), "the fixture: a load in flight");
        app.dashboard_act(Act::MoveTo(path.clone(), None));
        assert!(app.opening.is_none(), "the move gave the open up");
        app.settle_open();
        assert_ne!(app.session.path.as_deref(), Some(path.as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A single click opens a document and never selects one; the keyboard cursor
    /// is separate, and a cursor whose file has gone does not survive the next frame.
    /// flip: move the background `ui.interact` below the `ScrollArea` in
    /// `dashboard_body` → fails at the first assertion (the last widget wins the hit).
    #[test]
    fn a_click_opens_a_document_and_leaves_the_keyboard_cursor_alone() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "pick");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Landing v4", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        assert!(app.session.path.is_none(), "nothing is open to begin with");

        let on_card = card_centre(&mut app, &ctx, "Landing v4");
        click_at(&mut app, &ctx, on_card);
        assert_eq!(
            app.session.path.as_deref(),
            Some(path.as_path()),
            "one click on a card opens it — it took two until D381"
        );
        assert_eq!(
            app.dash.selected, None,
            "and picks nothing out on the way: the outline is the keyboard's now"
        );

        app.go_to_dashboard();
        press(&mut app, &ctx, egui::Key::ArrowRight);
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(path.as_path()),
            "the arrows still put a cursor on a card (D374)"
        );

        // The bottom-left of the body is the background by construction.
        let empty = egui::pos2(SIDEBAR_W + 40.0, SCREEN.y - 40.0);
        click_at(&mut app, &ctx, empty);
        assert_eq!(
            app.dash.selected, None,
            "and a click on nothing puts it back"
        );

        app.dash.selected = Some(path.clone());
        std::fs::remove_file(&path).unwrap();
        app.library.refresh();
        let _ = galleys(&mut app, &ctx);
        assert_eq!(
            app.dash.selected, None,
            "a path that names nothing is not a cursor"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A drop on the library opens *Import files* with the file in its field, and a
    /// drop on the open card refills it. flip: remove `take_dropped_documents` from
    /// `dashboard_ui` → fails at the first assertion.
    #[test]
    fn a_dropped_document_is_imported_and_a_dropped_image_is_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "drop");
        // Process-unique, so a concurrent run's fixture is not deleted.
        let outside = root
            .parent()
            .expect("temp dir")
            .join(format!("mastik-drop-source-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&outside);
        std::fs::create_dir_all(&outside).unwrap();
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let source = store::file_document(&outside, None, "Dropped in", &mut doc).unwrap();
        app.library.refresh();
        assert!(app.library.entries.is_empty(), "the library starts empty");

        let drop = |app: &mut MastikApp, path: &std::path::Path| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                dropped_files: vec![crate::import::drop_path(path)],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        };

        drop(&mut app, &source);
        app.settle_import();
        assert!(
            app.dash.import.as_ref().is_some_and(|c| c.ready()),
            "a document dropped on the library opens the card, ready to import it"
        );
        assert!(
            app.library.entries.is_empty(),
            "and nothing is filed until Import is pressed"
        );

        let png = outside.join("picture.png");
        std::fs::write(&png, [0u8; 8]).unwrap();
        drop(&mut app, &png);
        let card = app.dash.import.as_ref().expect("the card is still up");
        assert!(
            matches!(&card.field, super::super::import_files::Field::Refused { why, .. }
                if why.contains("Place image")),
            "a picture dropped on the card is refused in its field, pointing at Place image"
        );
        assert!(!card.ready(), "and Import stays off");

        let mut second = mastik_core::Document::new(app.session.ids.mint());
        let source2 = store::file_document(&outside, None, "Also dropped", &mut second).unwrap();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            dropped_files: vec![
                crate::import::drop_path(source2),
                crate::import::drop_path(png),
            ],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        app.settle_import();
        let card = app.dash.import.as_ref().expect("the card is still up");
        assert!(card.ready(), "the document in the pile is taken");
        assert!(
            card.note
                .as_deref()
                .is_some_and(|n| n.contains("1 other file")),
            "and the one left out is named under the field: {:?}",
            card.note
        );

        let _ = std::fs::remove_dir_all(&outside);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The library's Settings writes the same theme preference as the editor's,
    /// and previews its pick while open.
    /// flip: drop `self.prefs.theme = d.theme` from `apply_library_settings` →
    /// fails at "Save writes it".
    #[test]
    fn the_library_settings_pick_the_theme_too() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "library-theme");
        assert_eq!(app.prefs.theme, crate::prefs::ThemePref::Dark);

        let mut d = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        d.theme = crate::prefs::ThemePref::Light;
        app.library_settings = Some(d);
        let _ = ctx.run_ui(Default::default(), |ui| {
            eframe::App::ui(&mut app, ui, &mut eframe::Frame::_new_kittest())
        });
        assert_eq!(
            crate::theme::color::theme(),
            crate::theme::color::Theme::Light,
            "the open modal previews its pick"
        );
        app.apply_library_settings();
        assert_eq!(
            app.prefs.theme,
            crate::prefs::ThemePref::Light,
            "Save writes it"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A base folder naming an existing file is refused and not persisted, while the
    /// unrelated settings still apply. flip: restore `create_dir_all(&new_root)` at
    /// the foot of the block → fails the first and second assertions.
    #[test]
    fn a_base_folder_that_names_a_file_is_refused_and_not_persisted() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "base-is-file");

        let file = root.join("not-a-folder.txt");
        std::fs::write(&file, b"not a folder").unwrap();
        assert!(
            file.is_file(),
            "the fixture must reach the state: the path really is a file"
        );

        let root_before = app.library.root.clone();
        let pref_before = app.prefs.base_folder.clone();

        let mut d = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        d.base_folder = file.display().to_string();
        d.migrate = false;
        d.autosave_secs = 97;
        app.library_settings = Some(d);
        app.apply_library_settings();

        assert_eq!(
            app.library.root, root_before,
            "the library folder is unchanged"
        );
        assert_eq!(
            app.prefs.base_folder, pref_before,
            "and nothing was written to preferences, so a relaunch is not stuck there"
        );
        assert_eq!(
            app.prefs.autosave_secs, 97,
            "the settings that were not about the folder still applied"
        );

        // The dot is the surface and the slot is the wording.
        assert!(
            status_message_color(&mut app, &ctx).is_some(),
            "the bar is marked"
        );
        assert!(
            app.session.status().text.contains("library folder"),
            "and the refusal names what was wrong: {}",
            app.session.status().text
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// A partly-failed migration names every file it left behind on screen, and the
    /// retry finishes the job (a file where a project folder must go; the loose
    /// document is the control). flip: drop the
    /// `self.stranded = …` assignment in `apply_library_settings` → fails at "the
    /// migration left a report"; drop `self.library.refresh()` from
    /// `retry_migration` → fails at the `library.entries` assertion.
    #[test]
    fn a_partly_failed_migration_is_listed_and_can_be_run_again() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, from) = app(&ctx, "stranded");
        let to =
            std::env::temp_dir().join(format!("mastik-dash-stranded-to-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&to);
        std::fs::create_dir_all(&to).unwrap();

        let kestrel = crate::library::project::Project {
            id: "p-1".into(),
            name: "Kestrel".into(),
            color: crate::library::project::PROJECT_COLORS[0].into(),
            folder: Some("kestrel".into()),
            created: 0,
            archived: false,
            description: None,
        };
        crate::library::project::Projects {
            version: 1,
            projects: vec![kestrel.clone()],
        }
        .write(&from)
        .unwrap();
        let mut doc = mastik_core::Document::new(mastik_core::IdSource::new(0xD0C).mint());
        let stuck =
            crate::library::store::file_document(&from, Some(&kestrel), "Landing v4", &mut doc)
                .unwrap();
        let mut loose = mastik_core::Document::new(mastik_core::IdSource::new(0xD0D).mint());
        crate::library::store::file_document(&from, None, "Loose sketch", &mut loose).unwrap();

        let blocker = to.join("kestrel");
        std::fs::write(&blocker, b"not a directory").unwrap();

        let mut d = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        d.base_folder = to.display().to_string();
        d.migrate = true;
        app.library_settings = Some(d);
        app.apply_library_settings();

        let report = app
            .stranded
            .clone()
            .expect("the migration left a report of what it could not move");
        assert_eq!(report.failed, vec![stuck.clone()], "and it names the file");
        assert_eq!(report.from, from, "and the folder the file is still in");
        assert!(stuck.exists(), "which it is — a failed move loses nothing");
        assert!(
            to.join("loose-sketch.mastik").exists(),
            "control: the rest of the migration ran"
        );

        app.library_settings = Some(LibrarySettings::from_prefs(&app.prefs, &app.library.root));
        let shown = galleys(&mut app, &ctx);
        let text = |needle: &str| shown.iter().any(|(_, _, t)| t.contains(needle));
        assert!(
            text("could not be moved"),
            "the card says a migration left something behind: {:?}",
            shown.iter().map(|(_, _, t)| t).collect::<Vec<_>>()
        );
        assert!(text("landing-v4.mastik"), "and names the file");
        assert!(
            text(&from.display().to_string()),
            "and the folder to go and look in"
        );
        assert!(text("Try again"), "and offers to run it again");

        std::fs::remove_file(&blocker).unwrap();
        app.retry_migration();

        assert!(
            to.join("kestrel").join("landing-v4.mastik").is_file(),
            "the retry moved what was left"
        );
        assert!(!stuck.exists(), "and it is not in two places");
        assert!(
            app.library.entries.iter().any(|e| e.stem == "landing-v4"),
            "and the library behind the modal lists it: {:?}",
            app.library
                .entries
                .iter()
                .map(|e| &e.stem)
                .collect::<Vec<_>>()
        );
        assert!(
            app.stranded.is_none(),
            "and the report is gone, so the card stops offering: {:?}",
            app.stranded
        );

        let _ = std::fs::remove_dir_all(&from);
        let _ = std::fs::remove_dir_all(&to);
    }

    /// A report planted by hand: one file left in `from` on the way to `to`.
    fn planted_report(from: &Path, to: &Path) -> (Stranded, PathBuf) {
        std::fs::create_dir_all(from).unwrap();
        let left = from.join("left-behind.mastik");
        let doc = mastik_core::Document::new(mastik_core::IdSource::new(0xDA).mint());
        std::fs::write(&left, mastik_core::io::save(&doc).unwrap()).unwrap();
        let report = Stranded {
            from: from.to_path_buf(),
            to: to.to_path_buf(),
            failed: vec![left.clone()],
        };
        (report, left)
    }

    /// Every change of base folder settles the last report, migrating or not. flip:
    /// `if !failed.is_empty() { stranded = Some(..) }` in place of the `then` → fails
    /// at "a clean migration clears"; delete `else { self.stranded = None }` → fails
    /// at "and so does a change that moves nothing".
    #[test]
    fn every_change_of_base_folder_settles_the_last_report() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "report-settles");
        let elsewhere = root.with_file_name(format!("{}-b", root.file_name().unwrap().display()));
        let third = root.with_file_name(format!("{}-c", root.file_name().unwrap().display()));
        for dir in [&elsewhere, &third] {
            let _ = std::fs::remove_dir_all(dir);
        }
        let (report, _) = planted_report(&root.join("old"), &root);

        app.stranded = Some(report.clone());
        let mut d = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        d.base_folder = elsewhere.display().to_string();
        d.migrate = true;
        app.library_settings = Some(d);
        app.apply_library_settings();
        assert_eq!(app.library.root, elsewhere, "the fixture moved the library");
        assert!(
            app.stranded.is_none(),
            "a clean migration clears the last report: {:?}",
            app.stranded
        );

        app.stranded = Some(report);
        let mut d = LibrarySettings::from_prefs(&app.prefs, &app.library.root);
        d.base_folder = third.display().to_string();
        d.migrate = false;
        app.library_settings = Some(d);
        app.apply_library_settings();
        assert_eq!(app.library.root, third, "the fixture moved the library");
        assert!(
            app.stranded.is_none(),
            "and so does a change that moves nothing: {:?}",
            app.stranded
        );

        for dir in [&root, &elsewhere, &third] {
            let _ = std::fs::remove_dir_all(dir);
        }
    }

    /// A retry refuses a report made for another library, and keeps it. flip: delete
    /// the `stranded.to != self.library.root` refusal → fails at "the file is where
    /// it was".
    #[test]
    fn a_retry_refuses_a_report_made_for_another_library() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "retry-other");
        let not_the_library = root.join("not-the-library");
        let (report, left) = planted_report(&root.join("old"), &not_the_library);
        app.stranded = Some(report.clone());

        app.retry_migration();
        assert!(left.exists(), "the file is where it was");
        assert!(
            !not_the_library.join("left-behind.mastik").exists(),
            "and nothing went to the folder that is not the library"
        );
        assert_eq!(app.stranded, Some(report), "and the list is kept");
        assert!(
            app.session.status().text.contains("not the library folder"),
            "and the refusal says why: {}",
            app.session.status().text
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A retry against an old folder that cannot be reached keeps the list (a down
    /// share is not an empty folder). flip: delete the `scan::readable` refusal →
    /// fails at "the list is kept".
    #[test]
    fn a_retry_against_an_unreachable_old_folder_keeps_the_list() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "retry-unreachable");
        let (mut report, _) = planted_report(&root.join("old"), &root);
        report.from = root.join("an-unplugged-drive");
        app.stranded = Some(report.clone());

        app.retry_migration();
        assert_eq!(app.stranded, Some(report), "the list is kept");
        assert!(
            app.session.status().text.contains("Could not reach"),
            "and the status says the folder was not there rather than empty: {}",
            app.session.status().text
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A retry with the library's own folder unreachable keeps the list and does not
    /// recreate the root. flip: delete the library-root refusal → fails at "the list
    /// is kept".
    #[test]
    fn a_retry_with_the_library_folder_unreachable_keeps_the_list() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "retry-root-gone");
        let old = root.with_file_name(format!("{}-old", root.file_name().unwrap().display()));
        let _ = std::fs::remove_dir_all(&old);
        let (report, left) = planted_report(&old, &root);
        app.stranded = Some(report.clone());
        std::fs::remove_dir_all(&root).unwrap();

        app.retry_migration();
        assert_eq!(app.stranded, Some(report), "the list is kept");
        assert!(left.exists(), "and the file is where it was");
        assert!(!root.exists(), "and nothing recreated the library's folder");
        let _ = std::fs::remove_dir_all(&old);
    }

    /// The stranded list shows `STRANDED_ROWS` names and says how many it did not.
    /// flip: remove the `.take` → fails at "the seventh is not drawn"; remove the
    /// "…and N more" block → fails at "and the rest are counted".
    #[test]
    fn the_stranded_list_is_capped_and_counts_the_rest() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "stranded-cap");
        let failed: Vec<PathBuf> = (1..=STRANDED_ROWS + 2)
            .map(|n| root.join("old").join(format!("stranded-{n}.mastik")))
            .collect();
        app.stranded = Some(Stranded {
            from: root.join("old"),
            to: root.clone(),
            failed,
        });
        app.library_settings = Some(LibrarySettings::from_prefs(&app.prefs, &app.library.root));

        let shown = galleys(&mut app, &ctx);
        let text = |needle: &str| shown.iter().any(|(_, _, t)| t.contains(needle));
        assert!(
            text(&format!("stranded-{STRANDED_ROWS}.mastik")),
            "the last row under the cap is drawn — the fixture reached the list"
        );
        assert!(
            !text(&format!("stranded-{}.mastik", STRANDED_ROWS + 1)),
            "the seventh is not drawn"
        );
        assert!(text("…and 2 more"), "and the rest are counted");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The header's controls are one row of one height, sharing one centre. flip:
    /// `VIEW_CELL_H` from `HEADER_CONTROL_H - 4.0` to `HEADER_CONTROL_H` → fails at
    /// the height assertion (the centre one stays green).
    #[test]
    fn the_header_controls_share_a_height_and_a_centre() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "header-row");
        app.dash.sort = SortBy::natural(Sort::Edited);
        // Not *Recent*, where the sort button is not drawn.
        app.dash.nav = Nav::All;

        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let mut full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
        for _ in 1..4 {
            full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
        }
        // The segmented track is the one rect exactly `VIEW_TRACK_W` wide.
        let track = full
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if (r.rect.width() - VIEW_TRACK_W).abs() < 0.5 => Some(r.rect),
                _ => None,
            })
            .expect("the grid/list track");
        // The sort button's ground is the rect holding its label.
        let label = full
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == Sort::Edited.label() => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("the sort button's label");
        // Bounded by height, or the central panel's ground matches.
        let button = full
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if r.rect.contains(label) && r.rect.height() <= HEADER_CONTROL_H =>
                {
                    Some(r.rect)
                }
                _ => None,
            })
            .expect("the sort button's ground");

        assert_eq!(
            (track.height(), button.height()),
            (HEADER_CONTROL_H, HEADER_CONTROL_H),
            "the view track and the sort button are the app's control height"
        );
        assert!(
            (track.center().y - button.center().y).abs() < 0.5,
            "the track sits at {:.1} and the sort button at {:.1}",
            track.center().y,
            button.center().y
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Drive one bare key press through one frame of the dashboard.
    fn press(app: &mut MastikApp, ctx: &egui::Context, key: egui::Key) {
        press_with(app, ctx, key, Default::default());
    }

    /// The same, for a chord. The modifiers go on the frame as well as the event:
    /// `InputState` takes `modifiers` from `Event::ModifiersChanged`, not from the
    /// `Event::Key`.
    fn press_with(
        app: &mut MastikApp,
        ctx: &egui::Context,
        key: egui::Key,
        modifiers: egui::Modifiers,
    ) {
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events: vec![egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers,
                }],
                ..Default::default()
            },
            modifiers,
        );
        let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        app.settle_open();
    }

    /// Opening a document whose file was deleted outside Mastik raises the card
    /// saying so instead of a tab, and closing it drops the document's card.
    /// flip: `dashboard_act` opening without the existence check → fails at "the
    /// card is up".
    #[test]
    fn a_document_gone_from_disk_is_reported_and_dropped() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "missing");
        let mut doc = mastik_core::Document::new(mastik_core::IdSource::new(7).mint());
        let path = store::file_document(&root, None, "Gone", &mut doc).unwrap();
        app.library.refresh();
        assert!(app.library.entry_at(&path).is_some(), "fixture: listed");
        std::fs::remove_file(&path).unwrap();
        let tabs = app.tabs.list.len();
        app.dashboard_act(Act::Open(path.clone()));
        app.settle_open();
        assert_eq!(app.tabs.list.len(), tabs, "no tab");
        assert_eq!(app.dash.missing.as_ref(), Some(&path), "the card is up");
        press(&mut app, &ctx, egui::Key::Enter);
        assert!(app.dash.missing.is_none(), "closed");
        assert!(
            app.library.entry_at(&path).is_none(),
            "dropped from the library"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The ⋮ menu answers the keyboard: `↓` walks its rows from the first, `Enter`
    /// runs the highlighted one, and neither reaches the library's own keys.
    /// flip: `anchored_menu` ignoring `MenuNav::Activate` → fails at "Enter runs it".
    #[test]
    fn the_file_menu_answers_the_arrows_and_enter() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "menu-keys");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Alpha", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.dash.menu_for = Some(path.clone());

        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(app.dash.menu_keys.highlight, Some(0), "Open, the first row");
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(app.dash.menu_keys.highlight, Some(1), "then Rename");
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.rename_entry.as_ref().map(|r| &r.0),
            Some(&path),
            "Enter runs it"
        );
        assert!(app.dash.menu_for.is_none(), "and the menu closes");
        assert_eq!(app.session.path, None, "the library's Enter opened nothing");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The arithmetic behind the arrow keys. flip: replace the `clamp` with a range
    /// test returning `None` off the end → fails at the short-last-row `Down`.
    #[test]
    fn the_arrows_step_in_reading_order_and_clamp_at_the_ends() {
        use egui::Key::{ArrowDown, ArrowLeft, ArrowRight, ArrowUp};
        // Six items in a four-wide grid: one full row and a short one.
        let g = |cur, key| arrow_target(cur, key, false, 4, &[], 6);
        assert_eq!(
            g(None, ArrowDown),
            Some(0),
            "the first press enters the grid at the top"
        );
        assert_eq!(g(None, ArrowUp), Some(5), "and from below, at the bottom");
        assert_eq!(
            g(Some(3), ArrowRight),
            Some(4),
            "right off the end of a row is the start of the next"
        );
        assert_eq!(g(Some(4), ArrowLeft), Some(3), "and left wraps back");
        assert_eq!(g(Some(1), ArrowDown), Some(5), "down is a whole row");
        assert_eq!(g(Some(5), ArrowUp), Some(1), "and up is that row back");
        assert_eq!(
            g(Some(2), ArrowDown),
            Some(5),
            "down from a column the short last row does not reach lands on the \
             last card rather than doing nothing"
        );
        assert_eq!(g(Some(0), ArrowUp), Some(0), "up on the top row stays put");
        assert_eq!(
            g(Some(5), ArrowDown),
            Some(5),
            "and down on the last card stays put"
        );
        // The list is one column wide: single vertical steps, no horizontals.
        let l = |cur, key| arrow_target(cur, key, true, 4, &[], 6);
        assert_eq!(l(Some(2), ArrowDown), Some(3));
        assert_eq!(l(Some(2), ArrowUp), Some(1));
        assert_eq!(
            l(Some(2), ArrowLeft),
            None,
            "a full-width row has nothing beside it"
        );
        assert_eq!(l(Some(2), ArrowRight), None);
        // The caller indexes `entries`: `None` on an empty list prevents a panic.
        assert_eq!(arrow_target(None, ArrowDown, false, 4, &[], 0), None);
        assert_eq!(arrow_target(Some(0), ArrowUp, true, 4, &[], 0), None);
    }

    /// Under day headings a row can end short; `Down` and `Up` step by the rows
    /// as laid, keeping the column where the next row reaches it.
    /// flip: `arrow_target` ignoring `rows` → fails at "into the next bucket".
    #[test]
    fn the_arrows_cross_a_day_heading_by_visual_row() {
        use egui::Key::{ArrowDown, ArrowUp};
        // Four wide: a bucket of one, then one of five laid as four and one.
        let rows = [(0, 0), (1, 0), (5, 0)];
        let g = |cur, key| arrow_target(cur, key, false, 4, &rows, 6);
        assert_eq!(g(Some(0), ArrowDown), Some(1), "into the next bucket");
        assert_eq!(
            g(Some(3), ArrowUp),
            Some(0),
            "up to the short row's last card"
        );
        assert_eq!(g(Some(2), ArrowDown), Some(5));
        assert_eq!(g(Some(5), ArrowUp), Some(1), "back up keeps the column");
    }

    /// Beside the continue card the rows start two columns in, and `Down` and
    /// `Up` across that seam keep the column on screen.
    /// flip: `arrow_target` ignoring a row's start column → fails at "and on into
    /// column two".
    #[test]
    fn the_arrows_cross_the_continue_rows_by_column() {
        use egui::Key::{ArrowDown, ArrowUp};
        // Five wide, the continue card spanning two: two rows of three beside
        // it, then full rows of five.
        let rows = [(0, 2), (3, 2), (6, 0), (11, 0)];
        let g = |cur, key| arrow_target(cur, key, false, 5, &rows, 14);
        assert_eq!(g(Some(0), ArrowDown), Some(3), "the card under it");
        assert_eq!(g(Some(3), ArrowDown), Some(8), "and on into column two");
        assert_eq!(g(Some(9), ArrowUp), Some(4), "up keeps column three");
        assert_eq!(
            g(Some(6), ArrowUp),
            Some(3),
            "under the continue card, up lands on the first card beside it"
        );
    }

    /// A list that shrank since the grid was last laid is never stepped past
    /// its end, though the rows still describe the longer one.
    /// flip: `arrow_target` keeping the rows that start past `len` → fails at
    /// "inside the list".
    #[test]
    fn the_arrows_stay_inside_a_list_that_shrank() {
        use egui::Key::ArrowDown;
        let rows = [(0, 0), (4, 0), (8, 0)];
        let to = arrow_target(Some(0), ArrowDown, false, 4, &rows, 3);
        assert!(to.is_some_and(|i| i < 3), "inside the list: {to:?}");
    }

    /// A menu whose rows change under its keyboard highlight drops it, so `Enter`
    /// cannot run the row that moved into its place (a kit's *Used in* arriving
    /// above *Delete*).
    /// flip: `anchored_menu` keeping the highlight when the rows change → fails at
    /// "nothing runs".
    #[test]
    fn a_menu_drops_its_highlight_when_its_rows_change() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let anchor = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(20.0, 20.0));
        let run = |keys: &mut MenuKeys, rows: usize, nav: Option<MenuNav>| {
            keys.nav = nav;
            let mut chosen = None;
            let _ = ctx.run_ui(egui::RawInput::default(), |ui| {
                let shape = MenuShape::plain(rows);
                let id = egui::Id::unique("menu-rows");
                chosen = anchored_menu(ui, id, anchor, 170.0, shape, keys, |_, _, _, _| {}).chosen;
            });
            chosen
        };
        let mut keys = MenuKeys::default();
        run(&mut keys, 8, None);
        run(&mut keys, 8, Some(MenuNav::Move(crate::menu::Step::Last)));
        assert_eq!(keys.highlight, Some(7), "on the last row");
        assert_eq!(
            run(&mut keys, 11, Some(MenuNav::Activate)),
            None,
            "nothing runs"
        );
        assert_eq!(keys.highlight, None);
        run(&mut keys, 11, Some(MenuNav::Move(crate::menu::Step::Last)));
        assert_eq!(
            run(&mut keys, 11, Some(MenuNav::Activate)),
            Some(10),
            "control: a highlight on rows that held still runs"
        );
    }

    /// `Down` is a row of whatever width the window made; a count of `0` steps one.
    /// flip: put a fixed 4 back in place of `grid_cols` → fails at "down is a row of
    /// six".
    #[test]
    fn the_arrows_step_a_row_of_the_grid_as_laid() {
        use egui::Key::ArrowDown;
        assert_eq!(
            arrow_target(Some(1), ArrowDown, false, 6, &[], 20),
            Some(7),
            "down is a row of six"
        );
        assert_eq!(
            arrow_target(Some(1), ArrowDown, false, 0, &[], 20),
            Some(2),
            "before any grid is drawn, a row of one"
        );
    }

    /// The grid holds as many columns as keep every card at `CARD_MAX_W` or narrower,
    /// and the cards fill the row; a narrow body is one column. flip: `floor` for
    /// `ceil` in `grid_cols` → fails at "no card is wider than the ceiling".
    #[test]
    fn the_grid_adds_columns_rather_than_stretching_cards() {
        for width in [
            120.0, 299.0, 300.0, 614.0, 900.0, 1242.0, 1243.0, 1600.0, 2400.0,
        ] {
            let w = card_width(width);
            let cols = grid_cols(width) as f32;
            assert!(
                w <= CARD_MAX_W + 1e-3,
                "no card is wider than the ceiling: {w} at {width}"
            );
            assert!(
                (cols * w + (cols - 1.0) * GRID_GAP - width).abs() < 1e-3,
                "and the row is filled exactly at {width}"
            );
        }
        let four = 4.0 * CARD_MAX_W + 3.0 * GRID_GAP;
        assert_eq!(grid_cols(four), 4, "exactly four at 300");
        assert_eq!(grid_cols(four + 1.0), 5, "one point more is a fifth column");
        assert_eq!(grid_cols(1600.0), 6, "the screenshot's width holds six");
        assert_eq!(grid_cols(100.0), 1, "and a narrow body is one column");
    }

    /// On the frame the search overlay closes its field is not drawn, so egui holds
    /// no focus; `search.is_some()` alone keeps that frame's arrow off the grid.
    /// Calls `dashboard_keys` with nothing drawn to reach that frame.
    /// flip: deleting `self.dash.search.is_some() ||` from `dashboard_keys` → fails
    /// at "an open search owns the arrows even with no field drawn".
    #[test]
    fn an_open_search_owns_the_keys_on_a_frame_its_field_is_not_drawn() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "keys-unfocused");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Alpha", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        let entries = app.visible_entries();
        assert!(!entries.is_empty(), "fixture: the library lists the file");

        let arrow = |app: &mut MastikApp| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events: vec![egui::Event::Key {
                    key: egui::Key::ArrowDown,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                ..Default::default()
            };
            let mut act = None;
            let _ = ctx.run_ui(input, |ui| {
                assert!(
                    !ui.ctx().egui_wants_keyboard_input(),
                    "fixture: nothing has focus"
                );
                app.dashboard_keys(ui.ctx(), &entries, &mut act);
            });
        };

        app.dash.search = Some(String::new());
        arrow(&mut app);
        assert_eq!(
            app.dash.selected, None,
            "an open search owns the arrows even with no field drawn"
        );

        // Control: the same frame with the search shut reaches the keymap.
        app.dash.search = None;
        arrow(&mut app);
        assert!(
            app.dash.selected.is_some(),
            "with no search the arrow selects"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Arrows move the selection, `Escape` puts it back, `Enter` opens it and `Delete`
    /// asks first — and none reaches the library while the search overlay, the file
    /// menu or the filter dropdown has the keyboard. The `search.is_some()` guard on
    /// its own is pinned by `an_open_search_owns_the_keys_on_a_frame_its_field_is_not_drawn`.
    /// flip: the guard back to `menu_for.is_some()` → fails at "the filter dropdown is open".
    #[test]
    fn the_keyboard_moves_the_selection_opens_it_and_asks_before_deleting() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "keys");
        let mut first = mastik_core::Document::new(app.session.ids.mint());
        let a = store::file_document(&root, None, "Alpha", &mut first).unwrap();
        let mut second = mastik_core::Document::new(app.session.ids.mint());
        let b = store::file_document(&root, None, "Beta", &mut second).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        // Two files written in one second have no order under the default sort.
        app.dash.sort = SortBy::natural(Sort::Name);
        assert_eq!(
            app.visible_entries()
                .iter()
                .map(|e| e.display_name())
                .collect::<Vec<_>>(),
            vec!["Alpha".to_string(), "Beta".to_string()],
            "the fixture is in the order the arrows are asserted against"
        );

        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(a.as_path()),
            "the first arrow enters the list"
        );
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(app.dash.selected.as_deref(), Some(b.as_path()));
        press(&mut app, &ctx, egui::Key::ArrowUp);
        assert_eq!(app.dash.selected.as_deref(), Some(a.as_path()));
        press(&mut app, &ctx, egui::Key::Escape);
        assert_eq!(
            app.dash.selected, None,
            "Escape is the keyboard's click on the empty body"
        );

        press(&mut app, &ctx, egui::Key::ArrowDown);
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.session.path.as_deref(),
            Some(a.as_path()),
            "Enter opens what is picked"
        );

        app.dash.selected = Some(b.clone());
        press(&mut app, &ctx, egui::Key::Delete);
        assert_eq!(
            app.dash.deleting.as_deref(),
            Some(b.as_path()),
            "Delete opens the confirmation rather than deleting"
        );
        assert!(b.exists(), "and nothing has been moved yet");

        // The guard: with the overlay up, the arrows are the search field's.
        app.dash.deleting = None;
        app.dash.selected = None;
        app.dash.search = Some(String::new());
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.selected, None,
            "an arrow key belongs to whatever owns the keyboard"
        );
        app.dash.search = None;

        // The ⋮ popup blocks the keymap and takes Escape.
        app.dash.menu_for = Some(a.clone());
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.selected, None,
            "the file menu is open, so the arrows are not the grid's"
        );
        press(&mut app, &ctx, egui::Key::Escape);
        assert_eq!(app.dash.menu_for, None, "and Escape shuts it");

        // Set before every press: with no project `project_filter` clears `filter_open`,
        // and the header clears it after `dashboard_keys` each frame.
        let open_dropdown = |app: &mut MastikApp| app.dash.filter_open = true;

        app.dash.selected = Some(a.clone());
        open_dropdown(&mut app);
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(a.as_path()),
            "the filter dropdown is open, so the arrows are not the grid's either"
        );
        open_dropdown(&mut app);
        press(&mut app, &ctx, egui::Key::Delete);
        assert_eq!(
            app.dash.deleting, None,
            "nor may Delete open the confirmation behind it"
        );
        open_dropdown(&mut app);
        press(&mut app, &ctx, egui::Key::Escape);
        assert!(!app.dash.filter_open, "Escape shuts the dropdown");
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(a.as_path()),
            "and spends itself doing so — the card cursor behind it survives, which \
             is the half that was measurably wrong rather than merely missing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `Ctrl+K` does not open the search from under a card or a menu that owns the
    /// keyboard (*New project*, the rename field, the sort menu). flip: drop
    /// `library_keys_are_free()` from `search_field`'s `chord` → fails at the first
    /// assertion; drop `library_menu_open()` → fails at "nor a library menu's".
    #[test]
    fn ctrl_k_does_not_steal_the_caret_from_a_card_that_owns_the_keyboard() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "ctrlk");
        app.dash.nav = Nav::All;
        let cmd = egui::Modifiers::COMMAND;

        app.dash.new_project = Some(Default::default());
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(
            app.dash.search, None,
            "the New project card owns the keyboard, so Ctrl+K is not the top \
             bar's — it used to open behind the backdrop and take the caret"
        );
        assert!(
            app.dash.new_project.is_some(),
            "and the card is still up, which is what makes the theft invisible"
        );
        app.dash.new_project = None;

        app.rename_entry = Some(Default::default());
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(app.dash.search, None, "nor the rename field's");
        assert!(
            app.rename_entry.is_some(),
            "and Ctrl+K does not close the rename — shortcuts.md does not list it \
             as a key that does"
        );
        app.rename_entry = None;

        app.dash.sort_open = true;
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(
            app.dash.search, None,
            "nor a library menu's, whose rows read the same Enter"
        );
        app.dash.sort_open = false;

        // Control: with nothing owning the keyboard the chord still opens the overlay.
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(
            app.dash.search.as_deref(),
            Some(""),
            "control: Ctrl+K still opens the search when nothing else wants the \
             keyboard"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The *Unsaved changes* cards, drawn above the library, own its keys too.
    /// flip: `library_keys_are_free` without `closing_tabs` → fails at "the tab
    /// card".
    #[test]
    fn the_unsaved_changes_cards_hold_the_librarys_keys() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "closing-keys");
        app.dash.nav = Nav::All;
        let cmd = egui::Modifiers::COMMAND;
        app.confirming_close = true;
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(app.dash.search, None, "the quit card");
        app.confirming_close = false;
        app.closing_tabs = app.tabs.list.iter().map(|t| t.id).take(1).collect();
        assert!(!app.closing_tabs.is_empty(), "fixture: a tab to close");
        press_with(&mut app, &ctx, egui::Key::K, cmd);
        assert_eq!(app.dash.search, None, "the tab card");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The search chord is `Ctrl` without Alt and without Shift (`input::resolve`
    /// does not run on this screen). flip: restore `i.modifiers.command` alone →
    /// fails at the first `Ctrl+Shift+K` assertion.
    #[test]
    fn the_search_chord_does_not_answer_to_alt_or_shift() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "searchmods");
        app.dash.nav = Nav::All;
        let cmd = egui::Modifiers::COMMAND;
        let shift = egui::Modifiers { shift: true, ..cmd };
        let alt = egui::Modifiers { alt: true, ..cmd };

        // Controls first: both plain chords really do open it.
        for k in [egui::Key::K, egui::Key::P] {
            app.dash.search = None;
            press_with(&mut app, &ctx, k, cmd);
            assert_eq!(
                app.dash.search.as_deref(),
                Some(""),
                "control: Ctrl+{k:?} is the chord and must still work"
            );
        }

        for (mods, name) in [(shift, "Shift"), (alt, "Alt")] {
            for k in [egui::Key::K, egui::Key::P] {
                app.dash.search = None;
                press_with(&mut app, &ctx, k, mods);
                assert_eq!(
                    app.dash.search, None,
                    "Ctrl+{name}+{k:?} is not listed and must not open the search"
                );
            }
        }

        let _ = std::fs::remove_dir_all(&root);
    }

    /// `Escape` under the search overlay closes the overlay and nothing else; bare
    /// `Escape` still clears the selection. flip: `key_pressed` in place of
    /// `consume_key` → fails at the surviving-selection assertion.
    #[test]
    fn escape_closes_the_search_overlay_without_clearing_the_keyboard_cursor() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "esc");
        let mut first = mastik_core::Document::new(app.session.ids.mint());
        let a = store::file_document(&root, None, "Alpha", &mut first).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.sort = SortBy::natural(Sort::Name);

        app.dash.selected = Some(a.clone());
        app.dash.search = Some("alp".to_string());
        press(&mut app, &ctx, egui::Key::Escape);
        assert_eq!(app.dash.search, None, "Escape closes the overlay");
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(a.as_path()),
            "and the keyboard cursor survives it — shortcuts.md §8a says the key \
             belongs to the overlay, which closes *instead*"
        );

        press(&mut app, &ctx, egui::Key::Escape);
        assert_eq!(
            app.dash.selected, None,
            "control: with nothing to close, Escape still drops the selection"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `F2` and `Ctrl+R` rename and `Ctrl+D` duplicates the keyboard cursor's
    /// document, and none is offered in the trash. Duplicate is asserted by count,
    /// not name. flip: drop `Ctrl+R`'s arm → fails at "Ctrl+R opens the same field";
    /// drop `!in_trash()` from `start_rename` → fails at the `F2` trash assertion.
    /// Dropping the guard from the `Ctrl+D` arm stays green (the trash is not in
    /// `library.entries`).
    #[test]
    fn f2_renames_and_ctrl_d_duplicates_the_keyboard_cursor_but_not_in_the_trash() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "verbs");
        let mut first = mastik_core::Document::new(app.session.ids.mint());
        let a = store::file_document(&root, None, "Alpha", &mut first).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.sort = SortBy::natural(Sort::Name);
        let cmd = egui::Modifiers::COMMAND;

        app.dash.selected = Some(a.clone());
        press(&mut app, &ctx, egui::Key::F2);
        assert_eq!(
            app.rename_entry
                .as_ref()
                .map(|(p, n, _)| (p.clone(), n.clone())),
            Some((a.clone(), "Alpha".to_string())),
            "F2 opens the field the ⋮'s Rename opens, pre-filled the same way"
        );
        assert_eq!(
            app.rename_entry.as_ref().map(|(_, _, focused)| *focused),
            Some(false),
            "and the caret latch starts down, which is the whole of D380's fix"
        );
        app.rename_entry = None;

        // `Ctrl+R` enters through the chord side of the `plain` gate.
        press_with(&mut app, &ctx, egui::Key::R, cmd);
        assert_eq!(
            app.rename_entry
                .as_ref()
                .map(|(p, n, _)| (p.clone(), n.clone())),
            Some((a.clone(), "Alpha".to_string())),
            "Ctrl+R opens the same field with the same text in it"
        );
        app.rename_entry = None;

        press_with(&mut app, &ctx, egui::Key::D, cmd);
        app.library.refresh();
        assert_eq!(
            app.library.entries.len(),
            2,
            "Ctrl+D left a second file behind"
        );

        // The trash: the same keys, the same selection, nothing offered.
        let trashed = store::trash(&root, &app.library.entry_at(&a).cloned().unwrap()).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::Trash;
        app.dash.selected = Some(trashed.clone());
        press(&mut app, &ctx, egui::Key::F2);
        assert_eq!(
            app.rename_entry, None,
            "renaming a trashed document renames what the purge is going to delete"
        );
        press_with(&mut app, &ctx, egui::Key::R, cmd);
        assert_eq!(
            app.rename_entry, None,
            "and the other spelling of the same verb obeys the same refusal — \
             which is what `start_rename` being one function is for"
        );
        press_with(&mut app, &ctx, egui::Key::D, cmd);
        assert_eq!(
            store::trashed(&root).len(),
            1,
            "and duplicating one would be Restore without its bookkeeping"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A library whose folder has gone says so, on the project nav (the harder one),
    /// and refuses to create a document in the hole. flip: ungate `new_file_into` →
    /// fails at "the empty state names the fault"; ungate `new_library_document` →
    /// fails at "Ctrl+N created nothing" (`create_dir_all` would succeed).
    #[test]
    fn a_missing_library_folder_says_so_instead_of_reading_as_empty() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "offline");
        seed(&mut app, "p-1", "Alps", Some("Alps"));
        app.dash.nav = Nav::Project("p-1".into());
        app.library.local.mark_opened("doc-1");
        // The unplugged drive.
        std::fs::remove_dir_all(&root).unwrap();
        app.library.refresh();

        let text = galleys(&mut app, &ctx)
            .into_iter()
            .map(|(_, _, t)| t)
            .collect::<Vec<_>>();
        assert!(
            text.iter().any(|t| t.contains("isn't available")),
            "the empty state names the fault: {text:?}"
        );
        assert!(
            !text.iter().any(|t| t.contains("New file in")),
            "and the card that promises a destination is not drawn"
        );

        press_with(&mut app, &ctx, egui::Key::N, egui::Modifiers::COMMAND);
        assert_eq!(
            app.session.path, None,
            "Ctrl+N created nothing — which is the point, since `create_dir_all` \
             would have succeeded and made a second library at the same path"
        );
        assert!(!root.exists(), "and the folder was not resurrected");
        let text = galleys(&mut app, &ctx)
            .into_iter()
            .map(|(_, _, t)| t)
            .collect::<Vec<_>>();
        assert!(
            text.iter().any(|t| t.contains("isn't available")),
            "out loud, rather than by doing nothing: {text:?}"
        );
    }

    /// Every failure and report the library screen writes is painted on it in the
    /// floating status bar (failure and info in different colours; none when quiet).
    /// flip: remove the `status_bar` call from `dashboard_ui` → fails at the first
    /// `Some(...)` assertion; swap `status_color`'s arms → fails at the
    /// failure-colour assertion.
    #[test]
    fn a_library_failure_is_painted_on_the_library_screen() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "status");

        let runs = |app: &mut MastikApp| {
            galleys(app, &ctx)
                .into_iter()
                .map(|(_, _, t)| t)
                .collect::<Vec<_>>()
        };

        let quiet = runs(&mut app);
        assert!(
            !quiet.iter().any(|t| t.contains("SENTINEL")),
            "the control: nothing has happened yet"
        );
        assert_eq!(
            status_message_color(&mut app, &ctx),
            None,
            "and nothing is marked on the bar either"
        );

        let fail_text = "SENTINEL-FAIL Rename failed: Access is denied.";
        app.session.fail(fail_text);
        assert_eq!(
            status_message_color(&mut app, &ctx),
            Some(theme::color::error()),
            "a failure on this screen has to be visible on this screen, in the \
             colour a failure takes"
        );
        assert_eq!(
            app.session.status().text,
            fail_text,
            "and the slot holds the whole sentence"
        );

        let info_text = "SENTINEL-INFO Imported 3 documents";
        // A later action's report, so a later frame's: in one frame it would join.
        app.session.next_status_pass();
        app.session.info(info_text);
        let lit = status_message_color(&mut app, &ctx).expect("a report is marked too");
        assert_ne!(
            lit,
            theme::color::error(),
            "and a report is not painted as a failure — on this screen the colour \
             is the only thing that separates them"
        );
        assert_eq!(app.session.status().text, info_text);

        // Absent, not a colourless dot, when there is nothing to say.
        app.session.info("");
        assert_eq!(status_message_color(&mut app, &ctx), None);
        assert_eq!(runs(&mut app).len(), quiet.len());

        // The latched unreadable records report through the same line.
        app.prefs.unreadable = true;
        app.report_unreadable_records();
        assert!(
            status_message_color(&mut app, &ctx).is_some(),
            "the bar is marked, which is what makes the sentence reachable at all"
        );
        assert!(
            app.session.status().text.contains("base folder"),
            "an unreadable record names itself, and names the field that matters: {}",
            app.session.status().text
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// On a narrow window a library failure is painted whole, wrapped, since
    /// nothing on the library screen can be hovered to read the rest.
    /// flip: `status_bar` truncating the library's message → fails at "painted
    /// whole".
    #[test]
    fn a_library_failure_reads_whole_on_a_narrow_window() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "narrow");
        let text = "Couldn't move “Quarterly report” to the trash: Access is denied.";
        app.session.fail(text);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(600.0, 700.0),
            )),
            ..Default::default()
        };
        let mut painted = None;
        for _ in 0..4 {
            let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
            painted = full.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.galley.clone()),
                _ => None,
            });
        }
        let galley = painted.expect("the failure is painted");
        assert!(!galley.elided, "painted whole");
        assert!(galley.rows.len() > 1, "wrapped, being too long for one row");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `Ctrl+N` files a new document in the project in front of you: the nav on the
    /// dashboard, the open document's project in the editor. Asserted by where the
    /// file landed on disk.
    #[test]
    fn ctrl_n_files_into_the_project_in_front_of_you() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "new-doc");
        // No `reload_projects` after the seed: it re-reads the file on disk, which has none.
        seed(&mut app, "p-1", "Alps", Some("Alps"));
        app.library.refresh();
        app.dash.nav = Nav::Project("p-1".into());
        // `headless` starts in `View::Editor`; start elsewhere so "opened" means something.
        app.view = crate::app::View::Dashboard;
        let cmd = egui::Modifiers::COMMAND;

        press_with(&mut app, &ctx, egui::Key::N, cmd);
        let made = app
            .session
            .path
            .clone()
            .expect("Ctrl+N opened what it made");
        assert_eq!(
            made.parent(),
            Some(root.join("Alps").as_path()),
            "the nav being viewed is the project it lands in"
        );
        assert_eq!(app.view, crate::app::View::Editor, "and it opens it");

        app.dash.nav = Nav::All;
        app.dispatch(&ctx, crate::input::Action::NewDocument);
        let second = app.session.path.clone().expect("a second document");
        assert_ne!(second, made, "a new file, not the one that was open");
        assert_eq!(
            second.parent(),
            Some(root.join("Alps").as_path()),
            "the open document's project, not the nav left behind on the dashboard"
        );

        app.session.path = None;
        app.dispatch(&ctx, crate::input::Action::NewDocument);
        assert_eq!(
            app.session.path.as_deref().and_then(|p| p.parent()),
            Some(root.as_path()),
            "unfiled, which is what None means everywhere else on this screen"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A sync client's copy wears the chip, in both views, and the document it
    /// copied does not. flip: drop the `conflict` branch from `file_card` → the grid
    /// assertion fails (the list draws from a different call site).
    #[test]
    fn a_conflict_copy_is_the_one_of_the_two_that_is_marked() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "conflict");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let original = store::file_document(&root, None, "Landing v4", &mut doc).unwrap();
        std::fs::copy(&original, root.join("landing-v4 (1).mastik")).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;

        let chips = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .filter(|(_, _, t)| t == Mark::Conflict.label())
                .count()
        };
        let names = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .filter(|(_, _, t)| t == "Landing v4")
                .count()
        };
        assert_eq!(
            names(&mut app, &ctx),
            2,
            "the fixture is two cards the list cannot otherwise tell apart"
        );
        assert_eq!(chips(&mut app, &ctx), 1, "exactly one of them is the copy");
        app.dash.list_view = true;
        assert_eq!(chips(&mut app, &ctx), 1, "and the list marks it too");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A document written by a newer build (well-formed JSON the loader refuses)
    /// wears the *UNREADABLE* mark in both views, and the healthy one beside it does
    /// not. The mark is learned when the cover renders. flip: drop
    /// `covers.unreadable` from `mark_of` → fails at 0 against 1.
    #[test]
    fn a_document_this_build_cannot_open_wears_the_mark_and_a_healthy_one_does_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "unreadable");
        let mut healthy = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Landing v4", &mut healthy).unwrap();
        let mut broken = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "From tomorrow", &mut broken).unwrap();

        // Well-formed JSON this loader refuses: a future build's schema version.
        let text = std::fs::read_to_string(&path).unwrap();
        let at = text.find("\"schema_version\":").unwrap();
        let end = at + text[at..].find(',').unwrap();
        std::fs::write(
            &path,
            format!("{}\"schema_version\":9999{}", &text[..at], &text[end..]),
        )
        .unwrap();

        app.library.refresh();
        app.dash.nav = Nav::All;
        let chips = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .filter(|(_, _, t)| t == Mark::Unreadable.label())
                .count()
        };
        assert_eq!(
            galleys(&mut app, &ctx)
                .into_iter()
                .filter(|(_, _, t)| t == "Landing v4" || t == "From tomorrow")
                .count(),
            2,
            "both documents are listed — hiding the broken one is the other bug"
        );
        // One pass queues the render; `settle` waits for it (the render is on a thread).
        let _ = chips(&mut app, &ctx);
        app.covers.settle(&ctx);
        assert_eq!(chips(&mut app, &ctx), 1, "exactly the broken one is marked");
        app.dash.list_view = true;
        assert_eq!(chips(&mut app, &ctx), 1, "and the list marks it too");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A document open in a tab wears the *Open* chip in both views, after its name
    /// in a list row, and the document beside it does not.
    /// flip: drop the `open_chip` call from the list row → fails at "the list".
    #[test]
    fn a_document_in_a_tab_wears_the_open_chip_in_both_views() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "open-chip");
        let mut open = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Landing v4", &mut open).unwrap();
        let mut shut = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Pricing", &mut shut).unwrap();
        app.library.refresh();
        app.begin_open(&path);
        app.settle_open();
        app.show_library();
        assert!(
            app.tab_of_path(&path).is_some(),
            "the fixture: one in a tab"
        );
        app.dash.nav = Nav::All;
        let chips = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .filter(|(_, _, t)| t == "Open")
                .collect::<Vec<_>>()
        };
        app.dash.list_view = false;
        assert_eq!(chips(&mut app, &ctx).len(), 1, "the grid marks exactly one");
        app.dash.list_view = true;
        let runs = galleys(&mut app, &ctx);
        let chip = chips(&mut app, &ctx);
        assert_eq!(chip.len(), 1, "the list marks exactly one");
        // The name is painted twice on the screen; one of them must be the chip's row.
        assert!(
            runs.iter()
                .filter(|(_, _, t)| t == "Landing v4")
                .any(|(at, size, _)| {
                    (chip[0].0.y + chip[0].1.y / 2.0 - (at.y + size.y / 2.0)).abs() < 2.0
                        && chip[0].0.x > at.x + size.x
                }),
            "on the open document's row, after its name"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A card off screen asks for no cover, and a card scrolled to (by
    /// `follow_selection`) asks on the frame it arrives. flip: drop the
    /// `is_rect_visible` gate → fails at "the last card is off screen".
    #[test]
    fn only_a_card_on_screen_asks_for_its_cover() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "cover-viewport");
        for i in 0..40 {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, &format!("Screen {i:02}"), &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        let order = app.visible_entries();
        assert_eq!(order.len(), 40, "the fixture: forty documents listed");
        let (first, last) = (&order[0], &order[39]);

        let _ = galleys(&mut app, &ctx);
        assert!(
            app.covers.asked_for(first),
            "the fixture: the first card is on screen and asks — or every card \
             answers `false` for a reason that is not the gate"
        );
        assert!(
            !app.covers.asked_for(last),
            "the last card is off screen and must not have asked"
        );
        let asked = order.iter().filter(|e| app.covers.asked_for(e)).count();
        assert!(
            asked < 40 / 2,
            "{asked} of 40 covers asked for with at most four rows on screen"
        );

        app.dash.selected = Some(last.path.clone());
        app.dash.scroll_to_selected = true;
        let _ = galleys(&mut app, &ctx);
        assert!(
            app.covers.asked_for(last),
            "a card scrolled to asks for its cover once it is on screen"
        );

        app.covers.settle(&ctx);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project card off screen asks for none of its mosaic (the other caller of
    /// `Covers::get`). flip: delete `project_mosaic`'s `is_rect_visible` return →
    /// fails at "the last project's mosaic is off screen".
    #[test]
    fn a_project_card_off_screen_asks_for_no_covers() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "mosaic-viewport");
        let mut docs = Vec::new();
        for i in 0..24 {
            let p = project::Project {
                id: format!("p-{i:02}"),
                name: format!("Project {i:02}"),
                color: project::PROJECT_COLORS[0].into(),
                folder: None,
                created: 0,
                archived: false,
                description: None,
            };
            app.library.projects.projects.push(p.clone());
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            let path =
                store::file_document(&root, Some(&p), &format!("Screen {i:02}"), &mut doc).unwrap();
            docs.push(path);
        }
        app.library.refresh();
        app.dash.nav = Nav::Recent;
        let entry = |app: &MastikApp, path: &PathBuf| {
            app.library
                .entries
                .iter()
                .find(|e| &e.path == path)
                .cloned()
                .expect("the fixture: every document is listed")
        };
        let (first, last) = (entry(&app, &docs[0]), entry(&app, &docs[23]));

        let _ = galleys(&mut app, &ctx);
        assert!(
            app.covers.asked_for(&first),
            "the fixture: the first project's mosaic is on screen and asks"
        );
        assert!(
            !app.covers.asked_for(&last),
            "the last project's mosaic is off screen and must not have asked"
        );
        app.covers.settle(&ctx);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The list view takes a cover's answer though no row asks for one: the
    /// `Covers::pass` call at the top of `dashboard_ui` is the only taker. The wait
    /// is a deadline, not `settle` (which takes answers itself). flip: delete the
    /// `self.covers.pass(ui.ctx())` line → fails at "a list frame took the answer no
    /// row asked for".
    #[test]
    fn the_list_view_takes_an_unreadable_answer_no_row_asks_for() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "pass-list");
        let mut broken = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "From tomorrow", &mut broken).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let at = text.find("\"schema_version\":").unwrap();
        let end = at + text[at..].find(',').unwrap();
        std::fs::write(
            &path,
            format!("{}\"schema_version\":9999{}", &text[..at], &text[end..]),
        )
        .unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = true;
        let entry = app
            .library
            .entries
            .iter()
            .find(|e| e.path == path)
            .cloned()
            .expect("the fixture: the document is listed");
        let chips = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .filter(|(_, _, t)| t == Mark::Unreadable.label())
                .count()
        };
        assert_eq!(
            chips(&mut app, &ctx),
            0,
            "the fixture: the scan calls it healthy and nothing has asked"
        );
        assert!(
            !app.covers.asked_for(&entry),
            "the fixture: the list asks for no covers"
        );

        let _ = app.covers.get(&ctx, &entry);
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !app.covers.unreadable(&entry) && std::time::Instant::now() < deadline {
            let _ = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(
            app.covers.unreadable(&entry),
            "a list frame took the answer no row asked for"
        );
        assert_eq!(chips(&mut app, &ctx), 1, "and the row wears the chip");
        app.covers.settle(&ctx);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The cover pass runs once a frame, before any card asks, counted through
    /// `Covers::take_calls`. flip: move `self.covers.pass` below
    /// `library_settings_modal` → fails at "the pass runs before any card asks"; call
    /// it twice → fails at "one cover pass a frame".
    #[test]
    fn the_cover_pass_runs_once_a_frame_before_any_card_asks() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "pass-order");
        for name in ["Pass A", "Pass B", "Pass C"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);

        let _ = app.covers.take_calls();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        let calls = app.covers.take_calls();

        assert!(
            calls.iter().filter(|c| **c == "get").count() >= 3,
            "the fixture: the three cards on screen each ask for a cover — or the \
             order below is about nothing; got {calls:?}"
        );
        assert_eq!(
            calls.iter().filter(|c| **c == "pass").count(),
            1,
            "one cover pass a frame; got {calls:?}"
        );
        assert_eq!(
            calls.first(),
            Some(&"pass"),
            "the pass runs before any card asks; got {calls:?}"
        );
        app.covers.settle(&ctx);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `remember_search` refuses a blank query, dedupes and promotes to the front,
    /// caps at `SEARCH_RECENTS`, persists (through `save_to`/`load_from`), and the
    /// rows reach the screen. flip: drop the `retain` → fails the promote assertion;
    /// `truncate(50)` → the cap; drop the empty-query guard → the blank one;
    /// `insert(0, ..)` → `push` fails at "newest first".
    #[test]
    fn a_remembered_search_is_deduped_promoted_capped_and_shown() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "recents");

        let list = |app: &MastikApp| app.library.local.recent_searches.clone();

        // The local index is unreachable under `cfg(test)`, so this holds by construction.
        assert!(
            list(&app).is_empty(),
            "a headless app's index is empty by construction, not by being cleared"
        );

        app.remember_search("   ");
        assert!(list(&app).is_empty(), "a blank query is not a search");

        for q in ["alpha", "beta", "gamma"] {
            app.remember_search(q);
        }
        assert_eq!(list(&app), vec!["gamma", "beta", "alpha"], "newest first");

        app.remember_search("alpha");
        assert_eq!(
            list(&app),
            vec!["alpha", "gamma", "beta"],
            "an old query moves to the front and is not duplicated"
        );

        for q in ["d", "e", "f"] {
            app.remember_search(q);
        }
        assert_eq!(
            list(&app),
            vec!["f", "e", "d", "alpha", "gamma"],
            "five, and the sixth-oldest is gone"
        );

        // Persistence, through an explicit path rather than the global one.
        let at = root.join("library.json");
        app.library.local.save_to(&at);
        let back = crate::library::cache::LocalIndex::load_from(&at);
        assert_eq!(
            back.recent_searches,
            list(&app),
            "the list is what survives a restart, which is the whole point of it"
        );

        app.dash.search = Some(String::new());
        let shown = galleys(&mut app, &ctx);
        for q in ["f", "e", "d", "alpha", "gamma"] {
            assert!(
                shown.iter().any(|(_, _, t)| t == q),
                "the recents row {q:?} was not drawn: {:?}",
                shown.iter().map(|(_, _, t)| t).collect::<Vec<_>>()
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The delete card says "for good" only in the Trash, in both body and title,
    /// asserted on the painted galleys in both navs. flip: `let purge = nav ==
    /// Nav::Trash` to `!=` → fails at the first assertion.
    #[test]
    fn the_delete_card_says_for_good_only_where_it_means_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "delete-wording");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Landing v4", &mut doc).unwrap();
        app.library.refresh();

        let said = |app: &mut MastikApp, ctx: &egui::Context, want: &str| {
            galleys(app, ctx)
                .into_iter()
                .any(|(_, _, t)| t.contains(want))
        };

        app.dash.nav = Nav::All;
        app.dash.deleting = Some(path.clone());
        assert!(
            said(&mut app, &ctx, "moves to Trash"),
            "a delete from the library is a move to the Trash and must say so"
        );
        assert!(
            !said(&mut app, &ctx, "cannot be undone"),
            "and must not borrow the permanent card's sentence"
        );
        assert!(said(&mut app, &ctx, "Delete file"), "nor its title");

        app.dash.nav = Nav::Trash;
        app.dash.deleting = Some(path);
        assert!(
            said(&mut app, &ctx, "cannot be undone"),
            "a delete from the Trash is permanent and must say so"
        );
        assert!(
            said(&mut app, &ctx, "Delete permanently"),
            "and the title has to agree with the body"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The *Delete its N file(s) too* switch reads the way it acts: asserted through
    /// `ui::switch_row_ink`, starting off (`keep_files: true`). flip: `!dp.keep_files`
    /// → `dp.keep_files` → fails at the muted-ink assertion.
    #[test]
    fn the_delete_project_switch_is_off_while_the_files_are_being_kept() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "delete-project-switch");
        app.dash.new_project = Some(NewProject {
            name: "Marketing".into(),
            folder: false,
            ..Default::default()
        });
        app.create_project();
        let project = app.library.projects.projects[0].clone();
        let id = project.id.clone();
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, Some(&project), "Landing v4", &mut doc).unwrap();
        app.library.refresh();

        app.dash.deleting_project = Some(DeleteProject {
            id: id.clone(),
            keep_files: true,
            transfer_to: None,
        });
        let row = |app: &mut MastikApp, ctx: &egui::Context| {
            galleys(app, ctx)
                .into_iter()
                .find(|(_, _, t)| t.starts_with("Delete its"))
        };
        let (_, _, label) = row(&mut app, &ctx).expect("the switch row is on the card");
        assert_eq!(
            label, "Delete its 1 file too",
            "the row counts the project's own documents"
        );

        let ink = |app: &mut MastikApp, ctx: &egui::Context| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                ..Default::default()
            };
            let mut found = None;
            // Thirty passes: a modal `Area` fades in, scaling every colour until settled.
            for _ in 0..30 {
                let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
                found = full.shapes.iter().find_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with("Delete its") => {
                        Some(t.fallback_color)
                    }
                    _ => None,
                });
            }
            found.expect("the switch row is painted")
        };
        assert_eq!(
            ink(&mut app, &ctx),
            crate::ui::switch_row_ink(false),
            "keep_files is the default, so the switch is off and the label is muted"
        );

        if let Some(dp) = app.dash.deleting_project.as_mut() {
            dp.keep_files = false;
        }
        assert_eq!(
            ink(&mut app, &ctx),
            crate::ui::switch_row_ink(true),
            "and turning it on is what says the files go with the project"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Stepping down past the bottom of the viewport brings the card with it. Twenty
    /// documents keep the fifth row well below the fold. flip: delete the
    /// `follow_selection` call from `file_card` → the label stays far below the fold.
    #[test]
    fn arrowing_off_the_bottom_of_the_grid_scrolls_the_card_into_view() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "scroll");
        for i in 1..=20 {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, &format!("Doc {i:02}"), &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.sort = SortBy::natural(Sort::Name);
        assert_eq!(app.visible_entries().len(), 20);

        for _ in 0..5 {
            press(&mut app, &ctx, egui::Key::ArrowDown);
        }
        let runs = galleys(&mut app, &ctx);
        assert_eq!(
            app.dash
                .selected
                .as_ref()
                .and_then(|p| p.file_stem())
                .and_then(|s| s.to_str()),
            Some("doc-17"),
            "five presses is four rows down from the first card"
        );
        // The body's own bottom, not the window's.
        let (_, y) = run_at(&runs, "Doc 17");
        assert!(
            y < SCREEN.y - 20.0,
            "the fifth row scrolled into view rather than staying below the fold \
             (the card's name is at y={y:.0})"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// `Enter` will not open a document in the trash (the click shares `can_open`, but
    /// egui's double-click window is wall-clock). flip: `can_open` returning `true`
    /// → fails at the second assertion.
    #[test]
    fn nothing_opens_a_document_out_of_the_trash() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "trashopen");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Alpha", &mut doc).unwrap();
        app.library.refresh();
        app.trash_or_purge(&path);
        app.dash.nav = Nav::Trash;
        let trashed = app.visible_entries();
        assert_eq!(trashed.len(), 1, "the fixture is a document in the trash");

        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.selected.as_deref(),
            Some(trashed[0].path.as_path()),
            "a trashed document can still be picked out — Delete and Restore need it"
        );
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.session.path, None,
            "but Enter does not put the editor on a file inside .trash"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The centre of the ⋮ menu row whose painted label is exactly `label` (*Delete*
    /// is a prefix of *Delete permanently*).
    fn menu_row_centre(app: &mut MastikApp, ctx: &egui::Context, label: &str) -> egui::Pos2 {
        let painted = galleys(app, ctx);
        let Some((pos, size, _)) = painted.iter().find(|(_, _, t)| t == label) else {
            let all: Vec<&str> = painted.iter().map(|(_, _, t)| t.as_str()).collect();
            panic!("no menu row {label:?} on screen; painted: {all:?}");
        };
        egui::pos2(pos.x + size.x / 2.0, pos.y + size.y / 2.0)
    }

    /// *Delete* from the ⋮ menu raises the confirmation card and does not trash the
    /// document. flip: `Act::Trash(path) if !trashed` → `if trashed` → fails at the
    /// `deleting` assertion.
    #[test]
    fn delete_from_the_file_menu_raises_the_card_rather_than_trashing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "filemenu-del");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Alpha", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        assert_eq!(
            app.visible_entries().len(),
            1,
            "the fixture is one document"
        );

        app.dash.menu_for = Some(path.clone());
        let row = menu_row_centre(&mut app, &ctx, "Delete");
        click_at(&mut app, &ctx, row);

        assert_eq!(
            app.dash.deleting.as_deref(),
            Some(path.as_path()),
            "the row opens the confirmation rather than becoming an act"
        );
        app.library.refresh();
        app.dash.nav = Nav::All;
        assert_eq!(
            app.visible_entries().len(),
            1,
            "and nothing was trashed on the way"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The ⋮ menu's rules: a trashed document gets two rows and neither is *Open*;
    /// *Star*/*Unstar* follows `is_starred`; *Move to project* opens the sheet.
    /// flip: delete the `("Open", …)` row → fails at "the
    /// ordinary menu offers Open"; invert `if starred` → fails at the
    /// `menu_row_centre("Star")` lookup.
    #[test]
    fn the_file_menu_reads_the_trash_the_star_and_the_move_sheet() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "filemenu-rows");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, None, "Alpha", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;

        app.dash.menu_for = Some(path.clone());
        let star = menu_row_centre(&mut app, &ctx, "Star");
        click_at(&mut app, &ctx, star);
        let entry = app.visible_entries()[0].clone();
        assert!(app.is_starred(&entry), "the row starred it");
        app.dash.menu_for = Some(path.clone());
        let _ = menu_row_centre(&mut app, &ctx, "Unstar");

        app.dash.menu_for = Some(path.clone());
        let move_to = menu_row_centre(&mut app, &ctx, "Move to project");
        click_at(&mut app, &ctx, move_to);
        assert_eq!(
            app.dash.moving.as_deref(),
            Some(path.as_path()),
            "the row opens the sheet rather than moving anything"
        );
        app.dash.moving = None;

        // All six ordinary rows first: the absence assertions below need the presence.
        // `Unstar`, because the click above starred it.
        app.dash.menu_for = Some(path.clone());
        let ordinary: Vec<String> = galleys(&mut app, &ctx)
            .into_iter()
            .map(|(_, _, t)| t)
            .collect();
        for row in [
            "Open",
            "Rename",
            "Duplicate",
            "Unstar",
            "Move to project",
            "Delete",
        ] {
            assert!(
                ordinary.iter().any(|t| t == row),
                "the ordinary menu offers {row}: {ordinary:?}"
            );
        }

        // The trash's two rows, and the four the ordinary menu has that it does not.
        app.trash_or_purge(&path);
        app.library.refresh();
        app.dash.nav = Nav::Trash;
        let trashed = app.visible_entries();
        assert_eq!(trashed.len(), 1, "the fixture is a document in the trash");
        app.dash.menu_for = Some(trashed[0].path.clone());
        let painted: Vec<String> = galleys(&mut app, &ctx)
            .into_iter()
            .map(|(_, _, t)| t)
            .collect();
        for present in ["Restore", "Delete permanently"] {
            assert!(
                painted.iter().any(|t| t == present),
                "the trash menu offers {present}: {painted:?}"
            );
        }
        for absent in ["Open", "Rename", "Duplicate", "Star", "Unstar", "Delete"] {
            assert!(
                !painted.iter().any(|t| t == absent),
                "the trash menu must not offer {absent}: {painted:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project's grid ends in the dashed *New file* card, in the next cell of the
    /// last row, creating a document filed in that project; no other nav has one.
    /// flip: `file_grid` back to `entries.chunks(cols)` plus a trailing card → both
    /// position assertions fail; the x is the stronger.
    #[test]
    fn a_project_grid_ends_in_a_new_file_card_and_nothing_else_does() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "newfile");
        app.dash.new_project = Some(NewProject {
            name: "Kestrel".into(),
            folder: false,
            ..Default::default()
        });
        app.create_project();
        let id = app.library.projects.projects[0].id.clone();
        let project = app.library.projects.projects[0].clone();
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, Some(&project), "Alpha", &mut doc).unwrap();
        app.library.refresh();

        app.dash.nav = Nav::All;
        let runs = galleys(&mut app, &ctx);
        assert!(
            !in_body(&runs, "New file") && !in_body(&runs, "New file in Kestrel"),
            "*All files* has no project to put a new document in, so it offers none"
        );

        app.dash.nav = Nav::Project(id.clone());
        let runs = galleys(&mut app, &ctx);
        let (name_x, name_y) = run_at(&runs, "Alpha");
        let (card_x, card_y) = run_at(&runs, "New file in Kestrel");
        assert!(
            (card_y - name_y).abs() < CARD_THUMB_H,
            "and it is on that row rather than under it ({name_y:.0} vs {card_y:.0})"
        );
        assert!(
            card_x > name_x + 200.0,
            "the card finishes the row the one file started: the file's name is at \
             {name_x:.0} and the card's label at {card_x:.0}"
        );

        // The list says only *New file*; the heading names the project.
        app.dash.list_view = true;
        let runs = galleys(&mut app, &ctx);
        assert!(in_body(&runs, "New file"), "the list has the row");
        app.dash.list_view = false;

        let at = card_centre(&mut app, &ctx, "New file in Kestrel");
        click_at(&mut app, &ctx, at);
        app.library.refresh();
        let filed: Vec<String> = app
            .library
            .entries
            .iter()
            .filter(|e| e.meta.project.as_deref() == Some(id.as_str()))
            .map(|e| e.display_name())
            .collect();
        assert_eq!(
            filed.len(),
            2,
            "the card filed a second document into the project: {filed:?}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An empty project shows the card instead of the empty state, and a project
    /// whose id no longer resolves shows the empty state instead of a card
    /// promising a destination that is not there.
    #[test]
    fn an_empty_project_offers_the_card_and_a_dangling_one_does_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "emptyproject");
        app.dash.new_project = Some(NewProject {
            name: "Kestrel".into(),
            folder: false,
            ..Default::default()
        });
        app.create_project();
        let id = app.library.projects.projects[0].id.clone();

        app.dash.nav = Nav::Project(id);
        let runs = galleys(&mut app, &ctx);
        assert!(
            runs.iter().any(|(_, _, t)| t == "New file in Kestrel"),
            "an empty project is a place to make the first file, not a dead end"
        );
        assert!(
            !runs.iter().any(|(_, _, t)| t == "No files here yet."),
            "so the library's empty state does not also appear"
        );

        app.dash.nav = Nav::Project("0f9c2b7a4e".into());
        let runs = galleys(&mut app, &ctx);
        assert!(
            !in_body(&runs, "New file"),
            "a project that cannot be looked up is not a destination"
        );
        assert!(
            runs.iter().any(|(_, _, t)| t == "No files here yet."),
            "and the empty state is what is left"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The mosaic's one-, two-, three- and five-file layouts come from one rule; the
    /// full-height assertions carry the weight. flip: drop the `2 * col >= n` arm →
    /// fails at two files (the second cell comes back half height).
    #[test]
    fn a_project_mosaic_lays_out_four_shapes_from_one_rule() {
        // 200 × 118 with a 7pt gutter: a two-column split is 96.5, three is 62.
        let box_ = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(200.0, 118.0));
        let half = (118.0 - MOSAIC_GAP) / 2.0;
        let shape = |n: usize| {
            mosaic_cells(n, box_)
                .into_iter()
                .map(|c| (c.left(), c.top(), c.width(), c.height()))
                .collect::<Vec<_>>()
        };

        assert_eq!(shape(0), [], "an empty project draws no mosaic at all");
        assert_eq!(
            shape(1),
            [(0.0, 0.0, 200.0, 118.0)],
            "one file fills the box"
        );
        assert_eq!(
            shape(2),
            [(0.0, 0.0, 96.5, 118.0), (103.5, 0.0, 96.5, 118.0)],
            "two are two tall columns, not one tall and one half"
        );
        assert_eq!(
            shape(3),
            [
                (0.0, 0.0, 96.5, 118.0),
                (103.5, 0.0, 96.5, half),
                (103.5, half + MOSAIC_GAP, 96.5, half),
            ],
            "three is one tall and two stacked"
        );
        let five = shape(5);
        assert_eq!(five.len(), 5);
        assert_eq!(five[0], (0.0, 0.0, 62.0, 118.0), "five files' big cell");
        assert_eq!(
            five.iter().filter(|c| c.3 == 118.0).count(),
            1,
            "and nothing else is full height once both columns are paired"
        );
        assert_eq!(
            five.iter().map(|c| c.0).collect::<Vec<_>>(),
            [0.0, 69.0, 69.0, 138.0, 138.0],
            "two per column, left to right"
        );

        // Four: three columns, the last full height.
        let four = shape(4);
        assert_eq!(four[3], (138.0, 0.0, 62.0, 118.0));
    }

    /// The search dropdown answers the arrows and `Enter` takes the row they are on;
    /// unsteered, `Enter` takes the first *document* match, not row zero. flip: remove
    /// the file matches' `sort_entries` → fails at "the most recently edited document
    /// is the one Enter opens". A plain `key_pressed` for `consume_key` stays green
    /// (it only moves the caret).
    #[test]
    fn the_search_arrows_move_the_highlight_and_enter_takes_the_row_it_is_on() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-keys");
        seed(&mut app, "p-1", "Alps", None);
        let mut paths = Vec::new();
        for name in ["Alpha", "Alpine"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            paths.push(store::file_document(&root, None, name, &mut doc).unwrap());
        }
        app.library.refresh();
        app.dash.search = Some("alp".into());
        let _ = galleys(&mut app, &ctx);
        assert_eq!(
            app.dash.search_row, None,
            "nothing has been steered yet, which is not the same as row zero"
        );

        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.search_row,
            Some(2),
            "one step down from the first *file* row, not from the project above it"
        );
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(
            app.dash.search_row,
            Some(2),
            "and the last row is the last row — clamped, like the grid's arrows"
        );
        for _ in 0..4 {
            press(&mut app, &ctx, egui::Key::ArrowUp);
        }
        assert_eq!(app.dash.search_row, Some(0), "clamped at the top too");

        // Row 0 is the project, so Enter navigates rather than opening.
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(app.dash.nav, Nav::Project("p-1".into()));
        assert!(
            app.dash.search.is_none(),
            "and the overlay closes behind it"
        );
        assert!(
            app.session.path.is_none(),
            "a project row opens no document"
        );

        // Unsteered, Enter takes the most recently edited document; stamps are set, as
        // two writes can land either side of a second.
        let stamp = |path: &std::path::Path, secs: u64| {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        let enter_opens = |app: &mut MastikApp| {
            app.library.refresh();
            app.dash.search = Some("alp".into());
            app.dash.search_row = None;
            let _ = galleys(app, &ctx);
            press(app, &ctx, egui::Key::Enter);
            app.session.path.clone()
        };
        // *Alpine* edited later: it is first, though *Alpha* sorts first by name.
        stamp(&paths[0], 1_700_000_000);
        stamp(&paths[1], 1_700_086_400);
        assert_eq!(
            enter_opens(&mut app).as_deref(),
            Some(paths[1].as_path()),
            "the most recently edited document is the one Enter opens"
        );
        // The same second: the name decides, so no folder's order can.
        stamp(&paths[1], 1_700_000_000);
        assert_eq!(
            enter_opens(&mut app).as_deref(),
            Some(paths[0].as_path()),
            "and a tie goes to the name, whatever order the folder lists them in"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A steered highlight stays on its document when one the index reads
    /// meanwhile sorts in above it, and `Enter` opens the one it was put on.
    /// flip: `search_results` steering by row number alone → fails at "the
    /// document it was steered onto".
    #[test]
    fn a_steered_search_row_follows_its_document_as_the_index_fills() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-steer");
        let mut paths = Vec::new();
        for (name, at) in [("Alpha", 1_700_086_400), ("Beta", 1_700_000_000)] {
            // Each holds the text *Pay now, safely*.
            let mut doc = crate::library::index::tests::doc();
            let path = store::file_document(&root, None, name, &mut doc).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))
                .unwrap();
            paths.push(path);
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        app.dash.search = Some("pay".into());
        let _ = galleys(&mut app, &ctx);
        press(&mut app, &ctx, egui::Key::ArrowDown);
        assert_eq!(app.dash.search_row, Some(1), "steered onto Beta");

        // A frame called *Pay* is an exact match, which sorts above both texts.
        let mut ids = mastik_core::IdSource::new(0x5EE);
        let mut gamma = mastik_core::Document::new(ids.mint());
        let page = gamma.first_page();
        gamma
            .apply(&mastik_core::Transaction(vec![
                mastik_core::Operation::CreateNode {
                    id: ids.mint(),
                    parent: page,
                    index: 0,
                    kind: mastik_core::NodeKind::Artboard {
                        size: mastik_core::kurbo::Size::new(10.0, 10.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: Some("Pay".into()),
                },
            ]))
            .unwrap();
        store::file_document(&root, None, "Gamma", &mut gamma).unwrap();
        app.library.refresh();
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let order: Vec<String> = app
            .search_matches(&search::words("pay"))
            .iter()
            .map(|m| m.entry.display_name())
            .collect();
        assert_eq!(order, ["Gamma", "Alpha", "Beta"], "the fixture's order");
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.session.path.as_deref(),
            Some(paths[1].as_path()),
            "the document it was steered onto"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A steered document pushed past the dropdown's cap drops the steer, so
    /// `Enter` does not open the document now at its old row.
    /// flip: `search_results` falling back to the steered row's number → fails
    /// at "no document opens".
    #[test]
    fn a_steered_search_row_pushed_past_the_cap_is_let_go() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-steer-cap");
        // Each holds the text *Pay now, safely*; newest first.
        for i in 0..=SEARCH_MAX {
            let mut doc = crate::library::index::tests::doc();
            let path = store::file_document(&root, None, &format!("Doc {i}"), &mut doc).unwrap();
            let at = 1_700_100_000 - 1_000 * i as u64;
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))
                .unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        app.dash.search = Some("pay".into());
        let _ = galleys(&mut app, &ctx);
        press(&mut app, &ctx, egui::Key::ArrowUp);
        let last = format!("Doc {}", SEARCH_MAX - 1);
        let shown = app.search_matches(&search::words("pay"));
        assert_eq!(shown[SEARCH_MAX - 1].entry.display_name(), last);
        assert_eq!(
            app.dash.search_steered,
            Some(SearchRowKey::File(shown[SEARCH_MAX - 1].entry.path.clone())),
            "steered from Show all onto the last row shown"
        );

        // A frame called *Pay* is an exact match, which sorts above every text.
        let mut ids = mastik_core::IdSource::new(0x5EF);
        let mut gamma = mastik_core::Document::new(ids.mint());
        let page = gamma.first_page();
        gamma
            .apply(&mastik_core::Transaction(vec![
                mastik_core::Operation::CreateNode {
                    id: ids.mint(),
                    parent: page,
                    index: 0,
                    kind: mastik_core::NodeKind::Artboard {
                        size: mastik_core::kurbo::Size::new(10.0, 10.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: Some("Pay".into()),
                },
            ]))
            .unwrap();
        store::file_document(&root, None, "Gamma", &mut gamma).unwrap();
        app.library.refresh();
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let found = app.search_matches(&search::words("pay"));
        assert_eq!(
            found[0].entry.display_name(),
            "Gamma",
            "the fixture's order"
        );
        assert_eq!(
            found[SEARCH_MAX].entry.display_name(),
            last,
            "pushed past the cap"
        );
        press(&mut app, &ctx, egui::Key::Enter);
        assert!(app.session.path.is_none(), "no document opens");
        assert_eq!(
            app.dash.search_page.as_deref(),
            Some("pay"),
            "Enter takes Show all"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// On *Kits* a kit's card says how many documents use it once the index has
    /// read them all, and its ⋮ menu lists them under *Used in* with the version
    /// each took.
    /// flip: `Facts::of` skipping the vault → fails at the card line ("Not used
    /// yet").
    #[test]
    fn a_kit_says_who_uses_it() {
        use crate::kits::picker::tests::{app_on, file_kit, temp_root};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let dir = temp_root("kit-usage");
        let (kit, _, badge) = file_kit(&dir);
        let mut app = app_on(&ctx, dir.clone());
        let published = app
            .library
            .entries
            .iter()
            .find(|e| e.meta.id.as_deref() == Some(kit.as_str()))
            .and_then(|e| mastik_core::io::load(&std::fs::read(&e.path).unwrap()).ok())
            .and_then(|d| d.published().cloned())
            .expect("the kit is published");
        let mut notes = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&dir, None, "Notes", &mut notes).unwrap();
        let mut ids = mastik_core::IdSource::new(0xBF);
        let page = notes.first_page();
        let (tx, _) =
            mastik_core::kit::insert(&notes, &mut ids, &kit, 4, &published, badge, page).unwrap();
        notes.apply(&tx).unwrap();
        store::write_document(&path, &notes).unwrap();
        app.go_to_dashboard();
        app.library.refresh();
        app.dash.nav = Nav::Kits;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let entry = app
            .library
            .entries
            .iter()
            .find(|e| e.meta.id.as_deref() == Some(kit.as_str()))
            .unwrap()
            .clone();
        assert_eq!(app.card_line(&entry), "v4 · Used in 1 document");
        let rows = app.kit_users_rows(&entry);
        assert!(
            matches!(rows.as_slice(), [FileRow::User(name, 4, p)] if name == "Notes" && *p == path),
            "Notes, at the version it took"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A kit nobody uses says so on its card; one used by six lists the four most
    /// recently edited under *Used in* and counts the rest.
    /// flip: `kit_users_rows` dropping `.take(KIT_USERS_SHOWN)` → fails at "four,
    /// newest first".
    #[test]
    fn a_kits_users_are_capped_newest_first() {
        use crate::kits::picker::tests::{app_on, file_kit, temp_root};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let dir = temp_root("kit-usage-cap");
        let (kit, _, badge) = file_kit(&dir);
        let mut app = app_on(&ctx, dir.clone());
        let kit_entry = |app: &MastikApp| {
            app.library
                .entries
                .iter()
                .find(|e| e.meta.id.as_deref() == Some(kit.as_str()))
                .unwrap()
                .clone()
        };
        let published = mastik_core::io::load(&std::fs::read(&kit_entry(&app).path).unwrap())
            .ok()
            .and_then(|d| d.published().cloned())
            .expect("the kit is published");
        app.go_to_dashboard();
        app.library.refresh();
        app.dash.nav = Nav::Kits;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        assert_eq!(app.card_line(&kit_entry(&app)), "v4 · Not used yet");

        for i in 0..6u64 {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            let name = format!("User {i}");
            let path = store::file_document(&dir, None, &name, &mut doc).unwrap();
            let mut ids = mastik_core::IdSource::new(0xC0 + i);
            let page = doc.first_page();
            let (tx, _) =
                mastik_core::kit::insert(&doc, &mut ids, &kit, 4, &published, badge, page).unwrap();
            doc.apply(&tx).unwrap();
            store::write_document(&path, &doc).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000 + i * 60),
                )
                .unwrap();
        }
        app.library.refresh();
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let entry = kit_entry(&app);
        assert_eq!(app.card_line(&entry), "v4 · Used in 6 documents");
        let rows = app.kit_users_rows(&entry);
        let names: Vec<&str> = rows
            .iter()
            .filter_map(|r| match r {
                FileRow::User(name, _, _) => Some(name.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            names,
            ["User 5", "User 4", "User 3", "User 2"],
            "four, newest first"
        );
        assert!(
            matches!(rows.last(), Some(FileRow::More(2))),
            "and the other two counted"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Over a card of two pages the pointer's half picks the page: the right half
    /// shows the second page's name and asks for its cover, the caption holds it,
    /// an empty page's answer ends the wait, and leaving goes back to the rest
    /// cover at once.
    /// flip: `hover_pages` keeping drafts → fails at "the draft is skipped";
    /// `file_card` stepping from the pointer anywhere on the card → fails at "over
    /// the caption the page holds".
    #[test]
    fn a_card_steps_through_its_pages_under_the_pointer() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "page-hover");
        let mut ids = mastik_core::IdSource::new(0x9A6E);
        let mut doc = mastik_core::Document::new(ids.mint());
        let pages = [("Cart", false), ("Scratch", true), ("Receipt", false)];
        let ops = pages
            .iter()
            .enumerate()
            .map(|(i, (name, draft))| mastik_core::Operation::AddPage {
                id: ids.mint(),
                index: i + 1,
                name: (*name).into(),
                ground: None,
                draft: *draft,
                modes: Vec::new(),
                flows: Vec::new(),
                play: Default::default(),
            })
            .collect();
        doc.apply(&mastik_core::Transaction(ops)).unwrap();
        store::file_document(&root, None, "Checkout", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let entry = app.library.entries[0].clone();
        let names: Vec<String> = app
            .hover_pages(&entry)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(
            names.len(),
            3,
            "the first page and two more, the draft is skipped"
        );
        assert!(
            !names.contains(&"Scratch".to_string()),
            "the draft is skipped"
        );

        // The card's name sits 15 under the cover; the cover's right end is the
        // last page's strip.
        let (name_at, _, _) = galleys(&mut app, &ctx)
            .into_iter()
            .find(|(_, _, t)| t == "Checkout")
            .unwrap();
        let over = egui::pos2(name_at.x + 180.0, name_at.y - 60.0);
        let hover = |app: &mut MastikApp, at: egui::Pos2| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events: vec![egui::Event::PointerMoved(at)],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
            galleys(app, &ctx)
        };
        let runs = hover(&mut app, over);
        assert!(
            runs.iter().any(|(_, _, t)| t == "Receipt"),
            "the right end shows the last page's name"
        );
        // The caption's left end, under the first page's strip.
        let runs = hover(&mut app, egui::pos2(name_at.x + 4.0, name_at.y + 6.0));
        assert!(
            runs.iter().any(|(_, _, t)| t == "Receipt"),
            "over the caption the page holds"
        );
        // *Receipt* has nothing on it: its answer is no picture, and no longer owed.
        let receipt = cover::Shot::Page(app.hover_pages(&entry)[2].id.clone());
        app.covers.settle(&ctx);
        assert!(
            !app.covers.pending(&entry, &receipt),
            "an empty page is answered, so its card stops spinning"
        );
        let runs = hover(&mut app, egui::pos2(5.0, 5.0));
        assert!(
            !runs.iter().any(|(_, _, t)| t == "Receipt"),
            "and leaving shows none"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A card of more pages than `HOVER_PAGES_MAX` steps through its first ones.
    /// flip: `hover_pages` dropping `.take(HOVER_PAGES_MAX)` → fails at "capped".
    #[test]
    fn a_card_steps_through_its_first_pages_only() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "page-hover-cap");
        let mut ids = mastik_core::IdSource::new(0x9A6F);
        let mut doc = mastik_core::Document::new(ids.mint());
        let ops = (1..7)
            .map(|i| mastik_core::Operation::AddPage {
                id: ids.mint(),
                index: i,
                name: format!("Step {i}"),
                ground: None,
                draft: false,
                modes: Vec::new(),
                flows: Vec::new(),
                play: Default::default(),
            })
            .collect();
        doc.apply(&mastik_core::Transaction(ops)).unwrap();
        store::file_document(&root, None, "Wizard", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let entry = app.library.entries[0].clone();
        assert_eq!(app.index.get(&entry).unwrap().pages.len(), 7);
        let pages = app.hover_pages(&entry);
        assert_eq!(pages.len(), HOVER_PAGES_MAX, "capped");
        assert_eq!(pages[1].name, "Step 1", "at the first ones");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Recent* offers the last document opened here as *Continue*, saying the
    /// page and zoom it was left at, and not while a tab holds it.
    /// flip: `continue_entry` ignoring the open tab → fails at "not while a tab
    /// holds it".
    #[test]
    fn recent_offers_to_continue_the_last_document() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "continue");
        let mut doc = crate::library::index::tests::doc();
        let page = doc.first_page().to_wire();
        let path = store::file_document(&root, None, "Wallet", &mut doc).unwrap();
        app.library.refresh();
        let id = app.library.entries[0].meta.id.clone().unwrap();
        app.library.local.mark_opened(&id);
        app.library.local.last_view.insert(
            id,
            crate::library::cache::LastView {
                page,
                x: 50.0,
                y: 50.0,
                zoom: 1.4,
            },
        );
        app.dash.nav = Nav::Recent;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let entry = app.continue_entry().expect("the last document is offered");
        assert_eq!(entry.path, path);
        let (shot, line) = app.left_at(&entry);
        assert!(
            matches!(shot, cover::Shot::View { .. }),
            "drawn at its camera"
        );
        assert_eq!(line.as_deref(), Some("Page 1 · at 140%"));
        assert!(in_body(&galleys(&mut app, &ctx), "CONTINUE"));

        app.open_path(&path);
        app.go_to_dashboard();
        assert!(app.continue_entry().is_none(), "not while a tab holds it");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The document the continue card offers is not a grid card as well, and the
    /// list view offers no continue card and lists it as a row; the card beside
    /// it starts past its right edge.
    /// flip: `dashboard_body` keeping the continue card's document in the grid →
    /// fails at "named once"; `continue_card` placing its button in a scope →
    /// fails at "starts past its right edge".
    #[test]
    fn the_continued_document_is_not_a_card_twice_and_the_list_has_no_continue() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "continue-once");
        for name in ["Wallet", "Ledger"] {
            let mut doc = crate::library::index::tests::doc();
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        // Ledger first, so Wallet is the last opened.
        for name in ["Ledger", "Wallet"] {
            let e = app
                .library
                .entries
                .iter()
                .find(|e| e.display_name() == name);
            let id = e.unwrap().meta.id.clone().unwrap();
            app.library.local.mark_opened(&id);
            std::thread::sleep(std::time::Duration::from_millis(1100));
        }
        app.dash.nav = Nav::Recent;
        let runs = galleys(&mut app, &ctx);
        let named = |runs: &[(egui::Pos2, egui::Vec2, String)], t: &str| {
            runs.iter().filter(|(_, _, s)| s == t).count()
        };
        assert_eq!(
            app.continue_entry().map(|e| e.display_name()),
            Some("Wallet".into()),
            "the fixture offers Wallet"
        );
        assert_eq!(
            named(&runs, "Wallet"),
            1,
            "named once, on the continue card"
        );
        assert_eq!(named(&runs, "Ledger"), 1, "and the other is a card");
        // The card's left from its eyebrow, its width from where its name starts.
        let x = |t: &str| runs.iter().find(|(_, _, s)| s == t).unwrap().0.x;
        let card_left = x("CONTINUE") - 12.0;
        let card_w = (x("Wallet") - card_left - PROJECT_PAD - 20.0) / CONTINUE_COVER_SHARE;
        assert!(
            card_w < CONTINUE_MAX_W,
            "the fixture is wide enough for cards beside it"
        );
        assert!(
            x("Ledger") >= card_left + card_w + GRID_GAP + 12.0 - 0.5,
            "the card beside it starts past its right edge: {} against {}",
            x("Ledger"),
            card_left + card_w
        );

        app.dash.list_view = true;
        let runs = galleys(&mut app, &ctx);
        assert!(
            app.continue_entry().is_none(),
            "no continue card in the list"
        );
        assert!(!in_body(&runs, "CONTINUE"));
        assert_eq!(named(&runs, "Wallet"), 1, "and it is a row of the list");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The continue card spans the whole body up to its widest, then only the grid
    /// columns that keep it that wide, leaving at least one for cards.
    /// flip: `continue_span` returning every column → fails at "no wider than the
    /// cap".
    #[test]
    fn the_continue_card_stops_growing_and_makes_room_for_cards() {
        assert_eq!(continue_span(700.0), grid_cols(700.0), "narrow: full width");
        for width in [801.0, 1054.0, 1300.0, 1800.0] {
            let span = continue_span(width);
            let card = card_width(width);
            let w = span as f32 * card + (span - 1) as f32 * GRID_GAP;
            assert!(w <= CONTINUE_MAX_W + 0.01, "{width}: no wider than the cap");
            assert!(span < grid_cols(width), "{width}: cards beside it");
            assert!(span >= 1);
        }
    }

    /// Every list column sorts, on every page that offers a sort.
    /// flip: `sort_fields` leaving out `Sort::Pages` → fails at "Pages sorts".
    #[test]
    fn every_list_column_sorts() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "columns-sort");
        for nav in [Nav::All, Nav::Starred, Nav::Kits, Nav::Trash] {
            app.dash.nav = nav.clone();
            let fields = app.sort_fields();
            for (col, _) in list_columns(2000.0) {
                assert!(
                    fields.contains(&col.field()),
                    "{} sorts on {nav:?}",
                    col.label()
                );
            }
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sort menu is as wide as it says, its rule included, lights its choice
    /// without a tick, and a second click on its button closes it, as the project
    /// filter's does.
    /// flip: `anchored_menu` not holding its card's width → fails at "as wide as
    /// it says"; `sort_menu` painting a tick on its chosen rows → fails at "never
    /// ticks it"; `sort_control` refusing a click while a menu is up → fails at "a
    /// second click closes it".
    #[test]
    fn the_sort_menu_keeps_its_width_and_its_button_toggles_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "sort-toggle");
        let mut doc = crate::library::index::tests::doc();
        store::file_document(&root, None, "Wallet", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::All;
        let runs = galleys(&mut app, &ctx);
        let (at, size, _) = runs
            .iter()
            .find(|(_, _, t)| t == "Last edited")
            .cloned()
            .expect("the sort button shows its field");
        let button = at + size / 2.0;
        click_at(&mut app, &ctx, button);
        assert!(app.dash.sort_open, "a click opens it");
        let rect = ctx
            .memory(|m| m.area_rect(egui::Id::unique("library-sort-menu")))
            .expect("the menu is up");
        assert!(
            (rect.width() - SORT_MENU_W).abs() < 1.0,
            "as wide as it says: {}",
            rect.width()
        );
        assert!(
            !galleys(&mut app, &ctx)
                .iter()
                .any(|(_, _, t)| t == icon::CHECK),
            "a dropdown of one value lights its choice, never ticks it"
        );
        click_at(&mut app, &ctx, button);
        assert!(!app.dash.sort_open, "a second click closes it");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Each text run painted inside the menu area `id`, with its ink.
    fn menu_inks(
        app: &mut MastikApp,
        ctx: &egui::Context,
        id: &str,
    ) -> Vec<(String, egui::Color32)> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            ..Default::default()
        };
        let mut out = Vec::new();
        for _ in 0..4 {
            let full = ctx.run_ui(input.clone(), |ui| app.dashboard_ui(ui));
            let area = ctx
                .memory(|m| m.area_rect(egui::Id::unique(id)))
                .expect("the menu is up");
            out = full
                .shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) if area.contains(t.pos) => Some((
                        t.galley.text().to_owned(),
                        t.galley.job.sections[0].format.color,
                    )),
                    _ => None,
                })
                .collect();
        }
        out
    }

    /// The sort menu lights the field and the direction in force, and the
    /// project filter the project in force, in the selected ink and nothing else.
    /// flip: `sort_menu` lighting the direction not in force → fails at "Z to A";
    /// `project_filter_menu` lighting nothing → fails at "the project in force".
    #[test]
    fn the_sort_and_filter_menus_light_what_is_in_force() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "menu-lit");
        seed(&mut app, "p-1", "Web shop", None);
        seed(&mut app, "p-2", "Blog", None);
        seed_file(&mut app, &root, "p-1", "Wallet");
        app.dash.nav = Nav::All;
        app.dash.sort = SortBy {
            field: Sort::Name,
            reversed: true,
        };
        let chosen = ctx.global_style().visuals.selection.stroke.color;
        let lit = |runs: &[(String, egui::Color32)]| -> Vec<String> {
            runs.iter()
                .filter(|(_, c)| *c == chosen)
                .map(|(t, _)| t.clone())
                .collect()
        };

        app.dash.sort_open = true;
        let runs = menu_inks(&mut app, &ctx, "library-sort-menu");
        assert!(
            runs.iter().any(|(t, _)| t == "A to Z"),
            "the menu's rows were read: {runs:?}"
        );
        assert_eq!(lit(&runs), ["Name", "Z to A"]);
        app.dash.sort_open = false;

        app.dash.filter = Some("p-2".into());
        app.dash.filter_open = true;
        let runs = menu_inks(&mut app, &ctx, "library-filter-menu");
        assert!(runs.iter().any(|(t, _)| t == ALL_PROJECTS));
        assert_eq!(lit(&runs), ["Blog"], "the project in force");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A project's page heads with its name and description, and the card counts
    /// a description edit alone as a change, trimmed; private mode leaves the
    /// description out.
    /// flip: `EditProject::differs_from` ignoring the description → fails at
    /// "a description alone is an edit".
    #[test]
    fn a_project_page_heads_with_its_description() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "project-head");
        seed(&mut app, "p-1", "Web shop", None);
        seed_file(&mut app, &root, "p-1", "Checkout");
        app.library.projects.projects[0].description = Some("Spring launch".into());
        app.dash.nav = Nav::Project("p-1".into());
        let runs = galleys(&mut app, &ctx);
        assert!(in_body(&runs, "Web shop") && in_body(&runs, "Spring launch"));

        let p = app.library.projects.projects[0].clone();
        let mut card = EditProject::of(&p);
        assert!(!card.differs_from(&p), "seeded, nothing changed");
        card.description = " Spring launch ".into();
        assert!(!card.differs_from(&p), "compared trimmed");
        card.description = "Autumn launch".into();
        assert!(card.differs_from(&p), "a description alone is an edit");

        app.set_private(true);
        assert!(!in_body(&galleys(&mut app, &ctx), "Spring launch"));
        app.set_private(false);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A narrow list drops *Created*, then *Opened*, rather than eliding every
    /// column, and *Name* keeps at least its floor while it can.
    /// flip: `list_columns` dropping *Opened* first → fails at "Created goes first".
    #[test]
    fn a_narrow_list_drops_created_then_opened() {
        let cols = |w: f32| {
            list_columns(w)
                .into_iter()
                .map(|(c, _)| c)
                .collect::<Vec<_>>()
        };
        assert_eq!(cols(1200.0).len(), 7, "every column with room");
        let mid = cols(760.0);
        assert!(
            !mid.contains(&ListCol::Created) && mid.contains(&ListCol::Opened),
            "Created goes first"
        );
        let narrow = cols(600.0);
        assert!(!narrow.contains(&ListCol::Opened) && narrow.contains(&ListCol::Pages));
        for w in [600.0, 760.0, 1200.0] {
            let name = list_columns(w)[0].1;
            assert!(name >= LIST_NAME_MIN_W, "{w}: {name}");
        }
    }

    /// A card's second line counts its pages once the index has read it, a dash
    /// in the list's *Pages* until then, and *Opened* says *Never* for a document
    /// not opened here.
    /// flip: `card_line` leaving out the page count → fails at "1 page".
    #[test]
    fn a_card_counts_its_pages_once_the_index_has_read_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "card-line");
        let mut doc = crate::library::index::tests::doc();
        store::file_document(&root, None, "Wallet", &mut doc).unwrap();
        app.library.refresh();
        let entry = app.library.entries[0].clone();
        assert_eq!(
            app.list_cell(&entry, ListCol::Pages),
            "—",
            "a dash until read"
        );
        assert_eq!(app.list_cell(&entry, ListCol::Opened), "Never");
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        assert!(
            app.card_line(&entry).starts_with("1 page · "),
            "1 page: {}",
            app.card_line(&entry)
        );
        assert_eq!(app.list_cell(&entry, ListCol::Pages), "1");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A document that holds the words is found once the index has read it, after
    /// every name match whatever the tiers, and its row says why in the meta slot.
    /// flip: `search_matches` sorting name and content matches together by tier →
    /// fails at "a name beats content".
    #[test]
    fn a_search_finds_what_a_document_holds_and_says_why() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "content-search");
        let mut wallet = crate::library::index::tests::doc();
        store::file_document(&root, None, "Wallet", &mut wallet).unwrap();
        let mut repay = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Repay", &mut repay).unwrap();
        app.library.refresh();
        let words = search::words("pay");
        assert_eq!(
            app.search_matches(&words).len(),
            1,
            "before the index has read it, only the name matches"
        );
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let found = app.search_matches(&words);
        let names: Vec<String> = found.iter().map(|m| m.entry.display_name()).collect();
        assert_eq!(names, ["Repay", "Wallet"], "a name beats content");
        let reason = found[1]
            .reason
            .as_ref()
            .expect("a content match has a reason");
        assert_eq!(reason.kind, crate::library::index::ReasonKind::Text);

        app.dash.search = Some("pay".into());
        let runs = galleys(&mut app, &ctx);
        assert!(
            runs.iter().any(|(_, _, t)| t == "text: “Pay now, safely”"),
            "the row says why"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A search is ranked once and kept until the query, the library's list or
    /// the content index moves.
    /// flip: `search_matches` skipping its memo → fails at "the same answer twice";
    /// `memo` ignoring the list → fails at "a list that moved is ranked again".
    #[test]
    fn a_search_is_ranked_again_only_when_what_it_reads_moves() {
        use std::sync::Arc;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-memo");
        let mut wallet = crate::library::index::tests::doc();
        store::file_document(&root, None, "Wallet", &mut wallet).unwrap();
        let mut repay = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Repay", &mut repay).unwrap();
        app.library.refresh();
        let words = search::words("pay");
        let first = app.search_matches(&words);
        assert!(
            Arc::ptr_eq(&first, &app.search_matches(&words)),
            "the same answer twice"
        );
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let read = app.search_matches(&words);
        assert!(!Arc::ptr_eq(&first, &read), "the index read the documents");
        assert_eq!(read.len(), 2, "and the content match joins");
        let other = app.search_matches(&search::words("wal"));
        assert!(!Arc::ptr_eq(&read, &other), "another query");
        assert_eq!(app.search_matches(&words).len(), 2);
        let mut prepay = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Prepay", &mut prepay).unwrap();
        app.library.refresh();
        assert_eq!(
            app.search_matches(&words).len(),
            3,
            "a list that moved is ranked again"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A frame of the results page compares the library's list once, not once
    /// per card.
    /// flip: `memo` ignoring its `checked` pass → fails at "once a frame, not
    /// once a card".
    #[test]
    fn a_results_page_frame_compares_the_list_once() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "memo-once");
        for i in 0..20 {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, &format!("Check {i}"), &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.search_page = Some("check".into());
        let _ = galleys(&mut app, &ctx);
        app.index.settle();
        let _ = galleys(&mut app, &ctx);
        assert_eq!(app.visible_entries().len(), 20, "a page of 20 cards");
        let before = LIST_CHECKS.with(std::cell::Cell::get);
        // `galleys` draws four frames.
        let runs = galleys(&mut app, &ctx);
        assert!(in_body(&runs, "Check 19"), "the cards were drawn");
        let checks = LIST_CHECKS.with(std::cell::Cell::get) - before;
        assert!(
            (1..=4).contains(&checks),
            "once a frame, not once a card: {checks}"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The `Ctrl+K` dropdown open over the results page asks for its own query
    /// each frame without dropping the page's ranking.
    /// flip: `search_matches` keeping one query → fails at "the page's ranking
    /// is kept"; a hit not moved to the newest slot → fails at "a third query".
    #[test]
    fn the_dropdown_over_the_results_page_keeps_both_rankings() {
        use std::sync::Arc;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "memo-two");
        for name in ["Check", "Wallet"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        let page = search::words("check");
        let typed = search::words("wal");
        let first = app.search_matches(&page);
        let _ = app.search_matches(&typed);
        let again = app.search_matches(&page);
        assert!(Arc::ptr_eq(&first, &again), "the page's ranking is kept");
        assert!(app.search_matches(&search::words("zzz")).is_empty());
        assert!(
            Arc::ptr_eq(&first, &app.search_matches(&page)),
            "a third query drops the one asked least recently"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Past the cap the dropdown ends in *Show all N results*, which unsteered
    /// `Enter` takes: the results page lists every match in rank order over the
    /// page the search began on, offers *Best match* first, and a sidebar entry
    /// leaves it.
    /// flip: `default` sitting on the first file even with *Show all* → fails at
    /// "Enter opens the page".
    #[test]
    fn enter_past_the_cap_opens_the_results_page() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "results-page");
        for i in 0..SEARCH_MAX + 2 {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, &format!("Check {i}"), &mut doc).unwrap();
        }
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Wallet", &mut doc).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::Starred;
        app.dash.search = Some("check".into());
        let runs = galleys(&mut app, &ctx);
        assert!(
            runs.iter().any(|(_, _, t)| t == "Show all 8 results"),
            "the dropdown offers the rest"
        );
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(
            app.dash.search_page.as_deref(),
            Some("check"),
            "Enter opens the page"
        );
        assert!(app.session.path.is_none(), "and opens no document");
        assert_eq!(app.visible_entries().len(), SEARCH_MAX + 2, "every match");
        assert_eq!(app.sort_by(), SortBy::natural(Sort::Best));
        assert_eq!(app.dash.nav, Nav::Starred, "over the page it began on");
        assert!(in_body(&galleys(&mut app, &ctx), "Results for “check”"));

        // Typing on the page narrows it; clearing it leaves.
        app.dash.search_page = Some("check 7".into());
        assert_eq!(app.visible_entries().len(), 1);
        let at = {
            let runs = galleys(&mut app, &ctx);
            let (x, y) = run_at(&runs, "All files");
            egui::pos2(x, y)
        };
        click_at(&mut app, &ctx, at);
        assert_eq!(
            app.dash.search_page, None,
            "a sidebar entry leaves the page"
        );
        assert_eq!(app.dash.nav, Nav::All);
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A letter typed over the grid opens search holding it, and a further letter
    /// joins it after; `Backspace` there is still the delete card's. `Ctrl+K`
    /// inside a project narrows the search to it, and `Backspace` on the empty
    /// query widens it again.
    /// flip: the chord leaving `search_scope` unset → fails at "scoped to the
    /// project".
    #[test]
    fn typing_over_the_grid_searches_and_ctrl_k_in_a_project_scopes_it() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "small-keys");
        seed(&mut app, "p-1", "Web shop", None);
        seed_file(&mut app, &root, "p-1", "Wallet");
        let typed = |app: &mut MastikApp, text: &str| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events: vec![egui::Event::Text(text.into())],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
        };
        app.dash.nav = Nav::All;
        let _ = galleys(&mut app, &ctx);
        typed(&mut app, "w");
        assert_eq!(
            app.dash.search.as_deref(),
            Some("w"),
            "the letter opens search"
        );
        let _ = galleys(&mut app, &ctx);
        typed(&mut app, "a");
        assert_eq!(
            app.dash.search.as_deref(),
            Some("wa"),
            "and the next one follows it"
        );

        app.dash.search = None;
        let path = app.library.entries[0].path.clone();
        app.dash.selected = Some(path.clone());
        press(&mut app, &ctx, egui::Key::Backspace);
        assert_eq!(app.dash.search, None, "Backspace opens no search");
        assert_eq!(
            app.dash.deleting,
            Some(path),
            "Backspace still asks to delete"
        );
        app.dash.deleting = None;

        app.dash.nav = Nav::Project("p-1".into());
        let _ = galleys(&mut app, &ctx);
        press_with(&mut app, &ctx, egui::Key::K, egui::Modifiers::COMMAND);
        assert_eq!(
            app.dash.search_scope.as_deref(),
            Some("p-1"),
            "scoped to the project"
        );
        assert!(in_body_or_bar(&galleys(&mut app, &ctx), "Web shop"));
        press(&mut app, &ctx, egui::Key::Backspace);
        assert_eq!(app.dash.search_scope, None, "Backspace widens it");
        assert_eq!(
            app.dash.search.as_deref(),
            Some(""),
            "and keeps the search open"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Whether `text` was painted anywhere on screen.
    fn in_body_or_bar(runs: &[(egui::Pos2, egui::Vec2, String)], text: &str) -> bool {
        runs.iter().any(|(_, _, t)| t == text)
    }

    /// A list header click sorts by its column and a second reverses it; the
    /// list follows. *Starred* opens on *Last opened*, and a project's page, which
    /// does not offer *Project*, falls back to *Last edited*.
    /// flip: `SortBy::clicked` ignoring the lit field → fails at "reverses".
    #[test]
    fn a_list_header_sorts_and_a_second_click_reverses() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "list-head");
        for name in ["Beta", "Alpha", "Gamma"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = true;
        let names = |app: &MastikApp| {
            app.visible_entries()
                .into_iter()
                .map(|e| e.display_name())
                .collect::<Vec<_>>()
        };
        // The leftmost *Name*: the sort control says it too once it is in force.
        let head = |app: &mut MastikApp| {
            let (pos, size, _) = galleys(app, &ctx)
                .into_iter()
                .filter(|(_, _, t)| t == "Name")
                .min_by(|a, b| a.0.x.total_cmp(&b.0.x))
                .expect("the Name header");
            egui::pos2(pos.x + 4.0, pos.y + size.y / 2.0)
        };
        let at = head(&mut app);
        click_at(&mut app, &ctx, at);
        assert_eq!(app.dash.sort, SortBy::natural(Sort::Name));
        assert_eq!(names(&app), ["Alpha", "Beta", "Gamma"]);
        // Idle frames, or egui reads the second press as half of a double-click.
        for _ in 0..10 {
            let _ = galleys(&mut app, &ctx);
        }
        let at = head(&mut app);
        click_at(&mut app, &ctx, at);
        assert!(app.dash.sort.reversed, "a second click reverses");
        assert_eq!(names(&app), ["Gamma", "Beta", "Alpha"]);

        app.dash.nav = Nav::Starred;
        assert_eq!(app.sort_by(), SortBy::natural(Sort::Opened));
        app.dash.sort = SortBy::natural(Sort::Project);
        app.dash.nav = Nav::Project("p".into());
        assert_eq!(app.sort_by(), SortBy::natural(Sort::Edited));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A click at `at`, returning the text runs of the frame its release lands
    /// on, the frame that changed the state: what it shows is what is on screen.
    fn click_frame(
        app: &mut MastikApp,
        ctx: &egui::Context,
        at: egui::Pos2,
    ) -> Vec<(egui::Pos2, egui::Vec2, String)> {
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                events,
                ..Default::default()
            };
            let full = ctx.run_ui(input, |ui| app.dashboard_ui(ui));
            full.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Text(t) => {
                        Some((t.pos, t.galley.size(), t.galley.text().to_owned()))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(app, vec![egui::Event::PointerMoved(at)]);
        frame(app, vec![button(true)]);
        frame(app, vec![button(false)])
    }

    /// The frame a sort or view change is made on already shows it: the rows in
    /// the new order, and on *Recent* the continue card the grid brings.
    /// flip: `set_sort` without its `request_discard` → fails at "the new order
    /// on the click's frame"; the view switch without its `request_discard` →
    /// fails at "the continue card on the click's frame".
    #[test]
    fn a_sort_or_view_change_shows_on_the_frame_it_is_made() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "change-frame");
        for name in ["Beta", "Alpha", "Gamma"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = true;
        app.dash.sort = SortBy {
            field: Sort::Name,
            reversed: true,
        };
        let runs = galleys(&mut app, &ctx);
        let (pos, size, _) = runs
            .iter()
            .filter(|(_, _, t)| t == "Name")
            .min_by(|a, b| a.0.x.total_cmp(&b.0.x))
            .cloned()
            .expect("the Name header");
        let runs = click_frame(&mut app, &ctx, pos + egui::vec2(4.0, size.y / 2.0));
        assert_eq!(app.dash.sort, SortBy::natural(Sort::Name), "the click took");
        let y = |t: &str| runs.iter().find(|(_, _, s)| s == t).expect(t).0.y;
        assert!(
            y("Alpha") < y("Beta") && y("Beta") < y("Gamma"),
            "the new order on the click's frame"
        );

        // On *Recent*, from the list to the grid.
        for e in app.library.entries.clone() {
            app.library.local.mark_opened(e.meta.id.as_deref().unwrap());
        }
        app.dash.nav = Nav::Recent;
        let runs = galleys(&mut app, &ctx);
        assert!(
            !in_body(&runs, "CONTINUE"),
            "the fixture starts in the list"
        );
        let (pos, size, _) = runs
            .iter()
            .find(|(_, _, t)| t == icon::SQUARES_FOUR)
            .cloned()
            .expect("the grid cell of the view switch");
        let runs = click_frame(&mut app, &ctx, pos + size / 2.0);
        assert!(!app.dash.list_view, "the click took");
        assert!(
            in_body(&runs, "CONTINUE"),
            "the continue card on the click's frame"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A date sort heads its groups *Today*, *This week*, *Earlier*, skipping an
    /// empty *Yesterday*; reversed, the buckets come oldest first; a name sort has
    /// none, and the heading is painted.
    /// flip: `day_groups` grouping under every sort → fails at "no headings".
    #[test]
    fn a_date_sort_is_grouped_by_day_and_a_name_sort_is_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "day-groups");
        let now = clock::now();
        // *Fresh* a minute ahead, which counts as today on whichever side of
        // midnight the grouping reads the clock.
        for (name, at) in [
            ("Fresh", now + 60),
            ("Midweek", now - 3 * 86_400),
            ("Old", now - 40 * 86_400),
        ] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            let path = store::file_document(&root, None, name, &mut doc).unwrap();
            std::fs::File::options()
                .write(true)
                .open(&path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at))
                .unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.sort = SortBy::natural(Sort::Edited);
        let heads = |app: &MastikApp| {
            app.day_groups(&app.visible_entries())
                .into_iter()
                .map(|(b, _)| b.map(clock::DayBucket::label))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            heads(&app),
            [Some("Today"), Some("This week"), Some("Earlier")]
        );
        assert!(
            in_body(&galleys(&mut app, &ctx), "THIS WEEK"),
            "the heading is painted, as an eyebrow"
        );
        app.dash.sort.reversed = true;
        assert_eq!(
            heads(&app),
            [Some("Earlier"), Some("This week"), Some("Today")]
        );
        app.dash.sort = SortBy::natural(Sort::Name);
        assert_eq!(heads(&app), [None], "no headings under a name sort");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A better match outranks a more recent one: *Checkout*, older, opens on Enter
    /// over *Quickcheck onboarding*, edited later, which only contains the word.
    /// flip: sort `ranked_files` by recency alone → fails at "listed above".
    #[test]
    fn a_better_match_outranks_a_more_recent_edit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "search-rank");
        let mut paths = Vec::new();
        for name in ["Checkout", "Quickcheck onboarding"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            paths.push(store::file_document(&root, None, name, &mut doc).unwrap());
        }
        for (path, secs) in paths.iter().zip([1_700_000_000u64, 1_700_086_400]) {
            std::fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        }
        app.library.refresh();
        app.dash.search = Some("check".into());
        let runs = galleys(&mut app, &ctx);
        assert!(
            run_at(&runs, "Checkout").1 < run_at(&runs, "Quickcheck onboarding").1,
            "the prefix match is listed above the newer substring match"
        );
        press(&mut app, &ctx, egui::Key::Enter);
        assert_eq!(app.session.path.as_deref(), Some(paths[0].as_path()));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A modal marks the focused control only once a key has moved the focus (CSS's
    /// `:focus-visible`); the first and third assertions are the feature. flip: drop
    /// `&& !pointed` → fails the third; remove the visibility gate → fails the first
    /// (only at sixteen frames per call).
    #[test]
    fn a_modal_rings_the_focused_control_for_the_keyboard_and_not_for_the_mouse() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "focus-ring");
        app.dash.new_project = Some(NewProject::default());

        // Sixteen frames per call, events only on the first: the modal fades in, tinting the
        // ring until settled. Colour alone also matches the sidebar's *New file*
        // hairline; `StrokeKind::Outside` separates them.
        let rings = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let mut events = Some(events);
            let mut out = 0;
            for _ in 0..16 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
                    events: events.take().unwrap_or_default(),
                    ..Default::default()
                };
                let full = ctx.run_ui(input, |ui| {
                    // As `MastikApp::ui` makes it: the frame's keyboard focus paints the ring.
                    let _focus = crate::ui::KeyboardFocus::begin(ui.ctx(), false);
                    app.dashboard_ui(ui);
                });
                out = full
                    .shapes
                    .iter()
                    .filter(|cs| match &cs.shape {
                        egui::Shape::Rect(r) => {
                            r.stroke.color == color::accent()
                                && r.stroke_kind == egui::StrokeKind::Outside
                        }
                        _ => false,
                    })
                    .count();
            }
            out
        };
        let tab = || {
            vec![egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }]
        };
        let press_at = |at: egui::Pos2| {
            vec![egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }]
        };

        assert_eq!(
            rings(&mut app, Vec::new()),
            0,
            "the card opens with its name field focused and no ring on it"
        );
        let _ = rings(&mut app, tab());
        assert_eq!(
            rings(&mut app, Vec::new()),
            1,
            "Tab makes the focus visible, and it stays visible"
        );
        // A press on the backdrop (a Cancel click) hands it back to the pointer on
        // the same frame.
        assert_eq!(
            rings(&mut app, press_at(egui::pos2(20.0, 20.0))),
            0,
            "and a mouse press takes it away again"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The empty states name what is missing and no longer print the base folder
    /// under it.
    #[test]
    fn an_empty_list_says_so_without_naming_the_folder() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "empty");
        let path = app.library.root.display().to_string();
        for nav in [Nav::All, Nav::Project("p-1".into())] {
            app.dash.nav = nav.clone();
            let runs = galleys(&mut app, &ctx);
            assert!(
                runs.iter().any(|(_, _, t)| t == "No files here yet."),
                "{nav:?} still says the list is empty"
            );
            assert!(
                !runs.iter().any(|(_, _, t)| t == &path),
                "{nav:?} does not print {path:?} under it"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Push a project straight into the library, bypassing the New project card.
    fn seed(app: &mut MastikApp, id: &str, name: &str, folder: Option<&str>) {
        app.library.projects.projects.push(project::Project {
            id: id.into(),
            name: name.into(),
            color: project::PROJECT_COLORS[0].into(),
            folder: folder.map(str::to_string),
            created: 0,
            archived: false,
            description: None,
        });
    }

    /// File one document into a project, so it has a card on *Recent*
    /// (`MastikApp::recent_projects` hides a project with no files).
    fn seed_file(app: &mut MastikApp, root: &Path, id: &str, name: &str) {
        let project = app.library.projects.get(id).cloned().expect("seeded");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(root, Some(&project), name, &mut doc).unwrap();
        app.library.refresh();
    }

    /// Moving the open document to another project survives the next save, which is
    /// the assertion. flip: drop the `patch` call from `open_document_follows` →
    /// fails at "the file the move produced still belongs to Atlas".
    #[test]
    fn moving_the_open_document_to_another_project_survives_the_next_save() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "move-open-doc");
        seed(&mut app, "p-1", "Kestrel", Some("kestrel"));
        seed(&mut app, "p-2", "Atlas", Some("atlas"));

        let kestrel = app.library.projects.get("p-1").cloned().expect("seeded");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let path = store::file_document(&root, Some(&kestrel), "Landing v4", &mut doc).unwrap();
        app.library.refresh();
        app.session.adopt_document(doc, Some(path.clone()));

        app.dashboard_act(Act::MoveTo(path.clone(), Some("p-2".into())));
        let moved = app
            .session
            .path
            .clone()
            .expect("the session follows its file");
        assert_ne!(moved, path, "the move really moved it");

        store::write_document(&moved, &app.session.doc).unwrap();
        app.library.refresh();
        assert_eq!(
            app.library
                .entry_at(&moved)
                .and_then(|e| e.meta.project.clone()),
            Some("p-2".into()),
            "the file the move produced still belongs to Atlas"
        );
        // The mechanism: what the save wrote came from here.
        assert_eq!(
            app.session.doc.meta().project.as_deref(),
            Some("p-2"),
            "and it does because the open document was told about the move"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// An archived project leaves the sidebar's *Projects* group for a collapsed
    /// group of its own, and leaves the body's project cards and the header's filter.
    /// flip: force the group open, or list every project in the sidebar → both fail
    /// at the same absence assertion (indistinguishable).
    #[test]
    fn an_archived_project_leaves_the_lists_for_a_collapsed_group_of_its_own() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "archived-sidebar");
        seed(&mut app, "p-1", "Kestrel", None);
        seed(&mut app, "p-2", "Field Notes", None);
        // A file each, or neither gets a card on *Recent*.
        seed_file(&mut app, &root, "p-1", "Landing v4");
        seed_file(&mut app, &root, "p-2", "Moodboard");
        app.dash.nav = Nav::Recent;

        let named = |app: &mut MastikApp, name: &str| {
            galleys(app, &ctx)
                .into_iter()
                .filter(|(_, _, t)| t == name)
                .count()
        };
        // Two runs: on *Recent* every project is a sidebar row and a body card.
        assert_eq!(
            named(&mut app, "Field Notes"),
            2,
            "the fixture starts with both projects in the sidebar and on the page"
        );
        assert_eq!(
            named(&mut app, "Archived projects"),
            0,
            "and no group heading, because nothing is archived"
        );

        app.set_archived("p-2", true);
        assert!(!app.dash.archived_open, "the group starts collapsed");
        assert_eq!(
            named(&mut app, "Archived projects"),
            1,
            "the heading arrives with the first archived project"
        );
        assert_eq!(
            named(&mut app, "Field Notes"),
            0,
            "and the project itself is nowhere on screen while the group is shut — \
             not in the sidebar, not in the body's project cards"
        );
        assert_eq!(
            named(&mut app, "Kestrel"),
            2,
            "while the one that is not archived is still in both, which is what \
             makes the assertion above about archiving rather than about drawing"
        );

        app.dash.archived_open = true;
        assert_eq!(
            named(&mut app, "Field Notes"),
            1,
            "opening the group brings back the sidebar row and *only* that one — \
             the body's project card stays gone, which is the half of archiving \
             the caret cannot undo"
        );
        // Under its own heading: a count says the row exists, not where.
        let runs = galleys(&mut app, &ctx);
        assert!(
            run_at(&runs, "Field Notes").1 > run_at(&runs, "Archived projects").1,
            "the row belongs to the archived group, not to the Projects list above it"
        );

        app.dash.nav = Nav::All;
        assert!(
            app.filter_applies(),
            "one active project is still filterable"
        );
        app.set_archived("p-1", true);
        assert!(
            !app.filter_applies(),
            "a library whose every project is archived offers no filter"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Save changes* writes all four fields, takes the project's folder and its files
    /// with the name, and drops a header filter the archive would make unreachable.
    /// flip: drop `forget_archived_filter` → fails at the filter assertion; discard
    /// `rename_folder`'s answer (`Ok(_) => before.folder.clone()`) → fails at the
    /// `folder` assertion.
    #[test]
    fn saving_the_card_renames_the_folder_under_the_files_and_forgets_the_filter() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "edit-project");
        seed(&mut app, "p-1", "Kestrel", Some("kestrel"));
        let kestrel = app.library.projects.projects[0].clone();
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let filed = store::file_document(&root, Some(&kestrel), "Landing v4", &mut doc).unwrap();
        app.library.refresh();
        assert_eq!(
            filed.parent(),
            Some(root.join("kestrel").as_path()),
            "the fixture put the document inside the project's folder"
        );
        app.session.path = Some(filed.clone());
        app.dash.filter = Some("p-1".into());

        app.dash.edit_project = Some(EditProject {
            id: "p-1".into(),
            name: "  Harbor App  ".into(),
            color: project::PROJECT_COLORS[3].into(),
            archived: true,
            description: "  Storefront redesign  ".into(),
            name_focused: true,
        });
        app.save_project();

        let saved = app
            .library
            .projects
            .get("p-1")
            .expect("still there")
            .clone();
        assert_eq!(saved.name, "Harbor App", "the name is trimmed and written");
        assert_eq!(saved.color, project::PROJECT_COLORS[3]);
        assert!(saved.archived);
        assert_eq!(
            saved.description.as_deref(),
            Some("Storefront redesign"),
            "the description is trimmed and written to projects.json"
        );
        assert_eq!(saved.folder.as_deref(), Some("harbor-app"));
        assert!(
            root.join("harbor-app").join("landing-v4.mastik").is_file(),
            "and the document went with the folder rather than being left behind"
        );
        assert_eq!(
            app.session.path.as_deref(),
            Some(root.join("harbor-app").join("landing-v4.mastik").as_path()),
            "the open document follows its folder, or the next autosave writes to \
             a path that no longer exists"
        );
        assert_eq!(
            app.dash.filter, None,
            "the header filter named the project that has just been archived, and \
             its own dropdown no longer offers a way to unset it"
        );
        assert_eq!(
            project::Projects::read(&root).or_empty().projects[0],
            saved,
            "and all of it reached projects.json"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Both floating menus draw their rows through the shared `anchored_menu` shell;
    /// the filter half is a difference against the closed state. flip: never call
    /// `paint` → the file-menu assertions fail.
    #[test]
    fn both_library_menus_draw_their_rows_through_the_shared_shell() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "anchored-menu");
        seed(&mut app, "p-1", "Kestrel", None);
        seed_file(&mut app, &root, "p-1", "Landing v4");
        app.dash.nav = Nav::All;

        let times = |app: &mut MastikApp, ctx: &egui::Context, of: &str| {
            galleys(app, ctx).iter().filter(|(_, _, t)| t == of).count()
        };

        let shut = (
            times(&mut app, &ctx, ALL_PROJECTS),
            times(&mut app, &ctx, "Kestrel"),
        );
        app.dash.filter_open = true;
        assert_eq!(
            times(&mut app, &ctx, ALL_PROJECTS),
            shut.0 + 1,
            "opening the filter draws its first row on top of whatever already \
             said {ALL_PROJECTS:?}"
        );
        assert_eq!(
            times(&mut app, &ctx, "Kestrel"),
            shut.1 + 1,
            "and a row per active project"
        );

        // The ⋮ menu's verbs appear nowhere else, so they are asserted directly.
        app.dash.filter_open = false;
        let entry = app.library.entries.first().cloned().expect("one document");
        app.dash.menu_for = Some(entry.path.clone());
        let painted = galleys(&mut app, &ctx);
        let text: Vec<&str> = painted.iter().map(|(_, _, t)| t.as_str()).collect();
        for row in ["Open", "Rename", "Duplicate", "Move to project", "Delete"] {
            assert!(
                text.contains(&row),
                "the file menu draws {row:?}, in {text:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The sidebar's Trash count is read from the cache, not scanned from the folder
    /// every frame: it survives the folder being deleted behind the app's back, and
    /// `refresh_trash` is what moves it.
    #[test]
    fn the_trash_count_is_cached_rather_than_rescanned_every_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "trash-cache");
        let mut doc = mastik_core::Document::new(app.session.ids.mint());
        let filed = store::file_document(&root, None, "Landing v4", &mut doc).unwrap();
        app.library.refresh();
        store::trash(&root, &app.library.entry_at(&filed).cloned().unwrap()).unwrap();
        app.library.refresh();

        assert_eq!(
            app.nav_count(&Nav::Trash),
            1,
            "the fixture is one trashed document, or this test is about nothing"
        );

        // Behind the app's back: a cached answer must not move.
        std::fs::remove_dir_all(root.join(crate::library::scan::TRASH_DIR)).unwrap();
        assert_eq!(
            app.nav_count(&Nav::Trash),
            1,
            "the count still reads 1 with the folder gone — which is the only way \
             to say it never opened it. A scan would answer 0 here, once per nav, \
             once per frame"
        );
        app.dash.nav = Nav::Trash;
        assert_eq!(
            app.visible_entries().len(),
            1,
            "and the list beside it reads the same cache — this was the second \
             scan of the same folder in the same frame"
        );

        app.library.refresh_trash();
        assert_eq!(
            app.nav_count(&Nav::Trash),
            0,
            "a refresh is what moves it, and every writer of .trash owes one"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A card with nothing edited writes nothing and rescans nothing; a changed card
    /// still writes. `projects.json`'s mtime is the witness, backdated. flip: disable
    /// `save_project`'s `differs_from` guard → fails at the first mtime assertion.
    #[test]
    fn a_card_with_nothing_edited_neither_writes_nor_rescans() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "edit-project-noop");
        seed(&mut app, "p-1", "Kestrel", Some("kestrel"));
        // `seed` writes nothing; the file must exist to be watched.
        assert!(
            app.library.save_projects(),
            "the fixture needs projects.json on disk to watch"
        );
        let file = root.join("projects.json");
        assert!(file.is_file(), "and there it is");

        let backdate = || {
            std::fs::File::options()
                .write(true)
                .open(&file)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(60))
                .unwrap();
            std::fs::metadata(&file).unwrap().modified().unwrap()
        };

        let stored = app.library.projects.get("p-1").expect("seeded").clone();
        let before = backdate();
        app.dash.edit_project = Some(EditProject::of(&stored));
        assert!(
            !app.dash
                .edit_project
                .as_ref()
                .unwrap()
                .differs_from(&stored),
            "the fixture is an untouched card, or this test is about nothing"
        );
        app.save_project();
        assert_eq!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before,
            "an untouched card must not rewrite projects.json — and the record \
             being identical either way is exactly why the stamp is the witness"
        );

        let before = backdate();
        let mut edited = EditProject::of(&stored);
        edited.name = "Kestrels".into();
        app.dash.edit_project = Some(edited);
        app.save_project();
        assert_ne!(
            std::fs::metadata(&file).unwrap().modified().unwrap(),
            before,
            "a card that was edited still writes — or the guard refuses everything"
        );
        assert_eq!(
            app.library.projects.get("p-1").expect("still there").name,
            "Kestrels"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Edit project* is offered on a project's page and nowhere else, and only when
    /// the project resolves (unlike *Delete project* beside it). flip: fall back to a
    /// placeholder `Project` on a failed lookup → fails at the dangling-id assertion;
    /// hoist *Delete project* out of the `Nav::Project` arm → fails in the loop at
    /// the glyph.
    #[test]
    fn edit_project_is_offered_inside_a_project_and_nowhere_else() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "edit-button");
        seed(&mut app, "p-1", "Kestrel", None);

        for nav in [Nav::Recent, Nav::All, Nav::Starred, Nav::Trash] {
            app.dash.nav = nav.clone();
            let runs = galleys(&mut app, &ctx);
            assert!(
                !runs.iter().any(|(_, _, t)| t == "Edit project"),
                "{nav:?} is not a project"
            );
            // The trash glyph too, or the sidebar satisfies the positive assertion below.
            assert!(
                !runs.iter().any(|(_, _, t)| t == icon::TRASH),
                "{nav:?} has no project to delete either"
            );
        }
        app.dash.nav = Nav::Project("p-1".into());
        let runs = galleys(&mut app, &ctx);
        assert!(runs.iter().any(|(_, _, t)| t == "Edit project"));
        // The trash glyph, since *Delete project*'s words are in a tooltip;
        // `icon::TRASH` differs from the sidebar row's `TRASH_SIMPLE`.
        assert!(
            runs.iter().any(|(_, _, t)| t == icon::TRASH),
            "beside the button it was split out of"
        );

        // Not on a nav holding an id `projects.json` no longer has; *Delete project*
        // deliberately stays.
        app.dash.nav = Nav::Project("0f9c2b7a4e".into());
        let runs = galleys(&mut app, &ctx);
        assert!(
            !runs.iter().any(|(_, _, t)| t == "Edit project"),
            "a project that cannot be looked up is not editable"
        );
        assert!(runs.iter().any(|(_, _, t)| t == icon::TRASH));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A rename commits on Enter and on a click away (`lost_focus()` is what commits).
    /// flip: restore `if !resp.has_focus() { resp.request_focus(); }` in place of the
    /// latch → fails at the first assertion (the field is still open).
    #[test]
    fn a_rename_commits_on_enter_and_on_a_click_away() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "rename-commit");
        for name in ["Landing v4", "Sketch"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = false;
        let first = app
            .library
            .entries
            .iter()
            .find(|e| e.display_name() == "Landing v4")
            .cloned()
            .expect("the fixture");

        app.rename_entry = Some((first.path.clone(), "Homepage hero".into(), false));
        let _ = galleys(&mut app, &ctx);
        press(&mut app, &ctx, egui::Key::Enter);
        let _ = galleys(&mut app, &ctx);
        assert!(app.rename_entry.is_none(), "Enter closed the field");
        assert!(
            app.library
                .entries
                .iter()
                .any(|e| e.display_name() == "Homepage hero"),
            "and the name was written"
        );
        assert!(
            root.join("homepage-hero.mastik").is_file(),
            "and the file followed it, which is what `store::rename` is for"
        );

        let renamed = app
            .library
            .entries
            .iter()
            .find(|e| e.display_name() == "Homepage hero")
            .cloned()
            .expect("just renamed");
        app.rename_entry = Some((renamed.path.clone(), "Hero content".into(), false));
        let _ = galleys(&mut app, &ctx);
        click_at(&mut app, &ctx, egui::pos2(SIDEBAR_W + 400.0, 700.0));
        let _ = galleys(&mut app, &ctx);
        assert!(
            app.rename_entry.is_none(),
            "a click elsewhere closed it too"
        );
        assert!(
            app.library
                .entries
                .iter()
                .any(|e| e.display_name() == "Hero content"),
            "and committed rather than discarding — Escape is the way to not commit"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The rename field draws where the name it replaces did, and leaves the card
    /// beside it alone. flip: `rename_field` handing `inline_edit` the card's own
    /// `Ui` rather than a child → fails the neighbour assertion.
    #[test]
    fn the_rename_field_lands_on_the_name_and_moves_no_card() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "rename-geometry");
        for name in ["Landing v4", "Sketch"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        app.dash.nav = Nav::All;
        app.dash.list_view = false;
        app.dash.sort = SortBy::natural(Sort::Name);
        let first = app
            .library
            .entries
            .iter()
            .find(|e| e.display_name() == "Landing v4")
            .cloned()
            .expect("the fixture");

        let runs = galleys(&mut app, &ctx);
        let painted = run_at(&runs, "Landing v4");
        let neighbour = run_at(&runs, "Sketch");

        app.rename_entry = Some((first.path.clone(), "Landing v4".into(), false));
        let runs = galleys(&mut app, &ctx);
        let field = run_at(&runs, "Landing v4");
        assert!(
            (field.1 - painted.1).abs() < 0.5,
            "the field's word sits where the painted one did — {field:?} against {painted:?}"
        );
        assert!(
            (field.0 - painted.0).abs() < 0.5,
            "on both axes — {field:?} against {painted:?}"
        );
        assert_eq!(
            run_at(&runs, "Sketch"),
            neighbour,
            "and the card beside it has not moved, which `Ui::put` did by rewinding \
             the row's cursor to the name box"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// *Recent* ignores the sort (and does not offer the control), hides projects
    /// with no files, and shows a duplicate made from that page. flip: show every
    /// active project → fails the *Field Notes* count; drop `mark_opened` on a
    /// duplicate → fails the last assertion.
    #[test]
    fn recent_obeys_the_sort_hides_empty_projects_and_shows_a_duplicate() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "recent");
        seed(&mut app, "p-1", "Kestrel", None);
        seed(&mut app, "p-2", "Field Notes", None);
        seed_file(&mut app, &root, "p-1", "Landing v4");
        for name in ["Alpha", "Zulu"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            store::file_document(&root, None, name, &mut doc).unwrap();
        }
        app.library.refresh();
        // Opened in reverse alphabetical order, times set rather than stamped:
        // same-second stamps tie-break by stem, i.e. alphabetically anyway.
        for (i, name) in ["Zulu", "Landing v4", "Alpha"].into_iter().enumerate() {
            let id = app
                .library
                .entries
                .iter()
                .find(|e| e.display_name() == name)
                .and_then(|e| e.meta.id.clone())
                .expect("the fixture");
            app.library.local.opened.insert(id, 2_000 - i as u64);
        }
        app.dash.nav = Nav::Recent;
        assert_eq!(
            app.library
                .recent()
                .into_iter()
                .map(|e| e.display_name())
                .collect::<Vec<_>>(),
            ["Zulu", "Landing v4", "Alpha"],
            "the fixture opens them backwards, or the sort below proves nothing"
        );

        // A project with a file draws twice (row and card), one without once.
        let named = |app: &mut MastikApp, name: &str| {
            galleys(app, &ctx)
                .into_iter()
                .filter(|(_, _, t)| t == name)
                .count()
        };
        assert_eq!(named(&mut app, "Kestrel"), 2, "sidebar row and body card");
        assert_eq!(
            named(&mut app, "Field Notes"),
            1,
            "the empty project keeps its sidebar row and loses its card — a card \
             reading “0 files · Empty” is a picture of nothing to pick up"
        );

        // The sort is neither applied nor offered here (one predicate for both).
        let names = |app: &MastikApp| {
            app.visible_entries()
                .into_iter()
                .map(|e| e.display_name())
                .collect::<Vec<_>>()
        };
        for sort in Sort::ALL {
            app.dash.sort = SortBy::natural(sort);
            assert_eq!(
                names(&app),
                ["Zulu", "Landing v4", "Alpha"],
                "Recent keeps the order it opened them in, whatever {sort:?} says"
            );
            assert!(
                !galleys(&mut app, &ctx)
                    .iter()
                    .any(|(_, _, t)| t == sort.label()),
                "and does not draw a control that would say otherwise"
            );
        }

        app.dash.sort = SortBy::natural(Sort::Name);
        let alpha = app
            .library
            .entries
            .iter()
            .find(|e| e.display_name() == "Alpha")
            .cloned()
            .expect("the fixture");
        app.dashboard_act(Act::Duplicate(alpha.path.clone()));
        assert!(
            names(&app).iter().any(|n| n == "Alpha copy"),
            "a duplicate made on Recent is on Recent — it is in {:?}",
            names(&app)
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A save that fails on the way to the library does not block the walk and is
    /// marked on the library's status surface. The unwritable path is a directory,
    /// which fails on every platform.
    #[test]
    fn a_failed_save_walks_to_the_library_and_is_marked_there() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "save-fail");

        let doomed = root.join("not-a-file.mastik");
        std::fs::create_dir_all(&doomed).unwrap();
        app.session.path = Some(doomed.clone());
        app.view = crate::app::View::Editor;
        // Dirty, or `go_to_dashboard` has nothing to save.
        app.session.mark_unsaved();
        assert!(
            app.session.is_dirty(),
            "fixture: there is something to save, or this asserts nothing"
        );

        app.go_to_dashboard();

        assert_eq!(
            app.view,
            crate::app::View::Dashboard,
            "a failed save does not block the walk to the dashboard"
        );
        assert!(
            app.session.status().text.contains("Save failed"),
            "and the failure is in the slot the library reads: {}",
            app.session.status().text
        );
        assert!(
            status_message_color(&mut app, &ctx).is_some(),
            "and it is marked on the screen the user is now looking at, which is \
             the whole finding — a message written where nobody can read it is \
             the state §15 D426 was written to end"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// The header's controls change what you are looking at and no preference
    /// (`dashboard_page` and `dashboard_sort` stay put). flip: write
    /// `prefs.dashboard_sort` in `set_sort` → fails at "nor Default sort".
    #[test]
    fn the_header_controls_do_not_write_the_default_page() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "header-prefs");

        app.prefs.dashboard_page = "starred".into();
        app.prefs.dashboard_sort = "edited".into();
        app.dash.nav = Nav::Trash;
        let was = app.dash.sort;

        let at = {
            let runs = galleys(&mut app, &ctx);
            let label = was.field.label();
            let (pos, size, _) = runs
                .into_iter()
                .find(|(_, _, t)| t == label)
                .unwrap_or_else(|| panic!("the sort button paints its label {label:?}"));
            pos + size / 2.0
        };
        click_at(&mut app, &ctx, at);
        assert!(app.dash.sort_open, "the click opened the sort menu");
        let name = menu_row_centre(&mut app, &ctx, "Name");
        click_at(&mut app, &ctx, name);

        assert_eq!(
            app.dash.sort,
            SortBy::natural(Sort::Name),
            "control: the menu's row landed — without this the assertions below \
             are about a click that hit nothing"
        );
        assert_eq!(
            app.prefs.dashboard_page, "starred",
            "the sort button does not touch Default page on open (§15 D749)"
        );
        assert_eq!(
            app.prefs.dashboard_sort, "edited",
            "nor Default sort, which is the preference it is nearest to being \
             about — the header's sort is session state and the setting is a \
             setting"
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    /// At half a screen the search field leaves the gear and the update chip their
    /// clicks, and at the default width it is centred on the window. flip:
    /// `search_rect` returning `SEARCH_W` wide on the bar's own centre → fails at
    /// "the gear opens Library settings" at 640.
    #[test]
    fn at_half_a_screen_the_search_field_leaves_the_gear_and_the_chip_their_clicks() {
        let find = |out: &egui::FullOutput, want: &dyn Fn(&str) -> bool| {
            out.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Text(t) if want(&t.galley.job.text) => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                _ => None,
            })
        };
        for (width, staged) in [(640.0, false), (640.0, true), (760.0, true), (1320.0, true)] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, root) = app(&ctx, &format!("narrow-{width}-{staged}"));
            if staged {
                app.updater = crate::update::Updater::ready("9.9.9");
            }
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 820.0));
            let run = |app: &mut MastikApp, events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(screen),
                    events,
                    ..Default::default()
                };
                ctx.run_ui(input, |ui| app.dashboard_ui(ui))
            };
            let mut out = run(&mut app, vec![]);
            for _ in 0..3 {
                out = run(&mut app, vec![]);
            }
            let click = |app: &mut MastikApp, at: egui::Pos2| {
                let button = |pressed| egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                run(app, vec![egui::Event::PointerMoved(at)]);
                run(app, vec![button(true)]);
                run(app, vec![button(false)]);
                run(app, vec![]);
            };

            // The field is the one stroked 28-point-high rect in the bar, under the
            // tab strip.
            let bar = crate::tabs::STRIP_H..crate::tabs::STRIP_H + TOP_H;
            let field = out.shapes.iter().find_map(|cs| match &cs.shape {
                egui::Shape::Rect(r)
                    if (r.rect.height() - 28.0).abs() < 0.01
                        && bar.contains(&r.rect.center().y) =>
                {
                    Some(r.rect)
                }
                _ => None,
            });
            let field = field.expect("the search field is drawn");
            if width >= 1320.0 {
                assert!(
                    (field.center().x - width / 2.0).abs() < 0.5,
                    "centred on the window: {field:?} in {width}"
                );
            }

            if staged {
                let chip = find(&out, &|t| t.contains("Restart")).expect("the chip is drawn");
                assert!(
                    !field.contains(chip),
                    "{width}: the field lies over the chip"
                );
                click(&mut app, chip);
                assert_eq!(
                    app.dash.search, None,
                    "{width}: the chip does not open the search"
                );
            }
            let gear = find(&out, &|t| t == crate::theme::icon::SLIDERS).expect("the gear");
            click(&mut app, gear);
            assert!(
                app.library_settings.is_some(),
                "{width}: the gear opens Library settings (search: {:?})",
                app.dash.search
            );
            assert_eq!(app.dash.search, None);
            let _ = std::fs::remove_dir_all(&root);
        }
    }

    /// *Make a kit* writes the mark; the *Kits* filter then lists it and the card
    /// wears the *Kit* chip; *Stop sharing as kit* asks first, and the confirmation
    /// (`set_kit_at` is called directly) keeps the mark and version. flip: `is_kit`
    /// answering for any mark → fails at "a mark that stopped sharing is not a kit";
    /// delete `file_menu_chose`'s `SetKit(_, false)` arm → fails at "the row opens the
    /// confirmation".
    #[test]
    fn a_card_makes_a_kit_the_filter_lists_it_and_stopping_asks_first() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kits");
        let mark_in = |path: &Path| {
            mastik_core::io::load(&std::fs::read(path).unwrap())
                .unwrap()
                .meta()
                .kit
                .clone()
        };
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        let atlas = store::file_document(&root, None, "Atlas", &mut a).unwrap();
        let mut b = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Landing", &mut b).unwrap();
        app.library.refresh();
        app.dash.nav = Nav::Kits;
        assert_eq!(app.visible_entries().len(), 0, "no kit yet");
        assert!(
            !galleys(&mut app, &ctx).iter().any(|(_, _, t)| t == "Kit"),
            "no chip yet"
        );

        app.dashboard_act(Act::SetKit(atlas.clone(), true));
        assert_eq!(
            mark_in(&atlas).map(|k| k.sharing),
            Some(true),
            "in the file"
        );
        assert_eq!(app.nav_count(&Nav::Kits), 1);
        let shown = app.visible_entries();
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].path, atlas);
        let text = galleys(&mut app, &ctx);
        assert!(
            text.iter().any(|(_, _, t)| t == "Kit"),
            "the chip: {text:?}"
        );
        assert!(text.iter().any(|(_, _, t)| t == "Kits"), "the sidebar row");

        assert!(
            app.file_menu_chose(Act::SetKit(atlas.clone(), false), false)
                .is_none(),
            "the row opens the confirmation rather than acting"
        );
        assert_eq!(app.unsharing_kit, Some(Some(atlas.clone())));
        let text = galleys(&mut app, &ctx);
        assert!(
            text.iter()
                .any(|(_, _, t)| t == "Stop sharing Atlas as a kit?"),
            "{text:?}"
        );
        assert_eq!(
            mark_in(&atlas).map(|k| k.sharing),
            Some(true),
            "asking changed nothing"
        );
        app.unsharing_kit = None;
        app.set_kit_at(&atlas, false);
        assert_eq!(mark_in(&atlas).map(|k| k.sharing), Some(false), "stopped");
        assert_eq!(
            app.nav_count(&Nav::Kits),
            0,
            "a mark that stopped sharing is not a kit"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A kit's conflict copy is not a second kit: the *Kits* filter counts it once
    /// and the copy's menu offers no kit row. flip: `is_kit` without its conflict
    /// test → fails at "one kit"; `kit_row` without it → "no kit row on the copy".
    #[test]
    fn a_kits_conflict_copy_is_not_a_second_kit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kit-conflict");
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        let atlas = store::file_document(&root, None, "Atlas", &mut a).unwrap();
        app.library.refresh();
        app.dashboard_act(Act::SetKit(atlas.clone(), true));
        let copy = root.join("atlas (Jon's conflicted copy 2026-10-08).mastik");
        std::fs::copy(&atlas, &copy).unwrap();
        app.library.refresh();
        assert_eq!(app.library.entries.len(), 2, "the fixture: both files");

        assert_eq!(app.nav_count(&Nav::Kits), 1, "one kit");
        let entry = |p: &Path| app.library.entry_at(p).unwrap().clone();
        assert!(
            app.kit_rows(&entry(&copy)).is_empty(),
            "no kit row on the copy"
        );
        assert_eq!(
            app.kit_rows(&entry(&atlas)).last().map(|r| r.0),
            Some("Stop sharing as kit"),
            "the original's"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// The kit mark in the file at `path`, read from disk.
    fn mark_on_disk(path: &Path) -> Option<mastik_core::meta::KitMark> {
        mastik_core::io::load(&std::fs::read(path).unwrap())
            .unwrap()
            .meta()
            .kit
            .clone()
    }

    /// A library holding a sharing kit *Atlas*; its path.
    fn shared_atlas(app: &mut MastikApp, root: &Path) -> PathBuf {
        let mut a = mastik_core::Document::new(app.session.ids.mint());
        let atlas = store::file_document(root, None, "Atlas", &mut a).unwrap();
        app.library.refresh();
        app.dashboard_act(Act::SetKit(atlas.clone(), true));
        atlas
    }

    /// A kit card's *Show in Icons tab* writes the flag into the file and the row
    /// then offers *Hide from Icons tab*, which takes it off and leaves the kit
    /// sharing.
    /// flip: `store::set_kit_icons` leaving the flag as it was → fails at
    /// "written to the file".
    #[test]
    fn the_icons_tab_row_writes_the_flag() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kit-icons");
        let atlas = shared_atlas(&mut app, &root);
        let first = |app: &MastikApp| app.kit_rows(app.library.entry_at(&atlas).unwrap())[0].0;
        assert_eq!(
            first(&app),
            "Show in Icons tab",
            "the fixture: a kit, flag off"
        );
        app.dashboard_act(Act::SetIconPack(atlas.clone(), true));
        assert!(
            mark_on_disk(&atlas).is_some_and(|k| k.icons),
            "written to the file"
        );
        assert_eq!(first(&app), "Hide from Icons tab");
        app.dashboard_act(Act::SetIconPack(atlas.clone(), false));
        assert!(
            mark_on_disk(&atlas).is_some_and(|k| !k.icons && k.sharing),
            "taken off, still sharing"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A kit's conflict copy left as its only file is the kit on the dashboard too,
    /// as in the picker. flip: `stands_for_its_kit` false for every conflict copy →
    /// fails at "listed under Kits".
    #[test]
    fn a_kits_last_conflict_copy_is_the_kit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kit-last-copy");
        let atlas = shared_atlas(&mut app, &root);
        let copy = root.join("atlas (Jon's conflicted copy 2026-10-08).mastik");
        std::fs::copy(&atlas, &copy).unwrap();
        std::fs::remove_file(&atlas).unwrap();
        app.library.refresh();
        assert_eq!(app.library.entries.len(), 1, "the fixture: the copy alone");
        let picker = crate::kits::index::kits_in(&app.library, None);
        assert_eq!(picker.len(), 1, "fixture: the picker lists it");

        assert_eq!(app.nav_count(&Nav::Kits), 1, "listed under Kits");
        let entry = app.library.entry_at(&copy).unwrap().clone();
        assert_eq!(
            app.kit_rows(&entry).last().map(|r| r.0),
            Some("Stop sharing as kit")
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Two ordinary files of one kit (a copy made outside *Duplicate*) are one kit,
    /// the picker's file being the dashboard's. flip: `stands_for_its_kit` answering
    /// yes to every non-conflict file → fails at "one kit".
    #[test]
    fn two_files_of_one_kit_are_one_kit() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kit-twice");
        let atlas = shared_atlas(&mut app, &root);
        let copy = root.join("atlas copy.mastik");
        std::fs::copy(&atlas, &copy).unwrap();
        app.library.refresh();
        assert_eq!(app.library.entries.len(), 2, "fixture: both files");
        assert_eq!(app.nav_count(&Nav::Kits), 1, "one kit");
        let picked = crate::kits::index::kits_in(&app.library, None);
        let stands = |p: &Path| !app.kit_rows(app.library.entry_at(p).unwrap()).is_empty();
        assert_eq!(picked.len(), 1);
        assert!(
            stands(&picked[0].path),
            "the picker's file is the dashboard's"
        );
        let other = if picked[0].path == atlas {
            &copy
        } else {
            &atlas
        };
        assert!(!stands(other), "and the other gets no kit row");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A card's *Stop sharing* gives up the file still loading, or the load lands
    /// after the confirm and the next save shares the kit again. flip:
    /// `file_menu_chose` leaving `opening` → fails at "the load is given up".
    #[test]
    fn a_card_rows_card_gives_up_a_pending_open() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "kit-pending");
        let atlas = shared_atlas(&mut app, &root);
        app.begin_open(&atlas);
        assert!(app.opening.is_some(), "fixture: the load is pending");
        assert!(
            app.file_menu_chose(Act::SetKit(atlas.clone(), false), false)
                .is_none()
        );
        assert!(app.opening.is_none(), "the load is given up");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// On the dashboard the file the editor still holds is closed: *Stop sharing*
    /// changes the file on disk (keeping another writer's newer publish) and the held
    /// copy's mark follows. flip: `set_kit_at` taking the editor's verbs for the held
    /// file → fails at "the newer publish is kept".
    #[test]
    fn stopping_a_kit_from_the_dashboard_keeps_a_newer_publish_on_disk() {
        let ctx = crate::theme::test_context();
        let (mut app, root) = app(&ctx, "kit-held");
        let atlas = shared_atlas(&mut app, &root);
        app.open_path(&atlas);
        app.go_to_dashboard();
        assert_eq!(app.view, crate::app::View::Dashboard);
        assert_eq!(
            app.session.path.as_deref(),
            Some(atlas.as_path()),
            "fixture: held"
        );

        let mut newer = mastik_core::io::load(&std::fs::read(&atlas).unwrap()).unwrap();
        let mut meta = newer.meta().clone();
        meta.kit.as_mut().unwrap().version = 7;
        newer.set_meta(meta);
        store::write_document(&atlas, &newer).unwrap();
        app.library.refresh();

        app.set_kit_at(&atlas, false);
        let mark = mark_on_disk(&atlas).unwrap();
        assert_eq!(mark.version, 7, "the newer publish is kept");
        assert!(!mark.sharing, "and only sharing turned off");
        let held = app.session.doc.meta().kit.clone().unwrap();
        assert_eq!(
            (held.version, held.sharing),
            (7, false),
            "the held copy follows"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// From the editor, *Stop sharing* counts over a fresh scan (a kit's own window
    /// never rescans). flip: remove the dialog's refresh → fails at "the new file is
    /// in the count's list".
    #[test]
    fn stop_sharing_from_the_editor_counts_over_a_fresh_scan() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, root) = app(&ctx, "kit-fresh");
        let atlas = shared_atlas(&mut app, &root);
        app.open_path(&atlas);
        assert_eq!(app.view, crate::app::View::Editor, "fixture: in the editor");
        let mut other = mastik_core::Document::new(app.session.ids.mint());
        store::file_document(&root, None, "Landing", &mut other).unwrap();
        assert_eq!(app.library.entries.len(), 1, "fixture: not scanned yet");

        app.unsharing_kit = Some(None);
        let _ = ctx.run_ui(Default::default(), |_| app.stop_sharing_dialog(&ctx));
        assert_eq!(
            app.library.entries.len(),
            2,
            "the new file is in the count's list"
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
