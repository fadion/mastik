//! Which rows a menu open resolves to: the [`Row`], the app snapshot it is built
//! from ([`Context`]), [`fn@build`] and the per-target menus, and the keyboard walk
//! through a built menu.

use super::*;

/// One row, as a particular menu open resolved it.
pub struct Row {
    pub item: Item,
    /// Usually the spec's, overridden where the state renames the verb (*Show* for
    /// *Hide*) or names its subject (*Reset Label*), hence an owned string.
    pub label: std::borrow::Cow<'static, str>,
    /// `Some` on a checkable row; the glyph column carries it (see
    /// [`crate::ui::MenuRow::checked`]).
    pub checked: Option<bool>,
    pub enabled: bool,
    /// Why this row is dim. Required whenever `enabled` is false.
    pub why: Option<&'static str>,
    /// Where this row goes, when that is not [`Spec::group`]: a row a kind promotes
    /// into its head (*Ungroup* on a group, *Flatten* on a boolean) is moved, not
    /// duplicated.
    pub group: Option<Group>,
    /// A submenu's rows, in groups with a separator between them, opened beside
    /// this row. Empty for a row that runs its item.
    pub sub: Vec<Vec<Row>>,
}

impl Row {
    pub(super) fn new(item: Item) -> Self {
        Self {
            item,
            label: item.spec().label.into(),
            checked: None,
            enabled: true,
            why: None,
            group: None,
            sub: Vec::new(),
        }
    }
    /// Make this row a submenu holding `groups`.
    fn sub(mut self, groups: Vec<Vec<Row>>) -> Self {
        self.sub = groups;
        self
    }
    /// Move this row into the head (§3), where its kind wants it read.
    fn promote(mut self) -> Self {
        self.group = Some(Group::Head);
        self
    }
    fn label(mut self, label: impl Into<std::borrow::Cow<'static, str>>) -> Self {
        self.label = label.into();
        self
    }
    /// Give this row a tick box in the state `on`. A `None` (from
    /// [`ViewState::get`]) leaves the row with no tick rather than a borrowed one.
    fn checked(mut self, on: impl Into<Option<bool>>) -> Self {
        self.checked = on.into();
        self
    }
    pub(super) fn dim_if(mut self, dim: bool, why: &'static str) -> Self {
        if dim {
            self.enabled = false;
            self.why = Some(why);
        }
        self
    }
}

/// What the scope row says on a top-level frame's menu. It never names the
/// frame: a long name would run into the menu's edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ScopeRow {
    /// *Scope the assistant here*.
    Offer,
    /// The frame is the scope already: *Remove the scope*.
    Remove,
}

/// What the registry needs to know about the app to answer a menu open.
///
/// A snapshot passed in rather than `&MastikApp`, so building a menu cannot touch
/// the document and a test can build one without an app. Every field is a question
/// the app already answered elsewhere.
pub struct Context<'a> {
    pub target: Target,
    /// The selection the rows act on. A hit inside it leaves it whole (C2), so it
    /// already contains the target.
    pub selection: &'a [NodeId],
    /// `true` when a *Paste* row has anything to do — what dims every one except
    /// the text session's. Composed over three payloads (picture, in-app, OS text)
    /// in [`crate::app::MastikApp::menu_context`].
    pub can_paste: bool,
    /// Whether the app's own layers are on the clipboard and still current — what
    /// dims *Paste to replace*, which has no answer for a picture or text.
    pub can_replace: bool,
    /// The kind of every selected layer, in `selection` order. A head row appears
    /// only when every member qualifies; a tail row when any does.
    pub kinds: &'a [Kind],
    /// The target layer's flags (locked, has a picture, moved pivot, clips…), and
    /// what *Hide* / *Show* and *Lock* / *Unlock* read off the selection's set.
    pub state: LayerState,
    /// Whether the document holds any guide at all — what makes *Clear all guides* offered.
    pub any_guides: bool,
    /// Each View switch this menu can show, as it stands.
    pub view: ViewState,
    /// Whether focus mode is on — read by *Rename*, whose field focus mode
    /// hides. Not in [`ViewState`]: no context menu draws a
    /// *Focus mode* row (the top bar's View menu does), so `ViewState::get` must
    /// not answer for it.
    pub focus: bool,
    /// Whether the assistant is on: an agent is picked in Settings.
    pub assistant_on: bool,
    /// The scope row, when the menu is on one top-level frame.
    pub scope_row: Option<ScopeRow>,
    /// Whether a segment (rather than only anchors) is part of the point
    /// selection — what separates §6.5's two Delete rows.
    pub segment_selected: bool,
    /// Whether the right-click landed on the edited path's ink — what makes *Add
    /// point here* live. Answered by `canvas::segment_at`, so the row cannot offer
    /// what a click there would decline.
    pub on_segment: bool,
    /// `edit::joinable_ends` said yes — the point selection is exactly two open
    /// ends. The builder's own predicate, so the row cannot offer what `join_ends` declines.
    pub can_join: bool,
    /// Why `MastikApp::split_subject` refused the point selection, if it did — what
    /// dims *Split at point*, in its words.
    pub split_refused: Option<&'static str>,
    /// The rows and columns of the mesh a [`Target::MeshPoint`] menu is on — what
    /// dims its rows at two lines.
    pub mesh_lines: Option<(usize, usize)>,
    /// Why `MastikApp::join_layers_subject` refused the two selected paths, if it did
    /// (a lock on either, no open end) — what dims *Join paths*, in its words.
    pub join_paths_refused: Option<&'static str>,
    /// `MastikApp::properties_source` found a layer to lift an appearance off. Two
    /// refusals sit behind it; the row's sentence picks between them on the
    /// selection's size.
    pub can_copy_props: bool,
    /// Whether the selection has a key layer; read only to pick which sentence a
    /// *Copy properties* refusal shows, alongside [`Self::can_copy_props`].
    pub has_key: bool,
    /// Whether [`crate::app::ClipState::properties`] is holding anything —
    /// what dims *Paste properties*.
    pub has_props: bool,
    /// Prototype mode is on: *Copy/Paste as ▸* gains the interactions' group.
    pub prototype: bool,
    /// `MastikApp::interactions_source` found a layer with interactions — what
    /// dims *Copy interactions*.
    pub can_copy_interactions: bool,
    /// `MastikApp::interactions_copied` — what dims *Paste interactions*.
    pub has_interactions: bool,
    /// `build::can_outline_text` said yes. A snapshot taken at open; see
    /// [`crate::app::ContextMenu::text_outlineable`].
    pub text_outlineable: bool,
    /// The one selected layer is text already on a rail — what makes *Detach from
    /// path* offered.
    pub on_a_rail: bool,
    /// Whether that rail is run backwards — the tick on *Flip to other side*;
    /// meaningless while [`Self::on_a_rail`] is false.
    pub rail_flipped: bool,
    /// Whether the system clipboard held text when the menu opened — what dims the
    /// text session's *Paste* (§6.4). See [`crate::app::ContextMenu::system_text`].
    pub system_text: bool,
    /// Whether the live text session has a selection rather than a bare caret —
    /// what dims *Cut* and *Copy* (§6.4).
    pub text_selection: bool,
    /// Whether the live text session's buffer is empty — what dims *Select all*.
    pub text_empty: bool,
    /// The misspelled word under the pointer, whose suggestions head §6.4.
    pub spelling: Option<&'a crate::spell::Misspelling>,
    /// Whether any layer carries export settings — what makes *Export all* offered
    /// (§7). A document question: it reads neither the selection nor the pointer.
    pub any_exports: bool,
    /// Whether a frame sits straight on the canvas — what makes *Export all
    /// frames…* offered.
    pub any_frames: bool,
    /// `build::can_frame` said yes — the selection has one parent that can hold a
    /// frame. The builder's own predicate; an `Artboard` may sit under neither a
    /// boolean nor a mask.
    pub can_frame: bool,
    /// A frame in the selection that `build::ungroups` would release — what
    /// offers *Ungroup* on a frame, beside a group or a boolean.
    pub ungroups_frame: bool,
    /// Why *Use as mask* would refuse the selection, when it would — the
    /// inspector's own sentence (`MastikApp::mask_refusal`), so the row dims where
    /// the click would fail.
    pub mask_refused: Option<&'static str>,
    /// What a single selected layer is to the components machinery; decides which
    /// component rows appear.
    pub role: Role,
    /// Whether a reset of that one layer would change anything
    /// (`reset::Drift::any`) — what offers *Reset all* and *Reset Label*; omitted
    /// at zero.
    pub drifted: bool,
    /// Whether that one layer's children differ from its source's
    /// (`reset::ChildDrift::any`) — what offers *Restore children*, omitted at
    /// zero. Own children while expanded, whole subtree while collapsed
    /// (`MastikApp::child_drift_of`).
    pub children_differ: bool,
    /// Whether that one instance has anything *Push all to main* would write
    /// (`push::Pushable::any`) — what offers the row; omitted at zero.
    pub pushable: bool,
    /// Why the push is refused where it is (its main is a kit's or locked) —
    /// the row then dims with it.
    pub push_refused: Option<&'static str>,
    /// That one layer's name, which *Reset Label* is named for. Empty for several.
    pub layer_name: String,
    /// When the one selected instance is a kit instance: its kit's name, and
    /// whether a newer publish waits (§5.3e). Renames *Go to main* to *Go to main
    /// in Atlas* and offers *Accept kit updates* and *Make local…*.
    pub kit: Option<(String, bool)>,
    /// The selection is two or more mains, none in a set, sharing a parent.
    pub combinable: bool,
    /// The one selected main is a variant — what offers it *Add variant*.
    pub in_set: bool,
    /// The selection holds a main or a set — what withholds *Create component*.
    pub holds_main: bool,
    /// The one selected plain layer has mains below it, which a copy makes
    /// instances of — what offers it *Duplicate as component*, keeping them mains.
    pub copies_mains: bool,
    /// Why the commit would refuse *Create component* on this selection, when it
    /// would (`component::why_not_main` / `why_not_wrap`, [`create_refusal`]).
    pub create_refused: Option<&'static str>,
    /// Why *Combine as variants* will not take these mains, when it will not —
    /// [`COMBINE_MIXED`].
    pub combine_refused: Option<&'static str>,
    /// The property the one selected linked layer drives, when its field differs
    /// from the main's — what offers *Reset Label text*.
    pub property_reset: Option<String>,
    /// The page menu's page is a draft — the tick on *Draft*.
    pub page_draft: bool,
    /// The document has one page — what dims *Delete page*, and leaves *Move to
    /// page* nowhere to go.
    pub one_page: bool,
    /// The pages other than the current one, with their shown names: *Move to
    /// page ▸*'s list.
    pub other_pages: Vec<(NodeId, String)>,
    /// The selection has something to align against (`MastikApp::align_target`):
    /// what keeps *Align ▸* live.
    pub can_align: bool,
    /// Several layers are selected and every one is a chart: what offers
    /// *Flatten chart* over them, which flattens each.
    pub all_charts: bool,
    /// Several layers are selected and every one is a list: what offers *Detach
    /// list* over them, which detaches each.
    pub all_lists: bool,
    /// The category and the series of the chart mark under the pointer, for
    /// *Highlight ‹name›*.
    pub chart_mark: (Option<String>, Option<String>),
    /// Why the one instance under the menu cannot become a list's template
    /// (`list::why_not`), dimming *Make a list from data*.
    pub list_refused: Option<&'static str>,
    /// The document's data sets with their rows, worded for *Make a list from
    /// data ▸* (*products.csv · 24 rows*).
    pub data_sets: Vec<(mastik_core::list::DataSetId, String)>,
}

/// A layer's part in a component, for the menu's component rows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Role {
    /// Not a main and not inside an instance — or a selection of several.
    #[default]
    Plain,
    /// A main component.
    Main,
    /// A component set — the frame around variants.
    Set,
    /// An instance root.
    Instance,
    /// A layer inside an instance, linked to its counterpart in the main.
    Member,
    /// A layer inside an instance that exists only there.
    Local,
}

/// The sentence for why *Create component* will not take the selection — the
/// dimmed row's reason and the chord's failure message alike.
pub(crate) fn create_refusal(why: mastik_core::component::NotMain) -> &'static str {
    use mastik_core::component::NotMain;
    match why {
        NotMain::Kind => "Only a frame or a group can become a component",
        NotMain::Already => "Already a component",
        NotMain::Inside => "A component cannot sit inside a component or an instance",
        NotMain::Instance => "An instance cannot become a component — detach it first (Ctrl+Alt+B)",
        NotMain::Holds => "A component cannot hold another component or a component set",
        NotMain::SetKind => {
            "A component set holds one kind of layer — its variants are another kind"
        }
        NotMain::List => "A list cannot be part of a component — detach it first",
    }
}

/// Why *Combine as variants* will not make one set of the selected mains: one
/// kind per set. The dimmed row's reason and the verb's message.
pub(crate) const COMBINE_MIXED: &str =
    "A component set holds one kind of layer — these mains mix frames and groups";

/// Why *Push all to main* is dimmed on a kit instance: the card names the kit.
pub(crate) const PUSH_KIT: &str = "Its main comes from a kit — change it in the kit";
/// Why *Push all to main* is dimmed on an instance of a locked main.
pub(crate) const PUSH_LOCKED: &str = "Its main is locked — unlock it to push into it";

/// Why nothing of `id` can be pushed to its main — [`PUSH_KIT`] or
/// [`PUSH_LOCKED`] — or `None` when it can.
pub(crate) fn push_refused(
    doc: &mastik_core::Document,
    id: mastik_core::NodeId,
) -> Option<&'static str> {
    match mastik_core::push::blocked(doc, id)? {
        mastik_core::push::Blocked::Kit => Some(PUSH_KIT),
        mastik_core::push::Blocked::Locked => Some(PUSH_LOCKED),
    }
}

/// The parts of the layer under the pointer that decide a row's label or its
/// presence.
#[derive(Clone, Copy, Default)]
pub struct LayerState {
    /// Every layer *Hide* / *Show* acts on (the selection's outermost layers) is
    /// hidden, so the row reads *Show*.
    pub all_hidden: bool,
    /// Every layer *Lock* / *Unlock* acts on is locked, so the row reads *Unlock*.
    pub all_locked: bool,
    /// This layer's own lock flag, which picks the editing rows' refusal sentence.
    /// What dims an editing row is [`Self::locked_within`]; the *Lock* / *Unlock*
    /// label reads [`Self::all_locked`].
    pub locked: bool,
    /// Some ancestor is locked.
    ///
    /// Stored apart from [`Self::locked`] so [`Self::locked_within`] derives the
    /// combination; a fixture written `LayerState { locked: true, ..default() }`
    /// then cannot spell "locked but not effectively locked".
    pub locked_by_ancestor: bool,
    pub clips: bool,
    /// The layer is a chart: whether it links a file, and whether that file
    /// changed on disk.
    pub chart: Option<ChartLink>,
    /// The layer is a list's frame (`mastik_core::list`).
    pub list: bool,
    /// This layer is a mask, or a container holding one — the question
    /// `inspector::mask_action` asks to decide whether the verb makes or releases.
    pub masked: bool,
    /// This layer's stored even-odd rule, not `Node::fill_rule`'s derived answer;
    /// the row is only offered on a `Path`, where the two agree.
    pub even_odd: bool,
    /// `croppable_fill` said yes — the same predicate image editing acts on (§5.7).
    pub has_picture: bool,
    /// A placed origin: this layer's pivot, or over several layers the set's
    /// (`Selection::pivot`), which *Reset origin* puts back on the centre.
    pub pivot_moved: bool,
    /// The layer is inside a `Boolean`, so it can be made the base operand.
    pub in_boolean: bool,
    /// Which of `TextSizing`'s three cells this layer is in, or `None` when it is
    /// not text (`TextSizing::cell`). An `Option` so the no-answer state cannot be
    /// spelled as a default index.
    pub text_sizing: Option<u8>,
    /// `build::can_outline` said yes — outlining would produce a layer different
    /// from this one. State rather than kind: a `Path` answers yes only while its
    /// corner radii are still in the model rather than in its geometry.
    pub outlineable: bool,
    /// `build::can_outline_stroke` said yes — the layer has a visible stroke no
    /// live brush hides.
    pub stroke_outlineable: bool,
    /// `shape_builder::can_arrange` said yes of the selection: two or more closed
    /// shapes for *Divide* to cut.
    pub divisible: bool,
    /// Why *Blend shapes…* cannot take the selection (`blend::refusal`), if not.
    pub blend_refusal: Option<&'static str>,
    /// Why *Apply brush…* cannot take the selection
    /// (`live_brush::selection_refusal`), if not.
    pub brush_refusal: Option<&'static str>,
    /// Whether the selection holds a layer drawn with a live brush.
    pub brushed: bool,
    /// Whether the layer has an outline a brush could run along
    /// (`live_brush::runs_along`), so *Apply brush…* opens on it alone.
    pub runs_along: bool,
    /// Why *Warp…* cannot take the selection (`MastikApp::warp_refusal`), if not.
    pub warp_refusal: Option<&'static str>,
    /// Why *Trace image…* cannot place a trace where the picture stands
    /// (`trace::refusal`), if not.
    pub trace_refusal: Option<&'static str>,
    /// Why *Retouch picture…* cannot open on the picture, the card row's reasons.
    pub retouch_refusal: Option<&'static str>,
    /// The layer is a path mirrored across its own axes, which *Flatten* makes plain.
    pub mirrored: bool,
    /// Every selected layer is a slice, so *Slice selection* has nothing new to cut.
    pub all_slices: bool,
}

/// A chart's file, as its context menu reads it ([`LayerState::chart`]).
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct ChartLink {
    pub linked: bool,
    pub changed: bool,
    /// The chart highlights something, so *Clear highlight* acts.
    pub highlighted: bool,
}

impl LayerState {
    /// Whether an edit of this layer is refused: its own lock, or a lock on
    /// anything it sits inside. Every `dim_if` reads this.
    pub fn locked_within(&self) -> bool {
        self.locked || self.locked_by_ancestor
    }

    /// The one sentence an editing row dims with over a lock, naming the thing
    /// that would have to change: this layer's own lock, else a group's.
    pub fn lock_refusal(&self) -> &'static str {
        if self.locked {
            "This layer is locked"
        } else {
            "A group containing this layer is locked"
        }
    }
}

/// Why a paste row dims with nothing on the clipboard.
const NOTHING_COPIED: &str = "Nothing has been copied yet";

/// Why a frames export dims, on the canvas menu and the Document menu alike.
pub(super) const NO_FRAMES: &str = "No frames on the canvas";

/// Why *Export all* dims, on the canvas menu and the Document menu alike.
pub(super) const NO_EXPORTS: &str = "No layer in this document has export settings";

/// Build the menu for one open: groups in canonical order, empty ones dropped.
///
/// Each menu says which rows it wants; [`Spec::group`] says where they go, once
/// per row. Within a group the emitted order is kept. The return is
/// `Vec<Vec<Row>>` so an empty group collapsing with its separator is true by
/// construction.
pub fn build(cx: &Context<'_>) -> Vec<Vec<Row>> {
    let mut rows = match cx.target {
        Target::Canvas => canvas_menu(cx),
        Target::PanelBackground => panel_background_menu(cx),
        Target::Guide(_) => guide_menu(cx),
        Target::TextSession => text_session_menu(cx),
        Target::Points => points_menu(cx),
        Target::Layer { .. } => layer_menu(cx),
        Target::Page(_) => page_menu(cx),
        Target::Flow(_) => flow_menu(),
        Target::MeshPoint { .. } => mesh_point_menu(cx),
    };
    let mut out: Vec<Vec<Row>> = Vec::new();
    for group in Group::ORDER {
        let (mine, rest): (Vec<Row>, Vec<Row>) = rows
            .into_iter()
            .partition(|r| r.group.unwrap_or_else(|| r.item.spec().group) == group);
        rows = rest;
        if !mine.is_empty() {
            out.push(mine);
        }
    }
    debug_assert!(rows.is_empty(), "a row landed in no group at all");
    out
}

/// §6.1 — the page menu, trimmed to what this app has.
///
/// Carries no selection rows even while something is selected (C3).
fn canvas_menu(cx: &Context<'_>) -> Vec<Row> {
    let mut rows = vec![
        Row::new(Item::PasteHere)
            .label("Paste here")
            .dim_if(!cx.can_paste, NOTHING_COPIED),
        Row::new(Item::PasteInPlace).dim_if(!cx.can_paste, NOTHING_COPIED),
        Row::new(Item::SelectAll),
        Row::new(Item::ZoomFit),
        Row::new(Item::ExportAll).dim_if(!cx.any_exports, NO_EXPORTS),
        Row::new(Item::ExportFrames).dim_if(!cx.any_frames, NO_FRAMES),
        Row::new(Item::ExportFramesPdf).dim_if(!cx.any_frames, NO_FRAMES),
    ];
    if !cx.one_page {
        rows.push(Row::new(Item::ExportFramesAllPages));
    }
    // *Lock guides* is here because with guides locked a guide is not a target (C7).
    rows.extend(view_rows(cx));
    rows
}

/// §6.2 — only the two rows about the tree as a whole; *Collapse all* / *Expand
/// all* is already a header button.
fn panel_background_menu(cx: &Context<'_>) -> Vec<Row> {
    vec![
        Row::new(Item::PasteHere).dim_if(!cx.can_paste, NOTHING_COPIED),
        Row::new(Item::SelectAll),
    ]
}

/// §6.3 — the guide's own verbs, then the two switches that govern all guides.
///
/// Colour and position stay in the inspector, which shows both for a selected
/// guide and has the picker beside them.
fn guide_menu(cx: &Context<'_>) -> Vec<Row> {
    vec![
        Row::new(Item::DeleteGuide),
        Row::new(Item::ClearGuides).dim_if(!cx.any_guides, "There are no guides to clear"),
        Row::new(Item::ViewSwitch(ViewSwitch::GuideLock))
            .checked(cx.view.get(ViewSwitch::GuideLock)),
        Row::new(Item::ViewSwitch(ViewSwitch::Guides)).checked(cx.view.get(ViewSwitch::Guides)),
    ]
}

/// A flow chip's menu: play the flow, or open the export card on it.
fn flow_menu() -> Vec<Row> {
    vec![
        Row::new(Item::Play),
        Row::new(Item::ExportPrototype),
        Row::new(Item::ExportFlowMap),
    ]
}

/// A mesh point's menu: its row or its column removed, each dim at two lines.
fn mesh_point_menu(cx: &Context<'_>) -> Vec<Row> {
    let (rows, cols) = cx.mesh_lines.unwrap_or((0, 0));
    let least = *mastik_core::mesh::LINES.start();
    let why = crate::overlays::mesh_handles::MESH_LINES_REFUSED;
    vec![
        Row::new(Item::RemoveMeshRow).dim_if(rows <= least, why),
        Row::new(Item::RemoveMeshColumn).dim_if(cols <= least, why),
    ]
}

/// A page row's menu (`crate::pages`): opened on a page without switching to it.
/// *Delete page* is dim, not absent, on the last page, and says why.
fn page_menu(cx: &Context<'_>) -> Vec<Row> {
    vec![
        Row::new(Item::RenamePage).promote(),
        Row::new(Item::DuplicatePage).promote(),
        Row::new(Item::PageDraft)
            .checked(Some(cx.page_draft))
            .promote(),
        Row::new(Item::DeletePage).dim_if(cx.one_page, "A document keeps at least one page"),
    ]
}

/// §6.4 — the clipboard's four rows, led over a misspelled word by its
/// suggestions and *Add to dictionary*, all acting on the editor rather than the
/// document: `perform_menu_item` routes the shared [`Item`]s by target. *Paste*
/// reads the OS clipboard's text, where the layer menus paste
/// [`crate::app::ClipState::layers`]'s captured subtrees.
fn text_session_menu(cx: &Context<'_>) -> Vec<Row> {
    let mut rows = Vec::new();
    // Over a misspelled word its corrections lead, then the dictionary.
    if let Some(m) = cx.spelling {
        if m.suggestions.is_empty() {
            rows.push(
                Row::new(Item::Suggestion(0))
                    .label("No suggestions")
                    .dim_if(true, "The dictionary has nothing close to this word"),
            );
        }
        for (i, s) in m.suggestions.iter().enumerate() {
            rows.push(Row::new(Item::Suggestion(i as u8)).label(s.clone()));
        }
        rows.push(Row::new(Item::AddToDictionary));
    }
    rows.extend([
        Row::new(Item::Cut).dim_if(!cx.text_selection, "Nothing is selected"),
        Row::new(Item::Copy).dim_if(!cx.text_selection, "Nothing is selected"),
        Row::new(Item::PasteHere)
            .label("Paste")
            .dim_if(!cx.system_text, "The clipboard holds no text"),
        Row::new(Item::SelectAll).dim_if(cx.text_empty, "There is no text yet"),
    ]);
    rows
}

/// §6.5 — the anchors, the segment or the subpath under the pointer.
///
/// Both conversion rows are offered whatever the selection holds: over a set of
/// anchors the verb almost always has something to do, and converting an already
/// smooth point is idempotent.
fn points_menu(cx: &Context<'_>) -> Vec<Row> {
    vec![
        Row::new(Item::AddPointHere).dim_if(
            !cx.on_segment,
            "Right-click on the path's outline to add a point to it",
        ),
        // The row's name shows which of `Del`'s two verbs the selection has armed.
        Row::new(Item::DeletePoints).label(if cx.segment_selected {
            "Delete segment"
        } else {
            "Delete points"
        }),
        Row::new(Item::SplitAtPoint).dim_if(
            cx.split_refused.is_some(),
            cx.split_refused.unwrap_or_default(),
        ),
        Row::new(Item::SetSmooth(false)),
        Row::new(Item::SetSmooth(true)),
        Row::new(Item::ReverseSubpaths),
        // Last within its group (§6.5).
        Row::new(Item::Join).dim_if(!cx.can_join, "Select two open ends of this path to join"),
    ]
}

/// A layer, through either door — §4's invariant tail with §5's head on top.
fn layer_menu(cx: &Context<'_>) -> Vec<Row> {
    let st = cx.state;
    let panel = matches!(
        cx.target,
        Target::Layer {
            door: Door::Panel,
            ..
        }
    );
    let one = cx.selection.len() == 1;

    // §5.9 — a locked layer's editing rows are dimmed with one sentence while the
    // way-back rows stay live. Only the panel can deliver it (C4). `locked_within`,
    // not `locked`: a locked group locks its contents. `locked` picks the sentence.
    let locked = st.locked_within();
    let why = st.lock_refusal();

    let mut rows = head_rows(cx);

    // --- clipboard --------------------------------------------------------
    // *Copy/Paste as ▸* holds the copies in other formats, which never dim since
    // none changes the layer, then the two clipboards that are not the layers'
    // own: the replace, and the appearance (present for every kind, a group being
    // a valid destination; its source rule is state, so it dims).
    let mut copy_paste_groups = vec![
        vec![
            Row::new(Item::CopyAsSvg),
            Row::new(Item::CopyAsCss),
            Row::new(Item::CopyAsPng(1)),
            Row::new(Item::CopyAsPng(2)),
        ],
        vec![
            Row::new(Item::PasteToReplace)
                .dim_if(!cx.can_replace, "No layers have been copied")
                .dim_if(locked, why),
            Row::new(Item::CopyProperties).dim_if(
                !cx.can_copy_props,
                // Three refusals: empty, ambiguous (no key), and a key with no paint.
                match (cx.selection.len(), cx.has_key) {
                    (0 | 1, _) => "This layer has no fill or stroke of its own",
                    (_, false) => "Make one of these the key layer to copy from it",
                    (_, true) => "The key layer has no fill or stroke of its own",
                },
            ),
            Row::new(Item::PasteProperties)
                .dim_if(!cx.has_props, "No properties have been copied yet")
                .dim_if(locked, why),
        ],
    ];
    // Interactions are authored in prototype mode, so only there are they copied.
    if cx.prototype {
        copy_paste_groups.push(vec![
            Row::new(Item::CopyInteractions).dim_if(
                !cx.can_copy_interactions,
                match (cx.selection.len(), cx.has_key) {
                    (0 | 1, _) => "This layer has no interactions",
                    (_, false) => "Make one of these the key layer to copy from it",
                    (_, true) => "The key layer has no interactions",
                },
            ),
            Row::new(Item::PasteInteractions)
                .dim_if(!cx.has_interactions, "No interactions have been copied yet")
                .dim_if(locked, why),
        ]);
    }
    let copy_paste_as = Row::new(Item::CopyPasteAs).sub(copy_paste_groups);
    rows.extend([
        Row::new(Item::Cut).dim_if(locked, why),
        Row::new(Item::Copy),
        Row::new(Item::PasteHere)
            .label(if panel { "Paste" } else { "Paste here" })
            .dim_if(!cx.can_paste, NOTHING_COPIED),
        copy_paste_as,
        // *Export ▸* writes the selection out as code; reading is not editing, so
        // it stays live over a lock. The menu's word is the verb, a row names what.
        Row::new(Item::ExportMenu).sub(vec![
            [
                (mastik_export::code::Target::Html, "HTML…"),
                (mastik_export::code::Target::React, "React…"),
                (mastik_export::code::Target::Vue, "Vue…"),
            ]
            .into_iter()
            .map(|(t, label)| Row::new(Item::ExportCode(t)).label(label))
            .collect(),
        ]),
        Row::new(Item::Duplicate).dim_if(locked, why),
        Row::new(Item::Delete).dim_if(locked, why),
    ]);

    // --- structure --------------------------------------------------------
    rows.push(Row::new(Item::Group).dim_if(locked, why));
    // Dimmed rather than absent where the parent chain cannot hold a frame: the
    // user can fix that by moving the layers.
    rows.push(
        Row::new(Item::FrameSelection)
            .dim_if(
                !cx.can_frame,
                "A frame cannot go inside a boolean or a mask",
            )
            .dim_if(locked, why),
    );
    // A slice on a slice would cut nothing new.
    rows.push(
        Row::new(Item::SliceSelection).dim_if(st.all_slices, "The selection is slices already"),
    );
    // Component rows by `Role`. A reset is omitted when nothing differs (§3's
    // exception). Mains of two kinds get *Combine as variants* dimmed with the
    // reason, since the user can fix it.
    if cx.combinable {
        rows.push(
            Row::new(Item::CombineAsVariants)
                .dim_if(
                    cx.combine_refused.is_some(),
                    cx.combine_refused.unwrap_or(""),
                )
                .dim_if(locked, why)
                .dim_if(crate::private::on(), crate::private::DECLINE_COMBINE),
        );
    }
    match cx.role {
        // Not over a main or a set (`component::check` refuses nesting), and dimmed
        // with the commit's own reason where the commit would refuse anyway.
        Role::Plain | Role::Local if !cx.holds_main => {
            rows.push(
                Row::new(Item::CreateComponent)
                    .dim_if(cx.create_refused.is_some(), cx.create_refused.unwrap_or(""))
                    .dim_if(locked, why),
            );
            if cx.copies_mains {
                rows.push(Row::new(Item::DuplicateAsComponent).dim_if(locked, why));
            }
        }
        Role::Plain | Role::Local => {}
        Role::Set => {
            rows.push(Row::new(Item::AddVariant).dim_if(locked, why));
            rows.push(Row::new(Item::SelectAllInstances));
        }
        Role::Main => {
            if cx.in_set {
                rows.push(Row::new(Item::AddVariant).dim_if(locked, why));
            }
            rows.push(Row::new(Item::DuplicateAsComponent).dim_if(locked, why));
            rows.push(Row::new(Item::SelectAllInstances));
        }
        Role::Instance => {
            match &cx.kit {
                Some((kit, waiting)) => {
                    rows.push(Row::new(Item::GoToMain).label(format!("Go to main in {kit}")));
                    if *waiting {
                        rows.push(Row::new(Item::AcceptKitUpdates).dim_if(locked, why));
                    }
                }
                None => rows.push(Row::new(Item::GoToMain)),
            }
            // A nested copy bound to a swap or visibility property is an instance
            // root whose property is its outer instance's (`overridden_property_and_root`).
            if let Some(prop) = &cx.property_reset {
                rows.push(
                    Row::new(Item::ResetProperty)
                        .label(format!("Reset {prop}"))
                        .dim_if(locked, why),
                );
            }
            if cx.drifted {
                rows.push(Row::new(Item::ResetInstance).dim_if(locked, why));
            }
            // Next to *Reset all*; the finer pushes live on the card.
            if cx.pushable {
                rows.push(
                    Row::new(Item::PushToMain)
                        .dim_if(cx.push_refused.is_some(), cx.push_refused.unwrap_or(""))
                        .dim_if(locked, why),
                );
            }
            if cx.children_differ {
                rows.push(Row::new(Item::RestoreChildren).dim_if(locked, why));
            }
            rows.push(Row::new(Item::DetachInstance).dim_if(locked, why));
            // The document's data sets first, as the List card's dropdown words
            // them, then a file or a new table.
            let sets: Vec<Row> = cx
                .data_sets
                .iter()
                .map(|(set, name)| Row::new(Item::MakeListFrom(*set)).label(name.clone()))
                .collect();
            let more = vec![
                Row::new(Item::MakeListFile).label("From a file…"),
                Row::new(Item::MakeListNewTable).label("New table"),
            ];
            let groups = if sets.is_empty() {
                vec![more]
            } else {
                vec![sets, more]
            };
            rows.push(
                Row::new(Item::MakeList)
                    .dim_if(cx.list_refused.is_some(), cx.list_refused.unwrap_or(""))
                    .dim_if(locked, why)
                    .sub(groups),
            );
            if cx.kit.is_some() {
                rows.push(Row::new(Item::MakeLocal).dim_if(locked, why));
            }
        }
        Role::Member => {
            rows.push(Row::new(Item::GoToMain));
            if let Some(prop) = &cx.property_reset {
                rows.push(
                    Row::new(Item::ResetProperty)
                        .label(format!("Reset {prop}"))
                        .dim_if(locked, why),
                );
            }
            if cx.drifted {
                rows.push(
                    Row::new(Item::ResetChild)
                        .label(format!("Reset {}", cx.layer_name))
                        .dim_if(locked, why),
                );
            }
            if cx.children_differ {
                rows.push(Row::new(Item::RestoreChildren).dim_if(locked, why));
            }
        }
    }
    // *Ungroup* and *Flatten* on a group or boolean are promoted into the head
    // (§3) and must not appear twice.
    let promoted_ungroup = one && matches!(cx.kinds.first(), Some(Kind::Group | Kind::Boolean(_)));
    let promoted_flatten = one && matches!(cx.kinds.first(), Some(Kind::Boolean(_)));
    if !promoted_ungroup
        && (cx.ungroups_frame
            || cx
                .kinds
                .iter()
                .any(|k| matches!(k, Kind::Group | Kind::Boolean(_))))
    {
        rows.push(Row::new(Item::Ungroup).dim_if(locked, why));
    }
    // *Use as mask*: absent where the verb has no answer (all frames, which cannot
    // be a mask; inside a boolean, where operands are combined not drawn), dim
    // where it merely refuses. A frame beside a shape is masked content
    // (`build::mask_target` passes over the frame for the shape).
    if !cx.kinds.iter().all(|k| *k == Kind::Frame) && !st.in_boolean {
        rows.push(
            Row::new(Item::Mask)
                .checked(one && st.masked)
                .dim_if(cx.mask_refused.is_some(), cx.mask_refused.unwrap_or(""))
                .dim_if(locked, why),
        );
    }
    // `Path` only (see `Item::EvenOdd`), one layer at a time: the tick reports this shape's rule.
    if one && matches!(cx.kinds.first(), Some(Kind::Path)) {
        rows.push(
            Row::new(Item::EvenOdd)
                .checked(st.even_odd)
                .dim_if(locked, why),
        );
    }
    // In *Boolean ▸*: checkable while the target is a boolean, a plain verb over two
    // or more layers otherwise.
    let on_boolean = one && matches!(cx.kinds.first(), Some(Kind::Boolean(_)));
    if on_boolean || cx.selection.len() >= 2 {
        let current = match cx.kinds.first() {
            Some(Kind::Boolean(op)) if on_boolean => Some(*op),
            _ => None,
        };
        let ops = [
            BoolOp::Union,
            BoolOp::Subtract,
            BoolOp::Intersect,
            BoolOp::Exclude,
        ]
        .into_iter()
        .map(|op| {
            let row = Row::new(Item::Boolean(op));
            match current {
                Some(current) => row.checked(current == op),
                None => row,
            }
        })
        .collect();
        // *Divide* after a rule, beside the one-way verbs: it leaves no live
        // operation behind, so it is never checked.
        let divide = Row::new(Item::Divide)
            .dim_if(!st.divisible, DIVIDE_NEEDS)
            .dim_if(locked, why);
        rows.push(
            Row::new(Item::BooleanMenu)
                .dim_if(locked, why)
                .sub(vec![ops, vec![divide]]),
        );
    }
    if !promoted_flatten && (cx.selection.len() >= 2 || on_boolean || (one && st.mirrored)) {
        rows.push(Row::new(Item::Flatten).dim_if(locked, why));
    }
    // After Flatten for any two layers, or three where one is a path to follow,
    // refusing a picture or text by name.
    if matches!(cx.selection.len(), 2 | 3) {
        rows.push(
            Row::new(Item::BlendShapes)
                .dim_if(
                    st.blend_refusal.is_some(),
                    st.blend_refusal.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
    }
    // After Blend shapes for two layers or more: more than two dims with the
    // sentence that says what it takes. One shape with an outline and no brush
    // yet opens it too, the brush to be picked on the card.
    if cx.selection.len() >= 2 || (one && st.runs_along && !st.brushed) {
        rows.push(
            Row::new(Item::ApplyBrush)
                .dim_if(
                    st.brush_refusal.is_some(),
                    st.brush_refusal.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
    }
    // A layer drawn with a live brush: its three acts, after Apply brush.
    if st.brushed {
        for item in [Item::EditBrush, Item::BakeBrush, Item::RemoveBrush] {
            rows.push(Row::new(item).dim_if(locked, why));
        }
    }
    // Outline rows sit in Structure, not the text head: §3 groups by what a verb
    // does. *Convert to path* and *Outline shape* are mutually exclusive by kind,
    // and neither is Flatten's (a boolean or set) since `one` excludes a set.
    if one && cx.kinds.first() == Some(&Kind::Text) {
        rows.push(
            Row::new(Item::OutlineText)
                .dim_if(!cx.text_outlineable, "This text has no glyphs to convert")
                // Locked last, so it wins when both apply.
                .dim_if(locked, why),
        );
    }
    // Neither rail row is ever dim but for the lock; Flip is above Detach.
    if one && cx.on_a_rail {
        rows.push(
            Row::new(Item::FlipTextPath)
                .checked(cx.rail_flipped)
                .dim_if(locked, why),
        );
        rows.push(Row::new(Item::DetachTextPath).dim_if(locked, why));
    }
    if one && matches!(cx.kinds.first(), Some(Kind::Shape | Kind::Path)) {
        rows.push(
            Row::new(Item::OutlineShape)
                .dim_if(!st.outlineable, "This path is already an outline")
                // Locked last, so "unlock it" wins; `dim_if` overwrites.
                .dim_if(locked, why),
        );
    }
    if one
        && matches!(
            cx.kinds.first(),
            Some(Kind::Shape | Kind::Path | Kind::Boolean(_))
        )
    {
        rows.push(
            Row::new(Item::OutlineStroke)
                .dim_if(!st.stroke_outlineable, "This layer has no stroke")
                .dim_if(locked, why),
        );
    }
    // Anything with points to fit; text alone has none.
    if cx.kinds.iter().any(|k| *k != Kind::Text) {
        rows.push(Row::new(Item::PixelFit).dim_if(locked, why));
    }
    if cx.kinds == [Kind::Path, Kind::Path] {
        rows.push(
            Row::new(Item::JoinPaths)
                .dim_if(
                    cx.join_paths_refused.is_some(),
                    cx.join_paths_refused.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
    }
    // The last conversion, for anything but frames alone; a picture, or a frame
    // among other layers, is refused by name.
    if !cx.kinds.iter().all(|k| *k == Kind::Frame) {
        rows.push(
            Row::new(Item::Warp)
                .dim_if(
                    st.warp_refusal.is_some(),
                    st.warp_refusal.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
    }
    // The group ends on its three submenus. *Align ▸* is horizontal then vertical,
    // as the inspector's row reads; distribute stays the inspector's and the
    // palette's.
    let align = [build::Axis::X, build::Axis::Y]
        .into_iter()
        .flat_map(|axis| {
            [build::Edge::Min, build::Edge::Mid, build::Edge::Max]
                .map(|edge| Row::new(Item::Align(axis, edge)).label(align_row_label(axis, edge)))
        })
        .collect();
    rows.push(
        Row::new(Item::AlignMenu)
            .dim_if(
                !cx.can_align,
                "Select two or more layers, or a layer inside a frame",
            )
            .dim_if(locked, why)
            .sub(vec![align]),
    );
    // The restacks are never dimmed for being already frontmost: `z_order` reports
    // an empty transaction as an info line.
    rows.push(Row::new(Item::Arrange).dim_if(locked, why).sub(vec![
                [
                    build::ZMove::Front,
                    build::ZMove::Forward,
                    build::ZMove::Backward,
                    build::ZMove::Back,
                ]
                .into_iter()
                .map(|mv| Row::new(Item::Restack(mv)))
                .collect(),
            ]));
    // Last: it takes the layers off this page.
    rows.push(
        Row::new(Item::MoveToPage)
            .dim_if(cx.one_page, "This document has one page")
            .dim_if(locked, why)
            .sub(vec![
                cx.other_pages
                    .iter()
                    .map(|(page, name)| Row::new(Item::MoveTo(*page)).label(name.clone()))
                    .collect(),
            ]),
    );

    // --- state ------------------------------------------------------------
    // The labels say what the action does over the whole selection.
    rows.extend([
        Row::new(Item::ToggleHidden).label(if st.all_hidden { "Show" } else { "Hide" }),
        Row::new(Item::ToggleLocked).label(if st.all_locked { "Unlock" } else { "Lock" }),
    ]);
    // One rename row, as `Ctrl+R` is: the field for one layer, the box for several.
    // Never dimmed by the lock: a name is not the layer's artwork.
    rows.push(if one {
        // Not in focus mode, which hides the panel holding the field.
        Row::new(Item::Rename)
            .dim_if(cx.focus, "Leave focus mode to rename")
            .dim_if(crate::private::on(), crate::private::DECLINE_RENAME)
    } else {
        // The box is not in a panel, but it shows every name.
        Row::new(Item::BatchRename).dim_if(crate::private::on(), crate::private::DECLINE_RENAME)
    });
    // Omitted at default (§3's exception), not dim: one layer's placed pivot, or
    // a set's placed origin.
    if st.pivot_moved {
        rows.push(Row::new(Item::ResetOrigin).dim_if(locked, why));
    }

    // --- assistant -----------------------------------------------------------
    // Last, in a group of its own: the one row that leaves the document. Omitted
    // while the assistant is off, as its ask button is, so someone who never turns
    // it on never sees either.
    if cx.assistant_on {
        rows.push(
            Row::new(Item::AskAssistant).dim_if(crate::private::on(), crate::private::DECLINE_ASK),
        );
        if let Some(scope) = cx.scope_row {
            let row = Row::new(Item::ScopeAssistant);
            let row = match scope {
                ScopeRow::Offer => row,
                ScopeRow::Remove => row.label("Remove the scope"),
            };
            rows.push(row.dim_if(crate::private::on(), crate::private::DECLINE_ASK));
        }
    }

    rows
}

/// An align row's label inside *Align ▸*, which already says "Align": the palette's
/// *Align horizontal centres* does not fit beside its chord at the menu's width.
pub(super) fn align_row_label(axis: build::Axis, edge: build::Edge) -> &'static str {
    use build::{Axis, Edge};
    match (axis, edge) {
        (Axis::X, Edge::Min) => "Left",
        (Axis::X, Edge::Mid) => "Horizontal centres",
        (Axis::X, Edge::Max) => "Right",
        (Axis::Y, Edge::Min) => "Top",
        (Axis::Y, Edge::Mid) => "Vertical centres",
        (Axis::Y, Edge::Max) => "Bottom",
    }
}

/// §5 — the rows above group 2, per kind.
///
/// A multi-selection has a head only when every member is the same kind (§3); the
/// exception is *Make this the key layer*, which is about the layer under the pointer.
fn head_rows(cx: &Context<'_>) -> Vec<Row> {
    let st = cx.state;
    let one = cx.selection.len() == 1;
    let locked = st.locked_within();
    let why = st.lock_refusal();
    let mut rows = Vec::new();

    let all_are = |want: Kind| !cx.kinds.is_empty() && cx.kinds.iter().all(|k| *k == want);

    if one {
        match cx.kinds.first() {
            Some(Kind::Frame) if let Some(link) = st.chart => {
                let (cat, series) = &cx.chart_mark;
                if let Some(c) = cat {
                    rows.push(
                        Row::new(Item::HighlightCategory)
                            .label(format!("Highlight {c}"))
                            .dim_if(locked, why),
                    );
                }
                if let Some(s) = series {
                    rows.push(
                        Row::new(Item::HighlightSeries)
                            .label(format!("Highlight {s}"))
                            .dim_if(locked, why),
                    );
                }
                if cat.is_some() || series.is_some() || link.highlighted {
                    rows.push(
                        Row::new(Item::ClearHighlight)
                            .dim_if(!link.highlighted, "Nothing is highlighted")
                            .dim_if(locked, why),
                    );
                }
                rows.push(Row::new(Item::EditChartData));
                rows.push(Row::new(Item::ImportChartData).dim_if(locked, why));
                if link.changed {
                    rows.push(Row::new(Item::UpdateChartData).dim_if(locked, why));
                }
                if link.linked {
                    rows.push(Row::new(Item::UnlinkChartData).dim_if(locked, why));
                }
                rows.push(Row::new(Item::FlattenChart).promote().dim_if(locked, why));
            }
            Some(Kind::Frame) => {
                if st.list {
                    rows.push(Row::new(Item::EditChartData));
                    rows.push(Row::new(Item::DetachList).promote().dim_if(locked, why));
                }
                // No *Background…* row: a frame's fill is its paint list, which the
                // inspector's Fill row already edits (§15 D800).
                rows.push(
                    Row::new(Item::ClipContent)
                        .checked(st.clips)
                        .dim_if(locked, why),
                );
            }
            Some(Kind::Group) => {
                rows.push(Row::new(Item::EnterGroup));
                rows.push(Row::new(Item::Ungroup).promote().dim_if(locked, why));
            }
            Some(Kind::Boolean(_)) => {
                rows.push(Row::new(Item::EnterBoolean));
                rows.push(Row::new(Item::Flatten).promote().dim_if(locked, why));
                rows.push(Row::new(Item::Ungroup).promote().dim_if(locked, why));
            }
            _ => {}
        }
    } else if cx.all_charts {
        rows.push(Row::new(Item::FlattenChart).promote().dim_if(locked, why));
    } else if cx.all_lists {
        rows.push(Row::new(Item::DetachList).promote().dim_if(locked, why));
    }

    // Composed in `double_click_pick`'s order (text, picture, points) so the menu
    // and the double-click agree on what "one level in" means.
    if all_are(Kind::Text) {
        rows.push(Row::new(Item::EditText).dim_if(locked, why));
        // Only over one layer: `text_sizing` is read off the hit node alone, so the
        // tick is a fact about one node, not the selection.
        if one && let Some(cell) = st.text_sizing {
            for i in 0..3u8 {
                rows.push(
                    Row::new(Item::TextSizing(i))
                        .checked(cell == i)
                        .dim_if(locked, why),
                );
            }
        }
        // In the text head, with the other acts on what the text says.
        rows.push(Row::new(Item::FillContent).promote().dim_if(locked, why));
    }
    if one && st.has_picture {
        // Dimmed by the lock because the mode itself refuses
        // (`MastikApp::begin_image_edit`), and a crop is a resize like *Original size*.
        rows.push(Row::new(Item::EditImage).dim_if(locked, why));
        rows.push(
            Row::new(Item::RetouchImage)
                .dim_if(
                    st.retouch_refusal.is_some(),
                    st.retouch_refusal.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
        rows.push(Row::new(Item::OriginalSize).dim_if(locked, why));
        // The lock reaches it: without *Keep the picture* the trace deletes it.
        rows.push(
            Row::new(Item::TraceImage)
                .dim_if(
                    st.trace_refusal.is_some(),
                    st.trace_refusal.unwrap_or_default(),
                )
                .dim_if(locked, why),
        );
    }
    if one && all_are(Kind::Path) {
        rows.push(Row::new(Item::EditPoints).dim_if(locked, why));
    }

    // §5.3 / §5.8 — the two designations are one gesture (`Alt+Shift`+click)
    // under two names depending on where the layer sits.
    if st.in_boolean {
        rows.push(Row::new(Item::MakeBaseOperand).dim_if(locked, why));
    } else if cx.selection.len() >= 2 {
        rows.push(Row::new(Item::MakeKeyLayer));
    }

    rows
}

/// §6.1's View switches, each carrying its own state. All stay live in focus
/// mode, which hides none of what they switch.
fn view_rows(cx: &Context<'_>) -> Vec<Row> {
    [
        ViewSwitch::Rulers,
        ViewSwitch::Guides,
        ViewSwitch::GuideLock,
        ViewSwitch::Grid,
        ViewSwitch::LayoutGrid,
        ViewSwitch::Outline,
        ViewSwitch::PixelPreview,
        ViewSwitch::PauseAnimations,
    ]
    .into_iter()
    .map(|sw| Row::new(Item::ViewSwitch(sw)).checked(cx.view.get(sw)))
    .collect()
}

/// Why *Divide* is dimmed or refused: the selection has fewer than two closed
/// shapes and no line to cut one, or nothing overlaps and no line cuts a shape.
pub const DIVIDE_NEEDS: &str = "Divide needs overlapping shapes, or a shape and a line across it";

/// The layer verbs a menu leaves out for some selections, each with what it
/// needs — the command palette's *Not available here* rows, shown only when typed
/// for. With nothing selected every one reads [`NEEDS_SELECTION`] instead.
pub const KIND_VERBS: &[(Item, &str)] = &[
    (Item::EnterGroup, "Needs one group"),
    (Item::EnterBoolean, "Needs one boolean"),
    (Item::EditChartData, "Select a chart"),
    (Item::ImportChartData, "Select a chart"),
    (Item::FlattenChart, "Select a chart"),
    (Item::HighlightCategory, "Right-click a mark on a chart"),
    (Item::HighlightSeries, "Right-click a mark on a chart"),
    (Item::ClearHighlight, "Needs a chart with a highlight"),
    // *Make a list from data* is a submenu head the palette never runs; its
    // two rows stand for it.
    (Item::MakeListFile, "Needs an instance"),
    (Item::MakeListNewTable, "Needs an instance"),
    (Item::DetachList, "Select a list"),
    (Item::MakeBaseOperand, "Needs a layer inside a boolean"),
    (Item::ClipContent, "Needs one frame"),
    (Item::EditText, "Needs a text layer"),
    (Item::EditPoints, "Needs one path"),
    (Item::EditImage, "Needs one layer with a picture"),
    (Item::RetouchImage, "Needs one layer with a picture"),
    (Item::OriginalSize, "Needs one layer with a picture"),
    (Item::TraceImage, "Needs one layer with a picture"),
    (
        Item::CreateComponent,
        "Needs a layer that is not a component",
    ),
    (
        Item::DuplicateAsComponent,
        "Needs one main component or a layer holding one",
    ),
    (Item::SelectAllInstances, "Needs a main component or a set"),
    (Item::GoToMain, "Needs an instance"),
    (Item::DetachInstance, "Needs an instance"),
    (Item::CombineAsVariants, "Needs two or more main components"),
    (Item::AddVariant, "Needs a variant or a component set"),
    (
        Item::Ungroup,
        "Needs a group, a boolean or a frame with nothing of its own",
    ),
    (
        Item::Mask,
        "Needs a layer that is not a frame or a boolean's operand",
    ),
    (Item::EvenOdd, "Needs one path"),
    (
        Item::Boolean(BoolOp::Union),
        "Needs two layers or a boolean",
    ),
    (
        Item::Boolean(BoolOp::Subtract),
        "Needs two layers or a boolean",
    ),
    (
        Item::Boolean(BoolOp::Intersect),
        "Needs two layers or a boolean",
    ),
    (
        Item::Boolean(BoolOp::Exclude),
        "Needs two layers or a boolean",
    ),
    (Item::Flatten, "Needs two layers or a boolean"),
    (Item::Divide, DIVIDE_NEEDS),
    (
        Item::BlendShapes,
        "Blend shapes needs two shapes, and a path to follow if you like",
    ),
    (Item::ApplyBrush, crate::cards::apply_brush::NEEDS),
    (Item::EditBrush, crate::cards::apply_brush::NO_BRUSH),
    (Item::BakeBrush, crate::cards::apply_brush::NO_BRUSH),
    (Item::RemoveBrush, crate::cards::apply_brush::NO_BRUSH),
    (Item::Warp, "Select layers to warp"),
    (Item::OutlineShape, "Needs one shape"),
    (Item::OutlineStroke, "Needs one stroked shape"),
    (Item::PixelFit, "Needs a shape or a path"),
    (Item::JoinPaths, "Needs two path layers"),
    (Item::OutlineText, "Needs one text layer"),
    (Item::DetachTextPath, "Needs text on a path"),
    (Item::FlipTextPath, "Needs text on a path"),
    (Item::Cut, NEEDS_SELECTION),
    (Item::Copy, NEEDS_SELECTION),
    (Item::Duplicate, NEEDS_SELECTION),
    (Item::Delete, NEEDS_SELECTION),
    (Item::CopyProperties, NEEDS_SELECTION),
    (Item::PasteProperties, NEEDS_SELECTION),
    (Item::Group, NEEDS_SELECTION),
    (Item::FrameSelection, NEEDS_SELECTION),
    (Item::Restack(build::ZMove::Front), NEEDS_SELECTION),
    (Item::Restack(build::ZMove::Forward), NEEDS_SELECTION),
    (Item::Restack(build::ZMove::Backward), NEEDS_SELECTION),
    (Item::Restack(build::ZMove::Back), NEEDS_SELECTION),
    (Item::ToggleHidden, NEEDS_SELECTION),
    (Item::ToggleLocked, NEEDS_SELECTION),
    (Item::CopyAsSvg, NEEDS_SELECTION),
    (Item::CopyAsCss, NEEDS_SELECTION),
    (Item::CopyAsPng(1), NEEDS_SELECTION),
    (Item::CopyAsPng(2), NEEDS_SELECTION),
    (Item::SliceSelection, NEEDS_SELECTION),
];

/// Why a layer verb is not offered with nothing selected.
pub const NEEDS_SELECTION: &str = "Select a layer first";

/// The height a menu of these groups will paint at, in points: one separator
/// between each two groups, summed by [`crate::ui::menu_height_with`].
pub fn height(groups: &[Vec<Row>], row_h: f32, gap: f32, sep_h: f32, pad: f32) -> f32 {
    let rows: usize = groups.iter().map(|g| g.len()).sum();
    let seps = groups.len().saturating_sub(1);
    crate::ui::menu_height_with(rows, seps, row_h, gap, sep_h, pad)
}

/// A submenu open beside its row.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Flyout {
    /// The row that opened it.
    pub parent: Item,
    /// That row's rect, which the submenu sits beside; set as the row is drawn.
    pub row: egui::Rect,
    /// The submenu row the keyboard has walked to; `None` while the pointer drives.
    pub highlight: Option<Item>,
}

/// How long the pointer rests on another row before it takes over from an open
/// submenu, in seconds — long enough to cross a row on the way to the submenu.
pub const AIM_GRACE: f64 = 0.25;

/// Move a keyboard highlight through a built menu.
///
/// The highlight is an [`Item`], not an index: the menu is rebuilt every frame, and
/// an item survives the rebuild and is unique within a menu
/// (`no_menu_offers_the_same_verb_twice`). Only rows a press could run are
/// reachable, since a keyboard cannot hover to read why a dim row is dim; `End` is
/// the last live row.
///
/// Returns `None` when the menu has no live row at all.
pub fn navigate(groups: &[Vec<Row>], from: Option<Item>, step: Step) -> Option<Item> {
    let live: Vec<Item> = groups
        .iter()
        .flatten()
        .filter(|r| r.enabled)
        .map(|r| r.item)
        .collect();
    let at = from.and_then(|item| live.iter().position(|i| *i == item));
    navigate_index(live.len(), at, step).map(|i| live[i])
}
