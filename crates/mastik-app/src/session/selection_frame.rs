//! A multi-selection's oriented box and placed transform origin, measured off the
//! session's own trees, and the frame and origin a committed turn files for undo.

use super::EditorSession;
use mastik_core::edit;
use mastik_core::geometry::{MIN_EXTENT as ORIGIN_MIN_EXTENT, fraction_in};
use mastik_core::kurbo::{Affine, Point, Rect as KRect, Vec2};
use mastik_core::{Document, NodeId, Resolved};

impl EditorSession {
    /// The selection's extent in `frame`'s axes over the members' **quads** from
    /// `quad`. The chrome passes the preview tree, the resize the committed one
    /// as the playhead poses it, never the gesture's preview, or a scaled box
    /// compounds.
    pub(crate) fn selection_frame_extent(
        &self,
        frame: Affine,
        quad: impl Fn(NodeId) -> Option<(KRect, Affine)>,
    ) -> Option<KRect> {
        let inv = frame.inverse();
        let mut out: Option<KRect> = None;
        for id in self.selection.ids() {
            // A member with no box (an empty group) contributes nothing.
            let Some((local, world)) = quad(*id) else {
                continue;
            };
            let m = inv * world;
            for (x, y) in [
                (local.x0, local.y0),
                (local.x1, local.y0),
                (local.x1, local.y1),
                (local.x0, local.y1),
            ] {
                let p = m * Point::new(x, y);
                let cell = KRect::new(p.x, p.y, p.x, p.y);
                out = Some(match out {
                    Some(b) => b.union(cell),
                    None => cell,
                });
            }
        }
        out
    }

    /// The box a multi-selection **resizes** about: the handles' oriented box off
    /// the committed tree. `None` means nothing contributed.
    fn selection_resize_box(&self) -> Option<edit::SelectionBox> {
        self.selection_resize_box_in(&self.doc, &self.resolved)
    }

    /// [`Self::selection_resize_box`] off `doc` and `res`: the drawn document
    /// inside `EditorSession::as_drawn`, where a Motion-mode gesture measures.
    pub(crate) fn selection_resize_box_in(
        &self,
        doc: &Document,
        res: &Resolved,
    ) -> Option<edit::SelectionBox> {
        let frame = self.selection.frame();
        let extent = self.selection_frame_extent(frame, |id| {
            Some((
                mastik_core::query::local_box(doc, res, id)?,
                res.world_transform(id)?,
            ))
        })?;
        Some(edit::SelectionBox { frame, extent })
    }

    /// A multi-selection's placed transform origin in world space, off the
    /// committed tree, for the verbs that turn or mirror the set about it; `None`
    /// while it sits on the centre or one layer is selected.
    pub(crate) fn selection_pivot_world(&self) -> Option<Point> {
        self.selection_pivot_world_in(&self.doc, &self.resolved)
    }

    /// [`Self::selection_pivot_world`] off `doc` and `res`.
    pub(crate) fn selection_pivot_world_in(&self, doc: &Document, res: &Resolved) -> Option<Point> {
        let f = self.selection.pivot()?;
        let b = self.selection_resize_box_in(doc, res)?;
        Some(b.frame * fraction_in(b.extent, f))
    }

    /// Hold a multi-selection's placed origin on the world point `at` after a
    /// commit turned or mirrored the set about it: a mirror reverses the box
    /// around the origin, so the fraction it was stored as names another point.
    pub(crate) fn keep_selection_pivot(&mut self, at: Point) {
        if let Some(b) = self.selection_resize_box() {
            self.keep_selection_pivot_on(at, b);
        }
    }

    /// [`Self::keep_selection_pivot`] against the box `b`, for a mirror worked
    /// out on the drawn document, whose origin is a drawn point.
    pub(crate) fn keep_selection_pivot_on(&mut self, at: Point, b: edit::SelectionBox) {
        let local = b.frame.inverse() * at;
        let axis = |v: f64, min: f64, extent: f64| match extent > ORIGIN_MIN_EXTENT {
            true => (v - min) / extent,
            false => 0.5,
        };
        let f = Vec2::new(
            axis(local.x, b.extent.x0, b.extent.width()),
            axis(local.y, b.extent.y0, b.extent.height()),
        );
        let centred = (f - Vec2::new(0.5, 0.5)).hypot() < 1e-9;
        self.selection.set_pivot((!centred).then_some(f));
    }

    /// The set's frame and placed origin as they are, for [`Self::note_selection_turn`]
    /// once a turn or mirror has committed.
    pub(crate) fn selection_turn_state(&self) -> (Affine, Option<Vec2>) {
        let s = &self.selection;
        (s.frame(), s.pivot())
    }

    /// File the frame and origin the step just committed left against that step,
    /// so its undo and redo put them back (`Selection::rewind_turn`).
    pub(crate) fn note_selection_turn(&mut self, before: (Affine, Option<Vec2>)) {
        if let Some(serial) = self.history.current() {
            self.selection.note_turn(serial, before);
        }
    }
}
