//! The Transform card, for one layer and for several: position, size, a line's
//! length, rotation, skew and scale, the quarter-turn row, and the override marks.

use super::*;
use mastik_core::{Document, Resolved};

/// The card's longest tooltips, here so its body stays within rustfmt's width.
const LAID_OUT_TIP: &str = "Placed by its container's layout — drag it on the canvas to reorder";
const LOCK_TIP: &str =
    "Lock proportions — W and H scale together, and handles resize proportionally";

impl MastikApp {
    /// One row of a Transform card, identified by name rather than position.
    ///
    /// A row that comes and goes would otherwise renumber every row beneath it, and a
    /// `DragValue`'s half-typed text would pass to the wrong field. `UiBuilder::scope_id`,
    /// not `id_salt`, as in `carried_unit`.
    pub(super) fn transform_row<R>(
        ui: &mut egui::Ui,
        name: &'static str,
        body: impl FnOnce(&mut egui::Ui) -> R,
    ) -> R {
        let id = ui.scope_id().with(name);
        // Wraps a `horizontal`: a bare `scope_builder` inherits the parent's whole `max_rect`.
        ui.scope_builder(egui::UiBuilder::new().scope_id(id), |ui| {
            ui.horizontal(body).inner
        })
        .inner
    }

    /// A third of a Transform row, measured at the row's start before its
    /// two gaps are charged: the angle row's rotation, skew and scale.
    fn third(ui: &egui::Ui) -> egui::Vec2 {
        egui::vec2(
            (ui.available_width() - 2.0 * ui::CARD_COL_GAP) / 3.0,
            ui::CONTROL_H,
        )
    }

    /// Whether a canvas handle drag is scaling the selection right now — the one
    /// state in which the Scale field is a readout rather than a control.
    fn canvas_scaling(&self) -> bool {
        self.tool == crate::tools::Tool::Scale
            && matches!(self.doc_now.drag, crate::gesture::Drag::Resize { .. })
    }

    /// The outermost members of the selection and the world box they share, strokes
    /// included — the reduction `align_target` makes, and the box `scale_field`
    /// scales: a level line has no height without its stroke, and so no ratio to
    /// scale it by. The size fields read [`Self::multi_box`].
    pub(crate) fn selection_union(&self) -> Option<(Vec<NodeId>, mastik_core::kurbo::Rect)> {
        let roots = build::outermost(&self.session.doc, self.session.selection.ids());
        let union = roots
            .iter()
            .filter_map(|id| self.session.resolved.world_bounds(*id))
            .reduce(|a, b| a.union(b))?;
        Some((roots, union))
    }

    /// `pct` per cent of the selection's union box, photographically, holding the
    /// box's top-left.
    ///
    /// A method rather than the row's body so a test can reach what the field
    /// decides: which box, which anchor, which verb.
    pub(crate) fn scale_tx(&self, pct: f64) -> Option<Transaction> {
        let (roots, union) = self.selection_union()?;
        let s = pct / 100.0;
        Some(edit::resize_selection(
            &self.session.doc,
            &self.session.resolved,
            &roots,
            edit::SelectionBox::upright(union),
            // Holds the top-left, as the W and H fields do.
            Handle::BottomRight,
            Point::new(
                union.min_x() + union.width() * s,
                union.min_y() + union.height() * s,
            ),
            edit::Resize {
                keep_ratio: false,
                symmetric: false,
                scaling: edit::Scaling::Photographic,
            },
        ))
    }

    /// The outermost selected layers several layers' Scale keys off the design
    /// time: `Ok` all of them when each is on the scope's timeline and may key
    /// its scale, `Ok` none when none is on it (the design scales, as for one
    /// layer off the timeline), else `Err` why the field is disabled.
    pub(crate) fn several_scale_keys(&self) -> Result<Vec<NodeId>, String> {
        let doc = &self.session.doc;
        let name = |id: NodeId| {
            doc.get(id)
                .map_or_else(String::new, |n| n.name().to_string())
        };
        let mut on = Vec::new();
        let mut off = None;
        for id in mastik_core::build::outermost(doc, self.session.selection.ids()) {
            match self.key_mark(id, MotionProperty::ScaleX) {
                Some(ui::KeyMark::Refused(why)) => {
                    return Err(format!("Not keyable on {}: {why}", name(id)));
                }
                Some(_) => on.push(id),
                None => off = off.or(Some(id)),
            }
        }
        match off {
            Some(id) if !on.is_empty() => Err(format!(
                "Off the design time, scale keys each layer, and {} is not on this timeline",
                name(id)
            )),
            _ => Ok(on),
        }
    }

    /// Each of `ids` keyed at the playhead to its scale there times `pct` per
    /// cent, each axis its own, about its own origin
    /// ([`crate::motion::scale_keys`]), in one edit.
    fn several_scale_tx(&mut self, ids: &[NodeId], pct: f64) -> Transaction {
        let Some(cx) = crate::motion::Ctx::of(&self.session) else {
            return Transaction::default();
        };
        let mut ops = Vec::new();
        for &id in ids {
            let axis = |p| {
                let now =
                    crate::motion::value_at(&self.session.doc, cx.owner, id, p, f64::from(cx.at))
                        .and_then(|v| v.number())
                        .unwrap_or(1.0);
                (now * pct / 100.0).max(0.01)
            };
            let factor = [axis(MotionProperty::ScaleX), axis(MotionProperty::ScaleY)];
            match crate::motion::scale_keys(
                &self.session.doc,
                &self.session.resolved,
                &mut self.session.ids,
                cx,
                id,
                factor,
            ) {
                Ok(tx) => ops.extend(tx.0),
                Err(why) => {
                    self.session.info(why);
                    return Transaction::default();
                }
            }
        }
        Transaction(ops)
    }

    /// The Transform card's Scale, the third of its angle row: in Motion mode,
    /// off the design time, for a layer on the timeline, `node`'s scale track
    /// at the playhead ([`Self::motion_scale_field`]); otherwise a percentage,
    /// back at 100 once applied, of each layer's scale keyed at the playhead
    /// over several layers there ([`Self::several_scale_keys`]), else of the
    /// selection's union box, photographically (strokes, radii and type too).
    pub(super) fn scale_field(
        &mut self,
        ui: &mut egui::Ui,
        size: egui::Vec2,
        node: Option<NodeId>,
    ) -> egui::Response {
        let off_design =
            crate::motion::Ctx::of(&self.session).is_some_and(|cx| cx.at != cx.design_ms);
        if let Some(id) = node
            && off_design
            && let Some(resp) = self.motion_scale_field(ui, size, id)
        {
            return resp;
        }
        // Off the design time several layers key their scale, each its own.
        let several = match node.is_none() && off_design {
            true => self.several_scale_keys(),
            false => Ok(Vec::new()),
        };
        let keys = several.clone().unwrap_or_default();
        let some = self.selection_union().is_some() && several.is_ok();
        let mut pct = self.scale_pct;
        let resp = ui::disable_unless(ui, some, |ui| {
            value_field(
                ui,
                size,
                Prefix::Icon(icon::RESIZE),
                &mut pct,
                // Whole units: this resets to 100 after every commit.
                Scrub::whole(0.5).range(1.0..=10_000.0),
                |d| d.suffix("%").custom_formatter(ui::number(2)),
            )
        })
        .inner
        .on_hover_text(match keys.is_empty() {
            true => "Scale the selection — strokes, corner radii and type scale with it",
            false => "Scale each layer at the playhead — type, strokes and radii grow with it",
        });
        let resp = match &several {
            Err(why) => resp.on_disabled_hover_text(why.as_str()),
            Ok(_) => resp,
        };
        self.scale_pct = pct;
        // At 100 there is nothing to apply, and `scale_tx` walks every descendant:
        // the valve still runs, on an empty edit, so its latch sees every frame.
        let tx = match (pct - 100.0).abs() > 1e-9 {
            true if !keys.is_empty() => Some(self.several_scale_tx(&keys, pct)),
            true => self.scale_tx(pct),
            false => some.then(Transaction::default),
        };
        if let Some(tx) = tx {
            let (name, glyph) = match keys.is_empty() {
                true => ("Scale", icon::RESIZE),
                false => ("Key scale", icon::KEYFRAME),
            };
            self.named_valve(name, glyph, &resp, tx);
        }
        // Back to 100 once the valve has closed (`pct` applies to the committed
        // box every frame), and not while a canvas handle drag writes the readout.
        if !ui::engaged(&resp) && !self.canvas_scaling() {
            self.scale_pct = 100.0;
        }
        resp
    }

    /// The Transform panel for several layers at once.
    ///
    /// Position and size describe the union box; rotation and skew are a property
    /// editor over the layers, `Mixed` where they disagree. Dragging rotation
    /// nudges each layer, typing flattens them; both turn each layer about its own
    /// origin.
    pub(super) fn inspector_multi_transform(&mut self, ui: &mut egui::Ui) {
        let Some(bx) = self.multi_box().map(|b| b.extent) else {
            return;
        };
        // The pivot toggle arms the set's origin, which the session holds.
        let action = ui::HeadAction::toggle(
            icon::CROSSHAIR_SIMPLE,
            self.show_pivot,
            true,
            "Move the selection's transform origin — the point rotation and mirroring turn it about",
        );
        // Inert while any member is laid out, or a typed position would move only the free ones.
        let members =
            mastik_core::build::outermost(&self.session.doc, self.session.selection.ids());
        let laid_out = laid_out_xy(&self.session.doc, &members);
        let toggled = self.panel(ui, Card::Transform, Some(action), |app, ui| {
            let fw = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
            let row = egui::vec2(fw, ui::CONTROL_H);
            let xy = ui::disable_unless(ui, laid_out.is_none(), |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    app.multi_number(ui, row, MultiField::X, Prefix::Text("X"), Some(bx.x0));
                    app.multi_number(ui, row, MultiField::Y, Prefix::Text("Y"), Some(bx.y0));
                })
            });
            if let Some(why) = laid_out {
                // Beside the disabled scope, which reports no hover of its own.
                ui.interact(
                    xy.response.rect,
                    ui.scope_id().with("multi-xy-laid-out"),
                    egui::Sense::hover(),
                )
                .on_hover_text(why);
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                // The single-layer panel's split: W as wide as X, H the rest.
                let rest = egui::vec2(
                    ui.available_width() - fw - ui::CONTROL_H - ui::CARD_COL_GAP * 2.0,
                    ui::CONTROL_H,
                );
                app.multi_number(ui, row, MultiField::W, Prefix::Text("W"), Some(bx.width()));
                app.multi_number(
                    ui,
                    rest,
                    MultiField::H,
                    Prefix::Text("H"),
                    Some(bx.height()),
                );
                // A set is locked when every member is.
                let all_locked =
                    edit::proportions_locked(&app.session.doc, app.session.selection.ids());
                let glyph = icon::ASPECT_RATIO;
                if ui::field_button(ui, glyph, ui::CONTROL_H, ui::FieldButton::on_if(all_locked))
                    .on_hover_text(if all_locked {
                        "Unlock proportions on every selected layer"
                    } else {
                        "Lock proportions — W and H scale together when every layer is locked"
                    })
                    .clicked()
                {
                    let tx = lock_all_tx(app.session.selection.ids(), !all_locked);
                    app.session.name_step(
                        match all_locked {
                            true => "Unlock proportions",
                            false => "Lock proportions",
                        },
                        glyph,
                    );
                    app.commit_edit(tx);
                }
            });
            let rotation = app.shared_angle(MultiField::Rotation);
            let skew = app.shared_angle(MultiField::Skew);
            Self::transform_row(ui, "rot", |ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let third = Self::third(ui);
                app.multi_number(
                    ui,
                    third,
                    MultiField::Rotation,
                    Prefix::Icon(icon::ROTATION),
                    rotation.map(shown_degrees),
                )
                .on_hover_text("Rotate every layer about its origin");
                app.multi_number(
                    ui,
                    third,
                    MultiField::Skew,
                    Prefix::Icon(icon::SKEW),
                    skew.map(shown_degrees),
                )
                .on_hover_text("Lean every layer sideways");
                app.scale_field(ui, third, None);
            });
            Self::quarters_row(app, ui, TurnScope::Selection);
        });
        if toggled {
            self.show_pivot = !self.show_pivot;
        }
    }
    /// Turn every outermost selected layer a whole quarter about **its own** origin,
    /// or, with the set's origin placed, the set as one arrangement about it, as
    /// the canvas ring turns it.
    ///
    /// One transaction, so one undo step.
    pub(crate) fn rotate_selection_quarter(&mut self, angle: f64) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        if let Some(p) = self.session.selection_pivot_world() {
            let roots = build::outermost(doc, self.session.selection.ids());
            let tx = edit::rotate_selection(doc, res, &roots, p, angle);
            let before = self.session.selection_turn_state();
            if self.commit_edit(tx) {
                let was = self.session.selection.frame();
                self.session
                    .selection
                    .set_frame(edit::turn_about(p, angle) * was);
                self.session.keep_selection_pivot(p);
                self.session.note_selection_turn(before);
            }
            return;
        }
        let mut ops = Vec::new();
        for id in build::outermost(doc, self.session.selection.ids()) {
            let Some(pivot) = mastik_core::query::pivot_world(doc, res, id) else {
                continue;
            };
            ops.extend(edit::rotate_node(doc, res, id, pivot, angle).0);
        }
        self.commit_edit(Transaction(ops));
    }
    /// The Transform card's five buttons — two quarter turns, the two mirrors, then
    /// *Repeat…*, lit while its card is up.
    ///
    /// One row for both cards, scoped by [`TurnScope`].
    ///
    /// Quarter turns compose through `rotate_node` about the committed pivot, not
    /// the angle field, which would turn a mirrored layer the wrong way; so they
    /// work over a mixed rotation too.
    pub(super) fn quarters_row(app: &mut Self, ui: &mut egui::Ui, scope: TurnScope) {
        Self::transform_row(ui, "quarters", |ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let quarter = (ui.available_width() - 4.0 * ui::CARD_COL_GAP) / 5.0;
            let bw = egui::vec2(quarter, ui::CONTROL_H);
            let (turn_tips, flip_tips) = match scope {
                TurnScope::Node(_) => (
                    ["Rotate 90° counter-clockwise", "Rotate 90° clockwise"],
                    ["Flip horizontal", "Flip vertical"],
                ),
                TurnScope::Selection if app.session.selection.pivot().is_some() => (
                    [
                        "Rotate 90° counter-clockwise — the selection about its origin",
                        "Rotate 90° clockwise — the selection about its origin",
                    ],
                    [
                        "Flip horizontal — the selection swaps sides about its origin",
                        "Flip vertical — the selection swaps sides about its origin",
                    ],
                ),
                TurnScope::Selection => (
                    [
                        "Rotate 90° counter-clockwise — each layer about its own origin",
                        "Rotate 90° clockwise — each layer about its own origin",
                    ],
                    [
                        "Flip horizontal — the selection swaps sides as one arrangement",
                        "Flip vertical — the selection swaps sides as one arrangement",
                    ],
                ),
            };
            for (i, (glyph, turn)) in [
                (icon::ROTATE_LEFT, -std::f64::consts::FRAC_PI_2),
                (icon::ROTATE_RIGHT, std::f64::consts::FRAC_PI_2),
            ]
            .into_iter()
            .enumerate()
            {
                if ui::field_button_sized(ui, glyph, bw, ui::FieldButton::Off)
                    .on_hover_text(crate::input::tip(
                        turn_tips[i],
                        crate::input::Action::RotateQuarter(turn > 0.0),
                    ))
                    .clicked()
                {
                    app.name_action(crate::input::Action::RotateQuarter(turn > 0.0));
                    match scope {
                        TurnScope::Node(id) => app.rotate_quarter(id, turn),
                        TurnScope::Selection => app.rotate_selection_quarter(turn),
                    }
                }
            }
            for (i, (glyph, axis)) in [
                (icon::FLIP_HORIZONTAL, Axis::X),
                (icon::FLIP_VERTICAL, Axis::Y),
            ]
            .into_iter()
            .enumerate()
            {
                if ui::field_button_sized(ui, glyph, bw, ui::FieldButton::Off)
                    .on_hover_text(crate::input::tip(
                        flip_tips[i],
                        crate::input::Action::Flip(axis),
                    ))
                    .clicked()
                {
                    app.name_action(crate::input::Action::Flip(axis));
                    app.flip(axis);
                }
            }
            let state = match (
                app.repeat_refusal(),
                app.lane_is(crate::app::LaneCard::Repeat),
            ) {
                (Some(_), _) => ui::FieldButton::Disabled,
                (None, true) => ui::FieldButton::On,
                (None, false) => ui::FieldButton::Off,
            };
            let tip = app.repeat_refusal().unwrap_or("Repeat…");
            let glyph = crate::cards::repeat::way_glyph(app.repeat_door_way());
            if ui::field_button_sized(ui, glyph, bw, state)
                .on_hover_text(tip)
                .clicked()
                && state != ui::FieldButton::Disabled
            {
                match app.lane_is(crate::app::LaneCard::Repeat) {
                    true => app.close_repeat(),
                    false => app.open_repeat(),
                }
            }
        });
    }
    /// The space several layers' numbers are read in, as its transform into the
    /// world: the nearest frame round them all, or the page
    /// (`edit::shared_reference`), over the tree given, as [`Self::multi_box_in`] is.
    fn multi_space_in(&self, doc: &Document, res: &Resolved) -> Affine {
        let roots = build::outermost(doc, self.session.selection.ids());
        edit::reference_world(res, edit::shared_reference(doc, res, &roots))
    }
    /// The box X, Y, W and H describe for several layers: the union of their own
    /// boxes in [`Self::multi_space_in`], strokes left out as for one layer. A layer
    /// with no box, an empty group, stretches no union.
    ///
    /// Read as the playhead draws the layers, a gesture's preview left out: it is
    /// the base a drag measures its total against
    /// (`MastikApp::multi_transform_drag`), or the gesture would run away.
    pub(crate) fn multi_box(&self) -> Option<edit::SelectionBox> {
        self.session
            .on_drawn(|doc, res| self.multi_box_in(doc, res))
    }
    fn multi_box_in(&self, doc: &Document, res: &Resolved) -> Option<edit::SelectionBox> {
        let frame = self.multi_space_in(doc, res);
        let into = frame.inverse();
        let extent = build::outermost(doc, self.session.selection.ids())
            .into_iter()
            .filter_map(|id| {
                let bx = mastik_core::query::local_box(doc, res, id)?;
                Some(mastik_core::geometry::transform_rect(
                    into * res.world_transform(id)?,
                    bx,
                ))
            })
            .reduce(|a, b| a.union(b))?;
        Some(edit::SelectionBox { frame, extent })
    }
    /// Several layers scaled together so [`Self::multi_box`], `sel`, comes to
    /// `size`, its left and top held.
    pub(crate) fn multi_resize_tx(&self, sel: edit::SelectionBox, size: Size) -> Transaction {
        self.session
            .as_drawn(|doc, res| self.multi_resize_in(doc, res, sel, size))
    }
    fn multi_resize_in(
        &self,
        doc: &Document,
        res: &Resolved,
        sel: edit::SelectionBox,
        size: Size,
    ) -> Transaction {
        edit::resize_selection(
            doc,
            res,
            &build::outermost(doc, self.session.selection.ids()),
            sel,
            Handle::BottomRight,
            // Both coordinates off `min`, since the lock may pair the axes.
            sel.frame * (sel.extent.origin() + Vec2::new(size.width, size.height)),
            // Never `keep_ratio`: it takes the larger factor, so a one-axis shrink
            // would compare against 1.0 and refuse to shrink.
            edit::Resize::geometry(false, false),
        )
    }
    /// The rotation (or skew) every selected layer shares, in radians, or `None`
    /// when they differ — which is what shows as `Mixed`. As drawn, like
    /// [`Self::multi_box`].
    pub(super) fn shared_angle(&self, which: MultiField) -> Option<f64> {
        self.session
            .on_drawn(|doc, res| self.shared_angle_in(doc, res, which))
    }
    fn shared_angle_in(&self, doc: &Document, res: &Resolved, which: MultiField) -> Option<f64> {
        /// Half a tenth of a degree: below what the field can show.
        const EPS: f64 = 0.000_87;
        let mut shared: Option<f64> = None;
        let into = self.multi_space_in(doc, res).inverse();
        for id in build::outermost(doc, self.session.selection.ids()) {
            let placed = into * res.world_transform(id)?;
            let v = match which {
                MultiField::Skew => build::Basis::of(placed).orientation.skew,
                // A line's is its start-to-end angle, as the single card reads it.
                _ => edit::shown_angle(res.used_kind(doc, id)?, placed),
            };
            match shared {
                None => shared = Some(v),
                Some(s) if (s - v).abs() <= EPS => {}
                Some(_) => return None,
            }
        }
        shared
    }
    /// One field of the multi-selection Transform panel, from reading the value
    /// through to committing the edit.
    ///
    /// `base` is `None` only for disagreeing rotation or skew; it still drags,
    /// saying `Mixed`. Returns the field's `Response` for tests.
    pub(super) fn multi_number(
        &mut self,
        ui: &mut egui::Ui,
        size: egui::Vec2,
        field: MultiField,
        prefix: Prefix,
        base: Option<f64>,
    ) -> egui::Response {
        let angular = matches!(field, MultiField::Rotation | MultiField::Skew);
        // The total dragged so far; zero unless the drag in flight is this field's.
        let live = self
            .multi_transform_drag
            .filter(|(f, _)| *f == field)
            .map_or(0.0, |(_, d)| d);
        let mut shown = base.unwrap_or(0.0) + live;
        let before = shown;
        let mixed = base.is_none();
        let (unit, digits) = if angular {
            ("°", ANGLE_DIGITS)
        } else {
            ("", 2)
        };
        let resp = value_field(ui, size, prefix, &mut shown, Scrub::whole(0.5), move |d| {
            d.custom_formatter(move |v, _| {
                if mixed {
                    "Mixed".to_string()
                } else {
                    format!("{}{unit}", crate::ui::number(digits)(v, 0..=0))
                }
            })
            // `field_math::eval` drops the degree sign when the text is parsed back.
        });
        let step = shown - before;
        let dragging = resp.dragged();
        let delta = if dragging { live + step } else { live };
        if dragging {
            self.multi_transform_drag = Some((field, delta));
        }
        // Before the early return below, which would strand the total.
        if self.gesture_cancelled {
            self.multi_transform_drag = None;
            return resp;
        }
        // A typed value is absolute, and remembered under the widget's id: the
        // valve's commit frame arrives one frame before the typed number does.
        // Every keystroke records the number it leaves, one equal to the value
        // already shown included (`100` over a union X of 100, `0` over Mixed),
        // which reports no `changed()`.
        let typed_key = resp.id.with("multi-typed");
        let keyed = !dragging && ui::moved_by_hand(&resp);
        if keyed {
            resp.ctx.data_mut(|d| d.insert_temp(typed_key, Some(shown)));
        }
        // A W or H edit recurses into every descendant, so skip building while idle.
        if !ui::interacting(&resp) && !keyed {
            return resp;
        }
        let pending = resp
            .ctx
            .data(|d| d.get_temp::<Option<f64>>(typed_key))
            .flatten();
        let edit = if dragging || resp.drag_stopped() {
            MultiEdit::Nudge(delta)
        } else if step != 0.0 {
            resp.ctx.data_mut(|d| d.insert_temp(typed_key, Some(shown)));
            MultiEdit::Absolute(shown)
        } else if let Some(v) = pending {
            MultiEdit::Absolute(v)
        } else {
            MultiEdit::Nudge(delta)
        };
        let tx = self.multi_transform_tx(field, edit);
        let (verb, glyph) = match field {
            MultiField::X | MultiField::Y => ("Move", icon::ARROWS_OUT_CARDINAL),
            MultiField::W | MultiField::H => ("Resize", icon::ARROWS_OUT),
            MultiField::Rotation => ("Rotate", icon::ROTATION),
            MultiField::Skew => ("Skew", icon::SKEW),
        };
        self.session.name_step(verb, glyph);
        self.multi_valve(&resp, tx);
        // Taken by the valve's commit, or left by an idle frame for nothing else to take.
        self.session.forget_step_name();
        // Only the fields that move the selection keep it on screen.
        if matches!(field, MultiField::X | MultiField::Y) {
            self.reveal_selection();
        }
        resp
    }
    /// Preview→commit for a multi-selection Transform field, clearing the drag
    /// total once the gesture is over.
    ///
    /// Not [`MastikApp::edit_valve`] because the drag total must outlive the
    /// drag's frames but not the drag. Otherwise it is that valve in the same
    /// order: the shared latch ([`ui::valve`]), chrome-hide note, then preview or
    /// commit.
    fn multi_valve(&mut self, resp: &egui::Response, tx: Transaction) {
        // Read before anything can bail: a cancelled frame must spend the
        // transition, or the next frame commits what the cancel threw away.
        let valve = ui::valve(resp);
        if self.gesture_cancelled {
            self.multi_transform_drag = None;
            return;
        }
        // Noted every moved frame, not only on commit, so the chrome hides during the scrub.
        if valve.moved {
            self.note_edit(Some(resp), &tx);
        }
        if valve.previews() {
            self.session.set_preview(&tx);
        } else if valve.fell {
            // Escape abandons the edit; `cancel_gesture` cannot cover this, its gate
            // runs before the panels.
            if valve.moved && !ui::escaped(resp) {
                self.commit_edit(tx);
            }
            // Not `clear_preview`, which would also drop a live text session's content.
            self.session.clear_gesture_preview();
            self.multi_transform_drag = None;
            resp.ctx
                .data_mut(|d| d.insert_temp::<Option<f64>>(resp.id.with("multi-typed"), None));
        }
    }
    /// The transaction one multi-selection Transform edit produces.
    ///
    /// Always built from the document as the playhead draws it, never the
    /// gesture's own preview, so every frame of a drag, release included,
    /// produces the same transaction for the same total.
    pub(super) fn multi_transform_tx(&self, field: MultiField, edit: MultiEdit) -> Transaction {
        self.session
            .as_drawn(|doc, res| self.multi_transform_in(doc, res, field, edit))
    }
    fn multi_transform_in(
        &self,
        doc: &Document,
        res: &Resolved,
        field: MultiField,
        edit: MultiEdit,
    ) -> Transaction {
        let roots = build::outermost(doc, self.session.selection.ids());
        let Some(sel) = self.multi_box_in(doc, res) else {
            return Transaction(Vec::new());
        };
        let at = sel.extent.origin();
        let to = |now: f64| match edit {
            MultiEdit::Absolute(v) => v,
            MultiEdit::Nudge(d) => now + d,
        };
        match field {
            MultiField::X | MultiField::Y => {
                let by = match field {
                    MultiField::X => Vec2::new(to(at.x) - at.x, 0.0),
                    _ => Vec2::new(0.0, to(at.y) - at.y),
                };
                // The builder emits one op per member unconditionally.
                if by == Vec2::ZERO {
                    return Transaction(Vec::new());
                }
                let by = edit::carried(sel.frame, by);
                build::move_by_world(doc, res, &roots, by).unwrap_or_default()
            }
            // Scaled from the box's top-left, keeping proportions when every
            // member is locked (`edit::proportions_locked`), as the handles do.
            MultiField::W | MultiField::H => {
                let now = sel.extent.size();
                let drove_x = matches!(field, MultiField::W);
                // The 1px floor is an edit's: a set of level lines is 0 high at rest.
                let side = |now: f64| match to(now) {
                    v if v == now => now,
                    v => v.max(1.0),
                };
                let asked = if drove_x {
                    Size::new(side(now.width), now.height)
                } else {
                    Size::new(now.width, side(now.height))
                };
                let size = if edit::proportions_locked(doc, self.session.selection.ids()) {
                    edit::paired_size(now, asked, drove_x)
                } else {
                    asked
                };
                // After the lock, which can turn a zero on one axis into a change.
                if size == now {
                    return Transaction(Vec::new());
                }
                self.multi_resize_in(doc, res, sel, size)
            }
            MultiField::Rotation | MultiField::Skew => {
                self.multi_angle_in(doc, res, &roots, field, edit)
            }
        }
    }
    /// Rotation and skew across the selection, per layer and about each layer's
    /// own transform origin.
    ///
    /// A nudge adds to each layer's own value, so differences survive; an absolute
    /// lands every layer on the number. The scale is carried through, or a layer
    /// under a sheared ancestor would resize on every nudge.
    fn multi_angle_in(
        &self,
        doc: &Document,
        res: &Resolved,
        roots: &[NodeId],
        field: MultiField,
        edit: MultiEdit,
    ) -> Transaction {
        let space = self.multi_space_in(doc, res);
        let into = space.inverse();
        let mut ops = Vec::new();
        for id in roots {
            let Some(world) = res.world_transform(*id) else {
                continue;
            };
            let placed = into * world;
            // Each layer turns about its own transform origin, as the single
            // card and the quarter turns do.
            let pv = self.session.preview_pivot(*id).unwrap_or(Point::ZERO);
            let held = placed * pv;
            // `exact`, because this rebuilds the transform: a lossy basis would
            // collapse a rank-1 layer. Such a member is skipped.
            let Some(split) = build::Basis::exact(placed) else {
                continue;
            };
            let mut o = split.orientation;
            // How far a line's shown angle stands from its basis's; 0 for the rest.
            let lead = res
                .used_kind(doc, *id)
                .map_or(0.0, |k| edit::shown_angle(k, placed) - o.angle);
            let now = if field == MultiField::Skew {
                o.skew
            } else {
                o.angle + lead
            };
            let next = match edit {
                MultiEdit::Absolute(v) => v.to_radians(),
                MultiEdit::Nudge(d) => now + d.to_radians(),
            };
            // An unedited defocus arrives as a zero nudge.
            if next == now {
                continue;
            }
            if field == MultiField::Skew {
                o.skew = next.clamp(-edit::MAX_SKEW, edit::MAX_SKEW);
            } else {
                o.angle = next - lead;
            }
            let target = Affine::translate(held.to_vec2())
                * o.to_affine()
                * Affine::scale_non_uniform(split.scale.x, split.scale.y)
                * Affine::translate(-pv.to_vec2());
            // Read from the drawn tree and written to it: `as_drawn` takes the
            // playhead's pose off again, so `place_at`, which does too, is not used.
            let tx = build::place_at_world(doc, res, *id, space * target);
            ops.extend(tx.unwrap_or_default().0);
        }
        Transaction(ops)
    }

    /// The Transform card's override marks for `id`: which of X, Y, rotation, W
    /// and H an instance's copy holds differently from its source, each with its
    /// reset and a tooltip naming what the field will then read.
    ///
    /// `world` is the layer's transform as drawn.
    ///
    /// Compared on stored local values, never the shown readings; the tip
    /// re-projects through the copy's parent. An instance root's placement is its
    /// own (`reset::placement_is_own`), so it gets no X, Y or rotation mark.
    pub(super) fn transform_marks(&self, id: NodeId, world: [f64; 6]) -> TransformMarks {
        let doc = &self.session.doc;
        let placed = self.session.placed_in_reference(id, Affine::new(world));
        let bx = self.session.preview_local_box(id);
        // Placement and size compare with the slot (`reset::slot_source_of`), so a
        // swapped copy stays in its slot; text sizing and a line's end compare with `content`.
        let (Some(copy), Some(src), Some(content)) = (
            doc.get(id),
            mastik_core::reset::slot_source_of(doc, id).and_then(|s| doc.get(s)),
            mastik_core::reset::source_of(doc, id).and_then(|s| doc.get(s)),
        ) else {
            return TransformMarks::default();
        };
        let num = super::super::overrides::mark_num;
        let mut marks = TransformMarks::default();
        let cur = copy.transform().as_coeffs();
        let theirs = src.transform().as_coeffs();
        let parent = placed * copy.transform().inverse();
        // A placement reset carries the main's insets on its axis: for a pinned
        // layer they are the placement, or `keep_insets` would re-pin it where it was.
        let own_place = mastik_core::reset::placement_is_own(doc, id);
        let mine_in = *copy.insets();
        let main_in = if own_place { mine_in } else { *src.insets() };
        let insets = |horizontal: bool, vertical: bool| {
            let mut i = mine_in;
            if horizontal {
                i.left = main_in.left;
                i.right = main_in.right;
                i.margin_auto.left = main_in.margin_auto.left;
                i.margin_auto.right = main_in.margin_auto.right;
            }
            if vertical {
                i.top = main_in.top;
                i.bottom = main_in.bottom;
                i.margin_auto.top = main_in.margin_auto.top;
                i.margin_auto.bottom = main_in.margin_auto.bottom;
            }
            Operation::SetInsets { id, insets: i }
        };
        let set = |c: [f64; 6], horizontal: bool, vertical: bool| {
            Transaction(vec![
                Operation::SetTransform {
                    id,
                    transform: Affine::new(c),
                },
                insets(horizontal, vertical),
            ])
        };
        // On a pinned layer differing insets *are* the axis's placement.
        let pinned_differs = |horizontal: bool| {
            if horizontal {
                (
                    mine_in.left,
                    mine_in.right,
                    mine_in.margin_auto.left,
                    mine_in.margin_auto.right,
                ) != (
                    main_in.left,
                    main_in.right,
                    main_in.margin_auto.left,
                    main_in.margin_auto.right,
                )
            } else {
                (
                    mine_in.top,
                    mine_in.bottom,
                    mine_in.margin_auto.top,
                    mine_in.margin_auto.bottom,
                ) != (
                    main_in.top,
                    main_in.bottom,
                    main_in.margin_auto.top,
                    main_in.margin_auto.bottom,
                )
            }
        };
        if !own_place {
            for (axis, slot) in [(4usize, &mut marks.x), (5, &mut marks.y)] {
                if cur[axis] != theirs[axis] || pinned_differs(axis == 4) {
                    let mut c = cur;
                    c[axis] = theirs[axis];
                    let shown = edit::corner_of(parent * Affine::new(c), bx);
                    let v = if axis == 4 { shown.x } else { shown.y };
                    *slot = Some(Mark {
                        tip: format!("Reset to main · {}", num(v)),
                        tx: set(c, axis == 4, axis == 5),
                    });
                }
            }
            if cur[..4] != theirs[..4] {
                // The main's basis, translation rebuilt so the pivot stays put.
                let pv = self.session.preview_pivot(id).unwrap_or(Point::ZERO);
                let held = Affine::new(cur) * pv;
                let turned =
                    Affine::new([theirs[0], theirs[1], theirs[2], theirs[3], 0.0, 0.0]) * pv;
                let c = [
                    theirs[0],
                    theirs[1],
                    theirs[2],
                    theirs[3],
                    held.x - turned.x,
                    held.y - turned.y,
                ];
                let basis = parent * Affine::new(c);
                let [a, b, cc, d, ..] = basis.as_coeffs();
                let angle = build::Basis::of(Affine::new([a, b, cc, d, 0.0, 0.0]))
                    .orientation
                    .angle;
                // The copy's own insets, stated so `keep_insets` stays off.
                marks.r = Some(Mark {
                    tip: format!("Reset to main · {}°", num(shown_degrees(angle))),
                    tx: set(c, false, false),
                });
            }
        }
        let size_of = |k: &NodeKind| match k {
            NodeKind::Rect { size, .. }
            | NodeKind::Ellipse { size, .. }
            | NodeKind::Polygon { size, .. }
            | NodeKind::Star { size, .. }
            | NodeKind::Spiral { size, .. }
            | NodeKind::Artboard { size, .. } => Some(*size),
            _ => None,
        };
        if let (Some(mine), Some(main)) = (size_of(copy.kind()), size_of(src.kind())) {
            // A bound axis's literal is 0, so it can differ by its binding alone.
            let (my_vars, main_vars) = (copy.size_vars(), src.size_vars());
            let table = doc.variables();
            let say = |axis: usize, v: f64| match main_vars[axis] {
                Some(var) => table
                    .get(var)
                    .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
                None => num(v),
            };
            // A layer pinned both sides is sized by its insets, so a size carries them.
            let resize = |s: Size, horizontal: bool| {
                let mut vars = my_vars;
                let axis = if horizontal { 0 } else { 1 };
                vars[axis] = main_vars[axis];
                Transaction(vec![
                    Operation::SetGeometry {
                        id,
                        geometry: GeometryPatch::Size(s),
                    },
                    Operation::SetSizeVars { id, vars },
                    insets(horizontal, !horizontal),
                ])
            };
            if mine.width != main.width || my_vars[0] != main_vars[0] {
                marks.w = Some(Mark {
                    tip: format!("Reset to main · {}", say(0, main.width)),
                    tx: resize(Size::new(main.width, mine.height), true),
                });
            }
            if mine.height != main.height || my_vars[1] != main_vars[1] {
                marks.h = Some(Mark {
                    tip: format!("Reset to main · {}", say(1, main.height)),
                    tx: resize(Size::new(mine.width, main.height), false),
                });
            }
        }
        // Marked here only where the modes agree; a differing mode is
        // `typography::sizing_mark`'s.
        if let (NodeKind::Text { sizing: mine_s, .. }, NodeKind::Text { sizing: main_s, .. }) =
            (copy.kind(), content.kind())
        {
            let resize = |s: TextSizing, horizontal: bool| {
                Transaction(vec![
                    Operation::SetGeometry {
                        id,
                        geometry: GeometryPatch::TextSizing(s),
                    },
                    insets(horizontal, !horizontal),
                ])
            };
            let tip = |v: f64| format!("Reset to main · {}", num(v));
            match (*mine_s, *main_s) {
                (TextSizing::AutoHeight(w), TextSizing::AutoHeight(mw)) if w != mw => {
                    marks.w = Some(Mark {
                        tip: tip(mw),
                        tx: resize(TextSizing::AutoHeight(mw), true),
                    });
                }
                (TextSizing::Fixed(s), TextSizing::Fixed(ms)) => {
                    if s.width != ms.width {
                        marks.w = Some(Mark {
                            tip: tip(ms.width),
                            tx: resize(TextSizing::Fixed(Size::new(ms.width, s.height)), true),
                        });
                    }
                    if s.height != ms.height {
                        marks.h = Some(Mark {
                            tip: tip(ms.height),
                            tx: resize(TextSizing::Fixed(Size::new(s.width, ms.height)), false),
                        });
                    }
                }
                _ => {}
            }
        }
        // A line's end is its length (`L`) and its angle (R); each reset writes one
        // of them, so the two together write the main's end.
        if let (
            NodeKind::Line { end: mine_e } | NodeKind::Arc { end: mine_e, .. },
            NodeKind::Line { end: main_e } | NodeKind::Arc { end: main_e, .. },
        ) = (copy.kind(), content.kind())
            && mine_e != main_e
        {
            let (len, main_len) = (mine_e.to_vec2().hypot(), main_e.to_vec2().hypot());
            let reend = |p: Point| {
                Transaction(vec![
                    Operation::SetGeometry {
                        id,
                        geometry: GeometryPatch::LineEnd(p),
                    },
                    insets(false, false),
                ])
            };
            if len != main_len && len > 1e-9 {
                marks.l = Some(Mark {
                    tip: format!("Reset to main · {}", num(main_len)),
                    tx: reend((mine_e.to_vec2() * (main_len / len)).to_point()),
                });
            }
            let (dir, main_dir) = (mine_e.y.atan2(mine_e.x), main_e.y.atan2(main_e.x));
            // Where the basis differs too, R is the basis's mark: one ↺, one write.
            if dir != main_dir && main_len > 1e-9 && marks.r.is_none() {
                let shown = parent * copy.transform() * Point::ZERO;
                let to =
                    parent * copy.transform() * (main_e.to_vec2() * (len / main_len)).to_point();
                marks.r = Some(Mark {
                    tip: format!(
                        "Reset to main · {}°",
                        num(shown_degrees((to.y - shown.y).atan2(to.x - shown.x)))
                    ),
                    tx: reend((main_e.to_vec2() * (len / main_len)).to_point()),
                });
            }
        }
        // The item's `width` and `height`, which a laid-out W and H also stand for.
        for (horizontal, slot) in [(true, &mut marks.w), (false, &mut marks.h)] {
            let item = self.sub_mark(
                &[id],
                super::super::layout::item_of,
                |n| Some(*n.item()),
                move |i| if horizontal { i.width } else { i.height },
                move |i, d| {
                    if horizontal {
                        i.width = d;
                    } else {
                        i.height = d;
                    }
                },
                |id, item| Operation::SetLayoutItem { id, item },
                super::super::layout::dimension_words,
            );
            *slot = Mark::and(slot.take(), item);
        }
        marks
    }

    /// `world` is the node's world transform coefficients. X/Y, rotation and skew
    /// are shown and edited in the space of the frame round it, or the page's
    /// (`edit::reference_of`), and written with [`Self::place_at`].
    pub(in crate::panels) fn inspector_transform(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        world: [f64; 6],
        size0: Option<Size>,
    ) {
        // The pivot toggle arms a canvas handle; a set's card has its own.
        let action = ui::HeadAction::toggle(
            icon::CROSSHAIR_SIMPLE,
            self.show_pivot,
            true,
            "Move the transform origin — the point rotation and mirroring turn about",
        );
        let placed = self.session.placed_in_reference(id, Affine::new(world));
        let shown = edit::corner_of(placed, self.session.preview_local_box(id));
        // An arc's chord is measured as a line's length is.
        let line_ends = match self.session.display_node(id).map(|n| n.kind()) {
            Some(NodeKind::Line { end } | NodeKind::Arc { end, .. }) => {
                let (a, b) = (Affine::new(world) * Point::ZERO, Affine::new(world) * *end);
                ((b - a).hypot() > 1e-9).then_some((a, b))
            }
            _ => None,
        };
        // A line's angle as the agents' `set rotation` measures it too.
        let shown_line = line_ends.and_then(|_| {
            let kind = self.session.display_node(id)?.kind();
            Some(mastik_core::edit::shown_angle(kind, placed))
        });
        let laid_out = mastik_core::build::is_flex_item(&self.session.doc, id);
        // A bound axis's literal is 0, which a ratio would read as a size; binding
        // takes a ratio off (`build::keep_ratios`), so none is offered over one.
        let size_bound = self
            .session
            .doc
            .get(id)
            .is_some_and(|n| n.size_vars().iter().any(Option::is_some));
        let size_menu = self.session.display_node(id).and_then(|n| {
            let mut modes =
                super::super::layout::size_modes(n.kind(), n.display().is_some(), laid_out);
            if size_bound {
                modes.retain(|m| *m != SizeMode::Ratio);
            }
            let item = n.item();
            (modes.len() > 1).then(|| {
                let w = super::super::layout::side_mode(n.kind(), &item, true);
                let h = super::super::layout::side_mode(n.kind(), &item, false);
                // A `%` side shows its percentage, a ratio side its ratio.
                let number = |mode: SizeMode, d: mastik_core::container::Dimension| match (mode, d)
                {
                    (SizeMode::Ratio, _) => item.aspect_ratio.map(|r| r.ratio),
                    (_, mastik_core::container::Dimension::Percent(v)) => Some(v),
                    _ => None,
                };
                SizeMenu {
                    w_pct: number(w, item.width),
                    h_pct: number(h, item.height),
                    w,
                    h,
                    modes,
                }
            })
        });
        let marks = self.transform_marks(id, world);
        let toggled = self.panel(ui, Card::Transform, Some(action), |app, ui| {
            let fw = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
            let row = egui::vec2(fw, ui::CONTROL_H);
            // Inert for an in-flow item, whose container places it.
            let xy = ui::disable_unless(ui, !laid_out, |ui| {
                ui.horizontal(|ui| {
                    let mut x = shown.x;
                    let key_x = app.key_mark(id, MotionProperty::X);
                    let (rx, act_x) = ui::value_field_keyed(
                        ui,
                        row,
                        Prefix::Text("X"),
                        None,
                        key_x,
                        marks.x.as_ref().map(Mark::field),
                        &mut x,
                        Scrub::whole(0.5),
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    if let (true, Some(m)) = (act_x.reset, &marks.x) {
                        app.commit_reset(m.tx.clone());
                    }
                    app.motion_field_act(id, MotionProperty::X, act_x);
                    // A nudge, so the corner lands on the typed number whatever the basis.
                    let by = Vec2::new(x - shown.x, 0.0);
                    let tx = app.place_at(id, Affine::translate(by) * placed);
                    app.named_valve("Move", icon::ARROWS_OUT_CARDINAL, &rx, tx);
                    if ui::interacting(&rx) {
                        app.reveal_selection();
                    }
                    let mut y = shown.y;
                    let key_y = app.key_mark(id, MotionProperty::Y);
                    let (ry, act_y) = ui::value_field_keyed(
                        ui,
                        row,
                        Prefix::Text("Y"),
                        None,
                        key_y,
                        marks.y.as_ref().map(Mark::field),
                        &mut y,
                        Scrub::whole(0.5),
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    if let (true, Some(m)) = (act_y.reset, &marks.y) {
                        app.commit_reset(m.tx.clone());
                    }
                    app.motion_field_act(id, MotionProperty::Y, act_y);
                    let by = Vec2::new(0.0, y - shown.y);
                    let ty = app.place_at(id, Affine::translate(by) * placed);
                    app.named_valve("Move", icon::ARROWS_OUT_CARDINAL, &ry, ty);
                    if ui::interacting(&ry) {
                        app.reveal_selection();
                    }
                })
            });
            if laid_out {
                ui.interact(
                    xy.response.rect,
                    ui.scope_id().with("xy-laid-out"),
                    egui::Sense::hover(),
                )
                .on_hover_text(LAID_OUT_TIP);
            }
            if let Some(size) = size0 {
                // A text's sizing mode decides what a typed number means.
                let sizing0 = match (
                    app.session.display_node(id).map(|n| n.kind().clone()),
                    app.session.doc.get(id),
                ) {
                    (Some(NodeKind::Text { sizing, .. }), Some(node)) => {
                        Some(edit::gesture_text_sizing(node, sizing))
                    }
                    _ => None,
                };
                // An authored `size` is replaced; a derived box goes through `edit::resize_box_to`.
                let authored = app
                    .session
                    .display_node(id)
                    .is_some_and(|n| edit::resizable_size(n.kind()).is_some());
                // `authors_height` is `Handle::anchored`'s `holds_y`, so field and
                // handle agree on whether the height becomes the user's.
                let size_tx = |app: &Self, w: f64, h: f64, authors_height: bool| {
                    if !authored {
                        return edit::resize_box_to(
                            &app.session.doc,
                            &app.session.resolved,
                            id,
                            Size::new(w, h),
                        );
                    }
                    let geometry = match sizing0 {
                        Some(sizing) => GeometryPatch::TextSizing(edit::resized_text_sizing(
                            sizing,
                            Size::new(w, h),
                            authors_height,
                        )),
                        None => GeometryPatch::Size(Size::new(w, h)),
                    };
                    Transaction(vec![Operation::SetGeometry { id, geometry }])
                };
                let locked = app
                    .session
                    .display_node(id)
                    .is_some_and(|n| n.proportions_locked());
                let now = size;
                // The lock stands aside while either side is a keyword or percentage.
                let both_px = size_menu
                    .as_ref()
                    .is_none_or(|m| m.w == SizeMode::Px && m.h == SizeMode::Px);
                // A ratio holds the proportions itself, so the lock is not drawn and
                // H takes its place, room for a ratio such as `16 : 9`.
                let held_by_ratio = size_menu
                    .as_ref()
                    .is_some_and(|m| m.w == SizeMode::Ratio || m.h == SizeMode::Ratio);
                // W exactly as wide as X and H the rest, so the rows share an edge.
                let wide = egui::vec2(fw, ui::CONTROL_H);
                let lock_w = if held_by_ratio {
                    0.0
                } else {
                    ui::CONTROL_H + ui::CARD_COL_GAP
                };
                let rest = egui::vec2(
                    ui.available_width() - fw - ui::CARD_COL_GAP - lock_w,
                    ui::CONTROL_H,
                );
                let pairs = locked && both_px;
                let paired = |want: Size, drove_x: bool| {
                    if pairs {
                        edit::paired_size(now, want, drove_x)
                    } else {
                        want
                    }
                };
                // A percentage typed into W or H is the item's `width`/`height`.
                let percent_tx = |app: &Self, horizontal: bool, v: f64| {
                    let Some(node) = app.session.doc.get(id) else {
                        return Transaction(Vec::new());
                    };
                    let mut item = *node.item();
                    let d = mastik_core::container::Dimension::Percent(v.max(0.0));
                    if horizontal {
                        item.width = d;
                    } else {
                        item.height = d;
                    }
                    Transaction(vec![Operation::SetLayoutItem { id, item }])
                };
                // A ratio typed into its side; `keep_ratios` resizes to it.
                let ratio_tx = |app: &Self, v: f64| {
                    let Some(node) = app.session.doc.get(id) else {
                        return Transaction(Vec::new());
                    };
                    let mut item = *node.item();
                    match item.aspect_ratio.as_mut() {
                        Some(r) if v.is_finite() && v > 0.0 => r.ratio = v,
                        _ => return Transaction(Vec::new()),
                    }
                    Transaction(vec![Operation::SetLayoutItem { id, item }])
                };
                let mut picks: Vec<(bool, SizeMode)> = Vec::new();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    for horizontal in [true, false] {
                        let (letter, slot, drawn) = if horizontal {
                            ("W", wide, size.width)
                        } else {
                            ("H", rest, size.height)
                        };
                        let mode = size_menu.as_ref().map(|m| {
                            if horizontal {
                                (m.w, m.w_pct)
                            } else {
                                (m.h, m.h_pct)
                            }
                        });
                        // Bound, the field is a chip; only an axis the user sets takes a binding.
                        let axis = usize::from(!horizontal);
                        let key = super::super::binding::FieldKey::Size { id, axis };
                        let doc = &app.session.doc;
                        let bindable = mastik_core::build::bindable_size_axes(doc, id)[axis];
                        let held = if horizontal { &marks.w } else { &marks.h };
                        if (bindable || app.field_var(key).is_some())
                            && app.bound_field_ui(ui, key, slot.x, held)
                        {
                            continue;
                        }
                        let mut v = drawn;
                        let property = match horizontal {
                            true => MotionProperty::Width,
                            false => MotionProperty::Height,
                        };
                        let (resp, typed) = match (&size_menu, mode) {
                            (Some(m), Some((mode, pct))) => {
                                let mark = if horizontal { &marks.w } else { &marks.h };
                                let e = super::super::layout::size_field(
                                    ui,
                                    slot,
                                    Prefix::Text(letter),
                                    Some(mode),
                                    // Always a number: W and H are real sizes.
                                    Some(pct.unwrap_or(drawn)),
                                    drawn,
                                    &m.modes,
                                    mark.as_ref().map(Mark::field),
                                    app.key_mark(id, property),
                                );
                                app.reset_marked(e.reset, mark);
                                app.motion_field_act(id, property, e.key);
                                if let Some(p) = e.picked {
                                    picks.push((horizontal, p));
                                }
                                if let Some(t) = e.typed {
                                    v = t;
                                }
                                (e.resp, e.typed.is_some())
                            }
                            _ => {
                                let mark = if horizontal { &marks.w } else { &marks.h };
                                let (r, act) = ui::value_field_keyed(
                                    ui,
                                    slot,
                                    Prefix::Text(letter),
                                    None,
                                    app.key_mark(id, property),
                                    mark.as_ref().map(Mark::field),
                                    &mut v,
                                    Scrub::whole(0.5).range(1.0..=f64::MAX),
                                    |d| d.custom_formatter(ui::number(2)),
                                );
                                if let (true, Some(m)) = (act.reset, mark) {
                                    app.commit_reset(m.tx.clone());
                                }
                                app.motion_field_act(id, property, act);
                                let moved = super::super::layout::edited(&r, v != drawn);
                                (r, moved)
                            }
                        };
                        if let Some((SizeMode::Ratio, Some(r))) = mode {
                            resp.clone().on_hover_text(format!(
                                "{} follows the {} at {} — {} px now. Type 4:3, 1.5 or 2/1",
                                if horizontal { "Width" } else { "Height" },
                                if horizontal { "height" } else { "width" },
                                mastik_core::container::ratio_words(r),
                                ui::number(2)(drawn, 0..=0),
                            ));
                        }
                        let tx = match mode {
                            Some((SizeMode::Percent, _)) if typed => percent_tx(app, horizontal, v),
                            Some((SizeMode::Ratio, _)) if typed => ratio_tx(app, v),
                            // A click in and out would fix a keyword in px or change a text's mode.
                            _ if !typed => Transaction(Vec::new()),
                            _ if horizontal => {
                                let want = paired(Size::new(v.max(1.0), size.height), true);
                                // W authors the height only when the lock drives H too.
                                size_tx(app, want.width, want.height, pairs)
                            }
                            _ => {
                                let want = paired(Size::new(size.width, v.max(1.0)), false);
                                size_tx(app, want.width, want.height, true)
                            }
                        };
                        app.named_valve("Resize", icon::ARROWS_OUT, &resp, tx);
                        if bindable {
                            app.field_doors(ui, key, &resp);
                        }
                    }
                    let glyph = icon::ASPECT_RATIO;
                    let state = if both_px {
                        ui::FieldButton::on_if(locked)
                    } else {
                        ui::FieldButton::Disabled
                    };
                    if !held_by_ratio
                        && ui::field_button(ui, glyph, ui::CONTROL_H, state)
                        .on_hover_text(if !both_px {
                            "Proportions do not lock while a side is sized by a keyword or %"
                        } else if locked {
                            "Unlock proportions — Shift while dragging a handle also releases it"
                        } else {
                            LOCK_TIP
                        })
                        .clicked()
                        && both_px
                    {
                        app.session.name_step(
                            match locked {
                                true => "Unlock proportions",
                                false => "Lock proportions",
                            },
                            glyph,
                        );
                        app.commit_edit(Transaction(vec![Operation::SetProportionsLocked {
                            id,
                            locked: !locked,
                        }]));
                    }
                });
                for (horizontal, mode) in picks {
                    let tx = app.size_mode_tx(id, horizontal, mode, size);
                    app.session.name_step("Resize", icon::ARROWS_OUT);
                    app.commit_edit(tx);
                }
            }
            // A line gets a length across the row: its box is not a property of the line.
            if let Some((a, b)) = line_ends {
                let wide = egui::vec2(ui.available_width(), ui::CONTROL_H);
                ui.horizontal(|ui| {
                    let mut len = (b - a).hypot();
                    let (rl, reset_l) = ui::value_field_marked(
                        ui,
                        wide,
                        Prefix::Text("L"),
                        marks.l.as_ref().map(Mark::field),
                        &mut len,
                        Scrub::whole(0.5).range(0.01..=f64::MAX),
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    if let (true, Some(m)) = (reset_l, &marks.l) {
                        app.commit_reset(m.tx.clone());
                    }
                    // Through `move_line_end`, the endpoint handle's own verb.
                    if let Some(target) = line_end_for_length(a, b, len) {
                        let tx = edit::move_line_end(
                            &app.session.doc,
                            &app.session.resolved,
                            id,
                            mastik_core::edit::LineEnd::End,
                            target,
                        );
                        app.named_valve("Length", icon::LINE_SEGMENT, &rl, tx);
                    }
                });
            }
            // Angles are read through `Basis`, not `atan2(b, a)`, which would lose a
            // mirror or misread a shear; the residual ancestor scale is multiplied
            // back on, or a nudge would resize. The round trip is exact only for an
            // invertible basis: `skew_exact` false stops the skew write.
            let split = build::Basis::of(placed);
            let skew_exact = build::Basis::exact(placed).is_some();
            let scale = Affine::scale_non_uniform(split.scale.x, split.scale.y);
            let pv = app.session.preview_pivot(id).unwrap_or(Point::ZERO);
            let held = placed * pv;
            // Only skew rebuilds, replacing `skew` alone; rotation composes (`turned_about`).
            let rebuilt = |o: build::Orientation| {
                Affine::translate(held.to_vec2())
                    * o.to_affine()
                    * scale
                    * Affine::translate(-pv.to_vec2())
            };
            Self::transform_row(ui, "rot", |ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                let third = Self::third(ui);
                // A line's rotation is its start-to-end angle; its direction
                // lives in the endpoint, not the basis.
                let line_angle = shown_line;
                // The document's angle, shown only at rest; a gesture shows its latch.
                let at_rest = shown_degrees(line_angle.unwrap_or(split.orientation.angle));
                let scrub_id = egui::Id::unique(("rotation-scrub", id));
                let latch: Option<AngleScrub> = ui.data(|d| d.get_temp(scrub_id));
                let mut angle_deg = latch.map_or(at_rest, |l| l.shown);
                let key_r = app.key_mark(id, MotionProperty::Rotation);
                let (ra, act_r) = ui::value_field_keyed(
                    ui,
                    third,
                    Prefix::Icon(icon::ROTATION),
                    None,
                    key_r,
                    marks.r.as_ref().map(Mark::field),
                    &mut angle_deg,
                    Scrub::whole(0.5),
                    |d| d.suffix("°").custom_formatter(ui::number(ANGLE_DIGITS)),
                );
                let ra = match (&marks.r, key_r) {
                    (None, None) => ra.on_hover_text("Rotate about the transform origin"),
                    _ => ra,
                };
                if let (true, Some(m)) = (act_r.reset, &marks.r) {
                    app.commit_reset(m.tx.clone());
                }
                app.motion_field_act(id, MotionProperty::Rotation, act_r);
                let (base, from) = AngleScrub::reference(latch, at_rest, placed);
                let tr = app.place_at(
                    id,
                    turned_about(from, from * pv, (angle_deg - base).to_radians()),
                );
                // Held only while dragging; the release frame already read it above.
                let keep = ra.dragged().then_some(AngleScrub {
                    base,
                    world: from,
                    shown: angle_deg,
                });
                ui.data_mut(|d| match keep {
                    Some(s) => {
                        d.insert_temp(scrub_id, s);
                    }
                    None => d.remove::<AngleScrub>(scrub_id),
                });
                app.named_valve("Rotate", icon::ROTATION, &ra, tr);
                let mut skew_deg = shown_degrees(split.orientation.skew);
                let rs = value_field(
                    ui,
                    third,
                    Prefix::Icon(icon::SKEW),
                    &mut skew_deg,
                    // Short of a quarter turn, where the matrix collapses.
                    Scrub::whole(0.5)
                        .range(-edit::MAX_SKEW.to_degrees()..=edit::MAX_SKEW.to_degrees()),
                    |d| d.suffix("°").custom_formatter(ui::number(ANGLE_DIGITS)),
                )
                .on_hover_text(crate::input::keys(
                    "Lean the layer sideways — Ctrl+drag a side does the same",
                ));
                // An unrepresentable basis writes nothing but still goes through the valve.
                let ts = match skew_exact {
                    true => app.place_at(
                        id,
                        rebuilt(build::Orientation {
                            skew: skew_deg.to_radians().clamp(-edit::MAX_SKEW, edit::MAX_SKEW),
                            ..split.orientation
                        }),
                    ),
                    false => Transaction::default(),
                };
                app.named_valve("Skew", icon::SKEW, &rs, ts);
                app.scale_field(ui, third, Some(id));
            });
            Self::quarters_row(app, ui, TurnScope::Node(id));
        });
        if toggled {
            self.show_pivot = !self.show_pivot;
        }
    }

    /// Motion mode's *Scale*: `id`'s scale at the playhead, x and y keyed
    /// together. `None` outside Motion mode and for a layer off the timeline.
    ///
    /// The typed or scrubbed percentage is held while the field is engaged: the
    /// track is read from the committed document, so on the frame the edit ends
    /// the field would otherwise show, and commit, the scale it had before.
    fn motion_scale_field(
        &mut self,
        ui: &mut egui::Ui,
        size: egui::Vec2,
        id: NodeId,
    ) -> Option<egui::Response> {
        let cx = crate::motion::Ctx::of(&self.session)?;
        let key = self.key_mark(id, MotionProperty::ScaleX)?;
        let refused = matches!(key, ui::KeyMark::Refused(_));
        let now = crate::motion::value_at(
            &self.session.doc,
            cx.owner,
            id,
            MotionProperty::ScaleX,
            f64::from(cx.at),
        )
        .and_then(|v| v.number())
        .unwrap_or(1.0);
        let now_y = crate::motion::value_at(
            &self.session.doc,
            cx.owner,
            id,
            MotionProperty::ScaleY,
            f64::from(cx.at),
        )
        .and_then(|v| v.number())
        .unwrap_or(now);
        let held = egui::Id::unique(("motion-scale-held", id));
        let was_held = ui.data(|d| d.get_temp::<f64>(held));
        let mut pct = was_held.unwrap_or(now * 100.0);
        let field = ui::disable_unless(ui, !refused, |ui| {
            ui::value_field_keyed(
                ui,
                size,
                Prefix::Icon(icon::RESIZE),
                None,
                Some(key),
                None,
                &mut pct,
                Scrub::whole(0.5).range(1.0..=10_000.0),
                |d| d.suffix("%").custom_formatter(ui::number(2)),
            )
        });
        let (resp, act) = field.inner;
        let resp =
            resp.on_hover_text("Scale at the playhead — type, strokes and radii grow with it");
        let engaged = ui::engaged(&resp);
        ui.data_mut(|d| match engaged {
            true => {
                d.insert_temp(held, pct);
            }
            false => d.remove::<f64>(held),
        });
        if refused {
            return Some(resp);
        }
        if act.key {
            self.motion_field_act(id, MotionProperty::ScaleX, act);
            return Some(resp);
        }
        // Built only mid-edit and on the frame it ends, as the valve reads it.
        let tx = match engaged || was_held.is_some() {
            true => crate::motion::scale_keys(
                &self.session.doc,
                &self.session.resolved,
                &mut self.session.ids,
                cx,
                id,
                scaled_axes([now, now_y], pct),
            )
            .unwrap_or_else(|why| {
                self.session.info(why);
                Transaction::default()
            }),
            false => Transaction::default(),
        };
        self.named_valve("Key scale", icon::KEYFRAME, &resp, tx);
        Some(resp)
    }

    /// Turn `id` a whole quarter about its transform origin, read from the
    /// committed tree like `edit::rotate_node`'s world transform.
    fn rotate_quarter(&mut self, id: NodeId, angle: f64) {
        let (doc, res) = (&self.session.doc, &self.session.resolved);
        let Some(pivot) = mastik_core::query::pivot_world(doc, res, id) else {
            return;
        };
        let tx = edit::rotate_node(doc, res, id, pivot, angle);
        self.commit_edit(tx);
    }
}

/// The scale each axis keys when one layer's Motion *Scale*, which reads x, is
/// set to `pct`: both axes by the same factor, so a track whose axes differ keeps
/// its proportion. A zero x keys both at the percentage.
pub(super) fn scaled_axes(now: [f64; 2], pct: f64) -> [f64; 2] {
    let x = (pct / 100.0).max(0.01);
    match now[0].abs() > 1e-9 {
        true => [x, (now[1] * x / now[0]).max(0.01)],
        false => [x; 2],
    }
}

#[cfg(test)]
mod rotation_field_tests {
    use super::*;

    /// A 100×60 rect's top-centre point, in the node's own space.
    const TOP: Point = Point::new(50.0, -30.0);

    /// The Rotation field's per-frame loop, run headlessly (the arithmetic only; that an
    /// untouched frame writes nothing is covered in `canvas::headless_app_tests`).
    ///
    /// Returns each frame's resulting world transform.
    fn drag(mut world: Affine, pivot: Point, step_deg: f64, frames: usize) -> Vec<Affine> {
        let mut latch: Option<AngleScrub> = None;
        let mut accumulator: Option<f64> = None;
        let mut out = Vec::new();
        for _ in 0..frames {
            let at_rest = shown_degrees(build::Basis::of(world).orientation.angle);
            let shown = latch.map_or(at_rest, |l| l.shown);
            let angle_deg = accumulator.unwrap_or(shown) + step_deg;
            accumulator = Some(angle_deg);
            let (base, from) = AngleScrub::reference(latch, at_rest, world);
            world = turned_about(from, from * pivot, (angle_deg - base).to_radians());
            latch = Some(AngleScrub {
                base,
                world: from,
                shown: angle_deg,
            });
            out.push(world);
        }
        out
    }

    /// A mirrored layer dragged past ±90° turns by exactly what the drag asked for each frame,
    /// not half a circle: §5.7a relabels `Mirror::X` at θ as `Mirror::Y` at θ−π there, and the
    /// field holds state through `AngleScrub` rather than re-reading a decomposition.
    #[test]
    fn a_mirrored_layer_turns_by_the_drag_and_not_half_a_circle() {
        let pivot = Point::new(10.0, 5.0);
        let world = Affine::translate(Vec2::new(200.0, 150.0))
            * Affine::rotate(80.0_f64.to_radians())
            * Affine::FLIP_X;

        let split = build::Basis::of(world);
        assert_eq!(
            split.orientation.mirror,
            build::Mirror::X,
            "the fixture has to be mirrored, or there is no second reading to flip to"
        );
        assert!(
            (split.orientation.angle.to_degrees() - 80.0).abs() < 1e-9,
            "and has to start below 90°, or the drag never crosses the threshold: {}",
            split.orientation.angle.to_degrees()
        );

        let step = 1.0;
        let frames = 21; // 81° through 101°, so the threshold is crossed mid-drag.
        let pivot_world = world * pivot;
        let angle_of = |w: &Affine| {
            let v = (*w * TOP) - pivot_world;
            v.y.atan2(v.x)
        };

        let mut prev = angle_of(&world);
        for (n, w) in drag(world, pivot, step, frames).iter().enumerate() {
            let now = angle_of(w);
            // Wrapped, so the measurement's ±180° seam is not mistaken for a jump.
            let turned = {
                let d = now - prev;
                let t = std::f64::consts::TAU;
                (d + std::f64::consts::PI).rem_euclid(t) - std::f64::consts::PI
            };
            assert!(
                (turned.to_degrees() - step).abs() < 1e-9,
                "frame {n} turned the layer {:.3}° for a {step}° drag — a mirrored \
                 layer used to jump 180° per frame past ±90°, which is the reported \
                 flashing",
                turned.to_degrees()
            );
            prev = now;
        }
    }

    /// Typing back the number already showing moves nothing, so a field may rebuild the
    /// transform every frame. Checked on a mirrored and sheared basis, which a
    /// decomposition-and-rebuild would drop.
    #[test]
    fn a_zero_delta_writes_the_transform_back_unchanged() {
        let world = Affine::translate(Vec2::new(-13.0, 7.5))
            * Affine::rotate(2.1)
            * build::skew_x(0.4)
            * Affine::FLIP_Y
            * Affine::scale_non_uniform(1.5, 0.75);
        let pivot = Point::new(3.0, -4.0);
        assert_eq!(
            turned_about(world, world * pivot, 0.0).as_coeffs(),
            world.as_coeffs(),
            "a zero delta has to be the identity edit, coefficient for coefficient"
        );
    }

    /// Two flips never leave a layer mirrored: each contributes a factor of −1 to the
    /// determinant.
    #[test]
    fn flipping_both_axes_is_a_half_turn_and_not_a_mirror() {
        let odd = Affine::rotate(0.7) * build::skew_x(0.3) * Affine::scale_non_uniform(2.0, 0.5);
        for (name, base) in [("upright", Affine::IDENTITY), ("already turned", odd)] {
            let both = Affine::FLIP_X * Affine::FLIP_Y * base;
            assert_eq!(
                build::Basis::of(both).orientation.mirror,
                build::Basis::of(base).orientation.mirror,
                "{name}: two flips must leave the mirror tag alone"
            );
            // It really is the half turn, not a no-op; the exact matrix, since
            // `Affine::rotate(PI)` has a `sin` of 1.2e-16.
            let half_turn = Affine::new([-1.0, 0.0, 0.0, -1.0, 0.0, 0.0]);
            assert_eq!(
                both.as_coeffs(),
                (half_turn * base).as_coeffs(),
                "{name}: and must be exactly a half turn"
            );
        }
        assert_ne!(
            build::Basis::of(Affine::FLIP_X).orientation.mirror,
            build::Mirror::None,
            "a single flip does mirror, or the test above is about nothing"
        );
    }

    /// The latch puts both sides of the subtraction in one frame; without it the reference
    /// straddles §5.7a's relabel.
    #[test]
    fn a_gesture_measures_from_where_it_began() {
        let world = Affine::rotate(1.4);
        let started = AngleScrub {
            base: 80.0,
            world,
            shown: 92.0,
        };
        assert_eq!(
            AngleScrub::reference(Some(started), -89.0, Affine::rotate(9.9)),
            (80.0, world),
            "a drag in flight ignores the document's own reading, which is the \
             reading that jumps"
        );
        assert_eq!(
            AngleScrub::reference(None, -89.0, world),
            (-89.0, world),
            "and with no gesture in flight the document is the reference — which is \
             also the first frame of a drag, before the widget has said it started"
        );
    }
}

#[cfg(test)]
mod line_length_tests {
    use super::*;

    /// Typing a length moves the end along the line's direction: the start does not move, the
    /// direction is kept exactly, and a degenerate line has no answer.
    ///
    /// flip: anchoring the far end (`end - v * k`) → fails at the shortening assertion (answers
    /// (22, 36)); dropping the `/ current` → fails there too.
    #[test]
    fn a_typed_length_moves_the_end_and_leaves_the_start_and_the_angle_alone() {
        let a = Point::new(10.0, 20.0);
        let b = Point::new(28.0, 44.0);
        assert_eq!((b - a).hypot(), 30.0, "the fixture is 30 long");

        // A third, not a half: halving lands on the midpoint from either end.
        let third = line_end_for_length(a, b, 10.0).expect("a line with direction");
        assert_eq!(
            third,
            Point::new(16.0, 28.0),
            "measured from the start, which does not move — anchoring the far end \
             would answer (22, 36)"
        );
        assert!(
            ((third - a).hypot() - 10.0).abs() < 1e-12,
            "and it is the length that was asked for: {third:?}"
        );

        let twice = line_end_for_length(a, b, 60.0).expect("a line with direction");
        assert_eq!(
            (twice.y - a.y).atan2(twice.x - a.x),
            (b.y - a.y).atan2(b.x - a.x),
            "the direction has to survive exactly, or every edit churns the file"
        );

        assert_eq!(line_end_for_length(a, b, 30.0), Some(b));

        let d = Point::new(1.0, 1.0);
        let out = line_end_for_length(Point::ZERO, d, 2.0f64.sqrt() * 3.0).expect("diagonal");
        assert!(
            (out.x - out.y).abs() < 1e-12,
            "a 45° line stays at 45°: {out:?}"
        );

        assert_eq!(line_end_for_length(a, a, 10.0), None);
        assert_eq!(line_end_for_length(a, b, 0.0), None);
        assert_eq!(line_end_for_length(a, b, f64::NAN), None);
    }

    /// Which size fields the card draws: a lone line draws `L` and neither `W` nor `H`, a rect
    /// draws `W` and `H`, and a degenerate line (end on its origin) draws none. Drives
    /// `inspector_single`, since the `size0` match lives in the caller.
    ///
    /// flip: `NodeKind::Line` added to `size0`'s derived-box arm → fails at the line assertion
    /// (`["W", "H", "L"]`); dropping the `> 1e-9` gate on `line_ends` → fails at the point
    /// assertion (`["L"]`).
    #[test]
    fn a_line_trades_w_and_h_for_one_l_and_a_point_gets_no_size_field_at_all() {
        use crate::app::MastikApp;

        /// The size-row prefixes (`W`, `H`, `L`) the single-layer panel paints for `kind`, top down.
        fn size_prefixes(kind: NodeKind) -> Vec<String> {
            let ctx = crate::theme::test_context();
            theme::install(&ctx);
            let mut app = MastikApp::headless(&ctx);
            let mut ids = mastik_core::IdSource::new(1);
            let root = ids.mint();
            let mut doc = mastik_core::Document::new(root);
            let id = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind,
                // Off the origin, so position bugs stay visible to later additions.
                transform: Some(Affine::translate((10.0, 20.0))),
                name: None,
            }]))
            .expect("the fixture node");
            app.session.adopt_document(doc, None);
            app.session.selection.set(vec![id]);

            let mut found = Vec::new();
            // Three passes: ids and sizes settle on the first two.
            for _ in 0..3 {
                let out = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(280.0, 2000.0),
                        )),
                        ..Default::default()
                    },
                    |ui| app.inspector_single(ui, id),
                );
                found = out
                    .shapes
                    .iter()
                    .filter_map(|c| match &c.shape {
                        egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                        _ => None,
                    })
                    // The Position card below has an `L` of its own, its left inset.
                    .take_while(|t| !t.eq_ignore_ascii_case("Position"))
                    .filter(|t| matches!(t.as_str(), "W" | "H" | "L"))
                    .collect();
            }
            found
        }

        // The control: the kind that keeps both dimensions.
        let rect = size_prefixes(NodeKind::Rect {
            size: Size::new(100.0, 40.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        });
        assert_eq!(
            rect,
            ["W", "H"],
            "every other kind keeps its two dimensions; without this the line cases \
             below pass against a card that draws no size row at all"
        );

        let line = size_prefixes(NodeKind::Line {
            end: Point::new(18.0, 24.0),
        });
        assert_eq!(
            line,
            ["L"],
            "a line trades W and H for one length (§15 D229), and gets exactly one \
             field rather than three"
        );

        let point = size_prefixes(NodeKind::Line { end: Point::ZERO });
        assert!(
            point.is_empty(),
            "a zero-length line has no direction to grow along, so the field is \
             withheld rather than offered at 0 over a write that cannot happen; \
             this card painted {point:?}"
        );
    }
}

// The origin row's tests live in `canvas/pivot.rs` (`origin_field_tests`, `origin_pill_tests`).

#[cfg(test)]
mod scale_row_tests {
    //! The Transform card's Scale field: which verb, which box.
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::{Affine, Size};

    /// A headless app holding `n` rects 100 wide, 200 apart, all selected, each with a 2pt stroke
    /// only if `stroke` is set (`world_bounds` includes the ink, which offsets every number).
    fn app_with_rects(ctx: &egui::Context, n: usize, stroke: bool) -> (MastikApp, Vec<NodeId>) {
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(1);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let made: Vec<NodeId> = (0..n)
            .map(|i| {
                let id = ids.mint();
                doc.apply(&Transaction(vec![Operation::CreateNode {
                    id,
                    parent: root,
                    index: i,
                    kind: NodeKind::Rect {
                        size: Size::new(100.0, 100.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: Some(Affine::translate((200.0 * i as f64, 0.0))),
                    name: None,
                }]))
                .expect("a rect");
                if stroke {
                    doc.apply(&Transaction(vec![Operation::SetStrokes {
                        id,
                        strokes: mastik_core::item::keyed_by_position([Stroke {
                            width: 2.0,
                            ..Default::default()
                        }]),
                    }]))
                    .expect("a stroke");
                }
                id
            })
            .collect();
        app.session.adopt_document(doc, None);
        app.session.selection.set(made.clone());
        (app, made)
    }

    fn stroke_width(app: &MastikApp, id: NodeId) -> f64 {
        app.session
            .doc
            .get(id)
            .and_then(|n| n.paint().strokes.first().map(|s| s.width))
            .expect("a stroke")
    }

    /// The rect's authored size, where a §5.6 resize writes; read instead of `world_bounds` where ink is in the way.
    fn authored(app: &MastikApp, id: NodeId) -> Size {
        match app.session.doc.get(id).map(|n| n.kind()) {
            Some(NodeKind::Rect { size, .. }) => *size,
            other => panic!("the fixture makes rects, not {other:?}"),
        }
    }

    /// The Scale field is the Scale tool's verb, not W and H's: it takes the stroke with it,
    /// where every W/H path passes `Resize::geometry` and leaves it.
    ///
    /// flip: `Resize::geometry(false, false)` as in the W field → box doubles, stroke stays at 2.
    #[test]
    fn scaling_takes_the_stroke_with_it_where_a_width_edit_does_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, true);
        let id = ids[0];
        assert_eq!(stroke_width(&app, id), 2.0, "the fixture's own stroke");
        assert_eq!(authored(&app, id).width, 100.0, "the fixture's own box");

        let tx = app.scale_tx(200.0).expect("a box to scale");
        app.session.try_commit(tx).expect("the scale to take");

        assert_eq!(
            authored(&app, id).width,
            200.0,
            "200% should double the box"
        );
        assert_eq!(
            stroke_width(&app, id),
            4.0,
            "and take the stroke with it — that is the whole difference from W"
        );
        // Everything scaled by one factor, so the inked box doubles too (202 under
        // `Resize::geometry`).
        assert_eq!(
            app.session.resolved.world_bounds(id).map(|b| b.width()),
            Some(204.0),
            "the picture doubles, ink and all: 102 was the fixture's inked width"
        );
    }

    /// Typing `50` one digit at a time compounds (5% then 50% of that is 2.5%): the scale
    /// transaction is relative to the box it is about to write, so a per-keystroke commit is
    /// wrong. The fix is asserted by `typing_a_value_leaves_exactly_one_step_in_the_history`.
    #[test]
    fn scaling_compounds_which_is_why_a_commit_per_keystroke_was_wrong() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);

        let (mut typed, ids) = app_with_rects(&ctx, 1, false);
        assert_eq!(
            authored(&typed, ids[0]).width,
            100.0,
            "the fixture's own box"
        );
        for pct in [5.0, 50.0] {
            let tx = typed.scale_tx(pct).expect("a box to scale");
            typed.session.try_commit(tx).expect("the scale to take");
        }

        let (mut once, ids2) = app_with_rects(&ctx, 1, false);
        let tx = once.scale_tx(50.0).expect("a box to scale");
        once.session.try_commit(tx).expect("the scale to take");

        assert_eq!(
            authored(&once, ids2[0]).width,
            50.0,
            "50% of 100 is the answer the field is asking for"
        );
        assert_eq!(
            authored(&typed, ids[0]).width,
            2.5,
            "and 50% of the 5% the previous keystroke left is what it got"
        );
    }

    /// The Scale field shares the angle row under every tool: the card is as tall with the
    /// Scale tool held as without.
    ///
    /// flip: `scale_field` drawn in a row of its own under the Scale tool → fails at "the Scale
    /// tool adds no row".
    #[test]
    fn the_scale_field_costs_the_card_no_row() {
        use mastik_core::kurbo::Affine;
        fn card_height(tool: crate::tools::Tool) -> f32 {
            let ctx = crate::theme::test_context();
            crate::theme::install(&ctx);
            let (mut app, ids) = app_with_rects(&ctx, 1, false);
            app.tool = tool;
            let id = ids[0];
            let world = app
                .session
                .resolved
                .world_transform(id)
                .unwrap_or(Affine::IDENTITY)
                .as_coeffs();
            let size0 = authored(&app, id);
            let mut h = 0.0;
            // Three passes: ids and sizes settle on the first two.
            for _ in 0..3 {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(280.0, 900.0),
                        )),
                        ..Default::default()
                    },
                    |ui| {
                        let before = ui.min_rect().height();
                        app.inspector_transform(ui, id, world, Some(size0));
                        h = ui.min_rect().height() - before;
                    },
                );
            }
            h
        }
        let (with, without) = (
            card_height(crate::tools::Tool::Scale),
            card_height(crate::tools::Tool::Select),
        );
        assert!(without > 0.0, "fixture: the card drawn");
        assert_eq!(with, without, "the Scale tool adds no row");
    }

    /// Rotation shows one decimal, and a click in and out of it writes nothing:
    /// egui sets the shown text back on focus loss, which must not round the
    /// stored angle to what is shown.
    ///
    /// flip: `ANGLE_DIGITS` at 2 → fails at "shown with one decimal". The no-write half
    /// has no flip of its own here: it holds on the field and valve's existing guards.
    #[test]
    fn a_rounded_angle_survives_a_click_in_and_out() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, false);
        let id = ids[0];
        let turn = Affine::rotate(37.48_f64.to_radians());
        app.session
            .commit(Transaction(vec![Operation::SetTransform {
                id,
                transform: turn,
            }]));
        let angle = |app: &MastikApp| {
            let w = app.session.resolved.world_transform(id).unwrap();
            build::Basis::of(w).orientation.angle.to_degrees()
        };
        let depth0 = app.session.history.undo_depth();
        let run = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let world = app
                .session
                .resolved
                .world_transform(id)
                .unwrap_or(Affine::IDENTITY)
                .as_coeffs();
            let size0 = authored(app, id);
            ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.inspector_transform(ui, id, world, Some(size0)),
            )
        };
        let mut out = run(&mut app, Vec::new());
        for _ in 0..2 {
            out = run(&mut app, Vec::new());
        }
        let mut shown = None;
        fn walk(s: &egui::Shape, shown: &mut Option<egui::Rect>) {
            match s {
                egui::Shape::Text(t) if t.galley.text() == "37.5" => {
                    *shown = Some(t.visual_bounding_rect())
                }
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, shown)),
                _ => {}
            }
        }
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut shown));
        let at = shown.expect("shown with one decimal").center();
        let click = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&mut app, vec![egui::Event::PointerMoved(at)]);
        run(&mut app, vec![click(at, true)]);
        run(&mut app, vec![click(at, false)]);
        run(&mut app, Vec::new());
        assert!(ctx.memory(|m| m.focused()).is_some(), "fixture: focused");
        let away = egui::pos2(5.0, 850.0);
        run(&mut app, vec![click(away, true)]);
        run(&mut app, vec![click(away, false)]);
        run(&mut app, Vec::new());
        assert!(
            (angle(&app) - 37.48).abs() < 1e-6,
            "the stored angle kept: {}",
            angle(&app)
        );
        assert_eq!(app.session.history.undo_depth(), depth0, "and no step");
    }
    /// A typed value lands when the field is clicked away from, not only on `Enter`: egui's
    /// write-back can arrive a frame after focus is lost, and the shared valve must not lose the
    /// number (a bare `egui::DragValue` does).
    #[test]
    fn a_typed_value_lands_when_the_field_is_clicked_away_from() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, false);
        app.tool = crate::tools::Tool::Scale;
        let depth0 = app.session.history.undo_depth();
        let mut at = egui::Pos2::ZERO;
        let run = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    got = Some(app.scale_field(ui, egui::vec2(120.0, 28.0), None).rect);
                },
            );
            got
        };
        for _ in 0..2 {
            at = run(&mut app, Vec::new()).expect("the field drawn").center();
        }
        let click = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(&mut app, vec![egui::Event::PointerMoved(at)]);
        run(&mut app, vec![click(at, true)]);
        run(&mut app, vec![click(at, false)]);
        run(&mut app, Vec::new());
        for ch in "50".chars() {
            run(&mut app, vec![egui::Event::Text(ch.to_string())]);
        }
        let away = egui::pos2(5.0, 850.0);
        run(&mut app, vec![click(away, true)]);
        run(&mut app, vec![click(away, false)]);
        run(&mut app, Vec::new());
        run(&mut app, Vec::new());

        assert_eq!(
            authored(&app, ids[0]).width,
            50.0,
            "the typed number landed without an Enter to confirm it"
        );
        assert_eq!(
            app.session.history.undo_depth() - depth0,
            1,
            "and clicking away is still one step, not one per keystroke"
        );
    }

    /// Drive the Scale field the way a hand does: focus it, type `text`, then press `finish`.
    /// Returns the rect's authored width afterwards.
    fn typed_into_the_field(text: &str, finish: egui::Key) -> f64 {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, false);
        app.tool = crate::tools::Tool::Scale;
        drive_field(&ctx, &mut app, text, finish);
        authored(&app, ids[0]).width
    }

    /// The driving half of `typed_into_the_field`, over an app the caller built.
    fn drive_field(ctx: &egui::Context, app: &mut MastikApp, text: &str, finish: egui::Key) {
        let mut at = egui::Pos2::ZERO;
        let run = |app: &mut MastikApp, events: Vec<egui::Event>, pos: Option<egui::Pos2>| {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    got = Some(app.scale_field(ui, egui::vec2(120.0, 28.0), None).rect);
                },
            );
            let _ = pos;
            got
        };

        for _ in 0..2 {
            at = run(app, Vec::new(), None)
                .expect("the field drawn")
                .center();
        }

        // A press and release puts a `DragValue` into text-edit mode; a drag would scrub it.
        let click = |pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        run(app, vec![egui::Event::PointerMoved(at)], None);
        run(app, vec![click(true)], None);
        run(app, vec![click(false)], None);
        run(app, Vec::new(), None);

        for ch in text.chars() {
            run(app, vec![egui::Event::Text(ch.to_string())], None);
        }
        run(
            app,
            vec![egui::Event::Key {
                key: finish,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            None,
        );
        run(app, Vec::new(), None);
    }

    /// A typed edit is one undo step, not one per keystroke: `edit_valve` must not commit on
    /// per-keystroke `changed()` nor on `lost_focus()`, which is true on two consecutive frames.
    /// Driven on the Scale field, but the valve under test is the shared one.
    #[test]
    fn typing_a_value_leaves_exactly_one_step_in_the_history() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, false);
        app.tool = crate::tools::Tool::Scale;
        let depth0 = app.session.history.undo_depth();

        drive_field(&ctx, &mut app, "50", egui::Key::Enter);

        assert_eq!(
            authored(&app, ids[0]).width,
            50.0,
            "the edit should have landed"
        );
        assert_eq!(
            app.session.history.undo_depth() - depth0,
            1,
            "one edit is one step: `5`, `50` and two frames of losing focus are \
             not four edits"
        );
        app.session.undo();
        assert_eq!(
            authored(&app, ids[0]).width,
            100.0,
            "and one undo puts it all the way back"
        );
    }

    /// Enter commits what was typed, once: the good path, and the control for the two below.
    #[test]
    fn typing_fifty_and_pressing_enter_halves_the_layer_exactly_once() {
        assert_eq!(
            typed_into_the_field("50", egui::Key::Enter),
            50.0,
            "50% of a 100pt rect is 50 — not 5, which is what a commit per \
             keystroke leaves"
        );
    }

    /// The field reads out a drag in flight: the previewed box against the committed one. Driven
    /// through a preview, the only state where they differ, over two rects so the box is a union.
    #[test]
    fn the_field_reads_out_a_scale_that_is_still_a_preview() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, _) = app_with_rects(&ctx, 2, false);
        assert_eq!(
            app.live_scale_pct(),
            Some(100.0),
            "with nothing previewed the two boxes are the same box"
        );

        let tx = app.scale_tx(200.0).expect("a box to scale");
        app.session.set_preview(&tx);
        assert_eq!(
            app.live_scale_pct(),
            Some(200.0),
            "a doubling in flight should read 200%, and nothing is committed yet"
        );
        assert_eq!(
            authored(&app, _ids_first(&app)).width,
            100.0,
            "…which is the point: the document has not moved"
        );
    }

    /// The first selected rect, for the assertion above.
    fn _ids_first(app: &MastikApp) -> NodeId {
        app.session.selection.ids()[0]
    }

    /// A cancelled frame spends the edit; it does not defer it. `edit_valve` must update its
    /// engagement latch before returning on `gesture_cancelled`, or the next frame commits the
    /// edit the cancel threw away.
    ///
    /// flip: the latch moved back below the `gesture_cancelled` guard → the layer is scaled on the second pass after the cancel.
    #[test]
    fn a_cancelled_edit_does_not_commit_on_the_next_frame() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 1, false);
        app.tool = crate::tools::Tool::Scale;
        let id = ids[0];

        let mut at = egui::Pos2::ZERO;
        let pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| got = Some(app.scale_field(ui, egui::vec2(120.0, 28.0), None).rect),
            );
            got
        };
        for _ in 0..2 {
            at = pass(&mut app, Vec::new()).expect("the row").center();
        }
        let click = |pressed: bool| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(&mut app, vec![egui::Event::PointerMoved(at)]);
        pass(&mut app, vec![click(true)]);
        pass(&mut app, vec![click(false)]);
        for ch in "50".chars() {
            pass(&mut app, vec![egui::Event::Text(ch.to_string())]);
        }
        assert_eq!(
            authored(&app, id).width,
            100.0,
            "typing previews and commits nothing"
        );

        // The cancelled pass must be the pass that loses focus (as `Escape` does), or there
        // is no transition for the next frame to inherit.
        app.gesture_cancelled = true;
        pass(
            &mut app,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        app.gesture_cancelled = false;
        for _ in 0..3 {
            pass(&mut app, Vec::new());
        }

        assert_eq!(
            authored(&app, id).width,
            100.0,
            "the cancelled edit must not land a frame later"
        );
    }

    /// Escape abandons the edit rather than committing it. This passes only because of
    /// `edit_valve`'s own `Escape` guard: egui's `DragValue` updates while being edited, so the
    /// valve sees the typed number on that frame. The guard looks redundant and is load-bearing.
    #[test]
    fn escaping_the_field_abandons_the_edit() {
        assert_eq!(
            typed_into_the_field("50", egui::Key::Escape),
            100.0,
            "Escape should leave the rect at 100 — it was reported committing the \
             scale invisibly, which was the valve firing twice rather than Escape \
             meaning commit"
        );
    }

    /// A named row (`MastikApp::transform_row`) keeps its widgets' ids when a row above it is not
    /// drawn, unlike the plain `ui.horizontal` it replaced.
    #[test]
    fn a_conditional_row_does_not_renumber_the_rows_below_it() {
        #[expect(clippy::disallowed_methods, reason = "a test's probe widget")]
        fn second_row_id(ctx: &egui::Context, keyed: bool, first_row_drawn: bool) -> egui::Id {
            let mut got = None;
            let _ = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(280.0, 900.0),
                    )),
                    ..Default::default()
                },
                |ui| {
                    let mut v = 0.0_f64;
                    if first_row_drawn {
                        if keyed {
                            MastikApp::transform_row(ui, "first", |ui| {
                                ui.label("x");
                            });
                        } else {
                            ui.horizontal(|ui| {
                                ui.label("x");
                            });
                        }
                    }
                    let resp = if keyed {
                        MastikApp::transform_row(ui, "second", |ui| {
                            ui.add(egui::DragValue::new(&mut v))
                        })
                    } else {
                        ui.horizontal(|ui| ui.add(egui::DragValue::new(&mut v)))
                            .inner
                    };
                    got = Some(resp.id);
                },
            );
            got.expect("the second row to hold a widget")
        }

        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        assert_eq!(
            second_row_id(&ctx, true, true),
            second_row_id(&ctx, true, false),
            "a row identified by name keeps its widgets' ids whether or not the \
             row above it was drawn"
        );
        assert_ne!(
            second_row_id(&ctx, false, true),
            second_row_id(&ctx, false, false),
            "and the positional version does not — this inequality is the bug, and \
             asserting it is what keeps the equality above meaningful"
        );
    }

    /// Scaling to 50% then 200% puts a set back where it started (sizes, positions and stroke widths).
    /// It does not pin the anchor (any consistently held point round trips);
    /// `a_selection_scales_about_its_union_and_the_gap_grows_too` does. Two rects, as one
    /// layer's union is its box.
    #[test]
    fn halving_then_doubling_puts_the_selection_back() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 2, true);
        let before: Vec<_> = ids
            .iter()
            .map(|id| {
                (
                    app.session.resolved.world_bounds(*id),
                    stroke_width(&app, *id),
                )
            })
            .collect();

        for pct in [50.0, 200.0] {
            let tx = app.scale_tx(pct).expect("a box to scale");
            app.session.try_commit(tx).expect("the scale to take");
        }

        let after: Vec<_> = ids
            .iter()
            .map(|id| {
                (
                    app.session.resolved.world_bounds(*id),
                    stroke_width(&app, *id),
                )
            })
            .collect();
        assert_eq!(
            after, before,
            "50% then 200% is a round trip: the held corner is the same corner both times"
        );
    }

    /// A set scales about its union (the box X/Y/W/H move), so the gaps go with it. Two rects,
    /// as with one layer every anchor lands in the same place.
    #[test]
    fn a_selection_scales_about_its_union_and_the_gap_grows_too() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let (mut app, ids) = app_with_rects(&ctx, 2, false);
        let left = app.session.resolved.world_bounds(ids[0]).expect("a box");
        let right = app.session.resolved.world_bounds(ids[1]).expect("a box");
        assert_eq!(
            (left.min_x(), right.min_x()),
            (0.0, 200.0),
            "the fixture should be two rects 200 apart"
        );

        let tx = app.scale_tx(200.0).expect("a box to scale");
        app.session.try_commit(tx).expect("the scale to take");

        assert_eq!(
            app.session
                .resolved
                .world_bounds(ids[0])
                .map(|b| (b.min_x(), b.width())),
            Some((0.0, 200.0)),
            "the held corner stays and the layer doubles"
        );
        assert_eq!(
            app.session.resolved.world_bounds(ids[1]).map(|b| b.min_x()),
            Some(400.0),
            "the second layer's distance from the anchor doubles as well — a set \
             scaling in place would leave it at 200"
        );
    }
}

/// What each of the multi-selection Transform card's fields means: the X and Y arms' direction
/// and all of `multi_angle_tx`.
#[cfg(test)]
mod multi_field_tests {
    use super::{MultiEdit, MultiField};
    use crate::app::MastikApp;
    use crate::theme;
    use eframe::egui;
    use mastik_core::build;
    use mastik_core::kurbo::{Affine, Rect, Size};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// Two 20×20 rects at (0, 0) and (80, 40) under the transforms given, both selected.
    fn two(ctx: &egui::Context, ta: Affine, tb: Affine) -> (MastikApp, NodeId, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x10C);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let square = |id, at: (f64, f64), t: Affine| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at) * t),
            name: None,
        };
        doc.apply(&Transaction(vec![
            square(a, (0.0, 0.0), ta),
            square(b, (80.0, 40.0), tb),
        ]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a, b]);
        (app, a, b)
    }

    /// The two members turned by `a_deg` and `b_deg` about their own origins.
    fn turned(ctx: &egui::Context, a_deg: f64, b_deg: f64) -> (MastikApp, NodeId, NodeId) {
        two(
            ctx,
            Affine::rotate(a_deg.to_radians()),
            Affine::rotate(b_deg.to_radians()),
        )
    }

    fn span(app: &MastikApp, a: NodeId, b: NodeId) -> Rect {
        let w = |id| app.session.resolved.world_bounds(id).expect("bounds");
        w(a).union(w(b))
    }

    /// The angle the card would show for one layer, in degrees.
    fn deg(app: &MastikApp, id: NodeId) -> f64 {
        let w = app.session.resolved.world_transform(id).expect("world");
        build::Basis::of(w).orientation.angle.to_degrees()
    }

    /// The lean the Skew field would show for one layer, in radians (the units of `edit::MAX_SKEW`).
    fn lean(app: &MastikApp, id: NodeId) -> f64 {
        let w = app.session.resolved.world_transform(id).expect("world");
        build::Basis::of(w).orientation.skew
    }

    /// X moves along x, Y along y, and neither resizes: `multi_transform_tx`'s arms pick the `Vec2` component.
    #[test]
    fn a_nudged_x_moves_the_union_sideways_and_a_nudged_y_moves_it_down() {
        let ctx = crate::theme::test_context();

        let (mut app, a, b) = turned(&ctx, 0.0, 0.0);
        let before = span(&app, a, b);
        assert_eq!(
            (
                before.min_x(),
                before.min_y(),
                before.width(),
                before.height()
            ),
            (0.0, 0.0, 100.0, 60.0),
            "the fixture"
        );
        let tx = app.multi_transform_tx(MultiField::X, MultiEdit::Nudge(25.0));
        app.session.commit(tx);
        let after = span(&app, a, b);
        assert_eq!(
            (after.min_x(), after.min_y()),
            (25.0, 0.0),
            "X moves along x, and only along x"
        );
        assert_eq!(
            (after.width(), after.height()),
            (100.0, 60.0),
            "and it is a move, not a resize"
        );

        let (mut app, a, b) = turned(&ctx, 0.0, 0.0);
        let tx = app.multi_transform_tx(MultiField::Y, MultiEdit::Nudge(25.0));
        app.session.commit(tx);
        let after = span(&app, a, b);
        assert_eq!(
            (after.min_x(), after.min_y()),
            (0.0, 25.0),
            "and Y along y, and only along y"
        );

        let (mut app, a, b) = turned(&ctx, 0.0, 0.0);
        let tx = app.multi_transform_tx(MultiField::X, MultiEdit::Absolute(-40.0));
        app.session.commit(tx);
        assert_eq!(
            span(&app, a, b).min_x(),
            -40.0,
            "an absolute X puts the union's left edge on the number"
        );
    }

    /// A nudge keeps the differences (0° and 40° become 5° and 45°); an absolute lands both at 30°.
    #[test]
    fn a_nudged_angle_keeps_the_differences_and_an_absolute_lands_them_together() {
        let ctx = crate::theme::test_context();

        let (mut app, a, b) = turned(&ctx, 0.0, 40.0);
        assert!(
            (deg(&app, a) - 0.0).abs() < 1e-9 && (deg(&app, b) - 40.0).abs() < 1e-9,
            "the fixture: {} and {}",
            deg(&app, a),
            deg(&app, b)
        );
        let tx = app.multi_transform_tx(MultiField::Rotation, MultiEdit::Nudge(5.0));
        app.session.commit(tx);
        assert!(
            (deg(&app, a) - 5.0).abs() < 1e-6,
            "the layer at 0° goes to 5°, at {}",
            deg(&app, a)
        );
        assert!(
            (deg(&app, b) - 45.0).abs() < 1e-6,
            "and the one at 40° to 45° — the arrangement survives, at {}",
            deg(&app, b)
        );

        let (mut app, a, b) = turned(&ctx, 0.0, 40.0);
        let tx = app.multi_transform_tx(MultiField::Rotation, MultiEdit::Absolute(30.0));
        app.session.commit(tx);
        assert!(
            (deg(&app, a) - 30.0).abs() < 1e-6 && (deg(&app, b) - 30.0).abs() < 1e-6,
            "an absolute brings a mixed set into line, at {} and {}",
            deg(&app, a),
            deg(&app, b)
        );
    }

    /// A rotation carries each layer's scale rather than rebuilding it: a 20 × 20 rect scaled to
    /// 40 × 60 and turned a quarter turn measures 60 × 40, not 20 × 20.
    #[test]
    fn a_rotation_nudge_carries_each_layers_scale_rather_than_rebuilding_it() {
        let ctx = crate::theme::test_context();
        let (mut app, a, _b) = two(
            &ctx,
            Affine::scale_non_uniform(2.0, 3.0),
            Affine::scale_non_uniform(2.0, 3.0),
        );
        let size = |app: &MastikApp, id| {
            let r = app.session.resolved.world_bounds(id).expect("bounds");
            (
                (r.width() * 1e6).round() / 1e6,
                (r.height() * 1e6).round() / 1e6,
            )
        };
        assert_eq!(size(&app, a), (40.0, 60.0), "the fixture");

        let tx = app.multi_transform_tx(MultiField::Rotation, MultiEdit::Nudge(90.0));
        app.session.commit(tx);
        assert_eq!(
            size(&app, a),
            (60.0, 40.0),
            "a quarter turn swaps the box and keeps the scale"
        );
        let split = build::Basis::of(app.session.resolved.world_transform(a).expect("world"));
        assert!(
            (split.scale.x - 2.0).abs() < 1e-9 && (split.scale.y - 3.0).abs() < 1e-9,
            "and the scale is carried, not recomputed: {:?}",
            split.scale
        );
    }

    /// The Skew field stops at `edit::MAX_SKEW`, short of the vertical where the matrix has no
    /// inverse; unclamped, 200° would silently lean 20° (`tan` has period π).
    #[test]
    fn a_skew_past_the_limit_stops_at_max_skew() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = turned(&ctx, 0.0, 0.0);
        let tx = app.multi_transform_tx(MultiField::Skew, MultiEdit::Absolute(200.0));
        app.session.commit(tx);
        for id in [a, b] {
            assert!(
                (lean(&app, id) - mastik_core::edit::MAX_SKEW).abs() < 1e-6,
                "clamped to MAX_SKEW ({}), got {}",
                mastik_core::edit::MAX_SKEW,
                lean(&app, id)
            );
        }

        let (mut app, a, _b) = turned(&ctx, 0.0, 0.0);
        let tx = app.multi_transform_tx(MultiField::Skew, MultiEdit::Absolute(-200.0));
        app.session.commit(tx);
        assert!(
            (lean(&app, a) + mastik_core::edit::MAX_SKEW).abs() < 1e-6,
            "and −200° clamps to −MAX_SKEW, got {}",
            lean(&app, a)
        );
    }

    /// `shared_angle` calls a set `Mixed` only past `EPS` (about 0.05°): bracketed at 0.04° and 0.06°.
    #[test]
    fn a_shared_angle_reports_mixed_only_past_what_the_field_can_show() {
        let ctx = crate::theme::test_context();

        let (app, _a, _b) = turned(&ctx, 0.0, 0.04);
        assert!(
            app.shared_angle(MultiField::Rotation).is_some(),
            "0.04° apart is inside the window and shows a number"
        );

        let (app, _a, _b) = turned(&ctx, 0.0, 0.06);
        assert!(
            app.shared_angle(MultiField::Rotation).is_none(),
            "0.06° apart is outside it and shows Mixed"
        );

        let (app, _a, _b) = turned(&ctx, 0.0, 0.06);
        assert!(
            app.shared_angle(MultiField::Skew).is_some(),
            "two turned layers still agree about their lean, which is zero for both"
        );
    }

    /// A member whose basis cannot be split is skipped, not flattened: `multi_angle_tx` rebuilds
    /// from `Basis::of`, which would flatten a rank-1 layer even on a zero nudge.
    #[test]
    fn a_member_with_no_exact_basis_is_skipped_rather_than_flattened() {
        let ctx = crate::theme::test_context();
        let rank_one = Affine::new([1.0, 2.0, 2.0, 4.0, 0.0, 0.0]);
        assert_eq!(rank_one.determinant(), 0.0, "the fixture is singular");

        let (mut app, a, b) = two(&ctx, rank_one, Affine::rotate(0.4));
        let stored = |app: &MastikApp, id| {
            app.session
                .doc
                .get(id)
                .expect("node")
                .transform()
                .as_coeffs()
        };
        let (a_before, b_before) = (stored(&app, a), stored(&app, b));

        let tx = app.multi_transform_tx(MultiField::Rotation, MultiEdit::Nudge(0.0));
        app.session.commit(tx);
        assert_eq!(
            stored(&app, a),
            a_before,
            "the rank-1 member is left exactly where it was"
        );
        // A zero nudge on a rotated layer round-trips through `Basis::of` one ulp off, which is not this test's subject.
        for (got, want) in stored(&app, b).iter().zip(b_before.iter()) {
            assert!(
                (got - want).abs() < 1e-9,
                "its ordinary sibling stays put too, this nudge being zero: \
                 {:?} against {:?}",
                stored(&app, b),
                b_before
            );
        }

        let tx = app.multi_transform_tx(MultiField::Rotation, MultiEdit::Nudge(15.0));
        app.session.commit(tx);
        assert_eq!(
            stored(&app, a),
            a_before,
            "a turn it cannot represent leaves it alone rather than collapsing it"
        );
        assert_ne!(
            stored(&app, b),
            b_before,
            "and the rest of the selection still turns — a refused member must not \
             refuse the gesture"
        );
    }
}

#[cfg(test)]
mod quarters_row_tests {
    //! The Transform card's five-button row, driven on the real `quarters_row`.
    use super::*;
    use crate::app::MastikApp;

    /// The card width the real panel lays a Transform row out in.
    const CARD: f32 = 222.0;

    /// The five button faces of one `quarters_row`, left to right, after two passes.
    fn buttons(scope: TurnScope) -> Vec<egui::Rect> {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut out = None;
        for _ in 0..2 {
            out = Some(ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(CARD);
                ui.set_min_width(CARD);
                MastikApp::quarters_row(&mut app, ui, scope);
            }));
        }
        let mut rects: Vec<egui::Rect> = out
            .expect("two passes ran")
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if r.fill == crate::theme::color::field() => Some(r.rect),
                _ => None,
            })
            .collect();
        rects.sort_by(|a, b| a.min.x.total_cmp(&b.min.x));
        rects
    }

    /// The five buttons split the card evenly and fill it.
    ///
    /// flip: divisor `5.0` → `4.0` → fails at the fill assertion only; the evenness loop catches a button of a different width.
    #[test]
    fn the_five_buttons_split_the_card_evenly_and_fill_it() {
        let bs = buttons(TurnScope::Selection);
        assert_eq!(bs.len(), 5, "five buttons: {bs:?}");
        for b in &bs {
            assert_eq!(b.width(), bs[0].width(), "uneven: {bs:?}");
            assert_eq!(b.height(), 28.0, "{b:?} is not 28 tall");
        }
        assert!(
            // egui rounds each face to a sixteenth of a point; five of them overshoot by one.
            (bs[4].max.x - bs[0].min.x - CARD).abs() < 0.1,
            "the row does not fill the card: {:?}..{:?} of {CARD}",
            bs[0].min.x,
            bs[4].max.x
        );
    }

    /// Both scopes lay the row out identically.
    ///
    /// flip: giving `TurnScope::Node` its own `/ 6.0` split inside `quarters_row` → fails here, not above.
    #[test]
    fn both_scopes_lay_the_row_out_identically() {
        // Any id: the scope's id reaches `rotate_quarter` on a click, not the layout.
        let one = buttons(TurnScope::Node(mastik_core::IdSource::new(1).mint()));
        let many = buttons(TurnScope::Selection);
        assert_eq!(one.len(), 5, "one layer: {one:?}");
        assert_eq!(many.len(), 5, "a selection: {many:?}");
        for (a, b) in one.iter().zip(&many) {
            assert!(
                (a.width() - b.width()).abs() < 0.01 && (a.min.x - b.min.x).abs() < 0.01,
                "the two cards' rows disagree: {a:?} vs {b:?}"
            );
        }
    }
}

#[cfg(test)]
mod multi_xy_flex_tests {
    //! The multi-selection Transform card's X and Y over flex items.
    use super::*;

    /// X and Y do nothing to a selection mixing an in-flow item with a free rect (no move, no undo step).
    ///
    /// flip: `inspector_multi_transform`'s `ui::disable_unless(ui, laid_out.is_none(), …)` made `true` → fails at "nothing moved";
    /// `laid_out_xy` answering `None` → fails there too.
    #[test]
    fn x_and_y_are_inert_over_a_selection_with_an_in_flow_item() {
        use mastik_core::container::{AlignItems, Display, Flex};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = mastik_core::IdSource::new(0xAF);
        let root = ids.mint();
        let (row, a, b) = (ids.mint(), ids.mint(), ids.mint());
        let rect = |id, parent, index, w, at: (f64, f64)| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Rect {
                size: Size::new(w, 30.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: None,
        };
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: row,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 200.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            rect(a, row, 0, 40.0, (0.0, 0.0)),
            rect(b, root, 1, 60.0, (500.0, 300.0)),
            Operation::SetDisplay {
                id: row,
                display: Some(Display::Flex(Flex {
                    column_gap: 10.0,
                    padding: [30.0, 20.0, 30.0, 20.0],
                    align_items: AlignItems::Start,
                    ..Default::default()
                })),
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a, b]);
        let before = (
            app.session.doc.get(a).unwrap().transform(),
            app.session.doc.get(b).unwrap().transform(),
        );
        let depth = app.session.history.undo_depth();

        let mut time = 0.0;
        let mut frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            time += 0.1;
            ctx.run_ui(
                egui::RawInput {
                    time: Some(time),
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1200.0, 900.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    ui.set_max_width(284.0);
                    app.inspector_multi_transform(ui);
                },
            )
        };
        let mut out = frame(&mut app, Vec::new());
        for _ in 0..2 {
            out = frame(&mut app, Vec::new());
        }
        let from = out
            .shapes
            .iter()
            .find_map(|cs| match &cs.shape {
                egui::epaint::Shape::Text(t) if t.galley.text() == "20" => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .expect("X reads 20");
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut app,
            vec![egui::Event::PointerMoved(from), button(from, true)],
        );
        for step in 1..=4 {
            let at = from + egui::vec2(20.0 * step as f32, 0.0);
            frame(&mut app, vec![egui::Event::PointerMoved(at)]);
        }
        let at = from + egui::vec2(80.0, 0.0);
        frame(&mut app, vec![button(at, false)]);
        for _ in 0..3 {
            frame(&mut app, Vec::new());
        }
        assert_eq!(
            (
                app.session.doc.get(a).unwrap().transform(),
                app.session.doc.get(b).unwrap().transform(),
            ),
            before,
            "nothing moved"
        );
        assert_eq!(app.session.history.undo_depth(), depth, "and no step");
    }

    /// The X/Y tooltip promises a reorder only where a drag makes one: `drags_as_a_block` decides and
    /// `laid_out_xy` words it (asserted directly: a tooltip's text never reaches a headless frame).
    ///
    /// flip: dropping the same-container clause → fails at "items of two rows"; the in-flow clause → fails only at "two free rects";
    /// `laid_out_xy` asking the opposite of `drags_as_a_block` → fails at "one row's items are told to drag".
    #[test]
    fn only_one_containers_items_are_told_to_drag_to_reorder() {
        use mastik_core::container::{Display, Flex};
        let mut ids = mastik_core::IdSource::new(0xAE);
        let root = ids.mint();
        let (row1, row2, a1, a2, b1, free, free2) = (
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
            ids.mint(),
        );
        let node = |id, parent, index, kind| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: None,
        };
        let rect = || NodeKind::Rect {
            size: Size::new(20.0, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let frame = || NodeKind::Artboard {
            size: Size::new(200.0, 100.0),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        let flex = |id| Operation::SetDisplay {
            id,
            display: Some(Display::Flex(Flex::default())),
        };
        let mut doc = mastik_core::Document::new(root);
        doc.apply(&Transaction(vec![
            node(row1, root, 0, frame()),
            node(row2, root, 1, frame()),
            node(free, root, 2, rect()),
            node(free2, root, 3, rect()),
            node(a1, row1, 0, rect()),
            node(a2, row1, 1, rect()),
            node(b1, row2, 0, rect()),
            flex(row1),
            flex(row2),
        ]))
        .unwrap();
        assert!(drags_as_a_block(&doc, &[a1, a2]), "one row's items");
        assert!(drags_as_a_block(&doc, &[a1]), "one item");
        assert!(
            !drags_as_a_block(&doc, &[a1, free]),
            "an item and a free rect"
        );
        assert!(!drags_as_a_block(&doc, &[a1, b1]), "items of two rows");
        assert!(
            !drags_as_a_block(&doc, &[free, free2]),
            "two free rects, one parent and no layout"
        );
        assert!(!drags_as_a_block(&doc, &[]), "nothing");

        // What the card says, through the function it calls for its gate and hover.
        let said = |m: &[NodeId]| laid_out_xy(&doc, m);
        assert_eq!(
            said(&[a1, a2]).as_deref(),
            Some(
                "2 of these are placed by a container's layout — drag them on the canvas to reorder"
            ),
            "one row's items are told to drag"
        );
        assert_eq!(
            said(&[a1, free]).as_deref(),
            Some(
                "1 of these is placed by a container's layout — select a container's items on \
                 their own to reorder them by dragging"
            ),
            "a mixed selection is not"
        );
        assert_eq!(said(&[free, free2]), None, "no laid member: X and Y are on");
    }
}
