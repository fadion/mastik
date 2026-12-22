//! The renderer boundary (§6.2): the viewport, and the preview override layer.
//!
//! The drawing boundary itself is [`crate::scene::ScenePainter`]: the
//! document→scene walk is written once and each backend implements the painter.

use mastik_core::kurbo::Affine;
use mastik_core::peniko::Color;
use mastik_core::text::TextLayout;
use mastik_core::{Document, NodeId, NodeKind, Operation, Paint, Resolved, Transaction, build};
use rustc_hash::{FxHashMap, FxHashSet};
use std::sync::Arc;

use crate::ghost::{frame_barred, ghost_subtree, shaped, specified_kind};
use layout::PreviewView;

mod absorb;
mod layout;

/// The visible region. `zoom` is derived from `view` vs `pixel_size` — it is
/// not stored, so there is no redundant field to keep in sync (§6.2).
pub struct Viewport {
    pub view: mastik_core::kurbo::Rect,
    pub pixel_size: (u32, u32),
}

impl Viewport {
    /// Pixels per document unit along x (uniform scale assumed).
    pub fn zoom(&self) -> f64 {
        self.pixel_size.0 as f64 / self.view.width()
    }
}

/// What a pending transaction would change about one node, without changing it.
#[derive(Default, Clone, Debug)]
pub struct NodeOverride {
    /// Replacement LOCAL transform.
    pub transform: Option<Affine>,
    /// Replacement kind — geometry edits and text content/style changes.
    pub kind: Option<NodeKind>,
    /// Whether `kind` is a box layout gives the node, as play's patches are,
    /// rather than an edit of its stored one: the paint's gradients then still
    /// map from the stored box.
    pub laid_out: bool,
    pub paint: Option<Paint>,
    /// Replacement effect stack (§5.3a), the whole stack as the operation carries it.
    /// Kept apart from `paint` because effects live on containers, which have no `Paint`.
    pub effects: Option<Vec<mastik_core::Keyed<mastik_core::Effect>>>,
    pub opacity: Option<f32>,
    /// Replacement blend mode — the inspector menu's hover preview.
    pub blend: Option<mastik_core::BlendMode>,
    pub visible: Option<bool>,
    /// Re-shaped layout, when the kind change affected text.
    pub text: Option<TextLayout>,
    /// Replacement insets, read only by [`RenderOverrides::relayout`], which turns
    /// them into the transform and kind above. Nothing draws from this directly.
    pub insets: Option<mastik_core::Insets>,
    /// Replacement layout — `Some(None)` takes one away. Read only by the flex relayout.
    pub display: Option<Option<mastik_core::container::Display>>,
    /// The gap and padding bindings an earlier `SetSpacingVars` in the preview set.
    /// A later `SetDisplay` resolves with them, as the commit's
    /// `keep_spacing_bindings` leaves a transaction that sets them alone.
    pub spacing_vars: Option<mastik_core::SpacingVars>,
    /// Replacement layout-item properties, read only by the flex relayout.
    pub item: Option<mastik_core::container::LayoutItem>,
    /// The box a group with a layout is given under this preview —
    /// `Resolved::used_frame`'s twin, written by the flex relayout.
    pub frame: Option<mastik_core::kurbo::Size>,
    /// How a plain group stretched by insets maps its children under this
    /// preview — `Resolved::used_stretch`'s twin, written by the relayout.
    pub stretch: Option<mastik_core::container::Stretch>,
}

/// Artwork that does not exist in the document yet, drawn among `parent`'s children at
/// [`Self::index`] — a shape being dragged out with a create tool, or the copy an
/// Alt-drag is carrying.
#[derive(Clone, Debug, PartialEq)]
pub struct Ghost {
    /// The document node the ghost hangs off. Only the root of the subtree has
    /// one; below it, parentage is the nesting of [`GhostNode::children`].
    pub parent: NodeId,
    /// Where among `parent`'s children it lands — the index its `InsertSubtree`
    /// names, so the preview stacks it where the commit will.
    pub index: usize,
    pub node: GhostNode,
}

/// A live brush under a preview ([`RenderOverrides::brush_of`]): the brush a
/// layer's strokes give way to, and its ink, `None` while it draws nothing.
#[derive(Clone, Debug)]
pub struct PreviewBrush {
    pub of: NodeId,
    pub ink: Option<Arc<mastik_core::apply_brush::Ink>>,
}

/// One place in a parent's drawn order ([`RenderOverrides::merged_children`]).
#[derive(Clone, Copy)]
pub(crate) enum Slot<'a> {
    /// A child the document has.
    Child(NodeId),
    /// A ghost the preview adds there.
    Ghost(&'a Ghost),
}

/// One node of a ghost subtree: everything the scene walk reads off a `Node`,
/// for artwork there is no `Node` for yet. It carries children so a gesture can
/// preview a copy of a group or a frame.
#[derive(Clone, Debug, PartialEq)]
pub struct GhostNode {
    pub id: NodeId,
    /// LOCAL to the parent ghost, or to `Ghost::parent` at the root.
    pub transform: Affine,
    pub kind: NodeKind,
    pub paint: Paint,
    /// The effect stack this ghost draws with (§5.3a). Not an `Option` as on
    /// [`NodeOverride`]: a ghost is the whole node, so "no effects" is the empty stack.
    pub effects: Vec<mastik_core::Keyed<mastik_core::Effect>>,
    pub text: Option<TextLayout>,
    /// A `Boolean` ghost's combined outline in its own local space, evaluated once
    /// when the subtree is built: the scene walk is handed derived geometry, not
    /// asked to compute it per frame.
    pub path: Option<kurbo::BezPath>,
    /// How its outline decides its interior, as `Node::fill_rule` does.
    pub rule: mastik_core::FillRule,
    pub opacity: f32,
    /// How it mixes with what is beneath it, as `Node::blend` does.
    pub blend: mastik_core::BlendMode,
    pub visible: bool,
    /// Whether this ghost clips its children, as `Node::clip` does.
    pub clip: bool,
    /// Whether this ghost masks the ghosts beside it, as `Node::mask` does. Read
    /// only of a child ghost, by the parent's walk.
    pub mask: bool,
    /// How it masks, as `Node::mask_mode` does. Read only when `mask` is set.
    pub mask_mode: mastik_core::MaskMode,
    /// Whether it masks inversely, as `Node::mask_inverted` does. Read only when
    /// `mask` is set.
    pub mask_inverted: bool,
    /// A group with a layout's box, from its own origin: `Resolved::used_frame`'s
    /// twin, which a progressive blur's ramp is laid on. `None` for anything else.
    pub frame: Option<kurbo::Size>,
    /// The live brush its strokes give way to, and the brush's ink along it in
    /// its own space (`None` while it draws nothing), as `Resolved::brush_ink`
    /// holds a layer's. `None` for a ghost with no brush showing.
    pub brush: Option<(NodeId, Option<Arc<mastik_core::apply_brush::Ink>>)>,
    pub children: Vec<GhostNode>,
}

impl GhostNode {
    /// A childless ghost with a layer's default properties — a shape tool
    /// dragging out a new node.
    fn leaf(id: NodeId, transform: Affine, kind: NodeKind, text: Option<TextLayout>) -> Self {
        let blend = mastik_core::BlendMode::default_for(&kind);
        Self {
            id,
            transform,
            kind,
            paint: Paint::default(),
            effects: Vec::new(),
            text,
            // No shape tool makes a boolean or a mask: both designate existing layers.
            path: None,
            rule: mastik_core::FillRule::default(),
            opacity: 1.0,
            blend,
            visible: true,
            clip: false,
            mask: false,
            mask_mode: mastik_core::MaskMode::default(),
            mask_inverted: false,
            frame: None,
            brush: None,
            children: Vec::new(),
        }
    }

    /// This ghost or the one under it with `id`.
    fn find_mut(&mut self, id: NodeId) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|c| c.find_mut(id))
    }

    fn find(&self, id: NodeId) -> Option<&Self> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|c| c.find(id))
    }
}

/// Uncommitted gesture state, drawn without touching the `Document`
/// (invariant 5).
///
/// Cost is O(nodes touched) rather than a document clone and re-resolve per frame.
/// Built from the very transaction the gesture will commit ([`Self::from_transaction`]),
/// so the preview and the commit cannot drift.
///
/// Operations that only add artwork become a [`Ghost`]. Delete and reparent are not
/// representable (a patch cannot say "somewhere else in the tree"), so
/// `from_transaction` returns `None` for them. A reorder is a patch on the parent's
/// child order ([`Self::children_of`]), read by the scene walk, the layout view and
/// a boolean's operand order (a `Subtract`'s base) (§15 D877).
#[derive(Default, Debug, Clone)]
pub struct RenderOverrides {
    nodes: FxHashMap<NodeId, NodeOverride>,
    /// Parents whose child order this preview changes, each with its whole new
    /// order — see [`Self::children_of`].
    order: FxHashMap<NodeId, Vec<NodeId>>,
    /// Where each flex item this preview drags **will land** — see
    /// [`Self::landings`].
    landing: Vec<(NodeId, Affine, kurbo::Rect)>,
    ghosts: Vec<Ghost>,
    /// Nodes whose world transform may have moved, including descendants. The
    /// scene walk must not cull these against `Resolved`'s stale bounds.
    moved: FxHashSet<NodeId>,
    /// The part of `moved` a play placement moved ([`Self::place`]): a frame
    /// put on the screen, a scrolled child. See [`Self::placed_bounds`].
    placed: FxHashSet<NodeId>,
    /// Nodes on their way *out* of the frame they are in: drawn in their own place
    /// in the tree, but outside their parent's clip. See [`Self::escape_clip`].
    escaping: FxHashSet<NodeId>,
    /// Whether the ghosts are leaving too — see [`Self::escape_clip_ghosts`].
    escaping_ghosts: bool,
    /// Outlines for the booleans this gesture reshapes, keyed by node — the
    /// preview's twin of `Resolved`'s cache. See [`Self::reevaluate_booleans`].
    boolean: FxHashMap<NodeId, kurbo::BezPath>,
    /// A page's ground being dragged in the picker. Not part of the scene walk
    /// (the backdrop is the clear colour), so it rides here only to reach the
    /// caller.
    ground: Option<(NodeId, Option<Color>)>,
    /// Artwork drawn to *explain* a mode rather than preview an edit — today the
    /// faded whole picture behind a layer being cropped — glued to the `NodeId`
    /// layer that [`Self::unsnapped`] needs.
    ///
    /// A ghost in a field of its own: [`Self::is_empty`] answers "is a gesture in
    /// flight" (`Session::has_gesture_preview`), and a mode must not read as one.
    /// Re-installed every frame from `MastikApp::draw_canvas`, since `set_preview`
    /// replaces this whole struct.
    chrome: Option<(NodeId, Ghost)>,
    /// Motion mode's onion skin: faded copies of the selected layers posed at
    /// the keys around the playhead. A view like [`Self::chrome`]: no term of
    /// [`Self::is_empty`], re-installed every frame, and kept apart from it
    /// because nothing is glued to them ([`Self::unsnapped`]). Shared, so the
    /// per-frame install and the shown preview's copy are cheap.
    onion: Arc<[Ghost]>,
    /// The caller's stamp for [`Self::onion`], changed whenever the copies do,
    /// so a drawn texture can tell whether it holds them without comparing them.
    onion_stamp: u64,
    /// Outline mode's ink: every outline drawn as a hairline in this colour, no
    /// fill, effect, clip or mask (`scene::OutlinePainter`). A view, not an edit,
    /// so it is re-installed every frame as [`Self::chrome`] is, and not a term
    /// of [`Self::is_empty`].
    outline: Option<Color>,
    /// Level of detail for a screen: the walk skips ink under half a device pixel
    /// and drops an effect whose reach is under one (`scene::detail_effects`).
    /// Re-installed every frame as [`Self::outline`] is; off, the default, for
    /// every export, which must draw what the document holds.
    detail: bool,
    /// Every node drawn where it is, none snapped to device pixels
    /// ([`Self::unsnapped`]). Off for the canvas and every export; on for a picture
    /// held to another renderer's, which places its edges exactly.
    exact: bool,
    /// A text layout the caller has **already shaped** for one node, live only
    /// while [`Self::from_transaction_shaped`] builds.
    ///
    /// A construction argument wearing a field on purpose: [`Self::set_kind`] is
    /// reached from many arms of [`Self::absorb`], and a live text session is a
    /// commit ahead of the document, so `set_kind`'s "re-shape only when the text
    /// changed" guard can never fire for it. Cleared before the value is returned.
    prepared_text: Option<(NodeId, TextLayout)>,
    /// The chart each of [`Self::replace_chart`]'s parts belongs to: a part's
    /// id is in no document, so its bound paint reads in the modes in force at
    /// its chart ([`Self::paint_owner`]).
    chart_parts: FxHashMap<NodeId, NodeId>,
    /// The live brush links this preview writes (`SetBrush`), `None` dropping one.
    links: FxHashMap<NodeId, Option<mastik_core::live_brush::BrushLink>>,
    /// Each brushed layer whose brush this preview draws differently: the brush
    /// its strokes give way to and what it draws there, none for a brush that
    /// draws nothing; `None` for the layer's own strokes. The preview's twin of
    /// `Resolved::brush_ink` and `live_brush::hides_strokes`, built once per
    /// preview ([`Self::rebrush`]).
    brushes: FxHashMap<NodeId, Option<PreviewBrush>>,
    /// Each text kind this preview shaped, with its layout ([`Self::shape_once`]).
    shaped: ShapeMemo,
}

/// The layouts a preview shaped, by the kind shaped. A text's layout depends on
/// its kind alone, so a flex pass measuring a text at its slot's size and then
/// applying that size, and every copy following it there, shape it once.
/// Bucketed by a hash of the content and the sizing ([`memo_key`]), so a
/// preview over thousands of texts compares a kind with its few look-alikes,
/// not with every kind before it.
#[derive(Default, Debug)]
struct ShapeMemo(std::sync::Mutex<FxHashMap<u64, Vec<(NodeKind, TextLayout)>>>);

/// [`ShapeMemo`]'s bucket for `text`: its content and its sizing's numbers.
fn memo_key(text: &mastik_core::TextRef<'_>) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = rustc_hash::FxHasher::default();
    text.content.hash(&mut h);
    match *text.sizing {
        mastik_core::TextSizing::Auto => 0u8.hash(&mut h),
        mastik_core::TextSizing::AutoHeight(w) => (1u8, w.to_bits()).hash(&mut h),
        mastik_core::TextSizing::Fixed(s) => {
            (2u8, s.width.to_bits(), s.height.to_bits()).hash(&mut h)
        }
    }
    h.finish()
}

impl Clone for ShapeMemo {
    fn clone(&self) -> Self {
        let held = self.0.lock().unwrap_or_else(|e| e.into_inner()).clone();
        Self(std::sync::Mutex::new(held))
    }
}

impl RenderOverrides {
    /// `kind`'s layout, shaped once per preview whatever asks it; `None` for a
    /// kind that is not text.
    pub(super) fn shape_once(&self, kind: &NodeKind) -> Option<TextLayout> {
        let text = mastik_core::TextRef::of(kind)?;
        let mut memo = self.shaped.0.lock().unwrap_or_else(|e| e.into_inner());
        let bucket = memo.entry(memo_key(&text)).or_default();
        if let Some((_, laid)) = bucket.iter().find(|(k, _)| k == kind) {
            return Some(laid.clone());
        }
        let laid = mastik_core::text::layout(text);
        bucket.push((kind.clone(), laid.clone()));
        Some(laid)
    }
}

impl RenderOverrides {
    /// Whether this preview says nothing — no patched node, no ghost, no ground.
    /// [`Self::chrome`] is deliberately not a term: this asks "is an edit in flight".
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
            && self.ghosts.is_empty()
            && self.order.is_empty()
            && self.ground.is_none()
            && self.brushes.is_empty()
    }

    /// What `id`'s live brush draws under this preview, when the preview changes
    /// it: `Some(None)` for the layer's own strokes, `None` to read `Resolved`.
    pub fn brush_of(&self, id: NodeId) -> Option<Option<&PreviewBrush>> {
        self.brushes.get(&id).map(Option::as_ref)
    }

    /// Each brushed layer whose brush this preview draws, with that brush.
    pub(crate) fn drawn_brushes(&self) -> impl Iterator<Item = (NodeId, NodeId)> + '_ {
        self.brushes
            .iter()
            .filter_map(|(user, b)| Some((*user, b.as_ref()?.of)))
    }

    /// Every brushed layer whose brush this preview reaches, its own link written
    /// or its path or brush moved or reshaped, built again from the preview's
    /// geometry. A layer whose brush ink moves is marked moved, so the walk does
    /// not cull it against its committed ink.
    fn rebrush(&mut self, doc: &Document, res: &Resolved) {
        if self.is_empty() && self.links.is_empty() {
            return;
        }
        let touched: FxHashSet<NodeId> = self.touched().collect();
        // The touched nodes and their ancestors: a brush among them is itself
        // touched, or holds a touched layer.
        let mut up: FxHashSet<NodeId> = FxHashSet::default();
        for id in &touched {
            for a in doc.self_and_ancestors(*id) {
                if !up.insert(a) {
                    break;
                }
            }
        }
        let moved = |at: Option<NodeId>| {
            at.into_iter()
                .flat_map(|a| doc.self_and_ancestors(a))
                .any(|a| touched.contains(&a))
        };
        let users: Vec<(NodeId, Option<mastik_core::live_brush::BrushLink>)> = res
            .brushed()
            .filter(|(user, _)| !self.links.contains_key(user))
            .map(|(user, _)| (user, doc.get(user).and_then(|n| n.brush())))
            .chain(self.links.iter().map(|(u, l)| (*u, *l)))
            .collect();
        for (user, link) in users {
            let written = self.links.contains_key(&user);
            let reached = |l: &mastik_core::live_brush::BrushLink| {
                up.contains(&l.of) || moved(Some(l.of)) || moved(Some(user))
            };
            if !written && !link.as_ref().is_some_and(reached) {
                continue;
            }
            // The ink is kept in the layer's own space, bent from the brush's
            // own outline, so a link only moved (layer and brush each shaped as
            // committed, turned and scaled as committed) draws its committed ink.
            let kept = !written
                && link.is_some_and(|l| {
                    self.only_moved(doc, res, user) && self.only_moved(doc, res, l.of)
                });
            // A link that shows takes the strokes' place, drawing or not.
            let drawn = link.filter(|l| l.shows_in(doc)).map(|l| PreviewBrush {
                of: l.of,
                ink: match kept {
                    true => res.brush_ink(user).cloned(),
                    false => mastik_core::live_brush::ink_with(
                        doc,
                        user,
                        l,
                        &|n| self.world_transform(doc, res, n),
                        &|n| self.drawn_path(doc, res, n),
                    )
                    .map(Arc::new),
                },
            });
            self.brushes.insert(user, drawn);
            self.moved.insert(user);
        }
    }

    /// Whether this preview at most moves `id`: its outline as committed, and its
    /// world transform the committed one but for its translation.
    fn only_moved(&self, doc: &Document, res: &Resolved, id: NodeId) -> bool {
        if self.boolean.contains_key(&id) || self.get(id).is_some_and(|o| o.kind.is_some()) {
            return false;
        }
        let (Some(now), Some(was)) = (self.world_transform(doc, res, id), res.world_transform(id))
        else {
            return false;
        };
        let (a, b) = (now.as_coeffs(), was.as_coeffs());
        a[..4].iter().zip(&b[..4]).all(|(p, q)| p == q)
    }

    /// `id`'s outline in its own space as this preview draws it.
    fn drawn_path(&self, doc: &Document, res: &Resolved, id: NodeId) -> Option<kurbo::BezPath> {
        if let Some(path) = self.boolean.get(&id) {
            return Some(path.clone());
        }
        match self.get(id).and_then(|o| o.kind.as_ref()) {
            Some(kind) => mastik_core::geometry::local_path(kind),
            None => res.local_path(doc, id),
        }
    }

    /// Every document node whose drawing this preview can change: the patched,
    /// the moved, the leaving, the reshaped booleans, the reordered parents and
    /// their children, every ghost's parent (the view's too), and the chrome's
    /// layer. The walk reads nothing else off a preview but the view fields
    /// (outline, level of detail, exact), so every other node draws as committed.
    pub fn touched(&self) -> impl Iterator<Item = NodeId> + '_ {
        let ghosts = self.ghosts.iter().chain(self.view_ghosts());
        self.nodes
            .keys()
            .chain(self.order.keys())
            .chain(self.order.values().flatten())
            .chain(&self.moved)
            .chain(&self.escaping)
            .chain(self.boolean.keys())
            .chain(ghosts.map(|g| &g.parent))
            .chain(self.chrome.iter().map(|(id, _)| id))
            .copied()
    }

    /// The nodes this preview patches, reorders, rebrushes or hangs a ghost off —
    /// the roots of what it changes, without the descendants a move carries along.
    pub fn patched(&self) -> impl Iterator<Item = NodeId> + '_ {
        let ghosts = self.ghosts.iter().chain(self.view_ghosts());
        self.nodes
            .keys()
            .chain(self.order.keys())
            .chain(self.brushes.keys())
            .chain(ghosts.map(|g| &g.parent))
            .copied()
    }

    /// `parent`'s children in the order this preview gives them, where it
    /// reorders them — `None` for the committed order.
    pub fn children_of(&self, parent: NodeId) -> Option<&[NodeId]> {
        self.order.get(&parent).map(Vec::as_slice)
    }

    /// Every flex item this preview **drags**, with where its container will lay
    /// it on release: its world transform there and its box in its own space.
    ///
    /// The insertion indicator's one source: the item is drawn under the pointer, so
    /// the slot [`Self::flex_relayout`] computes for it is otherwise discarded.
    pub fn landings(&self) -> &[(NodeId, Affine, kurbo::Rect)] {
        &self.landing
    }

    /// The grid container `id` as **this preview** lays it — its tracks and its
    /// items' areas ([`mastik_core::container::laid_grid`] over the patched
    /// fields), `None` where it is not a grid.
    ///
    /// The canvas's track lines' one source, so a container being resized re-lays
    /// them against the box the gesture draws rather than the one on disk.
    /// `build::laid_grid` lays through the stored document and differs for a grid
    /// pinned in a parent drawn at another size than it stores.
    pub fn laid_grid(
        &self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
    ) -> Option<mastik_core::container::LaidGrid> {
        mastik_core::container::laid_grid(&PreviewView { doc, ov: self, res }, id)
    }

    /// The ground this preview asks for on `page` (`Some(None)` for no colour of
    /// its own), if it touches that page's ground at all.
    pub fn ground(&self, page: NodeId) -> Option<Option<Color>> {
        self.ground.filter(|(p, _)| *p == page).map(|(_, c)| c)
    }

    pub fn get(&self, id: NodeId) -> Option<&NodeOverride> {
        self.nodes.get(&id)
    }

    /// Drop the fills a paint override would draw on `id`: a paint override
    /// carries the whole paint, so a reader drawing a copy without `id`'s fills
    /// would otherwise get them back.
    pub fn clear_fills(&mut self, id: NodeId) {
        if let Some(p) = self.nodes.get_mut(&id).and_then(|o| o.paint.as_mut()) {
            p.fills.clear();
        }
    }

    /// Whether this preview gives any layer a mode or a shadow that blends, or
    /// adds a ghost that does — what `Resolved::blends_within` cannot know.
    pub fn blends(&self) -> bool {
        let patched = self.nodes.values().any(|o| {
            o.blend.is_some_and(crate::scene::blends)
                || o.effects
                    .as_deref()
                    .is_some_and(crate::scene::shadows_blend)
        });
        patched
            || self
                .ghosts
                .iter()
                .chain(self.view_ghosts())
                .any(|g| crate::scene::ghost_blends(&g.node))
    }

    /// Whether `id` sits in a subtree the gesture is moving, so its cached
    /// world bounds cannot be trusted for culling.
    pub fn moved(&self, id: NodeId) -> bool {
        self.moved.contains(&id)
    }

    /// Draw `id` outside its parent's clip, in its own place in the tree.
    ///
    /// Set exactly when the drop would take the layer out of that frame (the
    /// threshold belongs to `canvas::frame_covering`), so a shape rendering in full
    /// means "release now and it leaves". Z-order is untouched: the parent's clip
    /// layer is closed and reopened around this child. Set from the gesture, never
    /// derived from overrides — a resize also gives a child a transform override
    /// and must stay clipped.
    pub fn escape_clip(&mut self, id: NodeId) {
        self.escaping.insert(id);
    }

    /// Whether `id` is on its way out of its parent's clip.
    pub fn escapes_clip(&self, id: NodeId) -> bool {
        self.escaping.contains(&id)
    }

    /// Whether anything, a layer or the ghosts, draws outside its parent's clip.
    pub fn any_escapes_clip(&self) -> bool {
        !self.escaping.is_empty() || self.escaping_ghosts
    }

    /// The ghosts are leaving their parent frame too, like [`Self::escape_clip`].
    /// One switch for all of them: only Alt-drag carries and moves a ghost, and a
    /// shape being created is drawn inside its frame, where clipping is the truth.
    pub fn escape_clip_ghosts(&mut self) {
        self.escaping_ghosts = true;
    }

    /// Whether the ghosts draw outside their parent's clip.
    pub fn ghosts_escape_clip(&self) -> bool {
        self.escaping_ghosts
    }

    /// The ghosts hanging off `parent` — the preview's, and the view's (the
    /// chrome one, the onion skin) — in one iterator so the z-ordered draw loop
    /// and the cull cover all of them.
    pub fn ghosts_of(&self, parent: NodeId) -> impl Iterator<Item = &Ghost> {
        self.ghosts
            .iter()
            .chain(self.view_ghosts())
            .filter(move |g| g.parent == parent)
    }

    /// The ghosts the preview's own edit hangs off `parent` that the commit
    /// leaves there: what an outline made of `parent`'s children (a group's
    /// shape mask, its backdrop) takes in. Never the view's, nor ones leaving
    /// the parent's clip, which land elsewhere.
    pub fn landing_ghosts_of(&self, parent: NodeId) -> impl Iterator<Item = &Ghost> {
        let leaving = self.escaping_ghosts;
        self.ghosts
            .iter()
            .filter(move |g| !leaving && g.parent == parent)
    }

    /// The ghosts a view installs rather than an edit: the chrome ghost and
    /// the onion skin.
    fn view_ghosts(&self) -> impl Iterator<Item = &Ghost> {
        self.chrome.iter().map(|(_, g)| g).chain(self.onion.iter())
    }

    /// `parent`'s children as the preview draws them, bottom first: the preview's
    /// order where it reorders them, and each ghost inserted at its
    /// [`Ghost::index`] in the order the ghosts were added, which is how the
    /// commit applies them. The indices need not ascend (copies picked top first);
    /// one past the end appends.
    pub(crate) fn merged_children<'a>(
        &'a self,
        doc: &'a Document,
        parent: NodeId,
    ) -> Vec<Slot<'a>> {
        let children = self
            .children_of(parent)
            .or_else(|| doc.get(parent).map(mastik_core::Node::children))
            .unwrap_or_default();
        let mut out: Vec<Slot<'a>> = children.iter().copied().map(Slot::Child).collect();
        for ghost in self.ghosts_of(parent) {
            out.insert(ghost.index.min(out.len()), Slot::Ghost(ghost));
        }
        out
    }

    /// Draw `generated` in place of chart `chart`'s parts: its committed children
    /// hidden through the child-order patch, the new parts as ghosts in their
    /// order. A scrubbed chart option previews this way, since a patch cannot add
    /// a tick or a bar.
    pub fn replace_chart(&mut self, chart: NodeId, generated: &mastik_core::chart::Generated) {
        /// The actor the preview's part ids are minted under: ids no document
        /// holds, read only by the scene walk.
        const PREVIEW_ACTOR: u64 = 0xC4A3;
        let mut ids = mastik_core::IdSource::new(PREVIEW_ACTOR);
        let parts = &generated.parts;
        fn under(
            parts: &[mastik_core::chart::Part],
            parent: Option<mastik_core::chart::PartKey>,
            ids: &mut mastik_core::IdSource,
        ) -> Vec<GhostNode> {
            parts
                .iter()
                .filter(|p| p.parent == parent)
                .map(|p| {
                    let mut g =
                        GhostNode::leaf(ids.mint(), p.transform, p.kind.clone(), shaped(&p.kind));
                    g.paint = Paint {
                        fills: mastik_core::item::keyed_by_position(p.fills.clone()),
                        strokes: mastik_core::item::keyed_by_position(p.strokes.clone()),
                    };
                    g.opacity = p.opacity;
                    g.children = under(parts, Some(p.key), ids);
                    g
                })
                .collect()
        }
        self.order.insert(chart, Vec::new());
        self.ghosts.retain(|g| g.parent != chart);
        // Past another chart's preview parts, so two charts previewed together
        // never share an id.
        fn last_seq(n: &GhostNode) -> u64 {
            let own = if n.id.actor == PREVIEW_ACTOR {
                n.id.seq
            } else {
                0
            };
            n.children.iter().map(last_seq).fold(own, u64::max)
        }
        let taken = self.ghosts.iter().map(|g| last_seq(&g.node)).max();
        ids.skip_to(taken.map_or(1, |s| s + 1));
        self.chart_parts.retain(|_, c| *c != chart);
        fn own(n: &GhostNode, chart: NodeId, out: &mut FxHashMap<NodeId, NodeId>) {
            out.insert(n.id, chart);
            for c in &n.children {
                own(c, chart, out);
            }
        }
        for (index, node) in under(parts, None, &mut ids).into_iter().enumerate() {
            own(&node, chart, &mut self.chart_parts);
            self.ghosts.push(Ghost {
                parent: chart,
                index,
                node,
            });
        }
    }

    /// The node whose modes a ghost's bound paint reads in: a previewed chart
    /// part's chart, else the ghost itself (in no document, so the default mode).
    pub(crate) fn paint_owner(&self, ghost: NodeId) -> NodeId {
        self.chart_parts.get(&ghost).copied().unwrap_or(ghost)
    }

    /// Install (or clear) the mode's explanatory artwork — see [`Self::chrome`].
    /// `glued` is the layer the ghost is a continuation of, and the ghost itself;
    /// `None` clears it.
    pub fn set_chrome_ghost(&mut self, glued: Option<(NodeId, Ghost)>) {
        self.chrome = glued;
    }

    /// The mode's explanatory artwork and the layer it is glued to, if any — see
    /// [`Self::chrome`].
    pub fn chrome_ghost(&self) -> Option<&(NodeId, Ghost)> {
        self.chrome.as_ref()
    }

    /// Install the onion skin's copies, or none, under the caller's `stamp` for
    /// them — see [`Self::onion`].
    pub fn set_onion(&mut self, stamp: u64, ghosts: Arc<[Ghost]>) {
        self.onion_stamp = stamp;
        self.onion = ghosts;
    }

    /// The stamp the onion skin's copies were installed under — see
    /// [`Self::onion_stamp`].
    pub fn onion_stamp(&self) -> u64 {
        self.onion_stamp
    }

    /// Turn outline view on with `ink` as its colour, or off — see
    /// [`Self::outline`].
    pub fn set_outline(&mut self, ink: Option<Color>) {
        self.outline = ink;
    }

    /// Outline mode's ink, `None` when the artwork draws as itself.
    pub fn outline(&self) -> Option<Color> {
        self.outline
    }

    /// Turn the screen's level of detail on or off — see [`Self::detail`].
    pub fn set_level_of_detail(&mut self, on: bool) {
        self.detail = on;
    }

    /// Whether the walk may drop what the device cannot show — see
    /// [`Self::detail`].
    pub fn level_of_detail(&self) -> bool {
        self.detail
    }

    /// Turn pixel snapping off for every node, or back on — see [`Self::exact`].
    pub fn set_exact(&mut self, on: bool) {
        self.exact = on;
    }

    /// Whether `id` is exempt from device-pixel snapping, of its box
    /// (`scene::snapped_box_world`) and of its strokes (`scene::strokes_snap`).
    ///
    /// Everything is under [`Self::exact`]. Otherwise exactly two things are, and
    /// together (§15 D272): the chrome ghost and the layer it is glued to.
    /// Snapping rounds two rectangles of different sizes differently, which slid
    /// the crop offcut against its picture by a device pixel; the layer's rounding
    /// is computed deep in the walk, so the two agree only by both opting out (at
    /// the cost of the seam mitigation on that layer). Derived from
    /// [`Self::chrome`] so the pair cannot come apart.
    pub fn unsnapped(&self, id: NodeId) -> bool {
        self.exact
            || self
                .chrome
                .as_ref()
                .is_some_and(|(node, g)| *node == id || g.node.id == id)
    }

    /// The local transform to draw `id` with: a ghost's first (`absorb` writes a
    /// ghost's `SetTransform` into the ghost, so it has no override entry), then the
    /// override, then the *used* local, where container layout placed the node.
    pub fn transform_of(&self, doc: &Document, res: &Resolved, id: NodeId) -> Affine {
        if let Some(g) = self.ghost(id) {
            return g.transform;
        }
        self.get(id)
            .and_then(|o| o.transform)
            .or_else(|| res.used_local(doc, id))
            .unwrap_or(Affine::IDENTITY)
    }

    /// The children `id` has as far as a boolean evaluated over it is concerned: its
    /// committed ones, plus any ghost this preview has parented to it.
    ///
    /// The ghost is a real operand: an Alt-dragged copy of an operand inside a
    /// boolean joins the operation on release, so the preview combines it too.
    ///
    /// In the order the walk draws them ([`Self::merged_children`]), which is the
    /// commit's. The fold order must match: `Exclude` over many operands changes
    /// its result measurably when one operand moves to the end of the fold, and a
    /// `Subtract` reads its base off the first operand.
    fn operand_children(&self, doc: &Document, id: NodeId) -> Vec<NodeId> {
        if let Some(g) = self.ghost(id) {
            return g.children.iter().map(|c| c.id).collect();
        }
        self.merged_children(doc, id)
            .into_iter()
            .map(|slot| match slot {
                Slot::Child(c) => c,
                Slot::Ghost(g) => g.node.id,
            })
            .collect()
    }

    /// Whether `id` is visible, ghosts included.
    fn operand_visible(&self, doc: &Document, id: NodeId) -> bool {
        if let Some(g) = self.ghost(id) {
            return g.visible;
        }
        self.get(id)
            .and_then(|o| o.visible)
            .unwrap_or_else(|| doc.shown(id))
    }

    /// The world transform `id` would have, composed through any overridden
    /// ancestors. Falls back to the resolved value when nothing on the chain is
    /// overridden, which is both faster and bit-identical.
    pub fn world_transform(&self, doc: &Document, res: &Resolved, id: NodeId) -> Option<Affine> {
        if self.is_empty() {
            return res.world_transform(id);
        }
        let mut chain = Vec::new();
        let mut cursor = Some(id);
        while let Some(c) = cursor {
            chain.push(c);
            cursor = doc.get(c)?.parent();
        }
        let mut world = Affine::IDENTITY;
        for node in chain.iter().rev() {
            world *= self.transform_of(doc, res, *node);
        }
        Some(world)
    }

    /// A prototype's play patches as one preview over the played copy: each
    /// patch's transform, box size, corner radii, opacity, visibility, paint and
    /// effects as the node's override. No layout runs: play has laid out both ends of what it moves.
    pub fn from_play(doc: &Document, res: &Resolved, patches: &[mastik_play::Patch]) -> Self {
        let mut out = Self::default();
        for p in patches {
            if let Some(t) = p.transform {
                out.place(doc, p.node, t);
            }
            if (p.size.is_some() || p.radii.is_some())
                && let Some(mut kind) = res.used_kind(doc, p.node).cloned()
            {
                let mut changed = false;
                if let (Some(size), Some(s)) = (p.size, kind.box_size_mut()) {
                    *s = size;
                    changed = true;
                }
                if let Some(radii) = p.radii {
                    changed |= kind.set_corner_radii(radii);
                }
                if changed {
                    out.set_kind(doc, res, p.node, kind);
                    out.entry(p.node).laid_out = true;
                    out.mark_moved(doc, p.node);
                }
            }
            if let Some(effects) = &p.effects {
                out.entry(p.node).effects = Some(effects.clone());
                // A growing shadow reaches past the bounds the node was culled by.
                out.mark_moved(doc, p.node);
            }
            if let Some(paint) = &p.paint {
                out.set_paint(p.node, paint.clone());
            }
            if p.opacity.is_some() || p.visible.is_some() {
                let entry = out.entry(p.node);
                entry.opacity = p.opacity.or(entry.opacity);
                entry.visible = p.visible.or(entry.visible);
            }
            // A shown or hidden operand re-cuts its boolean, which the pass
            // seeds from what moved.
            if p.visible.is_some() {
                out.mark_moved(doc, p.node);
            }
        }
        // The passes the canvas playhead's preview runs, so play draws a keyed
        // operand's boolean and a live brush's ink as the canvas does.
        out.reevaluate_booleans(doc, res);
        out.rebrush(doc, res);
        out
    }

    /// Draw `id` under the local transform `local`, it and everything under it
    /// uncullable by its stale bounds.
    pub(crate) fn place(&mut self, doc: &Document, id: NodeId, local: Affine) {
        self.entry(id).transform = Some(local);
        self.mark_moved(doc, id);
        let mut stack = vec![id];
        while let Some(current) = stack.pop() {
            if self.placed.insert(current)
                && let Some(node) = doc.get(current)
            {
                stack.extend(node.children().iter().copied());
            }
        }
    }

    /// `bounds`, `id`'s committed bounds in page space, carried to where this
    /// preview draws it, when a placement alone moved it: its world transform
    /// here composed with the inverse of the committed one. `None` when anything
    /// else may have changed its shape (its kind, layout, paint, effects or text,
    /// or a boolean's outline), so the walk does not cull it on stale bounds.
    pub fn placed_bounds(
        &self,
        doc: &Document,
        res: &Resolved,
        id: NodeId,
        bounds: kurbo::Rect,
    ) -> Option<kurbo::Rect> {
        if !self.placed.contains(&id) || self.boolean.contains_key(&id) {
            return None;
        }
        if let Some(o) = self.nodes.get(&id) {
            let reshaped = o.kind.is_some()
                || o.laid_out
                || o.paint.is_some()
                || o.effects.is_some()
                || o.text.is_some()
                || o.insets.is_some()
                || o.display.is_some()
                || o.spacing_vars.is_some()
                || o.item.is_some()
                || o.frame.is_some()
                || o.stretch.is_some();
            if reshaped {
                return None;
            }
        }
        let delta = self.world_transform(doc, res, id)? * res.world_transform(id)?.inverse();
        Some(delta.transform_rect_bbox(bounds))
    }

    /// Project a pending transaction onto the derived layer.
    ///
    /// `None` means the transaction cannot be previewed this way and the caller
    /// should not show a preview at all — better a missing preview than one
    /// that disagrees with the edit it claims to show.
    pub fn from_transaction(doc: &Document, res: &Resolved, tx: &Transaction) -> Option<Self> {
        Self::from_transaction_shaped(doc, res, tx, None)
    }

    /// [`Self::from_transaction`] where the caller has **already shaped** one
    /// node's text (a live text session, whose `TextEdit` just shaped it), so the
    /// preview does not shape it a second time per keystroke.
    ///
    /// `shaped` must be the layout of the kind this transaction produces for that
    /// node, or the canvas draws one thing and every measurement reads another.
    pub fn from_transaction_shaped(
        doc: &Document,
        res: &Resolved,
        tx: &Transaction,
        shaped: Option<(NodeId, TextLayout)>,
    ) -> Option<Self> {
        Self::from_transaction_following(doc, res, tx, &Transaction::default(), shaped)
    }

    /// [`Self::from_transaction_shaped`] with `follows` — a main's edit written
    /// onto its instances' copies (`mastik_core::propagate`, §5.3d's build step 6) —
    /// absorbed after `tx` and **laid out, never taken for the hand's own**.
    ///
    /// `tx` is the gesture: a `SetTransform` in it is where the pointer wants a
    /// layer drawn, so [`Self::flex_relayout`] and [`Self::relayout`] leave it there.
    /// A follow is the main's value carried onto a copy, which the commit draws
    /// where the copy's own container places it.
    pub fn from_transaction_following(
        doc: &Document,
        res: &Resolved,
        tx: &Transaction,
        follows: &Transaction,
        shaped: Option<(NodeId, TextLayout)>,
    ) -> Option<Self> {
        Self::from_transaction_posed(doc, res, tx, follows, shaped, &FxHashSet::default())
    }

    /// [`Self::from_transaction_following`] with `posed`, the layers a timeline
    /// poses at the playhead: each one's `SetTransform` is where the player draws
    /// it, offset and turn about its pivot over its laid-out place, so no layout
    /// pass re-lays it, even turned or scaled, and it is no drag with a landing.
    pub fn from_transaction_posed(
        doc: &Document,
        res: &Resolved,
        tx: &Transaction,
        follows: &Transaction,
        shaped: Option<(NodeId, TextLayout)>,
        posed: &FxHashSet<NodeId>,
    ) -> Option<Self> {
        let mut out = Self {
            prepared_text: shaped,
            ..Self::default()
        };
        // A preview that carries copies is a round of the ghosts kept; one that
        // carries none leaves them be.
        if (tx.0.iter().chain(&follows.0)).any(|op| matches!(op, Operation::InsertSubtree { .. })) {
            crate::ghost::next_ghost_round();
        }
        for op in tx.0.iter().chain(&follows.0) {
            out.absorb(doc, res, op)?;
        }
        // Cleared before anything can observe it — see the field.
        out.prepared_text = None;
        // Before the booleans, which read the transforms these can change — and the
        // flex pass before the insets one, so a pinned child is placed against the
        // box its container's layout has just given it.
        let dragged = out.flex_relayout(doc, res, tx, posed);
        out.relayout(doc, res, tx);
        // The dragged items' landings last, once both passes have placed their containers.
        for (id, placed) in dragged.into_iter().filter(|(id, _)| !posed.contains(id)) {
            if let Some(landing) = out.landing_of(doc, res, id, &placed) {
                out.landing.push(landing);
            }
        }
        out.reevaluate_booleans(doc, res);
        // Last: a brush reads the outlines and places everything above settles.
        out.rebrush(doc, res);
        Some(out)
    }
}
