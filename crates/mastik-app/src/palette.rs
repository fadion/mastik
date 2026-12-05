//! The command palette (`docs/design/app-canvas-chrome.md`, *The command
//! palette*): every app verb by name, and the layers by theirs.
//!
//! Its rows are the context-menu registry's (`crate::menu`), built against the
//! selection instead of a pointer. This module ranks them against the query, draws
//! them, and runs the chosen one through `MastikApp::perform_menu_item`, so a row
//! and its chord or menu row are one verb.

use crate::app::{ContextMenu, MastikApp, TopMenu};
use crate::input::{Action, TextChord, ViewSwitch};
use crate::menu::{self, Door, Group, Item, Kind, Target};
use crate::theme::{self, color, icon};
use crate::tools::Tool;
use eframe::egui;
use mastik_core::chart::ChartKind;
use mastik_core::repeat::Way;
use mastik_core::{NodeId, build};
use std::ops::Range;

/// The card's width.
const W: f32 = 560.0;
/// The field's height, the command bar's too.
pub(crate) const FIELD_H: f32 = 42.0;
/// A list row's height, the command bar's too.
pub(crate) const ROW_H: f32 = 30.0;
/// Between two list rows.
pub(crate) const ROW_GAP: f32 = 1.0;
/// A section label's height ([`section_label`]).
pub(crate) const SECTION_H: f32 = 24.0;
/// The footer's height, shared with the cheatsheet's and the command bar's.
pub(crate) const FOOTER_H: f32 = 30.0;
/// How far the footer's text sits above the footer's centre.
const FOOTER_TEXT_LIFT: f32 = 1.0;
/// The footer's text inset from the card's edges.
pub(crate) const FOOTER_INSET: f32 = 14.0;
/// A footer glyph's size (the command bar's error mark).
const FOOTER_GLYPH_PT: f32 = 13.0;
/// The list's inset inside the card, the command bar's too.
pub(crate) const PAD: f32 = 6.0;
/// A row's glyph centre, from the row's left edge.
pub(crate) const ROW_GLYPH_X: f32 = 8.0 + 8.0;
/// Where a row's label starts, from the row's left edge: past the glyph column.
pub(crate) const ROW_LABEL_X: f32 = 8.0 + 16.0 + 10.0;
/// A row's glyph size.
const ROW_GLYPH_PT: f32 = 15.0;
/// Between a row's label and its note, and before a chord chip.
const ROW_NOTE_GAP: f32 = 12.0;
/// The narrowest note worth showing cut: below this a row drops its note.
const ROW_NOTE_MIN: f32 = 40.0;
/// The layer rows the mixed list shows before offering the rest behind `Tab`.
const LAYER_HITS: usize = 5;
/// The rows *Recent* remembers.
const RECENT: usize = 5;
/// A cap on the layers-only list, which a one-letter query over a large document
/// could otherwise make thousands of rows long.
const LAYERS_MAX: usize = 200;
/// How far Page Up and Page Down move the highlight.
const PAGE: usize = 8;

/// The open palette.
pub(crate) struct Palette {
    pub(crate) query: String,
    /// What the list searches: everything, or one scope shown as a chip in the
    /// field (`Tab`'s layers, *Go to document…*'s documents).
    scope: Scope,
    /// An index into this frame's selectable entries, top to bottom.
    highlight: usize,
    /// The clipboard state at open, which the rows read as a context menu's do.
    /// Its target is rewritten each frame from the selection.
    snapshot: ContextMenu,
    /// Why *Publish kit…* is dim, read at open as the document menu reads it:
    /// counting the changes takes `&mut self`, and nothing edits under the palette.
    publish_why: Option<&'static str>,
    /// The query and scope the highlight was last reset for; any change sends it
    /// back to the first live row.
    reset_for: Option<(String, Scope)>,
    /// Scroll the highlighted row into view: set by a key, so a pointer hover
    /// does not scroll under the hand.
    scroll: bool,
}

/// What the palette's list searches.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Scope {
    /// Commands, then layers.
    #[default]
    All,
    /// Layers only: `Tab`, or *N more layers*.
    Layers,
    /// The library's documents: *Go to document…*.
    Documents,
}

/// This frame's palette keys, taken out of `Events` at the top of the frame so the
/// field never reads them (`read_keys`).
#[derive(Default, Clone, Copy)]
pub(crate) struct Keys {
    step: Option<Step>,
    enter: bool,
    shift_enter: bool,
    tab: bool,
    escape: bool,
    /// The palette's own chord again.
    close: bool,
    /// The cheatsheet's chord, which closes the palette and opens the sheet.
    cheatsheet: bool,
}

#[derive(Clone, Copy)]
enum Step {
    Next,
    Prev,
    PageDown,
    PageUp,
}

/// Take the keys the open palette answers. Called before any panel draws, as
/// `menu::read_nav` is for a context menu.
pub(crate) fn read_keys(ctx: &egui::Context) -> Keys {
    let none = egui::Modifiers::NONE;
    ctx.input_mut(|i| {
        let step = [
            (egui::Key::ArrowDown, Step::Next),
            (egui::Key::ArrowUp, Step::Prev),
            (egui::Key::PageDown, Step::PageDown),
            (egui::Key::PageUp, Step::PageUp),
        ]
        .into_iter()
        .find(|(key, _)| i.consume_key(none, *key))
        .map(|(_, step)| step);
        Keys {
            step,
            shift_enter: i.consume_key(egui::Modifiers::SHIFT, egui::Key::Enter),
            enter: i.consume_key(none, egui::Key::Enter),
            tab: i.consume_key(none, egui::Key::Tab),
            escape: i.consume_key(none, egui::Key::Escape),
            // Before `close`, whose `/` would take the shifted chord too: an extra
            // Shift still matches logically.
            cheatsheet: i.consume_key(crate::input::cheatsheet_modifiers(), egui::Key::Slash)
                || i.consume_key(
                    egui::Modifiers {
                        shift: false,
                        ..crate::input::cheatsheet_modifiers()
                    },
                    egui::Key::Questionmark,
                ),
            close: i.consume_key(egui::Modifiers::COMMAND, egui::Key::K)
                || i.consume_key(egui::Modifiers::COMMAND, egui::Key::Slash),
        }
    })
}

/// How a row is remembered in *Recent*: by verb, so *Hide* and *Show* are one.
pub(crate) fn verb_key(item: Item) -> String {
    format!("{item:?}")
}

/// [`verb_key`], but a *Run* row by the script it runs (`runs`, from
/// `MastikApp::saved_script_keys`). A key kept by position before, as
/// `RunScript(0)`, matches no row and leaves *Recent* as it ages out.
fn recent_key(item: Item, runs: &[String]) -> String {
    match item {
        Item::RunScript(i) => runs.get(i).cloned().unwrap_or_else(|| verb_key(item)),
        _ => verb_key(item),
    }
}

/// One command row, resolved for this frame.
struct Cmd {
    item: Item,
    label: String,
    glyph: &'static str,
    accel: Option<&'static str>,
    group: Group,
    checked: Option<bool>,
    enabled: bool,
    /// Why a row is disabled; owned when it names something (a script's line).
    why: Option<std::borrow::Cow<'static, str>>,
    /// A verb the selection's menu leaves out, shown only when typed for.
    absent: bool,
    /// Built by the target's own menu: what *For the selection* lists.
    own: bool,
    /// Byte ranges of `label` the query matched.
    hits: Vec<Range<usize>>,
    rank: u8,
}

impl Cmd {
    fn of(row: menu::Row, target: Target, own: bool) -> Self {
        let spec = row.item.spec();
        // No pointer, so *Paste here* is plain paste (`run`).
        let label = if row.item == Item::PasteHere && target != Target::TextSession {
            "Paste".to_string()
        } else {
            row.label.into_owned()
        };
        Self {
            item: row.item,
            label,
            glyph: spec.glyph,
            accel: spec.accel,
            group: row.group.unwrap_or(spec.group),
            checked: row.checked,
            enabled: row.enabled,
            why: row.why.map(Into::into),
            absent: false,
            own,
            hits: Vec::new(),
            rank: 0,
        }
    }

    /// An app verb, live unless `why` says otherwise.
    fn verb(item: Item, why: Option<&'static str>) -> Self {
        let spec = item.spec();
        Self {
            item,
            label: spec.label.to_string(),
            glyph: spec.glyph,
            accel: spec.accel,
            group: spec.group,
            checked: None,
            enabled: why.is_none(),
            why: why.map(Into::into),
            absent: false,
            own: false,
            hits: Vec::new(),
            rank: 0,
        }
    }
}

/// One matching layer.
struct LayerHit {
    id: NodeId,
    name: String,
    glyph: &'static str,
    tint: egui::Color32,
    /// The parents, outermost first.
    path: String,
    hidden: bool,
    locked: bool,
    hits: Vec<Range<usize>>,
}

/// One library document in the documents scope.
struct DocHit {
    path: std::path::PathBuf,
    name: String,
    /// Its project and age, and *Open* when a tab holds it.
    note: String,
    hits: Vec<Range<usize>>,
}

enum Entry {
    Cmd(Cmd),
    Layer(LayerHit),
    Doc(DocHit),
    /// *N more layers*, which `Tab` and `Enter` both open.
    More(usize),
}

struct Section {
    title: Option<&'static str>,
    entries: Vec<Entry>,
}

/// What a press on an entry does.
enum Run {
    Cmd(Item),
    Layer { id: NodeId, add: bool },
    Doc(std::path::PathBuf),
    More,
}

/// The words of `s` with their byte offsets, case folded: runs of letters and
/// digits, so *Align horizontal centres* is three words and *Ctrl+K* is none of
/// the label's business.
fn words(s: &str) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    let mut start: Option<usize> = None;
    for (i, ch) in s.char_indices() {
        if ch.is_alphanumeric() {
            start.get_or_insert(i);
        } else if let Some(at) = start.take() {
            out.push((at, s[at..i].to_lowercase()));
        }
    }
    if let Some(at) = start {
        out.push((at, s[at..].to_lowercase()));
    }
    out
}

/// The query's words, case folded.
fn query_words(query: &str) -> Vec<String> {
    words(query).into_iter().map(|(_, w)| w).collect()
}

/// Whether `label` (or its `aliases`) answers the query, and how well: `0` a
/// prefix of the whole label, `1` every word the start of a label word, `2` found
/// through an alias. With the byte ranges of the label to light.
///
/// Each query word takes a different label word, in any order: "al c" finds
/// *Align horizontal centres*. An alias match lights nothing, since the letters
/// typed are not in the label.
///
/// A query with no words (`🔥`, `#`) answers no command: matching every one
/// would put an arbitrary verb under Enter. The layers section still answers it.
fn rank(label: &str, aliases: &[&str], query: &[String]) -> Option<(u8, Vec<Range<usize>>)> {
    if query.is_empty() {
        return None;
    }
    let lw = words(label);
    let mut used = vec![false; lw.len()];
    let mut hits = Vec::new();
    let all = query.iter().all(|q| {
        let Some(j) = (0..lw.len()).find(|&j| !used[j] && lw[j].1.starts_with(q.as_str())) else {
            return false;
        };
        used[j] = true;
        let start = lw[j].0;
        // `q` is a prefix of the folded word; light as many characters of the original.
        let len = label[start..]
            .char_indices()
            .nth(q.chars().count())
            .map_or(label.len() - start, |(b, _)| b);
        hits.push(start..start + len);
        true
    });
    if all {
        let whole = query.join(" ");
        let prefix = words(label)
            .iter()
            .map(|(_, w)| w.as_str())
            .collect::<Vec<_>>()
            .join(" ")
            .starts_with(&whole);
        hits.sort_by_key(|r| r.start);
        return Some((if prefix { 0 } else { 1 }, hits));
    }
    let alias_words: Vec<String> = aliases
        .iter()
        .flat_map(|a| words(a).into_iter().map(|(_, w)| w))
        .collect();
    let in_label = |q: &String| lw.iter().any(|(_, w)| w.starts_with(q.as_str()));
    let in_alias = |q: &String| alias_words.iter().any(|w| w.starts_with(q.as_str()));
    // An alias must answer a word the label cannot, or "g g" would find *Group*.
    (query.iter().all(|q| in_label(q) || in_alias(q)) && query.iter().any(|q| !in_label(q)))
        .then(|| (2, Vec::new()))
}

/// The chart kind the query names through *Insert chart*'s aliases, matched as
/// `rank` matches an alias (a word's start), or none when it names no kind or two.
fn chart_kind_asked(query: &[String]) -> Option<ChartKind> {
    let mut asked = Item::CHART_KIND_WORDS
        .iter()
        .filter(|(word, _)| query.iter().any(|q| word.starts_with(q.as_str())))
        .map(|&(_, kind)| kind);
    let first = asked.next()?;
    asked.all(|kind| kind == first).then_some(first)
}

/// The byte range of `needle` in `name`, case folded, where folding kept the
/// byte offsets (it does for every name that is not exotic Unicode).
fn substring_hit(name: &str, needle: &str) -> Vec<Range<usize>> {
    let folded = name.to_lowercase();
    if needle.is_empty() || folded.len() != name.len() {
        return Vec::new();
    }
    folded
        .find(&needle.to_lowercase())
        .filter(|at| name.is_char_boundary(*at) && name.is_char_boundary(at + needle.len()))
        .map(|at| std::iter::once(at..at + needle.len()).collect())
        .unwrap_or_default()
}

const TOOLS: [Tool; 20] = [
    Tool::Select,
    Tool::Hand,
    Tool::Scale,
    Tool::ShapeBuilder,
    Tool::Knife,
    Tool::Frame,
    Tool::Slice,
    Tool::Rect,
    Tool::Ellipse,
    Tool::Polygon,
    Tool::Star,
    Tool::Line,
    Tool::Spiral,
    Tool::Arc,
    Tool::Chart,
    Tool::Pen,
    Tool::Pencil,
    Tool::Node,
    Tool::Text,
    Tool::Eyedropper,
];

const TEXT_CHORDS: [TextChord; 13] = [
    TextChord::Bold,
    TextChord::Italic,
    TextChord::Underline,
    TextChord::Size(1),
    TextChord::Size(-1),
    TextChord::Tracking(1),
    TextChord::Tracking(-1),
    TextChord::Leading(1),
    TextChord::Leading(-1),
    TextChord::Align(mastik_core::TextAlign::Start),
    TextChord::Align(mastik_core::TextAlign::Center),
    TextChord::Align(mastik_core::TextAlign::End),
    TextChord::Align(mastik_core::TextAlign::Justify),
];

const SWITCHES: [ViewSwitch; 26] = [
    ViewSwitch::Rulers,
    ViewSwitch::Guides,
    ViewSwitch::GuideLock,
    ViewSwitch::Grid,
    ViewSwitch::LayoutGrid,
    ViewSwitch::Outline,
    ViewSwitch::PixelPreview,
    ViewSwitch::PauseAnimations,
    ViewSwitch::Layers,
    ViewSwitch::History,
    ViewSwitch::Minimap,
    ViewSwitch::SizePreview,
    ViewSwitch::Toolbar,
    ViewSwitch::StatusMessages,
    ViewSwitch::Focus,
    ViewSwitch::SnapShapes,
    ViewSwitch::SnapGuides,
    ViewSwitch::SnapGrid,
    ViewSwitch::SnapBaselines,
    ViewSwitch::Lasso,
    ViewSwitch::Private,
    ViewSwitch::AlignVisual,
    ViewSwitch::Combs,
    ViewSwitch::SizeBadge,
    ViewSwitch::Annotations,
    ViewSwitch::PrototypeMode,
];

/// The highlighted row's ground: the accent at 18%.
pub(crate) fn highlight_fill() -> egui::Color32 {
    color::accent_a(46)
}

/// A menu's rows that run their item, submenus opened in place: a submenu's head
/// runs nothing, and a dim head dims its rows with its own reason. *Move to page*'s
/// rows are left to the palette's own, which name the verb, and a data set's
/// *Make a list from* row, which names only the data, to the menu.
fn runnable(groups: Vec<Vec<menu::Row>>) -> Vec<menu::Row> {
    let mut out = Vec::new();
    for row in groups.into_iter().flatten() {
        if row.sub.is_empty() {
            out.push(row);
            continue;
        }
        for mut child in runnable(row.sub) {
            if matches!(child.item, Item::MoveTo(_) | Item::MakeListFrom(_)) {
                continue;
            }
            if !row.enabled && child.enabled {
                child.enabled = false;
                child.why = row.why;
            }
            // A submenu shortens its rows under its head (*Left* under *Align*);
            // out of it a row needs the verb back. A state's rename is kept.
            let spec = child.item.spec().label;
            if spec.to_lowercase().contains(&child.label.to_lowercase()) {
                child.label = spec.into();
            }
            out.push(child);
        }
    }
    out
}

impl MastikApp {
    /// `Ctrl+K` / `Ctrl+/`: open the palette, or close it if open.
    pub(crate) fn toggle_palette(&mut self, _ctx: &egui::Context) {
        if self.palette.take().is_some() {
            return;
        }
        // One floating thing at a time, as a context menu's open clears the rest (R4).
        self.context_menu = None;
        self.open_menu = TopMenu::None;
        self.picker = None;
        self.stroke_menu = None;
        self.effect_menu = None;
        self.open_reference = None;
        self.export_menu = false;
        self.export_row_open = None;
        self.type_menu = None;
        self.close_fix();
        self.refresh_script_library();
        let target = self.palette_target();
        let publish_why = match self.kit_changes() {
            None => Some("Make this document a kit first"),
            Some(c) if !c.any() => Some("No changes"),
            Some(_) => None,
        };
        self.palette = Some(Palette {
            query: String::new(),
            scope: Scope::All,
            highlight: 0,
            snapshot: self.menu_snapshot(egui::Pos2::ZERO, target, None),
            publish_why,
            reset_for: None,
            scroll: false,
        });
    }

    /// What the palette's rows act on: the text being edited, the point
    /// selection, the selected layers through the key layer (else the topmost), a
    /// selected guide, or the page.
    fn palette_target(&self) -> Target {
        if self.text.is_some() {
            return Target::TextSession;
        }
        if let Some(path) = self.edited_path()
            && (self.points.on(path).next().is_some()
                || self.points.segments(path).next().is_some())
        {
            return Target::Points;
        }
        if let Some(id) = self
            .session
            .selection
            .key()
            .or_else(|| self.topmost_selected())
        {
            return Target::Layer {
                id,
                door: Door::Panel,
            };
        }
        if let Some(guide) = self.session.selection.guides().first() {
            return Target::Guide(*guide);
        }
        Target::Canvas
    }

    /// The selected layer the layers panel lists highest.
    fn topmost_selected(&self) -> Option<NodeId> {
        let sel = self.session.selection.ids();
        if sel.len() <= 1 {
            return sel.first().copied();
        }
        let doc = &self.session.doc;
        let mut stack = vec![self.session.page];
        while let Some(id) = stack.pop() {
            if sel.contains(&id) {
                return Some(id);
            }
            if let Some(node) = doc.get(id) {
                stack.extend(node.children().iter().copied());
            }
        }
        sel.first().copied()
    }

    /// Every command row for this frame, in registry order: the target's menu, the
    /// page's, the app verbs, then the verbs the menu left out.
    fn palette_commands(&self, pal: &Palette) -> Vec<Cmd> {
        let target = pal.snapshot.target;
        let doc = &self.session.doc;
        let sel = self.session.selection.ids();
        let kinds: Vec<Kind> = sel
            .iter()
            .filter_map(|id| doc.get(*id).map(|n| Kind::of(n.kind())))
            .collect();
        let mut out: Vec<Cmd> = Vec::new();
        let push = |out: &mut Vec<Cmd>, cmd: Cmd| {
            if !out.iter().any(|c| c.item == cmd.item) {
                out.push(cmd);
            }
        };
        // A point the keyboard cannot supply, and a "this" with no pointer to name it.
        let pointless = |item: Item| {
            matches!(
                item,
                Item::AddPointHere
                    | Item::MakeKeyLayer
                    | Item::RemoveMeshRow
                    | Item::RemoveMeshColumn
            )
        };

        let mut cx = self.menu_context(&pal.snapshot, &kinds);
        for row in runnable(menu::build(&cx)) {
            if !pointless(row.item) {
                push(&mut out, Cmd::of(row, target, true));
            }
        }
        if target == Target::TextSession {
            for chord in TEXT_CHORDS {
                push(&mut out, Cmd::verb(Item::TextChord(chord), None));
            }
        }
        // The page's rows are the selection's too: Select all, Zoom to fit, Export all.
        cx.target = Target::Canvas;
        cx.state = menu::LayerState::default();
        for row in runnable(menu::build(&cx)) {
            if !pointless(row.item) {
                push(&mut out, Cmd::of(row, target, false));
            }
        }

        let none = sel.is_empty();
        let need_sel = none.then_some(menu::NEEDS_SELECTION);
        let history = &self.session.history;
        push(
            &mut out,
            Cmd::verb(
                Item::Undo,
                (!history.can_undo()).then_some("Nothing to undo"),
            ),
        );
        push(
            &mut out,
            Cmd::verb(
                Item::Redo,
                (!history.can_redo()).then_some("Nothing to redo"),
            ),
        );
        for tool in TOOLS {
            let why = (tool == Tool::ShapeBuilder && !self.builder_slot_usable())
                .then_some(crate::shape_builder::UNAVAILABLE);
            push(&mut out, Cmd::verb(Item::Tool(tool), why));
        }
        push(&mut out, Cmd::verb(Item::PlaceImage, None));
        // Pages: the one way to reach another page with the layers pane hidden.
        push(&mut out, Cmd::verb(Item::NewPage, None));
        let at = doc.page_index(self.session.page).unwrap_or(0);
        let last = doc.pages().len() - 1;
        push(
            &mut out,
            Cmd::verb(
                Item::StepPage(true),
                (at == last).then_some("This is the last page"),
            ),
        );
        push(
            &mut out,
            Cmd::verb(
                Item::StepPage(false),
                (at == 0).then_some("This is the first page"),
            ),
        );
        for page in doc.page_ids() {
            let name = self.shown_page_name(page);
            let mut go = Cmd::verb(
                Item::GoToPage(page),
                (page == self.session.page).then_some("This is the current page"),
            );
            go.label = format!("Go to page: {name}");
            push(&mut out, go);
            if page != self.session.page {
                let mut send = Cmd::verb(Item::MoveTo(page), need_sel);
                send.label = format!("Move to page: {name}");
                push(&mut out, send);
            }
        }
        for item in [Item::ZoomIn, Item::ZoomOut, Item::ZoomReset] {
            push(&mut out, Cmd::verb(item, None));
        }
        // Off the menu, so the palette and the keymap are their doors.
        for item in [
            Item::ZoomSelection,
            Item::Flip(build::Axis::X),
            Item::Flip(build::Axis::Y),
        ] {
            push(&mut out, Cmd::verb(item, need_sel));
        }
        for axis in [build::Axis::X, build::Axis::Y] {
            for edge in [build::Edge::Min, build::Edge::Mid, build::Edge::Max] {
                push(&mut out, Cmd::verb(Item::Align(axis, edge), need_sel));
            }
        }
        for axis in [build::Axis::X, build::Axis::Y] {
            push(
                &mut out,
                Cmd::verb(
                    Item::Distribute(axis),
                    (sel.len() < 3).then_some("Needs three or more layers"),
                ),
            );
        }
        push(
            &mut out,
            Cmd::verb(
                Item::TidyUp,
                (sel.len() < 2).then_some("Needs two or more layers"),
            ),
        );
        for sw in SWITCHES {
            let mut cmd = Cmd::verb(Item::ViewSwitch(sw), None);
            cmd.checked = Some(self.view_switch(sw));
            push(&mut out, cmd);
        }
        push(
            &mut out,
            Cmd::verb(
                Item::Credits,
                (!self.has_credits()).then_some(crate::panels::credit::NOTHING_OWED),
            ),
        );
        push(
            &mut out,
            Cmd::verb(
                Item::Assistant,
                self.prefs
                    .private
                    .then_some("Not available in private mode"),
            ),
        );
        for item in [
            Item::InsertPicker,
            Item::AssetsBrowser,
            Item::VariablesBrowser,
            Item::ImportTokens,
            Item::ExportTokens,
        ] {
            push(&mut out, Cmd::verb(item, None));
        }
        push(
            &mut out,
            Cmd::verb(
                Item::UnlinkTokens,
                self.session
                    .doc
                    .tokens_link()
                    .is_none()
                    .then_some("No tokens file is linked"),
            ),
        );
        push(&mut out, Cmd::verb(Item::PublishKit, pal.publish_why));
        // The Document menu's rows, each refused where the menu would not offer it.
        let shared = self.shared_kit().is_some();
        push(
            &mut out,
            Cmd::verb(Item::MakeKit, shared.then_some(crate::kits::ALREADY_A_KIT)),
        );
        let mut icons = Cmd::verb(Item::IconPack, (!shared).then_some(crate::kits::NOT_A_KIT));
        icons.checked = Some(self.shared_kit().is_some_and(|k| k.icons));
        push(&mut out, icons);
        push(
            &mut out,
            Cmd::verb(
                Item::StopSharingKit,
                (!shared).then_some(crate::kits::NOT_A_KIT),
            ),
        );
        push(
            &mut out,
            Cmd::verb(
                Item::KitsUsed,
                (!self.uses_kits()).then_some("This document uses no kit"),
            ),
        );
        push(&mut out, Cmd::verb(Item::ShowInLibrary, None));
        push(&mut out, Cmd::verb(Item::VersionHistory, None));
        push(
            &mut out,
            Cmd::verb(
                Item::CompareVersion,
                (!self.in_library())
                    .then_some("Save this document to the library to keep its versions"),
            ),
        );
        push(&mut out, Cmd::verb(Item::SaveNamedVersion, None));
        for clockwise in [false, true] {
            push(
                &mut out,
                Cmd::verb(Item::RotateQuarter(clockwise), need_sel),
            );
        }
        // Names what it will repeat, so the verb is never a guess.
        let again = self.session.last_transform;
        let mut transform_again = Cmd::verb(
            Item::TransformAgain,
            match again {
                None => Some(crate::again::NOTHING_YET),
                Some(_) => need_sel,
            },
        );
        if let Some(a) = again {
            transform_again.label = format!("Transform again: {}", a.label());
        }
        push(&mut out, transform_again);
        for way in [Way::Around, Way::Line, Way::Grid] {
            push(
                &mut out,
                Cmd::verb(Item::Repeat(way), self.repeat_refusal_for(way)),
            );
        }
        for same in crate::input::Same::ALL {
            push(
                &mut out,
                Cmd::verb(Item::SelectSame(same), self.select_same_source(same).err()),
            );
        }
        push(
            &mut out,
            Cmd::verb(Item::SelectMatching, self.select_matching_sources().err()),
        );
        push(&mut out, Cmd::verb(Item::SelectInverse, need_sel));
        for t in [
            mastik_export::code::Target::Html,
            mastik_export::code::Target::React,
            mastik_export::code::Target::Vue,
        ] {
            push(
                &mut out,
                Cmd::verb(
                    Item::ExportCode(t),
                    none.then_some("Select the layers to export as code"),
                ),
            );
        }
        for f in crate::panels::EditableFormat::ALL {
            push(&mut out, Cmd::verb(Item::ExportEditable(f), None));
        }
        let no_flows = crate::prototype_export::every_flow(&self.session.doc).is_empty();
        push(
            &mut out,
            Cmd::verb(
                Item::ExportPrototype,
                no_flows.then_some("Add a flow in prototype mode first"),
            ),
        );
        push(
            &mut out,
            Cmd::verb(
                Item::ExportFlowMap,
                no_flows.then_some("Add a flow in prototype mode first"),
            ),
        );
        for item in [
            Item::Save,
            Item::NewDocument,
            Item::CloseDocument,
            Item::NextTab,
            Item::PreviousTab,
            Item::ReopenTab,
            Item::Library,
            Item::GoToDocument,
            Item::Settings,
            Item::Cheatsheet,
        ] {
            push(&mut out, Cmd::verb(item, None));
        }
        // As `dispatch` decides: either plays another page's flow from a page
        // with no frames.
        let doc = &self.session.doc;
        let no_present = !crate::player::has_flows(doc) && self.presentable().is_empty();
        let no_play =
            crate::player::start_for(doc, self.session.page, self.selected_frame()).is_none();
        push(
            &mut out,
            Cmd::verb(Item::Present, no_present.then_some("No frames to present")),
        );
        push(
            &mut out,
            Cmd::verb(Item::Play, no_play.then_some("No frames to play")),
        );
        let mut contrast = Cmd::verb(Item::CheckContrast, None);
        if self.contrast.is_some() {
            contrast.label = crate::contrast::STOP_CONTRAST.into();
        }
        push(&mut out, contrast);
        let mut vision = Cmd::verb(Item::SimulateVision, None);
        if self.vision.is_some() {
            vision.label = crate::vision::STOP_VISION.into();
        }
        push(&mut out, vision);
        push(&mut out, Cmd::verb(Item::Navigate, None));
        push(&mut out, Cmd::verb(Item::CommandBar, None));
        push(&mut out, Cmd::verb(Item::Scripts, None));
        push(&mut out, Cmd::verb(Item::DataTables, None));
        for (i, (name, held)) in self.saved_script_runs().into_iter().enumerate() {
            let mut run = Cmd::verb(Item::RunScript(i), None);
            run.label = format!("Run {name}");
            if let Some(why) = held {
                run.enabled = false;
                run.why = Some(why.into());
            }
            push(&mut out, run);
        }
        push(&mut out, Cmd::verb(Item::ColourReview, None));
        push(&mut out, Cmd::verb(Item::SystemHealth, None));
        push(&mut out, Cmd::verb(Item::BatchRename, None));
        push(&mut out, Cmd::verb(Item::CleanUp, None));
        let purge =
            (self.unused_pictures().0.is_empty()).then_some(crate::pictures::ALL_PICTURES_USED);
        push(&mut out, Cmd::verb(Item::RemoveUnusedImages, purge));
        push(&mut out, Cmd::verb(Item::FillContent, None));
        push(&mut out, Cmd::verb(Item::FindText, None));
        push(&mut out, Cmd::verb(Item::ReplaceText, None));
        // The cards the inspector drew last frame, then the ones it can draw for
        // another selection.
        let focus = self
            .focus
            .then_some("Leave focus mode to see the inspector");
        let shown: Vec<&'static str> = self.cards_shown.clone();
        for title in &shown {
            let mut cmd = Cmd::verb(Item::ShowCard(title), focus);
            cmd.label = format!("Show {title}");
            push(&mut out, cmd);
        }
        for title in self.cards_seen.iter().filter(|t| !shown.contains(t)) {
            let mut cmd = Cmd::verb(Item::ShowCard(title), Some("Not shown for this selection"));
            cmd.label = format!("Show {title}");
            push(&mut out, cmd);
        }

        for (item, needs) in menu::KIND_VERBS {
            if out.iter().any(|c| c.item == *item) {
                continue;
            }
            let mut cmd = Cmd::verb(
                *item,
                Some(if none { menu::NEEDS_SELECTION } else { needs }),
            );
            cmd.absent = true;
            push(&mut out, cmd);
        }
        out
    }

    /// The layers whose names match, as the palette lists them.
    fn palette_layers(&self, needle: &str, cap: usize) -> (Vec<LayerHit>, usize) {
        let doc = &self.session.doc;
        let root = self.session.page;
        // A search over names finds nothing while they are masked: a hit would
        // say what the hidden name holds.
        if crate::private::on() {
            return (Vec::new(), 0);
        }
        let ids: Vec<NodeId> = crate::panels::layers::name_hits(doc, root, needle)
            .into_iter()
            .filter(|id| *id != root)
            .collect();
        let total = ids.len();
        let hits = ids
            .into_iter()
            .take(cap)
            .filter_map(|id| {
                let node = doc.get(id)?;
                let (glyph, tint) = crate::panels::layers::node_icon(node);
                let mut path = Vec::new();
                let mut cursor = node.parent();
                while let Some(p) = cursor.filter(|p| *p != root) {
                    let parent = doc.get(p)?;
                    path.push(parent.name().to_string());
                    cursor = parent.parent();
                }
                path.reverse();
                Some(LayerHit {
                    id,
                    name: node.name().to_string(),
                    glyph,
                    tint,
                    path: path.join(" / "),
                    hidden: !doc.shown(id),
                    locked: node.locked(),
                    hits: substring_hit(node.name(), needle),
                })
            })
            .collect();
        (hits, total)
    }

    /// The documents scope's rows: with no query the documents last opened here
    /// first, then the rest by last edit; typed for, ranked as the library's search
    /// ranks them (`MastikApp::ranked_files`). Nothing while names are masked.
    fn palette_documents(&self, needle: &str) -> Vec<DocHit> {
        if crate::private::on() {
            return Vec::new();
        }
        let words = crate::library::search::words(needle);
        let ranked: Vec<(crate::library::scan::Entry, Vec<Range<usize>>)> = if words.is_empty() {
            let mut out = self.library.recent();
            let mut rest: Vec<_> = self
                .library
                .entries
                .iter()
                .filter(|e| !out.iter().any(|r| r.path == e.path))
                .cloned()
                .collect();
            self.library.sort_entries(
                &mut rest,
                crate::library::state::SortBy::natural(crate::library::state::Sort::Edited),
            );
            out.extend(rest);
            out.into_iter().map(|e| (e, Vec::new())).collect()
        } else {
            self.ranked_files(&words)
                .into_iter()
                .map(|(e, h)| (e, h.lit))
                .collect()
        };
        ranked
            .into_iter()
            .take(LAYERS_MAX)
            .map(|(e, hits)| {
                let project = self
                    .library
                    .project_of(&e)
                    .map(|p| self.library.shown_project(p))
                    .unwrap_or_else(|| "Unfiled".into());
                let age =
                    crate::library::clock::relative_label(crate::library::clock::since(e.modified));
                let open = self.tab_of_path(&e.path).is_some();
                DocHit {
                    name: self.library.shown_entry(&e),
                    note: match open {
                        true => format!("Open · {project} · {age}"),
                        false => format!("{project} · {age}"),
                    },
                    path: e.path,
                    hits,
                }
            })
            .collect()
    }

    /// The list for this frame: ranked commands, then layers, then the verbs not
    /// available here; or *Recent* and the target's own rows for an empty query.
    fn palette_sections(&self, pal: &Palette) -> Vec<Section> {
        let needle = pal.query.trim();
        match pal.scope {
            Scope::Layers => {
                let (hits, _) = self.palette_layers(needle, LAYERS_MAX);
                return vec![Section {
                    title: None,
                    entries: hits.into_iter().map(Entry::Layer).collect(),
                }];
            }
            Scope::Documents => {
                return vec![Section {
                    title: None,
                    entries: self
                        .palette_documents(needle)
                        .into_iter()
                        .map(Entry::Doc)
                        .collect(),
                }];
            }
            Scope::All => {}
        }
        let cmds = self.palette_commands(pal);
        let recents = &self.prefs.palette_recent;
        let runs = self.saved_script_keys();
        let recency = |c: &Cmd| {
            let key = recent_key(c.item, &runs);
            recents.iter().position(|k| *k == key).unwrap_or(usize::MAX)
        };
        if needle.is_empty() {
            let mut recent: Vec<(usize, Cmd)> = Vec::new();
            let mut own = Vec::new();
            for cmd in cmds {
                if cmd.absent {
                    continue;
                }
                let r = recency(&cmd);
                if r < RECENT {
                    recent.push((r, cmd));
                } else if cmd.own {
                    own.push(cmd);
                }
            }
            recent.sort_by_key(|(r, _)| *r);
            let mut out = Vec::new();
            if !recent.is_empty() {
                out.push(Section {
                    title: Some("Recent"),
                    entries: recent.into_iter().map(|(_, c)| Entry::Cmd(c)).collect(),
                });
            }
            if !own.is_empty() {
                out.push(Section {
                    title: Some(match pal.snapshot.target {
                        Target::Canvas => "For the page",
                        Target::TextSession => "For the text",
                        Target::Points => "For the points",
                        Target::Guide(_) => "For the guide",
                        _ => "For the selection",
                    }),
                    entries: own.into_iter().map(Entry::Cmd).collect(),
                });
            }
            return out;
        }

        let query = query_words(needle);
        let mut live = Vec::new();
        let mut absent = Vec::new();
        for (order, mut cmd) in cmds.into_iter().enumerate() {
            let Some((r, hits)) = rank(&cmd.label, cmd.item.aliases(), &query) else {
                continue;
            };
            cmd.rank = r;
            cmd.hits = hits;
            if cmd.absent {
                absent.push((order, cmd));
            } else {
                live.push((order, cmd));
            }
        }
        // Dim rows rank with the live ones, so the list does not reshuffle as the
        // selection changes what is dim; ties keep registry order.
        live.sort_by_key(|(order, c)| (c.rank, recency(c), *order));
        absent.sort_by_key(|(order, c)| (c.rank, *order));
        let mut out = Vec::new();
        if !live.is_empty() {
            out.push(Section {
                title: None,
                entries: live.into_iter().map(|(_, c)| Entry::Cmd(c)).collect(),
            });
        }
        let (hits, total) = self.palette_layers(needle, LAYER_HITS);
        if !hits.is_empty() {
            let mut entries: Vec<Entry> = hits.into_iter().map(Entry::Layer).collect();
            if total > LAYER_HITS {
                entries.push(Entry::More(total - LAYER_HITS));
            }
            out.push(Section {
                title: Some("Layers"),
                entries,
            });
        }
        if !absent.is_empty() {
            out.push(Section {
                title: Some("Not available here"),
                entries: absent.into_iter().map(|(_, c)| Entry::Cmd(c)).collect(),
            });
        }
        out
    }

    /// The footer's left half: what the rows act on.
    fn palette_target_note(&self, target: Target) -> String {
        match target {
            Target::TextSession => "Editing text".into(),
            Target::Points => "Points on the path".into(),
            // The palette never opens on one: the menu needs the point under it.
            Target::MeshPoint { .. } => "A mesh point".into(),
            Target::Guide(_) => "A guide".into(),
            Target::Page(p) => self.shown_page_name(p),
            Target::Flow(f) => self
                .session
                .doc
                .page(f.page)
                .and_then(|p| {
                    let at = p.flows.iter().position(|x| x.id == f.flow)?;
                    Some(crate::private::flow(&p.flows[at].name, at).into_owned())
                })
                .unwrap_or_default(),
            Target::Canvas | Target::PanelBackground => "Nothing selected".into(),
            Target::Layer { id, .. } => {
                let name = crate::private::layer(&self.session.doc, id).into_owned();
                match self.session.selection.ids().len() {
                    0 | 1 => name,
                    2 => format!("{name} and 1 more"),
                    n => format!("{name} and {} more", n - 1),
                }
            }
        }
    }

    /// Run a command row: remembered in *Recent*, then dispatched as its menu row
    /// would be. The palette is already closed, so a dialog never opens under it.
    fn run_palette_item(&mut self, ctx: &egui::Context, item: Item, target: Target) {
        let key = recent_key(item, &self.saved_script_keys());
        let recent = &mut self.prefs.palette_recent;
        recent.retain(|k| *k != key);
        recent.insert(0, key);
        recent.truncate(RECENT);
        self.prefs.save();
        // No pointer: a paste lands where the chord's does.
        if item == Item::PasteHere && target != Target::TextSession {
            self.dispatch(ctx, Action::Paste);
        } else {
            self.perform_menu_item(ctx, item, target, None);
        }
    }

    /// Select a layer as a click on its layers-panel row does, or add it with
    /// Shift, and bring it into view without changing the zoom. The panel opens
    /// its parents itself, on the selection change.
    fn pick_palette_layer(&mut self, id: NodeId, add: bool) {
        if add {
            if !self.session.selection.ids().contains(&id) {
                self.session.selection.toggle(id);
            }
        } else {
            self.session.selection.set_one(id);
        }
        self.layers_range_anchor = Some(id);
        self.reveal_selection();
    }

    /// Draw the open palette and answer this frame's keys and clicks.
    ///
    /// A modal with a clear backdrop: a click outside closes it and is not passed
    /// on, and nothing behind it dims.
    pub(crate) fn palette_ui(&mut self, ctx: &egui::Context, canvas: egui::Rect, keys: Keys) {
        let Some(mut pal) = self.palette.take() else {
            return;
        };
        if keys.cheatsheet {
            self.open_cheatsheet(crate::cheatsheet::Opened::Editor);
            return;
        }
        if self.modal_is_up() || keys.escape || keys.close {
            return;
        }
        // `Tab` swaps commands and layers; the documents scope keeps it.
        if keys.tab {
            pal.scope = match pal.scope {
                Scope::All => Scope::Layers,
                Scope::Layers => Scope::All,
                Scope::Documents => Scope::Documents,
            };
        }
        let target = self.palette_target();
        pal.snapshot.target = target;

        // Backspace on an empty field takes the scope's chip off; read before the
        // field, which would see nothing to delete.
        if pal.scope != Scope::All
            && pal.query.is_empty()
            && ctx.input(|i| i.key_pressed(egui::Key::Backspace))
        {
            pal.scope = Scope::All;
        }

        let sections = self.palette_sections(&pal);
        let count: usize = sections.iter().map(|s| s.entries.len()).sum();
        let now = (pal.query.clone(), pal.scope);
        if pal.reset_for.as_ref() != Some(&now) {
            pal.reset_for = Some(now);
            pal.highlight = sections
                .iter()
                .flat_map(|s| &s.entries)
                .position(|e| !matches!(e, Entry::Cmd(c) if !c.enabled))
                .unwrap_or(0);
        }
        if count == 0 {
            pal.highlight = 0;
        } else {
            pal.highlight = pal.highlight.min(count - 1);
            if let Some(step) = keys.step {
                let last = count - 1;
                pal.highlight = match step {
                    Step::Next if pal.highlight == last => 0,
                    Step::Next => pal.highlight + 1,
                    Step::Prev if pal.highlight == 0 => last,
                    Step::Prev => pal.highlight - 1,
                    Step::PageDown => (pal.highlight + PAGE).min(last),
                    Step::PageUp => pal.highlight.saturating_sub(PAGE),
                };
                pal.scroll = true;
            }
        }

        let run_of = |e: &Entry, add: bool| match e {
            Entry::Cmd(c) => c.enabled.then_some(Run::Cmd(c.item)),
            Entry::Layer(l) => Some(Run::Layer { id: l.id, add }),
            Entry::Doc(d) => Some(Run::Doc(d.path.clone())),
            Entry::More(_) => Some(Run::More),
        };
        let mut run: Option<Run> = None;
        if keys.enter || keys.shift_enter {
            run = sections
                .iter()
                .flat_map(|s| &s.entries)
                .nth(pal.highlight)
                .and_then(|e| run_of(e, keys.shift_enter));
        }

        let note = self.palette_target_note(target);
        let area = crate::ui::canvas_popup_area(
            ctx,
            egui::Id::unique("command-palette"),
            canvas,
            egui::Vec2::ZERO,
        );
        let moved = ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO);
        let mut clicked: Option<usize> = None;
        let mut hovered: Option<usize> = None;
        let modal = egui::Modal::new(egui::Id::unique("command-palette"))
            .area(area)
            .backdrop_color(egui::Color32::TRANSPARENT)
            // Batch rename's card, as every popup over the canvas wears.
            .frame(crate::settings::card_frame())
            .show(ctx, |ui| {
                ui.set_width(W);
                ui.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
                palette_field(ui, &mut pal);
                crate::ui::card_rule(ui);
                let mut index = 0usize;
                egui::ScrollArea::vertical()
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    // The field and the footer never scroll.
                    .max_height(crate::ui::CANVAS_POPUP_LIST_H)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::same(PAD as i8))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                if count == 0 {
                                    no_match(ui, &pal);
                                }
                                for section in &sections {
                                    if let Some(title) = section.title {
                                        section_label(ui, title);
                                    }
                                    for entry in &section.entries {
                                        let lit = index == pal.highlight;
                                        let resp = match entry {
                                            Entry::Cmd(c) => cmd_row(ui, c, lit),
                                            Entry::Layer(l) => layer_row(ui, l, lit),
                                            Entry::Doc(d) => doc_row(ui, d, lit),
                                            Entry::More(n) => more_row(ui, *n, lit),
                                        };
                                        if lit && pal.scroll {
                                            resp.scroll_to_me(None);
                                        }
                                        if resp.clicked() {
                                            clicked = Some(index);
                                        }
                                        if resp.hovered() && moved {
                                            hovered = Some(index);
                                        }
                                        index += 1;
                                    }
                                }
                            });
                    });
                crate::ui::card_rule(ui);
                let flat = sections.iter().flat_map(|s| &s.entries);
                let why = match flat.clone().nth(pal.highlight) {
                    Some(Entry::Cmd(c)) if !c.enabled => c.why.as_deref(),
                    _ => None,
                };
                let note = match pal.scope {
                    Scope::Documents if pal.query.trim().is_empty() => "Recent first".into(),
                    Scope::Documents => "Best match first".into(),
                    _ => note,
                };
                footer(ui, why, &note, pal.scope);
            });
        pal.scroll = false;
        if let Some(i) = hovered {
            pal.highlight = i;
        }
        if let Some(i) = clicked {
            pal.highlight = i;
            let add = ctx.input(|i| i.modifiers.shift);
            run = sections
                .iter()
                .flat_map(|s| &s.entries)
                .nth(i)
                .and_then(|e| run_of(e, add));
        }
        if modal.backdrop_response.clicked() {
            return;
        }
        match run {
            // A scope, not a verb: the palette stays, emptied, on the documents.
            Some(Run::Cmd(Item::GoToDocument)) => {
                pal.scope = Scope::Documents;
                pal.query.clear();
                self.palette = Some(pal);
            }
            Some(Run::Cmd(item)) => {
                if item == Item::Tool(Tool::Chart)
                    && let Some(kind) = chart_kind_asked(&query_words(&pal.query))
                {
                    self.rail.chart = kind;
                }
                // Closed first: the verb may open a dialog or a modal.
                self.run_palette_item(ctx, item, target);
                ctx.request_repaint();
            }
            Some(Run::Layer { id, add }) => {
                self.pick_palette_layer(id, add);
                ctx.request_repaint();
            }
            Some(Run::Doc(path)) => {
                self.begin_open(&path);
                ctx.request_repaint();
            }
            Some(Run::More) => {
                pal.scope = Scope::Layers;
                self.palette = Some(pal);
            }
            None => self.palette = Some(pal),
        }
    }
}

/// The search field, with the *Layers* chip in front of it in that scope.
fn palette_field(ui: &mut egui::Ui, pal: &mut Palette) {
    ui.allocate_ui_with_layout(
        egui::vec2(W, FIELD_H),
        egui::Layout::left_to_right(egui::Align::Center),
        |ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            // The glyph sits where the rows' glyphs do: the list's inset plus a row's.
            ui.add_space(PAD + 8.0);
            ui.label(
                egui::RichText::new(icon::MAGNIFYING_GLASS)
                    .font(theme::icon_font(16.0))
                    .color(theme::text::faint()),
            );
            let _ = match pal.scope {
                Scope::Layers => crate::ui::scope_chip(ui, icon::STACK, "Layers", None),
                Scope::Documents => crate::ui::scope_chip(ui, icon::FILES, "Documents", None),
                Scope::All => None,
            };
            #[expect(
                clippy::disallowed_methods,
                reason = "the command palette's field, its own scale by design"
            )]
            let resp = ui.add(
                egui::TextEdit::singleline(&mut pal.query)
                    .id(egui::Id::unique("command-palette-field"))
                    .frame(egui::Frame::NONE)
                    .desired_width(f32::INFINITY)
                    .font(egui::FontId::proportional(crate::ui::HEAD_PT))
                    .text_color(color::text())
                    .hint_text(
                        egui::RichText::new(match pal.scope {
                            Scope::Layers => "Search layers",
                            Scope::Documents => "Search documents",
                            Scope::All => "Search commands and layers",
                        })
                        .size(crate::ui::HEAD_PT)
                        .color(theme::text::faint()),
                    ),
            );
            // Every frame: the palette owns the keyboard while it is open.
            if !resp.has_focus() {
                resp.request_focus();
            }
        },
    );
}

/// A section's eyebrow, sat 5pt above the section's first row.
pub(crate) fn section_label(ui: &mut egui::Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), SECTION_H),
        egui::Sense::empty(),
    );
    crate::ui::paint_eyebrow(
        ui.painter(),
        egui::pos2(rect.left() + 8.0, rect.bottom() - 5.0),
        egui::Align2::LEFT_BOTTOM,
        title,
    );
}

/// `text` with `hits` in `hit`, for one row's label: one line, cut with an
/// ellipsis at the width [`row_texts`] gives it.
pub(crate) fn lit_label(
    text: &str,
    hits: &[Range<usize>],
    font: egui::FontId,
    base: egui::Color32,
    hit: egui::Color32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let plain = egui::TextFormat::simple(font.clone(), base);
    let lit = egui::TextFormat::simple(font, hit);
    let mut at = 0;
    for r in hits {
        if r.start < at
            || r.end > text.len()
            || !text.is_char_boundary(r.start)
            || !text.is_char_boundary(r.end)
        {
            continue;
        }
        job.append(&text[at..r.start], 0.0, plain.clone());
        job.append(&text[r.clone()], 0.0, lit.clone());
        at = r.end;
    }
    job.append(&text[at..], 0.0, plain);
    job.wrap = egui::text::TextWrapping {
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
        ..Default::default()
    };
    job
}

/// A list row's corner.
const ROW_RADIUS: u8 = 5;

/// A list row's ground while it is the highlighted one: the accent wash, or a
/// neutral one on a row that cannot run. A row at rest has none.
pub(crate) fn row_ground(p: &egui::Painter, rect: egui::Rect, lit: bool, live: bool) {
    if lit {
        let fill = match live {
            true => highlight_fill(),
            false => theme::color::text_a(20),
        };
        p.rect_filled(rect, egui::CornerRadius::same(ROW_RADIUS), fill);
    }
}

/// A list row's glyph, centred in the glyph column.
pub(crate) fn row_glyph(p: &egui::Painter, rect: egui::Rect, glyph: &str, ink: egui::Color32) {
    p.text(
        egui::pos2(rect.left() + ROW_GLYPH_X, rect.center().y),
        egui::Align2::CENTER_CENTER,
        glyph,
        theme::icon_font(ROW_GLYPH_PT),
        ink,
    );
}

/// A list row's label from the label column, and its caption-size `note`
/// right-aligned against `right`. The label says what the row is, so it keeps
/// its whole width and the note is cut first; a note left less than
/// [`ROW_NOTE_MIN`] is dropped, and only a label wider than the row is cut.
pub(crate) fn row_texts(
    p: &egui::Painter,
    rect: egui::Rect,
    right: f32,
    mut label: egui::text::LayoutJob,
    note: Option<(&str, egui::Color32)>,
) {
    let label_x = rect.left() + ROW_LABEL_X;
    let y = rect.center().y;
    label.wrap.max_width = (right - label_x).max(0.0);
    let label = p.layout_job(label);
    let label_w = label.size().x;
    p.galley(
        egui::pos2(label_x, y - label.size().y / 2.0),
        label,
        color::text(),
    );
    let Some((note, ink)) = note.filter(|(n, _)| !n.is_empty()) else {
        return;
    };
    let room = right - (label_x + label_w + ROW_NOTE_GAP);
    if room < ROW_NOTE_MIN {
        return;
    }
    let mut job = egui::text::LayoutJob::single_section(
        note.to_owned(),
        egui::TextFormat::simple(egui::FontId::proportional(crate::ui::CAPTION_PT), ink),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: room,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    p.galley(egui::pos2(right - g.size().x, y - g.size().y / 2.0), g, ink);
}

/// [`row_texts`] for a row whose note is short and says something about the
/// row (the script list's *2 inputs*): the note keeps its width and the label
/// is cut to what is left, down to half the row. Answers whether the label was
/// cut, so the row can show it whole in a tooltip.
pub(crate) fn row_texts_note_kept(
    p: &egui::Painter,
    rect: egui::Rect,
    right: f32,
    label: egui::text::LayoutJob,
    note: Option<(&str, egui::Color32)>,
) -> bool {
    let label_x = rect.left() + ROW_LABEL_X;
    let note_w = note.filter(|(n, _)| !n.is_empty()).map_or(0.0, |(n, ink)| {
        p.layout_no_wrap(
            n.to_owned(),
            egui::FontId::proportional(crate::ui::CAPTION_PT),
            ink,
        )
        .size()
        .x + ROW_NOTE_GAP
    });
    let whole = right - label_x;
    let room = (whole - note_w).max(whole / 2.0);
    let full_w = p
        .layout_job(egui::text::LayoutJob {
            wrap: egui::text::TextWrapping::no_max_width(),
            ..label.clone()
        })
        .size()
        .x;
    row_texts(p, rect, label_x + room, label, None);
    if let Some((n, ink)) = note.filter(|(n, _)| !n.is_empty()) {
        let g = p.layout_no_wrap(
            n.to_owned(),
            egui::FontId::proportional(crate::ui::CAPTION_PT),
            ink,
        );
        if g.size().x <= whole - room - ROW_NOTE_GAP + 0.5 {
            p.galley(
                egui::pos2(right - g.size().x, rect.center().y - g.size().y / 2.0),
                g,
                ink,
            );
        }
    }
    full_w > room + 0.5
}

/// A chord as keycaps would read it in one chip, `Ctrl + K` (`⌘K` on macOS), its
/// right edge at `right`; answers its width. The library's search rows wear it too.
pub(crate) fn chip(ui: &egui::Ui, right: f32, y: f32, accel: &str, live: bool) -> f32 {
    let p = ui.painter();
    let text = crate::input::keys(accel).replace('+', " + ");
    let galley = p.layout_no_wrap(
        text,
        egui::FontId::proportional(crate::ui::CAPTION_PT),
        theme::color::text_a(if live { 125 } else { 70 }), // text-ink: on the chord chip's ground
    );
    let size = galley.size() + egui::vec2(10.0, 4.0);
    let rect = egui::Rect::from_min_size(egui::pos2(right - size.x, y - size.y / 2.0), size);
    p.rect_filled(
        rect,
        egui::CornerRadius::same(4),
        theme::color::text_a(if live { 18 } else { 10 }),
    );
    p.galley(
        rect.min + egui::vec2(5.0, 2.0),
        galley,
        theme::text::faint(),
    );
    size.x
}

/// One command row: glyph or tick, the label with the query lit, the group it
/// comes from (or, for a row not available here, what it needs), the chord.
fn cmd_row(ui: &mut egui::Ui, c: &Cmd, lit: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    let live = c.enabled;
    row_ground(&p, rect, lit, live);
    match c.checked {
        Some(true) => {
            let ink = match live {
                true => color::accent_300(),
                false => theme::text::disabled(),
            };
            row_glyph(&p, rect, icon::CHECK, ink);
        }
        Some(false) => {}
        None => {
            let ink = match () {
                _ if !live => theme::text::disabled(),
                _ if lit => color::accent_200(),
                _ => theme::text::dim(),
            };
            row_glyph(&p, rect, c.glyph, ink);
        }
    }

    // Right to left: the chord, then the group or the need.
    let mut right = rect.right() - 8.0;
    if let Some(accel) = c.accel.filter(|_| !c.absent) {
        right -= chip(ui, right, rect.center().y, accel, live) + 8.0;
    }
    let side = if c.absent {
        c.why.as_deref().unwrap_or_default()
    } else {
        c.group.label()
    };
    let side_ink = match live {
        true => theme::text::faint(),
        false => theme::text::disabled(),
    };
    let (base, hit) = if live {
        (
            if lit {
                color::text()
            } else {
                theme::text::strong()
            },
            color::accent_300(),
        )
    } else {
        (
            theme::text::faint(),
            color::accent_300().gamma_multiply(0.6),
        )
    };
    let job = lit_label(&c.label, &c.hits, row_font(), base, hit);
    row_texts(&p, rect, right, job, Some((side, side_ink)));
    resp
}

/// A list row's label face.
pub(crate) fn row_font() -> egui::FontId {
    egui::FontId::proportional(crate::ui::CONTROL_PT)
}

/// One layer row: its kind glyph, its name with the match lit, its parents
/// (cut from the left when long), and the panel's hidden or locked mark.
fn layer_row(ui: &mut egui::Ui, l: &LayerHit, lit: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    row_ground(&p, rect, lit, true);
    row_glyph(&p, rect, l.glyph, l.tint);
    let mut right = rect.right() - 8.0;
    let mark = if l.hidden {
        Some(icon::EYE_SLASH)
    } else if l.locked {
        Some(icon::LOCK_SIMPLE_FILL)
    } else {
        None
    };
    if let Some(mark) = mark {
        p.text(
            egui::pos2(right, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            mark,
            theme::icon_font(13.0),
            theme::text::faint(),
        );
        right -= 13.0 + 8.0;
    }
    let label_x = rect.left() + ROW_LABEL_X;
    let mut job = lit_label(
        &l.name,
        &l.hits,
        row_font(),
        if lit {
            color::text()
        } else {
            theme::text::strong()
        },
        color::accent_300(),
    );
    // The name keeps at least half the row; the path takes what is left.
    job.wrap.max_width = ((right - label_x) * 0.6).max(0.0);
    let name = p.layout_job(job);
    let name_w = name.size().x;
    p.galley(
        egui::pos2(label_x, rect.center().y - name.size().y / 2.0),
        name,
        color::text(),
    );
    let room = right - (label_x + name_w + 12.0);
    if room > 20.0 && !l.path.is_empty() {
        let font = egui::FontId::proportional(crate::ui::CAPTION_PT);
        // Cut from the left, a whole parent at a time: the nearest parent is the
        // one that tells two same-named layers apart.
        let mut parts: Vec<&str> = l.path.split(" / ").collect();
        let mut text = l.path.clone();
        let mut galley = p.layout_no_wrap(text.clone(), font.clone(), theme::text::faint());
        while galley.size().x > room && parts.len() > 1 {
            parts.remove(0);
            text = format!("… / {}", parts.join(" / "));
            galley = p.layout_no_wrap(text.clone(), font.clone(), theme::text::faint());
        }
        if galley.size().x <= room {
            p.galley(
                egui::pos2(
                    right - galley.size().x,
                    rect.center().y - galley.size().y / 2.0,
                ),
                galley,
                theme::text::faint(),
            );
        }
    }
    resp
}

/// One document row: the file glyph, its name with the match lit, and its
/// project and age, as the library's search rows carry them.
fn doc_row(ui: &mut egui::Ui, d: &DocHit, lit: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    row_ground(&p, rect, lit, true);
    row_glyph(
        &p,
        rect,
        icon::DOCUMENT,
        if lit {
            color::accent_200()
        } else {
            theme::text::dim()
        },
    );
    let job = lit_label(
        &d.name,
        &d.hits,
        row_font(),
        if lit {
            color::text()
        } else {
            theme::text::strong()
        },
        color::accent_300(),
    );
    row_texts(
        &p,
        rect,
        rect.right() - 8.0,
        job,
        Some((&d.note, theme::text::faint())),
    );
    resp
}

/// *N more layers*, which opens the layers-only scope.
fn more_row(ui: &mut egui::Ui, n: usize, lit: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), ROW_H - 2.0),
        egui::Sense::click(),
    );
    let p = ui.painter().clone();
    row_ground(&p, rect, lit, true);
    p.text(
        egui::pos2(rect.left() + ROW_LABEL_X, rect.center().y),
        egui::Align2::LEFT_CENTER,
        if n == 1 {
            "1 more layer".to_string()
        } else {
            format!("{n} more layers")
        },
        egui::FontId::proportional(crate::ui::SMALL_PT),
        theme::text::muted(),
    );
    chip(ui, rect.right() - 8.0, rect.center().y, "Tab", true);
    resp
}

/// The list's place when nothing matches: one line naming what was searched.
fn no_match(ui: &mut egui::Ui, pal: &Palette) {
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 40.0), egui::Sense::empty());
    let text = match (pal.scope, pal.query.trim().is_empty()) {
        (Scope::Layers | Scope::Documents, _) if crate::private::on() => {
            crate::private::DECLINE_SEARCH
        }
        (Scope::Layers, true) => "This document has no layers",
        (Scope::Layers, false) => "No layers match",
        (Scope::Documents, true) => "The library has no documents",
        (Scope::Documents, false) => "No documents match",
        (Scope::All, _) => "No commands or layers match",
    };
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.with_min_x(rect.left() + 8.0))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| crate::ui::empty_note(ui, text),
    );
}

/// The target (or the highlighted row's reason) and the keys.
fn footer(ui: &mut egui::Ui, why: Option<&str>, note: &str, scope: Scope) {
    let keys = match scope {
        Scope::Layers => "Enter select · Shift+Enter add · Tab commands · Esc close",
        Scope::Documents => "Enter open · Bksp all commands · Esc close",
        Scope::All => "↑↓ move · Enter run · Tab layers · Esc close",
    };
    let text = match why {
        Some(why) => crate::input::keys(why),
        None => note.into(),
    };
    footer_line(
        ui,
        FooterLine {
            left: (&text, caption_font(), theme::text::muted()),
            right: Some((&crate::input::keys(keys), theme::text::dim())),
            ..Default::default()
        },
    );
}

/// The caption face a footer and a row's note are set in.
pub(crate) fn caption_font() -> egui::FontId {
    egui::FontId::proportional(crate::ui::CAPTION_PT)
}

/// What one card footer says: a glyph, the left text and the right text.
pub(crate) struct FooterLine<'a> {
    /// A glyph before the left text, in its ink.
    pub(crate) glyph: Option<(&'a str, egui::Color32)>,
    /// The glyph is the loading spinner, turning, in its ink: work is under way.
    pub(crate) spinner: Option<egui::Color32>,
    /// The left text, its face and its ink: cut first when the two meet.
    pub(crate) left: (&'a str, egui::FontId, egui::Color32),
    /// The right text and its ink, in the caption face, kept whole.
    pub(crate) right: Option<(&'a str, egui::Color32)>,
}

impl Default for FooterLine<'_> {
    fn default() -> Self {
        Self {
            glyph: None,
            spinner: None,
            left: ("", caption_font(), theme::text::muted()),
            right: None,
        }
    }
}

/// A canvas card's footer, [`FOOTER_H`] tall and as wide as the card: the
/// palette's, the command bar's and its error caption. The right text is kept
/// whole up to half the footer, past which it is cut to one row (a value the
/// bar copies can be any length), and the left is cut to the room left.
pub(crate) fn footer_line(ui: &mut egui::Ui, line: FooterLine<'_>) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), FOOTER_H),
        egui::Sense::empty(),
    );
    let p = ui.painter();
    // The text's optical centre, a point above the box's.
    let y = rect.center().y - FOOTER_TEXT_LIFT;
    let mut right = rect.right() - FOOTER_INSET;
    if let Some((text, ink)) = line.right {
        let mut job = egui::text::LayoutJob::single_section(
            text.to_owned(),
            egui::TextFormat::simple(caption_font(), ink),
        );
        job.wrap = egui::text::TextWrapping {
            max_width: ((rect.width() - 2.0 * FOOTER_INSET) / 2.0).max(0.0),
            max_rows: 1,
            break_anywhere: true,
            overflow_character: Some('…'),
        };
        let g = p.layout_job(job);
        right -= g.size().x;
        p.galley(egui::pos2(right, y - g.size().y / 2.0), g, ink);
        right -= 16.0;
    }
    let mut left = rect.left() + FOOTER_INSET;
    if let Some((glyph, ink)) = line.glyph {
        p.text(
            egui::pos2(left, y),
            egui::Align2::LEFT_CENTER,
            glyph,
            theme::icon_font(FOOTER_GLYPH_PT),
            ink,
        );
        left += FOOTER_GLYPH_PT + 8.0;
    } else if let Some(ink) = line.spinner {
        let centre = egui::pos2(left + FOOTER_GLYPH_PT / 2.0, y);
        let now = ui.input(|i| i.time);
        crate::ui::paint_spinner(p, centre, FOOTER_GLYPH_PT, ink, now);
        ui.ctx().request_repaint();
        left += FOOTER_GLYPH_PT + 8.0;
    }
    let (text, font, ink) = line.left;
    let mut job =
        egui::text::LayoutJob::single_section(text.to_owned(), egui::TextFormat::simple(font, ink));
    job.wrap = egui::text::TextWrapping {
        max_width: (right - left).max(0.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    p.galley(egui::pos2(left, y - g.size().y / 2.0), g, ink);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn q(s: &str) -> Vec<String> {
        query_words(s)
    }

    /// *Recent* keeps a *Run* row by its script: once the list shifts under it,
    /// the row that runs that script is the recent one, and no other.
    /// flip: `recent_key` answering `verb_key` for a *Run* row → fails at "the
    /// script that ran".
    #[test]
    fn recent_keeps_a_run_by_its_script() {
        use mastik_core::{Operation, Script, Transaction};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let add = |app: &mut MastikApp, name: &str, index: usize| {
            let id = app.session.ids.mint_script();
            let script = Script {
                id,
                name: name.into(),
                source: "print(1)".into(),
            };
            assert!(
                app.session
                    .commit(Transaction(vec![Operation::AddScript { script, index }]))
            );
            id
        };
        let a = add(&mut app, "Align", 0);
        add(&mut app, "Tidy", 1);
        app.run_palette_item(&ctx, Item::RunScript(1), Target::Canvas);
        let kept = app.prefs.palette_recent.first().cloned();
        assert!(
            app.session
                .commit(Transaction(vec![Operation::RemoveScript { id: a }]))
        );
        let runs = app.saved_script_keys();
        assert_eq!(
            Some(recent_key(Item::RunScript(0), &runs)),
            kept,
            "the script that ran"
        );
        add(&mut app, "Zeta", 1);
        let runs = app.saved_script_keys();
        assert_ne!(
            Some(recent_key(Item::RunScript(1), &runs)),
            kept,
            "not another"
        );
    }

    /// A footer's right text of any length or lines stays on one row inside
    /// the card, the left text still shown.
    /// flip: `footer_line` laying the right text out unwrapped → fails at
    /// "inside the card".
    #[test]
    fn a_long_right_text_stays_inside_the_footer() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let card = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(560.0, 200.0));
        let copied = format!("Enter copies {}\nand more", "x".repeat(400));
        let mut footer = egui::Rect::NOTHING;
        let out = ctx.run_ui(Default::default(), |ui| {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card));
            footer_line(
                &mut child,
                FooterLine {
                    left: ("sel.text", caption_font(), egui::Color32::WHITE),
                    right: Some((&copied, egui::Color32::WHITE)),
                    ..Default::default()
                },
            );
            footer = child.min_rect();
        });
        let texts: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.rect.translate(t.pos.to_vec2())),
                _ => None,
            })
            .collect();
        assert_eq!(texts.len(), 2, "fixture: both texts are drawn");
        for r in &texts {
            assert!(
                r.left() >= footer.left() && r.right() <= footer.right(),
                "inside the card: {r:?} in {footer:?}"
            );
            assert!(r.bottom() <= footer.bottom(), "one row: {r:?}");
        }
        assert!(
            texts.iter().all(|r| r.width() > 20.0),
            "the left text shows"
        );
    }

    /// A rectangle named *Card* at the top of the document's root.
    pub(crate) fn add_rect(app: &mut MastikApp) -> NodeId {
        add_named(app, "Card")
    }

    /// A rectangle named `name` at the top of the document's root.
    fn add_named(app: &mut MastikApp, name: &str) -> NodeId {
        use mastik_core::{NodeKind, Operation, Transaction};
        let s = &mut app.session;
        let id = s.ids.mint();
        let parent = s.doc.first_page();
        let index = s.doc.get(parent).map_or(0, |n| n.children().len());
        assert!(s.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some(name.into()),
        }])));
        id
    }

    /// Query words match word starts in any order, each taking a different word.
    #[test]
    fn words_match_word_starts_in_any_order() {
        let (r, hits) = rank("Align horizontal centres", &[], &q("al c")).expect("matches");
        assert_eq!(r, 1);
        assert_eq!(hits, vec![0..2, 17..18]);
        assert!(rank("Align horizontal centres", &[], &q("c al")).is_some());
        // One label word cannot answer two query words.
        assert!(rank("Group selection", &[], &q("g g")).is_none());
        // Inside a word is not a start.
        assert!(rank("Ungroup", &[], &q("group")).is_none());
        // A query of no words matches nothing.
        assert!(rank("Cut", &[], &q("🔥")).is_none());
    }

    /// A prefix of the whole label outranks scattered word starts, which outrank
    /// an alias.
    #[test]
    fn a_whole_prefix_outranks_word_starts_and_aliases() {
        assert_eq!(rank("Bring to front", &[], &q("bring to f")).unwrap().0, 0);
        assert_eq!(rank("Bring to front", &[], &q("bring f")).unwrap().0, 1);
        assert_eq!(rank("Bring to front", &[], &q("front")).unwrap().0, 1);
        let (r, hits) = rank("Copy as SVG", &["svg", "vector"], &q("vector")).unwrap();
        assert_eq!((r, hits.len()), (2, 0));
    }

    /// A chart-kind word is one of *Insert chart*'s aliases, so the row it picks is
    /// the row it finds; a query naming no kind, or two, picks none.
    #[test]
    fn a_chart_alias_names_its_kind() {
        let aliases = Item::Tool(Tool::Chart).aliases();
        for (word, _) in Item::CHART_KIND_WORDS {
            assert!(aliases.contains(&word), "{word} finds Insert chart");
        }
        assert_eq!(chart_kind_asked(&q("spider")), Some(ChartKind::Radar));
        assert_eq!(
            chart_kind_asked(&q("insert brid")),
            Some(ChartKind::Waterfall)
        );
        assert_eq!(chart_kind_asked(&q("chart")), None);
        assert_eq!(chart_kind_asked(&q("radar waterfall")), None);
    }

    /// Through real frames: *radar* then `Enter` arms the chart tool on Radar, and
    /// a plain *chart* keeps the rail's kind.
    /// flip: `Run::Cmd` not setting `rail.chart` → fails at "radar arms Radar".
    #[test]
    fn a_chart_alias_arms_its_kind() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let none = egui::Modifiers::NONE;
        app.rail.chart = ChartKind::Pie;
        type_into_palette(&ctx, &mut app, "chart");
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert_eq!(app.tool, Tool::Chart, "fixture: Enter ran Insert chart");
        assert_eq!(app.rail.chart, ChartKind::Pie, "chart keeps the kind");
        app.choose_tool(Tool::Select);
        type_into_palette(&ctx, &mut app, "radar");
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert_eq!(app.tool, Tool::Chart, "fixture: Enter ran Insert chart");
        assert_eq!(app.rail.chart, ChartKind::Radar, "radar arms Radar");
    }

    /// One frame of the whole app, with these events and modifiers held.
    fn pass(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let mut frame = eframe::Frame::_new_kittest();
        let input = crate::input::with_modifiers(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1320.0, 820.0),
                )),
                events,
                ..Default::default()
            },
            modifiers,
        );
        let _ = ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame));
    }

    fn key(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    const CTRL: egui::Modifiers = egui::Modifiers {
        alt: false,
        ctrl: true,
        shift: false,
        mac_cmd: false,
        command: true,
    };

    /// Through real frames: `Ctrl+K` opens the palette, typing filters it, and
    /// `Enter` closes it and runs the top row — here *Show rulers*.
    ///
    /// flip: dropping `Ctrl+K`'s row from `input::BINDINGS` → fails at "Ctrl+K opens".
    #[test]
    fn ctrl_k_typing_and_enter_run_the_top_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let none = egui::Modifiers::NONE;
        pass(&ctx, &mut app, Vec::new(), none);
        pass(&ctx, &mut app, vec![key(egui::Key::K, CTRL)], CTRL);
        assert!(app.palette.is_some(), "Ctrl+K opens the palette");
        // A frame for the field to take focus before the text arrives.
        pass(&ctx, &mut app, Vec::new(), none);
        pass(
            &ctx,
            &mut app,
            vec![egui::Event::Text("show rul".into())],
            none,
        );
        assert_eq!(
            app.palette.as_ref().map(|p| p.query.as_str()),
            Some("show rul")
        );
        let before = app.show_rulers;
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert!(app.palette.is_none(), "Enter closes the palette");
        assert_ne!(app.show_rulers, before, "and runs Show rulers");
        assert_eq!(
            app.prefs.palette_recent.first().map(String::as_str),
            Some("ViewSwitch(Rulers)")
        );
    }

    /// *Show Transform* opens the card and puts the keyboard in its first field.
    ///
    /// flip: dropping the `request_focus` in `panel_full`'s reveal → fails at
    /// "a field has the keyboard".
    #[test]
    fn show_card_focuses_the_cards_first_field() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let id = add_rect(&mut app);
        app.session.selection.set_one(id);
        app.collapsed_panels.insert("Transform");
        let none = egui::Modifiers::NONE;
        for _ in 0..3 {
            pass(&ctx, &mut app, Vec::new(), none);
        }
        assert!(
            app.cards_shown.contains(&"Transform"),
            "the fixture shows a Transform card: {:?}",
            app.cards_shown
        );
        app.toggle_palette(&ctx);
        pass(&ctx, &mut app, Vec::new(), none);
        pass(
            &ctx,
            &mut app,
            vec![egui::Event::Text("show tra".into())],
            none,
        );
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert!(app.palette.is_none());
        for _ in 0..3 {
            pass(&ctx, &mut app, Vec::new(), none);
        }
        assert!(
            !app.collapsed_panels.contains("Transform"),
            "the card opened"
        );
        let focused = ctx.memory(|m| m.focused());
        assert!(focused.is_some(), "a field has the keyboard");
        assert_ne!(focused, Some(egui::Id::unique("command-palette-field")));
    }

    /// `Escape` closes the palette and nothing else: the selection stays.
    #[test]
    fn escape_closes_only_the_palette() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let id = add_rect(&mut app);
        app.session.selection.set_one(id);
        let none = egui::Modifiers::NONE;
        pass(&ctx, &mut app, Vec::new(), none);
        app.toggle_palette(&ctx);
        pass(&ctx, &mut app, Vec::new(), none);
        pass(&ctx, &mut app, vec![key(egui::Key::Escape, none)], none);
        assert!(app.palette.is_none());
        assert_eq!(app.session.selection.ids(), &[id]);
    }

    /// A layer's match lights the substring, case folded.
    #[test]
    fn a_layer_hit_lights_its_substring() {
        assert_eq!(substring_hit("Pricing Card", "card"), vec![8..12]);
        assert!(substring_hit("Pricing", "x").is_empty());
    }

    /// The palette's rows on a rectangle: its own menu's, with *Paste here*
    /// renamed, and the verbs its menu leaves out kept apart as absent.
    ///
    /// flip: dropping `cmd.absent = true` in `palette_commands` → fails at the
    /// *Ungroup* assertion.
    #[test]
    fn a_rectangles_rows_keep_the_left_out_verbs_apart() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let id = add_rect(&mut app);
        app.session.selection.set_one(id);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("the palette opened");
        assert_eq!(
            pal.snapshot.target,
            Target::Layer {
                id,
                door: Door::Panel
            }
        );
        let cmds = app.palette_commands(&pal);
        let find = |item| cmds.iter().find(|c| c.item == item);
        let paste = find(Item::PasteHere).expect("a paste row");
        assert_eq!(paste.label, "Paste");
        assert!(paste.own);
        let ungroup = find(Item::Ungroup).expect("ungroup is offered as absent");
        assert!(ungroup.absent && !ungroup.enabled);
        assert_eq!(ungroup.why.as_deref(), Some("Needs a group or a boolean"));
        assert!(find(Item::MakeKeyLayer).is_none());
        assert!(
            find(Item::ExportCode(mastik_export::code::Target::React)).is_some_and(|c| c.enabled)
        );
    }

    /// On an instance the palette runs *Make a list from a file…* and *…from a
    /// new table*, and never lists the submenu's head as absent.
    /// flip: `KIND_VERBS` holding `Item::MakeList` → fails at "no absent head".
    #[test]
    fn an_instances_rows_leave_out_the_make_list_head() {
        use mastik_core::verbs::{self, Ctx};
        use serde_json::json;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let verb = |app: &mut MastikApp, name: &str, args: serde_json::Value| {
            let res = app.session.resolved.clone();
            let done = verbs::call(
                &mut Ctx {
                    doc: &app.session.doc,
                    res: &res,
                    ids: &mut app.session.ids,
                    images: None,
                    contrast: None,
                },
                name,
                &args,
            )
            .unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(app.session.commit(done.tx), "{name} commits");
            done.created
        };
        let page = app.session.doc.first_page().to_wire();
        let rect = add_rect(&mut app);
        let made = verb(
            &mut app,
            "make_component",
            json!({ "nodes": [rect.to_wire()] }),
        );
        let main = made.first().copied().unwrap_or(rect);
        let inst = verb(
            &mut app,
            "create_instance",
            json!({ "main": main.to_wire(), "parent": page, "x": 400, "y": 0 }),
        )[0];
        app.session.selection.set_one(inst);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("the palette opened");
        let cmds = app.palette_commands(&pal);
        let find = |item| cmds.iter().find(|c| c.item == item);
        assert!(
            find(Item::MakeListFile).is_some_and(|c| !c.absent),
            "fixture: an instance takes a list"
        );
        assert!(find(Item::MakeList).is_none(), "no absent head");
    }

    /// *Export as Penpot file…* and *Export as Sketch file…* are rows with
    /// nothing selected, since they write the whole document, and each runs its
    /// export.
    #[test]
    fn exporting_as_another_tools_file_needs_no_selection() {
        use crate::panels::EditableFormat;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("the palette opened");
        let cmds = app.palette_commands(&pal);
        for (format, label) in [
            (EditableFormat::Penpot, "Export as Penpot file…"),
            (EditableFormat::Sketch, "Export as Sketch file…"),
        ] {
            let item = Item::ExportEditable(format);
            let row = cmds.iter().find(|c| c.item == item).expect(label);
            assert!(row.enabled);
            assert_eq!(row.label, label);
            assert_eq!(
                item.action(),
                Some(crate::input::Action::ExportEditable(format))
            );
        }
    }

    /// The verbs the layer menu keeps in submenus are live commands with two
    /// layers selected, under their verbs' full names, and the submenu heads are
    /// not commands. flip: `runnable` returning heads without walking `sub` →
    /// fails at the *Union* assertion; keeping a child's short label in
    /// `runnable` → fails at the *Align* labels.
    #[test]
    fn a_submenus_verbs_are_commands_and_its_head_is_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let a = add_rect(&mut app);
        let b = add_rect(&mut app);
        app.session.selection.set(vec![a, b]);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("the palette opened");
        let cmds = app.palette_commands(&pal);
        let find = |item| cmds.iter().find(|c| c.item == item);
        for item in [
            Item::Boolean(mastik_core::BoolOp::Union),
            Item::Restack(build::ZMove::Front),
            Item::CopyAsSvg,
            Item::Flip(build::Axis::X),
            Item::ZoomSelection,
        ] {
            let cmd = find(item).unwrap_or_else(|| panic!("{item:?} is listed"));
            assert!(
                !cmd.absent && cmd.enabled,
                "{item:?} is live: {:?}",
                cmd.why
            );
        }
        // Out of its submenu a row names its verb: *Align left*, not *Left*.
        let aligns: Vec<&str> = cmds
            .iter()
            .filter(|c| matches!(c.item, Item::Align(..)))
            .map(|c| c.label.as_str())
            .collect();
        assert_eq!(aligns.len(), 6, "{aligns:?}");
        assert!(aligns.iter().all(|l| l.starts_with("Align")), "{aligns:?}");
        let replace = find(Item::PasteToReplace).expect("Paste to replace is listed");
        assert!(!replace.absent);
        assert_eq!(replace.why.as_deref(), Some("No layers have been copied"));
        for head in [
            Item::CopyPasteAs,
            Item::ExportMenu,
            Item::Arrange,
            Item::AlignMenu,
            Item::BooleanMenu,
        ] {
            assert!(find(head).is_none(), "{head:?} is a submenu, not a command");
        }
    }

    /// Open the palette through real frames and type `text` into it.
    fn type_into_palette(ctx: &egui::Context, app: &mut MastikApp, text: &str) {
        let none = egui::Modifiers::NONE;
        pass(ctx, app, Vec::new(), none);
        app.toggle_palette(ctx);
        pass(ctx, app, Vec::new(), none);
        pass(ctx, app, vec![egui::Event::Text(text.into())], none);
        // The rows are built before the field reads its text: one more frame
        // builds them for the query.
        pass(ctx, app, Vec::new(), none);
        assert_eq!(
            app.palette.as_ref().map(|p| p.query.as_str()),
            Some(text),
            "fixture: the query was typed"
        );
    }

    /// *Go to document…* turns the palette to its documents scope, emptied, the
    /// last opened first; typing ranks as the library's search does, Enter opens
    /// the row in a tab, and Backspace on the empty field leaves the scope.
    /// flip: `Run::Cmd(Item::GoToDocument)` running as a verb → fails at "the
    /// palette stays open".
    #[test]
    fn go_to_document_lists_the_library_and_opens_the_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let root = std::env::temp_dir().join(format!("mastik-pal-docs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        app.library = crate::library::state::Library::open(root.clone());
        let mut paths = Vec::new();
        for name in ["Wallet", "Checkout", "Mobile checkout"] {
            let mut doc = mastik_core::Document::new(app.session.ids.mint());
            paths.push(crate::library::store::file_document(&root, None, name, &mut doc).unwrap());
        }
        app.library.refresh();
        let wallet = app
            .library
            .entries
            .iter()
            .find(|e| e.path == paths[0])
            .unwrap();
        let id = wallet.meta.id.clone().unwrap();
        app.library.local.mark_opened(&id);

        type_into_palette(&ctx, &mut app, "go to doc");
        let none = egui::Modifiers::NONE;
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        let pal = app.palette.as_ref().expect("the palette stays open");
        assert_eq!(pal.scope, Scope::Documents, "the documents scope");
        assert!(pal.query.is_empty());
        let names: Vec<String> = app
            .palette_documents("")
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names[0], "Wallet", "the last opened leads");

        let ranked: Vec<String> = app
            .palette_documents("check")
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(ranked, ["Checkout", "Mobile checkout"]);

        // Backspace on the empty field leaves the scope.
        pass(&ctx, &mut app, vec![key(egui::Key::Backspace, none)], none);
        assert_eq!(app.palette.as_ref().map(|p| p.scope), Some(Scope::All));

        app.palette.as_mut().unwrap().scope = Scope::Documents;
        pass(
            &ctx,
            &mut app,
            vec![egui::Event::Text("checkout".into())],
            none,
        );
        pass(&ctx, &mut app, Vec::new(), none);
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert!(app.palette.is_none(), "Enter closes the palette");
        assert!(
            app.tab_of_path(&paths[1]).is_some(),
            "and opens the document in a tab"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// **A query with no words answers no command**: `🔥` lists the layer it
    /// names and Enter selects it, rather than running the first verb (*Cut*).
    /// flip: `rank` answering an empty word list with a match → fails at "the
    /// card was not cut".
    #[test]
    fn a_wordless_query_finds_its_layer_and_runs_no_command() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let card = add_rect(&mut app);
        let hero = add_named(&mut app, "🔥 Hero");
        app.session.selection.set_one(card);
        type_into_palette(&ctx, &mut app, "🔥");
        let none = egui::Modifiers::NONE;
        pass(&ctx, &mut app, vec![key(egui::Key::Enter, none)], none);
        assert!(app.session.doc.get(card).is_some(), "the card was not cut");
        assert_eq!(app.session.selection.ids(), &[hero]);
    }

    /// **The cheatsheet chord swaps the palette for the sheet**, in both
    /// spellings a keyboard can send it.
    /// flip: `read_keys` not reading the cheatsheet chord → fails at "Slash".
    #[test]
    fn the_cheatsheet_chord_swaps_the_palette_for_the_sheet() {
        let shift_ctrl = crate::input::cheatsheet_modifiers();
        for (spelling, k) in [
            ("Slash", egui::Key::Slash),
            ("Questionmark", egui::Key::Questionmark),
        ] {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let mut app = MastikApp::headless(&ctx);
            type_into_palette(&ctx, &mut app, "x");
            pass(&ctx, &mut app, vec![key(k, shift_ctrl)], shift_ctrl);
            pass(&ctx, &mut app, Vec::new(), egui::Modifiers::NONE);
            assert!(app.palette.is_none(), "{spelling}: the palette closed");
            assert!(app.cheatsheet.is_some(), "{spelling}: the sheet opened");
        }
    }

    /// **The rows act on the topmost selected layer** in panel order when there
    /// is no key layer, whichever order the layers were selected in.
    /// flip: `topmost_selected` answering `sel.first()` → fails here.
    #[test]
    fn the_target_is_the_topmost_selected_layer() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let (a, b, c) = (
            add_named(&mut app, "A"),
            add_named(&mut app, "B"),
            add_named(&mut app, "C"),
        );
        app.session.selection.set(vec![a, c, b]);
        assert_eq!(app.session.selection.key(), None, "fixture: no key layer");
        assert_eq!(
            app.palette_target(),
            Target::Layer {
                id: c,
                door: Door::Panel
            }
        );
    }

    /// **The name rule lists layers top to bottom as the panel does**, case
    /// folded, parents before their children, the root included.
    /// flip: `name_hits` pushing children reversed → fails at the order.
    #[test]
    fn name_hits_lists_in_panel_order_case_folded() {
        use mastik_core::{NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let low = add_named(&mut app, "card low");
        let s = &mut app.session;
        let (group, inner) = (s.ids.mint(), s.ids.mint());
        let root = s.doc.first_page();
        let top = s.doc.get(root).map_or(0, |n| n.children().len());
        assert!(s.commit(Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: top,
                kind: NodeKind::Group,
                transform: None,
                name: Some("Card group".into()),
            },
            Operation::CreateNode {
                id: inner,
                parent: group,
                index: 0,
                kind: NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("CARD inner".into()),
            },
        ])));
        let hits = crate::panels::layers::name_hits(&app.session.doc, app.session.page, "Card");
        assert_eq!(hits, vec![group, inner, low]);
    }

    /// **The highlight starts on the first live row** when the best-ranked row
    /// is dim, so Enter runs something.
    /// flip: the `reset_for` block highlighting index 0 → fails here.
    #[test]
    fn the_highlight_skips_a_dim_top_row() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        type_into_palette(&ctx, &mut app, "re");
        let pal = app.palette.take().expect("open");
        let sections = app.palette_sections(&pal);
        let entries: Vec<&Entry> = sections.iter().flat_map(|s| &s.entries).collect();
        let live = entries
            .iter()
            .position(|e| !matches!(e, Entry::Cmd(c) if !c.enabled))
            .expect("fixture: a live row");
        assert!(live > 0, "fixture: the top row is dim");
        assert_eq!(pal.highlight, live);
    }

    /// **Publish kit… dims outside a kit**, as the document menu's row does.
    /// flip: `palette_commands` passing no reason for it → fails here.
    #[test]
    fn publish_kit_is_dim_outside_a_kit() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("open");
        let cmds = app.palette_commands(&pal);
        let publish = cmds
            .iter()
            .find(|c| c.item == Item::PublishKit)
            .expect("a publish row");
        assert!(!publish.enabled);
        assert_eq!(
            publish.why.as_deref(),
            Some("Make this document a kit first")
        );
    }

    /// *Present mode* and *Play prototype* stay live on a page with no frames while
    /// another page has a flow, which both would play; with none anywhere, both dim.
    /// flip: `palette_commands` dimming on `presentable()` alone → fails at "live".
    #[test]
    fn present_and_play_are_live_while_another_page_has_a_flow() {
        use mastik_core::item::{ItemId, Keyed};
        use mastik_core::kurbo::Size;
        use mastik_core::prototype::{Flow, PagePlay};
        use mastik_core::{NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let root = app.session.ids.mint();
        app.session
            .adopt_document(mastik_core::Document::new(root), None);
        let live = |app: &mut MastikApp| {
            app.toggle_palette(&ctx);
            let pal = app.palette.take().expect("open");
            let cmds = app.palette_commands(&pal);
            [Item::Present, Item::Play].map(|item| {
                cmds.iter()
                    .find(|c| c.item == item)
                    .expect("the row")
                    .enabled
            })
        };
        assert_eq!(live(&mut app), [false, false], "fixture: nothing to play");
        let [page, frame] = [(); 2].map(|_| app.session.ids.mint());
        let flow = ItemId(app.session.ids.mint());
        assert!(app.session.commit(Transaction(vec![
            Operation::AddPage {
                id: page,
                index: 1,
                name: "Screens".into(),
                ground: None,
                draft: false,
                modes: Vec::new(),
                flows: Vec::new(),
                play: PagePlay::default(),
            },
            Operation::CreateNode {
                id: frame,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 800.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Home".into()),
            },
            Operation::SetFlows {
                id: page,
                flows: vec![Keyed::new(
                    flow,
                    Flow {
                        name: "Onboarding".into(),
                        start: frame,
                        modes: Vec::new(),
                        values: Vec::new(),
                    },
                )],
            },
        ])));
        assert_ne!(app.session.page, page, "fixture: on the empty page");
        assert!(app.presentable().is_empty(), "fixture: no frames here");
        assert_eq!(live(&mut app), [true, true], "live");
    }

    /// The Document menu's rows and the quarter turns are commands: *Make this a kit*
    /// and *Show in library* live in a plain document, the two that need a kit or a
    /// vendored main dim, the turns dim with nothing selected, and a turn runs.
    /// flip: `palette_commands` without the quarter turns → fails at the turn rows.
    #[test]
    fn the_document_menu_and_the_quarter_turns_are_in_the_palette() {
        use mastik_core::{IdSource, NodeKind, Operation, Transaction};
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        app.toggle_palette(&ctx);
        let pal = app.palette.take().expect("open");
        let cmds = app.palette_commands(&pal);
        let row = |item: Item| {
            cmds.iter()
                .find(|c| c.item == item)
                .unwrap_or_else(|| panic!("no {item:?} row"))
        };
        assert!(row(Item::MakeKit).enabled && row(Item::ShowInLibrary).enabled);
        assert!(row(Item::VersionHistory).enabled);
        assert!(!row(Item::StopSharingKit).enabled && !row(Item::KitsUsed).enabled);
        for clockwise in [false, true] {
            assert!(
                !row(Item::RotateQuarter(clockwise)).enabled,
                "nothing selected"
            );
        }
        assert_eq!(
            row(Item::MakeKit).label,
            "Make this a kit",
            "the menu's own words"
        );

        let mut ids = IdSource::new(0x9A1);
        let id = ids.mint();
        let root = app.session.doc.first_page();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(20.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }])));
        app.session.selection.set_one(id);
        app.dispatch(&ctx, crate::input::Action::RotateQuarter(true));
        let c = app.session.doc.get(id).unwrap().transform().as_coeffs();
        assert!(
            (c[0]).abs() < 1e-9 && (c[1] - 1.0).abs() < 1e-9,
            "a quarter turn clockwise, got {c:?}"
        );
    }
}
