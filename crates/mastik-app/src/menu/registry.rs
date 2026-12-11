//! The registry's fixed half: the doors and targets a menu opens through, the
//! groups in canonical order, every [`Item`] and its [`Spec`], and the verbs and
//! step names an item stands for.

use super::*;

/// Which door the menu was opened through (`docs/context-menus.md` §1).
///
/// Both doors show the same rows; the door only decides whether *Paste* means
/// "here, at the pointer" or "as a sibling above this row".
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Door {
    Canvas,
    Panel,
}

/// What the menu was opened on (`docs/context-menus.md` §2 and §6).
///
/// Decided by what is under the pointer, never by what is selected (C3): a
/// right-click on empty canvas opens the canvas menu even with five layers selected.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    /// Empty canvas (§6.1).
    Canvas,
    /// A layer, through either door. `id` is what a left-click there would have
    /// selected (C1). Most rows act on the selection, not this id; `id` is read
    /// by rows needing a single layer (*Make this the key layer*, the panel's *Paste*).
    Layer { id: NodeId, door: Door },
    /// The layers panel's background, below the last row (§6.2).
    PanelBackground,
    /// A guide, which out-ranks the layer under it while guides are unlocked
    /// (C7, §6.3).
    Guide(GuideId),
    /// Inside a live text session (§6.4).
    TextSession,
    /// A point selection in the node tool (§6.5).
    Points,
    /// A row of the layers pane's Pages section (`crate::pages`): the page menu.
    Page(NodeId),
    /// A flow's chip on the canvas in prototype mode: play it or export it.
    Flow(mastik_core::prototype::FlowRef),
    /// Point `point` of the mesh in `slot` of layer `id`, while the picker edits
    /// it on the canvas (`crate::overlays::mesh_handles`): remove its row or its column.
    MeshPoint {
        id: NodeId,
        slot: crate::panels::paint::PaintSlot,
        point: usize,
    },
}

/// §3's canonical order, which is the order a menu is built in.
///
/// The projection cannot reorder, only drop; empty groups collapse with their
/// separator. A layer's menu draws Head, Clipboard, Structure and State, and
/// Assistant while the assistant is on.
/// Its Properties, Order, Transform, Navigate and Export rows are in a submenu or
/// off it, and those groups name them in the palette; the canvas menu still draws
/// Navigate and Export.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Group {
    /// The kind's own "one level in" verbs — *Edit text*, *Enter group*, *Edit image*.
    Head,
    Clipboard,
    /// *Copy properties* · *Paste properties*, and in prototype mode *Copy
    /// interactions* · *Paste interactions*: clipboards carrying a part of a layer
    /// rather than the layer.
    Properties,
    Structure,
    Order,
    Transform,
    State,
    Navigate,
    /// *Copy as SVG* · *Copy as CSS* · *Copy as PNG* · *Copy as PNG 2×*, semantic
    /// then raster, and the canvas menu's export rows.
    Export,
    /// The workspace switches §6.1 and §6.3 carry (rulers, guides, grid). Last.
    View,
    // The app verbs' groups, which no context menu emits.
    History,
    Tools,
    File,
    Kits,
    Text,
    Panels,
    /// The page verbs (`crate::pages`): the page menu's last row, and the palette's.
    Pages,
    /// *Ask the assistant*, a layer menu's last group: the one row that leaves
    /// the document.
    Assistant,
}

impl Group {
    /// The canonical order, and the order [`fn@build`] emits in.
    pub(super) const ORDER: [Group; 18] = [
        Group::Head,
        Group::Clipboard,
        Group::Properties,
        Group::Structure,
        Group::Order,
        Group::Transform,
        Group::State,
        Group::Navigate,
        Group::Export,
        Group::View,
        Group::History,
        Group::Tools,
        Group::File,
        Group::Kits,
        Group::Text,
        Group::Panels,
        Group::Pages,
        Group::Assistant,
    ];

    /// The name the palette shows beside a row, so two similar labels can be told
    /// apart by where they come from.
    pub fn label(self) -> &'static str {
        match self {
            Group::Head | Group::State => "Layer",
            Group::Clipboard => "Clipboard",
            Group::Properties => "Properties",
            Group::Structure => "Structure",
            Group::Order => "Order",
            Group::Transform => "Transform",
            Group::Navigate | Group::View => "View",
            Group::Export => "Export",
            Group::History => "Edit",
            Group::Tools => "Tools",
            Group::File => "File",
            Group::Kits => "Components",
            Group::Text => "Text",
            Group::Panels => "Panels",
            Group::Pages => "Pages",
            Group::Assistant => "Assistant",
        }
    }
}

/// One verb the registry can dispatch.
///
/// Most are an [`crate::input::Action`] under another name, handed straight to
/// `dispatch` by [`crate::app::MastikApp::perform_menu_item`] so a row and its chord
/// cannot diverge. The rest depend on where the menu was opened (`PasteHere`,
/// `MakeKeyLayer`) or on a target the keymap cannot name (`DeleteGuide`).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Item {
    // --- head -------------------------------------------------------------
    /// §5.2 — `entered_group` plus one step of the group chain, as a double-click does.
    EnterGroup,
    /// §5.3 — the operands stay selectable and editable.
    EnterBoolean,
    /// A chart's table in the data window (`chart_data`).
    EditChartData,
    /// A file's table into the chart, through the import box (`chart_import`).
    ImportChartData,
    /// The chart's linked file read again, while it changed on disk.
    UpdateChartData,
    /// The chart keeps its table and drops its file.
    UnlinkChartData,
    /// The chart's parts kept as layers, its description dropped.
    FlattenChart,
    /// The chart highlights the category under the pointer (*Highlight ‹name›*).
    HighlightCategory,
    /// The chart highlights the series under the pointer.
    HighlightSeries,
    /// The chart's highlight cleared.
    ClearHighlight,
    /// *Make a list from data ▸* — the instance menu's row holding the data
    /// sets, [`Self::MakeListFile`] and [`Self::MakeListNewTable`].
    MakeList,
    /// An instance repeated once per row of this data set, filled by name
    /// (`make_list_over`): a row of *Make a list from data ▸*.
    MakeListFrom(mastik_core::list::DataSetId),
    /// An instance repeated once per row of a picked data file.
    MakeListFile,
    /// An instance repeated over a new table seeded from its own properties.
    MakeListNewTable,
    /// A list's rows kept as plain instances, its description dropped.
    DetachList,
    /// §5.3 — the base operand is bottom of the list, so this reorders to index 0.
    MakeBaseOperand,
    /// §5.8 — the layer align aligns to, the base operand of a boolean, and which
    /// member of a selection becomes the mask; the keyed layer wears
    /// `canvas::draw_key_outline`.
    MakeKeyLayer,
    /// §5.1 — a frame's signature property, the only kind where `Node::clip` means anything.
    ClipContent,
    /// §5.6 — `begin_edit_text`.
    EditText,
    /// §5.6's three checkable rows over `TextSizing`, carrying the panel's cell index.
    ///
    /// A deliberate duplicate of the Type panel's segmented control; both call
    /// `set_text_sizing`. The labels are this menu's own, not `TextSizing::LABELS`,
    /// whose abbreviations exist only because a segmented control has no room.
    TextSizing(u8),
    /// §5.4 — the node tool.
    EditPoints,
    /// §5.7 — `Tool::ImageEdit`. Named for the mode and carries no ellipsis, since
    /// it opens no dialog, like *Edit text* and *Edit points*.
    EditImage,
    /// *Retouch picture…*: image editing's retouch mode (`crate::cards::retouch`).
    RetouchImage,
    /// §5.7 — the picture's own pixels, *turned* for a turned picture.
    OriginalSize,
    /// *Trace image…*: the picture to filled paths, on a card (`crate::cards::trace`).
    TraceImage,

    // --- clipboard --------------------------------------------------------
    Cut,
    Copy,
    /// Canvas: at the pointer. Panel: as a sibling above the clicked row.
    PasteHere,
    /// Canvas only (§6.1): the clipboard back at the coordinates it was copied from.
    ///
    /// Not a door on [`Self::PasteHere`]: both are offered on empty canvas at once.
    PasteInPlace,
    /// Each selected layer gives way to a copy of the whole clipboard, centred where it
    /// was, in its slot (`MastikApp::paste_to_replace`).
    PasteToReplace,
    /// *Copy/Paste as ▸* — the layer menu's row holding the copies in other formats,
    /// *Paste to replace* and the properties clipboard.
    CopyPasteAs,
    /// *Export ▸* — the layer menu's row holding the code exports
    /// ([`Self::ExportCode`]) of the selection.
    ExportMenu,
    Duplicate,
    Delete,

    // --- properties: *Copy/Paste as ▸*'s second group ---------------------
    /// Lift the key layer's appearance — fills, strokes, effects, opacity — onto a
    /// clipboard of its own (`Ctrl+Alt+C`, `build::properties_of`).
    ///
    /// Both chord and row go through [`crate::app::MastikApp::properties_source`],
    /// so the row cannot copy from a different layer than the key does.
    CopyProperties,
    /// Give the selection the appearance the clipboard is holding (`Ctrl+Alt+V`,
    /// `build::paste_properties`). Dimmed, not omitted, with nothing copied.
    PasteProperties,
    /// Keep the key (or lone) layer's interactions for *Paste interactions*
    /// (`MastikApp::copy_interactions`). In prototype mode only.
    CopyInteractions,
    /// Add the copied interactions to every selected layer
    /// (`MastikApp::paste_interactions`). In prototype mode only.
    PasteInteractions,

    // --- structure --------------------------------------------------------
    Group,
    /// Wrap the selection in a new frame sized to its union (`build::frame`).
    FrameSelection,
    /// *Add flex layout* (`Shift+A`) — read from where the children sit, a loose
    /// selection framed first (`MastikApp::add_layout`).
    AddLayout,
    /// *Create component* (`Ctrl+Alt+K`) — on an ordinary layer or a selection; a
    /// frame or group becomes the main, anything else is framed first.
    CreateComponent,
    /// *Duplicate as component* — on a main: a copy that is a new main, where
    /// *Duplicate* makes an instance.
    DuplicateAsComponent,
    /// *Select all instances* — on a main, and on a set, every variant's.
    SelectAllInstances,
    /// *Go to main component* — on an instance, or a linked layer in one.
    GoToMain,
    /// *Detach instance* (`Ctrl+Alt+B`) — on an instance.
    DetachInstance,
    /// *Move to page ▸* — the layer menu's row that opens the list of the other
    /// pages ([`Self::MoveTo`]); runs nothing itself.
    MoveToPage,
    /// *Arrange ▸* — the layer menu's row holding the four [`Self::Restack`]s.
    Arrange,
    /// *Align ▸* — the layer menu's row holding the six [`Self::Align`]s.
    AlignMenu,
    /// *Boolean ▸* — the layer menu's row holding the four [`Self::Boolean`]s.
    BooleanMenu,
    /// Move the selection to this page (`MastikApp::move_selection_to_page`): a row
    /// of *Move to page ▸*'s list, and the palette's *Move to page: …*.
    MoveTo(NodeId),
    /// *Accept kit updates* (§5.3e) — on a kit instance whose kit has a newer publish.
    AcceptKitUpdates,
    /// *Make local…* (§5.3e) — on a kit instance: make its vendored main the
    /// document's own, after a confirmation.
    MakeLocal,
    /// *Reset all* — on an instance: its fields, removed children and order back to
    /// the main's, its own layers kept (`reset::reset_all`).
    ResetInstance,
    /// *Push all to main* — on an instance: its properties, fields, local layers
    /// and order written into its main (`push::push`, `Kind::All`).
    PushToMain,
    /// *Reset Label* — on a linked layer inside an instance: [`Self::ResetInstance`]
    /// scoped to that layer.
    ResetChild,
    /// *Restore children* — on an instance or linked layer whose children differ
    /// from its source's: its own children while expanded
    /// (`reset::restore_own_children`), its whole subtree while collapsed
    /// (`reset::restore_structure`).
    RestoreChildren,
    /// *Reset Label text* — on a linked layer whose property-driven field differs
    /// from its main.
    ResetProperty,
    /// *Combine as variants* — on several mains: wrap them in a set.
    CombineAsVariants,
    /// *Add variant* — on a set or a variant: a copy taking the first free combination.
    AddVariant,
    Ungroup,
    /// *Use as mask* — the layer clips the ones above it (`build::mask`).
    ///
    /// Checkable rather than two labels: the verb is a toggle and the booleans
    /// beside it already spend the check mark on "is it already that".
    Mask,
    /// Read this layer's own geometry even-odd instead of by winding.
    ///
    /// Offered only on a `Path`, the one authored kind whose shape can differ
    /// between the rules. Not on a boolean: `Node::fill_rule` derives it from the
    /// operation, so a toggle there would make the shape wrong.
    EvenOdd,
    /// Wrap the selection in a boolean, or switch a selected one's operation;
    /// `apply_boolean` decides which, so one item covers both.
    Boolean(BoolOp),
    Flatten,
    /// Every face the selection's outlines cut each other into becomes a path of
    /// its own (`shape_builder::divide`). One-way, so it is never checked.
    Divide,
    /// *Blend shapes…*: the card that makes the steps between two shapes
    /// (`crate::cards::blend`).
    BlendShapes,
    /// *Apply brush…*: the card that bends or scatters one shape along a path
    /// (`crate::cards::apply_brush`).
    ApplyBrush,
    /// *Edit brush…*: the same card on layers drawn with a live brush.
    EditBrush,
    /// *Bake brush*: a live brush baked into plain paths.
    BakeBrush,
    /// *Remove brush*: a live brush dropped, the path's own strokes back.
    RemoveBrush,
    /// *Warp…*: an envelope round the selection, baked into paths
    /// (`crate::cards::warp`). Among the conversions because it ends as a path.
    Warp,
    /// §4 / §5.4 / §5.5 — one shape becomes the `Path` its outline traces
    /// (`build::outline`).
    ///
    /// Not a second spelling of [`Self::Flatten`], which discards a boolean's or
    /// set's operands; `build::flatten` refuses a lone non-boolean, so the two rows
    /// are never both offered.
    OutlineShape,
    /// Each visible stroke becomes a filled `Path` (`build::outline_stroke`).
    OutlineStroke,
    /// Corners and level or upright anchors moved onto the pixel grid
    /// (`MastikApp::pixel_fit`).
    PixelFit,
    /// Two path layers become one, their nearest open ends spliced
    /// (`MastikApp::join_layers`). The point menu's [`Self::Join`] fuses ends within one.
    JoinPaths,
    /// §5.6 — a text layer becomes the `Path` its glyphs trace (`build::outline_text`).
    ///
    /// A separate item from [`Self::OutlineShape`] because text's outline needs the
    /// resolved layout (`build::can_outline`); the two are mutually exclusive by
    /// kind. Labelled *Convert to path* because the string is gone afterwards.
    OutlineText,
    /// §5.6 — take a text layer off its rail, leaving the rail as a path layer.
    ///
    /// Offered on a single layer only (`one && cx.on_a_rail`). There is no
    /// *Text on path* row: setting type on a curve is the Text tool's own gesture.
    DetachTextPath,
    /// §5.6 — run the type along the other side of its rail.
    ///
    /// Checkable, like [`Self::ClipContent`]: which side is "the other" depends on
    /// how the curve was drawn, so two named rows could not both be true.
    FlipTextPath,

    // --- order / transform / state / navigate -----------------------------
    Restack(build::ZMove),
    Flip(build::Axis),
    /// `SetPivot { pivot: None }` — "not moved", a state the model can say and a
    /// resolved point cannot. Omitted unless the pivot has been moved (§3's
    /// exception); it undoes a whole selection in one click.
    ResetOrigin,
    ToggleHidden,
    ToggleLocked,
    Rename,
    /// `Action::BatchRename`: the box that renames many layers at once.
    BatchRename,
    /// `Action::CleanUp`: the box that takes away what draws nothing.
    CleanUp,
    /// `Action::RemoveUnusedImages`: drops the pictures nothing draws.
    RemoveUnusedImages,
    /// `Action::FillContent`: the box that fills text layers with realistic values.
    FillContent,
    /// `Action::FindText`: find, or find and replace, in text layers' text.
    FindText,
    ReplaceText,
    ZoomSelection,

    // --- export: *Copy/Paste as ▸*'s first group --------------------------
    /// Put the selection on the system clipboard as an SVG document
    /// (`mastik_export::svg::svg_of`), so the other application receives editable
    /// groups and shapes.
    CopyAsSvg,
    /// Each selected layer's CSS as text, under a comment naming it — a container
    /// with its contents, as *Copy as PNG* (`mastik_export::code::css_of`).
    CopyAsCss,
    /// The selection as a picture on the clipboard at this multiplier, 1 or 2
    /// (`mastik_export::png::raster_of`).
    ///
    /// It does not encode a PNG: `arboard::ImageData` takes the raw RGBA that
    /// `raster_of` returns, and handing it `png_of`'s bytes pastes as garbage.
    CopyAsPng(u8),
    /// A slice fitted to the selection's bounds, above its topmost layer
    /// (`build::slice_selection`).
    SliceSelection,

    // --- canvas and panel background (§6.1, §6.2) -------------------------
    SelectAll,
    ZoomFit,
    /// Re-run every export setting in the document, into the folder the last
    /// export went to (§7). Asks nothing.
    ExportAll,
    /// Every top-level frame into a folder the user picks: a frame's own export
    /// settings, else a 1× PNG.
    ExportFrames,
    /// [`Self::ExportFrames`] for every page that is not a draft, a folder per
    /// page. Offered only when the document has more than one page.
    ExportFramesAllPages,
    /// The current page's visible top-level frames as one PDF, a page and a
    /// bookmark each.
    ExportFramesPdf,
    ViewSwitch(ViewSwitch),

    // --- pages (`crate::pages`) --------------------------------------------
    // The page menu's rows act on the page it was opened on (`Target::Page`).
    RenamePage,
    DuplicatePage,
    /// Checkable: whether the page is a draft.
    PageDraft,
    DeletePage,
    /// *New page* (the Pages section's `+`).
    NewPage,
    /// `Ctrl+PageDown` / `Ctrl+PageUp`; `true` is the next page.
    StepPage(bool),
    /// The palette's *Go to page: …*.
    GoToPage(NodeId),

    // --- guides (§6.3) ----------------------------------------------------
    DeleteGuide,
    /// A loop of `RemoveGuide` over everything the document holds.
    ClearGuides,

    // --- a mesh gradient's point -------------------------------------------
    /// Remove the mesh's row line through the point, its neighbours' handles
    /// stretched over the wider patches. Dim at two rows.
    RemoveMeshRow,
    /// Remove the mesh's column line through the point, as [`Item::RemoveMeshRow`].
    RemoveMeshColumn,

    // --- points (§6.5) ----------------------------------------------------
    /// Add an anchor to the path's outline where the menu was opened.
    ///
    /// Carries no accelerator: only a menu can supply which point on the ink. Dim
    /// rather than absent when the click missed the ink, since the target always
    /// has an outline this could apply to.
    AddPointHere,
    /// Delete the point selection, healing each subpath — or the selected segment,
    /// leaving the gap; the same dispatch.
    ///
    /// One row that renames itself to the verb the selection has armed, because
    /// `PointSet` holds anchors or segments, never both, so a pair would leave one
    /// row dim on every open.
    DeletePoints,
    /// Cut the path at the selected anchors, leaving two ends on each
    /// (`edit::split_at_points`) — the opposite of [`Self::Join`].
    SplitAtPoint,
    /// *Make corner* / *Make smooth* over the point selection (`context-menus.md` §6.5).
    ///
    /// Two rows, unlike [`Self::DeletePoints`]: a selection can hold a corner and a
    /// smooth point at once, so both are live and mean something.
    SetSmooth(bool),
    ReverseSubpaths,
    /// Fuse the two selected open ends — close one run, or splice two into one
    /// (`edit::join_ends`).
    ///
    /// The subject is the point selection rather than the pointer; it shares
    /// `edit::join_runs` with the pen so both orient a splice the same way.
    Join,

    // --- app verbs -----------------------------------------------------------
    // The command palette and the cheatsheet read them; each is an `Action`
    // ([`Self::action`]) so a row and its chord cannot diverge. A few are also a
    // menu's rows: the flow chip's three, *Export ▸*, *Align ▸*, the assistant's
    // and the spelling rows.
    Undo,
    Redo,
    Save,
    NewDocument,
    CloseDocument,
    /// `Action::Tab`: the next tab, the previous, the last closed back.
    NextTab,
    PreviousTab,
    ReopenTab,
    /// `Action::Open`, the library.
    Library,
    Settings,
    ExportCode(mastik_export::code::Target),
    ExportEditable(crate::export::document::EditableFormat),
    /// `Action::ExportPrototype`: the prototype as one HTML file.
    ExportPrototype,
    /// `Action::ExportFlowMap`: each flow as a PDF page for review.
    ExportFlowMap,
    /// `Action::Present`: the top-level frames one at a time, fullscreen.
    Present,
    /// `Action::Play`: the prototype played over the canvas.
    Play,
    /// `Action::CheckContrast`: the contrast check mode, on or off.
    CheckContrast,
    /// `Action::SimulateVision`: the vision simulation, on or off.
    SimulateVision,
    /// `Action::Navigate`: walking the layer tree from the keyboard, on or off.
    Navigate,
    /// `Action::CommandBar`: the command bar.
    CommandBar,
    /// `Action::OpenScripts`: the script editor.
    Scripts,
    /// `Action::OpenDataTables`: the data window with nothing behind it.
    DataTables,
    /// `Action::RunScript`: a saved script, by its place in the palette's list;
    /// the palette writes the script's name over the label.
    RunScript(usize),
    Tool(Tool),
    PlaceImage,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Align(build::Axis, build::Edge),
    Distribute(build::Axis),
    TidyUp,
    InsertPicker,
    AssetsBrowser,
    Assistant,
    AskAssistant,
    /// Scope the assistant to the top-level frame the menu was opened on, or
    /// remove the scope it has.
    ScopeAssistant,
    Credits,
    VariablesBrowser,
    ImportTokens,
    ExportTokens,
    UnlinkTokens,
    PublishKit,
    /// The Document menu's kit rows and its way back to the library.
    MakeKit,
    KitsUsed,
    /// *Show in Icons tab*, a checked row on a sharing kit.
    IconPack,
    StopSharingKit,
    ShowInLibrary,
    VersionHistory,
    CompareVersion,
    SaveNamedVersion,
    ColourReview,
    /// *System health…*: the card reading how well the file uses its system
    /// (`crate::boxes::system_health`).
    SystemHealth,
    /// A quarter turn of each selected layer about its own origin, as the Transform
    /// card's buttons do; `true` is clockwise.
    RotateQuarter(bool),
    /// *Transform again*: the last move, rotation, scale or skew once more
    /// (`crate::again`). The palette's row names the step.
    TransformAgain,
    /// *Repeat around origin…*, *Repeat in a line…*, *Repeat in a grid…*: the
    /// Repeat card opened on that way (`crate::cards::repeat`).
    Repeat(mastik_core::repeat::Way),
    /// *Select same fill* and its siblings (`MastikApp::select_same`).
    SelectSame(crate::input::Same),
    /// *Select matching layers* (`MastikApp::select_matching`).
    SelectMatching,
    /// *Select inverse* (`MastikApp::select_inverse`).
    SelectInverse,
    /// One of the chords a live text session admits.
    TextChord(crate::input::TextChord),
    /// The text menu's `n`th spelling suggestion: replace the misspelled word
    /// with it (`MastikApp::take_suggestion`). The row carries the word as its label.
    Suggestion(u8),
    /// Add the misspelled word under the text menu to the user's dictionary.
    AddToDictionary,
    /// Scroll the inspector to this card and open it.
    ShowCard(crate::panels::Card),
    Palette,
    Cheatsheet,
    /// The palette's documents scope; the palette alone offers it, and opens the
    /// scope rather than running anything, so it has no `Action`.
    GoToDocument,
}

/// A layer's kind, as much of it as a menu needs.
///
/// Not `NodeKind`, which carries a `BezPath` and a text buffer: the menu is rebuilt
/// every frame it is open. `Copy`, so the selection's kinds are a plain slice.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Frame,
    Group,
    Boolean(BoolOp),
    Path,
    Text,
    /// Rect, ellipse, polygon, star, line — §5.5's "no head at all".
    Shape,
}

impl Kind {
    pub fn of(kind: &NodeKind) -> Self {
        match kind {
            NodeKind::Artboard { .. } => Kind::Frame,
            NodeKind::Group => Kind::Group,
            NodeKind::Boolean { op } => Kind::Boolean(*op),
            NodeKind::Path { .. } => Kind::Path,
            NodeKind::Text { .. } => Kind::Text,
            _ => Kind::Shape,
        }
    }
}

/// The View switches a context menu can show, read once by the caller.
///
/// A struct rather than a closure over the app, so building a menu borrows nothing
/// and a test can build one from bools.
#[derive(Clone, Copy, Default)]
pub struct ViewState {
    pub rulers: bool,
    pub guides: bool,
    pub guide_lock: bool,
    pub grid: bool,
    pub layout_grid: bool,
    pub outline: bool,
    pub pixel_preview: bool,
    pub pause_animations: bool,
}

impl ViewState {
    /// This struct's answer for `sw`, or `None` where it has none.
    ///
    /// Not reachable for the `None` switches today (`view_rows` and `guide_menu`
    /// ask only the switches held here); the match is spelled out so a new
    /// `ViewSwitch` is a compile error rather than a wrong tick.
    pub fn get(self, sw: ViewSwitch) -> Option<bool> {
        match sw {
            ViewSwitch::Rulers => Some(self.rulers),
            ViewSwitch::Guides => Some(self.guides),
            ViewSwitch::GuideLock => Some(self.guide_lock),
            ViewSwitch::Grid => Some(self.grid),
            ViewSwitch::LayoutGrid => Some(self.layout_grid),
            ViewSwitch::Outline => Some(self.outline),
            ViewSwitch::PixelPreview => Some(self.pixel_preview),
            ViewSwitch::PauseAnimations => Some(self.pause_animations),
            ViewSwitch::Layers
            | ViewSwitch::History
            | ViewSwitch::Minimap
            | ViewSwitch::SizePreview
            | ViewSwitch::Toolbar
            | ViewSwitch::StatusMessages
            | ViewSwitch::Focus
            | ViewSwitch::SnapShapes
            | ViewSwitch::SnapGuides
            | ViewSwitch::SnapGrid
            | ViewSwitch::SnapBaselines
            | ViewSwitch::Lasso
            | ViewSwitch::Private
            | ViewSwitch::AlignVisual
            | ViewSwitch::AskAssistant
            | ViewSwitch::AssistantScope
            | ViewSwitch::Combs
            | ViewSwitch::SizeBadge
            | ViewSwitch::Annotations
            | ViewSwitch::PrototypeMode => None,
        }
    }
}

/// The fixed half of a registry entry: what a row says and where it belongs,
/// before any state is consulted. All `'static`, so `Item::ALL` can be walked by a
/// test asserting every row has a glyph and a group.
pub struct Spec {
    pub label: &'static str,
    pub glyph: &'static str,
    /// The chord this row also answers to: spelled from the keymap's table
    /// (`input::accel`) for a table chord, by hand for one read in code.
    pub accel: Option<&'static str>,
    pub group: Group,
    /// Destroys something: drawn red.
    pub danger: bool,
}

impl Item {
    /// Every item in the registry, for the table-driven test. Hand-written, so the
    /// test also builds every menu and demands each row it finds is in here.
    #[cfg(test)]
    pub const ALL: &'static [Item] = &[
        Item::EnterGroup,
        Item::EnterBoolean,
        Item::EditChartData,
        Item::ImportChartData,
        Item::UpdateChartData,
        Item::UnlinkChartData,
        Item::FlattenChart,
        Item::HighlightCategory,
        Item::HighlightSeries,
        Item::ClearHighlight,
        Item::MakeList,
        Item::MakeListFile,
        Item::MakeListNewTable,
        Item::DetachList,
        Item::MakeBaseOperand,
        Item::MakeKeyLayer,
        Item::ClipContent,
        Item::EditText,
        Item::TextSizing(0),
        Item::TextSizing(1),
        Item::TextSizing(2),
        Item::EditPoints,
        Item::EditImage,
        Item::RetouchImage,
        Item::OriginalSize,
        Item::TraceImage,
        Item::Cut,
        Item::Copy,
        Item::PasteHere,
        Item::PasteInPlace,
        Item::PasteToReplace,
        Item::CopyPasteAs,
        Item::ExportMenu,
        Item::Duplicate,
        Item::Delete,
        Item::CopyProperties,
        Item::PasteProperties,
        Item::CopyInteractions,
        Item::PasteInteractions,
        Item::Group,
        Item::FrameSelection,
        Item::AddLayout,
        Item::CreateComponent,
        Item::DuplicateAsComponent,
        Item::SelectAllInstances,
        Item::GoToMain,
        Item::DetachInstance,
        Item::MoveToPage,
        Item::Arrange,
        Item::AlignMenu,
        Item::BooleanMenu,
        Item::AcceptKitUpdates,
        Item::MakeLocal,
        Item::ResetInstance,
        Item::PushToMain,
        Item::ResetChild,
        Item::RestoreChildren,
        Item::ResetProperty,
        Item::CombineAsVariants,
        Item::AddVariant,
        Item::Ungroup,
        Item::Mask,
        Item::EvenOdd,
        Item::Boolean(BoolOp::Union),
        Item::Boolean(BoolOp::Subtract),
        Item::Boolean(BoolOp::Intersect),
        Item::Boolean(BoolOp::Exclude),
        Item::Flatten,
        Item::Divide,
        Item::BlendShapes,
        Item::ApplyBrush,
        Item::EditBrush,
        Item::BakeBrush,
        Item::RemoveBrush,
        Item::Warp,
        Item::OutlineShape,
        Item::OutlineStroke,
        Item::PixelFit,
        Item::JoinPaths,
        Item::OutlineText,
        Item::DetachTextPath,
        Item::FlipTextPath,
        Item::Restack(build::ZMove::Front),
        Item::Restack(build::ZMove::Forward),
        Item::Restack(build::ZMove::Backward),
        Item::Restack(build::ZMove::Back),
        Item::Flip(build::Axis::X),
        Item::Flip(build::Axis::Y),
        Item::Align(build::Axis::X, build::Edge::Min),
        Item::Align(build::Axis::X, build::Edge::Mid),
        Item::Align(build::Axis::X, build::Edge::Max),
        Item::Align(build::Axis::Y, build::Edge::Min),
        Item::Align(build::Axis::Y, build::Edge::Mid),
        Item::Align(build::Axis::Y, build::Edge::Max),
        Item::ResetOrigin,
        Item::ToggleHidden,
        Item::ToggleLocked,
        Item::Rename,
        Item::BatchRename,
        Item::CleanUp,
        Item::RemoveUnusedImages,
        Item::FillContent,
        Item::FindText,
        Item::ReplaceText,
        Item::ZoomSelection,
        Item::CopyAsSvg,
        Item::CopyAsCss,
        Item::CopyAsPng(1),
        Item::CopyAsPng(2),
        Item::SliceSelection,
        Item::SelectAll,
        Item::Suggestion(0),
        Item::AddToDictionary,
        Item::ZoomFit,
        Item::ExportAll,
        Item::ExportFrames,
        Item::ExportFramesAllPages,
        Item::ExportFramesPdf,
        Item::ExportCode(mastik_export::code::Target::Html),
        Item::ExportCode(mastik_export::code::Target::React),
        Item::ExportCode(mastik_export::code::Target::Vue),
        Item::Play,
        Item::ExportPrototype,
        Item::ExportFlowMap,
        Item::ViewSwitch(ViewSwitch::Rulers),
        Item::ViewSwitch(ViewSwitch::Guides),
        Item::ViewSwitch(ViewSwitch::GuideLock),
        Item::ViewSwitch(ViewSwitch::Grid),
        Item::ViewSwitch(ViewSwitch::LayoutGrid),
        Item::ViewSwitch(ViewSwitch::Outline),
        Item::ViewSwitch(ViewSwitch::PixelPreview),
        Item::ViewSwitch(ViewSwitch::PauseAnimations),
        Item::RenamePage,
        Item::DuplicatePage,
        Item::PageDraft,
        Item::DeletePage,
        Item::DeleteGuide,
        Item::ClearGuides,
        Item::RemoveMeshRow,
        Item::RemoveMeshColumn,
        Item::AddPointHere,
        Item::DeletePoints,
        Item::SplitAtPoint,
        Item::SetSmooth(false),
        Item::SetSmooth(true),
        Item::ReverseSubpaths,
        Item::Join,
        Item::AskAssistant,
        Item::ScopeAssistant,
    ];

    /// The row's spec. Its accelerator is the table's (`input::accel`) when the
    /// row's action is a table chord; the `accel` written here is the spelling of
    /// a chord read in code, and never both.
    pub fn spec(self) -> Spec {
        let table = self.action().and_then(crate::input::accel);
        let s = |label, glyph, accel: Option<&'static str>, group| {
            debug_assert!(
                accel.is_none() || table.is_none(),
                "{label}: spelled by hand and by the table"
            );
            Spec {
                label,
                glyph,
                accel: accel.or(table),
                group,
                danger: false,
            }
        };
        match self {
            Item::EnterGroup => s("Enter group", icon::SIGN_IN, None, Group::Head),
            Item::EnterBoolean => s("Enter boolean", icon::SIGN_IN, None, Group::Head),
            Item::EditChartData => s("Edit data…", icon::TABLE, None, Group::Head),
            Item::ImportChartData => s("Import chart data…", icon::IMPORT, None, Group::Head),
            Item::UpdateChartData => s("Update chart data", icon::IMPORT, None, Group::Head),
            Item::UnlinkChartData => s("Unlink data file", icon::LINK_BREAK, None, Group::Head),
            Item::FlattenChart => s("Flatten chart", icon::STACK_SIMPLE, None, Group::Structure),
            // Renamed for the mark under the pointer by `Row::label`.
            Item::HighlightCategory => s("Highlight category", icon::CHART, None, Group::Head),
            Item::HighlightSeries => s("Highlight series", icon::CHART, None, Group::Head),
            Item::ClearHighlight => s("Clear highlight", icon::CHART, None, Group::Head),
            Item::MakeList | Item::MakeListFrom(_) => {
                s("Make a list from data", icon::TABLE, None, Group::Structure)
            }
            Item::MakeListFile => s(
                "Make a list from a file…",
                icon::IMPORT,
                None,
                Group::Structure,
            ),
            Item::MakeListNewTable => s(
                "Make a list from a new table",
                icon::PLUS,
                None,
                Group::Structure,
            ),
            Item::DetachList => s("Detach list", icon::STACK_SIMPLE, None, Group::Structure),
            Item::MakeBaseOperand => s(
                "Make this the base operand",
                icon::DIAMOND,
                None,
                Group::Head,
            ),
            Item::MakeKeyLayer => s("Make this the key layer", icon::DIAMOND, None, Group::Head),
            Item::ClipContent => s("Clip content", icon::CROP, None, Group::Head),
            Item::EditText => s("Edit text", icon::TEXT_T, None, Group::Head),
            Item::TextSizing(0) => s(
                "Auto width",
                icon::ARROWS_OUT_LINE_HORIZONTAL,
                None,
                Group::Head,
            ),
            Item::TextSizing(1) => s(
                "Auto height",
                icon::ARROWS_OUT_LINE_VERTICAL,
                None,
                Group::Head,
            ),
            Item::TextSizing(_) => s("Fixed size", icon::BOUNDING_BOX, None, Group::Head),
            Item::EditPoints => s("Edit points", icon::BEZIER_CURVE, None, Group::Head),
            // `CROP`, not `IMAGE`: the rail's *Place image* button already wears `IMAGE`.
            Item::EditImage => s("Edit image", icon::CROP, None, Group::Head),
            Item::RetouchImage => s("Retouch picture…", icon::BANDAIDS, None, Group::Head),
            Item::OriginalSize => s("Original size", icon::NUMBER_SQUARE_ONE, None, Group::Head),
            Item::TraceImage => s("Trace image…", icon::TRACE, None, Group::Head),

            Item::Cut => s("Cut", icon::SCISSORS, Some("Ctrl+X"), Group::Clipboard),
            Item::Copy => s("Copy", icon::COPY, Some("Ctrl+C"), Group::Clipboard),
            Item::PasteHere => s("Paste", icon::CLIPBOARD, Some("Ctrl+V"), Group::Clipboard),
            Item::PasteInPlace => s("Paste in place", icon::CLIPBOARD, None, Group::Clipboard),
            Item::PasteToReplace => s("Paste to replace", icon::CLIPBOARD, None, Group::Clipboard),
            Item::CopyPasteAs => s("Copy/Paste as", icon::CLIPBOARD, None, Group::Clipboard),
            Item::ExportMenu => s("Export", icon::EXPORT, None, Group::Clipboard),
            Item::Duplicate => s("Duplicate", icon::COPY_SIMPLE, None, Group::Clipboard),
            // Both rows wear the same glyph: one clipboard read two ways.
            Item::CopyProperties => s(
                "Copy properties",
                icon::SLIDERS_HORIZONTAL,
                None,
                Group::Properties,
            ),
            Item::PasteProperties => s(
                "Paste properties",
                icon::SLIDERS_HORIZONTAL,
                None,
                Group::Properties,
            ),
            // Both wear the glyph a prototype's interactions wear everywhere.
            Item::CopyInteractions => s(
                "Copy interactions",
                icon::INTERACTION,
                None,
                Group::Properties,
            ),
            Item::PasteInteractions => s(
                "Paste interactions",
                icon::INTERACTION,
                None,
                Group::Properties,
            ),
            Item::Delete => Spec {
                danger: true,
                ..s("Delete", icon::TRASH, Some("Del"), Group::Clipboard)
            },

            Item::Group => s(
                "Group selection",
                icon::SELECTION_PLUS,
                None,
                Group::Structure,
            ),
            Item::FrameSelection => s("Frame selection", icon::FRAME, None, Group::Structure),
            Item::AddLayout => s("Add flex layout", icon::FLEX_LAYOUT, None, Group::Structure),
            // Component rows and chords (`shortcuts.md` §12); the filled hexagon
            // marks the main each of the first two makes.
            Item::CreateComponent => s(
                "Create component",
                icon::HEXAGON_FILL,
                None,
                Group::Structure,
            ),
            Item::DuplicateAsComponent => s(
                "Duplicate as component",
                icon::HEXAGON_FILL,
                None,
                Group::Structure,
            ),
            Item::SelectAllInstances => s(
                "Select all instances",
                icon::SELECTION_ALL,
                None,
                Group::Structure,
            ),
            Item::GoToMain => s(
                "Go to main component",
                icon::ARROW_UP_RIGHT,
                None,
                Group::Structure,
            ),
            Item::DetachInstance => s("Detach instance", icon::LINK_BREAK, None, Group::Structure),
            Item::MoveToPage => s("Move to page", icon::FILE, None, Group::Structure),
            // Labelled with the page's name by the list and the palette.
            Item::MoveTo(_) => s("Move to page", icon::FILE, None, Group::Pages),
            Item::Arrange => s("Arrange", icon::STACK, None, Group::Structure),
            Item::AlignMenu => s("Align", icon::ALIGN_LEFT, None, Group::Structure),
            Item::BooleanMenu => s("Boolean", icon::UNITE_SQUARE, None, Group::Structure),
            Item::AcceptKitUpdates => s(
                "Accept kit updates",
                icon::ARROW_CIRCLE_DOWN,
                None,
                Group::Structure,
            ),
            Item::MakeLocal => s("Make local…", icon::LINK_BREAK, None, Group::Structure),
            Item::ResetInstance => s(
                "Reset all",
                icon::ARROW_COUNTER_CLOCKWISE,
                None,
                Group::Structure,
            ),
            Item::PushToMain => s(
                "Push all to main",
                icon::PUSH_TO_MAIN,
                None,
                Group::Structure,
            ),
            // Renamed for its layer by `Row::label`; this is the label the table sees.
            Item::ResetChild => s(
                "Reset",
                icon::ARROW_COUNTER_CLOCKWISE,
                None,
                Group::Structure,
            ),
            // One row for both things the dot's tooltip can name (removed, reordered).
            Item::RestoreChildren => s(
                "Restore children",
                icon::ARROW_COUNTER_CLOCKWISE,
                None,
                Group::Structure,
            ),
            // Renamed for its property, as *Reset* is for its layer.
            Item::ResetProperty => s(
                "Reset property",
                icon::ARROW_COUNTER_CLOCKWISE,
                None,
                Group::Structure,
            ),
            Item::CombineAsVariants => s(
                "Combine as variants",
                icon::VARIANT_SET,
                None,
                Group::Structure,
            ),
            Item::AddVariant => s("Add variant", icon::PLUS, None, Group::Structure),
            Item::Ungroup => s("Ungroup", icon::SELECTION_SLASH, None, Group::Structure),
            Item::Mask => s("Use as mask", icon::MASK, None, Group::Structure),
            Item::EvenOdd => s("Even-odd fill", icon::EVEN_ODD, None, Group::Structure),
            Item::Boolean(op) => s(
                match op {
                    BoolOp::Union => "Union",
                    BoolOp::Subtract => "Subtract",
                    BoolOp::Intersect => "Intersect",
                    BoolOp::Exclude => "Exclude",
                },
                crate::ui::op_glyph(op),
                None,
                Group::Structure,
            ),
            Item::Flatten => s("Flatten", icon::STACK_SIMPLE, None, Group::Structure),
            // Deliberately unbound: a one-way conversion is not one keystroke away.
            Item::Divide => s("Divide", icon::DIVIDE, None, Group::Structure),
            // *Blend shapes*, since *Blend* already names the blend mode.
            Item::BlendShapes => s("Blend shapes…", icon::BLEND_SHAPES, None, Group::Structure),
            Item::ApplyBrush => s("Apply brush…", icon::BRUSH, None, Group::Structure),
            Item::EditBrush => s("Edit brush…", icon::BRUSH, None, Group::Structure),
            Item::BakeBrush => s("Bake brush", icon::BRUSH_BAKE, None, Group::Structure),
            Item::RemoveBrush => s("Remove brush", icon::BRUSH_SLASH, None, Group::Structure),
            Item::Warp => s("Warp…", icon::WARP, None, Group::Structure),
            Item::OutlineShape => s("Outline shape", icon::POLYGON, None, Group::Structure),
            Item::OutlineStroke => s("Outline stroke", icon::POLYGON, None, Group::Structure),
            Item::PixelFit => s("Pixel-fit", icon::PIXEL_FIT, None, Group::Structure),
            Item::JoinPaths => s("Join paths", icon::PLUGS_CONNECTED, None, Group::Structure),
            // A verb whose whole result is a kind wears that kind's picture (§8):
            // `POLYGON` for the two that make a `Path`, `TEXT_T` for the two that keep text.
            Item::OutlineText => s("Convert to path", icon::POLYGON, None, Group::Structure),
            Item::DetachTextPath => s("Detach from path", icon::LINK_BREAK, None, Group::Structure),
            // Named for the side a designer sees, not the direction mechanism.
            Item::FlipTextPath => s(
                "Flip to other side",
                icon::FLIP_VERTICAL,
                None,
                Group::Structure,
            ),

            Item::Restack(mv) => s(
                match mv {
                    build::ZMove::Front => "Bring to front",
                    build::ZMove::Forward => "Bring forward",
                    build::ZMove::Backward => "Send backward",
                    build::ZMove::Back => "Send to back",
                },
                // Arrow-to-a-bar for all the way, plain arrow for one step: no
                // picture is used twice, including against *Flatten*, which
                // co-occurs with the Order four.
                match mv {
                    build::ZMove::Front => icon::ARROW_LINE_UP,
                    build::ZMove::Forward => icon::ARROW_UP,
                    build::ZMove::Backward => icon::ARROW_DOWN,
                    build::ZMove::Back => icon::ARROW_LINE_DOWN,
                },
                None,
                Group::Order,
            ),

            Item::Flip(build::Axis::X) => s(
                "Flip horizontal",
                icon::FLIP_HORIZONTAL,
                None,
                Group::Transform,
            ),
            Item::Flip(_) => s("Flip vertical", icon::FLIP_VERTICAL, None, Group::Transform),
            // In State, the menu's one transform row now the flips are the inspector's.
            Item::ResetOrigin => s("Reset origin", icon::CROSSHAIR_SIMPLE, None, Group::State),

            // Labelled *Hide* and *Lock* here and renamed by `layer_menu` where the
            // state says otherwise — the spec is the default, not the truth.
            Item::ToggleHidden => s("Hide", icon::EYE_SLASH, None, Group::State),
            Item::ToggleLocked => s("Lock", icon::LOCK_SIMPLE, None, Group::State),
            Item::Rename => s("Rename", icon::CURSOR_TEXT, None, Group::State),
            Item::BatchRename => s("Batch rename…", icon::CURSOR_TEXT, None, Group::State),
            Item::CleanUp => s("Clean up…", icon::MAGIC_WAND, None, Group::State),
            Item::RemoveUnusedImages => s(
                "Remove unused pictures",
                icon::TRASH_ALL,
                None,
                Group::State,
            ),
            Item::FillContent => s("Fill with content…", icon::FILL_CONTENT, None, Group::Text),
            Item::FindText => s("Find in text…", icon::MAGNIFYING_GLASS, None, Group::State),
            Item::ReplaceText => s(
                "Replace text…",
                icon::SWAP,
                Some(crate::input::replace_chord()),
                Group::State,
            ),
            Item::Suggestion(_) => s("Use suggestion", icon::SWAP, None, Group::Head),
            Item::AddToDictionary => s("Add to dictionary", icon::PLUS, None, Group::Head),

            Item::ZoomSelection => s("Zoom to selection", icon::SELECTION, None, Group::Navigate),

            Item::CopyAsSvg => s("Copy as SVG", icon::FILE_SVG, None, Group::Export),
            Item::CopyAsCss => s("Copy as CSS", icon::BRACKETS_CURLY, None, Group::Export),
            // `FILE_IMAGE` is the Export panel's raster-format glyph.
            Item::CopyAsPng(2) => s("Copy as PNG 2×", icon::FILE_IMAGE, None, Group::Export),
            Item::CopyAsPng(_) => s("Copy as PNG", icon::FILE_IMAGE, None, Group::Export),
            // Beside *Frame selection*: it makes a layer out of the selection.
            Item::SliceSelection => s("Slice selection", icon::KNIFE, None, Group::Structure),
            Item::ExportAll => s("Export all", icon::EXPORT, None, Group::Export),
            Item::ExportFrames => s("Export all frames…", icon::EXPORT, None, Group::Export),
            Item::ExportFramesAllPages => s(
                "Export frames, all pages…",
                icon::EXPORT,
                None,
                Group::Export,
            ),
            Item::ExportFramesPdf => s(
                "Export frames as one PDF…",
                icon::EXPORT,
                None,
                Group::Export,
            ),

            Item::SelectAll => s("Select all", icon::SELECTION_ALL, None, Group::Clipboard),
            Item::ZoomFit => s("Zoom to fit", icon::ZOOM_FIT, None, Group::Navigate),
            Item::ViewSwitch(sw) => s(
                sw.label(),
                match sw {
                    ViewSwitch::Rulers => icon::RULER,
                    ViewSwitch::Guides => icon::LINE_VERTICAL,
                    ViewSwitch::GuideLock => icon::LOCK_SIMPLE,
                    ViewSwitch::Grid => icon::GRID_FOUR,
                    // The glyph the Layout grid card already draws for columns.
                    ViewSwitch::LayoutGrid => icon::COLUMNS,
                    ViewSwitch::Outline => icon::OUTLINE_VIEW,
                    ViewSwitch::PixelPreview => icon::PIXEL_PREVIEW,
                    ViewSwitch::PauseAnimations => icon::PAUSE,
                    ViewSwitch::Lasso => icon::LASSO,
                    ViewSwitch::AlignVisual => icon::VISUAL_CENTRE,
                    ViewSwitch::Combs => icon::COMB,
                    ViewSwitch::SizePreview => icon::SIZE_PREVIEW,
                    ViewSwitch::AskAssistant => icon::SPARKLE,
                    ViewSwitch::AssistantScope => icon::SCOPE_FRAME,
                    ViewSwitch::SizeBadge => icon::BOUNDING_BOX,
                    // The glyph an annotation wears everywhere.
                    ViewSwitch::Annotations => icon::NOTE,
                    ViewSwitch::PrototypeMode => icon::PROTOTYPE,
                    // Placeholders: no menu builds a row for these, and spelling
                    // them out makes a new switch a compile error here.
                    ViewSwitch::Layers
                    | ViewSwitch::History
                    | ViewSwitch::Minimap
                    | ViewSwitch::Toolbar
                    | ViewSwitch::StatusMessages
                    | ViewSwitch::Focus
                    | ViewSwitch::SnapShapes
                    | ViewSwitch::SnapGuides
                    | ViewSwitch::SnapGrid
                    | ViewSwitch::SnapBaselines
                    | ViewSwitch::Private => icon::SLIDERS_HORIZONTAL,
                },
                None,
                Group::View,
            ),

            Item::RenamePage => s("Rename", icon::CURSOR_TEXT, None, Group::Pages),
            Item::DuplicatePage => s("Duplicate page", icon::COPY_SIMPLE, None, Group::Pages),
            Item::PageDraft => s("Draft", icon::FILE, None, Group::Pages),
            Item::DeletePage => Spec {
                danger: true,
                ..s("Delete page", icon::TRASH, None, Group::Pages)
            },
            Item::NewPage => s("New page", icon::PLUS, None, Group::Pages),
            Item::StepPage(true) => s("Next page", icon::ARROW_DOWN, None, Group::Pages),
            Item::StepPage(false) => s("Previous page", icon::ARROW_UP, None, Group::Pages),
            // Labelled with the page's name by the palette.
            Item::GoToPage(_) => s("Go to page", icon::FILE, None, Group::Pages),
            Item::DeleteGuide => Spec {
                danger: true,
                ..s("Delete guide", icon::TRASH, Some("Del"), Group::Clipboard)
            },
            Item::ClearGuides => Spec {
                danger: true,
                ..s("Clear all guides", icon::TRASH_ALL, None, Group::Clipboard)
            },

            Item::RemoveMeshRow => s("Remove row", icon::ROWS, None, Group::Head),
            Item::RemoveMeshColumn => s("Remove column", icon::COLUMNS, None, Group::Head),
            // Head puts it above *Delete points* (§6.5): the point menu's own verb.
            Item::AddPointHere => s("Add point here", icon::PLUS, None, Group::Head),
            Item::DeletePoints => Spec {
                danger: true,
                ..s("Delete points", icon::TRASH, Some("Del"), Group::Clipboard)
            },
            // Under the delete row: the other verb that takes a path apart.
            Item::SplitAtPoint => s("Split at point", icon::SPLIT_POINT, None, Group::Clipboard),
            // Structure, not Clipboard: these change what the path is rather than removing part of it.
            Item::SetSmooth(true) => s("Make smooth", icon::NODE_SMOOTH, None, Group::Structure),
            Item::SetSmooth(false) => s("Make corner", icon::NODE_CORNER, None, Group::Structure),
            // Label and accelerator are painted at fixed anchors, so a longer label overlaps the chord.
            Item::ReverseSubpaths => s(
                "Reverse subpath",
                icon::ARROWS_CLOCKWISE,
                None,
                Group::Structure,
            ),
            Item::Join => s("Join", icon::PLUGS_CONNECTED, None, Group::Structure),

            Item::Undo => s("Undo", icon::ARROW_U_UP_LEFT, None, Group::History),
            Item::Redo => s("Redo", icon::ARROW_U_UP_RIGHT, None, Group::History),
            Item::Save => s("Save a version", icon::FLOPPY_DISK, None, Group::File),
            Item::NewDocument => s("New file", icon::PLUS, None, Group::File),
            Item::CloseDocument => s("Close tab", icon::X, None, Group::File),
            Item::NextTab => s(
                "Next tab",
                icon::BROWSERS,
                Some(crate::input::tab_step_chords()[0]),
                Group::File,
            ),
            Item::PreviousTab => s(
                "Previous tab",
                icon::BROWSERS,
                Some(crate::input::tab_step_chords()[1]),
                Group::File,
            ),
            Item::ReopenTab => s(
                "Reopen closed tab",
                icon::ARROW_COUNTER_CLOCKWISE,
                Some("Ctrl+Shift+T"),
                Group::File,
            ),
            Item::Library => s("Go to the library", icon::SQUARES_FOUR, None, Group::File),
            Item::Settings => s("Settings", icon::SLIDERS, None, Group::File),
            Item::ExportCode(t) => s(
                match t {
                    mastik_export::code::Target::Html => "Export as HTML…",
                    mastik_export::code::Target::React => "Export as React…",
                    mastik_export::code::Target::Vue => "Export as Vue…",
                },
                icon::BRACKETS_CURLY,
                None,
                Group::Export,
            ),
            Item::ExportEditable(f) => s(f.label(), icon::EXPORT, None, Group::Export),
            Item::ExportPrototype => s("Export prototype…", icon::EXPORT, None, Group::Export),
            Item::ExportFlowMap => s("Export flow map…", icon::EXPORT, None, Group::Export),
            Item::Tool(tool) => {
                let (label, glyph) = match tool {
                    Tool::Select => ("Tool: Select", icon::CURSOR),
                    Tool::Hand => ("Tool: Hand", icon::HAND),
                    Tool::Scale => ("Tool: Scale", icon::RESIZE),
                    Tool::ShapeBuilder => ("Tool: Shape builder", icon::SHAPE_BUILDER),
                    // No letter: C is held for comments.
                    Tool::Knife => ("Tool: Knife", icon::KNIFE_CUT),
                    Tool::Frame => ("Tool: Frame", icon::FRAME),
                    Tool::Slice => ("Tool: Slice", icon::KNIFE),
                    Tool::Rect => ("Tool: Rectangle", icon::SQUARE),
                    Tool::Ellipse => ("Tool: Ellipse", icon::CIRCLE),
                    Tool::Polygon => ("Tool: Polygon", icon::TRIANGLE),
                    Tool::Star => ("Tool: Star", icon::STAR),
                    Tool::Line => ("Tool: Line", icon::LINE_SEGMENT),
                    Tool::Spiral => ("Tool: Spiral", icon::SPIRAL),
                    Tool::Arc => ("Tool: Arc", icon::ARC),
                    Tool::Chart => ("Insert chart", icon::CHART),
                    Tool::Pen => ("Tool: Pen", icon::PEN_NIB),
                    Tool::Pencil => ("Tool: Pencil", icon::PENCIL_SIMPLE),
                    Tool::Node => ("Tool: Edit points", icon::BEZIER_CURVE),
                    Tool::Text => ("Tool: Text", icon::TEXT_T),
                    Tool::Eyedropper => ("Tool: Eyedropper", icon::EYEDROPPER),
                    // Neither has a letter; [`Self::PlaceImage`] is the image tool's
                    // door and image editing needs a subject.
                    Tool::Image | Tool::ImageEdit => ("Tool: Image", icon::IMAGE),
                };
                s(label, glyph, None, Group::Tools)
            }
            Item::PlaceImage => s("Place image…", icon::IMAGE, None, Group::Tools),
            Item::ZoomIn => s(
                "Zoom in",
                icon::MAGNIFYING_GLASS_PLUS,
                None,
                Group::Navigate,
            ),
            Item::ZoomOut => s(
                "Zoom out",
                icon::MAGNIFYING_GLASS_MINUS,
                None,
                Group::Navigate,
            ),
            Item::ZoomReset => s(
                "Zoom to 100%",
                icon::NUMBER_SQUARE_ONE,
                None,
                Group::Navigate,
            ),
            Item::Align(axis, edge) => {
                use build::{Axis, Edge};
                let (label, glyph) = match (axis, edge) {
                    (Axis::X, Edge::Min) => ("Align left", icon::ALIGN_LEFT),
                    (Axis::X, Edge::Mid) => {
                        ("Align horizontal centres", icon::ALIGN_CENTER_HORIZONTAL)
                    }
                    (Axis::X, Edge::Max) => ("Align right", icon::ALIGN_RIGHT),
                    (Axis::Y, Edge::Min) => ("Align top", icon::ALIGN_TOP),
                    (Axis::Y, Edge::Mid) => ("Align vertical centres", icon::ALIGN_CENTER_VERTICAL),
                    (Axis::Y, Edge::Max) => ("Align bottom", icon::ALIGN_BOTTOM),
                };
                s(label, glyph, None, Group::Transform)
            }
            Item::Distribute(build::Axis::X) => s(
                "Distribute horizontally",
                icon::DISTRIBUTE_H,
                None,
                Group::Transform,
            ),
            Item::Distribute(_) => s(
                "Distribute vertically",
                icon::DISTRIBUTE_V,
                None,
                Group::Transform,
            ),
            Item::TidyUp => s("Tidy up", icon::TIDY_UP, None, Group::Transform),
            Item::InsertPicker => s("Insert", icon::HEXAGON, None, Group::Kits),
            Item::AssetsBrowser => s("Assets…", icon::ASSETS, None, Group::Kits),
            Item::Assistant => s("Assistant", icon::SPARKLE, None, Group::Panels),
            Item::AskAssistant => s("Ask the assistant", icon::SPARKLE, None, Group::Assistant),
            Item::ScopeAssistant => s(
                "Scope the assistant here",
                icon::SCOPE_FRAME,
                None,
                Group::Assistant,
            ),
            Item::Credits => s("Credits…", icon::QUOTES, None, Group::File),
            Item::VariablesBrowser => s("Styles and variables", icon::SWATCHES, None, Group::Kits),
            Item::ImportTokens => s("Import tokens…", icon::IMPORT, None, Group::Kits),
            Item::ExportTokens => s("Export tokens…", icon::EXPORT, None, Group::Kits),
            Item::UnlinkTokens => s("Unlink tokens file", icon::LINK_BREAK, None, Group::Kits),
            Item::PublishKit => s("Publish kit…", icon::UPLOAD_SIMPLE, None, Group::Kits),
            Item::MakeKit => s("Make this a kit", icon::PACKAGE, None, Group::Kits),
            Item::KitsUsed => s("Kits used…", icon::PACKAGE, None, Group::Kits),
            Item::IconPack => s("Show in Icons tab", icon::ASSETS, None, Group::Kits),
            Item::StopSharingKit => s("Stop sharing as kit…", icon::PACKAGE, None, Group::Kits),
            Item::ShowInLibrary => s("Show in library", icon::FOLDER_OPEN, None, Group::File),
            Item::VersionHistory => s(
                "Version history…",
                icon::CLOCK_COUNTER_CLOCKWISE,
                None,
                Group::File,
            ),
            Item::CompareVersion => s("Compare with version…", icon::GIT_DIFF, None, Group::File),
            Item::SaveNamedVersion => {
                s("Save named version…", icon::FLOPPY_DISK, None, Group::File)
            }
            Item::ColourReview => s("Colour review…", icon::PALETTE, None, Group::View),
            Item::SystemHealth => s("System health…", icon::PULSE, None, Group::View),
            Item::RotateQuarter(false) => s(
                "Rotate 90° counter-clockwise",
                icon::ROTATE_LEFT,
                None,
                Group::Transform,
            ),
            Item::RotateQuarter(true) => s(
                "Rotate 90° clockwise",
                icon::ROTATE_RIGHT,
                None,
                Group::Transform,
            ),
            // Unbound: every free Ctrl+Alt chord is AltGr on some layout.
            Item::TransformAgain => s(
                "Transform again",
                icon::TRANSFORM_AGAIN,
                None,
                Group::Transform,
            ),
            Item::Repeat(way) => s(
                match way {
                    Way::Around => "Repeat around origin…",
                    Way::Line => "Repeat in a line…",
                    Way::Grid => "Repeat in a grid…",
                },
                crate::cards::repeat::way_glyph(way),
                None,
                Group::Transform,
            ),
            Item::SelectSame(same) => {
                use crate::input::Same;
                let label = match same {
                    Same::Fill => "Select same fill",
                    Same::Stroke => "Select same stroke",
                    Same::Font => "Select same font",
                    Same::Effect => "Select same effects",
                };
                s(label, icon::SCAN, None, Group::Clipboard)
            }
            Item::SelectMatching => s("Select matching layers", icon::SCAN, None, Group::Clipboard),
            Item::SelectInverse => s("Select inverse", icon::SELECTION, None, Group::Clipboard),
            Item::TextChord(chord) => {
                use crate::input::TextChord;
                use mastik_core::TextAlign;
                // The chords read in code carry their spelling here: the
                // Alt+arrows answer with Shift either way, and centre comes off
                // the release.
                let (label, glyph, accel) = match chord {
                    TextChord::Bold => ("Bold", icon::TEXT_BOLD, None),
                    TextChord::Italic => ("Italic", icon::TEXT_ITALIC, None),
                    TextChord::Underline => ("Underline", icon::TEXT_UNDERLINE, None),
                    TextChord::Size(n) if n > 0 => ("Larger text", icon::TEXT_SIZE, None),
                    TextChord::Size(_) => ("Smaller text", icon::TEXT_SIZE, None),
                    TextChord::Tracking(n) if n > 0 => (
                        "Wider letter spacing",
                        icon::ARROWS_HORIZONTAL,
                        Some("Alt+→"),
                    ),
                    TextChord::Tracking(_) => (
                        "Tighter letter spacing",
                        icon::ARROWS_HORIZONTAL,
                        Some("Alt+←"),
                    ),
                    TextChord::Leading(n) if n > 0 => {
                        ("Taller line height", icon::ARROWS_VERTICAL, Some("Alt+↑"))
                    }
                    TextChord::Leading(_) => {
                        ("Shorter line height", icon::ARROWS_VERTICAL, Some("Alt+↓"))
                    }
                    TextChord::Align(TextAlign::Center) => {
                        ("Centre text", icon::TEXT_ALIGN_CENTER, None)
                    }
                    TextChord::Align(TextAlign::End | TextAlign::Right) => {
                        ("Align text right", icon::TEXT_ALIGN_RIGHT, None)
                    }
                    TextChord::Align(TextAlign::Justify) => {
                        ("Justify text", icon::TEXT_ALIGN_JUSTIFY, None)
                    }
                    TextChord::Align(TextAlign::Start | TextAlign::Left) => {
                        ("Align text left", icon::TEXT_ALIGN_LEFT, None)
                    }
                };
                s(label, glyph, accel, Group::Text)
            }
            // Renamed for its card by the palette; this is the label the table sees.
            Item::ShowCard(_) => s("Show card", icon::SLIDERS_HORIZONTAL, None, Group::Panels),
            Item::Palette => s("Command palette", icon::MAGNIFYING_GLASS, None, Group::File),
            Item::GoToDocument => s("Go to document…", icon::FILES, None, Group::File),
            Item::Cheatsheet => s(
                "Keyboard shortcuts",
                icon::LIST,
                Some(crate::input::cheatsheet_chord_spelled()),
                Group::File,
            ),
            Item::Present => s("Present mode", icon::PLAY, None, Group::View),
            Item::Play => s("Play prototype", icon::PLAY, None, Group::View),
            Item::CheckContrast => s("Check contrast", icon::CIRCLE_HALF, None, Group::View),
            Item::SimulateVision => s("Simulate vision", icon::EYE, None, Group::View),
            Item::Navigate => s("Pick layers", icon::LEAP_LABEL, None, Group::Tools),
            Item::CommandBar => s("Command bar", icon::TERMINAL_WINDOW, None, Group::Tools),
            Item::Scripts => s("Scripts…", icon::FILE_CODE, None, Group::Tools),
            Item::DataTables => s("Data tables…", icon::TABLE, None, Group::Tools),
            Item::RunScript(_) => s("Run script", icon::FILE_CODE, None, Group::Tools),
        }
    }

    /// The chord's second spelling, where `docs/shortcuts.md` binds two — the
    /// cheatsheet shows both, joined by "or". The table's second chord for the
    /// row's action, except where the second is read in code.
    pub fn alt_accel(self) -> Option<&'static str> {
        match self {
            // `F2` renames with Shift either way; Backspace deletes under any modifier.
            Item::Rename => Some("F2"),
            Item::Delete => Some("Backspace"),
            _ => self
                .action()
                .and_then(|action| crate::input::chords(action).nth(1)),
        }
    }

    /// *Insert chart*'s aliases that name a kind of their own, so the palette arms
    /// the tool on that kind. *Lollipop* and *dumbbell* are column options, not
    /// kinds, and only find the row.
    pub const CHART_KIND_WORDS: [(&'static str, ChartKind); 4] = [
        ("waterfall", ChartKind::Waterfall),
        ("bridge", ChartKind::Waterfall),
        ("radar", ChartKind::Radar),
        ("spider", ChartKind::Radar),
    ];

    /// Other words the palette finds this row by, beyond its label. A word in
    /// `CHART_KIND_WORDS` also picks its kind when *Insert chart* runs.
    pub fn aliases(self) -> &'static [&'static str] {
        match self {
            Item::CopyAsSvg => &["svg", "vector"],
            Item::CopyAsCss => &["css", "style", "code"],
            Item::CopyAsPng(_) => &["png", "bitmap", "raster", "image"],
            Item::SliceSelection => &["slice", "export", "region", "crop"],
            Item::ExportFrames | Item::ExportFramesAllPages => &["artboards", "png", "export"],
            Item::ExportFramesPdf => &["artboards", "pdf", "pages", "deck", "export"],
            Item::ExportCode(_) => &["code", "html", "react", "vue", "zip"],
            Item::ExportEditable(f) => f.aliases(),
            Item::ExportPrototype => &["html", "prototype", "player", "share", "web"],
            Item::ExportFlowMap => &["pdf", "flows", "sign-off", "review", "interactions"],
            Item::ToggleHidden => &["hide", "show", "visibility"],
            Item::ToggleLocked => &["lock", "unlock"],
            Item::Delete => &["remove"],
            Item::Tool(Tool::Chart) => &[
                "chart",
                "graph",
                "plot",
                "waterfall",
                "bridge",
                "lollipop",
                "dumbbell",
                "radar",
                "spider",
            ],
            Item::Library => &["open", "files", "dashboard", "home"],
            Item::GoToDocument => &["open", "switch", "file", "recent"],
            Item::NextTab | Item::PreviousTab => &["switch", "document", "file"],
            Item::ReopenTab => &["restore", "undo close", "document", "file"],
            Item::Settings => &["preferences", "options"],
            Item::Save => &["version", "pin"],
            Item::CreateComponent => &["main", "symbol"],
            Item::InsertPicker => &["component", "kit"],
            Item::AssetsBrowser => &["icons", "photos", "stock", "images", "unsplash"],
            Item::Assistant | Item::AskAssistant => &["ai", "agent", "chat", "claude", "codex"],
            Item::ScopeAssistant => &["ai", "agent", "focus", "screen", "artboard"],
            Item::Credits => &["attribution", "licence", "license", "photographer"],
            Item::VariablesBrowser => &["tokens", "colours", "colors"],
            Item::ImportTokens | Item::ExportTokens => {
                &["tokens", "dtcg", "json", "variables", "design tokens"]
            }
            Item::UnlinkTokens => &["tokens", "dtcg", "json", "link"],
            Item::Boolean(_) | Item::Flatten => &["boolean", "combine"],
            Item::Divide => &["boolean", "split", "cut", "pieces"],
            Item::BlendShapes => &["morph", "tween", "steps", "interpolate"],
            Item::ApplyBrush => &["art brush", "scatter brush", "along a path", "bend"],
            Item::EditBrush => &["brush options", "live brush"],
            Item::BakeBrush => &["expand brush", "brush to paths"],
            Item::RemoveBrush => &["unlink brush", "clear brush"],
            Item::Warp => &[
                "distort",
                "envelope",
                "arc",
                "flag",
                "bulge",
                "wave",
                "rise",
                "squeeze",
                "fisheye",
                "twist",
                "bend",
                "perspective",
            ],
            Item::TraceImage => &["vectorize", "vectorise", "bitmap", "raster", "autotrace"],
            Item::RetouchImage => &["heal", "spot", "clone", "stamp", "blemish", "remove"],
            Item::TransformAgain => &["repeat", "again", "redo", "step"],
            Item::Repeat(Way::Around) => {
                &["radial", "rotate", "copies", "ring", "circular", "array"]
            }
            Item::Repeat(Way::Line) => &["step", "copies", "row", "column", "array", "duplicate"],
            Item::Repeat(Way::Grid) => &["tile", "copies", "rows", "columns", "array", "matrix"],
            Item::Restack(_) => &["order", "arrange", "z"],
            Item::Cheatsheet => &["shortcuts", "keys", "keymap", "help"],
            Item::Present => &["play", "slideshow", "presentation", "fullscreen"],
            Item::Play => &["prototype", "preview", "run", "interactions", "flow"],
            Item::CheckContrast => &["accessibility", "a11y", "wcag", "apca", "legibility"],
            Item::Navigate => &[
                "navigate", "keyboard", "tree", "labels", "leap", "hints", "select",
            ],
            Item::CommandBar => &["command mode", "cli", "expression", "calculator", "luau"],
            Item::Scripts => &["script", "luau", "lua", "code", "automate", "macro", "run"],
            Item::DataTables => &["tables", "data", "content"],
            Item::RunScript(_) => &["script", "run"],
            // The old name's words stay, so muscle memory still finds it.
            Item::SimulateVision => &[
                "accessibility",
                "a11y",
                "colour blind",
                "color blind",
                "colour blindness",
                "colour vision",
                "blur",
                "contrast loss",
                "ghosting",
                "yellowing",
                "daltonism",
                "protanopia",
                "deuteranopia",
                "tritanopia",
            ],
            Item::BatchRename => &["find", "replace", "number", "bulk"],
            Item::CleanUp => &["tidy", "unused", "hidden", "empty"],
            Item::RemoveUnusedImages => &["purge", "images", "photos", "size", "weight"],
            Item::FillContent => &[
                "lorem",
                "placeholder",
                "fake",
                "sample",
                "dummy",
                "names",
                "data",
            ],
            Item::FindText => &["search", "text", "copy"],
            Item::ReplaceText => &["find", "search", "text", "copy", "substitute"],
            Item::NewPage | Item::GoToPage(_) | Item::StepPage(_) => &["page", "canvas"],
            Item::MoveTo(_) => &["page", "send"],
            Item::ViewSwitch(ViewSwitch::Focus) => &["zen"],
            Item::ZoomFit => &["fit", "all"],
            Item::SelectSame(_) => &["matching", "similar", "colour", "color", "family"],
            Item::SelectMatching => &["same", "copies", "repeated", "similar", "multi-edit"],
            Item::SelectInverse => &["invert", "others", "rest"],
            Item::CompareVersion => &["diff", "changes", "history", "before"],
            Item::SystemHealth => &[
                "design system",
                "tokens",
                "coverage",
                "unused",
                "detached",
                "audit",
            ],
            Item::ColourReview => &[
                "color",
                "palette",
                "merge",
                "duplicate",
                "near",
                "similar",
                "tidy",
                "clean",
            ],
            Item::TextChord(_) => &["text", "type"],
            Item::Tool(Tool::Rect) => &["square", "box"],
            Item::Tool(Tool::Node) => &["node", "direct"],
            _ => &[],
        }
    }

    /// The keymap's own verb for this row, where it has one: what its chord
    /// resolves to. [`MastikApp::perform_menu_item`] dispatches it for every row
    /// whose run is its chord; the rest have their own arms there, some
    /// door-dependent (*Paste here*).
    /// The cheatsheet's test holds every chord on the sheet to this.
    pub fn action(self) -> Option<crate::input::Action> {
        use crate::input::Action;
        Some(match self {
            Item::Cut => Action::Cut,
            Item::Copy => Action::Copy,
            Item::PasteHere => Action::Paste,
            Item::PasteInPlace => Action::PasteInPlace,
            Item::PasteToReplace => Action::PasteToReplace,
            Item::CopyProperties => Action::CopyProperties,
            Item::PasteProperties => Action::PasteProperties,
            Item::Duplicate => Action::Duplicate,
            Item::Delete => Action::Delete,
            Item::SelectAll => Action::SelectAll,
            Item::Group => Action::Group,
            Item::Ungroup => Action::Ungroup,
            Item::FrameSelection => Action::FrameSelection,
            Item::AddLayout => Action::AddLayout,
            Item::CreateComponent => Action::CreateComponent,
            Item::DetachInstance => Action::DetachInstance,
            Item::Mask => Action::Mask,
            Item::Boolean(op) => Action::Boolean(op),
            Item::Flatten => Action::Flatten,
            Item::ReverseSubpaths => Action::ReverseSubpaths,
            Item::Restack(mv) => Action::Restack(mv),
            Item::Flip(axis) => Action::Flip(axis),
            Item::ToggleHidden => Action::ToggleHidden,
            Item::ToggleLocked => Action::ToggleLocked,
            Item::Rename => Action::Rename,
            Item::BatchRename => Action::BatchRename,
            Item::CleanUp => Action::CleanUp,
            Item::RemoveUnusedImages => Action::RemoveUnusedImages,
            Item::FillContent => Action::FillContent,
            Item::FindText => Action::FindText { replace: false },
            Item::ReplaceText => Action::FindText { replace: true },
            Item::Undo => Action::Undo,
            Item::Redo => Action::Redo,
            Item::Save => Action::Save,
            Item::NewDocument => Action::NewDocument,
            Item::CloseDocument => Action::CloseDocument,
            Item::NextTab => Action::Tab(crate::tabs::TabKey::Step(1)),
            Item::PreviousTab => Action::Tab(crate::tabs::TabKey::Step(-1)),
            Item::ReopenTab => Action::Tab(crate::tabs::TabKey::Reopen),
            Item::Library => Action::Open,
            Item::Settings => Action::OpenSettings,
            Item::ExportCode(t) => Action::ExportCode(t),
            Item::ExportEditable(f) => Action::ExportEditable(f),
            Item::ExportPrototype => Action::ExportPrototype,
            Item::ExportFlowMap => Action::ExportFlowMap,
            Item::Tool(tool) => Action::ChooseTool(tool),
            Item::PlaceImage => Action::PlaceImage,
            Item::ZoomIn => Action::ZoomIn,
            Item::ZoomOut => Action::ZoomOut,
            Item::ZoomReset => Action::ZoomReset,
            Item::Align(axis, edge) => Action::Align(axis, edge),
            Item::Distribute(axis) => Action::Distribute(axis),
            Item::TidyUp => Action::TidyUp,
            Item::InsertPicker => Action::InsertPicker,
            Item::AssetsBrowser => Action::AssetsBrowser,
            Item::Assistant => Action::Assistant,
            Item::AskAssistant => Action::AskAssistant,
            Item::ScopeAssistant => Action::ScopeAssistant,
            Item::Credits => Action::Credits,
            Item::VariablesBrowser => Action::VariablesBrowser,
            Item::ImportTokens => Action::ImportTokens,
            Item::ExportTokens => Action::ExportTokens,
            Item::UnlinkTokens => Action::UnlinkTokens,
            Item::PublishKit => Action::PublishKit,
            Item::MakeKit => Action::MakeKit,
            Item::KitsUsed => Action::KitsUsed,
            Item::IconPack => Action::IconPack,
            Item::StopSharingKit => Action::StopSharingKit,
            Item::ShowInLibrary => Action::ShowInLibrary,
            Item::VersionHistory => Action::VersionHistory,
            Item::CompareVersion => Action::CompareVersion,
            Item::SaveNamedVersion => Action::SaveNamedVersion,
            Item::ColourReview => Action::ColourReview,
            Item::SystemHealth => Action::SystemHealth,
            Item::RotateQuarter(clockwise) => Action::RotateQuarter(clockwise),
            Item::TransformAgain => Action::TransformAgain,
            Item::Repeat(way) => Action::Repeat(way),
            Item::SelectSame(same) => Action::SelectSame(same),
            Item::SelectMatching => Action::SelectMatching,
            Item::SelectInverse => Action::SelectInverse,
            Item::TextChord(chord) => Action::TextStyle(chord),
            Item::Palette => Action::Palette,
            Item::Cheatsheet => Action::Cheatsheet,
            Item::Present => Action::Present,
            Item::Play => Action::Play,
            Item::CheckContrast => Action::CheckContrast,
            Item::SimulateVision => Action::SimulateVision,
            Item::Navigate => Action::Navigate,
            Item::CommandBar => Action::CommandBar,
            Item::Scripts => Action::OpenScripts,
            Item::DataTables => Action::OpenDataTables,
            Item::RunScript(i) => Action::RunScript(i),
            Item::ViewSwitch(sw) => Action::ToggleView(sw),
            Item::ZoomFit => Action::ZoomFit,
            Item::ZoomSelection => Action::ZoomSelection,
            Item::ExportAll => Action::ExportAll,
            Item::StepPage(next) => Action::StepPage(next),
            _ => return None,
        })
    }

    /// The name and glyph of the undo step `action` makes when it edits: its row's,
    /// for an action a row stands for, and the keymap's own name for the chords no
    /// row carries. `None` where the action names its own step or makes none.
    pub fn step_name(action: crate::input::Action) -> Option<(&'static str, &'static str)> {
        use crate::input::Action;
        let item = match action {
            Action::Paste | Action::PasteRelease => Item::PasteHere,
            Action::PasteInPlace => Item::PasteInPlace,
            Action::PasteToReplace => Item::PasteToReplace,
            Action::PasteProperties => Item::PasteProperties,
            Action::Cut => Item::Cut,
            Action::Duplicate => Item::Duplicate,
            Action::Delete => Item::Delete,
            Action::Group => Item::Group,
            Action::Ungroup => Item::Ungroup,
            Action::FrameSelection => Item::FrameSelection,
            Action::AddLayout => Item::AddLayout,
            Action::CreateComponent => Item::CreateComponent,
            Action::DetachInstance => Item::DetachInstance,
            Action::Mask => Item::Mask,
            Action::Boolean(op) => Item::Boolean(op),
            Action::Flatten => Item::Flatten,
            Action::ReverseSubpaths => Item::ReverseSubpaths,
            Action::Restack(mv) => Item::Restack(mv),
            Action::Flip(axis) => Item::Flip(axis),
            Action::ToggleHidden => Item::ToggleHidden,
            Action::ToggleLocked => Item::ToggleLocked,
            Action::Align(axis, edge) => Item::Align(axis, edge),
            Action::Distribute(axis) => Item::Distribute(axis),
            Action::TidyUp => Item::TidyUp,
            Action::RotateQuarter(clockwise) => Item::RotateQuarter(clockwise),
            Action::TransformAgain => Item::TransformAgain,
            Action::TextStyle(chord) => Item::TextChord(chord),
            Action::Nudge(_) => return Some(("Nudge", icon::ARROWS_OUT_CARDINAL)),
            Action::SizeStep(_) => return Some(("Resize", icon::ARROWS_OUT)),
            Action::OpacityDigit(_) => return Some(("Opacity", icon::CHECKERBOARD)),
            _ => return None,
        };
        let spec = item.spec();
        Some((spec.label, spec.glyph))
    }
}

#[cfg(test)]
mod view_switch_registry_tests {
    //! No `ViewSwitch` borrows another's chord or another's state. Plain backticks
    //! throughout: this is a `#[cfg(test)]` module `cargo doc` cannot see.

    use super::*;

    /// Every switch's chord is its own table chord and no two are the same; a
    /// chordless switch must stay expressible, or the next one gets a borrowed chord.
    ///
    /// flip: passing `Some("Ctrl+'")` for every switch in `Item::spec` → fails at
    /// the spec's "spelled by hand and by the table" for *Show rulers*.
    #[test]
    fn no_two_view_switches_wear_one_chord() {
        let own = |sw| crate::input::accel(crate::input::Action::ToggleView(sw));
        let mut seen: Vec<(&str, ViewSwitch)> = Vec::new();
        for sw in ViewSwitch::ALL {
            let from_registry = Item::ViewSwitch(sw).spec().accel;
            assert_eq!(
                from_registry,
                own(sw),
                "{} took its chord from somewhere other than the switch",
                sw.label()
            );
            let Some(accel) = own(sw) else { continue };
            if let Some((_, other)) = seen.iter().find(|(a, _)| *a == accel) {
                panic!(
                    "{} and {} both answer to {accel}",
                    sw.label(),
                    other.label()
                );
            }
            seen.push((accel, sw));
        }
        assert!(
            ViewSwitch::ALL.iter().any(|&sw| own(sw).is_none()),
            "a chordless switch must stay expressible"
        );
    }

    /// Every switch is on exactly one of the View menu's three groups and
    /// `SNAP_MENU`, but the four the assertion exempts (`Lasso`, `AlignVisual`,
    /// `Combs`, `PrototypeMode`), which are on none.
    /// Membership, not cardinality: a length sum passes for two arrays that both
    /// hold `Grid` and neither holds `Focus`.
    ///
    /// flip: dropping `Focus` from `VIEW_MODES` → fails naming "Focus mode" on 0 menus.
    #[test]
    fn every_view_switch_is_on_exactly_one_menu() {
        for sw in ViewSwitch::ALL {
            let on = [
                &ViewSwitch::VIEW_CANVAS[..],
                &ViewSwitch::VIEW_MODES,
                &ViewSwitch::VIEW_PANELS,
                &ViewSwitch::SNAP_MENU,
            ]
            .iter()
            .filter(|menu| menu.contains(&sw))
            .count();
            assert_eq!(
                on,
                usize::from(!matches!(
                    sw,
                    ViewSwitch::Lasso
                        | ViewSwitch::AlignVisual
                        | ViewSwitch::Combs
                        | ViewSwitch::PrototypeMode
                )),
                "{} is on {on} of the View menu's groups and the Snap menu",
                sw.label()
            );
        }
    }

    /// `ViewState` answers for the switches it holds (the ones `view_rows` and
    /// `guide_menu` build rows for) and for nothing else; the set is named, not counted.
    ///
    /// flip: restoring a wildcard in `ViewState::get` → fails on `Layers`, which
    /// comes back `Some(true)`.
    #[test]
    fn view_state_answers_only_for_the_switches_it_holds() {
        let st = ViewState {
            rulers: false,
            guides: false,
            guide_lock: false,
            grid: true,
            layout_grid: false,
            outline: false,
            pixel_preview: false,
            pause_animations: false,
        };
        let answered: Vec<&str> = ViewSwitch::ALL
            .iter()
            .filter(|sw| st.get(**sw).is_some())
            .map(|sw| sw.label())
            .collect();
        assert_eq!(
            answered,
            vec![
                "Show rulers",
                "Show guides",
                "Lock guides",
                "Show grid",
                "Show layout grid",
                "Outline mode",
                "Pixel preview",
                "Pause animations"
            ],
            "the struct's fields and the switches it answers for are not the same set"
        );
        assert_eq!(st.get(ViewSwitch::Grid), Some(true));
        assert_eq!(
            st.get(ViewSwitch::LayoutGrid),
            Some(false),
            "and the fifth field is read rather than defaulted — `Some(true)` here \
             would be the grid's state answering for its neighbour, which is the \
             wildcard this test exists to keep out"
        );
        assert_eq!(st.get(ViewSwitch::Layers), None);
    }
}

#[cfg(test)]
mod accel_spelling_tests {
    //! The registry's chord spellings, pinned to the strings the rows showed when
    //! each was written by hand. Plain backticks: `cargo doc` cannot see this.

    use super::*;
    use crate::input::TextChord;
    use mastik_core::TextAlign;

    /// Every row's accelerator and second chord, as Windows and Linux spell them:
    /// the table's spellings are byte-identical to the hand-kept strings they
    /// replaced, and an `Item::ALL` row missing here shows no chord.
    ///
    /// flip: spelling `Mods::ALT_SHIFT` as `Shift` before `Alt` in
    /// `Binding::spelled` → fails at "Distribute horizontally".
    #[test]
    fn every_accelerator_is_spelled_as_it_was_by_hand() {
        use build::{Axis, Edge, ZMove};
        let fixture: Vec<(Item, &str, Option<&str>)> = vec![
            (Item::Cut, "Ctrl+X", None),
            (Item::Copy, "Ctrl+C", None),
            (Item::PasteHere, "Ctrl+V", None),
            (Item::PasteInPlace, "Ctrl+Shift+V", None),
            (Item::Duplicate, "Ctrl+D", None),
            (Item::CopyProperties, "Ctrl+Alt+C", None),
            (Item::PasteProperties, "Ctrl+Alt+V", None),
            (Item::Delete, "Del", Some("Backspace")),
            (Item::Group, "Ctrl+G", None),
            (Item::FrameSelection, "Ctrl+Alt+G", None),
            (Item::AddLayout, "Shift+A", None),
            (Item::CreateComponent, "Ctrl+Alt+K", None),
            (Item::DetachInstance, "Ctrl+Alt+B", None),
            (Item::Ungroup, "Ctrl+Shift+G", None),
            (Item::Mask, "Ctrl+Alt+M", None),
            (Item::Boolean(BoolOp::Union), "Ctrl+Alt+U", None),
            (Item::Boolean(BoolOp::Subtract), "Ctrl+Alt+S", None),
            (Item::Boolean(BoolOp::Intersect), "Ctrl+Alt+I", None),
            (Item::Boolean(BoolOp::Exclude), "Ctrl+Alt+X", None),
            (Item::Flatten, "Ctrl+E", None),
            (Item::Restack(ZMove::Front), "Ctrl+Shift+]", None),
            (Item::Restack(ZMove::Forward), "Ctrl+]", None),
            (Item::Restack(ZMove::Backward), "Ctrl+[", None),
            (Item::Restack(ZMove::Back), "Ctrl+Shift+[", None),
            (Item::Flip(Axis::X), "Shift+H", None),
            (Item::Flip(Axis::Y), "Shift+V", None),
            (Item::ToggleHidden, "Ctrl+Shift+H", None),
            (Item::ToggleLocked, "Ctrl+Shift+L", None),
            (Item::Rename, "Ctrl+R", Some("F2")),
            (Item::BatchRename, "Ctrl+Shift+R", None),
            (Item::FindText, "Ctrl+F", None),
            (Item::ZoomSelection, "Shift+2", Some("Ctrl+2")),
            (Item::ExportAll, "Ctrl+Alt+E", None),
            (Item::SelectAll, "Ctrl+A", None),
            (Item::ZoomFit, "Ctrl+1", Some("Shift+1")),
            (Item::ViewSwitch(ViewSwitch::Rulers), "Shift+R", None),
            (Item::ViewSwitch(ViewSwitch::Guides), "Ctrl+;", None),
            (Item::ViewSwitch(ViewSwitch::GuideLock), "Ctrl+Alt+;", None),
            (
                Item::ViewSwitch(ViewSwitch::PixelPreview),
                "Ctrl+Alt+Y",
                None,
            ),
            (Item::ViewSwitch(ViewSwitch::Grid), "Ctrl+'", None),
            (Item::ViewSwitch(ViewSwitch::Layers), "Ctrl+Alt+\\", None),
            (Item::ViewSwitch(ViewSwitch::Minimap), "Ctrl+Shift+M", None),
            (
                Item::ViewSwitch(ViewSwitch::SizePreview),
                "Ctrl+Shift+Y",
                None,
            ),
            (Item::ViewSwitch(ViewSwitch::Toolbar), "Ctrl+Shift+\\", None),
            (Item::ViewSwitch(ViewSwitch::Focus), "Ctrl+\\", None),
            (Item::ViewSwitch(ViewSwitch::SnapShapes), "Ctrl+U", None),
            (
                Item::ViewSwitch(ViewSwitch::SnapGuides),
                "Ctrl+Shift+;",
                None,
            ),
            (Item::ViewSwitch(ViewSwitch::SnapGrid), "Ctrl+Shift+'", None),
            (Item::ViewSwitch(ViewSwitch::Lasso), "Q", None),
            (Item::ViewSwitch(ViewSwitch::Combs), "Alt+C", None),
            (Item::ViewSwitch(ViewSwitch::Private), "Ctrl+Shift+N", None),
            (Item::StepPage(true), "Ctrl+PageDown", None),
            (Item::StepPage(false), "Ctrl+PageUp", None),
            (Item::DeleteGuide, "Del", None),
            (Item::DeletePoints, "Del", None),
            (Item::ReverseSubpaths, "Shift+D", None),
            (Item::Undo, "Ctrl+Z", None),
            (Item::Redo, "Ctrl+Shift+Z", Some("Ctrl+Y")),
            (Item::Save, "Ctrl+S", None),
            (Item::NewDocument, "Ctrl+N", None),
            (Item::CloseDocument, "Ctrl+W", None),
            (Item::ReopenTab, "Ctrl+Shift+T", None),
            (Item::Library, "Ctrl+O", None),
            (Item::Settings, "Ctrl+,", None),
            (Item::Tool(Tool::Select), "V", None),
            (Item::Tool(Tool::Hand), "H", None),
            (Item::Tool(Tool::Scale), "K", None),
            (Item::Tool(Tool::Frame), "F", None),
            (Item::Tool(Tool::Slice), "Shift+F", None),
            (Item::Tool(Tool::Rect), "R", None),
            (Item::Tool(Tool::Ellipse), "O", None),
            (Item::Tool(Tool::Polygon), "G", None),
            (Item::Tool(Tool::Star), "S", None),
            (Item::Tool(Tool::Line), "L", None),
            (Item::Tool(Tool::Spiral), "Shift+L", None),
            (Item::Tool(Tool::ShapeBuilder), "Shift+M", None),
            (Item::Tool(Tool::Pen), "P", None),
            (Item::Tool(Tool::Pencil), "Shift+P", None),
            (Item::Tool(Tool::Node), "A", None),
            (Item::Tool(Tool::Text), "T", None),
            (Item::Tool(Tool::Eyedropper), "I", None),
            (Item::Tool(Tool::Chart), "J", None),
            (Item::PlaceImage, "Ctrl+Shift+K", None),
            (Item::ZoomIn, "Ctrl+=", None),
            (Item::ZoomOut, "Ctrl+-", None),
            (Item::ZoomReset, "Ctrl+0", Some("Shift+0")),
            (Item::Align(Axis::X, Edge::Min), "Alt+A", None),
            (Item::Align(Axis::X, Edge::Mid), "Alt+H", None),
            (Item::Align(Axis::X, Edge::Max), "Alt+D", None),
            (Item::Align(Axis::Y, Edge::Min), "Alt+W", None),
            (Item::Align(Axis::Y, Edge::Mid), "Alt+V", None),
            (Item::Align(Axis::Y, Edge::Max), "Alt+S", None),
            (Item::Distribute(Axis::X), "Alt+Shift+H", None),
            (Item::Distribute(Axis::Y), "Alt+Shift+V", None),
            (Item::TidyUp, "Alt+Shift+T", None),
            (Item::InsertPicker, "Shift+I", None),
            (Item::VariablesBrowser, "Shift+S", None),
            (Item::PublishKit, "Ctrl+Alt+P", None),
            (Item::TextChord(TextChord::Bold), "Ctrl+B", None),
            (Item::TextChord(TextChord::Italic), "Ctrl+I", None),
            (Item::TextChord(TextChord::Underline), "Ctrl+U", None),
            (Item::TextChord(TextChord::Size(1)), "Ctrl+Shift+.", None),
            (Item::TextChord(TextChord::Size(-1)), "Ctrl+Shift+,", None),
            (Item::TextChord(TextChord::Tracking(1)), "Alt+→", None),
            (Item::TextChord(TextChord::Tracking(-1)), "Alt+←", None),
            (Item::TextChord(TextChord::Leading(1)), "Alt+↑", None),
            (Item::TextChord(TextChord::Leading(-1)), "Alt+↓", None),
            (
                Item::TextChord(TextChord::Align(TextAlign::Center)),
                "Ctrl+Shift+C",
                None,
            ),
            (
                Item::TextChord(TextChord::Align(TextAlign::End)),
                "Ctrl+Shift+R",
                None,
            ),
            (
                Item::TextChord(TextChord::Align(TextAlign::Justify)),
                "Ctrl+Shift+J",
                None,
            ),
            (
                Item::TextChord(TextChord::Align(TextAlign::Start)),
                "Ctrl+Shift+L",
                None,
            ),
            (Item::Palette, "Ctrl+K", Some("Ctrl+/")),
            (Item::Present, "Ctrl+Alt+Enter", None),
        ];
        for &(item, accel, alt) in &fixture {
            let spec = item.spec();
            assert_eq!(spec.accel, Some(accel), "{}", spec.label);
            assert_eq!(item.alt_accel(), alt, "{}'s second chord", spec.label);
        }
        // The one host-dependent row `Item::ALL` holds keeps its host's chord.
        assert_eq!(
            Item::ReplaceText.spec().accel,
            Some(crate::input::replace_chord())
        );
        // The chordless rows stay chordless.
        let switches = ViewSwitch::ALL.map(Item::ViewSwitch);
        let tools = [
            Item::Tool(Tool::Image),
            Item::Tool(Tool::ImageEdit),
            Item::Tool(Tool::Knife),
            Item::Tool(Tool::Arc),
            Item::TransformAgain,
            Item::Repeat(Way::Around),
            Item::Repeat(Way::Line),
            Item::Repeat(Way::Grid),
        ];
        for item in Item::ALL.iter().chain(&switches).chain(&tools) {
            if *item == Item::ReplaceText || fixture.iter().any(|(f, ..)| f == item) {
                continue;
            }
            let spec = item.spec();
            assert_eq!(spec.accel, None, "{} gained a chord", spec.label);
            assert_eq!(item.alt_accel(), None, "{} gained a second", spec.label);
        }
    }
}
