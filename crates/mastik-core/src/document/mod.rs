//! Document — the single source of truth (§5.5, invariants 2 & 4).
//!
//! The only way to mutate is `apply(Transaction)`. There is no public `&mut`
//! access to nodes or the tree.

use crate::export::ExportSpec;
use crate::guide::{Guide, GuideId};
use crate::id::NodeId;
use crate::image::{ImageEntry, ImageId};
use crate::io::CURRENT_SCHEMA_VERSION;
use crate::meta::DocumentMeta;
use crate::node::{BlendMode, FillRule, MaskMode, Node, NodeKind, Paint};
use crate::op::{DirtySet, GeometryPatch, OpError};
use kurbo::{Affine, RoundedRectRadii};
use peniko::Color;
use rustc_hash::{FxHashMap, FxHashSet};

mod apply;
mod ids;
mod modes;
mod nodes;
mod ops;
use nodes::NodeTable;

pub(crate) use apply::tree_rules;
pub use ids::{minted_ids, remap_subtree, reserve_existing_ids};

/// What a page without its own ground is drawn on outside the app — the CLI,
/// exports, the MCP snapshot. The app draws such a page on its theme instead.
///
/// Near-black. A file written before the ground was part of
/// the format was drawn on exactly this, so it is also what such a file means
/// (`io::schema`, §5.11).
pub const DEFAULT_CANVAS_BACKGROUND: Color = Color::from_rgba8(23, 23, 24, 255);

#[derive(Clone, Debug, PartialEq)]
pub struct Document {
    schema_version: u32,
    nodes: NodeTable,
    /// The pages in order, never empty (`crate::page`). Each is a parentless
    /// `Root` in [`Self::nodes`].
    pages: Vec<crate::page::Page>,
    /// The **vault** — another parentless `Root`, never a page, holding the kit
    /// mains this document has vendored (§5.3e, `crate::kit`).
    ///
    /// Its nodes are in [`Self::nodes`], so passes that ask by id see them, but
    /// outside every page's tree, so every walk from a page skips them. Opened
    /// and closed by [`Operation::OpenVault`](crate::op::Operation::OpenVault)
    /// and [`Operation::CloseVault`](crate::op::Operation::CloseVault), so undo
    /// takes it away with the first kit insert.
    vault: Option<NodeId>,
    /// The ruler guides placed on this document (`crate::guide`).
    ///
    /// Kept sorted by id: guides have no z and no operation refers to one by
    /// position, so the id is the one order that undoing a removal restores
    /// exactly. A `Vec` because every reader wants all of them and a document has
    /// a handful.
    guides: Vec<Guide>,
    /// The images this document carries, keyed by the id a fill refers to
    /// (`crate::image`).
    ///
    /// A map, where guides are a `Vec`, because every reader wants exactly one
    /// (the render walk resolves a fill's reference per frame). IO sorts by id.
    ///
    /// **Nothing collects it.** Entries are added and removed by explicit
    /// operations only: deleting the one layer showing a photograph and undoing
    /// has to bring the bytes back. A document can therefore carry an image
    /// nothing shows, which is a *Purge unused* command rather than a bug.
    images: FxHashMap<ImageId, ImageEntry>,
    /// The document's variables and its one mode list (§5.3f, `crate::variable`)
    /// — state that is not a node, checked after every transaction.
    variables: crate::variable::Variables,
    /// The document's styles (§5.3f, `crate::style`), checked after every
    /// transaction. Its values are copied onto the layers bound to it, so nothing
    /// that draws reads it.
    styles: crate::style::Styles,
    /// The scripts stored in this document, in list order (`crate::script`).
    /// Never run by the document, so nothing that draws or checks reads them.
    scripts: Vec<crate::script::Script>,
    /// The data sets the document's lists read (`crate::list`), in order.
    data: Vec<crate::list::DataSet>,
    /// The HTML export's settings for this document's prototype
    /// (`crate::prototype::PlayExport`). Never drawn.
    play_export: crate::prototype::PlayExport,
    /// The document's library identity — typed name, project, creation stamp
    /// (`crate::meta`).
    ///
    /// **The one field here that no `Operation` can reach.** The library writes
    /// it, so it is outside undo on purpose: a rename typed into the dashboard,
    /// possibly while this document is not open, must not turn up in its editing
    /// history.
    meta: DocumentMeta,
    /// What this document last **published** as a kit (§5.3e) — a frozen copy of
    /// its mains and sets, which consumers vendor from instead of the working
    /// document.
    ///
    /// Outside undo for `meta`'s reason: an undo cannot take a publish back from
    /// documents that already read it. Behind an `Arc` because a document is
    /// cloned for scratch passes and background work. Not derived state under
    /// invariant 4: it is the tree as it was at the publish.
    published: Option<std::sync::Arc<crate::kit::Published>>,
    /// The `tokens.json` this document is linked to (`crate::meta::TokensLink`).
    /// Outside undo for `meta`'s reason: it records what the file was when last
    /// applied, which an undo of that apply does not make untrue.
    tokens_link: Option<std::sync::Arc<crate::meta::TokensLink>>,
    /// **True only while [`Self::apply_restoring`] runs** — a history step putting
    /// back values this document already held, which the layout operations then
    /// take whether or not CSS accepts them. Never true between calls.
    restoring: bool,
    /// The laid-out content-box widths of the frames with width queries, which
    /// their queries pick by ([`Self::settle_widths`]). Derived from layout, never saved and
    /// never compared: a document that was never settled reads each frame's own
    /// width instead.
    laid_widths: LaidWidths,
}

/// [`Document`]'s laid-out query widths: shared on clone, and equal to any other
/// so two documents holding the same nodes compare equal however they were laid.
#[derive(Clone, Debug, Default)]
struct LaidWidths(std::sync::Arc<FxHashMap<NodeId, f64>>);

impl PartialEq for LaidWidths {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The walk up a layer's parents ([`Document::ancestors`]).
pub struct Ancestors<'a> {
    doc: &'a Document,
    next: Option<NodeId>,
    left: usize,
}

impl Iterator for Ancestors<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let at = self.next?;
        self.left = self.left.checked_sub(1)?;
        self.next = self.doc.nodes.get(&at).and_then(|n| n.parent);
        Some(at)
    }
}

impl Document {
    /// Create a document with one empty page, `Page 1`, whose root is `root_id`.
    pub fn new(root_id: NodeId) -> Self {
        let mut nodes = FxHashMap::default();
        nodes.insert(
            root_id,
            root_node(root_id, format!("{} 1", crate::page::PAGE_STEM)),
        );
        Self {
            schema_version: CURRENT_SCHEMA_VERSION,
            nodes: NodeTable::new(nodes),
            pages: vec![crate::page::Page {
                id: root_id,
                ground: None,
                draft: false,
                flows: Vec::new(),
                play: Default::default(),
            }],
            vault: None,
            guides: Vec::new(),
            images: FxHashMap::default(),
            variables: Default::default(),
            styles: Default::default(),
            scripts: Vec::new(),
            data: Vec::new(),
            play_export: Default::default(),
            // Empty, not minted: a document that has never been through the
            // library has no id, and `Document::new` is also what every test
            // fixture and the starter document use. Minting here would put a
            // fresh identity on a document nobody has saved.
            meta: DocumentMeta::default(),
            published: None,
            tokens_link: None,
            restoring: false,
            laid_widths: LaidWidths::default(),
        }
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Every node's id, in no order.
    pub fn node_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes.keys().copied()
    }
}

/// An empty, parentless `Root` — a page's or the vault's.
pub(crate) fn root_node(id: NodeId, name: String) -> Node {
    Node {
        id,
        parent: None,
        children: Vec::new(),
        kind: NodeKind::Root,
        transform: Affine::IDENTITY,
        name,
        visible: true,
        locked: false,
        proportions_locked: false,
        opacity: 1.0,
        blend: BlendMode::Normal,
        clip: false,
        fill_hidden_in_export: false,
        mask: false,
        mask_mode: MaskMode::default(),
        mask_inverted: false,
        fill_rule: FillRule::default(),
        paint: Paint::default(),
        pivot: None,
        exports: Vec::new(),
        effects: Vec::new(),
        grids: Vec::new(),
        insets: Default::default(),
        display: None,
        item: Default::default(),
        component: false,
        link: None,
        swap: None,
        lineage: None,
        set: None,
        variant: Vec::new(),
        props: Vec::new(),
        description: String::new(),
        doc_link: String::new(),
        note: String::new(),
        credit: None,
        chart: None,
        list: None,
        element: None,
        href: String::new(),
        reactions: Vec::new(),
        play: Default::default(),
        tracks: Vec::new(),
        timeline: None,
        clock: Default::default(),
        detached_from: None,
        brush: None,
        origin: None,
        modes: Vec::new(),
        queries: Vec::new(),
        corner_vars: Default::default(),
        spacing_vars: Default::default(),
        visible_var: None,
        size_vars: Default::default(),
        text_vars: Default::default(),
        opacity_var: None,
        styles: Default::default(),
    }
}

impl Document {
    /// The mask `id` is clipped by, if any: the **nearest preceding sibling**
    /// carrying [`Node::mask`] (§5.3).
    ///
    /// "Nearest preceding" makes a second mask end the first one's run rather
    /// than nest inside it: the layers between two masks belong to the lower.
    ///
    /// **A mask is never masked** — it answers `None` for itself, since a mask
    /// begins a run and cannot begin inside one.
    ///
    /// **Nothing masks inside a boolean.** Its children are operands, not artwork,
    /// so the flag on one is inert. The walk never reaches them but the hit test
    /// does (through the spatial index), so this arm keeps a mask pasted into a
    /// boolean from making part of it unclickable while changing nothing it draws.
    ///
    /// The one production caller is [`crate::query::hit_test`], through `masked_away`.
    /// The other readers (`scene::paint_node`, the SVG writer's child loop, the
    /// bounds passes in `resolve`) walk the child list in order and carry the
    /// current mask forward; **fix a disagreement by correcting the forward
    /// reader, not by routing it through here.** Both spellings are asserted on
    /// the same sibling fixtures, in `ops` and `render`.
    pub fn governing_mask(&self, id: NodeId) -> Option<NodeId> {
        let node = self.get(id)?;
        if node.mask() {
            return None;
        }
        let parent = self.get(node.parent()?)?;
        if matches!(parent.kind(), NodeKind::Boolean { .. }) {
            return None;
        }
        let siblings = parent.children();
        let index = siblings.iter().position(|c| *c == id)?;
        siblings[..index]
            .iter()
            .rev()
            .find(|c| self.get(**c).is_some_and(|n| n.mask()))
            .copied()
    }

    /// The names `parent`'s children carry, skipping `except` — everything a new
    /// or renamed child has to avoid to get a number of its own (`crate::naming`).
    ///
    /// **`except` is a list of names on their way out.** A node being renamed is
    /// its own sibling, so without it `free_name` sees the name it is replacing as
    /// taken and walks one past. A builder that creates a node and deletes others
    /// in the same transaction (`build::flatten_union` emits its `CreateNode`
    /// before the deletes) has the same problem several times over.
    ///
    /// Only the direct children: numbering is per-parent (§15 D127), and names
    /// repeating across parents is an accepted state.
    pub fn child_names(&self, parent: NodeId, except: &[NodeId]) -> FxHashSet<&str> {
        self.nodes
            .get(&parent)
            .into_iter()
            .flat_map(|n| n.children.iter())
            .filter(|id| !except.contains(id))
            .filter_map(|id| self.nodes.get(id))
            .map(|n| n.name.as_str())
            .collect()
    }

    /// The pages in order. Never empty.
    pub fn pages(&self) -> &[crate::page::Page] {
        &self.pages
    }

    /// The page whose root is `id`, if `id` is a page.
    pub fn page(&self, id: NodeId) -> Option<&crate::page::Page> {
        self.pages.iter().find(|p| p.id == id)
    }

    /// Whether `id` is a page's root.
    pub fn is_page(&self, id: NodeId) -> bool {
        self.page(id).is_some()
    }

    /// Where `id` sits in the page order, if it is a page.
    pub fn page_index(&self, id: NodeId) -> Option<usize> {
        self.pages.iter().position(|p| p.id == id)
    }

    /// The first page's root — the page a library thumbnail draws when none is
    /// a draft, and the one a fresh document and every one-page fixture works on.
    pub fn first_page(&self) -> NodeId {
        self.pages[0].id
    }

    /// The pages' roots in order.
    pub fn page_ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.pages.iter().map(|p| p.id)
    }

    /// The roots, in order, of the pages that are not drafts — what everything
    /// gathering from every page reads (`crate::page::Page::draft`).
    pub fn gathered_pages(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.pages.iter().filter(|p| !p.draft).map(|p| p.id)
    }

    /// [`Self::gathered_pages`] read from the page `here`, which is kept even
    /// as a draft: what an *All pages* scope opened from it covers.
    pub fn gathered_pages_from(&self, here: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.pages
            .iter()
            .filter(move |p| !p.draft || p.id == here)
            .map(|p| p.id)
    }

    /// The page `id` is on — its own id for a page — or `None` for a node in the
    /// vault or not in the document.
    pub fn page_of(&self, id: NodeId) -> Option<NodeId> {
        let mut cursor = id;
        // Bounded by the node count, as every ancestor walk over stored parents
        // must be against a file the loader has not yet certified.
        for _ in 0..=self.nodes.len() {
            match self.nodes.get(&cursor)?.parent {
                Some(p) => cursor = p,
                None => return self.is_page(cursor).then_some(cursor),
            }
        }
        None
    }

    /// The ground behind and around `page`'s frames; the default for a page with
    /// no colour of its own and for an id that is not a page.
    pub fn ground(&self, page: NodeId) -> Color {
        self.own_ground(page).unwrap_or(DEFAULT_CANVAS_BACKGROUND)
    }

    /// The colour `page` stores as its ground; `None` for a page with no colour
    /// of its own and for an id that is not a page.
    pub fn own_ground(&self, page: NodeId) -> Option<Color> {
        self.page(page).and_then(|p| p.ground)
    }

    /// The document's library identity (`crate::meta`).
    pub fn meta(&self) -> &DocumentMeta {
        &self.meta
    }

    /// Replace the library identity.
    ///
    /// **Not an `Operation`, so it does not go through `apply` and cannot be
    /// undone** — see [`crate::meta`]. It reports no `DirtySet` either: nothing
    /// drawn changed, so the caller's only obligation is to write the file.
    pub fn set_meta(&mut self, meta: DocumentMeta) {
        self.meta = meta;
    }

    /// What this document last published as a kit (§15 D1012), when it has.
    pub fn published(&self) -> Option<&crate::kit::Published> {
        self.published.as_deref()
    }

    /// Replace the published state — the publish itself, or *Stop sharing*'s
    /// nothing. Outside undo and reporting no `DirtySet`, as [`Self::set_meta`]
    /// is and for its reason.
    pub fn set_published(&mut self, published: Option<crate::kit::Published>) {
        self.published = published.map(std::sync::Arc::new);
    }

    /// The `tokens.json` this document is linked to, when it is.
    pub fn tokens_link(&self) -> Option<&crate::meta::TokensLink> {
        self.tokens_link.as_deref()
    }

    /// Link a tokens file, or unlink with `None`. Outside undo and reporting no
    /// `DirtySet`, as [`Self::set_meta`] is.
    pub fn set_tokens_link(&mut self, link: Option<crate::meta::TokensLink>) {
        self.tokens_link = link.map(std::sync::Arc::new);
    }

    /// Every ruler guide on the document, in id order.
    pub fn guides(&self) -> &[Guide] {
        &self.guides
    }

    pub fn guide(&self, id: GuideId) -> Option<&Guide> {
        self.guides.iter().find(|g| g.id == id)
    }

    /// The guides scoped to `owner`, in id order.
    ///
    /// The reverse of [`Guide::owner`], so a caller cannot read a `None` owner as
    /// "owned by nothing in particular" when it means "owned by the canvas".
    ///
    /// The one caller is the Scale tool (§5.6). `build::guides_of` tests a whole
    /// doomed subtree, so it filters `guides()` directly; the canvas draws every
    /// guide in one pass rather than asking frame by frame.
    ///
    /// [`Guide::owner`]: crate::guide::Guide::owner
    pub fn guides_owned_by(&self, owner: NodeId) -> impl Iterator<Item = &Guide> {
        self.guides.iter().filter(move |g| g.owner == owner)
    }

    /// One image's entry, or `None` for a reference to something this document
    /// does not carry.
    ///
    /// **A missing entry is a state to draw, not an error**: both backends and the
    /// SVG writer paint the grey cross [`crate::image::missing_placeholder`] describes,
    /// and the layers panel tints the row (§15 D179).
    pub fn image(&self, id: &ImageId) -> Option<&ImageEntry> {
        self.images.get(id)
    }

    pub fn has_image(&self, id: &ImageId) -> bool {
        self.images.contains_key(id)
    }

    /// Every entry, unordered. IO sorts; nothing else should depend on the order.
    pub fn images(&self) -> impl Iterator<Item = (&ImageId, &ImageEntry)> {
        self.images.iter()
    }

    pub fn image_count(&self) -> usize {
        self.images.len()
    }

    /// The document's variables and mode list (§5.3f, `crate::variable`).
    pub fn variables(&self) -> &crate::variable::Variables {
        &self.variables
    }

    /// Set a played copy's variable values, which beat every mode wherever they
    /// are read (`Variables::set_played`). Outside the commit door on purpose: a
    /// play value is play state, never saved, never undone. Answers every layer
    /// that reads a variable, for the caller's `Resolved::update`.
    pub fn set_play_values(
        &mut self,
        values: std::collections::BTreeMap<crate::variable::VarId, crate::variable::Value>,
    ) -> DirtySet {
        self.variables.set_played(values);
        DirtySet(self.bound_nodes().collect())
    }

    /// The document's styles (§5.3f, `crate::style`).
    pub fn styles(&self) -> &crate::style::Styles {
        &self.styles
    }

    /// The scripts stored in this document, in list order (`crate::script`).
    pub fn scripts(&self) -> &[crate::script::Script] {
        &self.scripts
    }

    /// One stored script, or `None` for an id this document does not hold.
    pub fn script(&self, id: crate::script::ScriptId) -> Option<&crate::script::Script> {
        self.scripts.iter().find(|s| s.id == id)
    }

    /// The data sets the document's lists read (`crate::list`), in order.
    pub fn data_sets(&self) -> &[crate::list::DataSet] {
        &self.data
    }

    /// One data set, or `None` for an id this document does not hold.
    pub fn data_set(&self, id: crate::list::DataSetId) -> Option<&crate::list::DataSet> {
        self.data.iter().find(|d| d.id == id)
    }

    /// The HTML export's settings for this document's prototype.
    pub fn play_export(&self) -> &crate::prototype::PlayExport {
        &self.play_export
    }

    /// Every node whose fields read a variable — what an edit to the table
    /// dirties, since no node of it changed and every one of them may draw
    /// differently (§5.3f premise (ii)).
    pub fn bound_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.nodes
            .values()
            .filter(|n| n.reads_variables())
            .map(|n| n.id)
    }

    /// Whether `id` is a parentless root — a page or the vault — which no
    /// structural operation may delete, move or copy.
    fn is_root(&self, id: NodeId) -> bool {
        self.is_page(id) || self.vault == Some(id)
    }

    /// The vault's root, when this document has vendored a kit main (§15 D1012).
    pub fn vault(&self) -> Option<NodeId> {
        self.vault
    }

    /// `id`'s parent, its parent's, and on up to the root, nearest first.
    /// Bounded by the node count, so a parent cycle in a file the loader has not
    /// yet certified ends the walk rather than the program.
    pub fn ancestors(&self, id: NodeId) -> Ancestors<'_> {
        Ancestors {
            doc: self,
            next: self.nodes.get(&id).and_then(|n| n.parent),
            left: self.nodes.len(),
        }
    }

    /// `id` itself, then [`Document::ancestors`]. `id` comes first even when the
    /// document does not hold it.
    pub fn self_and_ancestors(&self, id: NodeId) -> Ancestors<'_> {
        Ancestors {
            doc: self,
            next: Some(id),
            left: self.nodes.len() + 1,
        }
    }

    /// Whether `id` is the vault or under it — a vendored kit node, never drawn,
    /// picked or selected (§15 D1012). False for a node not in the document.
    pub fn in_vault(&self, id: NodeId) -> bool {
        let Some(v) = self.vault else {
            return false;
        };
        let mut cursor = Some(id);
        // Bounded by the node count, as every ancestor walk over stored parents
        // must be against a file the loader has not yet certified.
        for _ in 0..=self.nodes.len() {
            match cursor {
                Some(c) if c == v => return true,
                Some(c) => cursor = self.nodes.get(&c).and_then(|n| n.parent),
                None => return false,
            }
        }
        false
    }

    pub fn schema_version(&self) -> u32 {
        self.schema_version
    }

    /// Number of nodes, including the root.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.contains_key(&id)
    }

    /// Build a document from already-validated parts (used by IO on load).
    /// Performs no validation itself — the caller (io::schema) checks integrity.
    ///
    /// One argument per field a file stores: a struct of the same fields would
    /// be this signature with a name.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn from_parts(
        schema_version: u32,
        nodes: FxHashMap<NodeId, Node>,
        pages: Vec<crate::page::Page>,
        vault: Option<NodeId>,
        guides: Vec<Guide>,
        images: FxHashMap<ImageId, ImageEntry>,
        variables: crate::variable::Variables,
        styles: crate::style::Styles,
        scripts: Vec<crate::script::Script>,
        data: Vec<crate::list::DataSet>,
        play_export: crate::prototype::PlayExport,
        meta: DocumentMeta,
        published: Option<crate::kit::Published>,
    ) -> Self {
        let mut guides = guides;
        guides.sort_by_key(|g| g.id);
        Self {
            schema_version,
            nodes: NodeTable::new(nodes),
            pages,
            vault,
            guides,
            images,
            variables,
            styles,
            scripts,
            data,
            play_export,
            meta,
            published: published.map(std::sync::Arc::new),
            tokens_link: None,
            restoring: false,
            laid_widths: LaidWidths::default(),
        }
    }

    /// Iterate all nodes in unspecified order (used by IO on save, which sorts).
    pub(crate) fn nodes_iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// The node table itself, for `crate::component`'s rules and verbs, which ask
    /// by id across the whole document (who links to this, whose chain ends where).
    pub(crate) fn node_map(&self) -> &FxHashMap<NodeId, Node> {
        &self.nodes
    }

    // --- helpers ---

    /// Deep-clone the subtree rooted at `id` (root first), for copy/duplicate.
    /// Returns `None` for a page or an absent id; the vault is captured whole,
    /// which the kit verbs read. The captured nodes
    /// still carry their original ids/parent; feed them through [`remap_subtree`]
    /// before re-inserting so ids don't collide.
    pub fn capture_subtree(&self, id: NodeId) -> Option<Vec<Node>> {
        if self.is_page(id) || !self.nodes.contains_key(&id) {
            return None;
        }
        Some(
            self.subtree_ids(id)
                .iter()
                .map(|i| self.nodes[i].clone())
                .collect(),
        )
    }

    /// Ids of the subtree rooted at `root`, root first (preorder). If `root` is
    /// absent, returns just `[root]`. Safe on any document `apply`/IO produced:
    /// both enforce that each node is listed as a child exactly once, so the
    /// walk cannot revisit a node.
    pub(crate) fn subtree_ids(&self, root: NodeId) -> Vec<NodeId> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            out.push(id);
            if let Some(node) = self.nodes.get(&id) {
                // Reverse so children are visited in their stored order.
                for child in node.children.iter().rev() {
                    stack.push(*child);
                }
            }
        }
        out
    }

    /// Whether a frame may sit anywhere under `parent` — nothing from `parent`
    /// up to the root [`bars_frames`] (§15 D876).
    ///
    /// Terminates on any tree `apply` or the loader produced, both of which refuse
    /// a cycle; the walk is upward, so it is at most the tree's depth.
    ///
    /// Public because every place that says in advance what `apply` will accept
    /// has to ask it too — a menu row, a layers-panel drop, a render preview — or
    /// it offers what the commit refuses.
    pub fn frame_may_sit_under(&self, parent: NodeId) -> bool {
        let mut up = Some(parent);
        while let Some(id) = up {
            let Some(node) = self.nodes.get(&id) else {
                return true;
            };
            if bars_frames(node) {
                return false;
            }
            up = node.parent;
        }
        true
    }

    /// Whether `id`'s subtree holds a frame, `id` itself included — what a move
    /// under [`Self::frame_may_sit_under`]'s `false` refuses (§15 D876).
    pub fn holds_a_frame(&self, id: NodeId) -> bool {
        self.subtree_ids(id).iter().any(|d| {
            self.nodes
                .get(d)
                .is_some_and(|n| matches!(n.kind, NodeKind::Artboard { .. }))
        })
    }
}

/// Whether `node` bars a frame from sitting anywhere beneath it: a boolean or a
/// mask (§15 D876).
///
/// **An ancestor rule, which is why it is not [`crate::node::can_parent`]'s.**
/// A frame may sit in a group (§15 D870), which can sit in a boolean or under a
/// mask at any depth; a boolean's operands are outlines and a frame's box is not
/// its outline, and a page inside a mask's union would clip other pages. Every
/// door into the tree asks it: `op_create_node`, `op_insert_subtree`,
/// `op_reparent`, `op_set_mask` and the loader's `verify_integrity`.
pub(crate) fn bars_frames(node: &Node) -> bool {
    matches!(node.kind, NodeKind::Boolean { .. }) || node.mask
}

/// Enforce the Root/Artboard structural rules (§5.3): an Artboard hangs off the
/// root, another Artboard or a group, and nothing may parent a second Root.
///
/// A parent rule only: whether a frame may sit under a boolean or a mask further
/// up is [`bars_frames`]'s question, asked over the chain.
///
/// Shared with `io::schema` so a loaded file is held to exactly the same
/// structural rules as one built through operations.
pub(crate) fn check_child_kind(
    parent_kind: &NodeKind,
    child_kind: &NodeKind,
) -> Result<(), OpError> {
    if crate::node::can_parent(parent_kind, child_kind) {
        return Ok(());
    }
    // Same rule, two error names, because the two ways of breaking it read
    // very differently to whoever hit it.
    if matches!(child_kind, NodeKind::Artboard { .. }) {
        Err(OpError::ArtboardPlacement)
    } else {
        Err(OpError::InvalidParent)
    }
}

/// Whether an export spec carries values that can be a size and a quality
/// (§15 D492).
///
/// **Deliberately the same predicate `ExportScale::from_label` applies** (`> 0`
/// for a pixel count, finite and positive for a multiplier); it is restated
/// because `from_label` parses a string and this asks about a value.
///
/// `quality` is `1..=100`, what the JPEG encoder takes; `0` is out of range.
/// `precision` is at most `MAX_PRECISION`, the places an SVG can be written to.
pub(crate) fn export_spec_is_usable(spec: &ExportSpec) -> bool {
    let scale = match spec.scale {
        crate::export::ExportScale::Times(n) => n.is_finite() && n > 0.0,
        crate::export::ExportScale::Width(px) | crate::export::ExportScale::Height(px) => px > 0,
    };
    scale && (1..=100).contains(&spec.quality) && spec.precision <= crate::export::MAX_PRECISION
}

/// Apply a geometry patch to a node kind in place, returning the patch that
/// reverses it. Errors if the patch does not match the node kind (§5.6).
///
/// The result is held to the geometry limit (`NodeKind::clamp_geometry`), so a
/// preview through `GeometryPatch::applied_to` stops where the commit will.
pub(crate) fn apply_geometry_patch(
    kind: &mut NodeKind,
    patch: &GeometryPatch,
) -> Result<GeometryPatch, OpError> {
    // Before the `mem::replace` arms, none of which looks at its value:
    // `svg_in`'s `numbers()` and `BezPath::from_svg` do not filter for finite.
    // See [`OpError::NonFinite`].
    if !patch.is_finite() {
        return Err(OpError::NonFinite);
    }
    let inverse = replace_geometry(kind, patch)?;
    kind.clamp_geometry();
    Ok(inverse)
}

/// The arms of [`apply_geometry_patch`]: write the patch's value, return the one
/// it replaced.
fn replace_geometry(kind: &mut NodeKind, patch: &GeometryPatch) -> Result<GeometryPatch, OpError> {
    use GeometryPatch as G;
    match (kind, patch) {
        (NodeKind::Rect { size, .. }, G::Size(new))
        | (NodeKind::Ellipse { size, .. }, G::Size(new))
        | (NodeKind::Polygon { size, .. }, G::Size(new))
        | (NodeKind::Star { size, .. }, G::Size(new))
        | (NodeKind::Spiral { size, .. }, G::Size(new))
        | (NodeKind::Artboard { size, .. }, G::Size(new))
        | (NodeKind::Slice { size }, G::Size(new)) => Ok(G::Size(std::mem::replace(size, *new))),
        (NodeKind::Polygon { sides, .. }, G::Sides(new))
        | (NodeKind::Star { points: sides, .. }, G::Sides(new)) => {
            Ok(G::Sides(std::mem::replace(sides, *new)))
        }
        (NodeKind::Star { inner_ratio, .. }, G::InnerRatio(new)) => {
            Ok(G::InnerRatio(std::mem::replace(inner_ratio, *new)))
        }
        // Both corner patches invert to `CornerRadii`: a uniform set flattens
        // four values into one, so only the per-corner form can put them back.
        (NodeKind::Rect { corner_radii, .. }, G::CornerRadius(new))
        | (NodeKind::Artboard { corner_radii, .. }, G::CornerRadius(new)) => Ok(G::CornerRadii(
            std::mem::replace(corner_radii, RoundedRectRadii::from_single_radius(*new)),
        )),
        (NodeKind::Rect { corner_radii, .. }, G::CornerRadii(new))
        | (NodeKind::Artboard { corner_radii, .. }, G::CornerRadii(new)) => {
            Ok(G::CornerRadii(std::mem::replace(corner_radii, *new)))
        }
        (
            NodeKind::Rect {
                corner_smoothing, ..
            }
            | NodeKind::Artboard {
                corner_smoothing, ..
            }
            | NodeKind::Polygon {
                corner_smoothing, ..
            }
            | NodeKind::Star {
                corner_smoothing, ..
            }
            | NodeKind::Path {
                corner_smoothing, ..
            },
            G::CornerSmoothing(new),
        ) => Ok(G::CornerSmoothing(std::mem::replace(
            corner_smoothing,
            new.clamp(0.0, 1.0),
        ))),
        (NodeKind::Polygon { corner_radius, .. }, G::CornerRadius(new))
        | (NodeKind::Star { corner_radius, .. }, G::CornerRadius(new)) => {
            Ok(G::CornerRadius(std::mem::replace(corner_radius, *new)))
        }
        // One radius held as four corners, so a corner variable's writes land
        // here as they do on a rect. Inverts to the same form.
        (NodeKind::Polygon { corner_radius, .. }, G::CornerRadii(new))
        | (NodeKind::Star { corner_radius, .. }, G::CornerRadii(new)) => Ok(G::CornerRadii(
            RoundedRectRadii::from_single_radius(std::mem::replace(corner_radius, new.top_left)),
        )),
        (NodeKind::Ellipse { arc, .. }, G::Arc(new)) => {
            Ok(G::Arc(std::mem::replace(arc, new.normalized())))
        }
        (NodeKind::Line { end }, G::LineEnd(new))
        | (NodeKind::Arc { end, .. }, G::LineEnd(new)) => {
            Ok(G::LineEnd(std::mem::replace(end, *new)))
        }
        (NodeKind::Spiral { turns, .. }, G::Turns(new)) => {
            Ok(G::Turns(std::mem::replace(turns, *new)))
        }
        (NodeKind::Arc { sweep, .. }, G::Sweep(new)) => {
            Ok(G::Sweep(std::mem::replace(sweep, *new)))
        }
        (
            NodeKind::Path {
                path,
                corner_radii: radii,
                mirror,
                ..
            },
            G::Path {
                path: new,
                corner_radii: new_radii,
                mirror: new_mirror,
            },
        ) => {
            let was = *mirror;
            let old = G::Path {
                path: std::mem::replace(path, new.clone()),
                corner_radii: std::mem::replace(radii, new_radii.clone()),
                mirror: Some(was),
            };
            *mirror = crate::symmetry::kept(path, radii, new_mirror.unwrap_or(was));
            Ok(old)
        }
        (NodeKind::Text { sizing, .. }, G::TextSizing(new)) => {
            Ok(G::TextSizing(std::mem::replace(sizing, *new)))
        }
        // The rail is boxed in the model and not in the patch: a patch is built
        // once per edit where the field is read on every layout, so the
        // indirection is worth paying there and not here.
        (NodeKind::Text { on_path, .. }, G::TextPath(new)) => Ok(G::TextPath(
            std::mem::replace(on_path, new.clone().map(Box::new)).map(|b| *b),
        )),
        (NodeKind::Text { on_path_flip, .. }, G::TextPathFlip(new)) => {
            Ok(G::TextPathFlip(std::mem::replace(on_path_flip, *new)))
        }
        (NodeKind::Text { on_path_offset, .. }, G::TextPathOffset(new)) => {
            Ok(G::TextPathOffset(std::mem::replace(on_path_offset, *new)))
        }
        // Switching a boolean's operation is a geometry edit like any other, and
        // inverts to the operation it replaced — so undo after a switch puts the
        // previous one back rather than dissolving the container.
        (NodeKind::Boolean { op }, G::BoolOp(new)) => Ok(G::BoolOp(std::mem::replace(op, *new))),
        _ => Err(OpError::WrongKindForOp),
    }
}
