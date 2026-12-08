//! The Appearance card, for one layer and for several: opacity, the blend-mode
//! menu in its header, corner radius and smoothing, an ellipse's arc, an open
//! shape's turns or sweep, a polygon's or star's vertices, and its override marks.

use super::*;

impl MastikApp {
    /// Opacity, and corner radius when the selection holds any frame, rect,
    /// polygon or star.
    ///
    /// Both are absolute. Opacity reaches only the outermost members, since it
    /// composes down the tree (`build::set_opacity_all`); radius every such shape
    /// in scope. Paths stay out: their radius is per anchor.
    pub(super) fn inspector_multi_appearance(&mut self, ui: &mut egui::Ui) {
        let ids = self.session.selection.ids().to_vec();
        let opacity = self.shared_opacity_shown();
        let radius = self.shared_radius_shown();
        let has_corners = mastik_core::build::any_cornered_in(&self.session.doc, &ids);
        let (opacity_mark, radius_mark) = self.multi_appearance_marks(&ids, has_corners);
        self.multi_appearance_card(
            ui,
            &ids,
            opacity,
            radius,
            has_corners,
            opacity_mark,
            radius_mark,
        );
    }

    /// The several-layer Appearance card's override marks: opacity over `ids`,
    /// the radius over every shape in their subtree it writes, each its binding's
    /// first.
    pub(super) fn multi_appearance_marks(
        &self,
        ids: &[NodeId],
        has_corners: bool,
    ) -> (Option<Mark>, Option<Mark>) {
        let table = self.session.doc.variables();
        let say_vars = |v: &[Option<mastik_core::VarId>]| match v {
            [first, rest @ ..] if rest.iter().all(|x| x == first) => match first {
                Some(var) => table
                    .get(*var)
                    .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
                None => "unbound".to_owned(),
            },
            _ => "per corner".to_owned(),
        };
        // The binding is compared first, since a copy can differ by the binding alone.
        let opacity_mark = Mark::and(
            self.sub_mark(
                ids,
                |op| match op {
                    Operation::SetOpacityVar { var, .. } => Some(*var),
                    _ => None,
                },
                |n| Some(n.opacity_var()),
                |v| *v,
                |c, v| *c = v,
                |id, var| Operation::SetOpacityVar { id, var },
                |v| say_vars(std::slice::from_ref(v)),
            ),
            self.sub_mark(
                ids,
                |op| match op {
                    Operation::SetOpacity { opacity, .. } => Some(*opacity),
                    _ => None,
                },
                |n| Some(n.opacity()),
                |v| *v,
                |c, v| *c = v,
                |id, opacity| Operation::SetOpacity { id, opacity },
                |v| {
                    format!(
                        "{}%",
                        super::super::overrides::mark_num(f64::from(*v) * 100.0)
                    )
                },
            ),
        );
        // Every shape the field writes, compared on all four radii.
        let rects: Vec<NodeId> = match has_corners {
            true => mastik_core::build::subtree_nodes(&self.session.doc, ids)
                .into_iter()
                .filter(|id| {
                    self.session
                        .doc
                        .get(*id)
                        .is_some_and(|n| n.kind().corner_radii().is_some())
                })
                .collect(),
            false => Vec::new(),
        };
        // The corners' binding first.
        let radius_mark = Mark::and(
            self.sub_mark(
                &rects,
                |op| match op {
                    Operation::SetCornerVars { vars, .. } => Some(*vars),
                    _ => None,
                },
                |n| Some(n.corner_vars()),
                |v| *v,
                |c, v| *c = v,
                |id, vars| Operation::SetCornerVars { id, vars },
                |v| say_vars(&v[..]),
            ),
            self.sub_mark(
                &rects,
                |op| match op {
                    Operation::SetGeometry {
                        geometry: GeometryPatch::CornerRadii(r),
                        ..
                    } => Some(*r),
                    Operation::SetGeometry {
                        geometry: GeometryPatch::CornerRadius(r),
                        ..
                    } => Some(mastik_core::kurbo::RoundedRectRadii::from_single_radius(*r)),
                    _ => None,
                },
                |n| n.kind().corner_radii(),
                |r| *r,
                |c, v| *c = v,
                |id, r| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::CornerRadii(r),
                },
                |r| {
                    uniform(*r).map_or_else(
                        || "per corner".to_owned(),
                        super::super::overrides::mark_num,
                    )
                },
            ),
        );
        (opacity_mark, radius_mark)
    }

    /// The several-layer Appearance card, drawn with its marks.
    #[allow(clippy::too_many_arguments)]
    fn multi_appearance_card(
        &mut self,
        ui: &mut egui::Ui,
        ids: &[NodeId],
        opacity: Option<f32>,
        radius: Option<f64>,
        has_corners: bool,
        opacity_mark: Option<Mark>,
        radius_mark: Option<Mark>,
    ) {
        self.appearance_panel(ui, ids, |app, ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                // The single-layer panel's arithmetic, so fields do not shift.
                let button_space = if has_corners {
                    2.0 * (ui::CONTROL_H + ui::CARD_COL_GAP)
                } else {
                    0.0
                };
                let fields = if has_corners { 2.0 } else { 1.0 };
                let fw = (ui.available_width() - button_space - ui::CARD_COL_GAP * (fields - 1.0))
                    / fields;
                let mixed = opacity.is_none();
                let mut pct = f64::from(opacity.unwrap_or(1.0)) * 100.0;
                let (ro, hit) = ui::value_field_marked(
                    ui,
                    egui::vec2(fw, ui::CONTROL_H),
                    Prefix::Icon(icon::CHECKERBOARD),
                    opacity_mark.as_ref().map(Mark::field),
                    &mut pct,
                    Scrub::whole(0.5).range(0.0..=100.0),
                    |d| {
                        d.custom_formatter(move |v, _| {
                            if mixed {
                                "Mixed".to_string()
                            } else {
                                format!("{v:.0}%")
                            }
                        })
                    },
                );
                let ro =
                    tip_unless_marked(ro, &opacity_mark, "Opacity of every layer in the selection");
                app.reset_marked(hit, &opacity_mark);
                if ui::interacting(&ro) {
                    let doc = &app.session.doc;
                    let to = (pct / 100.0).clamp(0.0, 1.0) as f32;
                    let set = mastik_core::build::set_opacity_all(doc, ids, to);
                    // Each bound layer the write changes is detached in the edit itself.
                    let mut ops: Vec<Operation> = set
                        .0
                        .iter()
                        .filter_map(|op| match op {
                            Operation::SetOpacity { id, .. } => Some(*id),
                            _ => None,
                        })
                        .flat_map(|id| mastik_core::build::detach_opacity_ops(doc, id))
                        .collect();
                    ops.extend(set.0);
                    app.named_valve("Opacity", icon::CHECKERBOARD, &ro, Transaction(ops));
                }
                if !has_corners {
                    return;
                }
                let mixed = radius.is_none();
                let mut r = radius.unwrap_or(0.0);
                let (rr, hit) = ui::value_field_marked(
                    ui,
                    egui::vec2(fw, ui::CONTROL_H),
                    Prefix::Icon(icon::CORNERS_OUT),
                    radius_mark.as_ref().map(Mark::field),
                    &mut r,
                    Scrub::whole(0.5).range(0.0..=f64::MAX),
                    |d| {
                        d.custom_formatter(move |v, _| {
                            if mixed {
                                "Mixed".to_string()
                            } else {
                                // Two decimals: half-unit radii are common.
                                crate::ui::number(2)(v, 0..=0)
                            }
                        })
                    },
                );
                // A marked field's tip names the main's radius instead.
                let rr = tip_unless_marked(
                    rr,
                    &radius_mark,
                    "Corner radius of every shape in the selection",
                );
                app.reset_marked(hit, &radius_mark);
                if ui::interacting(&rr) {
                    let tx = mastik_core::build::set_corner_radius_all(
                        &app.session.doc,
                        ids,
                        r.max(0.0),
                    );
                    app.named_valve("Corner radius", icon::CORNERS_OUT, &rr, tx);
                }
                // Present and inert: the disclosures are keyed by node, and a
                // vanishing button would move the fields.
                ui::field_button(
                    ui,
                    icon::CORNERS_SEPARATE,
                    ui::CONTROL_H,
                    ui::FieldButton::Disabled,
                )
                .on_hover_text("One rectangle at a time: each corner is set on its own layer");
                ui::field_button(ui, icon::SQUIRCLE, ui::CONTROL_H, ui::FieldButton::Disabled)
                    .on_hover_text("One rectangle at a time: smoothing is set on its own layer");
            });
        });
    }
    /// The opacity every outermost member shares, read through any live edit,
    /// within `build::OPACITY_AGREEMENT`.
    pub(super) fn shared_opacity_shown(&self) -> Option<f32> {
        let mut shared: Option<f32> = None;
        for id in build::outermost(&self.session.doc, self.session.selection.ids()) {
            let o = self.session.display_node(id)?.opacity();
            match shared {
                None => shared = Some(o),
                Some(s) if (s - o).abs() < build::OPACITY_AGREEMENT => {}
                Some(_) => return None,
            }
        }
        shared
    }
    /// The uniform corner radius every frame, rect, polygon and star in scope
    /// shares, read through any live edit, within `build::RADIUS_AGREEMENT`.
    /// `None` when they differ, one is unevenly rounded, or there is none.
    pub(super) fn shared_radius_shown(&self) -> Option<f64> {
        let mut shared: Option<f64> = None;
        for id in mastik_core::build::subtree_nodes(&self.session.doc, self.session.selection.ids())
        {
            let Some(node) = self.session.display_node(id) else {
                continue;
            };
            let Some(corner_radii) = node.kind().corner_radii() else {
                continue;
            };
            // As drawn, a bound corner's 0 literal aside.
            let drawn = self
                .session
                .doc
                .resolve_corners(id, corner_radii)
                .unwrap_or(corner_radii);
            let r = uniform(drawn)?;
            match shared {
                None => shared = Some(r),
                Some(s) if (s - r).abs() < build::RADIUS_AGREEMENT => {}
                Some(_) => return None,
            }
        }
        shared
    }
    /// The Appearance card's override marks for `id`: opacity, the
    /// radius — the single field over all four corners, and each corner's own —
    /// the vertex count and ratio, and *Clip content*.
    pub(in crate::panels) fn appearance_marks(&self, id: NodeId) -> AppearanceMarks {
        use super::super::overrides::mark_num;
        let s = &[id];
        // A polygon's or star's reset writes its one radius.
        let radii_of = |op: &Operation| match op {
            Operation::SetGeometry {
                geometry: GeometryPatch::CornerRadii(r),
                ..
            } => Some(*r),
            Operation::SetGeometry {
                geometry: GeometryPatch::CornerRadius(r),
                ..
            } => Some(RoundedRectRadii::from_single_radius(*r)),
            _ => None,
        };
        let my_radii = |n: &mastik_core::Node| n.kind().corner_radii();
        let write_radii = |id, r| Operation::SetGeometry {
            id,
            geometry: GeometryPatch::CornerRadii(r),
        };
        let vars_of = |op: &Operation| match op {
            Operation::SetCornerVars { vars, .. } => Some(*vars),
            _ => None,
        };
        let my_vars = |n: &mastik_core::Node| Some(n.corner_vars());
        let write_vars = |id, vars| Operation::SetCornerVars { id, vars };
        // The tip names the variable shared, *per corner* where they differ, *unbound* if none.
        let table = self.session.doc.variables();
        let say_vars = |v: &[Option<mastik_core::VarId>]| match v {
            [first, rest @ ..] if rest.iter().all(|x| x == first) => match first {
                Some(var) => table
                    .get(*var)
                    .map_or_else(|| "a variable".to_owned(), |x| x.name.clone()),
                None => "unbound".to_owned(),
            },
            _ => "per corner".to_owned(),
        };
        let patch = |want: fn(&GeometryPatch) -> Option<f64>| {
            move |op: &Operation| match op {
                Operation::SetGeometry { geometry, .. } => want(geometry),
                _ => None,
            }
        };
        let sides = patch(|g| match g {
            GeometryPatch::Sides(n) => Some(f64::from(*n)),
            _ => None,
        });
        let ratio = patch(|g| match g {
            GeometryPatch::InnerRatio(r) => Some(*r),
            _ => None,
        });
        let my_sides = |n: &mastik_core::Node| match n.kind() {
            NodeKind::Polygon { sides, .. } => Some(f64::from(*sides)),
            NodeKind::Star { points, .. } => Some(f64::from(*points)),
            _ => None,
        };
        let my_ratio = |n: &mastik_core::Node| match n.kind() {
            NodeKind::Star { inner_ratio, .. } => Some(*inner_ratio),
            _ => None,
        };
        let smoothing = patch(|g| match g {
            GeometryPatch::CornerSmoothing(s) => Some(*s),
            _ => None,
        });
        let my_smoothing = |n: &mastik_core::Node| n.kind().corner_smoothing();
        let arc_of = |op: &Operation| match op {
            Operation::SetGeometry {
                geometry: GeometryPatch::Arc(a),
                ..
            } => Some(*a),
            _ => None,
        };
        let my_arc = |n: &mastik_core::Node| match n.kind() {
            NodeKind::Ellipse { arc, .. } => Some(*arc),
            _ => None,
        };
        let write_arc = |id, arc| Operation::SetGeometry {
            id,
            geometry: GeometryPatch::Arc(arc),
        };
        AppearanceMarks {
            // The binding first: a bound literal is 0, so a copy can differ by it alone.
            opacity: Mark::and(
                self.sub_mark(
                    s,
                    |op| match op {
                        Operation::SetOpacityVar { var, .. } => Some(*var),
                        _ => None,
                    },
                    |n| Some(n.opacity_var()),
                    |v| *v,
                    |c, v| *c = v,
                    |id, var| Operation::SetOpacityVar { id, var },
                    |v| say_vars(std::slice::from_ref(v)),
                ),
                self.sub_mark(
                    s,
                    |op| match op {
                        Operation::SetOpacity { opacity, .. } => Some(*opacity),
                        _ => None,
                    },
                    |n| Some(n.opacity()),
                    |v| *v,
                    |c, v| *c = v,
                    |id, opacity| Operation::SetOpacity { id, opacity },
                    |v| format!("{}%", mark_num(f64::from(*v) * 100.0)),
                ),
            ),
            radius: Mark::and(
                self.sub_mark(
                    s,
                    vars_of,
                    my_vars,
                    |v| *v,
                    |c, v| *c = v,
                    write_vars,
                    |v| say_vars(&v[..]),
                ),
                self.sub_mark(
                    s,
                    radii_of,
                    my_radii,
                    |r| *r,
                    |c, v| *c = v,
                    write_radii,
                    |r| uniform(*r).map_or_else(|| "per corner".to_owned(), mark_num),
                ),
            ),
            corners: Corner::ALL.map(|c| {
                let k = c.var_slot();
                Mark::and(
                    self.sub_mark(
                        s,
                        vars_of,
                        my_vars,
                        |v| v[k],
                        |v, x| v[k] = x,
                        write_vars,
                        |x| say_vars(std::slice::from_ref(x)),
                    ),
                    self.sub_mark(
                        s,
                        radii_of,
                        my_radii,
                        |r| c.get(r),
                        |r, v| c.set(r, v),
                        write_radii,
                        |v| mark_num(*v),
                    ),
                )
            }),
            count: self.sub_mark(
                s,
                sides,
                my_sides,
                |v| *v,
                |c, v| *c = v,
                |id, n| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::Sides(n as u32),
                },
                |v| mark_num(*v),
            ),
            ratio: self.sub_mark(
                s,
                ratio,
                my_ratio,
                |v| *v,
                |c, v| *c = v,
                |id, r| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::InnerRatio(r),
                },
                |v| format!("{}%", mark_num(*v * 100.0)),
            ),
            turns: self.sub_mark(
                s,
                patch(|g| match g {
                    GeometryPatch::Turns(t) => Some(*t),
                    _ => None,
                }),
                |n| match n.kind() {
                    NodeKind::Spiral { turns, .. } => Some(*turns),
                    _ => None,
                },
                |v| *v,
                |c, v| *c = v,
                |id, t| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::Turns(t),
                },
                |v| mark_num(*v),
            ),
            sweep: self.sub_mark(
                s,
                patch(|g| match g {
                    GeometryPatch::Sweep(t) => Some(*t),
                    _ => None,
                }),
                |n| match n.kind() {
                    NodeKind::Arc { sweep, .. } => Some(*sweep),
                    _ => None,
                },
                |v| *v,
                |c, v| *c = v,
                |id, t| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::Sweep(t),
                },
                |v| format!("{}°", mark_num(*v)),
            ),
            arc: [
                self.sub_mark(
                    s,
                    arc_of,
                    my_arc,
                    |a| a.start,
                    |a, v| a.start = v,
                    write_arc,
                    |v| format!("{}°", mark_num(*v)),
                ),
                self.sub_mark(
                    s,
                    arc_of,
                    my_arc,
                    |a| a.sweep,
                    |a, v| a.sweep = v,
                    write_arc,
                    |v| format!("{}°", mark_num(*v)),
                ),
                self.sub_mark(
                    s,
                    arc_of,
                    my_arc,
                    |a| a.ratio,
                    |a, v| a.ratio = v,
                    write_arc,
                    |v| format!("{}%", mark_num(*v * 100.0)),
                ),
            ],
            smoothing: self.sub_mark(
                s,
                smoothing,
                my_smoothing,
                |v| *v,
                |c, v| *c = v,
                |id, v| Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::CornerSmoothing(v),
                },
                |v| format!("{}%", mark_num(*v * 100.0)),
            ),
            clip: self.sub_mark(
                s,
                |op| match op {
                    Operation::SetClip { clip, .. } => Some(*clip),
                    _ => None,
                },
                |n| Some(n.clip()),
                |v| *v,
                |c, v| *c = v,
                |id, clip| Operation::SetClip { id, clip },
                |v| if *v { "on" } else { "off" }.to_owned(),
            ),
            // The switch reads "shown", the flag "hidden": the mark says the switch's.
            fill_in_export: self.sub_mark(
                s,
                |op| match op {
                    Operation::SetFillHiddenInExport { hidden, .. } => Some(*hidden),
                    _ => None,
                },
                |n| Some(n.fill_hidden_in_export()),
                |v| *v,
                |c, v| *c = v,
                |id, hidden| Operation::SetFillHiddenInExport { id, hidden },
                |v| if *v { "off" } else { "on" }.to_owned(),
            ),
        }
    }

    /// The override the field keying `property` on `id` carries, as its tip and
    /// its reset: the timeline's track row holds the ↺ too, since in Motion mode
    /// the field's prefix is its key. A fill's, stroke's or effect's track resets
    /// that one item, as its row's ↺ in the card does. `None` for a field that is
    /// not overridden.
    pub(crate) fn track_reset(
        &self,
        id: NodeId,
        property: MotionProperty,
    ) -> Option<(String, Transaction)> {
        if let Some(item) = property.item() {
            return self.item_track_reset(id, property, item);
        }
        let mark = match property {
            MotionProperty::Opacity => self.appearance_marks(id).opacity,
            MotionProperty::Radius => self.appearance_marks(id).radius,
            MotionProperty::X
            | MotionProperty::Y
            | MotionProperty::Rotation
            | MotionProperty::Width
            | MotionProperty::Height => {
                let world = self.session.preview_world_transform(id)?.as_coeffs();
                let box_min = self
                    .session
                    .preview_local_box(id)
                    .map_or(Point::ZERO, |b| Point::new(b.x0, b.y0));
                let m = self.transform_marks(id, world, box_min);
                match property {
                    MotionProperty::X => m.x,
                    MotionProperty::Y => m.y,
                    MotionProperty::Width => m.w,
                    MotionProperty::Height => m.h,
                    _ => m.r,
                }
            }
            _ => None,
        }?;
        Some((mark.tip, mark.tx))
    }

    /// [`MastikApp::track_reset`] for a property naming `item`: the item's reset
    /// to its main's, when its list holds it with another value.
    fn item_track_reset(
        &self,
        id: NodeId,
        property: MotionProperty,
        item: mastik_core::ItemId,
    ) -> Option<(String, Transaction)> {
        use mastik_core::reset::{ItemState, item_states, reset_item};
        fn one<T: Clone + PartialEq>(
            src: Option<Vec<Keyed<T>>>,
            cur: &[Keyed<T>],
            item: mastik_core::ItemId,
        ) -> Option<Vec<Keyed<T>>> {
            let src = src?;
            let at = cur.iter().position(|c| c.id == item)?;
            (item_states(&src, cur)[at] == ItemState::Overridden)
                .then(|| reset_item(&src, cur, item))
        }
        let node = self.session.doc.get(id)?;
        let op = match property {
            MotionProperty::Fill(_) | MotionProperty::StopColor { .. } => {
                let fills = &node.paint().fills;
                let next = one(self.source_list(id, |n| &n.paint().fills), fills, item)?;
                Operation::SetFills { id, fills: next }
            }
            MotionProperty::StrokeColor(_)
            | MotionProperty::StrokeWidth(_)
            | MotionProperty::TrimStart(_)
            | MotionProperty::TrimEnd(_) => {
                let strokes = &node.paint().strokes;
                let next = one(self.source_list(id, |n| &n.paint().strokes), strokes, item)?;
                Operation::SetStrokes { id, strokes: next }
            }
            _ => {
                let effects = node.effects();
                let next = one(self.source_list(id, |n| n.effects()), effects, item)?;
                Operation::SetEffects { id, effects: next }
            }
        };
        Some(("Reset to main".to_owned(), Transaction(vec![op])))
    }

    /// One layer's opacity field, `fw` wide, for both Appearance cards. Bound, it
    /// is a chip.
    pub(super) fn opacity_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        opacity0: f32,
        fw: f32,
        mark: &Option<Mark>,
    ) {
        let key = super::super::binding::FieldKey::Opacity { id };
        if self.bound_field_ui(ui, key, fw, mark) {
            return;
        }
        let mut pct = opacity0 * 100.0;
        let key_mark = self.key_mark(id, MotionProperty::Opacity);
        let (ro, act) = ui::value_field_keyed(
            ui,
            egui::vec2(fw, ui::CONTROL_H),
            Prefix::Icon(icon::CHECKERBOARD),
            None,
            key_mark,
            mark.as_ref().map(Mark::field),
            &mut pct,
            Scrub::whole(0.5).range(0.0..=100.0),
            |d| d.suffix("%").max_decimals(0),
        );
        let ro = match key_mark {
            None => tip_unless_marked(ro, mark, "Opacity"),
            Some(_) => ro,
        };
        self.reset_marked(act.reset, mark);
        self.motion_field_act(id, MotionProperty::Opacity, act);
        self.named_valve(
            "Opacity",
            icon::CHECKERBOARD,
            &ro,
            Transaction(vec![Operation::SetOpacity {
                id,
                opacity: (pct / 100.0).clamp(0.0, 1.0),
            }]),
        );
        self.field_doors(ui, key, &ro);
    }
    /// The Appearance card over `targets`, its header carrying their blend mode:
    /// *Mixed* when they differ, muted at each layer's default. The header's menu
    /// previews the mode under the pointer and commits the one clicked.
    fn appearance_panel(
        &mut self,
        ui: &mut egui::Ui,
        targets: &[NodeId],
        body: impl FnOnce(&mut Self, &mut egui::Ui),
    ) {
        let doc = &self.session.doc;
        let shared = mastik_core::build::shared_blend(doc, targets);
        let at_default = mastik_core::build::outermost(doc, targets).iter().all(|t| {
            doc.get(*t)
                .is_some_and(|n| n.blend() == BlendMode::default_for(n.kind()))
        });
        let text = shared.map_or("Mixed", BlendMode::label);
        let tooltip = match self.refusal(BLEND_NOT_KEYABLE) {
            Some(why) => format!("Blend mode\nNot keyable: {why}"),
            None => "Blend mode".to_owned(),
        };
        let drop = ui::HeadDrop {
            text,
            strong: !at_default,
            tooltip: &tooltip,
        };
        let clicks = self.panel_full(
            ui,
            Card::Appearance,
            None,
            None,
            None,
            false,
            Some(drop),
            body,
        );
        self.blend_menu(ui, targets, shared, clicks);
    }

    /// The blend-mode menu under the Appearance header: the modes in families,
    /// the chorded ones naming their chord, Pass through offered only when a
    /// target is a frame or a group.
    fn blend_menu(
        &mut self,
        ui: &mut egui::Ui,
        targets: &[NodeId],
        shared: Option<BlendMode>,
        clicks: ui::HeadClicks,
    ) {
        let containers = targets.iter().any(|t| {
            self.session
                .doc
                .get(*t)
                .is_some_and(|n| BlendMode::passes_through(n.kind()))
        });
        let mut hovered = None;
        let mut pick = None;
        if let Some(anchor) = clicks.drop_rect {
            // Measured over every row's widest dress, so the width is the same
            // whatever the targets are: a popup never grows back.
            let chords: Vec<(&str, Option<String>)> = BlendMode::ALL
                .iter()
                .map(|m| match m {
                    BlendMode::PassThrough => (m.label(), Some("groups".to_owned())),
                    _ => (m.label(), m.chord_digit().map(|d| format!("Shift+{d}"))),
                })
                .collect();
            let rows: Vec<(&str, Option<&str>)> =
                chords.iter().map(|(l, c)| (*l, c.as_deref())).collect();
            let w = ui::menu_card_width(ui.ctx(), &rows, false, ui::MENU_PAD, 0.0);
            egui::Popup::new(blend_menu_id(), ui.ctx().clone(), anchor, ui.layer_id())
                .kind(egui::PopupKind::Menu)
                .layout(egui::Layout::top_down_justified(egui::Align::Min))
                .style(egui::containers::menu::menu_style)
                .open_memory(clicks.drop.then_some(egui::SetOpenCommand::Toggle))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .align(egui::RectAlign::BOTTOM_END)
                .gap(ui::MENU_GAP)
                .show(|ui| {
                    ui::popup_rows(ui);
                    ui.set_width(ui::menu_inner_w(w, ui::MENU_PAD));
                    for mode in BlendMode::ALL {
                        let offered = mode != BlendMode::PassThrough || containers;
                        let chord = match mode {
                            BlendMode::PassThrough if !containers => Some("groups".to_owned()),
                            BlendMode::Normal if containers => None,
                            _ => mode.chord_digit().map(|d| format!("Shift+{d}")),
                        };
                        // The mode in use is lit, as a one-value dropdown's is.
                        let row = ui::MenuRow::new("", mode.label())
                            .accel(chord.as_deref())
                            .selected(shared == Some(mode))
                            .enabled(offered);
                        let resp = ui::menu_row(ui, row, ui::MENU_ROW_H);
                        if !offered {
                            resp.on_hover_text("Only a frame or a group passes through");
                        } else if resp.clicked() {
                            pick = Some(mode);
                            ui.close();
                        } else if resp.hovered() {
                            hovered = Some(mode);
                        }
                        if BlendMode::FAMILY_ENDS.contains(&mode) {
                            ui::menu_sep(ui);
                        }
                    }
                });
        }
        if let Some(mode) = pick {
            self.end_blend_preview();
            let tx = mastik_core::build::set_blend_all(&self.session.doc, targets, mode);
            if !tx.0.is_empty() {
                self.session
                    .name_step(format!("Blend · {}", mode.label()), icon::INTERSECT_THREE);
                self.commit_edit(tx);
            }
            return;
        }
        let open = egui::Popup::is_id_open(ui.ctx(), blend_menu_id());
        match hovered.filter(|_| open) {
            Some(mode) if self.blend_preview != Some(mode) => {
                let tx = mastik_core::build::set_blend_all(&self.session.doc, targets, mode);
                self.session.set_preview(&tx);
                self.blend_preview = Some(mode);
            }
            Some(_) => {}
            // Off the rows, or the menu gone (Esc, a click away): the old mode back.
            None => self.end_blend_preview(),
        }
    }

    /// Take back the blend menu's hover preview, if one is showing — not a live
    /// text session's, which previews under it.
    pub(crate) fn end_blend_preview(&mut self) {
        if self.blend_preview.take().is_some() {
            self.session.clear_gesture_preview();
        }
    }

    /// The Appearance panel: opacity, corner radius, and the vertex counts.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn inspector_appearance(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        opacity0: f32,
        corners0: Option<RoundedRectRadii>,
        vertices0: Option<Vertices>,
        clip0: Option<bool>,
    ) {
        let marks = self.appearance_marks(id);
        let arc0 = match self.session.display_node(id).map(|n| n.kind()) {
            Some(NodeKind::Ellipse { arc, .. }) => Some(*arc),
            _ => None,
        };
        // A spiral's turns or an arc's sweep shares opacity's row.
        let open = matches!(
            self.session.display_node(id).map(|n| n.kind()),
            Some(NodeKind::Spiral { .. } | NodeKind::Arc { .. })
        );
        self.appearance_panel(ui, &[id], |app, ui| {
            let per_corner = app.doc_now.per_corner_radius.contains(&id);
            let smoothing = app.doc_now.corner_smoothing_open.contains(&id);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                // Opacity always; radius and its two toggles on a frame or rect,
                // radius and the smoothing toggle on a polygon or star.
                let buttons = match (corners0.is_some(), vertices0.is_some()) {
                    (true, _) => 2.0,
                    (_, true) => 1.0,
                    _ => 0.0,
                };
                let button_space = buttons * (ui::CONTROL_H + ui::CARD_COL_GAP);
                // Two columns where opacity has company, so an ellipse's lines up with
                // the arc row under it; alone (a group, text, a line), the full width.
                let alone = corners0.is_none() && vertices0.is_none() && arc0.is_none() && !open;
                let fw = match alone {
                    true => ui.available_width(),
                    false => (ui.available_width() - button_space - ui::CARD_COL_GAP) / 2.0,
                };
                if let Some(vertices) = vertices0 {
                    app.opacity_field(ui, id, opacity0, fw, &marks.opacity);
                    app.vertex_radius_field(ui, id, vertices.radius(), fw, &marks.radius);
                    app.smoothing_toggle(ui, id, smoothing);
                    return;
                }
                app.opacity_field(ui, id, opacity0, fw, &marks.opacity);
                if let Some(arc) = arc0 {
                    app.arc_field(ui, id, arc, 1, fw, &marks.arc[1]);
                }
                if open {
                    app.open_shape_field(ui, id, fw, &marks);
                }
                let Some(corners) = corners0 else { return };
                // Bound, the field is a chip.
                let key = super::super::binding::FieldKey::Radius { id };
                if !app.bound_field_ui(ui, key, fw, &marks.radius) {
                    // Edits all four at once; shows the shared value, or the largest.
                    let shared = uniform(corners);
                    let mut r = shared.unwrap_or_else(|| largest(corners));
                    let seed = r;
                    let (rr, act) = ui::value_field_keyed(
                        ui,
                        egui::vec2(fw, ui::CONTROL_H),
                        Prefix::Icon(icon::CORNERS_OUT),
                        None,
                        app.key_mark(id, MotionProperty::Radius),
                        marks.radius.as_ref().map(Mark::field),
                        &mut r,
                        Scrub::whole(0.5).range(0.0..=f64::MAX),
                        |d| d.custom_formatter(ui::number(2)),
                    );
                    let rr = match app.key_mark(id, MotionProperty::Radius) {
                        None => tip_unless_marked(rr, &marks.radius, "Corner radius"),
                        Some(_) => rr,
                    };
                    app.reset_marked(act.reset, &marks.radius);
                    app.motion_field_act(id, MotionProperty::Radius, act);
                    // Seeded from one corner of a disagreeing set, it may not write
                    // until moved, or a bare click would flatten the other corners.
                    if shared.is_some() || r != seed {
                        app.named_valve(
                            "Corner radius",
                            icon::CORNERS_OUT,
                            &rr,
                            Transaction(vec![Operation::SetGeometry {
                                id,
                                geometry: GeometryPatch::CornerRadius(r.max(0.0)),
                            }]),
                        );
                    }
                    app.field_doors(ui, key, &rr);
                }
                if ui::field_button(
                    ui,
                    icon::CORNERS_SEPARATE,
                    ui::CONTROL_H,
                    ui::FieldButton::on_if(per_corner),
                )
                .on_hover_text(match per_corner {
                    true => "One value for all corners",
                    false => "Set each corner",
                })
                .clicked()
                {
                    app.toggle_corner_disclosure(id, false);
                }
                app.smoothing_toggle(ui, id, smoothing);
            });
            if let Some(vertices) = vertices0 {
                if smoothing {
                    app.corner_smoothing_field(ui, id, &marks.smoothing);
                }
                app.vertex_fields(ui, id, vertices, &marks);
            }
            if let Some(arc) = arc0 {
                app.arc_fields(ui, id, arc, &marks.arc);
            }
            // The radius row's disclosures open under it, above the clip switch.
            if corners0.is_some() && smoothing {
                app.corner_smoothing_field(ui, id, &marks.smoothing);
            }
            // Laid out as the corners sit on the shape.
            let fw = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
            if let Some(corners) = corners0.filter(|_| per_corner) {
                for pair in [
                    [
                        (icon::CORNER_TOP_LEFT, Corner::TopLeft, "Top left"),
                        (icon::CORNER_TOP_RIGHT, Corner::TopRight, "Top right"),
                    ],
                    [
                        (icon::CORNER_BOTTOM_LEFT, Corner::BottomLeft, "Bottom left"),
                        (
                            icon::CORNER_BOTTOM_RIGHT,
                            Corner::BottomRight,
                            "Bottom right",
                        ),
                    ],
                ] {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                        for (glyph, corner, tip) in pair {
                            let mark = &marks.corners[corner as usize];
                            // A bound corner is a chip of its own, keyed by corner.
                            let key = super::super::binding::FieldKey::Corner {
                                id,
                                slot: corner.var_slot(),
                            };
                            if app.bound_field_ui(ui, key, fw, mark) {
                                continue;
                            }
                            let mut v = corner.get(&corners);
                            // One radius keys all four corners, never one of them.
                            let split = mastik_core::keying::Refusal::SplitCorners.reason();
                            let key_mark = app.not_keyable(split);
                            let (resp, act) = ui::value_field_keyed(
                                ui,
                                egui::vec2(fw, ui::CONTROL_H),
                                Prefix::Icon(glyph),
                                None,
                                key_mark,
                                mark.as_ref().map(Mark::field),
                                &mut v,
                                Scrub::whole(0.5).range(0.0..=f64::MAX),
                                |d| d.custom_formatter(ui::number(2)),
                            );
                            let resp = match key_mark {
                                None => tip_unless_marked(resp, mark, tip),
                                Some(_) => resp,
                            };
                            app.reset_marked(act.reset, mark);
                            let mut next = corners;
                            corner.set(&mut next, v.max(0.0));
                            app.named_valve(
                                "Corner radius",
                                glyph,
                                &resp,
                                Transaction(vec![Operation::SetGeometry {
                                    id,
                                    geometry: GeometryPatch::CornerRadii(next),
                                }]),
                            );
                            app.field_doors(ui, key, &resp);
                        }
                    });
                }
            }
            // A frame's "clip content", as a switch at every switch list's height.
            // An overridden clip is reset by the toggle itself, so its tooltip
            // names the main's value.
            let switch_h = ui::SWITCH_ROW_H;
            if let Some(clip) = clip0
                && ui::switch_row_marked(ui, "Clip content", clip, switch_h, marks.clip.is_some())
                    .on_hover_text(match &marks.clip {
                        Some(m) => m.tip.as_str(),
                        None => "Hide anything that falls outside this frame",
                    })
                    .clicked()
            {
                app.session.name_step("Clip content", icon::CROP);
                app.commit_edit(Transaction(vec![Operation::SetClip { id, clip: !clip }]));
            }
            // Beside it, the frame's fills in exports: on is the file drawing them.
            if clip0.is_some()
                && let Some(hidden) = app.session.doc.get(id).map(|n| n.fill_hidden_in_export())
                && ui::switch_row_marked(
                    ui,
                    "Show fill in exports",
                    !hidden,
                    switch_h,
                    marks.fill_in_export.is_some(),
                )
                .on_hover_text(match &marks.fill_in_export {
                    Some(m) => m.tip.as_str(),
                    None => "Paint this frame's fill in exported files. Off, the files are transparent behind its content",
                })
                .clicked()
            {
                app.session.name_step("Show fill in exports", icon::EXPORT);
                app.commit_edit(Transaction(vec![Operation::SetFillHiddenInExport {
                    id,
                    hidden: !hidden,
                }]));
            }
        });
    }
    /// Toggles a rect's per-corner fields, or with `smoothing` its corner smoothing
    /// field. One disclosure at a time: opening either closes the other.
    pub(crate) fn toggle_corner_disclosure(&mut self, id: NodeId, smoothing: bool) {
        let (this, other) = if smoothing {
            (
                &mut self.doc_now.corner_smoothing_open,
                &mut self.doc_now.per_corner_radius,
            )
        } else {
            (
                &mut self.doc_now.per_corner_radius,
                &mut self.doc_now.corner_smoothing_open,
            )
        };
        if !this.remove(&id) {
            this.insert(id);
            other.remove(&id);
        }
    }
    /// The button beside a radius that opens the corner smoothing field.
    pub(super) fn smoothing_toggle(&mut self, ui: &mut egui::Ui, id: NodeId, open: bool) {
        if ui::field_button(
            ui,
            icon::SQUIRCLE,
            ui::CONTROL_H,
            ui::FieldButton::on_if(open),
        )
        .on_hover_text("Smooth the corners")
        .clicked()
        {
            self.toggle_corner_disclosure(id, true);
        }
    }
    /// A layer's corner smoothing as a percentage, full width under the radius row:
    /// how far each rounded corner eases into its sides
    /// (`geometry::round_corners_smoothed`).
    pub(super) fn corner_smoothing_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        mark: &Option<Mark>,
    ) {
        let Some(corner_smoothing) = self
            .session
            .display_node(id)
            .and_then(|n| n.kind().corner_smoothing())
        else {
            return;
        };
        let mut pct = corner_smoothing * 100.0;
        let fw = ui.available_width();
        ui.horizontal(|ui| {
            let (resp, hit) = ui::value_field_marked(
                ui,
                egui::vec2(fw, ui::CONTROL_H),
                Prefix::Icon(icon::SQUIRCLE),
                mark.as_ref().map(Mark::field),
                &mut pct,
                Scrub::whole(0.5).range(0.0..=100.0),
                |d| d.suffix("%").max_decimals(0),
            );
            let resp = tip_unless_marked(
                resp,
                mark,
                "Corner smoothing: how gradually each corner meets its sides",
            );
            self.reset_marked(hit, mark);
            self.named_valve(
                "Corner smoothing",
                icon::SQUIRCLE,
                &resp,
                Transaction(vec![Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::CornerSmoothing((pct / 100.0).clamp(0.0, 1.0)),
                }]),
            );
        });
    }
    /// A polygon's or star's corner radius, one value for every vertex. It binds
    /// as a rect's uniform radius does, so bound it is the same chip.
    fn vertex_radius_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        radius0: f64,
        fw: f32,
        mark: &Option<Mark>,
    ) {
        let key = super::super::binding::FieldKey::Radius { id };
        if self.bound_field_ui(ui, key, fw, mark) {
            return;
        }
        let mut r = radius0;
        // Refused in Motion mode: only four corners key a radius.
        let key_mark = self.key_mark(id, MotionProperty::Radius);
        let tipped = key_mark.is_none();
        let (rr, act) = ui::value_field_keyed(
            ui,
            egui::vec2(fw, ui::CONTROL_H),
            Prefix::Icon(icon::CORNERS_OUT),
            None,
            key_mark,
            mark.as_ref().map(Mark::field),
            &mut r,
            Scrub::whole(0.5).range(0.0..=f64::MAX),
            |d| d.custom_formatter(ui::number(2)),
        );
        let rr = match tipped {
            true => tip_unless_marked(rr, mark, "Corner radius"),
            false => rr,
        };
        self.reset_marked(act.reset, mark);
        self.motion_field_act(id, MotionProperty::Radius, act);
        self.named_valve(
            "Corner radius",
            icon::CORNERS_OUT,
            &rr,
            Transaction(vec![Operation::SetGeometry {
                id,
                geometry: GeometryPatch::CornerRadius(r.max(0.0)),
            }]),
        );
        self.field_doors(ui, key, &rr);
    }
    /// An ellipse's arc fields, a 2 × 2 grid with opacity: Sweep beside opacity
    /// (drawn by the first row), then Start and Ratio on this row. The polygon's
    /// pattern: an icon in each field, no labels.
    fn arc_fields(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        arc: mastik_core::EllipseArc,
        marks: &[Option<Mark>; 3],
    ) {
        let fw = (ui.available_width() - ui::CARD_COL_GAP) / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            self.arc_field(ui, id, arc, 0, fw, &marks[0]);
            self.arc_field(ui, id, arc, 2, fw, &marks[2]);
        });
    }
    /// One arc field, `fw` wide: 0 Start and 1 Sweep in degrees, 2 Ratio, the
    /// hole, as a percentage.
    fn arc_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        arc: mastik_core::EllipseArc,
        k: usize,
        fw: f32,
        mark: &Option<Mark>,
    ) {
        let (glyph, name, tip, v0, scrub, unit, decimals) = match k {
            0 => (
                icon::ARC_START,
                "Start",
                "Where the arc starts, clockwise from three o'clock",
                arc.start,
                Scrub::whole(0.5),
                "°",
                1,
            ),
            1 => (
                icon::CHART_PIE_SLICE,
                "Sweep",
                "How far the arc runs",
                arc.sweep,
                Scrub::whole(0.5).range(0.0..=360.0),
                "°",
                1,
            ),
            _ => (
                icon::CIRCLE_DASHED,
                "Ratio",
                "The hole, as a share of the radius",
                arc.ratio * 100.0,
                Scrub::whole(0.5).range(0.0..=mastik_core::EllipseArc::MAX_RATIO * 100.0),
                "%",
                0,
            ),
        };
        let mut v = v0;
        let (resp, hit) = ui::value_field_marked(
            ui,
            egui::vec2(fw, ui::CONTROL_H),
            Prefix::Icon(glyph),
            mark.as_ref().map(Mark::field),
            &mut v,
            scrub,
            |d| d.suffix(unit).max_decimals(decimals),
        );
        let resp = tip_unless_marked(resp, mark, tip);
        self.reset_marked(hit, mark);
        let mut next = arc;
        match k {
            0 => next.start = v,
            1 => next.sweep = v,
            _ => next.ratio = v / 100.0,
        }
        self.named_valve(
            name,
            glyph,
            &resp,
            Transaction(vec![Operation::SetGeometry {
                id,
                geometry: GeometryPatch::Arc(next.normalized()),
            }]),
        );
    }
    /// A spiral's turns or an arc's sweep, `fw` wide beside opacity: what `↑`/`↓`
    /// set while it was drawn, settable after. The sweep is signed, as the warp
    /// card's bend is: negative bulges the other way.
    fn open_shape_field(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        fw: f32,
        marks: &AppearanceMarks,
    ) {
        use mastik_core::geometry::{MAX_SWEEP, MAX_TURNS, MIN_TURNS};
        let (glyph, name, tip, v0, scrub, mark, unit, decimals) =
            match self.session.display_node(id).map(|n| n.kind()) {
                Some(NodeKind::Spiral { turns, .. }) => (
                    icon::SPIRAL,
                    "Turns",
                    "How many times it winds round",
                    *turns,
                    Scrub::fine(0.05, 2).range(MIN_TURNS..=MAX_TURNS),
                    &marks.turns,
                    "",
                    2,
                ),
                Some(NodeKind::Arc { sweep, .. }) => (
                    icon::ARC,
                    "Sweep",
                    "How far the arc runs — negative bends it the other way",
                    *sweep,
                    Scrub::whole(0.5).range(-MAX_SWEEP..=MAX_SWEEP),
                    &marks.sweep,
                    "°",
                    1,
                ),
                _ => return,
            };
        let mut v = v0;
        let (resp, hit) = ui::value_field_marked(
            ui,
            egui::vec2(fw, ui::CONTROL_H),
            Prefix::Icon(glyph),
            mark.as_ref().map(Mark::field),
            &mut v,
            scrub,
            |d| d.suffix(unit).max_decimals(decimals),
        );
        let resp = tip_unless_marked(resp, mark, tip);
        self.reset_marked(hit, mark);
        let geometry = match name {
            "Turns" => GeometryPatch::Turns(v.clamp(MIN_TURNS, MAX_TURNS)),
            _ => GeometryPatch::Sweep(v.clamp(-MAX_SWEEP, MAX_SWEEP)),
        };
        self.named_valve(
            name,
            glyph,
            &resp,
            Transaction(vec![Operation::SetGeometry { id, geometry }]),
        );
    }
    /// The vertex-count row inside Appearance: a polygon's sides, or a star's
    /// points and inner ratio.
    ///
    /// The ratio is shown as a percentage, floored at `geometry::MIN_INNER_RATIO`.
    fn vertex_fields(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        vertices: Vertices,
        marks: &AppearanceMarks,
    ) {
        use mastik_core::geometry::{MAX_SIDES, MIN_INNER_RATIO, MIN_SIDES};
        // A polygon's sides take the row; a star's points line up under opacity
        // (the row above spends one smoothing button) and the ratio takes the rest.
        let full = ui.available_width();
        let (fw, ratio_w) = match vertices {
            Vertices::Polygon { .. } => (full, 0.0),
            Vertices::Star { .. } => {
                let col = (full - (ui::CONTROL_H + ui::CARD_COL_GAP) - ui::CARD_COL_GAP) / 2.0;
                (col, full - col - ui::CARD_COL_GAP)
            }
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let (glyph, count, tip) = match vertices {
                Vertices::Polygon { sides, .. } => (icon::TRIANGLE, sides, "Sides"),
                Vertices::Star { points, .. } => (icon::ASTERISK, points, "Points"),
            };
            let mut n = f64::from(count);
            let (rn, hit) = ui::value_field_marked(
                ui,
                egui::vec2(fw, ui::CONTROL_H),
                Prefix::Icon(glyph),
                marks.count.as_ref().map(Mark::field),
                &mut n,
                Scrub::whole(0.08).range(f64::from(MIN_SIDES)..=f64::from(MAX_SIDES)),
                |d| d.max_decimals(0),
            );
            let rn = tip_unless_marked(rn, &marks.count, tip);
            self.reset_marked(hit, &marks.count);
            self.named_valve(
                tip,
                glyph,
                &rn,
                Transaction(vec![Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::Sides((n.round() as u32).clamp(MIN_SIDES, MAX_SIDES)),
                }]),
            );
            let Vertices::Star { inner_ratio, .. } = vertices else {
                return;
            };
            // `fine`, not `whole`: the default 38.2% must be typeable and reachable.
            let mut pct = inner_ratio * 100.0;
            let (rr, hit) = ui::value_field_marked(
                ui,
                egui::vec2(ratio_w, ui::CONTROL_H),
                Prefix::Icon(icon::STAR_RATIO),
                marks.ratio.as_ref().map(Mark::field),
                &mut pct,
                Scrub::fine(0.25, 1).range(MIN_INNER_RATIO * 100.0..=100.0),
                |d| d.suffix("%").max_decimals(1),
            );
            let rr = tip_unless_marked(rr, &marks.ratio, "How far the inner points are pulled in");
            self.reset_marked(hit, &marks.ratio);
            self.named_valve(
                "Inner ratio",
                icon::STAR_RATIO,
                &rr,
                Transaction(vec![Operation::SetGeometry {
                    id,
                    geometry: GeometryPatch::InnerRatio((pct / 100.0).clamp(MIN_INNER_RATIO, 1.0)),
                }]),
            );
        });
    }
}

#[cfg(test)]
mod mixed_opacity_tests {
    //! A Mixed opacity field the user has not moved writes nothing: `paint_row` seeds its `pct`
    //! from `Spread::base()`, and `edit_valve` commits on the transition a bare click produces.
    //! An agreeing selection is the control.

    use crate::app::MastikApp;
    use crate::panels::paint::PaintList;
    use crate::theme;
    use eframe::egui;
    use mastik_core::peniko::Color;
    use mastik_core::{
        Brush, Document, Fill, IdSource, NodeId, NodeKind, Operation, Transaction, kurbo::Size,
    };

    /// Two rects, one solid fill each, at the two given alphas, both selected.
    fn two_rects(ctx: &egui::Context, alphas: (f32, f32)) -> (MastikApp, NodeId, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x0A1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (a, b) = (ids.mint(), ids.mint());
        let rect = |id| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        };
        let paint = |id, alpha: f32| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([Fill {
                brush: Brush::Solid(Color::new([1.0, 0.0, 0.0, alpha])).into(),
                visible: true,
            }]),
        };
        doc.apply(&Transaction(vec![
            rect(a),
            rect(b),
            paint(a, alphas.0),
            paint(b, alphas.1),
        ]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![a, b]);
        (app, a, b)
    }

    /// The alpha of `id`'s first fill.
    fn alpha_of(app: &MastikApp, id: NodeId) -> f32 {
        match app.session.doc.get(id).expect("node").paint().fills[0]
            .brush
            .literal()
        {
            Some(Brush::Solid(c)) => c.components[3],
            other => panic!("the fixture's fill is a solid colour, got {other:?}"),
        }
    }

    /// Draw the mixed row, click into its opacity field, and finish the gesture. In a 320-wide row
    /// the field spans about x = 200 to 255, the `x` 260 to 285, the eye 290 to 315.
    fn click_the_opacity_field(ctx: &egui::Context, app: &mut MastikApp) {
        click_at(ctx, app, egui::pos2(225.0, 14.0));
    }

    fn click_at(ctx: &egui::Context, app: &mut MastikApp, at: egui::Pos2) {
        let pass = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let out = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::pos2(0.0, 0.0),
                        egui::vec2(320.0, 600.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| app.mixed_paint_row(ui, PaintList::Fill),
            );
            let _ = out;
        };
        pass(app, Vec::new());
        let key = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(app, vec![egui::Event::PointerMoved(at), key(true)]);
        pass(app, vec![key(false)]);
        // `edit_valve` commits on the `!engaged && was_engaged` transition, so only `Enter` finishes the gesture.
        pass(
            app,
            vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        pass(app, Vec::new());
        pass(app, Vec::new());
    }

    /// A bare click through a mixed opacity field writes nothing; the agreeing control shows the
    /// harness reaches the field. The `Enter` is load-bearing.
    #[test]
    fn a_bare_click_through_a_mixed_opacity_field_writes_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_rects(&ctx, (1.0, 0.4));
        click_the_opacity_field(&ctx, &mut app);
        assert_eq!(
            app.session.doc.get(a).expect("node").paint().fills.len(),
            1,
            "fixture: the aim point must be the opacity field and not the row's `x`, \
             which clears every fill"
        );
        assert_eq!(
            (alpha_of(&app, a), alpha_of(&app, b)),
            (1.0, 0.4),
            "a click that typed nothing and dragged nothing must leave both alphas"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            0,
            "and must not be an undo step"
        );

        // The control: the same events over an agreeing selection.
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_rects(&ctx, (0.4, 0.4));
        click_the_opacity_field(&ctx, &mut app);
        assert_eq!((alpha_of(&app, a), alpha_of(&app, b)), (0.4, 0.4));
        assert_eq!(app.session.history.undo_depth(), 0);
    }

    /// The mixed row's `x` clears the paint on every target (and drops the picker), and its eye
    /// hides it. One test, since the aim points are close and each confirms the other's.
    #[test]
    fn the_mixed_rows_x_clears_every_fill_and_its_eye_hides_them() {
        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_rects(&ctx, (1.0, 0.4));
        let fills = |app: &MastikApp, id: NodeId| {
            app.session.doc.get(id).expect("node").paint().fills.len()
        };
        let visible = |app: &MastikApp, id: NodeId| {
            app.session.doc.get(id).expect("node").paint().fills[0].visible
        };
        assert_eq!(
            (fills(&app, a), fills(&app, b)),
            (1, 1),
            "the fixture: one fill each"
        );
        assert!(
            visible(&app, a) && visible(&app, b),
            "the fixture: both showing"
        );

        // The eye first, because the `x` takes the fills the eye needs.
        click_at(&ctx, &mut app, egui::pos2(302.0, 14.0));
        assert!(
            !visible(&app, a) && !visible(&app, b),
            "one press of the eye hides the fill on every target in the selection"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            1,
            "as one undo step, not one per layer"
        );

        let ctx = crate::theme::test_context();
        let (mut app, a, b) = two_rects(&ctx, (1.0, 0.4));
        app.doc_now.picker = Some(super::Picker::new(
            app.session.doc.first_page(),
            super::PaintSlot::SelectionAll(mastik_core::PaintTarget::Fill),
            egui::Pos2::ZERO,
        ));
        click_at(&ctx, &mut app, egui::pos2(272.0, 14.0));
        assert_eq!(
            (fills(&app, a), fills(&app, b)),
            (0, 0),
            "the x empties the fill list on every target — the only way back to \
             an empty panel"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            1,
            "as one undo step, not one per layer"
        );
        assert!(
            app.doc_now.picker.is_none(),
            "and the picker goes with them, or it is editing a paint that is gone"
        );
    }
}

#[cfg(test)]
mod mixed_corner_radius_tests {
    //! A bare click through the single corner-radius field does not flatten a mixed set.
    //!
    //! The field shows `largest(corners)` while the four disagree, and writing that back as
    //! `GeometryPatch::CornerRadius` would set all four; only the mixed case shows it.

    use crate::app::MastikApp;
    use crate::theme;
    use eframe::egui;
    use mastik_core::kurbo::{RoundedRectRadii, Size};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// The corner-radius field's centre; a mis-aimed press writes nothing and goes green for the
    /// wrong reason. In a 320-wide card the row is y = 46 to 74, the opacity field x = 47 to 134,
    /// the radius field x = 178 to 265, the per-corner button x = 272 to 310, at every pixel scale.
    const RADIUS_FIELD: egui::Pos2 = egui::pos2(200.0, 60.0);

    /// One 80×60 rect with the given radii, selected.
    fn one_rect(ctx: &egui::Context, radii: RoundedRectRadii) -> (MastikApp, NodeId) {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x0C4);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let rect = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(80.0, 60.0),
                corner_radii: radii,
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("build");
        app.session.adopt_document(doc, None);
        app.session.selection.set(vec![rect]);
        (app, rect)
    }

    fn corners_of(app: &MastikApp, id: NodeId) -> (f64, f64, f64, f64) {
        match app.session.doc.get(id).expect("the rect").kind() {
            NodeKind::Rect {
                corner_radii: r, ..
            } => (r.top_left, r.top_right, r.bottom_right, r.bottom_left),
            other => panic!("the fixture is a rect, got {other:?}"),
        }
    }

    /// One frame of the Appearance card. It reads `display_node`, not `doc`: a live drag lives in
    /// the preview, and a committed re-read would make the guard vacuous.
    fn frame(ctx: &egui::Context, app: &mut MastikApp, id: NodeId, events: Vec<egui::Event>) {
        let _ = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(320.0, 600.0),
                )),
                events,
                ..Default::default()
            },
            |ui| {
                // Snapshot, then drop the borrow before the `&mut self` call.
                let (opacity0, corners0) = {
                    let node = app.session.display_node(id).expect("the rect");
                    let corners = match node.kind() {
                        NodeKind::Rect { corner_radii, .. } => Some(*corner_radii),
                        _ => None,
                    };
                    (node.opacity(), corners)
                };
                app.inspector_appearance(ui, id, opacity0, corners0, None, None);
            },
        );
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    fn enter() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }
    }

    /// Press, release, `Enter`, settle; the `Enter` is load-bearing, as in `click_the_opacity_field`.
    fn bare_click(ctx: &egui::Context, app: &mut MastikApp, id: NodeId) {
        frame(ctx, app, id, Vec::new());
        frame(
            ctx,
            app,
            id,
            vec![
                egui::Event::PointerMoved(RADIUS_FIELD),
                button(RADIUS_FIELD, true),
            ],
        );
        frame(ctx, app, id, vec![button(RADIUS_FIELD, false)]);
        frame(ctx, app, id, vec![enter()]);
        frame(ctx, app, id, Vec::new());
        frame(ctx, app, id, Vec::new());
    }

    /// The same field, moved `dx` points right over six steps, then released. `dx` must be at
    /// least 8: below egui's drag threshold the press is a bare click.
    fn drag(ctx: &egui::Context, app: &mut MastikApp, id: NodeId, dx: f32) {
        frame(ctx, app, id, Vec::new());
        frame(
            ctx,
            app,
            id,
            vec![
                egui::Event::PointerMoved(RADIUS_FIELD),
                button(RADIUS_FIELD, true),
            ],
        );
        for i in 1..=6 {
            let at = RADIUS_FIELD + egui::vec2(dx * i as f32 / 6.0, 0.0);
            frame(ctx, app, id, vec![egui::Event::PointerMoved(at)]);
        }
        let end = RADIUS_FIELD + egui::vec2(dx, 0.0);
        frame(ctx, app, id, vec![button(end, false)]);
        frame(ctx, app, id, Vec::new());
    }

    /// A bare click through a mixed corner-radius field writes nothing; the drag control shows the aim is right.
    #[test]
    fn a_bare_click_through_a_mixed_corner_radius_field_writes_nothing() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = one_rect(&ctx, RoundedRectRadii::new(10.0, 0.0, 0.0, 0.0));
        bare_click(&ctx, &mut app, id);
        assert_eq!(
            corners_of(&app, id),
            (10.0, 0.0, 0.0, 0.0),
            "a click that typed nothing and dragged nothing must leave all four \
             corners — the field's seed is a drag's starting point, not an edit"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            0,
            "and must not be an undo step"
        );
        assert!(
            !app.session.is_dirty(),
            "nor an autosave and a crash-snapshot write"
        );

        let ctx = crate::theme::test_context();
        let (mut app, id) = one_rect(&ctx, RoundedRectRadii::new(10.0, 0.0, 0.0, 0.0));
        drag(&ctx, &mut app, id, 60.0);
        assert_eq!(
            corners_of(&app, id),
            (25.0, 25.0, 25.0, 25.0),
            "control: a drag is an edit and still sets all four — the aim point \
             is the radius field and the guard has not turned it off"
        );
        assert_eq!(
            app.session.history.undo_depth(),
            1,
            "control: as one undo step, on the release frame"
        );
    }

    /// An agreeing set is untouched either way (`changes_nothing` absorbs the write): a control only.
    #[test]
    fn a_bare_click_through_an_agreeing_corner_radius_field_was_always_clean() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = one_rect(&ctx, RoundedRectRadii::from_single_radius(10.0));
        bare_click(&ctx, &mut app, id);
        assert_eq!(corners_of(&app, id), (10.0, 10.0, 10.0, 10.0));
        assert_eq!(app.session.history.undo_depth(), 0);
    }

    /// A mixed field shows the largest of the four, the seed a drag counts from (a seed of `0`
    /// would drop every corner to nothing). Two fixtures use different corners.
    #[test]
    fn a_mixed_corner_radius_field_shows_the_largest_of_the_four() {
        let ctx = crate::theme::test_context();

        let shown = |radii: RoundedRectRadii| -> Vec<String> {
            let (mut app, id) = one_rect(&ctx, radii);
            let mut out = Vec::new();
            for _ in 0..2 {
                out = galleys(&ctx, &mut app, id);
            }
            out
        };

        let one_corner = shown(RoundedRectRadii::new(10.0, 0.0, 0.0, 0.0));
        assert!(
            one_corner.iter().any(|t| t == "10"),
            "a rect with one 10pt corner reads 10, in {one_corner:?}"
        );

        let far_corner = shown(RoundedRectRadii::new(0.0, 0.0, 7.0, 0.0));
        assert!(
            far_corner.iter().any(|t| t == "7"),
            "and one with a 7pt bottom-right reads 7 — the largest, whichever \
             corner holds it, in {far_corner:?}"
        );
    }

    /// Every galley one frame of the Appearance card paints, recursively (an `egui::Frame` paints
    /// as a `Shape::Vec`).
    fn galleys(ctx: &egui::Context, app: &mut MastikApp, id: NodeId) -> Vec<String> {
        fn text_of(shape: &egui::Shape, into: &mut Vec<String>) {
            match shape {
                egui::Shape::Text(t) => into.push(t.galley.text().to_string()),
                egui::Shape::Vec(v) => v.iter().for_each(|s| text_of(s, into)),
                _ => {}
            }
        }
        let out = ctx.run_ui(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(320.0, 600.0),
                )),
                ..Default::default()
            },
            |ui| {
                let (opacity0, corners0) = {
                    let node = app.session.display_node(id).expect("the rect");
                    let corners = match node.kind() {
                        NodeKind::Rect { corner_radii, .. } => Some(*corner_radii),
                        _ => None,
                    };
                    (node.opacity(), corners)
                };
                app.inspector_appearance(ui, id, opacity0, corners0, None, None);
            },
        );
        let mut v = Vec::new();
        for cs in &out.shapes {
            text_of(&cs.shape, &mut v);
        }
        v
    }
}

#[cfg(test)]
pub(super) mod blend_menu_tests {
    //! The Appearance header's blend-mode menu and the `Shift`+digit chords.
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;

    /// A group holding a rect, the rect selected.
    fn app(ctx: &egui::Context) -> (MastikApp, NodeId, NodeId) {
        crate::theme::install(ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0xB1);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let (group, rect) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: group,
                parent: root,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: rect,
                parent: group,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(40.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
        ]))
        .unwrap();
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        (app, group, rect)
    }

    pub(in crate::panels::inspector) fn frame(
        app: &mut MastikApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 1600.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.set_max_width(280.0);
            app.inspector_ui(ui)
        })
    }

    /// Every text painted, with its rect.
    fn texts(out: &egui::FullOutput) -> Vec<(String, egui::Rect)> {
        let mut found = Vec::new();
        for clipped in &out.shapes {
            if let egui::Shape::Text(t) = &clipped.shape {
                found.push((t.galley.text().to_owned(), t.visual_bounding_rect()));
            }
        }
        found
    }

    fn find(out: &egui::FullOutput, text: &str) -> egui::Pos2 {
        let painted = texts(out);
        painted
            .iter()
            .find(|(t, _)| t == text)
            .unwrap_or_else(|| panic!("no {text:?} in {painted:?}"))
            .1
            .center()
    }

    fn hover(app: &mut MastikApp, ctx: &egui::Context, at: egui::Pos2) -> egui::FullOutput {
        frame(app, ctx, vec![egui::Event::PointerMoved(at)]);
        frame(app, ctx, Vec::new())
    }

    pub(in crate::panels::inspector) fn click(
        app: &mut MastikApp,
        ctx: &egui::Context,
        at: egui::Pos2,
    ) -> egui::FullOutput {
        hover(app, ctx, at);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(app, ctx, vec![button(true)]);
        frame(app, ctx, vec![button(false)]);
        frame(app, ctx, Vec::new())
    }

    fn escape() -> egui::Event {
        egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn previewed(app: &MastikApp, id: NodeId) -> Option<BlendMode> {
        app.session.render_inputs().2.get(id).and_then(|o| o.blend)
    }

    /// The header reads the mode; its menu previews the row under the pointer
    /// without committing, a click commits one named step, and leaving the menu
    /// takes the preview back.
    /// flip: `blend_menu` skipping `set_preview` → fails at "Multiply previews".
    #[test]
    fn hovering_previews_and_a_click_commits_one_step() {
        let ctx = crate::theme::test_context();
        let (mut app, _, rect) = app(&ctx);
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        let drop = find(&out, "Normal");
        let out = click(&mut app, &ctx, drop);
        let multiply = find(&out, "Multiply");
        let depth = app.session.history.undo_depth();

        hover(&mut app, &ctx, multiply);
        assert_eq!(
            previewed(&app, rect),
            Some(BlendMode::Multiply),
            "Multiply previews"
        );
        assert_eq!(
            app.session.doc.get(rect).unwrap().blend(),
            BlendMode::Normal,
            "a preview is not a commit"
        );

        let out = hover(&mut app, &ctx, find(&out, "Screen"));
        assert_eq!(
            previewed(&app, rect),
            Some(BlendMode::Screen),
            "the row under it"
        );
        let screen = find(&out, "Screen");
        click(&mut app, &ctx, screen);
        assert_eq!(
            app.session.doc.get(rect).unwrap().blend(),
            BlendMode::Screen
        );
        assert_eq!(app.session.history.undo_depth(), depth + 1, "one step");
        assert_eq!(
            app.session
                .history
                .current_note_mut()
                .map(|n| n.label.clone()),
            Some("Blend · Screen".into())
        );
        assert_eq!(previewed(&app, rect), None, "nothing left previewing");
    }

    /// Leaving the rows puts the old mode back with the menu still open, and so
    /// does Esc, which closes it.
    /// flip: `blend_menu`'s no-row arm doing nothing → fails at "off the rows".
    /// The Esc half has a second defence in `inspector_ui`, so that flip alone
    /// leaves "the old mode back" green.
    #[test]
    fn leaving_the_rows_or_escape_takes_the_preview_back() {
        let ctx = crate::theme::test_context();
        let (mut app, _, rect) = app(&ctx);
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        let out = click(&mut app, &ctx, find(&out, "Normal"));
        let multiply = find(&out, "Multiply");
        hover(&mut app, &ctx, multiply);
        assert_eq!(previewed(&app, rect), Some(BlendMode::Multiply), "fixture");
        hover(&mut app, &ctx, egui::pos2(700.0, 1500.0));
        assert!(
            egui::Popup::is_id_open(&ctx, blend_menu_id()),
            "a pointer move closes nothing"
        );
        assert_eq!(previewed(&app, rect), None, "off the rows");
        hover(&mut app, &ctx, multiply);
        assert_eq!(previewed(&app, rect), Some(BlendMode::Multiply), "back on");
        frame(&mut app, &ctx, vec![escape()]);
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(previewed(&app, rect), None, "the old mode back");
        assert_eq!(
            app.session.doc.get(rect).unwrap().blend(),
            BlendMode::Normal
        );
    }

    /// Taking the hover preview back leaves a live session's own preview drawn,
    /// and focus mode, which hides the menu, takes the hover preview back.
    /// flip: `end_blend_preview` calling `clear_preview` → fails at "the session's
    /// preview stays".
    #[test]
    fn the_preview_goes_without_the_sessions_and_with_the_chrome() {
        let ctx = crate::theme::test_context();
        let (mut app, _, rect) = app(&ctx);
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        app.session.set_session_preview(
            &Transaction(vec![Operation::SetOpacity {
                id: rect,
                opacity: 0.5,
            }]),
            None,
        );
        let out = click(&mut app, &ctx, find(&out, "Normal"));
        let multiply = find(&out, "Multiply");
        hover(&mut app, &ctx, multiply);
        assert_eq!(previewed(&app, rect), Some(BlendMode::Multiply), "fixture");
        hover(&mut app, &ctx, egui::pos2(700.0, 1500.0));
        assert_eq!(previewed(&app, rect), None, "off the rows");
        let opacity = |app: &MastikApp| {
            app.session
                .render_inputs()
                .2
                .get(rect)
                .and_then(|o| o.opacity)
        };
        assert_eq!(opacity(&app), Some(0.5), "the session's preview stays");

        hover(&mut app, &ctx, multiply);
        assert_eq!(previewed(&app, rect), Some(BlendMode::Multiply), "back on");
        // This rig draws the inspector whatever the mode, so the switch is read alone.
        app.set_view_switch(crate::input::ViewSwitch::Focus, true);
        assert_eq!(previewed(&app, rect), None, "focus mode takes it back");
    }

    /// Pass through is offered only to a frame or a group, and a group's header
    /// reads it at the default.
    #[test]
    fn pass_through_is_offered_to_a_group_alone() {
        let ctx = crate::theme::test_context();
        let (mut app, group, _) = app(&ctx);
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        let out = click(&mut app, &ctx, find(&out, "Normal"));
        // The mode in use is lit, not ticked.
        let ticks = out
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Text(t) if t.galley.text() == icon::CHECK))
            .count();
        assert_eq!(ticks, 0, "a one-value menu wears no tick");
        let pass = find(&out, "Pass through");
        click(&mut app, &ctx, pass);
        assert_eq!(
            app.session.doc.get(group).unwrap().blend(),
            BlendMode::PassThrough
        );
        let rect = app.session.selection.single().unwrap();
        assert_eq!(
            app.session.doc.get(rect).unwrap().blend(),
            BlendMode::Normal,
            "a dimmed row takes no click"
        );
        // Nor does it close the menu.
        frame(&mut app, &ctx, vec![escape()]);

        app.session.selection.set_one(group);
        frame(&mut app, &ctx, Vec::new());
        let out = frame(&mut app, &ctx, Vec::new());
        let out = click(&mut app, &ctx, find(&out, "Pass through"));
        click(&mut app, &ctx, find(&out, "Normal"));
        assert_eq!(
            app.session.doc.get(group).unwrap().blend(),
            BlendMode::Normal
        );
    }

    /// `Shift`+`5` sets Screen in one step and says so; `Shift`+`3` puts each
    /// layer's default back, Pass through on the group and Normal on the rect.
    #[test]
    fn the_chords_set_a_mode_and_three_restores_each_default() {
        let ctx = crate::theme::test_context();
        let (mut app, group, rect) = app(&ctx);
        app.session.selection.set(vec![group]);
        app.blend_chord(5);
        assert_eq!(
            app.session.doc.get(group).unwrap().blend(),
            BlendMode::Screen
        );
        assert_eq!(app.session.status().text, "Screen");
        assert_eq!(
            app.session
                .history
                .current_note_mut()
                .map(|n| n.label.clone()),
            Some("Blend · Screen".into())
        );
        app.session.selection.set_one(rect);
        app.blend_chord(8);
        app.session.selection.set(vec![group]);
        app.blend_chord(3);
        assert_eq!(
            app.session.doc.get(group).unwrap().blend(),
            BlendMode::PassThrough
        );
        app.session.selection.set_one(rect);
        app.blend_chord(3);
        assert_eq!(
            app.session.doc.get(rect).unwrap().blend(),
            BlendMode::Normal
        );
    }
}
