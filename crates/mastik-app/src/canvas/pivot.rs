//! The transform origin on the canvas: the pivot marker, its snap to the box's
//! nine points, and the two origin fields that stand in the size badge's slot.

use super::*;

/// Type size for the pivot marker's glyph; the crosshair inks about `size - 4`.
const PIVOT_GLYPH_PX: f32 = 22.0;
/// From the top of the pivot marker's glyph up to the centre of the pill naming its
/// position.
const PIVOT_BADGE_LIFT: f32 = 9.0;
/// How close the pointer must be to grab the pivot marker — a corner handle's
/// distance, since the pivot beats the handles.
const PIVOT_PICK_PX: f32 = 9.0;
/// How close (screen px) a dragged pivot has to come to one of the box's nine
/// points to land on it.
const PIVOT_SNAP_PX: f32 = 6.0;

impl MastikApp {
    /// What the pivot marker belongs to: the one selected layer, or the set.
    pub(super) fn pivot_target(&self) -> Option<Target> {
        match self.session.selection.ids() {
            [] => None,
            [id] => Some(Target::Layer(*id)),
            _ => Some(Target::Selection),
        }
    }

    /// Where the selection's transform origin sits in its box's space
    /// ([`Self::pivot_frame`]), previewed.
    fn pivot_local(&self, target: Target) -> Option<Point> {
        match target {
            Target::Layer(id) => self.session.preview_pivot(id),
            Target::Selection => {
                let (box_, _) = self.pivot_frame(target)?;
                Some(
                    self.session
                        .selection
                        .pivot()
                        .map_or_else(|| box_.center(), |f| fraction_in(box_, f)),
                )
            }
        }
    }

    /// Where the pivot marker sits on screen, and whose it is.
    fn pivot_screen(&self, rect: egui::Rect, ppp: f32) -> Option<(Target, egui::Pos2)> {
        let target = self.pivot_target()?;
        let (_, world) = self.pivot_frame(target)?;
        let local = self.pivot_local(target)?;
        Some((target, self.to_screen(world * local, rect, ppp)))
    }

    /// Whether a press at `screen` grabs the pivot marker; asked ahead of the
    /// resize handles, or a pivot parked on a corner could never be grabbed back.
    pub(super) fn on_pivot(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<Target> {
        // Drawn on a locked layer, but it does not move; hidden under the gradient's
        // handles, so not armed there either, or it would take a centre's press.
        if !self.show_pivot
            || self.mode != Mode::Normal
            || self.selection_locked()
            || self.gradient_handles_up()
        {
            return None;
        }
        self.pivot_screen(rect, ppp)
            .filter(|(_, at)| screen.distance(*at) <= PIVOT_PICK_PX)
            .map(|(id, _)| id)
    }

    /// The box a transform origin is measured against and its transform to world:
    /// a layer's own box, or a set's oriented box (`selection_frame_box`).
    fn pivot_frame(&self, target: Target) -> Option<(KRect, Affine)> {
        match target {
            Target::Layer(id) => Some((
                self.session.preview_local_box(id)?,
                self.session.preview_world_transform(id)?,
            )),
            Target::Selection => {
                let (frame, box_) = self.selection_frame_box()?;
                Some((box_, frame))
            }
        }
    }

    /// The pivot a release at `world` should commit, snapped to the box's nine
    /// points within a few screen pixels; `None` (the centre) clears it.
    pub(super) fn pivot_at(&self, id: NodeId, world: Point) -> Option<Pivot> {
        let (local_box, px, py) = self.pivot_percent_at(Target::Layer(id), world)?;
        let node = self.session.display_node(id)?;
        origin_pivot(node.kind(), local_box, px, py)
    }

    /// The origin a release at `world` places on a multi-selection, as
    /// [`Self::pivot_at`] for a layer: a fraction of its box, `None` at the centre.
    pub(super) fn set_pivot_at(&self, world: Point) -> Option<Vec2> {
        let (_, px, py) = self.pivot_percent_at(Target::Selection, world)?;
        origin_fraction(px, py)
    }

    /// Where the marker dragged to `world` sits in its box's space, snapped as the
    /// release will be.
    fn pivot_dragged(&self, target: Target, world: Point) -> Option<Point> {
        let (b, px, py) = self.pivot_percent_at(target, world)?;
        let axis = |pct: f64, min: f64, extent: f64| match extent > ORIGIN_MIN_EXTENT {
            true => min + extent * pct / 100.0,
            false => min,
        };
        Some(Point::new(
            axis(px, b.x0, b.width()),
            axis(py, b.y0, b.height()),
        ))
    }

    /// The box and the whole percentages across and down it a release at `world`
    /// names, snapped to the box's nine points within a few screen pixels.
    fn pivot_percent_at(&self, target: Target, world: Point) -> Option<(KRect, f64, f64)> {
        let (local_box, to_world) = self.pivot_frame(target)?;
        let at = to_world.inverse() * world;

        // The pixel threshold in local units: by zoom and the basis column norms,
        // since a node can carry scale and shear.
        let c = to_world.as_coeffs();
        let zoom = self.points_per_world();
        let per_local_unit = |dx: f64, dy: f64| (dx * dx + dy * dy).sqrt().max(f64::EPSILON);
        let tol_x = PIVOT_SNAP_PX as f64 / (zoom * per_local_unit(c[0], c[1]));
        let tol_y = PIVOT_SNAP_PX as f64 / (zoom * per_local_unit(c[2], c[3]));
        let mut snapped = at;
        for (frac, axis_at, extent, min, tol) in [
            (&mut snapped.x, at.x, local_box.width(), local_box.x0, tol_x),
            (
                &mut snapped.y,
                at.y,
                local_box.height(),
                local_box.y0,
                tol_y,
            ),
        ] {
            for u in [0.0, 0.5, 1.0] {
                let candidate = min + extent * u;
                if (axis_at - candidate).abs() <= tol {
                    *frac = candidate;
                    break;
                }
            }
        }
        // Whole percents through the origin fields' functions, so both store the
        // same class of value; the snap's 0/50/100 survive rounding.
        let (px, py) = origin_percent(snapped, local_box);
        Some((
            local_box,
            px.unwrap_or(50.0).round(),
            py.unwrap_or(50.0).round(),
        ))
    }

    /// The name of the box position `at` (its box's space) is sitting on, if it is
    /// on one of the nine — what the drag badge reads out.
    fn pivot_label(&self, target: Target, at: Point) -> Option<&'static str> {
        let (b, _) = self.pivot_frame(target)?;
        let third = |v: f64, min: f64, extent: f64| {
            if extent <= f64::EPSILON {
                return Some(1);
            }
            let u = (v - min) / extent;
            [0.0_f64, 0.5, 1.0]
                .iter()
                .position(|c| (u - c).abs() < 1e-6)
        };
        let (col, row) = (
            third(at.x, b.x0, b.width())?,
            third(at.y, b.y0, b.height())?,
        );
        Some(NINE_POINTS[row * 3 + col])
    }

    /// The transform-origin marker: a crosshair on the point rotation and mirroring
    /// turn about. Editable while the Transform panel's toggle is on over a layer
    /// or a set; read-only on the hovered, unselected, undragged layer whose
    /// pivot has been moved (Select tool only); absent otherwise.
    pub(super) fn draw_pivot(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        // While dragged the marker follows the pointer, snapped as the release will be.
        if let Drag::Pivot { target } = self.drag {
            let Some(p) = resp.interact_pointer_pos() else {
                return;
            };
            let (Some(local), Some((_, world))) = (
                self.pivot_dragged(target, self.to_world(p, rect, ppp)),
                self.pivot_frame(target),
            ) else {
                return;
            };
            let at = self.to_screen(world * local, rect, ppp);
            paint_pivot(painter, at, Marker::Editable);
            if let Some(name) = self.pivot_label(target, local) {
                paint_pivot_badge(painter, at, name);
            }
            ui.ctx().request_repaint();
            return;
        }

        // Editable: the toggle is on and a layer or a set owns it.
        if self.show_pivot
            && let Some((target, at)) = self.pivot_screen(rect, ppp)
        {
            // The previewed pivot, not the committed one, so the badge tracks typing.
            let placed = match target {
                Target::Layer(id) => self.session.previewed_pivot(id).flatten().is_some(),
                Target::Selection => self.session.selection.pivot().is_some(),
            };
            paint_pivot(painter, at, Marker::Editable);
            if placed
                && let Some(local) = self.pivot_local(target)
                && let Some(name) = self.pivot_label(target, local)
            {
                paint_pivot_badge(painter, at, name);
            }
            return;
        }

        // Read-only: hover only, on a placed pivot of a layer neither selected nor moving.
        if !self.drag.is_none() || !self.selecting() {
            return;
        }
        let Some(p) = resp.hover_pos() else { return };
        let Some(leaf) = self.pick_leaf(self.to_world(p, rect, ppp)) else {
            return;
        };
        let id = self.pick_preview(leaf, ui);
        if self.session.selection.contains(id) {
            return;
        }
        if !self
            .session
            .doc
            .get(id)
            .is_some_and(|n| n.pivot().is_some())
        {
            return;
        }
        let (Some(local), Some(world)) = (
            self.session.preview_pivot(id),
            self.session.preview_world_transform(id),
        ) else {
            return;
        };
        let at = self.to_screen(world * local, rect, ppp);
        paint_pivot(painter, at, Marker::ReadOnly);
        if let Some(name) = self.pivot_label(Target::Layer(id), local) {
            paint_pivot_badge(painter, at, name);
        }
    }

    /// The transform origin's two numbers, replacing the size badge in its slot
    /// (`badge_placement` is shared) while the crosshair is armed. They live in an
    /// `egui::Area`, which shields the canvas from the press
    /// (`an_overlay_takes_the_press_from_the_canvas_beneath`). A lone line gets
    /// them too, with the degenerate axis dimmed ([`origin_percent`]).
    pub(super) fn origin_fields(
        &mut self,
        ui: &mut egui::Ui,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<()> {
        let target = self.pivot_target()?;
        let layer = origin_fields_layer(self.session.selection.ids());
        let (edge, _) = self.badge_placement(rect, ppp, egui::Vec2::ZERO)?;
        let (box_, _) = self.pivot_frame(target)?;
        let at = match target {
            Target::Layer(id) => self.session.preview_pivot_in(id, box_)?,
            Target::Selection => self.pivot_local(target)?,
        };
        let (px, py) = origin_percent(at, box_);
        // One word for whose box the percentages are of.
        let whose = match target {
            Target::Layer(_) => "layer",
            Target::Selection => "selection",
        };

        // Two pills of one width centred on the slot, upright (a widget cannot be rotated).
        let pill = egui::vec2(ORIGIN_FIELD_W, crate::ui::BADGE_FIELD_H);
        let pair = egui::vec2(pill.x * 2.0 + ORIGIN_FIELD_GAP, pill.y);
        let centre = badge_frame(edge, pair, HANDLE_PICK_PX).origin;
        let top_left = centre - pair * 0.5;

        let mut edit: Option<(egui::Response, f64, f64)> = None;
        egui::Area::new(layer.id)
            .order(layer.order)
            .fixed_pos(top_left)
            .show(ui.ctx(), |ui| {
                // As tall as the pills: `horizontal` centres in the theme's 24pt
                // `interact_size`, which would drop them below the badge's line.
                ui.spacing_mut().interact_size.y = crate::ui::BADGE_FIELD_H;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ORIGIN_FIELD_GAP;
                    for (on_y, label, shown) in [(false, "X", px), (true, "Y", py)] {
                        // A degenerate axis has one position, so it is shown inert with a reason.
                        let mut v = shown.unwrap_or(50.0);
                        let scoped = ui.scope(|ui| {
                            if shown.is_none() {
                                ui.disable();
                            }
                            crate::ui::badge_field(
                                ui,
                                label,
                                ORIGIN_FIELD_W,
                                &mut v,
                                // Unclamped, like the marker: a pivot may sit outside its box.
                                crate::ui::Scrub::whole(0.5),
                                |d| d.suffix("%").custom_formatter(crate::ui::number(2)),
                            )
                        });
                        // A disabled `Ui` reports no hover, so the tooltip needs its
                        // own claimant.
                        if shown.is_none() {
                            ui.interact(
                                scoped.inner.rect,
                                ui.scope_id().with(("degenerate-origin", on_y)),
                                egui::Sense::empty(),
                            )
                            .on_hover_text(if on_y {
                                format!("This {whose} has no height for the origin to sit along")
                            } else {
                                format!("This {whose} has no width for the origin to sit along")
                            });
                            continue;
                        }
                        let resp = scoped.inner.on_hover_text(if on_y {
                            format!(
                                "Transform origin, down the {whose}'s own box — 50% is its centre"
                            )
                        } else {
                            format!(
                                "Transform origin, across the {whose}'s own box — 50% is its centre"
                            )
                        });
                        // valve-gate-not-a-commit: `ui::interacting` spelled inline; the commit is `edit_valve`'s.
                        if !resp.dragged()
                            && !resp.drag_stopped()
                            && !resp.lost_focus()
                            && !resp.changed()
                        {
                            continue;
                        }
                        let (x_pct, y_pct) = if on_y {
                            (px.unwrap_or(50.0), v)
                        } else {
                            (v, py.unwrap_or(50.0))
                        };
                        edit = Some((resp, x_pct, y_pct));
                    }
                });
            });
        // Out of the closure: the valve needs `&mut self`.
        let (resp, x_pct, y_pct) = edit?;
        let id = match target {
            Target::Layer(id) => id,
            // A set's origin is the session's: placed as it is typed or scrubbed, with
            // no preview and no history step.
            Target::Selection => {
                self.session
                    .selection
                    .set_pivot(origin_fraction(x_pct, y_pct));
                let _ = resp;
                return Some(());
            }
        };
        let kind = self.session.display_node(id).map(|n| n.kind().clone())?;
        let pivot = origin_pivot(&kind, box_, x_pct, y_pct);
        self.named_valve(
            "Move origin",
            icon::CROSSHAIR_SIMPLE,
            &resp,
            Transaction(vec![Operation::SetPivot { id, pivot }]),
        );
        Some(())
    }
}

/// The marker: one crosshair glyph, in the state [`Marker`] picks, no ground.
fn paint_pivot(painter: &egui::Painter, at: egui::Pos2, marker: Marker) {
    painter.text(
        at,
        egui::Align2::CENTER_CENTER,
        marker.glyph(),
        theme::icon_font(PIVOT_GLYPH_PX),
        color::SELECT,
    );
}

/// The name of the box position the marker is on, above it: "very nearly the
/// top-left corner" looks identical to "the top-left corner" and behaves differently.
fn paint_pivot_badge(painter: &egui::Painter, at: egui::Pos2, name: &str) {
    crate::ui::canvas_pill(
        painter,
        at - egui::vec2(0.0, PIVOT_GLYPH_PX * 0.5 + PIVOT_BADGE_LIFT),
        egui::Align2::CENTER_CENTER,
        name,
        color::BADGE,
    );
}

/// The layer the origin fields for the selection `ids` live in, shared by
/// `origin_fields` and `wheel_input`. Keyed on the layers, so a half-typed value
/// cannot carry across a selection change.
pub(super) fn origin_fields_layer(ids: &[NodeId]) -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique(("origin-fields", ids)),
    )
}

/// Width of one origin pill, and the gap between the pair.
///
/// One number for both, so `X` and `Y` match (see [`crate::ui::badge_field`]). It
/// leaves 42pt for the digits, the widest being `-31.25%` at 41.44pt.
const ORIGIN_FIELD_W: f32 = 69.0;
const ORIGIN_FIELD_GAP: f32 = 5.0;

/// Below this an axis has no extent for the origin fields to be a percentage *of*.
///
/// The threshold `geometry::pivot_for` divides by, so both agree on degeneracy.
pub(crate) const ORIGIN_MIN_EXTENT: f64 = 1e-9;

/// The transform origin as a percentage of the node's own box, per axis.
///
/// A percentage rather than local units: the stored [`Pivot`] is a fraction for an
/// authored box and an absolute point for an emergent one, and
/// `geometry::pivot_for` decides storage. `None` on an axis with no extent (a flat
/// line), which the caller dims.
fn origin_percent(at: Point, box_: KRect) -> (Option<f64>, Option<f64>) {
    let axis = |v: f64, min: f64, extent: f64| {
        (extent > ORIGIN_MIN_EXTENT).then(|| (v - min) / extent * 100.0)
    };
    (
        axis(at.x, box_.x0, box_.width()),
        axis(at.y, box_.y0, box_.height()),
    )
}

/// The [`Pivot`] the origin fields' two percentages ask for, or `None` for the
/// box's centre, which is the absence of a pivot ([`geometry::pivot_placed_at`]).
///
/// Both axes at 50 clears the field, as the marker dragged back to the middle
/// does. An axis with no extent contributes its own single position.
fn origin_pivot(kind: &NodeKind, box_: KRect, x_pct: f64, y_pct: f64) -> Option<Pivot> {
    let axis = |pct: f64, min: f64, extent: f64| {
        if extent > ORIGIN_MIN_EXTENT {
            min + extent * (pct / 100.0)
        } else {
            min
        }
    };
    let at = Point::new(
        axis(x_pct, box_.x0, box_.width()),
        axis(y_pct, box_.y0, box_.height()),
    );
    geometry::pivot_placed_at(kind, box_, at)
}

/// A multi-selection's origin as the fraction of its box the origin fields' two
/// percentages ask for, or `None` at 50/50, its centre, as [`origin_pivot`] is
/// for a layer.
fn origin_fraction(x_pct: f64, y_pct: f64) -> Option<Vec2> {
    (x_pct != 50.0 || y_pct != 50.0).then(|| Vec2::new(x_pct / 100.0, y_pct / 100.0))
}

/// The point the fraction `f` of `box_` names.
pub(crate) fn fraction_in(box_: KRect, f: Vec2) -> Point {
    Point::new(box_.x0 + box_.width() * f.x, box_.y0 + box_.height() * f.y)
}

#[cfg(test)]
mod pivot_marker_tests {
    use super::*;

    /// The galley the marker paints, at the origin.
    fn marker(weight: Marker) -> std::sync::Arc<egui::Galley> {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx.run_ui(Default::default(), |ui| {
            paint_pivot(ui.painter(), egui::pos2(100.0, 100.0), weight);
        })
        .shapes
        .into_iter()
        .find_map(|c| match c.shape {
            egui::Shape::Text(t) => Some(t.galley),
            _ => None,
        })
        .expect("the marker painted no glyph")
    }

    /// The two weights are different glyphs (a tint would not survive small sizes)
    /// and both fit the grab radius.
    #[test]
    fn the_two_marker_weights_differ_and_both_fit_the_grab_radius() {
        let editable = marker(Marker::Editable);
        let read_only = marker(Marker::ReadOnly);
        assert_ne!(
            editable.text(),
            read_only.text(),
            "both weights drew the same glyph, so the state is invisible"
        );
        for (what, g) in [("editable", &editable), ("read-only", &read_only)] {
            let reach = g.size().max_elem() * 0.5;
            assert!(
                reach >= PIVOT_PICK_PX - 2.0,
                "{what}: the marker reaches {reach}, well inside its {PIVOT_PICK_PX}px \
                 grab radius — it will look like a dot in a hole"
            );
            assert!(
                reach <= PIVOT_PICK_PX + 3.0,
                "{what}: the marker reaches {reach} but only {PIVOT_PICK_PX}px of it \
                 can be grabbed"
            );
        }
    }

    /// Nothing is painted behind the glyph.
    #[test]
    fn the_marker_paints_no_ground_behind_itself() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        for weight in [Marker::Editable, Marker::ReadOnly] {
            let shapes = ctx
                .run_ui(Default::default(), |ui| {
                    paint_pivot(ui.painter(), egui::pos2(100.0, 100.0), weight);
                })
                .shapes;
            assert_eq!(
                shapes.len(),
                1,
                "{weight:?}: the marker is one glyph and nothing else, got {:?}",
                shapes.iter().map(|s| &s.shape).collect::<Vec<_>>()
            );
        }
    }
}

#[cfg(test)]
mod origin_field_tests {
    //! The canvas origin fields' readout (`origin_percent`) and write
    //! (`origin_pivot`), which must be inverses.
    use super::*;
    use mastik_core::kurbo::Size;

    fn rect() -> NodeKind {
        NodeKind::Rect {
            size: Size::new(80.0, 40.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        }
    }

    /// What a field shows is what typing it back asks for, so a scrub's identity
    /// edit is a no-op; the box is offset from the local origin.
    /// flip: measure from `0` rather than `box_.x0` → the top-left shows −25%/25%
    #[test]
    fn the_shown_percentage_and_the_typed_one_are_inverses() {
        let box_ = KRect::new(-20.0, 10.0, 60.0, 50.0);
        for (name, at) in [
            ("top left", Point::new(box_.x0, box_.y0)),
            ("bottom right", Point::new(box_.x1, box_.y1)),
            (
                "a third along",
                Point::new(box_.x0 + box_.width() / 3.0, box_.y1),
            ),
            // Outside the box: a field must not clamp what the marker can express.
            (
                "off to one side",
                Point::new(box_.x1 + 40.0, box_.y0 - 10.0),
            ),
        ] {
            let (px, py) = origin_percent(at, box_);
            let (px, py) = (px.expect(name), py.expect(name));
            let pivot = origin_pivot(&rect(), box_, px, py);
            let back = geometry::pivot_point(pivot, box_);
            assert!(
                (back.x - at.x).abs() < 1e-9 && (back.y - at.y).abs() < 1e-9,
                "{name}: {at:?} showed ({px}, {py}) and came back as {back:?}"
            );
        }
        // Corners read as round numbers: 0 left edge, 50 centre, 100 right.
        assert_eq!(
            origin_percent(Point::new(box_.x0, box_.y1), box_),
            (Some(0.0), Some(100.0))
        );
    }

    /// 50/50 is the absence of a pivot, not a stored half.
    /// flip: drop `pivot_placed_at`'s centre test → the centre comes back `Some(Normalized(0.5, 0.5))`
    #[test]
    fn both_axes_at_fifty_clear_the_origin() {
        let box_ = KRect::new(-20.0, 10.0, 60.0, 50.0);
        assert_eq!(origin_pivot(&rect(), box_, 50.0, 50.0), None);
        // One axis alone does not: the pivot is still somewhere off the middle.
        assert!(origin_pivot(&rect(), box_, 50.0, 30.0).is_some());
        assert!(origin_pivot(&rect(), box_, 30.0, 50.0).is_some());
        // An untouched layer reads back as 50/50.
        assert_eq!(
            origin_percent(geometry::pivot_point(None, box_), box_),
            (Some(50.0), Some(50.0))
        );
    }

    /// A dragged marker lands on a whole percent, the value the fields would
    /// produce; the nine snap positions survive the rounding.
    /// flip: round to one decimal → passes the nine, fails the shown string ("30")
    #[test]
    fn a_dragged_origin_lands_on_a_whole_percent() {
        let box_ = KRect::new(-20.0, 10.0, 60.0, 50.0);
        let round_trip = |at: Point| {
            let (px, py) = origin_percent(at, box_);
            let pivot = origin_pivot(
                &rect(),
                box_,
                px.unwrap_or(50.0).round(),
                py.unwrap_or(50.0).round(),
            );
            origin_percent(geometry::pivot_point(pivot, box_), box_)
        };

        // The nine are already whole percents.
        for (fx, fy) in [(0.0, 0.0), (0.5, 0.0), (1.0, 0.5), (0.5, 0.5), (1.0, 1.0)] {
            let at = Point::new(box_.x0 + box_.width() * fx, box_.y0 + box_.height() * fy);
            let (px, py) = round_trip(at);
            assert_eq!(
                (px, py),
                (Some(fx * 100.0), Some(fy * 100.0)),
                "the nine must be exact after rounding: {at:?}"
            );
        }

        // Asserted on the string the field paints: the stored fraction round-trips
        // only to within float error.
        let shown = crate::ui::number(2);
        let (px, py) = round_trip(Point::new(box_.x0 + 23.8, box_.y0 + 16.932));
        assert_eq!(shown(px.expect("x"), 0..=2), "30");
        assert_eq!(shown(py.expect("y"), 0..=2), "42");
    }

    /// A flat line (drawn with Shift) has one position on its short axis, so that
    /// field is dimmed and the other keeps working; the test is per axis.
    /// flip: test the box for degeneracy rather than each axis → the live axis is `None`, not 25%
    #[test]
    fn a_flat_line_dims_one_field_and_keeps_the_other() {
        let line = NodeKind::Line {
            end: Point::new(100.0, 0.0),
        };
        let flat = KRect::new(0.0, 0.0, 100.0, 0.0);
        let (px, py) = origin_percent(Point::new(25.0, 0.0), flat);
        assert_eq!(px, Some(25.0), "the live axis reads out");
        assert_eq!(py, None, "and the dead one has no percentage to show");

        // The dead axis contributes its single position; the live one decides.
        assert!(matches!(
            origin_pivot(&line, flat, 25.0, 50.0),
            Some(Pivot::Local(p)) if p == Point::new(25.0, 0.0)
        ));
        assert_eq!(origin_pivot(&line, flat, 50.0, 50.0), None);
        // Whatever the dimmed field showed.
        assert_eq!(origin_pivot(&line, flat, 50.0, 0.0), None);
    }
}

#[cfg(test)]
mod origin_pill_tests {
    //! The origin pill's width and its row height.
    use super::*;
    use eframe::egui;

    fn ctx() -> egui::Context {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // One pass so the fonts exist to lay text out with.
        let _ = ctx.run_ui(Default::default(), |_| {});
        ctx
    }

    /// The pill holds the widest value the fields can show, `-31.25%` (the fields
    /// are unclamped).
    /// flip: `ORIGIN_FIELD_W` back to 62 → the two-decimal cases fail, `100%` passes
    #[test]
    fn the_number_has_room_for_the_widest_value_the_fields_can_show() {
        let ctx = ctx();
        let width = |s: &str, pt: f32| {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.to_string(),
                    egui::FontId::proportional(pt),
                    egui::Color32::WHITE,
                )
                .size()
                .x
            })
        };
        // What `badge_field` leaves for the digits.
        let room = ORIGIN_FIELD_W - crate::ui::badge_field_chrome_w(&ctx, "X");
        for s in ["0%", "100%", "-100%", "31.25%", "-31.25%"] {
            let w = width(s, crate::ui::BADGE_PT);
            assert!(
                w <= room,
                "`{s}` lays out at {w:.2}pt and the number has {room:.2}"
            );
        }
    }

    /// The pill row is exactly as tall as a pill, so the pills hang where the size
    /// badge does.
    /// flip: drop the `interact_size` line → the row measures 24
    #[test]
    fn the_pill_row_is_exactly_as_tall_as_a_pill() {
        let ctx = ctx();
        let at = egui::pos2(100.0, 100.0);
        let mut row = egui::Rect::NOTHING;
        // Three passes: an `Area` reports the origin until laid out once.
        for _ in 0..3 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    egui::Area::new(egui::Id::unique("pill-row"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(at)
                        .show(ui.ctx(), |ui| {
                            ui.spacing_mut().interact_size.y = crate::ui::BADGE_FIELD_H;
                            row = ui
                                .horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = ORIGIN_FIELD_GAP;
                                    for (label, mut v) in [("X", 80.0_f64), ("Y", 31.25_f64)] {
                                        crate::ui::badge_field(
                                            ui,
                                            label,
                                            ORIGIN_FIELD_W,
                                            &mut v,
                                            crate::ui::Scrub::whole(0.5),
                                            |d| {
                                                d.suffix("%").custom_formatter(crate::ui::number(2))
                                            },
                                        );
                                    }
                                })
                                .response
                                .rect;
                        });
                },
            );
        }
        assert_eq!(row.top(), at.y, "the row must start where it was placed");
        assert_eq!(
            row.height(),
            crate::ui::BADGE_FIELD_H,
            "a taller row centres the pills in it and drops them below the badge's line"
        );
    }
}

#[cfg(test)]
mod pivot_snap_scale_tests {
    //! The nine-point pivot snap is a screen distance: `pivot_at` converts its threshold
    //! with the zoom and the node's own basis (scale or skew).

    use super::*;
    use mastik_core::kurbo::{Affine, Size};

    /// A headless app holding one 100 × 100 rect whose own transform is `basis`, at zoom 1.
    fn app_with_basis(ctx: &egui::Context, basis: Affine) -> (MastikApp, NodeId) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x9107);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(basis),
            name: None,
        }]))
        .expect("a rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        app.session.camera.zoom = 1.0;
        app.canvas_px = (1200, 1200);
        (app, id)
    }

    /// The x fraction `pivot_at` would commit for a release at `world`.
    fn x_frac(app: &MastikApp, id: NodeId, world: Point) -> f64 {
        match app.pivot_at(id, world) {
            Some(Pivot::Normalized(v)) => v.x,
            other => panic!("expected a normalized pivot, got {other:?}"),
        }
    }

    /// The y fraction, likewise.
    fn y_frac(app: &MastikApp, id: NodeId, world: Point) -> f64 {
        match app.pivot_at(id, world) {
            Some(Pivot::Normalized(v)) => v.y,
            other => panic!("expected a normalized pivot, got {other:?}"),
        }
    }

    /// A 4× basis does not widen the corner snap beyond `PIVOT_SNAP_PX` screen units;
    /// the first assertion shows the snap still fires.
    /// flip: `tol = PIVOT_SNAP_PX / zoom` → fails at the second assertion.
    #[test]
    fn a_scaled_basis_does_not_widen_the_pivot_snap() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, id) = app_with_basis(&ctx, Affine::scale(4.0));

        assert_eq!(
            x_frac(&app, id, Point::new(5.0, 0.0)),
            0.0,
            "five screen units from the corner is still a corner grab"
        );
        assert_ne!(
            x_frac(&app, id, Point::new(10.0, 0.0)),
            0.0,
            "ten screen units is not — under the scale-blind threshold this \
             snapped, and the marker could not be placed there at all"
        );
    }

    /// Under `scale(4, 1)` the axes get different local tolerances (1.5 and 6); a single
    /// scalar such as the geometric mean passes the y half and fails the x half.
    #[test]
    fn a_non_uniform_basis_gives_each_axis_its_own_snap_radius() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (app, id) = app_with_basis(&ctx, Affine::new([4.0, 0.0, 0.0, 1.0, 0.0, 0.0]));

        assert_ne!(
            x_frac(&app, id, Point::new(10.0, 0.0)),
            0.0,
            "x is scaled 4×, so ten world units is well outside its 6px reach"
        );
        assert_eq!(
            y_frac(&app, id, Point::new(0.0, 5.0)),
            0.0,
            "y is scaled 1×, so five world units is inside its 6px reach — the \
             same drag, the same numbers, two different answers"
        );
    }
}

#[cfg(test)]
mod overlay_claim {
    //! The egui behaviour the canvas's origin fields rest on: a press must resolve
    //! to the topmost layer by itself, pinned against egui directly.

    use eframe::egui;

    /// Press at `pos` with a `Foreground` area covering `over`, and report what the
    /// full-window canvas region beneath said: `(clicked, drag_started)`.
    fn canvas_saw(pos: egui::Pos2, over: egui::Rect) -> (bool, bool) {
        let ctx = crate::theme::test_context();
        let id = egui::Id::unique("canvas-under-test");
        let mut seen = (false, false);
        let mut t = 0.0_f64;
        let mut frame = |events: Vec<egui::Event>, seen: &mut (bool, bool)| {
            t += 0.1;
            let _ = ctx.run_ui(
                egui::RawInput {
                    time: Some(t),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    // The overlay first, the hostile order, so this tests the area
                    // rather than registration order.
                    egui::Area::new(egui::Id::unique("overlay"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(over.min)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(over.size(), egui::Sense::click_and_drag());
                        });
                    // The canvas: the full window, sensed as `canvas_ui` senses it.
                    let resp = ui.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
                        id,
                        egui::Sense::click_and_drag(),
                    );
                    seen.0 |= resp.clicked();
                    seen.1 |= resp.drag_started();
                },
            );
        };
        // Two settling frames: interaction resolves against the previous frame's rects.
        frame(vec![egui::Event::PointerMoved(pos)], &mut seen);
        frame(vec![egui::Event::PointerMoved(pos)], &mut seen);
        frame(
            vec![egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            }],
            &mut seen,
        );
        frame(
            vec![egui::Event::PointerMoved(pos + egui::vec2(40.0, 30.0))],
            &mut seen,
        );
        frame(
            vec![egui::Event::PointerButton {
                pos: pos + egui::vec2(40.0, 30.0),
                button: egui::PointerButton::Primary,
                pressed: false,
                modifiers: Default::default(),
            }],
            &mut seen,
        );
        frame(Vec::new(), &mut seen);
        seen
    }

    /// `layer_id_at` names the area under the pointer, so `wheel_input` can take the
    /// wheel back from an area that swallows it.
    /// flip: ask for a layer id no area was created with → the exemption never matches
    #[test]
    fn the_layer_under_the_pointer_is_nameable() {
        let ctx = crate::theme::test_context();
        let over = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(69.0, 20.0));
        let ours = egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("ours"));
        let mut at_pill = None;
        let mut at_canvas = None;
        for _ in 0..3 {
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(400.0, 300.0),
                    )),
                    events: vec![egui::Event::PointerMoved(over.center())],
                    ..Default::default()
                },
                |ui| {
                    ui.interact(
                        egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(400.0, 300.0)),
                        egui::Id::unique("canvas"),
                        egui::Sense::click_and_drag(),
                    );
                    egui::Area::new(ours.id)
                        .order(ours.order)
                        .fixed_pos(over.min)
                        .show(ui.ctx(), |ui| {
                            ui.allocate_exact_size(over.size(), egui::Sense::click_and_drag());
                        });
                    at_pill = ui.ctx().layer_id_at(over.center());
                    at_canvas = ui.ctx().layer_id_at(egui::pos2(20.0, 20.0));
                },
            );
        }
        assert_eq!(
            at_pill,
            Some(ours),
            "the area under the pointer has to be nameable, or the wheel cannot be \
             handed back to the canvas"
        );
        assert_ne!(
            at_canvas, at_pill,
            "and a point off the pills must not answer with the pills' layer"
        );
    }

    /// A press on an `Area` does not reach the canvas beneath it, so pressing an
    /// origin field cannot start a marquee. A press just outside must reach the
    /// canvas, or the harness delivered nothing.
    #[test]
    fn an_overlay_takes_the_press_from_the_canvas_beneath() {
        let over = egui::Rect::from_min_size(egui::pos2(100.0, 100.0), egui::vec2(120.0, 20.0));

        let (clicked, started) = canvas_saw(over.center(), over);
        assert!(
            !clicked && !started,
            "the canvas must not see a press that landed on the overlay"
        );

        let outside = egui::pos2(over.left() - 10.0, over.center().y);
        let (clicked, started) = canvas_saw(outside, over);
        assert!(
            clicked || started,
            "the fixture is delivering presses — a press beside the overlay reaches \
             the canvas"
        );
    }
}
