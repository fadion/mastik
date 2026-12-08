//! Dragging rows in the layers tree: reading the pointer against the drawn rows,
//! the indent-aware drop it names, the hint that shows it, and the move it lands.

#[cfg(test)]
use super::guides::tree_guide_tests;
use super::*;

/// How close to a row's edge counts as "drop between" rather than "drop into".
const EDGE_FRACTION: f32 = 0.3;
/// How far, in indents, the pointer has to leave the level the drag is holding
/// before the drop line moves to another one. See [`depth_asked_for`].
///
/// 0.65 rather than plain rounding's 0.5, which is where two levels are equally
/// close: a still or vertically moving hand sits on it and the line flickers. 0.65
/// (20pt) puts the band outside that jitter while a deliberate sideways move still
/// lands in under one indent.
const STICK: f32 = 0.65;
/// How long a drag has to rest on a collapsed group before it opens, in seconds.
/// Long enough that dragging past a group does not open it. The branch stays open:
/// it writes the same `collapsed` set a caret click does.
const SPRING_SECS: f64 = 1.0;

/// A layer row being dragged, and where it would land if released now.
pub struct LayerDrag {
    /// Every row being carried. Dragging a row that is part of the selection takes
    /// the whole selection, reduced to [`build::outermost`] so a group and
    /// something inside it do not move the inner node twice (§5.7a).
    pub ids: Vec<NodeId>,
    pub target: Option<DropTarget>,
    /// Where the pointer was when the drag started, and the depth of the grabbed
    /// row: the origin the indent gesture is measured from (see
    /// [`depth_asked_for`]).
    pub grab: (f32, usize),
    /// The level the indent gesture is holding — [`depth_asked_for`]'s answer from
    /// last frame, before the boundary's own range clamped it.
    pub level: usize,
    /// The container the drop would land in, as of last frame — the row that paints
    /// its name and glyph in [`color::select_ink`].
    ///
    /// A frame behind by necessity: rows are painted before the walk works out the
    /// drop ([`MastikApp::drop_hint`]). Not merged into [`target`], which is cleared
    /// every frame so that releasing off the tree drops nothing (§15 D19); this is
    /// for painting only and must never decide where a layer lands.
    ///
    /// [`target`]: LayerDrag::target
    pub lit: Option<NodeId>,
    /// The collapsed group the pointer is resting on, and the time it arrived —
    /// [`SPRING_SECS`] later the branch opens. `None` whenever the pointer is off
    /// one, so the wait restarts rather than accumulates.
    pub spring: Option<(NodeId, f64)>,
    /// Why the drop under the pointer is refused, when the reason is one kind per
    /// set (§15 D1003 (5), [`MastikApp::set_refusal`]) — said by the release.
    /// Cleared every frame with [`target`].
    ///
    /// [`target`]: LayerDrag::target
    pub refused: Option<&'static str>,
}

/// Where a dragged row would be inserted: a slot in one parent's child list.
/// The affordance is chosen from [`DropSpot`]; `plan_layer_move` only wants the
/// parent and the index.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DropTarget {
    pub parent: NodeId,
    pub index: usize,
}

/// The operations a layer-tree drop turns into, and whether any of them crossed
/// a parent boundary (which is only used to word the status line).
pub(crate) struct MovePlan {
    pub ops: Vec<Operation>,
    pub reparented: bool,
}

/// Plan the drop of `moving` into `target`, as one list of operations.
///
/// Every index is computed against the list the previous operations leave behind
/// (as `build::z_order` does), so the touched child lists are simulated. A free
/// function so it can be tested without an `MastikApp`.
pub(crate) fn plan_layer_move(
    doc: &mastik_core::Document,
    res: &mastik_core::Resolved,
    moving: &[NodeId],
    target: DropTarget,
) -> Result<MovePlan, mastik_core::OpError> {
    let mut sim: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
    let list_for = |sim: &mut HashMap<NodeId, Vec<NodeId>>, p: NodeId| {
        sim.entry(p).or_insert_with(|| {
            doc.get(p)
                .map(|n| n.children().to_vec())
                .unwrap_or_default()
        });
    };
    list_for(&mut sim, target.parent);

    let mut ops = Vec::new();
    let mut reparented = false;
    let mut slot = target.index;
    for id in moving {
        let Some(from) = doc.get(*id).and_then(|n| n.parent()) else {
            continue;
        };
        list_for(&mut sim, from);
        let Some(at_from) = sim[&from].iter().position(|c| c == id) else {
            continue;
        };
        sim.get_mut(&from).expect("just listed").remove(at_from);
        // Lifting a row out of the destination list ahead of the drop slot
        // shifts everything after it down by one.
        if from == target.parent && at_from < slot {
            slot -= 1;
        }
        let to = sim.get_mut(&target.parent).expect("listed first");
        let at = slot.min(to.len());
        to.insert(at, *id);

        if from == target.parent {
            if at != at_from {
                ops.push(Operation::Reorder { id: *id, index: at });
            }
        } else {
            reparented = true;
            ops.extend(build::reparent_preserving_world(doc, res, *id, target.parent, at)?.0);
        }
        slot = at + 1;
    }
    // A plan whose composition is the identity is no plan (§15 D532): the per-row
    // test above misses a run dropped right after itself, and no per-operation
    // guard can see it. Only when nothing was reparented, since `sim` does not
    // model a reparent's transform ops.
    if !reparented
        && sim
            .iter()
            .all(|(p, list)| doc.get(*p).is_some_and(|n| n.children() == list.as_slice()))
    {
        ops.clear();
    }
    Ok(MovePlan { ops, reparented })
}

/// Which edge of a row an insertion line sits on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum RowEdge {
    Top,
    Bottom,
}

/// Width of the insertion line, in points. 1pt is a hairline the eye has to hunt for
/// on the most important thing a drag says; the 1pt "inside" outline is already the
/// heavier mark by area.
const DROP_LINE_PT: f32 = 2.0;

/// Where the insertion line goes: the middle of the `gap` between the two rows the
/// boundary separates, not either row's own edge. The rows do not touch, so a
/// boundary has two y coordinates one `item_spacing.y` apart;
/// `upper.bottom() + gap/2` and `lower.top() - gap/2` are the same number.
/// [`boundary_y`] asks for only one edge per boundary, but using `rect.top()` would
/// move the line a pixel at every boundary.
fn drop_line_y(rect: egui::Rect, edge: RowEdge, gap: f32) -> f32 {
    match edge {
        RowEdge::Top => rect.top() - gap / 2.0,
        RowEdge::Bottom => rect.bottom() + gap / 2.0,
    }
}

/// The y of screen boundary `boundary`, the gap above `rows[boundary]`: `0` is the
/// top of the list and `rows.len()` the bottom, so `n` rows have `n + 1`.
///
/// Naming a boundary from the screen gives exactly one line per boundary; two
/// strokes at one y composite into a heavier line, and two lines around one row
/// read as the "inside" box (§9.4). It is also the unit [`depth_range`] needs.
fn boundary_y(rows: &[TreeRow], boundary: usize, gap: f32) -> Option<f32> {
    match boundary.checked_sub(1) {
        // Below the row above it — which is every boundary but the topmost.
        Some(above) => rows
            .get(above)
            .map(|r| drop_line_y(r.rect, RowEdge::Bottom, gap)),
        None => rows.first().map(|r| drop_line_y(r.rect, RowEdge::Top, gap)),
    }
}

/// The depth the pointer is asking for, before the tree gets a say: one level per
/// [`INDENT`] moved sideways from where the drag was picked up.
///
/// Relative to the grab, never absolute: a row is picked up by its name, which at
/// depth 1 already starts 45pt in, so an absolute reading would jump a level before
/// the pointer moved.
///
/// `held` is the level this returned last frame, giving hysteresis: the level only
/// changes once the pointer is [`STICK`] of an indent from the held one, then
/// re-rounds to the nearest. It must be this function's own answer, not the clamped
/// one the drop used, or a one-level gap would re-origin the gesture. Floored at 1
/// only because the arithmetic runs through a `usize`; [`drop_spot`] clamps into
/// [`depth_range`].
fn depth_asked_for(grab_depth: usize, grab_x: f32, x: f32, held: usize) -> usize {
    let raw = grab_depth as f32 + (x - grab_x) / INDENT;
    let level = if (raw - held as f32).abs() > STICK {
        raw.round()
    } else {
        held as f32
    };
    level.max(1.0) as usize
}

/// The depths a drop at screen boundary `boundary` may take, shallowest first.
///
/// This is the whole of indent-aware dropping: a gap offers one insertion point per
/// level the two rows share.
///
/// - The shallowest is the depth of the row below, a hard floor (anything shallower
///   would close containers the rows below are still inside). The last boundary has
///   no row below and bottoms out at the top level.
/// - The deepest is the depth of the row above, or the floor if that is deeper. That
///   covers "drop in as first child" without recording whether a container is open:
///   an expanded container's children are drawn directly below it, and a collapsed
///   one offers only its own level (the outline on its row is the way in, §9.4).
///
/// The ends never cross; when the floor is deeper it becomes both ends.
pub(super) fn depth_range(rows: &[TreeRow], boundary: usize) -> std::ops::RangeInclusive<usize> {
    let above = boundary.checked_sub(1).and_then(|i| rows.get(i));
    let below = rows.get(boundary);
    // No row below is the bottom of the tree (top level only); no row above is the
    // top, where the first row's own level is the only offer.
    let shallowest = below.map_or(1, |b| b.depth);
    let deepest = above.map_or(shallowest, |a| a.depth).max(shallowest);
    shallowest..=deepest
}

/// Where in the tree the pointer is, before the document says whether the drop is
/// legal. Pure screen geometry; [`MastikApp::drop_hint`] turns one into a
/// [`DropTarget`].
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum DropSpot {
    /// Inside the container row at this index in `rows`, at the top of its list.
    Into(usize),
    /// Between rows, at [`boundary_y`]'s boundary and the given depth.
    Between { boundary: usize, depth: usize },
}

/// What one frame's pointer says: where the drop would go, and the level the indent
/// gesture is now holding. `spot`'s depth is clamped into what the boundary offers;
/// `level` is not, and is what feeds [`depth_asked_for`] next frame.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct DropRead {
    spot: DropSpot,
    level: usize,
}

/// Read the pointer against the drawn rows: which boundary it is at, or which
/// container it is inside.
///
/// [`EDGE_FRACTION`] of a container row at each end means "between", the middle
/// "inside" (§9.4). Horizontally the pointer may leave the panel to the left: the
/// whole row is the drag handle, so a gutter grab is a few points from the edge and
/// one [`INDENT`] of leftward travel leaves the panel; refusing it would make the
/// outdent work from some grab points only
/// (`the_outdent_still_works_when_the_pointer_has_left_the_panel`). To the right
/// the rect bounds it.
fn drop_spot(
    rows: &[TreeRow],
    pointer: egui::Pos2,
    grab: (f32, usize),
    held: usize,
) -> Option<DropRead> {
    let (grab_x, grab_depth) = grab;
    // The first row the pointer has not passed the bottom of, not the row it is
    // inside: containment would leave a dead band in each inter-row gap. A gap picks
    // the row below, whose `t` is negative. Off the top of the list is not a drop.
    let (i, row) = rows
        .iter()
        .enumerate()
        .find(|(_, r)| pointer.y <= r.rect.bottom())?;
    if i == 0 && pointer.y < row.rect.top() {
        return None;
    }
    if pointer.x > row.rect.right() {
        return None;
    }
    let t = (pointer.y - row.rect.top()) / row.rect.height();
    if row.container && t > EDGE_FRACTION && t < 1.0 - EDGE_FRACTION {
        // The level is carried through: zeroing it would re-origin the gesture.
        return Some(DropRead {
            spot: DropSpot::Into(i),
            level: held,
        });
    }
    // A row's top edge is the boundary of the same index; its bottom edge is the next one.
    let boundary = if t < 0.5 { i } else { i + 1 };
    let range = depth_range(rows, boundary);
    let level = depth_asked_for(grab_depth, grab_x, pointer.x, held);
    Some(DropRead {
        spot: DropSpot::Between {
            boundary,
            depth: level.clamp(*range.start(), *range.end()),
        },
        level,
    })
}

impl MastikApp {
    /// Hold a drag on a collapsed group for [`SPRING_SECS`] and the branch opens.
    ///
    /// `on` is the group the pointer is resting on; `None` restarts the wait. The
    /// repaint request is the timing: a still hand wakes egui for nothing, and
    /// `layers_tree`'s per-frame repaint during a drag would otherwise be the only
    /// thing reading the clock.
    fn spring_load(&mut self, ui: &egui::Ui, on: Option<NodeId>) {
        let now = ui.input(|i| i.time);
        let Some(drag) = self.layers.drag.as_mut() else {
            return;
        };
        let Some(id) = on else {
            drag.spring = None;
            return;
        };
        match drag.spring {
            // Still on the same group: open it once the wait is up.
            Some((waiting, since)) if waiting == id => {
                if now - since >= SPRING_SECS {
                    drag.spring = None;
                    self.layers.collapsed.remove(&id);
                } else {
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_secs_f64(
                            SPRING_SECS - (now - since),
                        ));
                }
            }
            // A different group, or none until now: start the wait here.
            _ => {
                drag.spring = Some((id, now));
                ui.ctx()
                    .request_repaint_after(std::time::Duration::from_secs_f64(SPRING_SECS));
            }
        }
    }

    /// Turn a [`DropSpot`] into the parent and index the document will be asked
    /// for, or `None` where that drop is not allowed.
    ///
    /// The reversed walk is the whole of the arithmetic: a slot below a row on
    /// screen is before it in the model, and the top of a container's list is
    /// `child_count`. A drop indented out of a container lands beside an ancestor,
    /// so the row is walked up to the depth the pointer asked for and that node's
    /// slot is the answer (the row itself at its own level).
    fn resolve_drop(
        &self,
        rows: &[TreeRow],
        spot: DropSpot,
        dragged: &[NodeId],
    ) -> Option<DropTarget> {
        let target = self.drop_slot(rows, spot)?;
        // The destination must not be inside what is carried. Asked of the parent,
        // not the row under the pointer, which sits on a dragged row's own child
        // throughout an outdent.
        if dragged
            .iter()
            .any(|d| *d == target.parent || self.is_ancestor_of(*d, target.parent))
        {
            return None;
        }
        // A frame never sits under a boolean or a mask, nor in a shape (§5.3, §15
        // D876); every carried row must be welcome, and a set takes them together
        // (`variant::takes_together`, §15 D1003 (5)).
        (dragged
            .iter()
            .all(|d| self.drop_is_legal(*d, target.parent))
            && mastik_core::variant::takes_together(&self.session.doc, target.parent, dragged))
        .then_some(target)
    }

    /// [`Self::resolve_drop`]'s geometry half: the parent and index `spot` names,
    /// split out so a refused drop can still say which parent refused it
    /// ([`Self::set_refusal`]).
    fn drop_slot(&self, rows: &[TreeRow], spot: DropSpot) -> Option<DropTarget> {
        let target = match spot {
            // Into the container, at the end of its list: the top of it on screen.
            DropSpot::Into(i) => {
                let parent = rows.get(i)?.id;
                DropTarget {
                    parent,
                    index: self.child_count(parent),
                }
            }
            DropSpot::Between { boundary, depth } => {
                match boundary.checked_sub(1).and_then(|i| rows.get(i)) {
                    // One level in from the row above: inside it, at the top of its
                    // list. [`depth_range`] only offers this for an open container.
                    Some(above) if depth > above.depth => DropTarget {
                        parent: above.id,
                        index: self.child_count(above.id),
                    },
                    Some(above) => {
                        let anchor = self.ancestor_at_depth(above.id, above.depth, depth)?;
                        let parent = self.session.doc.get(anchor)?.parent()?;
                        let index = self
                            .session
                            .doc
                            .get(parent)?
                            .children()
                            .iter()
                            .position(|c| *c == anchor)?;
                        DropTarget { parent, index }
                    }
                    // The top of the whole list, the end of the root's; the depth test
                    // is belt and braces, as [`depth_range`] offers only level 1 here.
                    None if depth == 1 => {
                        let root = self.session.page;
                        DropTarget {
                            parent: root,
                            index: self.child_count(root),
                        }
                    }
                    None => return None,
                }
            }
        };
        Some(target)
    }

    /// Why the layers in `dragged` may not go into `parent`, when the reason is one
    /// kind per set (§15 D1003 (5)) — the message the release says, as the canvas's
    /// move does (`canvas::SET_OF_ANOTHER_KIND`, `canvas::SET_OF_MIXED_KINDS`).
    /// `None` for any other refusal, which the missing hint already says.
    fn set_refusal(&self, parent: NodeId, dragged: &[NodeId]) -> Option<&'static str> {
        let doc = &self.session.doc;
        if !mastik_core::variant::is_set(doc, parent) {
            return None;
        }
        let another = dragged.iter().filter_map(|d| doc.get(*d)).any(|n| {
            n.component()
                && n.parent() != Some(parent)
                && !mastik_core::variant::fits_set(doc, parent, n.kind(), Some(n.id()))
        });
        if another {
            Some(crate::canvas::SET_OF_ANOTHER_KIND)
        } else if !mastik_core::variant::takes_together(doc, parent, dragged) {
            Some(crate::canvas::SET_OF_MIXED_KINDS)
        } else {
            None
        }
    }

    /// Walk `id`, which is at `depth`, up to the ancestor sitting at `want`. `id` itself
    /// when the two are equal; `None` if `want` is deeper, which [`depth_range`] never
    /// asks for.
    fn ancestor_at_depth(&self, id: NodeId, depth: usize, want: usize) -> Option<NodeId> {
        let mut cursor = id;
        for _ in 0..depth.checked_sub(want)? {
            cursor = self.session.doc.get(cursor)?.parent()?;
        }
        Some(cursor)
    }

    pub(in crate::panels) fn drop_is_legal(&self, dragged: NodeId, parent: NodeId) -> bool {
        let Some(node) = self.session.doc.get(dragged) else {
            return false;
        };
        let Some(parent_node) = self.session.doc.get(parent) else {
            return false;
        };
        let doc = &self.session.doc;
        // The ancestor half (§15 D876) is what a kind pair cannot see, and the
        // component half (`component::can_hold`) what neither sees (§15 D1003 (5)).
        // The canvas asks the same predicate.
        build::can_parent(parent_node.kind(), node.kind())
            // A slice has no outline to be an operand with.
            && !(matches!(parent_node.kind(), NodeKind::Boolean { .. })
                && matches!(node.kind(), NodeKind::Slice { .. }))
            && (doc.frame_may_sit_under(parent) || !doc.holds_a_frame(dragged))
            && mastik_core::component::can_hold(doc, parent, dragged)
            // A list frame holds its template and copies only, and keeps them
            // (`list::bad_templates`): nothing enters one, nothing leaves one.
            && (node.parent() == Some(parent)
                || (parent_node.list().is_none()
                    && node
                        .parent()
                        .and_then(|p| doc.get(p))
                        .is_none_or(|p| p.list().is_none())))
    }

    /// Read the pointer against the rows the walk just drew: work out where the drag
    /// would land, record it for the release, and draw the affordance that says so.
    ///
    /// One pass after the walk, because an indent-aware drop is a claim about the row
    /// above a boundary and the row below it at once. The hint is drawn only where
    /// the drop is legal.
    pub(super) fn drop_hint(&mut self, ui: &egui::Ui, rows: &[TreeRow]) {
        let Some(drag) = self.layers.drag.as_ref() else {
            return;
        };
        // A drag with no button behind it paints nothing and lands nothing (§15
        // D471, D582): a drag stranded by the view-switch chord would otherwise turn
        // a resting pointer into a live drop that the next click's release commits.
        // The release frame is admitted, since egui clears the button state on the
        // frame that processes it; any other frame with no button drops the drag.
        let (down, released) =
            ui.input(|i| (i.pointer.primary_down(), i.pointer.primary_released()));
        if !down && !released {
            self.layers.drag = None;
            return;
        }
        let (grab, held) = (drag.grab, drag.level);
        let dragged = drag.ids.clone();
        // `pointer_interact_pos` against the row rects, never `resp.hovered()`
        // (§15 D19; see `layers_row`).
        let Some(pointer) = ui.ctx().pointer_interact_pos() else {
            return;
        };
        let Some(read) = drop_spot(rows, pointer, grab, held) else {
            // Off the tree the level is still carried, so coming back does not
            // restart the gesture.
            self.spring_load(ui, None);
            return;
        };
        let spot = read.spot;
        // Only the "inside this one" zone springs: opening a branch from a row's
        // edge would shift the rows below out from under an aimed drop.
        self.spring_load(
            ui,
            match spot {
                DropSpot::Into(i) if rows[i].closed => Some(rows[i].id),
                _ => None,
            },
        );
        let Some(target) = self.resolve_drop(rows, spot, &dragged) else {
            let why = self
                .drop_slot(rows, spot)
                .and_then(|t| self.set_refusal(t.parent, &dragged));
            if let Some(d) = self.layers.drag.as_mut() {
                d.refused = why;
            }
            return;
        };
        if let Some(d) = self.layers.drag.as_mut() {
            d.target = Some(target);
            d.level = read.level;
        }

        let painter = ui.painter();
        // Framing the row's tint, not its content, which runs as wide as the
        // widest name.
        let band =
            |row: egui::Rect| egui::Rect::from_x_y_ranges(self.tree_band_x(row), row.y_range());
        match spot {
            DropSpot::Into(i) => {
                painter.rect_stroke(
                    band(rows[i].rect),
                    egui::CornerRadius::same(crate::ui::LIST_ROW_RADIUS),
                    egui::Stroke::new(1.0, color::SELECT),
                    egui::StrokeKind::Inside,
                );
            }
            DropSpot::Between { boundary, depth } => {
                // Which container the line lands in is said by the destination
                // row's blue ink, not here (`drop_host` in [`MastikApp::layers_row`],
                // [`LayerDrag::lit`]).
                let Some(y) = boundary_y(rows, boundary, ui.spacing().item_spacing.y) else {
                    return;
                };
                let (y, width) = snap_across(y, DROP_LINE_PT, ui.ctx().pixels_per_point());
                // Every row spans the panel, so any gives the two ends.
                let rect = rows[boundary.min(rows.len() - 1)].rect;
                let ends = band(rect);
                // The line starts at the level's own indent: that is what says
                // which depth an ambiguous drop takes.
                painter.line_segment(
                    [
                        egui::pos2((rect.left() + indent_of(depth)).max(ends.left()), y),
                        egui::pos2(ends.right(), y),
                    ],
                    egui::Stroke::new(width, color::SELECT),
                );
            }
        }
    }

    /// Land the dragged rows, as one transaction and so one undo step. The index
    /// arithmetic is [`plan_layer_move`]'s.
    ///
    /// A dragged id gone from the document is dropped, not fatal. The carried set
    /// is re-sorted into document order. An empty plan commits nothing. The status
    /// line names the verb (*Moved* when `plan.reparented`, else *Reordered*) and
    /// the count.
    pub(super) fn finish_layer_drag(&mut self) {
        let Some(drag) = self.layers.drag.take() else {
            return;
        };
        let Some(target) = drag.target else {
            // A drop refused for one kind per set says why, as the canvas's does
            // (§15 D1003 (5)); any other refusal is the hint that never lit.
            if let Some(why) = drag.refused {
                self.session.info(why);
            }
            return;
        };

        // Document order, not click order.
        let order = mastik_core::build::subtree_nodes(&self.session.doc, &[self.session.page]);
        let mut moving: Vec<NodeId> = drag
            .ids
            .into_iter()
            .filter(|id| self.session.doc.contains(*id))
            .collect();
        let rank: std::collections::HashMap<NodeId, usize> =
            order.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        moving.sort_by_key(|id| rank.get(id).copied().unwrap_or(usize::MAX));
        if moving.is_empty() {
            return;
        }

        let n = moving.len();
        match plan_layer_move(&self.session.doc, &self.session.resolved, &moving, target) {
            Ok(plan) if plan.ops.is_empty() => {}
            Ok(plan) => {
                // Not *Move*: a drop changes a slot, and a layout's shift for it
                // is not a move *Transform again* should learn.
                let step = match plan.reparented {
                    true => "Move layer",
                    false => "Reorder",
                };
                self.session.name_step(step, icon::ARROWS_OUT_CARDINAL);
                if self.session.commit(Transaction(plan.ops)) {
                    self.session.info(match (plan.reparented, n) {
                        (true, 1) => "Moved layer".to_string(),
                        (true, n) => format!("Moved {n} layers"),
                        (false, 1) => "Reordered".to_string(),
                        (false, n) => format!("Reordered {n} layers"),
                    });
                }
            }
            Err(e) => self.session.fail(format!("Cannot move layer: {e}")),
        }
    }

    /// Whether `ancestor` is on `id`'s parent chain.
    fn is_ancestor_of(&self, ancestor: NodeId, id: NodeId) -> bool {
        self.session.doc.ancestors(id).any(|p| p == ancestor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
    use mastik_core::{Document, IdSource, Resolved};

    /// Root → one frame holding `n` rects, in document order.
    fn tree(n: usize) -> (Document, Resolved, NodeId, Vec<NodeId>) {
        let mut ids = IdSource::new(0x1AEA);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let frame = ids.mint();
        let mut ops = vec![Operation::CreateNode {
            id: frame,
            parent: root,
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 300.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((10.0, 10.0))),
            name: None,
        }];
        let kids: Vec<NodeId> = (0..n).map(|_| ids.mint()).collect();
        for (i, id) in kids.iter().enumerate() {
            ops.push(Operation::CreateNode {
                id: *id,
                parent: frame,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).unwrap();
        let res = Resolved::rebuild(&doc);
        (doc, res, frame, kids)
    }

    fn children(doc: &Document, parent: NodeId) -> Vec<NodeId> {
        doc.get(parent).unwrap().children().to_vec()
    }

    /// Three rows dropped at one index arrive in order and stay together.
    #[test]
    fn several_rows_dropped_together_keep_their_order() {
        let (mut doc, res, frame, k) = tree(5);
        // Move c, d, e to the very front, in that order.
        let plan = plan_layer_move(
            &doc,
            &res,
            &[k[2], k[3], k[4]],
            DropTarget {
                parent: frame,
                index: 0,
            },
        )
        .unwrap();
        doc.apply(&Transaction(plan.ops)).unwrap();
        assert_eq!(
            children(&doc, frame),
            vec![k[2], k[3], k[4], k[0], k[1]],
            "the three moved rows should lead, in their own order"
        );
    }

    /// A drop at an index after the lifted rows accounts for their removal.
    #[test]
    fn a_drop_after_the_moved_rows_accounts_for_their_removal() {
        let (mut doc, res, frame, k) = tree(5);
        // Move a and b to sit between d and e.
        let plan = plan_layer_move(
            &doc,
            &res,
            &[k[0], k[1]],
            DropTarget {
                parent: frame,
                index: 4,
            },
        )
        .unwrap();
        doc.apply(&Transaction(plan.ops)).unwrap();
        assert_eq!(children(&doc, frame), vec![k[2], k[3], k[0], k[1], k[4]]);
    }

    /// Rows from two different parents land in one, in order.
    #[test]
    fn rows_gathered_from_two_parents_land_in_order() {
        let (mut doc, _res, frame, k) = tree(2);
        // A second frame with two rects of its own.
        let mut ids = IdSource::new(0x2BEB);
        let other = ids.mint();
        let x = ids.mint();
        let y = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: other,
                parent: doc.first_page(),
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((500.0, 0.0))),
                name: None,
            },
            Operation::CreateNode {
                id: x,
                parent: other,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::CreateNode {
                id: y,
                parent: other,
                index: 1,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
        ]))
        .unwrap();
        let res = Resolved::rebuild(&doc);

        // One row from each frame, into the first frame at the front.
        let plan = plan_layer_move(
            &doc,
            &res,
            &[k[1], y],
            DropTarget {
                parent: frame,
                index: 0,
            },
        )
        .unwrap();
        assert!(plan.reparented, "one of them crossed a parent");
        doc.apply(&Transaction(plan.ops)).unwrap();
        assert_eq!(children(&doc, frame), vec![k[1], y, k[0]]);
        assert_eq!(children(&doc, other), vec![x]);
    }

    /// A reparented row does not move on screen (a raw `Reparent` would teleport it).
    #[test]
    fn a_reparented_row_does_not_move_on_screen() {
        let (mut doc, res, frame, k) = tree(1);
        let before = res.world_bounds(k[0]).unwrap();
        let root = doc.first_page();
        let plan = plan_layer_move(
            &doc,
            &res,
            &[k[0]],
            DropTarget {
                parent: root,
                index: 0,
            },
        )
        .unwrap();
        doc.apply(&Transaction(plan.ops)).unwrap();
        let after = Resolved::rebuild(&doc).world_bounds(k[0]).unwrap();
        assert!(
            (after.min_x() - before.min_x()).abs() < 1e-9
                && (after.min_y() - before.min_y()).abs() < 1e-9,
            "the layer teleported: {before:?} -> {after:?}"
        );
        let _ = frame;
    }

    /// A drop that lands the rows where they already are plans nothing (§15 D532).
    /// flip: remove the composition test in `plan_layer_move` → fails at index 2
    /// with two rows (indices 0 and 1 stay green either way).
    #[test]
    fn a_drop_that_moves_nothing_plans_nothing() {
        let (doc, res, frame, k) = tree(3);
        let plan = |moving: &[NodeId], index: usize| {
            plan_layer_move(
                &doc,
                &res,
                moving,
                DropTarget {
                    parent: frame,
                    index,
                },
            )
            .expect("a plan")
        };

        // The whole run, dropped at each boundary that leaves it where it is.
        for index in [0, 1, 2] {
            assert!(
                plan(&[k[0], k[1]], index).ops.is_empty(),
                "two rows dropped at {index} land where they already are"
            );
        }
        // Controls: a real move still plans, and the single-row case stays correct.
        assert_eq!(
            plan(&[k[0], k[1]], 3).ops.len(),
            2,
            "and a drop that does move still plans both rows"
        );
        assert!(plan(&[k[0]], 0).ops.is_empty());
        assert_eq!(plan(&[k[0]], 3).ops.len(), 1);
    }

    /// One boundary, one y, whichever row's edge is asked.
    #[test]
    fn both_sides_of_a_boundary_put_the_line_in_the_same_place() {
        for gap in [0.0_f32, 1.0, 2.0, 6.0] {
            let upper = egui::Rect::from_min_size(egui::pos2(0.0, 40.0), egui::vec2(240.0, ROW_H));
            let lower = egui::Rect::from_min_size(
                egui::pos2(0.0, upper.bottom() + gap),
                egui::vec2(240.0, ROW_H),
            );
            let from_above = drop_line_y(upper, RowEdge::Bottom, gap);
            let from_below = drop_line_y(lower, RowEdge::Top, gap);
            assert!(
                (from_above - from_below).abs() < 1e-4,
                "gap {gap}: {from_above} from above, {from_below} from below"
            );
            assert!(
                from_above >= upper.bottom() - 1e-4 && from_above <= lower.top() + 1e-4,
                "gap {gap}: {from_above} is outside [{}, {}]",
                upper.bottom(),
                lower.top()
            );
        }
    }

    /// The drop line is the same weight wherever it lands: both edges sit on device
    /// pixel boundaries.
    #[test]
    fn the_drop_line_lands_on_whole_device_pixels() {
        for ppp in [1.0_f32, 1.25, 1.5, 1.75, 2.0] {
            for y in [40.0_f32, 66.5, 92.25, 118.7, 145.05] {
                let (snapped, width) = snap_across(y, DROP_LINE_PT, ppp);
                let px = width * ppp;
                assert!(
                    (px - px.round()).abs() < 1e-4 && px >= 1.0,
                    "width {width} is {px} device px at {ppp}"
                );
                for edge in [snapped - width / 2.0, snapped + width / 2.0] {
                    let e = edge * ppp;
                    assert!(
                        (e - e.round()).abs() < 1e-4,
                        "edge {edge} is {e} device px at {ppp} (y={y})"
                    );
                }
                assert!(
                    (snapped - y).abs() <= 1.0 / ppp,
                    "snapping moved the line from {y} to {snapped} at {ppp}"
                );
            }
        }
    }
}

/// Dropping follows the indent: one gap between two rows is a *run* of insertion
/// points, one per level, and the pointer's x picks which.
#[cfg(test)]
mod drop_indent_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource};

    /// ```text
    /// root
    /// ├ 0 e            ← drawn last, at the bottom
    /// └ 1 frame
    ///     ├ 0 d
    ///     └ 1 group
    ///         ├ 0 c1
    ///         └ 1 c2   ← drawn first inside the group
    /// ```
    ///
    /// The walk reverses each child list (§5.3), so top to bottom the rows are
    /// `frame, group, c2, c1, d, e` at depths `1, 2, 3, 3, 2, 1`. The group holds two
    /// rects (else dragging one to the group's bottom is a drop beside itself) and
    /// the frame holds `d` (else the boundary under the group offers one level).
    struct Fixture {
        app: MastikApp,
        root: NodeId,
        frame: NodeId,
        group: NodeId,
        c1: NodeId,
        c2: NodeId,
        d: NodeId,
        e: NodeId,
    }

    fn fixture(ctx: &egui::Context) -> Fixture {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x0D40);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, group) = (ids.mint(), ids.mint());
        let (c1, c2, d, e) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let rect = |id, parent, index| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        };
        let ops = vec![
            rect(e, root, 0),
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 1,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 300.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            rect(d, frame, 0),
            Operation::CreateNode {
                id: group,
                parent: frame,
                index: 1,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            rect(c1, group, 0),
            rect(c2, group, 1),
        ];
        doc.apply(&Transaction(ops)).expect("the tree");
        app.session.adopt_document(doc, None);
        Fixture {
            app,
            root,
            frame,
            group,
            c1,
            c2,
            d,
            e,
        }
    }

    /// A drop is refused where `apply` would refuse the reparent, ancestors included
    /// (§15 D870, D876): a card's group goes into a plain group, not into a mask.
    /// flip: delete the `frame_may_sit_under || !holds_a_frame` clause → fails at
    /// "a card's group into a mask".
    #[test]
    fn a_frame_cannot_be_dropped_under_a_mask_at_any_depth() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xD4A);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (page, masked, r, plain, holder, card) = (
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
        );
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(page, root, frame()),
            create(masked, page, NodeKind::Group),
            create(
                r,
                masked,
                NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
            ),
            Operation::SetMask {
                id: masked,
                mask: true,
            },
            create(plain, page, NodeKind::Group),
            create(holder, page, NodeKind::Group),
            create(card, holder, frame()),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);

        assert!(app.drop_is_legal(card, plain), "a card into a group");
        assert!(
            app.drop_is_legal(holder, plain),
            "a card's group into a group"
        );
        assert!(
            !app.drop_is_legal(holder, masked),
            "a card's group into a mask"
        );
        assert!(!app.drop_is_legal(card, masked), "a card into a mask");
    }

    /// A drop is refused where the component rules would refuse it (§15 D1003 (5)):
    /// a main into a main, while a rect into it and a main in its own parent are fine.
    /// flip: delete the `component::can_hold` clause → fails at "a main into a main".
    #[test]
    fn a_main_cannot_be_dropped_into_a_main() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xD4B);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (k, m, r) = (ids.mint(), ids.mint(), ids.mint());
        let create = |id, kind| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(k, frame()),
            create(m, frame()),
            create(
                r,
                NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
            ),
            Operation::SetComponent {
                id: k,
                component: true,
            },
            Operation::SetComponent {
                id: m,
                component: true,
            },
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);

        assert!(!app.drop_is_legal(m, k), "a main into a main");
        assert!(app.drop_is_legal(r, k), "a rect into a main");
        assert!(app.drop_is_legal(m, root), "a main in its own parent");
    }

    /// A list frame lists its template and not its copies, wears its row count
    /// where a frame wears its size, and takes no layer dropped in; its template
    /// may stay where it is.
    /// flip: the tree listing a list's copies → fails at "the template only";
    /// the badge as the frame's size → fails at "3 rows"; `drop_is_legal`
    /// without its list clause → fails at "nothing enters a list".
    #[test]
    fn a_list_lists_its_template_counts_its_rows_and_takes_no_drop() {
        use mastik_core::chart::{Column, ColumnId, Table};
        use mastik_core::list::{self, DataSet, Source};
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
        let board = serde_json::to_value(NodeKind::Artboard {
            size: Size::new(120.0, 30.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        })
        .unwrap();
        let main = verb(
            &mut app,
            "create_node",
            json!({ "parent": page, "kind": board, "name": "Row", "x": -4000 }),
        )[0];
        verb(
            &mut app,
            "make_component",
            json!({ "nodes": [main.to_wire()] }),
        );
        let inst = verb(
            &mut app,
            "create_instance",
            json!({ "main": main.to_wire(), "parent": page, "x": 0, "y": 0 }),
        )[0];
        let rect = verb(
            &mut app,
            "create_node",
            json!({ "parent": page, "kind": serde_json::to_value(NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            }).unwrap(), "x": 400, "y": 0 }),
        )[0];
        let set = DataSet {
            id: app.session.ids.mint_data_set(),
            name: "rows.csv".into(),
            table: Table {
                columns: vec![Column {
                    id: ColumnId(0),
                    name: "title".into(),
                }],
                rows: vec![vec!["A".into()], vec!["B".into()], vec!["C".into()]],
            },
            source: None,
            pictures: Vec::new(),
        };
        let (tx, l) = list::make(
            &app.session.doc,
            &app.session.resolved,
            &mut app.session.ids,
            inst,
            Source::New(set),
        )
        .unwrap();
        assert!(app.commit_edit(tx));
        let copies = app
            .session
            .doc
            .get(l)
            .unwrap()
            .list()
            .unwrap()
            .copies
            .clone();
        assert_eq!(copies.len(), 2, "fixture: three rows");

        let rows: Vec<NodeId> = app.flat_rows(None).iter().map(|r| r.id).collect();
        let under: Vec<NodeId> = rows
            .iter()
            .copied()
            .filter(|r| app.session.doc.get(*r).and_then(|n| n.parent()) == Some(l))
            .collect();
        assert_eq!(under, [inst], "the template only");

        let texts: Vec<String> = pump(&mut app, &ctx, None)
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect();
        assert!(texts.iter().any(|t| t == "3 rows"), "3 rows: {texts:?}");

        assert!(!app.drop_is_legal(rect, l), "nothing enters a list");
        assert!(app.drop_is_legal(inst, l), "its template stays");
    }

    /// A set keeps to one kind through the panel, and a refused drop says why (§15
    /// D1003 (5)): mixed kinds onto an empty set, and a group main onto a set of
    /// frames, are refused with the canvas's message (`LayerDrag::refused`).
    /// flip: delete the `takes_together` clause from `resolve_drop` → fails at "a
    /// frame main and a group main together into an empty set"; delete the
    /// `drag.refused` read from `finish_layer_drag` → fails at "the release says why".
    #[test]
    fn a_set_keeps_to_one_kind_and_a_refused_drop_says_why() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xD4C);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [e, s, v, f, g, r] = [(); 6].map(|_| ids.mint());
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(40.0, 40.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let set = |id| Operation::SetVariantSet {
            id,
            set: Some(Default::default()),
        };
        let main = |id| Operation::SetComponent {
            id,
            component: true,
        };
        doc.apply(&Transaction(vec![
            create(e, root, frame()),
            create(s, root, frame()),
            create(v, s, frame()),
            create(f, root, frame()),
            create(g, root, NodeKind::Group),
            create(
                r,
                g,
                NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
            ),
            set(e),
            set(s),
            main(v),
            main(f),
            main(g),
        ]))
        .expect("the tree");
        app.session.adopt_document(doc, None);

        let row = |id| TreeRow {
            id,
            rect: egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(288.0, 24.0)),
            depth: 1,
            lead: 0.0,
            elbow: 12.0,
            selected: false,
            hovered: false,
            container: true,
            closed: true,
        };
        let into = DropSpot::Into(0);
        assert_eq!(
            app.resolve_drop(&[row(e)], into, &[f, g]),
            None,
            "a frame main and a group main together into an empty set"
        );
        assert_eq!(
            app.set_refusal(e, &[f, g]),
            Some(crate::canvas::SET_OF_MIXED_KINDS)
        );
        assert!(
            app.resolve_drop(&[row(e)], into, &[f]).is_some(),
            "one kind alone goes in"
        );
        assert_eq!(app.resolve_drop(&[row(s)], into, &[g]), None);
        assert_eq!(
            app.set_refusal(s, &[g]),
            Some(crate::canvas::SET_OF_ANOTHER_KIND),
            "a group main onto a set of frames"
        );
        assert_eq!(app.set_refusal(s, &[f]), None, "a frame main fits it");

        // The release of a drop the panel refused for one kind per set.
        app.layers.drag = Some(LayerDrag {
            ids: vec![g],
            target: None,
            grab: (0.0, 1),
            level: 1,
            lit: None,
            spring: None,
            refused: app.set_refusal(s, &[g]),
        });
        app.finish_layer_drag();
        assert_eq!(
            app.session.status().text,
            crate::canvas::SET_OF_ANOTHER_KIND,
            "the release says why"
        );
        assert_eq!(app.session.doc.get(g).unwrap().parent(), Some(root));
    }

    /// A drop into a row layout, which the layout turns into a shift, does not
    /// teach *Transform again* a move: the panel's step is not named *Move*.
    /// flip: `finish_layer_drag` naming its step *Move* → fails at "kept".
    #[test]
    fn a_drop_into_a_layout_teaches_transform_again_nothing() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xD7);
        let root = ids.mint();
        let (row, dot) = (ids.mint(), ids.mint());
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: row,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(200.0, 100.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: dot,
                parent: root,
                index: 1,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(mastik_core::kurbo::Affine::translate((500.0, 500.0))),
                name: None,
            },
            Operation::SetDisplay {
                id: row,
                display: Some(mastik_core::container::Display::Flex(
                    mastik_core::container::Flex {
                        padding: [20.0; 4],
                        ..Default::default()
                    },
                )),
            },
        ]))
        .expect("a row and a free layer");
        app.session.adopt_document(doc, None);
        let learnt = crate::again::Again::Rotate(15f64.to_radians());
        app.session.last_transform = Some(learnt);
        let was = app.session.resolved.world_bounds(dot).unwrap();
        app.layers.drag = Some(LayerDrag {
            ids: vec![dot],
            target: Some(DropTarget {
                parent: row,
                index: 0,
            }),
            grab: (0.0, 1),
            level: 1,
            lit: None,
            spring: None,
            refused: None,
        });
        app.finish_layer_drag();
        assert_eq!(app.session.doc.get(dot).unwrap().parent(), Some(row));
        let now = app.session.resolved.world_bounds(dot).unwrap();
        assert_ne!(
            was.origin(),
            now.origin(),
            "the fixture: the layout moved it"
        );
        assert_eq!(app.session.last_transform, Some(learnt), "kept");
    }

    /// Five passes, as `tree_guide_tests::dashes` takes.
    fn pump(app: &mut MastikApp, ctx: &egui::Context, at: Option<egui::Pos2>) -> egui::FullOutput {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        if let Some(p) = at {
            input.events.push(egui::Event::PointerMoved(p));
        }
        // The button goes down on the first pass and stays down: `drop_hint`
        // refuses to read a target without a held primary button (§15 D471).
        let mut first = input.clone();
        if let Some(p) = at {
            first.events.push(press(p, true));
        }
        let mut full = ctx.run_ui(first, |ui| app.layers_tree(ui));
        for _ in 1..5 {
            full = ctx.run_ui(input.clone(), |ui| app.layers_tree(ui));
        }
        full
    }

    /// A primary press or release at `p`.
    fn press(p: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// `pump` with the frame clock pinned: all five passes see the same `t`, so a
    /// spring can only fire on a later call with a later `t`.
    fn pump_at(
        app: &mut MastikApp,
        ctx: &egui::Context,
        at: egui::Pos2,
        t: f64,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            time: Some(t),
            events: vec![egui::Event::PointerMoved(at)],
            ..Default::default()
        };
        // The button down, for [`pump`]'s reason (§15 D471).
        let mut first = input.clone();
        first.events.push(press(at, true));
        let mut full = ctx.run_ui(first, |ui| app.layers_tree(ui));
        for _ in 1..5 {
            full = ctx.run_ui(input.clone(), |ui| app.layers_tree(ui));
        }
        full
    }

    /// The row boxes of the `light` layers, top to bottom, read out of the paint
    /// rather than derived: selecting a layer makes its row paint a `SELECT_ROW`
    /// ground, one box per row and nothing else in that colour.
    fn row_rects(f: &mut Fixture, ctx: &egui::Context, light: &[NodeId]) -> Vec<egui::Rect> {
        f.app.session.selection.set(light.to_vec());
        let full = pump(&mut f.app, ctx, None);
        f.app.session.selection.clear();
        let mut rects: Vec<egui::Rect> = full
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.fill == color::SELECT_ROW => Some(r.rect),
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert_eq!(
            rects.len(),
            light.len(),
            "the fixture: one ground per lit row"
        );
        rects
    }

    /// Every row of an untouched fixture, top to bottom. Which rows are lit is not
    /// free: `sync_tree_to_selection` opens every ancestor of anything selected, so
    /// lighting a row inside a collapsed group re-opens it.
    fn open_rows(f: &mut Fixture, ctx: &egui::Context) -> Vec<egui::Rect> {
        let all = [f.frame, f.group, f.c1, f.c2, f.d, f.e];
        row_rects(f, ctx, &all)
    }

    /// A drag with no button behind it paints nothing and lands nothing (§15 D471):
    /// a button-less pointer resolves no target and draws no line. The release side
    /// is `drag_start_sync_tests::releasing_the_primary_over_the_tree_lands_the_drop`.
    /// flip: delete the `primary_down` early return → fails at the first assertion.
    #[test]
    fn a_drag_with_no_button_behind_it_paints_nothing() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let over_root_row = rows[0].center();

        /// Arm a drag and pump with the button held or up, answering with the target
        /// derived and the drop lines drawn.
        fn stranded(
            f: &mut Fixture,
            ctx: &egui::Context,
            at: egui::Pos2,
            held: bool,
        ) -> (Option<DropTarget>, usize) {
            f.app.layers.drag = Some(LayerDrag {
                ids: vec![f.c1],
                target: None,
                grab: (0.0, 3),
                level: 3,
                lit: None,
                spring: None,
                refused: None,
            });
            let input = |events: Vec<egui::Event>| egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(300.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut events = vec![egui::Event::PointerMoved(at)];
            if held {
                events.push(press(at, true));
            }
            let mut full = ctx.run_ui(input(events), |ui| f.app.layers_tree(ui));
            for _ in 1..5 {
                full = ctx.run_ui(input(vec![egui::Event::PointerMoved(at)]), |ui| {
                    f.app.layers_tree(ui)
                });
            }
            let lines = full
                .shapes
                .iter()
                .filter(|cs| {
                    matches!(&cs.shape,
                        egui::Shape::LineSegment { stroke, .. } if stroke.color == color::SELECT)
                })
                .count();
            let target = f.app.layers.drag.as_ref().and_then(|d| d.target);
            f.app.layers.drag = None;
            (target, lines)
        }

        assert_eq!(
            stranded(&mut f, &ctx, over_root_row, false),
            (None, 0),
            "a pointer merely resting over a row is not a drop: no target, no line"
        );
        let (target, _lines) = stranded(&mut f, &ctx, over_root_row, true);
        assert!(
            target.is_some(),
            "control: with the button held the same position is a live drop, \
             got {target:?}"
        );
        // The control asserts the target, not the line: this aim point is inside a
        // container row, which draws an outline rather than a between-rows line.
    }

    /// Put a drag in flight carrying `ids`, picked up at `grab`, and move the pointer
    /// to `to`. Answers with what the panel decided and where it drew the line.
    fn drag(
        f: &mut Fixture,
        ctx: &egui::Context,
        ids: Vec<NodeId>,
        grab: (f32, usize),
        to: egui::Pos2,
    ) -> (Option<DropTarget>, Vec<(egui::Pos2, egui::Pos2)>) {
        f.app.layers.drag = Some(LayerDrag {
            ids,
            target: None,
            grab,
            // Starts holding the level it was picked up at, as the panel does.
            level: grab.1,
            lit: None,
            spring: None,
            refused: None,
        });
        let full = pump(&mut f.app, ctx, Some(to));
        let lines = full
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::LineSegment { points, stroke } if stroke.color == color::SELECT => {
                    Some((points[0], points[1]))
                }
                _ => None,
            })
            .collect();
        let target = f.app.layers.drag.as_ref().and_then(|d| d.target);
        f.app.layers.drag = None;
        (target, lines)
    }

    /// The indent gesture end to end: the gap under the group's last row gives two
    /// answers by sideways travel (beside the group in the frame, or the group's
    /// bottom), and the line is drawn at that level's own indent, one `INDENT` apart.
    /// flip: name one parent per boundary (the row under the pointer's list) → every
    /// assertion fails.
    #[test]
    fn one_gap_offers_a_level_per_indent_and_the_pointer_picks_it() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        // The gap between `c1` (row 3, depth 3) and `d` (row 4, depth 2).
        let under_c1 = rows[3].bottom() - 4.0;
        // Picked up on `c2`'s name, the row above, at the same level.
        let grab_x = 150.0;
        let grab = (grab_x, 3);

        let c2 = f.c2;
        let (inside, inside_lines) =
            drag(&mut f, &ctx, vec![c2], grab, egui::pos2(grab_x, under_c1));
        assert_eq!(
            inside,
            Some(DropTarget {
                parent: f.group,
                index: 0,
            }),
            "straight down from the grab, the drop stays in the group, under `c1` — \
             which is model index 0, the walk being reversed"
        );

        let (outside, outside_lines) = drag(
            &mut f,
            &ctx,
            vec![c2],
            grab,
            egui::pos2(grab_x - INDENT, under_c1),
        );
        assert_eq!(
            outside,
            Some(DropTarget {
                parent: f.frame,
                index: 1,
            }),
            "one indent to the left, the same gap drops the layer out of the group and \
             beside it in the frame"
        );

        // The line moved with it, by exactly one level.
        let left = |lines: &[(egui::Pos2, egui::Pos2)]| {
            assert_eq!(lines.len(), 1, "one drop, one line: {lines:?}");
            assert_eq!(lines[0].0.y, lines[0].1.y, "the drop line is horizontal");
            lines[0].0.x
        };
        let (deep, shallow) = (left(&inside_lines), left(&outside_lines));
        assert_eq!(
            deep - shallow,
            INDENT,
            "the two lines are drawn at the same x, so the panel is not saying which \
             level it means"
        );
        assert_eq!(
            deep - rows[3].left(),
            indent_of(3),
            "the deeper line starts where a depth-3 row starts"
        );
        assert_eq!(
            shallow - rows[3].left(),
            indent_of(2),
            "and the shallower one where a depth-2 row starts"
        );
    }

    /// The middle of a container row means "inside it" whatever the x says, as an
    /// outline never a line (§15 D67); it is the only way into a collapsed group
    /// without opening it. `d` is carried, since dropping a node into its own list
    /// plans nothing.
    /// flip: make the middle of a container row an ordinary boundary → fails at the
    /// leftmost x.
    #[test]
    fn the_middle_of_a_container_row_still_means_inside_it_whatever_the_x_says() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let d = f.d;
        let grab_x = 150.0;
        let centre = rows[1].center().y;
        for x in [grab_x - INDENT * 2.0, grab_x, grab_x + INDENT] {
            let (target, lines) = drag(&mut f, &ctx, vec![d], (grab_x, 2), egui::pos2(x, centre));
            assert_eq!(
                target,
                Some(DropTarget {
                    parent: f.group,
                    // The end of the model list is the top of the group on screen.
                    index: 2,
                }),
                "x {x}: the middle of a container row is `into`, at the top of its list"
            );
            assert!(
                lines.is_empty(),
                "x {x}: `into` is an outline, never a line — two lines around a row read \
                 as a box, and a box is what says \"inside\" (§15 D67)"
            );
        }

        // The outline is drawn on that row and no other.
        f.app.layers.drag = Some(LayerDrag {
            ids: vec![d],
            target: None,
            grab: (grab_x, 2),
            level: 2,
            lit: None,
            spring: None,
            refused: None,
        });
        let full = pump(&mut f.app, &ctx, Some(egui::pos2(grab_x, centre)));
        f.app.layers.drag = None;
        let outlines: Vec<egui::Rect> = full
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::Rect(r) if r.stroke.color == color::SELECT => Some(r.rect),
                _ => None,
            })
            .collect();
        assert_eq!(outlines, vec![rows[1]], "one outline, on the group's row");
    }

    /// The gap between two rows is not a dead band: a pointer in it means the
    /// boundary the gap is.
    /// flip: use `rect.y_range().contains(pointer.y)` → the target is `None` and no
    /// line is drawn.
    #[test]
    fn the_gap_between_two_rows_is_the_boundary_rather_than_nothing() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let gap = rows[4].top() - rows[3].bottom();
        assert!(gap > 0.0, "the fixture: the tree's rows do not touch");
        let c2 = f.c2;
        let grab_x = 150.0;
        let in_the_gap = egui::pos2(grab_x, rows[3].bottom() + gap / 2.0);
        let (target, lines) = drag(&mut f, &ctx, vec![c2], (grab_x, 3), in_the_gap);
        assert_eq!(
            target,
            Some(DropTarget {
                parent: f.group,
                index: 0,
            }),
            "the gap under `c1` names the same boundary its lower edge does"
        );
        assert_eq!(lines.len(), 1, "and the line is still drawn: {lines:?}");
    }

    /// The pointer may leave the panel to the left (the outdent needs it) but not to
    /// the right, where the canvas is.
    #[test]
    fn the_outdent_still_works_when_the_pointer_has_left_the_panel() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let under_d = rows[4].bottom() - 4.0;
        // Grabbed at the far left of a depth-2 row, then dragged off the panel.
        let grab_x = 18.0;
        let to = egui::pos2(grab_x - INDENT, under_d);
        assert!(
            to.x < rows[4].left(),
            "the fixture: the pointer is off the panel"
        );
        let d = f.d;
        let (target, lines) = drag(&mut f, &ctx, vec![d], (grab_x, 2), to);
        assert_eq!(
            target,
            Some(DropTarget {
                parent: f.root,
                index: 1,
            }),
            "the gap under `d` at the top level puts the layer beside the frame"
        );
        assert_eq!(lines.len(), 1, "and the line is drawn: {lines:?}");

        // To the right of the panel it drops nothing.
        let (past, no_lines) = drag(
            &mut f,
            &ctx,
            vec![d],
            (grab_x, 2),
            egui::pos2(rows[4].right() + 20.0, under_d),
        );
        assert_eq!(past, None, "off the right-hand edge is not a drop target");
        assert!(no_lines.is_empty(), "and nothing is drawn: {no_lines:?}");
    }

    /// A boundary offers the levels its two rows have in common, and no others.
    /// flip: take the floor from the row above → fails at boundary 1 (before the two
    /// boundaries that matter, which the drag tests catch).
    #[test]
    fn a_boundary_spans_the_levels_its_two_rows_share() {
        let rows = super::tree_guide_tests::marked(&[1, 2, 3, 3, 2, 1], None, &[]);
        let range = |b| {
            let r = depth_range(&rows, b);
            (*r.start(), *r.end())
        };
        assert_eq!(range(0), (1, 1));
        assert_eq!(range(1), (2, 2));
        assert_eq!(range(2), (3, 3));
        assert_eq!(range(3), (3, 3));
        // Under the group's last rect, above `d`: out of the group, or stay in it.
        assert_eq!(range(4), (2, 3));
        assert_eq!(range(5), (1, 2));
        assert_eq!(range(6), (1, 1));

        // A tree whose last row is nested offers every level out to the top.
        let deep_last = super::tree_guide_tests::marked(&[1, 2, 3], None, &[]);
        assert_eq!(
            {
                let r = depth_range(&deep_last, 3);
                (*r.start(), *r.end())
            },
            (1, 3)
        );
    }

    /// The indent is measured from where the row was picked up, never the pointer's
    /// own x.
    #[test]
    fn the_depth_asked_for_is_a_displacement_from_the_grab() {
        for x in [0.0_f32, 45.0, 150.0, 288.0] {
            assert_eq!(
                depth_asked_for(3, x, x, 3),
                3,
                "grabbed at x {x} and held still"
            );
        }
        assert_eq!(depth_asked_for(3, 150.0, 150.0 + INDENT, 3), 4);
        assert_eq!(depth_asked_for(3, 150.0, 150.0 - INDENT, 3), 2);
        assert_eq!(depth_asked_for(3, 150.0, 150.0 - INDENT * 2.0, 3), 1);
        // Far past the left edge it bottoms out rather than wrapping round.
        assert_eq!(depth_asked_for(2, 20.0, -400.0, 2), 1);
    }

    /// The level sticks to the one being held, which stops the flicker: the band is
    /// centred on the held level, so leaving rightwards and returning leftwards
    /// happen at different x (hysteresis, not a wider dead zone).
    /// flip: `STICK = 0.5` (plain rounding) → fails at the ±0.64 ends of the first
    /// loop and at the held-history pair.
    #[test]
    fn the_level_sticks_until_the_pointer_has_really_left_it() {
        let g = 150.0_f32;
        // Held at 3: anywhere inside ±STICK of its column stays 3.
        for f in [-0.64_f32, -0.5, -0.49, -0.2, 0.0, 0.2, 0.49, 0.5, 0.64] {
            assert_eq!(
                depth_asked_for(3, g, g + INDENT * f, 3),
                3,
                "{f} of an indent from the held level is still that level"
            );
        }
        // Past the band it re-rounds to the nearest level.
        assert_eq!(depth_asked_for(3, g, g + INDENT * 0.66, 3), 4);
        assert_eq!(depth_asked_for(3, g, g - INDENT * 0.8, 3), 2);
        assert_eq!(depth_asked_for(3, g, g + INDENT * 2.9, 3), 6);

        // One x, two answers, decided by where the drag already was.
        let at = |f: f32, held| depth_asked_for(3, g, g + INDENT * (f - 3.0), held);
        assert_eq!(at(2.55, 3), 3, "arrived from the right, still 3");
        assert_eq!(at(2.55, 2), 2, "arrived from the left, still 2");
        assert_ne!(
            at(2.55, 3),
            at(2.55, 2),
            "the same x reads two ways depending on where the drag was — without that \
             there is no hysteresis, only a wider edge"
        );
        // The two edges are at different x: 3 is held down to 2.35, not 2.5.
        assert_eq!(at(2.4, 3), 3, "coming back from 3, not yet");
        assert_eq!(at(2.3, 3), 2, "and now");
    }

    /// Resting a drag on a collapsed group opens it after `SPRING_SECS`: not on
    /// arrival, not early, and the wait restarts rather than accumulates.
    /// flip: restart the timer every frame (`spring = Some((id, now))`
    /// unconditionally) → the group never opens and the first assertion fails.
    #[test]
    fn resting_a_drag_on_a_collapsed_group_opens_it() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        f.app.layers.collapsed.insert(f.group);
        // Only rows outside the group, or `sync_tree_to_selection` reopens it
        // (see `open_rows`).
        let outside = [f.frame, f.group, f.d, f.e];
        let rows = row_rects(&mut f, &ctx, &outside);
        assert!(
            f.app.layers.collapsed.contains(&f.group),
            "the fixture: measuring the rows left the group collapsed"
        );
        let centre = rows[1].center();
        let e = f.e;
        let start = |f: &mut Fixture| {
            f.app.layers.drag = Some(LayerDrag {
                ids: vec![e],
                target: None,
                grab: (centre.x, 1),
                level: 1,
                lit: None,
                spring: None,
                refused: None,
            });
        };

        start(&mut f);
        pump_at(&mut f.app, &ctx, centre, 10.0);
        assert!(
            f.app.layers.collapsed.contains(&f.group),
            "arriving is not resting: the group does not open on the frame it is reached"
        );
        pump_at(&mut f.app, &ctx, centre, 10.0 + SPRING_SECS * 0.6);
        assert!(
            f.app.layers.collapsed.contains(&f.group),
            "and it does not open early — dragging across a collapsed group must leave \
             the tree as it found it"
        );
        pump_at(&mut f.app, &ctx, centre, 10.0 + SPRING_SECS + 0.05);
        assert!(
            !f.app.layers.collapsed.contains(&f.group),
            "held for the full second, the branch opens"
        );

        // Two visits of 0.6s with a step off the group in between leave it shut.
        f.app.layers.collapsed.insert(f.group);
        f.app.layers.drag = None;
        start(&mut f);
        let away = egui::pos2(centre.x, rows[3].center().y);
        pump_at(&mut f.app, &ctx, centre, 20.0);
        pump_at(&mut f.app, &ctx, centre, 20.0 + SPRING_SECS * 0.6);
        pump_at(&mut f.app, &ctx, away, 20.0 + SPRING_SECS * 0.7);
        pump_at(&mut f.app, &ctx, centre, 20.0 + SPRING_SECS * 0.8);
        pump_at(&mut f.app, &ctx, centre, 20.0 + SPRING_SECS * 1.3);
        assert!(
            f.app.layers.collapsed.contains(&f.group),
            "the second visit is 0.5s old, not 1.1s: leaving the group restarts the wait"
        );
    }

    /// The container a drop would land in says so with its own ink: it marks the
    /// destination parent, not the row under the pointer, and nothing at the top
    /// level (the root has no row). Needs `pump`'s several passes, as the ink is last
    /// frame's (`LayerDrag::lit`).
    /// flip: clear `lit` at the top of the frame instead of carrying it → fails at
    /// the first assertion on `[]`. Lighting the row above the line does not bite
    /// (`lit` is derived in one place).
    #[test]
    fn the_line_names_its_container_by_colouring_that_rows_ink() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let c2 = f.c2;
        let grab_x = 150.0;
        // The gap under `c1`: depth 3 stays in the group, depth 2 lands in the frame.
        let under_c1 = egui::pos2(grab_x, rows[3].bottom() - 4.0);

        /// Every galley the frame painted in `select_ink`, as `(text, y of its
        /// baseline)`. The colour is read off the layout job's section, as
        /// `FullOutput::shapes` is pre-tessellation.
        fn lit_text(full: &egui::FullOutput) -> Vec<(String, f32)> {
            full.shapes
                .iter()
                .filter_map(|cs| match &cs.shape {
                    egui::Shape::Text(t)
                        if t.galley
                            .job
                            .sections
                            .iter()
                            .any(|s| s.format.color == color::select_ink()) =>
                    {
                        Some((t.galley.text().to_string(), t.pos.y))
                    }
                    _ => None,
                })
                .collect()
        }

        let lit = |f: &mut Fixture, at: egui::Pos2| -> Vec<(String, f32)> {
            f.app.layers.drag = Some(LayerDrag {
                ids: vec![c2],
                target: None,
                grab: (grab_x, 3),
                level: 3,
                lit: None,
                spring: None,
                refused: None,
            });
            let full = pump(&mut f.app, &ctx, Some(at));
            f.app.layers.drag = None;
            // Let the held button go off the tree, so the next probe's press is a
            // fresh one rather than a second press egui reads as a click.
            let off = egui::pos2(-10.0, -10.0);
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(300.0, 600.0),
                    )),
                    events: vec![egui::Event::PointerMoved(off), press(off, false)],
                    ..Default::default()
                },
                |ui| f.app.layers_tree(ui),
            );
            lit_text(&full)
        };

        // Names and glyphs are asked of the document, not written out.
        let named = |id: NodeId, doc: &mastik_core::Document| {
            let n = doc.get(id).expect("in the tree");
            (n.name().to_string(), node_icon(n).0.to_string())
        };
        let (group_name, group_glyph) = named(f.group, &f.app.session.doc);
        let (frame_name, frame_glyph) = named(f.frame, &f.app.session.doc);

        let inside = lit(&mut f, under_c1);
        let texts: Vec<&str> = inside.iter().map(|(t, _)| t.as_str()).collect();
        assert!(
            texts.contains(&group_name.as_str()) && texts.contains(&group_glyph.as_str()),
            "a drop inside the group lights that row's name and glyph, not {texts:?}"
        );
        // And on the group's own row, not some row carrying the same word.
        for (t, y) in &inside {
            assert!(
                *y >= rows[1].top() && *y <= rows[1].bottom(),
                "{t:?} was lit at y {y}, off the group's row {:?}",
                rows[1]
            );
        }

        // One indent left, the drop lands in the frame — and the frame is what lights.
        let outdented = lit(&mut f, egui::pos2(grab_x - INDENT, under_c1.y));
        let texts: Vec<&str> = outdented.iter().map(|(t, _)| t.as_str()).collect();
        assert!(
            texts.contains(&frame_name.as_str()) && texts.contains(&frame_glyph.as_str()),
            "outdented, the mark moves to the frame's row, not {texts:?}"
        );
        assert!(
            !texts.contains(&group_name.as_str()),
            "and leaves the group's, or both containers claim the drop: {texts:?}"
        );

        // At the top level the parent is the root, which has no row.
        let at_root = lit(&mut f, egui::pos2(grab_x, rows[5].bottom() - 4.0));
        assert!(
            at_root.is_empty(),
            "a drop at the top level lights no container: {at_root:?}"
        );
    }

    /// A resting pointer on a row names that layer for the canvas's hover outline,
    /// and a selected row names nothing, as the canvas's own hover skips the
    /// selection.
    /// flip: `layers_row` without its `!selected` test → fails at "selected".
    #[test]
    fn hovering_a_row_outlines_its_layer_on_the_canvas() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rows = open_rows(&mut f, &ctx);
        let hover = |f: &mut Fixture, p: egui::Pos2| {
            let input = |events| egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(300.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input(vec![egui::Event::PointerMoved(p)]), |ui| {
                f.app.layers_tree(ui)
            });
            for _ in 0..3 {
                f.app.layers.hover = None;
                let _ = ctx.run_ui(input(vec![]), |ui| f.app.layers_tree(ui));
            }
            f.app.layers.hover
        };
        assert_eq!(hover(&mut f, rows[1].center()), Some(f.group));
        assert_eq!(hover(&mut f, rows[3].center()), Some(f.c1));
        f.app.session.selection.set(vec![f.c1]);
        assert_eq!(hover(&mut f, rows[3].center()), None, "selected");
    }
}
