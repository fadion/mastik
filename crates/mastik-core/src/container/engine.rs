//! The layout engine: the `LayoutView` a tree is read through, the chain and
//! root rules that decide what a change re-lays, and the one taffy tree
//! (`FlexTree`) that lays flex and grid containers alike.

use super::*;

/// The largest grow or shrink factor handed to taffy: far past any designed
/// ratio, and summed over a line's items it stays finite in `f32`.
const FLEX_FACTOR_MAX: f64 = 1e6;

/// The questions the layout engine asks of a tree — answered from the committed
/// document by `Resolved`, and from a preview's overrides by `RenderOverrides`,
/// so the two run one layout rather than two (`boolean::Operands`' shape).
///
/// Every answer but three is a **specified** value — the kind with its stored
/// size, the transform as typed — because layout is what turns specified into
/// used. The three: [`Self::parent_box`], the *used* box a pinned root is
/// stretched against (§15 D933); and [`Self::measured`] and
/// [`Self::content_widths`], a text's measurements, which a view may answer from
/// a memo of the same answers (§15 D936). ⚠️ **"Specified" has bindings resolved
/// in it**: [`Self::display`] answers a layout's bound gaps and padding at their
/// variables' numbers (§15 D1058) and [`Self::visible`] a bound visibility at
/// its variable's value (§15 D1059) — never the literal a binding stands in for.
pub trait LayoutView {
    fn parent(&self, id: crate::NodeId) -> Option<crate::NodeId>;
    fn children(&self, id: crate::NodeId) -> Vec<crate::NodeId>;
    fn kind(&self, id: crate::NodeId) -> Option<NodeKind>;
    /// Borrowed where it can be, since grid (§15 D914): a grid's track list is a
    /// `Vec`, and most callers only ask whether there is a layout at all. **Owned
    /// where a gap or a padding is bound** (§15 D1058): the answer is the layout
    /// as it is laid out, its bound slots resolved
    /// (`crate::Document::resolved_display`), never the literal 0 they hold.
    fn display(&self, id: crate::NodeId) -> Option<std::borrow::Cow<'_, Display>>;
    fn item(&self, id: crate::NodeId) -> LayoutItem;
    fn insets(&self, id: crate::NodeId) -> Insets;
    fn visible(&self, id: crate::NodeId) -> bool;
    fn mask(&self, id: crate::NodeId) -> bool;
    fn local(&self, id: crate::NodeId) -> Affine;
    /// Whether `id` has width queries, so a layout laying it out contains its
    /// inline size as CSS lays `container-type: inline-size`. False by default,
    /// for a view with no queries.
    fn contained(&self, id: crate::NodeId) -> bool {
        let _ = id;
        false
    }
    /// The box a pinned child of `id`'s parent is placed against — the parent
    /// frame's **used** size, or a laid group's box — `None` for a parent with no
    /// edges. What [`lay_out`] stretches a pinned layout root to (§15 D933).
    ///
    /// The default reads the parent's stored frame size, which is its used size
    /// unless something laid out or stretched the parent itself; a view that knows
    /// the used geometry (`Resolved`'s pass, the renderer's preview) answers from
    /// it, and must, or a frame nested in a stretched frame is laid at the wrong
    /// width.
    fn parent_box(&self, id: crate::NodeId) -> Option<Size> {
        match self.kind(self.parent(id)?)? {
            NodeKind::Artboard { size, .. } => Some(size),
            _ => None,
        }
    }
    /// The size the layout root `id` is drawn at as its share of a plain group
    /// stretched by insets ([`root_in_stretch`], laid again there by
    /// [`relaid_at_share`]); `None` outside such a group. The default knows no
    /// used geometry; a view that does answers it, or [`laid_grid`] lays such a
    /// grid at its stored size while it is drawn at its share.
    fn share_size(&self, id: crate::NodeId) -> Option<Size> {
        let _ = id;
        None
    }
    /// `id`'s box drawn as `kind` — its own kind, or its own kind at another text
    /// sizing, which is all the layout pass ever asks — `geometry::local_bounds`.
    ///
    /// **A method so a view can remember it** (§15 D936): a text node's box is a
    /// shape, and a pass asks it several times, at several widths, every time the
    /// pass runs — which is every commit under the node's chain root, a nudge
    /// included. A text node's measurement depends on nothing outside its own node
    /// (§15 D590), so `Resolved`'s view keeps the answers across commits and
    /// forgets a node's when the node is dirtied.
    fn measured(&self, id: crate::NodeId, kind: &NodeKind) -> Option<Rect> {
        let _ = id;
        geometry::local_bounds(kind, None)
    }
    /// `id`'s text min- and max-content widths ([`crate::text::content_widths`]),
    /// for `kind`, its own kind — [`Self::measured`]'s reason for being a method.
    fn content_widths(&self, id: crate::NodeId, kind: &NodeKind) -> Option<(f64, f64)> {
        let _ = id;
        crate::node::TextRef::of(kind).map(crate::text::content_widths)
    }
    /// `id`'s first line's baseline drawn as `kind`, down from the top of its box
    /// — what a text leaf reports to the engine for `baseline` alignment (§15
    /// D939). `None` for a kind with no lines, which CSS synthesizes from the box's
    /// bottom edge. [`Self::measured`]'s reason for being a method.
    fn first_baseline(&self, id: crate::NodeId, kind: &NodeKind) -> Option<f64> {
        let _ = id;
        let layout = crate::text::layout(crate::node::TextRef::of(kind)?);
        layout.baselines.first().map(|b| b - layout.origin.y)
    }
}

/// Whether `kind` can be a layout container, flex or grid: a frame, or a group
/// (§15 D869).
pub fn is_container(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Artboard { .. } | NodeKind::Group)
}

/// Whether `id` takes part in its container's flow: visible, not a mask, and not
/// taken out by insets (which place it absolutely, `position: absolute`'s
/// reading, §15 D874). **A hidden layer leaves the flow** — CSS's `display: none`
/// rather than `visibility: hidden`, the design-tool reading of an eye switched
/// off: the session's default in §15 D875, **ruled by the maintainer in §15
/// D881**, when the Item card came to say so in words. A slice is never in the
/// flow: it is placed absolutely, over whatever it exports.
pub fn in_flow(view: &dyn LayoutView, id: crate::NodeId) -> bool {
    view.visible(id)
        && !view.mask(id)
        && !view.insets(id).is_authored()
        && !matches!(view.kind(id), Some(NodeKind::Slice { .. }))
}

/// Whether `id` is a **replaced element** to the layout engine (§15 D872) — what
/// `FlexTree::push` makes a `Leaf::Replaced`: anything but text and a container
/// with a layout of its own. Asked where CSS treats the two differently, which is
/// grid's `normal` (§15 D915).
pub fn is_replaced(view: &dyn LayoutView, id: crate::NodeId) -> bool {
    match view.kind(id) {
        Some(NodeKind::Text { .. }) | None => false,
        Some(k) => !(is_container(&k) && view.display(id).is_some()),
    }
}

/// Whether `id`'s parent lays its children out — a frame or a group with a
/// `display`.
pub fn parent_lays_out(view: &dyn LayoutView, id: crate::NodeId) -> bool {
    view.parent(id).is_some_and(|p| {
        view.display(p).is_some() && view.kind(p).is_some_and(|k| is_container(&k))
    })
}

/// Whether a container that lays its children out sits above `id`: its parent,
/// or one reached through groups and booleans with no layout of their own. Each
/// of those is measured from its children, so a change to `id`'s box resizes the
/// laid-out item and moves its siblings ([`chain_root`]'s climb).
pub fn lays_out_above(view: &dyn LayoutView, id: crate::NodeId) -> bool {
    let mut cursor = id;
    while let Some(parent) = view.parent(cursor) {
        if parent_lays_out(view, cursor) {
            return true;
        }
        if !matches!(
            view.kind(parent),
            Some(NodeKind::Group | NodeKind::Boolean { .. })
        ) {
            return false;
        }
        cursor = parent;
    }
    false
}

/// Whether `id` roots a layout pass: a container with a layout that is **not**
/// itself laid out by one — the top of a chain of nested layout containers, which
/// [`lay_out`] lays out whole.
pub fn is_layout_root(view: &dyn LayoutView, id: crate::NodeId) -> bool {
    view.display(id).is_some()
        && view.kind(id).is_some_and(|k| is_container(&k))
        && !(parent_lays_out(view, id) && in_flow(view, id))
}

/// The topmost layout root a change to `id` has to re-lay — `id` itself, or the
/// topmost container above it along an unbroken chain of in-flow items. **The
/// widening step 1 owed**: under flex a node moves when a sibling grows, so a
/// change to any item re-lays its whole chain from here.
///
/// ⚠️ **Not always the only pass that places `id`** (§15 D911): since the chain
/// climbs through plain groups (below), a layout nested in one between `id` and
/// the answer is a root of its own, which this root's pass stops short of. A
/// caller re-laying a change runs every layout root on the way up too.
///
/// ⚠️ **The first hop counts for any child of a flex container, in flow or not**:
/// a layer pinned, hidden or made a mask *leaves* the flow, and its siblings close
/// up — so a change to it is a change to its container's layout even though, by
/// then, it is not in it — asking the dirty node whether it is in flow would stop
/// at itself. Only the hops above need the container to be in its own parent's
/// flow.
///
/// 🚨 **And the chain runs through a group or a boolean with no layout of its
/// own** (§15 D899): such a node is one atomic box to its container, measured
/// from its children ([`atomic_box`]), so moving a shape inside it resizes it and
/// reflows the row it sits in. Stopping there would leave `update` re-laying
/// nothing — a rect moved inside a plain group in a flex column, the group's slot
/// stale until a rebuild. **The
/// climb only counts if it reaches a layout**: `root` moves only on a hop into a
/// container that lays its children out, so a deep tree of plain groups — an SVG
/// import — still answers the node itself, and an edit there re-derives what it
/// always did.
pub fn chain_root(view: &dyn LayoutView, id: crate::NodeId) -> crate::NodeId {
    let mut root = id;
    let mut cursor = id;
    let mut first = true;
    while let Some(parent) = view.parent(cursor) {
        if parent_lays_out(view, cursor) {
            if !(first || in_flow(view, cursor)) {
                break;
            }
            root = parent;
        } else if !matches!(
            view.kind(parent),
            Some(NodeKind::Group | NodeKind::Boolean { .. })
        ) {
            break;
        }
        // Up one: into the container, or through an atomic box its item is
        // measured by, `root` staying put until a layout is found above it.
        cursor = parent;
        first = false;
    }
    root
}

/// What layout makes of one node: the local transform it is drawn with, the kind
/// it is sized with, and — for a group with a layout — its box. Each `None` means
/// *as specified*.
#[derive(Clone, Debug, PartialEq)]
pub struct Placed {
    pub local: Option<Affine>,
    pub kind: Option<NodeKind>,
    pub frame: Option<Size>,
}

/// Approximately equal on the 1/64 grid layout results land on.
pub(super) fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 1.0 / 128.0
}

/// A flex item's used geometry from where its container laid it (`slot`, in the
/// parent's space) and at what `size` (§15 D867).
///
/// A group with a layout keeps its size as a box ([`Placed::frame`]); a group or
/// a boolean without one is placed whole and keeps its own size; a sized kind is
/// resized to what it was given; text keeps each sizing mode's meaning
/// ([`flexed_text`], §15 D875). Every placement turns about the box's centre, the
/// step-2 rule (§15 D874). `None` when the result is exactly the specified
/// geometry.
pub fn item_placed(
    view: &dyn LayoutView,
    id: crate::NodeId,
    slot: Point,
    size: Size,
) -> Option<Placed> {
    let kind = view.kind(id)?;
    let stored = view.local(id);
    let (used_kind, bx, frame) = match &kind {
        NodeKind::Group if view.display(id).is_some() => {
            (None, Rect::from_origin_size(Point::ZERO, size), Some(size))
        }
        NodeKind::Group | NodeKind::Boolean { .. } => (None, atomic_box(view, id, &kind)?, None),
        NodeKind::Text { .. } => {
            let k = flexed_text(&kind, size, &|k| view.measured(id, k));
            let bx = view.measured(id, &k)?;
            ((k != kind).then_some(k), bx, None)
        }
        _ => {
            let own = geometry::local_bounds(&kind, None)?;
            let stretched = (
                !near(own.width(), size.width),
                !near(own.height(), size.height),
            );
            if (stretched.0 || stretched.1) && can_stretch(&kind) {
                let k = resized(&kind, size, stretched);
                let bx = geometry::local_bounds(&k, None)?;
                (Some(k), bx, None)
            } else {
                (None, own, None)
            }
        }
    };
    let local = placed_at(slot, bx, stored);
    let moved = local
        .as_coeffs()
        .iter()
        .zip(stored.as_coeffs())
        .any(|(a, b)| (a - b).abs() > 1e-9);
    (moved || used_kind.is_some() || frame.is_some()).then_some(Placed {
        local: moved.then_some(local),
        kind: used_kind,
        frame,
    })
}

/// A layout root's size as its own pass made it: a frame asked to hug grows its
/// kind, a group with a layout takes the box. Where the root is *placed* is not
/// the pass's business — that is its parent's (its transform, or insets).
pub fn root_sized(
    view: &dyn LayoutView,
    id: crate::NodeId,
    size: Size,
) -> (Option<NodeKind>, Option<Size>) {
    match view.kind(id) {
        Some(NodeKind::Group) => (None, Some(size)),
        Some(NodeKind::Artboard {
            size: own,
            corner_radii,
            corner_smoothing,
        }) if !near(own.width, size.width) || !near(own.height, size.height) => (
            Some(NodeKind::Artboard {
                size,
                corner_radii,
                corner_smoothing,
            }),
            None,
        ),
        _ => (None, None),
    }
}

/// A layout root inside a group stretched by `stretch`: its share of the
/// group's box, read from the `size` its own pass gave it, as every sibling
/// keeps. A frame answers its resized kind; a group with a layout, whose box is
/// the pass's at its origin, answers its share as its box. `None` for a root
/// with no box.
pub fn root_in_stretch(
    view: &dyn LayoutView,
    id: crate::NodeId,
    stretch: &Stretch,
    stored: Affine,
    size: Size,
) -> Option<Placed> {
    let (kind, frame) = root_sized(view, id, size);
    let own = kind.clone().or_else(|| view.kind(id))?;
    let contents =
        matches!(own, NodeKind::Group).then(|| Rect::from_origin_size(Point::ZERO, size));
    let (local, stretched, inner) = place_in_stretch(stretch, stored, &own, contents)?;
    Some(match inner {
        Some(s) => Placed {
            local: Some(local),
            kind: None,
            frame: Some(s.to.size()),
        },
        None => Placed {
            local: Some(local),
            kind: stretched.or(kind),
            frame,
        },
    })
}

/// `root`'s items laid again at the size `placed` (its [`root_in_stretch`])
/// draws it at, as the browser re-lays a container at its new size; empty where
/// that is the `own` size its pass gave it. The root's own entry is left out:
/// it keeps `own`, which its share is read from.
pub fn relaid_at_share(
    view: &dyn LayoutView,
    root: crate::NodeId,
    own: Size,
    placed: &Placed,
) -> Vec<Laid> {
    let share = match &placed.kind {
        Some(NodeKind::Artboard { size, .. }) => Some(*size),
        _ => placed.frame,
    };
    match share {
        Some(s) if !(near(s.width, own.width) && near(s.height, own.height)) => {
            lay_out_at(view, root, Some((s, (true, true))))
                .into_iter()
                .filter(|l| l.id != root)
                .collect()
        }
        _ => Vec::new(),
    }
}

/// One node's result from [`lay_out`]: where its box's top-left lands in its
/// parent's local space, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Laid {
    pub id: crate::NodeId,
    pub slot: Point,
    pub size: Size,
}

/// Lay out the container `root` — flex or grid — and every container nested in
/// its flow, returning a [`Laid`] for `root` (its size — a container that hugs
/// grows to fit) and for every in-flow node beneath it, each in its parent's space.
///
/// Leaves are measured, not read (§15 D872): a shape's intrinsic size is its
/// geometry, as an image's is, so CSS's automatic minimum keeps it from being
/// squeezed below it; a text node by its sizing mode, each mode meaning what it
/// means outside a container (§15 D875), in a grid cell as in a flex line (§15
/// D913's first ruling); a group or a boolean without a layout
/// as one atomic box, its children's union. Results come back on the 1/64 px grid
/// ([`quantize`]).
///
/// 🚨 **A root pinned by two insets on an axis is laid at the size they give it**
/// (§15 D933) — CSS's absolutely positioned container, as wide as the space
/// between its insets, its items justified in that width. The pass ran at the
/// stored size and [`place`] stretched the box afterwards, so a header pinned left
/// and right was drawn across the page with its items laid where they were at the
/// width it was first drawn at, while its own pinned children followed the
/// stretched edge. So the root is laid once at its own size, placed against
/// [`LayoutView::parent_box`] the way `Resolved` will place it, and laid again at
/// the placed size where the two differ. **Stretch wins over hug**: a root asked
/// to hug (`fit-content`) and pinned on both sides is laid at the stretched size,
/// which is the size [`place`] has always drawn it at (§15 D874's both-insets
/// rule) — CSS's `fit-content` would keep the hug, and the difference is recorded
/// there. Only the axes the insets size are held in the second pass: a hugging
/// side with one inset or none hugs again at the new width, as a wrapped row does.
pub fn lay_out(view: &dyn LayoutView, root: crate::NodeId) -> Vec<Laid> {
    let out = lay_out_at(view, root, None);
    match pinned_size(view, root, &out) {
        Some(pinned) => lay_out_at(view, root, Some(pinned)),
        None => out,
    }
}

/// The size a pinned layout root's insets stretch it to, where that differs from
/// the size its own pass in `out` gave it — [`lay_out`]'s second pass, or `None`
/// — with the axes that size holds: those two insets stretch, and one a ratio
/// derives from them.
fn pinned_size(
    view: &dyn LayoutView,
    root: crate::NodeId,
    out: &[Laid],
) -> Option<(Size, (bool, bool))> {
    let insets = view.insets(root);
    if !insets.is_authored() {
        return None;
    }
    let frame = view.parent_box(root)?;
    let own = out.iter().find(|l| l.id == root)?.size;
    let (kind, _) = root_sized(view, root, own);
    let kind = match kind {
        Some(k) => k,
        None => view.kind(root)?,
    };
    let ratio = view.item(root).aspect_ratio;
    let (_, placed) = place(&insets, frame, view.local(root), &kind, ratio)?;
    let NodeKind::Artboard { size, .. } = placed? else {
        return None;
    };
    let changed = (!near(size.width, own.width), !near(size.height, own.height));
    if !(changed.0 || changed.1) {
        return None;
    }
    let by_insets = insets.stretched_axes(&kind);
    Some((size, (by_insets.0 || changed.0, by_insets.1 || changed.1)))
}

/// The root's style held at a placed `size` on each `definite` axis — what an
/// absolutely positioned box between two insets is — its min and max set aside
/// there, since [`place`] draws the box without them, so the items are laid in
/// the box drawn around them. Every other axis keeps the root's own style.
fn pin_root(style: &mut taffy::Style, size: Size, definite: (bool, bool)) {
    use taffy::prelude::{auto, length};
    if definite.0 {
        style.size.width = length(size.width as f32);
        style.min_size.width = auto();
        style.max_size.width = auto();
    }
    if definite.1 {
        style.size.height = length(size.height as f32);
        style.min_size.height = auto();
        style.max_size.height = auto();
    }
}

/// [`lay_out`]'s pass, with the root held at a placed size when given
/// ([`pin_root`]).
fn lay_out_at(
    view: &dyn LayoutView,
    root: crate::NodeId,
    pinned: Option<(Size, (bool, bool))>,
) -> Vec<Laid> {
    let mut tree = FlexTree::new(view);
    let Some(r) = tree.push(root) else {
        return Vec::new();
    };
    if let Some((size, definite)) = pinned {
        pin_root(&mut tree.styles[r], size, definite);
    }
    taffy::compute_root_layout(
        &mut tree,
        taffy::NodeId::from(r),
        taffy::Size {
            width: taffy::AvailableSpace::MaxContent,
            height: taffy::AvailableSpace::MaxContent,
        },
    );
    tree.ids
        .iter()
        .zip(&tree.layouts)
        .map(|(id, l)| Laid {
            id: *id,
            slot: Point::new(quantize(l.location.x), quantize(l.location.y)),
            size: Size::new(quantize(l.size.width), quantize(l.size.height)),
        })
        .collect()
}

/// One axis of a laid grid: each track's start and end in the container's own
/// space, on the 1/64 px grid, implicit tracks included.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidTracks {
    pub spans: Vec<(f64, f64)>,
    /// Implicit tracks **before** the explicit grid — which only an item placed at
    /// a negative line beyond it makes. CSS's line 1 is the start of track
    /// `before`.
    pub before: u16,
    /// Tracks the template made; the rest are implicit.
    pub explicit: u16,
}

impl LaidTracks {
    /// Where CSS lines `[start, end]` lie, start to end — counting from the
    /// explicit grid's line 1, which starts track [`Self::before`]. `None` for a
    /// line no laid track has.
    pub fn lines_span(&self, [start, end]: [u16; 2]) -> Option<(f64, f64)> {
        let at =
            |l: u16, back: usize| (usize::from(l) + usize::from(self.before)).checked_sub(back);
        Some((
            self.spans.get(at(start, 1)?)?.0,
            self.spans.get(at(end, 2)?)?.1,
        ))
    }

    /// The track under `v`, or the nearest one — a point in a gap goes to the
    /// closer edge, one past either end to the end track. `None` with no tracks.
    pub fn index_at(&self, v: f64) -> Option<usize> {
        let distance = |(a, b): (f64, f64)| {
            if v < a {
                a - v
            } else if v > b {
                v - b
            } else {
                0.0
            }
        };
        (0..self.spans.len()).min_by(|i, j| {
            distance(self.spans[*i])
                .partial_cmp(&distance(self.spans[*j]))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    }

    /// Track `index`'s start line as CSS numbers it — 1 at the explicit grid's
    /// start, so a leading implicit track answers 0 or less.
    pub fn line_of(&self, index: usize) -> i32 {
        index as i32 - i32::from(self.before) + 1
    }
}

/// A grid container as its layout pass left it (§15 D916): its tracks on both
/// axes, and the area each in-flow child was placed in, as CSS line numbers
/// `(column start, column end, row start, row end)`.
///
/// **Derived on demand and never stored** — `Resolved` keeps used geometry and
/// not the passes that made it, so this re-runs the pass (§15 D868's derived,
/// never-saved rule, kept by not keeping it at all). Asked by a drop and by the
/// canvas's track lines, not per frame of every document.
#[derive(Clone, Debug, PartialEq)]
pub struct LaidGrid {
    pub columns: LaidTracks,
    pub rows: LaidTracks,
    pub areas: Vec<(crate::NodeId, [i32; 4])>,
}

/// The tracks and item areas of the grid container `id`, from the pass that
/// lays it out — its own if it is a layout root, else the pass of the root
/// above it along an unbroken chain of in-flow items, which is where its size is
/// decided. `None` if `id` is not a container with a grid.
pub fn laid_grid(view: &dyn LayoutView, id: crate::NodeId) -> Option<LaidGrid> {
    if !matches!(view.display(id).as_deref(), Some(Display::Grid(_)))
        || !is_container(&view.kind(id)?)
    {
        return None;
    }
    let mut root = id;
    while parent_lays_out(view, root) && in_flow(view, root) {
        root = view.parent(root)?;
    }
    // At the size [`lay_out`] lays the root at — a pinned root's stretched size
    // (§15 D933) — or the tracks drawn on the canvas and the cells a drop picks
    // are a grid the commit never lays.
    // Or the share of a stretched group it is drawn at, where it is laid again.
    let pinned = if view.insets(root).is_authored() {
        pinned_size(view, root, &lay_out_at(view, root, None))
    } else {
        view.share_size(root).map(|s| (s, (true, true)))
    };
    let mut tree = FlexTree::new(view);
    tree.want = Some(id);
    let r = tree.push(root)?;
    if let Some((size, definite)) = pinned {
        pin_root(&mut tree.styles[r], size, definite);
    }
    taffy::compute_root_layout(
        &mut tree,
        taffy::NodeId::from(r),
        taffy::Size {
            width: taffy::AvailableSpace::MaxContent,
            height: taffy::AvailableSpace::MaxContent,
        },
    );
    let info = tree.grid.take()?;
    let axis = |t: &taffy::DetailedGridTracksInfo<String>| LaidTracks {
        spans: t
            .positions
            .iter()
            .map(|l| (quantize(l.start), quantize(l.end)))
            .collect(),
        before: t.negative_implicit_tracks,
        explicit: t.explicit_tracks,
    };
    let (columns, rows) = (axis(&info.columns), axis(&info.rows));
    // taffy numbers lines from the whole grid's first; CSS from the explicit's.
    let css = |line: u16, before: u16| i32::from(line) - i32::from(before);
    let index = tree.ids.iter().position(|n| *n == id)?;
    let areas = tree.children[index]
        .iter()
        .zip(&info.items)
        .map(|(child, a)| {
            (
                tree.ids[usize::from(*child)],
                [
                    css(a.column_start, columns.before),
                    css(a.column_end, columns.before),
                    css(a.row_start, rows.before),
                    css(a.row_end, rows.before),
                ],
            )
        })
        .collect();
    Some(LaidGrid {
        columns,
        rows,
        areas,
    })
}

/// What a node in a [`FlexTree`] is, for the engine's purposes.
enum Leaf {
    /// A container with a layout, flex or grid, laid out by taffy.
    Container,
    /// A box with a size of its own — a shape, a frame with no layout, a group or
    /// a boolean taken whole.
    Replaced(Size),
    /// A text node, measured by its sizing mode through the view
    /// ([`LayoutView::measured`], §15 D936). Boxed: a kind is several times the
    /// size of the other variants.
    Text(Box<NodeKind>),
}

/// taffy's view of one layout pass: the in-flow part of the subtree under a root
/// container, indexed by position, with each node's style, cache and result.
///
/// **Built per pass and dropped after**, not kept between commits: the document
/// is the one tree, and the incremental part is `Resolved`'s — which containers it
/// re-lays at all, and the text measurements it remembers across commits, which a
/// pass asks for through the view (§15 D936).
struct FlexTree<'v> {
    view: &'v dyn LayoutView,
    ids: Vec<crate::NodeId>,
    children: Vec<Vec<taffy::NodeId>>,
    styles: Vec<taffy::Style>,
    leaves: Vec<Leaf>,
    /// A query container's padding width ([`LayoutView::contained`]), the
    /// width it is laid at wherever its content would otherwise size it.
    contained: Vec<Option<f32>>,
    caches: Vec<taffy::Cache>,
    layouts: Vec<taffy::Layout>,
    /// Text measurements already made this pass, keyed by node and the width
    /// asked about — the memo §15 D872 owed: taffy asks a text node the same
    /// question several times a pass, and each answer was a parley shape (now the
    /// view's, which `Resolved`'s remembers across passes, §15 D936).
    measured: rustc_hash::FxHashMap<(usize, u32), taffy::Size<f32>>,
    /// The grid container whose tracks this pass was asked for ([`laid_grid`]),
    /// and what taffy reported for it — kept from its **last** full layout, which
    /// is the one its parent places it by. ⚠️ **Not the first**: a parent's
    /// *measure* can lay the grid out in full at another size — taffy's flex
    /// baseline step does, for an item of a hugging row — so the first report can
    /// be of a width the grid never has (`tests/all/grid.rs`'
    /// `a_grid_laid_out_twice_reports_its_last_layout`, §15 D916's amendment).
    want: Option<crate::NodeId>,
    grid: Option<taffy::DetailedGridInfo<String>>,
}

impl<'v> FlexTree<'v> {
    fn new(view: &'v dyn LayoutView) -> Self {
        FlexTree {
            view,
            ids: Vec::new(),
            children: Vec::new(),
            styles: Vec::new(),
            leaves: Vec::new(),
            contained: Vec::new(),
            caches: Vec::new(),
            layouts: Vec::new(),
            measured: Default::default(),
            want: None,
            grid: None,
        }
    }

    /// Add `id` (and, if it is a container, its in-flow children) and answer its
    /// index.
    fn push(&mut self, id: crate::NodeId) -> Option<usize> {
        let kind = self.view.kind(id)?;
        // Through a copy of the `&'v` so the borrow is the view's, not `self`'s,
        // and outlives the recursion below.
        let view = self.view;
        let display = view.display(id).filter(|_| is_container(&kind));
        let item = self.view.item(id);
        let index = self.ids.len();
        self.ids.push(id);
        self.children.push(Vec::new());
        self.styles.push(style_of(&kind, display.as_deref(), &item));
        self.caches.push(taffy::Cache::new());
        self.layouts.push(taffy::Layout::with_order(index as u32));
        let leaf = match (&display, &kind) {
            (Some(_), _) => Leaf::Container,
            (None, NodeKind::Text { .. }) => match crate::node::TextRef::of(&kind) {
                Some(_) => Leaf::Text(Box::new(kind.clone())),
                None => Leaf::Replaced(Size::ZERO),
            },
            (None, _) => {
                Leaf::Replaced(atomic_box(self.view, id, &kind).map_or(Size::ZERO, |b| b.size()))
            }
        };
        self.leaves.push(leaf);
        self.contained
            .push(display.as_ref().filter(|_| view.contained(id)).map(|d| {
                let [_, right, _, left] = d.padding();
                (right.max(0.0) + left.max(0.0)) as f32
            }));
        if let Some(display) = display {
            for child in self.view.children(id) {
                if in_flow(self.view, child)
                    && let Some(c) = self.push(child)
                {
                    self.children[index].push(taffy::NodeId::from(c));
                    match &*display {
                        Display::Flex(flex) => {
                            if fit_content_across(&self.view.item(child), flex) {
                                self.styles[c].align_self = Some(taffy::AlignItems::FLEX_START);
                            }
                        }
                        Display::Grid(grid) => {
                            // `is_replaced`'s answer, read off the leaf just built.
                            let replaced = matches!(self.leaves[c], Leaf::Replaced(_));
                            let child_item = self.view.item(child);
                            if let Some(name) = child_item.grid_area {
                                let (column, row) = area_lines(name, grid);
                                self.styles[c].grid_column = grid_lines(column);
                                self.styles[c].grid_row = grid_lines(row);
                            }
                            let (across, down) = grid_held(&child_item, grid, replaced);
                            if across {
                                self.styles[c].justify_self = Some(taffy::AlignItems::START);
                            }
                            if down {
                                self.styles[c].align_self = Some(taffy::AlignItems::START);
                            }
                        }
                    }
                }
            }
        }
        Some(index)
    }

    /// `inputs` with a query container's width fixed at its padding, clamped by
    /// its limits, wherever nothing else fixes it: no width handed in, and none
    /// of its own that resolves (an intrinsic measure, or a percentage of a
    /// hugging parent). CSS's inline-size containment, so the min- and
    /// max-content a parent sizes by never come from what the queries pick.
    fn contain(
        &self,
        index: usize,
        mut inputs: taffy::tree::LayoutInput,
    ) -> taffy::tree::LayoutInput {
        use taffy::MaybeResolve;
        let Some(padding) = self.contained[index] else {
            return inputs;
        };
        let style = &self.styles[index];
        let parent = inputs.parent_size.width;
        // Its own width, or one a ratio derives from a height not from content.
        let height = inputs.known_dimensions.height.or_else(|| {
            let parent = inputs.parent_size.height;
            style.size.height.maybe_resolve(parent, |_, _| 0.0)
        });
        let own = style.size.width.maybe_resolve(parent, |_, _| 0.0).is_some()
            || (style.aspect_ratio.is_some() && height.is_some());
        if inputs.known_dimensions.width.is_some()
            || (inputs.sizing_mode == taffy::SizingMode::InherentSize && own)
        {
            return inputs;
        }
        let min = style.min_size.width.maybe_resolve(parent, |_, _| 0.0);
        let max = style.max_size.width.maybe_resolve(parent, |_, _| 0.0);
        let width = max.map_or(padding, |m| padding.min(m));
        inputs.known_dimensions.width = Some(min.map_or(width, |m| width.max(m)).max(padding));
        inputs.known_dimensions_are_definite.width = true;
        inputs
    }

    /// Each `auto-fill` repeat of grid `index` set to the count CSS gives it at
    /// the size `inputs` lay it at, where that is fewer than taffy's: CSS floors
    /// every repeated track at 1px for the count (Grid §7.2.3.2) and taffy floors
    /// none, so a fixed track under 1px repeated up to taffy's cap. The tracks
    /// keep their sizes; [`Self::unfloor`] puts `auto-fill` back after the pass.
    fn floor_auto_fill(
        &mut self,
        index: usize,
        inputs: &taffy::tree::LayoutInput,
    ) -> [Option<usize>; 2] {
        use taffy::{MaybeMath, MaybeResolve, ResolveOrZero};
        let calc = |_: *const (), _: f32| 0.0;
        let style = &self.styles[index];
        let parent = inputs.parent_size;
        // The content box taffy counts the repetitions in (`compute_grid_layout`'s
        // `auto_fit_container_size`), and whether a definite size or maximum
        // sets it, where it repeats as often as fits rather than as overflows.
        let inset = (style.padding.resolve_or_zero(parent.width, calc)
            + style.border.resolve_or_zero(parent.width, calc))
        .sum_axes();
        let adjust = match style.box_sizing {
            taffy::BoxSizing::ContentBox => inset,
            taffy::BoxSizing::BorderBox => taffy::Size::ZERO,
        };
        let ratio = style.aspect_ratio;
        let min = style
            .min_size
            .maybe_resolve(parent, calc)
            .maybe_apply_aspect_ratio(ratio)
            .maybe_add(adjust);
        let max = style
            .max_size
            .maybe_resolve(parent, calc)
            .maybe_apply_aspect_ratio(ratio)
            .maybe_add(adjust);
        let preferred = match inputs.sizing_mode {
            taffy::SizingMode::InherentSize => style
                .size
                .maybe_resolve(parent, calc)
                .maybe_apply_aspect_ratio(ratio)
                .maybe_add(adjust),
            taffy::SizingMode::ContentSize => taffy::Size::NONE,
        };
        let outer = inputs
            .known_dimensions
            .or(preferred)
            .maybe_clamp(min, max)
            .maybe_max(inset);
        let room = outer
            .or(max)
            .or(min)
            .maybe_clamp(min, max)
            .maybe_max(inset)
            .maybe_sub(inset);
        let fits = outer.or(max);
        let style = &mut self.styles[index];
        let axes = [
            (
                &mut style.grid_template_columns,
                room.width,
                fits.width,
                style.gap.width,
            ),
            (
                &mut style.grid_template_rows,
                room.height,
                fits.height,
                style.gap.height,
            ),
        ];
        axes.map(|(template, room, fits, gap)| {
            let room = room?;
            let gap = gap.resolve_or_zero(Some(room), calc);
            let (at, n) = floored_count(template, room, gap, fits.is_some())?;
            if let taffy::GridTemplateComponent::Repeat(r) = &mut template[at] {
                r.count = taffy::RepetitionCount::Count(n);
            }
            Some(at)
        })
    }

    /// Grid `index`'s repeats [`Self::floor_auto_fill`] counted, `auto-fill` again.
    fn unfloor(&mut self, index: usize, floored: [Option<usize>; 2]) {
        let style = &mut self.styles[index];
        let templates = [
            &mut style.grid_template_columns,
            &mut style.grid_template_rows,
        ];
        for (template, at) in templates.into_iter().zip(floored) {
            if let Some(taffy::GridTemplateComponent::Repeat(r)) = at.map(|i| &mut template[i]) {
                r.count = taffy::RepetitionCount::AutoFill;
            }
        }
    }

    fn measure(
        &mut self,
        index: usize,
        known: taffy::Size<Option<f32>>,
        available: taffy::Size<taffy::AvailableSpace>,
    ) -> taffy::Size<f32> {
        let kind = match &self.leaves[index] {
            Leaf::Replaced(s) => {
                // A ratio sizes the derived side from a known other: taffy's leaf
                // only ever grows a measured box to its ratio, never shrinks it.
                // Only where `style_of` took the ratio.
                let ratio = self
                    .view
                    .item(self.ids[index])
                    .aspect_ratio
                    .filter(|_| self.styles[index].aspect_ratio.is_some());
                let (w, h) = match (ratio, known.width, known.height) {
                    (Some(r), Some(w), None) if r.side == RatioSide::Height => (w, w / r.laid()),
                    (Some(r), None, Some(h)) if r.side == RatioSide::Width => (h * r.laid(), h),
                    _ => (
                        known.width.unwrap_or(s.width as f32),
                        known.height.unwrap_or(s.height as f32),
                    ),
                };
                return taffy::Size {
                    width: w,
                    height: h,
                };
            }
            Leaf::Container => return taffy::Size::ZERO,
            Leaf::Text(kind) => (**kind).clone(),
        };
        let NodeKind::Text { sizing, .. } = &kind else {
            return taffy::Size::ZERO;
        };
        let sizing = *sizing;
        let id = self.ids[index];
        let view = self.view;
        let at = |s: TextSizing| {
            let mut k = kind.clone();
            if let NodeKind::Text { sizing, .. } = &mut k {
                *sizing = s;
            }
            view.measured(id, &k).unwrap_or(Rect::ZERO)
        };
        match sizing {
            // **Never wraps** (§15 D875): a label keeps its one line whatever room
            // it is given, `white-space: nowrap`'s reading of auto width.
            TextSizing::Auto => {
                let key = (index, u32::MAX);
                let m = match self.measured.get(&key) {
                    Some(m) => *m,
                    None => {
                        let r = at(TextSizing::Auto);
                        let m = taffy::Size {
                            width: r.width() as f32,
                            height: r.height() as f32,
                        };
                        self.measured.insert(key, m);
                        m
                    }
                };
                taffy::Size {
                    width: known.width.unwrap_or(m.width),
                    height: known.height.unwrap_or(m.height),
                }
            }
            // **Wraps at the width it is given**; its stored width is only the
            // width it prefers — its max-content — and it will not go narrower
            // than its widest word.
            TextSizing::AutoHeight(preferred) => {
                let width = match known.width {
                    Some(w) => w,
                    None => {
                        let (min, _) = view.content_widths(id, &kind).unwrap_or((0.0, 0.0));
                        let preferred = preferred as f32;
                        match available.width {
                            taffy::AvailableSpace::MinContent => min as f32,
                            taffy::AvailableSpace::MaxContent => preferred,
                            taffy::AvailableSpace::Definite(a) => a.min(preferred).max(min as f32),
                        }
                    }
                };
                let key = (index, width.to_bits());
                let m = match self.measured.get(&key) {
                    Some(m) => *m,
                    None => {
                        let r = at(TextSizing::AutoHeight(f64::from(width)));
                        let m = taffy::Size {
                            width,
                            height: r.height() as f32,
                        };
                        self.measured.insert(key, m);
                        m
                    }
                };
                taffy::Size {
                    width,
                    height: known.height.unwrap_or(m.height),
                }
            }
            // A fixed box is a fixed box.
            TextSizing::Fixed(s) => taffy::Size {
                width: known.width.unwrap_or(s.width as f32),
                height: known.height.unwrap_or(s.height as f32),
            },
        }
    }
}

/// A group's or a boolean's box, taken whole — the union of its children's
/// boxes through their transforms, in its own space; any other kind's own box.
///
/// **Specified geometry, not used**: a group with no layout is one atomic box to
/// its container, and what is inside it is not re-laid by this pass. A boolean is
/// measured by its operands' union, which is at least its result's box.
///
/// 🚨 **Except a container with a layout of its own**, which is measured by that
/// layout — its own pass, its padding and its hugging — as the box `Resolved`
/// gives it (§15 D899). It was measured like any group, by its children's
/// *specified* union, so a flex row nested in a plain group lent its container a
/// box that ignored its padding and its layout: §15 D875's ⚠️, now closed. Its
/// children's specified placements still stand for everything else here, since
/// nothing inside a plain group is in a flow.
pub fn atomic_box(view: &dyn LayoutView, id: crate::NodeId, kind: &NodeKind) -> Option<Rect> {
    if is_container(kind) && view.display(id).is_some() {
        let size = lay_out(view, id).first().map(|l| l.size)?;
        return Some(Rect::from_origin_size(Point::ZERO, size));
    }
    match kind {
        NodeKind::Group | NodeKind::Boolean { .. } | NodeKind::Root => view
            .children(id)
            .into_iter()
            .filter(|c| view.visible(*c) && !view.mask(*c))
            .filter_map(|c| {
                let k = view.kind(c)?;
                atomic_box(view, c, &k).map(|b| geometry::transform_rect(view.local(c), b))
            })
            .reduce(|a, b| a.union(b)),
        _ => view.measured(id, kind),
    }
}

/// A node's taffy style, from its kind, its layout and its item properties.
///
/// **A frame's stored size is its CSS size** unless it is asked to hug
/// (`FitContent`); a group with a layout hugs unless a size is typed; a leaf's
/// size is `auto` and comes from its measure.
pub(super) fn style_of(
    kind: &NodeKind,
    display: Option<&Display>,
    item: &LayoutItem,
) -> taffy::Style {
    use taffy::prelude::{auto, length, percent};
    // Every length a file can carry negative — which the operations refuse, §15
    // D937 — is read as zero here, as a bad grid line is read as `auto`.
    let dim = |d: Dimension, stored: Option<f64>| -> taffy::Dimension {
        match d.read() {
            Dimension::Px(v) => length(v as f32),
            Dimension::Percent(p) => percent((p / 100.0) as f32),
            Dimension::FitContent => auto(),
            Dimension::Auto => match stored {
                Some(v) => length(v as f32),
                None => auto(),
            },
        }
    };
    // The limits take a narrower type than the sizes, with no `fit-content`: a
    // `FitContent` limit is no limit.
    let limit = |d: Dimension| -> taffy::LengthPercentageAuto {
        match d.read() {
            Dimension::Px(v) => taffy::LengthPercentageAuto::length(v as f32),
            Dimension::Percent(p) => taffy::LengthPercentageAuto::percent((p / 100.0) as f32),
            Dimension::Auto | Dimension::FitContent => taffy::LengthPercentageAuto::auto(),
        }
    };
    let stored = match kind {
        NodeKind::Artboard { size, .. } => Some(*size),
        _ => None,
    };
    let mut style = taffy::Style {
        size: taffy::Size {
            width: dim(item.width, stored.map(|s| s.width)),
            height: dim(item.height, stored.map(|s| s.height)),
        },
        min_size: taffy::Size {
            width: limit(item.min_width),
            height: limit(item.min_height),
        },
        max_size: taffy::Size {
            width: limit(item.max_width),
            height: limit(item.max_height),
        },
        // Held under what `f32` can sum: an infinite factor makes the free
        // space's share NaN and the line stops growing at all.
        flex_grow: item.grow.clamp(0.0, FLEX_FACTOR_MAX) as f32,
        flex_shrink: item.shrink.clamp(0.0, FLEX_FACTOR_MAX) as f32,
        flex_basis: dim(item.basis, None),
        align_self: item.align_self.map(align_items),
        justify_self: item.justify_self.map(align_items),
        grid_column: grid_lines(item.grid_column),
        grid_row: grid_lines(item.grid_row),
        ..Default::default()
    };
    // The derived side goes `auto` — a frame's stored size there would make the
    // ratio unread — and the ratio sets it from the other. A ratio a file carries
    // refused, or on a kind that cannot hold one, is read as none.
    if let Some(r) = item
        .aspect_ratio
        .filter(|r| r.is_valid() && holds_ratio(kind))
    {
        style.aspect_ratio = Some(r.laid());
        match r.side {
            RatioSide::Width => style.size.width = auto(),
            RatioSide::Height => style.size.height = auto(),
        }
    }
    match display {
        Some(Display::Flex(f)) => {
            style.display = taffy::Display::Flex;
            style.flex_direction = match f.direction {
                FlexDirection::Row => taffy::FlexDirection::Row,
                FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
                FlexDirection::Column => taffy::FlexDirection::Column,
                FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
            };
            style.flex_wrap = match f.wrap {
                FlexWrap::NoWrap => taffy::FlexWrap::NoWrap,
                FlexWrap::Wrap => taffy::FlexWrap::Wrap,
                FlexWrap::WrapReverse => taffy::FlexWrap::WrapReverse,
            };
            style.justify_content = Some(match f.justify_content {
                // `flex-start`/`flex-end`, not `start`/`end` (§15 D909).
                JustifyContent::Start => taffy::JustifyContent::FLEX_START,
                JustifyContent::End => taffy::JustifyContent::FLEX_END,
                JustifyContent::Center => taffy::JustifyContent::CENTER,
                JustifyContent::SpaceBetween => taffy::JustifyContent::SPACE_BETWEEN,
                JustifyContent::SpaceAround => taffy::JustifyContent::SPACE_AROUND,
                JustifyContent::SpaceEvenly => taffy::JustifyContent::SPACE_EVENLY,
            });
            style.align_items = Some(align_items(f.align_items));
            style.align_content = Some(content_alignment(f.align_content));
            style.gap = taffy::Size {
                width: length(f.column_gap.max(0.0) as f32),
                height: length(f.row_gap.max(0.0) as f32),
            };
            let [top, right, bottom, left] = f.padding.map(|p| length(p.max(0.0) as f32));
            style.padding = taffy::Rect {
                left,
                right,
                top,
                bottom,
            };
        }
        Some(Display::Grid(g)) => {
            style.display = taffy::Display::Grid;
            // The explicit grid reaches as far as the areas do, as CSS sizes it
            // (Grid §7.1), the extra tracks `auto` as implicit ones are; a
            // line counted from the far end then agrees with the browser's.
            let reach = |tracks: &[Track], end: fn(&GridArea) -> u16| {
                let mut t = template(tracks);
                if !repeats_to_fit(tracks) {
                    let areas = g
                        .areas
                        .iter()
                        .map(|a| usize::from(end(a)).saturating_sub(1));
                    let wanted = areas.max().unwrap_or(0).min(MAX_TEMPLATE_TRACKS);
                    for _ in track_count(tracks)..wanted {
                        t.push(taffy::GridTemplateComponent::Single(track_size(
                            TrackSize::Breadth(TrackBreadth::Auto),
                        )));
                    }
                }
                t
            };
            style.grid_template_columns = reach(&g.columns, |a| a.columns[1]);
            style.grid_template_rows = reach(&g.rows, |a| a.rows[1]);
            style.grid_auto_flow = match g.auto_flow {
                GridAutoFlow::Row => taffy::GridAutoFlow::Row,
                GridAutoFlow::Column => taffy::GridAutoFlow::Column,
            };
            style.justify_content = Some(content_alignment(g.justify_content));
            // `None` goes to taffy as `normal`; the replaced items it must not
            // stretch are held at the start in `FlexTree::push` (§15 D915).
            style.justify_items = g.justify_items.map(align_items);
            style.align_items = g.align_items.map(align_items);
            style.align_content = Some(content_alignment(g.align_content));
            style.gap = taffy::Size {
                width: length(g.column_gap.max(0.0) as f32),
                height: length(g.row_gap.max(0.0) as f32),
            };
            let [top, right, bottom, left] = g.padding.map(|p| length(p.max(0.0) as f32));
            style.padding = taffy::Rect {
                left,
                right,
                top,
                bottom,
            };
        }
        // A leaf keeps taffy's default display: its layout is `compute_leaf_layout`
        // over its measure either way (`FlexTree::compute_child_layout`), and the
        // one value that would matter — `None`, which hides — is never set.
        None => {}
    }
    style
}

/// Whether `item`, in a `flex` container, is **`fit-content` across the line and
/// would be stretched** — so it must not be (§15 D893).
///
/// CSS stretches an item across its line only when its cross size is `auto`; a
/// definite one, which `fit-content` is, makes `stretch` behave as `flex-start`
/// (CSS Flexbox §8.3). Figma's *Hug* inside a stretching parent likewise keeps
/// hugging. taffy is handed `auto` for `FitContent` ([`style_of`] — it has no
/// such size), so without this a hugging frame in a stretching row stretched,
/// which §15 D879 flagged. The main axis is untouched: `fit-content` there is the
/// flex basis's content size, and `flex-grow` may still grow it, as in CSS.
fn fit_content_across(item: &LayoutItem, parent: &Flex) -> bool {
    let across = if parent.direction.is_row() {
        item.height
    } else {
        item.width
    };
    across == Dimension::FitContent
        && item.align_self.unwrap_or(parent.align_items) == AlignItems::Stretch
}

/// Which axes of a grid item — across, down — must be **held at the start of
/// its area rather than stretched** (§15 D915, the maintainer's CSS-parity
/// ruling):
///
/// - **Under `normal`**, the item's self-alignment and the container's both
///   unset, a *replaced* item keeps its own size at the start — CSS Box
///   Alignment's `normal` for a grid item with a natural size, and a shape is a
///   replaced element here (§15 D872). taffy's `normal` stretches anything sized
///   `auto`, and a shape goes to it `auto` and measured, so the start is written
///   in. A box — text, a laid group — stretches under `normal`, as a `div` does.
/// - **`fit-content` is never stretched**, under `normal` or `stretch`: CSS
///   stretches only an `auto` size, and taffy is handed `auto` for
///   `FitContent`. §15 D893's rule for flex, on both of a grid's axes.
///
/// An explicit `stretch` stretches a replaced item as it does in CSS; every
/// other alignment is taffy's to apply.
fn grid_held(item: &LayoutItem, parent: &Grid, replaced: bool) -> (bool, bool) {
    let axis = |own: Option<AlignItems>, items: Option<AlignItems>, size: Dimension| {
        let normal = own.is_none() && items.is_none();
        let stretched = normal || own.or(items) == Some(AlignItems::Stretch);
        (normal && replaced) || (stretched && size == Dimension::FitContent)
    };
    (
        axis(item.justify_self, parent.justify_items, item.width),
        axis(item.align_self, parent.align_items, item.height),
    )
}

/// `a` for taffy — `Start` and `End` as `flex-start` and `flex-end`, which follow
/// `wrap-reverse` (§15 D909).
fn align_items(a: AlignItems) -> taffy::AlignItems {
    match a {
        AlignItems::Stretch => taffy::AlignItems::STRETCH,
        AlignItems::Start => taffy::AlignItems::FLEX_START,
        AlignItems::End => taffy::AlignItems::FLEX_END,
        AlignItems::Center => taffy::AlignItems::CENTER,
        AlignItems::Baseline => taffy::AlignItems::BASELINE,
    }
}

/// `a` for taffy, on either axis. `Start` and `End` go as `flex-start` and
/// `flex-end` (§15 D909), which a grid reads as its own start and end — taffy's
/// grid treats the two pairs as one, having no reversal to tell them apart.
fn content_alignment(a: AlignContent) -> taffy::AlignContent {
    match a {
        AlignContent::Stretch => taffy::AlignContent::STRETCH,
        AlignContent::Start => taffy::AlignContent::FLEX_START,
        AlignContent::End => taffy::AlignContent::FLEX_END,
        AlignContent::Center => taffy::AlignContent::CENTER,
        AlignContent::SpaceBetween => taffy::AlignContent::SPACE_BETWEEN,
        AlignContent::SpaceAround => taffy::AlignContent::SPACE_AROUND,
        AlignContent::SpaceEvenly => taffy::AlignContent::SPACE_EVENLY,
    }
}

/// A track list for taffy. **Reads what CSS would refuse without refusing it**
/// ([`Grid::is_valid`]'s reason — a file can carry one): a negative number is
/// read as 0, a `minmax()` whose min is `fr` as `auto` at that end, and an empty
/// or zero-count `repeat()` as nothing. **And the list stops at
/// [`MAX_TEMPLATE_TRACKS`]** (§15 D919): a repeat that would pass it repeats as
/// many whole times as fit, and what follows is laid only as far as there is
/// room — a multi-track repeat can leave a remainder a later single track still
/// fits in. A list whose automatic repeat CSS refuses goes as stored, and taffy
/// drops it whole, as a browser does.
pub(super) fn template(tracks: &[Track]) -> Vec<taffy::GridTemplateComponent<String>> {
    let mut room = MAX_TEMPLATE_TRACKS;
    let mut out = Vec::new();
    for t in tracks {
        match t {
            Track::Size(s) if room > 0 => {
                room -= 1;
                out.push(taffy::GridTemplateComponent::Single(track_size(*s)));
            }
            // An automatic repeat goes as it is, taking one repetition's room: how
            // many it lays depends on the container's size, which taffy caps, and
            // `FlexTree::floor_auto_fill` counts an `auto-fill` at that size.
            Track::Repeat {
                repeat: RepeatCount::Auto(a),
                tracks,
            } if !tracks.is_empty() && tracks.len() <= room => {
                room -= tracks.len();
                out.push(taffy::GridTemplateComponent::Repeat(
                    taffy::GridTemplateRepetition {
                        count: match a {
                            AutoRepeat::Fill => taffy::RepetitionCount::AutoFill,
                            AutoRepeat::Fit => taffy::RepetitionCount::AutoFit,
                        },
                        tracks: tracks.iter().map(|s| track_size(counted(*s))).collect(),
                        line_names: Vec::new(),
                    },
                ));
            }
            Track::Repeat {
                repeat: RepeatCount::Count(n),
                tracks,
            } if *n > 0 && !tracks.is_empty() => {
                let times = usize::from(*n).min(room / tracks.len());
                if times == 0 {
                    continue;
                }
                room -= times * tracks.len();
                out.push(taffy::GridTemplateComponent::Repeat(
                    taffy::GridTemplateRepetition {
                        count: taffy::RepetitionCount::Count(times as u16),
                        tracks: tracks.iter().map(|s| track_size(*s)).collect(),
                        line_names: Vec::new(),
                    },
                ));
            }
            _ => {}
        }
    }
    out
}

/// A track of an automatic repeat as its repetitions are counted: CSS floors a
/// definite minimum under a flexible maximum at 1px for the count (Grid
/// §7.2.3.2), where taffy would divide by zero and lay its cap of tracks. Such
/// a track's laid size is the flexible share anyway, never under 1px once
/// counted this way. A fixed track under 1px keeps its size, and is counted at
/// 1px by `FlexTree::floor_auto_fill` in an `auto-fill` repeat.
fn counted(s: TrackSize) -> TrackSize {
    match s {
        TrackSize::MinMax {
            min: TrackBreadth::Px(v),
            max: max @ TrackBreadth::Fr(_),
        } if v < 1.0 => TrackSize::MinMax {
            min: TrackBreadth::Px(1.0),
            max,
        },
        other => other,
    }
}

/// Where `template`'s `auto-fill` repeat is and how often CSS repeats it in a
/// content box `room` long with `gap` between tracks, when that is fewer than
/// taffy would: taffy's count (`compute_explicit_grid_size_in_axis`) with each
/// repeated track floored at 1px. `fits` repeats as often as fits, else as
/// first overflows. `None` for a list taffy drops whole, which it must still drop.
fn floored_count(
    template: &[taffy::GridTemplateComponent<String>],
    room: f32,
    gap: f32,
    fits: bool,
) -> Option<(usize, u16)> {
    use taffy::GridTemplateComponent::{Repeat, Single};
    use taffy::RepetitionCount::{AutoFill, AutoFit, Count};
    let calc = |_: *const (), _: f32| 0.0;
    let fixed = |t: &taffy::TrackSizingFunction| t.has_fixed_component();
    let valid = template.iter().all(|c| match c {
        Single(t) => fixed(t),
        Repeat(r) => r.tracks.iter().all(fixed),
    });
    let autos = template
        .iter()
        .filter(|c| matches!(c, Repeat(r) if matches!(r.count, AutoFill | AutoFit)))
        .count();
    let at = template
        .iter()
        .position(|c| matches!(c, Repeat(r) if r.count == AutoFill))?;
    let Repeat(repeat) = &template[at] else {
        return None;
    };
    if !valid || autos != 1 || repeat.tracks.is_empty() {
        return None;
    }
    // Its max if definite, floored by its min, else its min: taffy's reading.
    let value = |t: &taffy::TrackSizingFunction| {
        let min = t.min.definite_value(Some(room), calc);
        let max = t.max.definite_value(Some(room), calc);
        max.map(|m| min.map_or(m, |n| m.max(n)))
            .or(min)
            .unwrap_or(0.0)
    };
    let (mut tracks, mut used) = (0u32, 0.0f32);
    for c in template {
        match c {
            Single(t) => {
                tracks += 1;
                used += value(t);
            }
            Repeat(r) => {
                if let Count(n) = r.count {
                    tracks += u32::from(n) * r.tracks.len() as u32;
                    used += f32::from(n) * r.tracks.iter().map(value).sum::<f32>();
                }
            }
        }
    }
    let k = repeat.tracks.len() as u32;
    let repetitions = |floor: f32| -> u32 {
        let each: f32 = repeat.tracks.iter().map(|t| value(t).max(floor)).sum();
        let first = used + each + (tracks + k).saturating_sub(1) as f32 * gap;
        if first > room {
            return 1;
        }
        let more = (room - first) / (each + k as f32 * gap);
        let more = if fits { more.floor() } else { more.ceil() };
        (more as u32).saturating_add(1)
    };
    let (css, taffy) = (repetitions(1.0), repetitions(0.0));
    (css < taffy).then(|| (at, css.min(u32::from(u16::MAX)) as u16))
}

/// One track size for taffy — a single breadth `b` is CSS's `minmax(b, b)`, save
/// `fr`, which is `minmax(auto, fr)`: taffy's reading and CSS's.
fn track_size(s: TrackSize) -> taffy::TrackSizingFunction {
    let (min, max) = match s {
        TrackSize::Breadth(b) => (b, b),
        TrackSize::MinMax { min, max } => (min, max),
    };
    taffy::MinMax {
        min: min_breadth(min),
        max: max_breadth(max),
    }
}

fn min_breadth(b: TrackBreadth) -> taffy::MinTrackSizingFunction {
    use taffy::MinTrackSizingFunction as Min;
    match b {
        TrackBreadth::Px(v) => Min::length(v.max(0.0) as f32),
        TrackBreadth::Percent(p) => Min::percent((p.max(0.0) / 100.0) as f32),
        TrackBreadth::Fr(_) | TrackBreadth::Auto => Min::auto(),
        TrackBreadth::MinContent => Min::min_content(),
        TrackBreadth::MaxContent => Min::max_content(),
    }
}

fn max_breadth(b: TrackBreadth) -> taffy::MaxTrackSizingFunction {
    use taffy::MaxTrackSizingFunction as Max;
    match b {
        TrackBreadth::Px(v) => Max::length(v.max(0.0) as f32),
        TrackBreadth::Percent(p) => Max::percent((p.max(0.0) / 100.0) as f32),
        TrackBreadth::Fr(v) => taffy::prelude::fr(v.max(0.0) as f32),
        TrackBreadth::Auto => Max::auto(),
        TrackBreadth::MinContent => Max::min_content(),
        TrackBreadth::MaxContent => Max::max_content(),
    }
}

/// An item's `grid-column` or `grid-row` for taffy; line 0 and `span 0`, which
/// CSS refuses, read as `auto`.
fn grid_lines(l: GridLines) -> taffy::Line<taffy::GridPlacement<String>> {
    let one = |p: GridPlacement| match p {
        GridPlacement::Line(n) if n != 0 => taffy::GridPlacement::Line(n.into()),
        GridPlacement::Span(n) if n != 0 => taffy::GridPlacement::Span(n),
        _ => taffy::GridPlacement::Auto,
    };
    taffy::Line {
        start: one(l.start),
        end: one(l.end),
    }
}

impl taffy::TraversePartialTree for FlexTree<'_> {
    type ChildIter<'a>
        = std::iter::Copied<std::slice::Iter<'a, taffy::NodeId>>
    where
        Self: 'a;

    fn child_ids(&self, node: taffy::NodeId) -> Self::ChildIter<'_> {
        self.children[usize::from(node)].iter().copied()
    }

    fn child_count(&self, node: taffy::NodeId) -> usize {
        self.children[usize::from(node)].len()
    }

    fn get_child_id(&self, node: taffy::NodeId, index: usize) -> taffy::NodeId {
        self.children[usize::from(node)][index]
    }
}

impl taffy::TraverseTree for FlexTree<'_> {}

impl taffy::LayoutPartialTree for FlexTree<'_> {
    type CustomIdent = String;

    type CoreContainerStyle<'a>
        = &'a taffy::Style
    where
        Self: 'a;

    fn get_core_container_style(&self, node: taffy::NodeId) -> Self::CoreContainerStyle<'_> {
        &self.styles[usize::from(node)]
    }

    fn set_unrounded_layout(&mut self, node: taffy::NodeId, layout: &taffy::Layout) {
        self.layouts[usize::from(node)] = *layout;
    }

    fn resolve_calc_value(&self, _val: *const (), _basis: f32) -> f32 {
        // `calc` is off (`default-features = false`), so nothing can hand one in.
        0.0
    }

    fn compute_child_layout(
        &mut self,
        node: taffy::NodeId,
        inputs: taffy::tree::LayoutInput,
    ) -> taffy::tree::LayoutOutput {
        taffy::compute_cached_layout(self, node, inputs, |tree, node, inputs| {
            let index = usize::from(node);
            match tree.leaves[index] {
                Leaf::Container if tree.styles[index].display == taffy::Display::Grid => {
                    let inputs = tree.contain(index, inputs);
                    let floored = tree.floor_auto_fill(index, &inputs);
                    let out = taffy::compute_grid_layout(tree, node, inputs);
                    tree.unfloor(index, floored);
                    out
                }
                Leaf::Container => {
                    let inputs = tree.contain(index, inputs);
                    taffy::compute_flexbox_layout(tree, node, inputs)
                }
                _ => {
                    let style = tree.styles[index].clone();
                    let mut out = taffy::compute_leaf_layout(
                        inputs,
                        &style,
                        |_, _| 0.0,
                        |known, available| tree.measure(index, known, available),
                    );
                    // 🚨 **A text leaf reports its first baseline** (§15 D939): the
                    // engine aligns `baseline` items by it, and a leaf that reports
                    // none is aligned by its box's bottom edge — CSS's synthesized
                    // baseline, right for a shape and wrong for type, where it put
                    // a 12px label's letters ~3 px below a 24px one's. Read at the
                    // size the leaf was laid at, the kind it is drawn as.
                    if let Leaf::Text(kind) = &tree.leaves[index] {
                        let id = tree.ids[index];
                        let view = tree.view;
                        let size = Size::new(f64::from(out.size.width), f64::from(out.size.height));
                        let drawn = flexed_text(kind, size, &|k| view.measured(id, k));
                        if let Some(b) = view.first_baseline(id, &drawn) {
                            out.baselines.first = Some(b as f32);
                        }
                    }
                    out
                }
            }
        })
    }
}

impl taffy::CacheTree for FlexTree<'_> {
    fn cache_get(
        &mut self,
        node: taffy::NodeId,
        inputs: &taffy::tree::LayoutInput,
    ) -> Option<taffy::tree::LayoutOutput> {
        self.caches[usize::from(node)].get(inputs)
    }

    fn cache_store(
        &mut self,
        node: taffy::NodeId,
        inputs: &taffy::tree::LayoutInput,
        output: taffy::tree::LayoutOutput,
    ) {
        self.caches[usize::from(node)].store(inputs, output)
    }

    fn cache_clear(&mut self, node: taffy::NodeId) {
        self.caches[usize::from(node)].clear();
    }
}

impl taffy::LayoutFlexboxContainer for FlexTree<'_> {
    type FlexboxContainerStyle<'a>
        = &'a taffy::Style
    where
        Self: 'a;

    type FlexboxItemStyle<'a>
        = &'a taffy::Style
    where
        Self: 'a;

    fn get_flexbox_container_style(&self, node: taffy::NodeId) -> Self::FlexboxContainerStyle<'_> {
        &self.styles[usize::from(node)]
    }

    fn get_flexbox_child_style(&self, child: taffy::NodeId) -> Self::FlexboxItemStyle<'_> {
        &self.styles[usize::from(child)]
    }
}

impl taffy::LayoutGridContainer for FlexTree<'_> {
    type GridContainerStyle<'a>
        = &'a taffy::Style
    where
        Self: 'a;

    type GridItemStyle<'a>
        = &'a taffy::Style
    where
        Self: 'a;

    fn get_grid_container_style(&self, node: taffy::NodeId) -> Self::GridContainerStyle<'_> {
        &self.styles[usize::from(node)]
    }

    fn get_grid_child_style(&self, child: taffy::NodeId) -> Self::GridItemStyle<'_> {
        &self.styles[usize::from(child)]
    }

    fn set_detailed_grid_info(
        &mut self,
        node: taffy::NodeId,
        info: taffy::DetailedGridInfo<Self::CustomIdent>,
    ) {
        if self.want == Some(self.ids[usize::from(node)]) {
            self.grid = Some(info);
        }
    }
}

/// The flex engine on its own, against an in-memory `LayoutView` — what taffy
/// computes through `FlexTree`, before `Resolved` is involved (§15 D867, D875).
/// Plain backticks: a `cfg(test)` module's doc is as invisible to `cargo doc` as
/// its prose (§15 D319).
#[cfg(test)]
mod flex_tests {
    use super::*;
    use crate::id::{IdSource, NodeId};
    use kurbo::RoundedRectRadii;
    use rustc_hash::FxHashMap;

    #[derive(Clone)]
    struct Fake {
        kind: NodeKind,
        display: Option<Display>,
        item: LayoutItem,
        insets: Insets,
        visible: bool,
        mask: bool,
        children: Vec<NodeId>,
    }

    #[derive(Default)]
    struct View {
        nodes: FxHashMap<NodeId, Fake>,
        ids: Option<IdSource>,
    }

    impl View {
        fn add(&mut self, parent: Option<NodeId>, kind: NodeKind) -> NodeId {
            let id = self.ids.get_or_insert_with(|| IdSource::new(3)).mint();
            self.nodes.insert(
                id,
                Fake {
                    kind,
                    display: None,
                    item: LayoutItem::default(),
                    insets: Insets::default(),
                    visible: true,
                    mask: false,
                    children: Vec::new(),
                },
            );
            if let Some(p) = parent {
                self.nodes.get_mut(&p).unwrap().children.push(id);
            }
            id
        }
        fn set(&mut self, id: NodeId, f: impl FnOnce(&mut Fake)) {
            f(self.nodes.get_mut(&id).unwrap());
        }
    }

    impl LayoutView for View {
        fn parent(&self, id: NodeId) -> Option<NodeId> {
            self.nodes
                .iter()
                .find(|(_, n)| n.children.contains(&id))
                .map(|(p, _)| *p)
        }
        fn children(&self, id: NodeId) -> Vec<NodeId> {
            self.nodes[&id].children.clone()
        }
        fn kind(&self, id: NodeId) -> Option<NodeKind> {
            self.nodes.get(&id).map(|n| n.kind.clone())
        }
        fn display(&self, id: NodeId) -> Option<std::borrow::Cow<'_, Display>> {
            self.nodes[&id]
                .display
                .as_ref()
                .map(std::borrow::Cow::Borrowed)
        }
        fn item(&self, id: NodeId) -> LayoutItem {
            self.nodes[&id].item
        }
        fn insets(&self, id: NodeId) -> Insets {
            self.nodes[&id].insets
        }
        fn visible(&self, id: NodeId) -> bool {
            self.nodes[&id].visible
        }
        fn mask(&self, id: NodeId) -> bool {
            self.nodes[&id].mask
        }
        fn local(&self, _id: NodeId) -> Affine {
            Affine::IDENTITY
        }
    }

    fn rect(w: f64, h: f64) -> NodeKind {
        NodeKind::Rect {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    }

    fn frame(w: f64, h: f64) -> NodeKind {
        NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        }
    }

    fn row(gap: f64, pad: f64) -> Display {
        Display::Flex(Flex {
            column_gap: gap,
            row_gap: gap,
            padding: [pad; 4],
            align_items: AlignItems::Start,
            ..Default::default()
        })
    }

    fn laid(out: &[Laid], id: NodeId) -> (Point, Size) {
        let l = out.iter().find(|l| l.id == id).expect("laid out");
        (l.slot, l.size)
    }

    /// A row places its items one after another from the padding, a gap apart,
    /// each at its own size — the whole of flexbox's simplest case.
    #[test]
    fn a_row_places_items_from_the_padding_a_gap_apart() {
        let mut v = View::default();
        let f = v.add(None, frame(300.0, 100.0));
        v.set(f, |n| n.display = Some(row(10.0, 20.0)));
        let a = v.add(Some(f), rect(40.0, 30.0));
        let b = v.add(Some(f), rect(60.0, 30.0));
        let out = lay_out(&v, f);
        assert_eq!(
            laid(&out, a),
            (Point::new(20.0, 20.0), Size::new(40.0, 30.0))
        );
        assert_eq!(
            laid(&out, b),
            (Point::new(70.0, 20.0), Size::new(60.0, 30.0))
        );
        assert_eq!(
            laid(&out, f).1,
            Size::new(300.0, 100.0),
            "a frame keeps its stored size"
        );
    }

    /// `flex-grow` shares the free space in proportion, and the share lands on the
    /// 1/64 grid (§15 D873) — a third of 100 is not a number f32 or f64 can hold.
    #[test]
    fn grow_shares_the_free_space_on_the_sixty_fourth_grid() {
        let mut v = View::default();
        let f = v.add(None, frame(100.0, 50.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let a = v.add(Some(f), rect(0.0, 10.0));
        let b = v.add(Some(f), rect(0.0, 10.0));
        v.set(a, |n| n.item.grow = 1.0);
        v.set(b, |n| n.item.grow = 2.0);
        let out = lay_out(&v, f);
        let (_, sa) = laid(&out, a);
        let (_, sb) = laid(&out, b);
        assert_eq!(sa.width, (100.0_f64 / 3.0 * 64.0).round() / 64.0);
        assert_eq!(sa.width * 64.0, (sa.width * 64.0).round(), "on the grid");
        assert!((sa.width + sb.width - 100.0).abs() < 1.0 / 32.0);
    }

    /// A shape is not squeezed below its own size in an overflowing row — CSS's
    /// automatic minimum for a replaced element (§15 D872's spike, 40 stays 40).
    ///
    /// **Flip:** a shape answering a min-content width of 0, as an empty box would,
    /// fails here at 30 against 40 — the spike's 30.643, on the 1/64 grid.
    #[test]
    fn a_shape_holds_its_size_in_an_overflowing_row() {
        let mut v = View::default();
        let f = v.add(None, frame(60.0, 50.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let a = v.add(Some(f), rect(40.0, 10.0));
        let b = v.add(Some(f), rect(40.0, 10.0));
        let out = lay_out(&v, f);
        assert_eq!(laid(&out, a).1.width, 40.0);
        assert_eq!(laid(&out, b).1.width, 40.0);
    }

    /// A group with a layout hugs what it holds: its box is its padding plus its
    /// items plus the gaps between them.
    #[test]
    fn a_group_with_a_layout_hugs_its_items() {
        let mut v = View::default();
        let g = v.add(None, NodeKind::Group);
        v.set(g, |n| n.display = Some(row(10.0, 5.0)));
        v.add(Some(g), rect(40.0, 30.0));
        v.add(Some(g), rect(60.0, 20.0));
        let out = lay_out(&v, g);
        assert_eq!(
            laid(&out, g).1,
            Size::new(5.0 + 40.0 + 10.0 + 60.0 + 5.0, 5.0 + 30.0 + 5.0)
        );
    }

    /// Hidden layers, masks and pinned layers are out of the flow: the row closes
    /// up around them, and they get no result.
    #[test]
    fn hidden_masked_and_pinned_layers_leave_the_flow() {
        let mut v = View::default();
        let f = v.add(None, frame(300.0, 100.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let hidden = v.add(Some(f), rect(50.0, 10.0));
        let mask = v.add(Some(f), rect(50.0, 10.0));
        let pinned = v.add(Some(f), rect(50.0, 10.0));
        let kept = v.add(Some(f), rect(50.0, 10.0));
        v.set(hidden, |n| n.visible = false);
        v.set(mask, |n| n.mask = true);
        v.set(pinned, |n| {
            n.insets.right = Some(LengthPct::Px(0.0));
        });
        let out = lay_out(&v, f);
        assert_eq!(
            laid(&out, kept).0.x,
            0.0,
            "the row closed up to the first in-flow layer"
        );
        for id in [hidden, mask, pinned] {
            assert!(out.iter().all(|l| l.id != id), "{id:?} was laid out");
        }
    }

    /// Text keeps each mode's meaning in a row (§15 D875): auto width never wraps
    /// however narrow the row, auto height wraps at the width it is given but not
    /// below its widest word.
    ///
    /// **Flips.** Answering auto-width text's min-content with its widest word and
    /// wrapping it at whatever width taffy settles on — the "CSS default" option
    /// the maintainer turned down — fails the one-line assertion, 116.2 tall
    /// against 19.4. ⚠️ **Wrapping it at a *definite* available width instead does
    /// not bite**, and was the first flip tried: taffy never asks an auto-width
    /// item about a definite width, only its min- and max-content and then the
    /// width it chose, so that input never arrives. The teeth are in min-content.
    #[test]
    fn text_keeps_each_modes_meaning_in_a_narrow_row() {
        let text = |sizing| NodeKind::Text {
            content: "several short words that can wrap".into(),
            style: Box::default(),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let one_line =
            crate::text::measure(crate::node::TextRef::of(&text(TextSizing::Auto)).unwrap());

        let mut v = View::default();
        let f = v.add(None, frame(60.0, 400.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let auto = v.add(Some(f), text(TextSizing::Auto));
        let out = lay_out(&v, f);
        assert_eq!(
            laid(&out, auto).1.height,
            quantize(one_line.height() as f32),
            "auto width stays one line in a 60-wide row"
        );

        let mut v = View::default();
        let f = v.add(None, frame(60.0, 400.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let wraps = v.add(Some(f), text(TextSizing::AutoHeight(500.0)));
        let out = lay_out(&v, f);
        let (_, size) = laid(&out, wraps);
        assert!(
            size.height > one_line.height() * 2.0,
            "auto height wrapped: {size:?}"
        );
        let (widest, _) =
            crate::text::content_widths(crate::node::TextRef::of(&text(TextSizing::Auto)).unwrap());
        assert!(
            size.width >= quantize(widest as f32),
            "and no narrower than its widest word ({widest})"
        );
    }

    /// **An indented paragraph's min-content counts its indent** (§15 D931). A
    /// wrapping text with a 40 px start indent beside a 20 × 20 rect in a 150-wide
    /// row is shrunk to its min-content; that was parley's widest word alone,
    /// 177.58, while the breaker places every line 40 px in — so the text's ink ran
    /// to 216.37 and the rect was laid at 177.58, **inside it**. The assertion is
    /// the visible one: the next item starts at or past the text's ink.
    ///
    /// **Flip run**, `content_widths` returning parley's figures alone: fails on
    /// the one assertion, 177.58 against 216.37, the predicted site.
    #[test]
    fn an_indented_text_is_not_shrunk_into_its_neighbour() {
        let paragraph = crate::typography::ParagraphStyle {
            indent_start: crate::typography::Length::Px(40.0),
            ..Default::default()
        };
        let text = NodeKind::Text {
            content: "short extraordinarilylongword short".into(),
            style: Box::default(),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph,
            block: Default::default(),
            sizing: TextSizing::AutoHeight(500.0),
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let mut v = View::default();
        let f = v.add(None, frame(150.0, 400.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let t = v.add(Some(f), text.clone());
        let r = v.add(Some(f), rect(20.0, 20.0));
        let out = lay_out(&v, f);
        let (_, size) = laid(&out, t);
        // The text drawn at the width it was laid at, as `flexed_text` gives it.
        let mut at = text;
        if let NodeKind::Text { sizing, .. } = &mut at {
            *sizing = TextSizing::AutoHeight(size.width);
        }
        let ink = kurbo::Shape::bounding_box(&crate::text::outline(&crate::text::layout(
            crate::node::TextRef::of(&at).unwrap(),
        )));
        assert!(
            laid(&out, r).0.x >= ink.x1 - 1e-6,
            "the rect at {} is inside the text's ink, which runs to {}",
            laid(&out, r).0.x,
            ink.x1
        );
    }

    /// Whitespace-only text claims no wider a min- or max-content than its auto
    /// box, which is 0 wide. Flip: `content_widths` without its whitespace case →
    /// fails on min, parley's width of the spaces.
    #[test]
    fn whitespace_only_text_claims_no_width_its_box_lacks() {
        let text = NodeKind::Text {
            content: "   ".into(),
            style: Box::default(),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing: TextSizing::Auto,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let parts = crate::node::TextRef::of(&text).unwrap();
        let auto = crate::text::measure(parts).width();
        let (min, max) = crate::text::content_widths(parts);
        assert_eq!(auto, 0.0, "the fixture's auto box is 0 wide");
        assert!(
            min <= auto && max <= auto,
            "min {min}, max {max}, box {auto}"
        );
    }

    /// The reader of that case: a whitespace-only wrapping text with a 40 px
    /// start indent, shrunk in a too-narrow row, is laid at its paragraph edges
    /// alone. Flip: `content_widths` without its whitespace case → fails here,
    /// the spaces' width added to the 40.
    #[test]
    fn a_whitespace_only_wrapping_text_shrinks_to_its_edges() {
        let paragraph = crate::typography::ParagraphStyle {
            indent_start: crate::typography::Length::Px(40.0),
            ..Default::default()
        };
        let text = NodeKind::Text {
            content: "   ".into(),
            style: Box::default(),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph,
            block: Default::default(),
            sizing: TextSizing::AutoHeight(500.0),
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        let mut v = View::default();
        let f = v.add(None, frame(50.0, 400.0));
        v.set(f, |n| n.display = Some(row(0.0, 0.0)));
        let t = v.add(Some(f), text);
        v.add(Some(f), rect(20.0, 20.0));
        let out = lay_out(&v, f);
        let (_, size) = laid(&out, t);
        assert_eq!(size.width, 40.0, "shrunk to its indent, not past it");
    }

    /// A group with its own layout nested in a row is laid out in the same pass:
    /// its size comes from the row, its children from it.
    #[test]
    fn a_nested_container_is_laid_out_in_the_same_pass() {
        let mut v = View::default();
        let outer = v.add(None, frame(300.0, 100.0));
        v.set(outer, |n| n.display = Some(row(0.0, 10.0)));
        let inner = v.add(Some(outer), NodeKind::Group);
        v.set(inner, |n| {
            n.display = Some(Display::Flex(Flex {
                direction: FlexDirection::Column,
                row_gap: 4.0,
                align_items: AlignItems::Start,
                ..Default::default()
            }))
        });
        let a = v.add(Some(inner), rect(20.0, 20.0));
        let b = v.add(Some(inner), rect(30.0, 20.0));
        let out = lay_out(&v, outer);
        assert_eq!(laid(&out, inner).0, Point::new(10.0, 10.0));
        assert_eq!(
            laid(&out, a).0,
            Point::new(0.0, 0.0),
            "in the inner group's own space"
        );
        assert_eq!(laid(&out, b).0, Point::new(0.0, 24.0), "a column, 4 apart");
    }
}
