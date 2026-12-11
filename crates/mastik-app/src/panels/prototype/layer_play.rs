//! The layer's Prototype card: its play settings, the dragging section with its
//! snap points, and the scroll effect section.

use super::*;

/// The span of the offset a new scroll effect covers, in units.
pub(super) const NEW_EFFECT_SPAN: f64 = 160.0;

/// The children of frame `n` its *Pinned* rows list, each with its name and
/// pin. A list's copies stand for its template's row, as the layers panel
/// lists them: one the next regeneration remakes is never picked.
pub(super) fn pinned_children(doc: &Document, n: &mastik_core::Node) -> Vec<(NodeId, String, Pin)> {
    n.children()
        .iter()
        .filter_map(|c| doc.get(*c))
        .filter(|c| {
            c.play().pin != Pin::Scrolls && mastik_core::list::copy_owner(doc, c.id()).is_none()
        })
        .map(|c| (c.id(), name(doc, c.id()), c.play().pin))
        .collect()
}

/// A scroll effect property's name, its field's unit, and the factor its
/// stored value is shown at (opacity and scale as percentages).
pub(super) fn scroll_prop_words(p: ScrollProp) -> (&'static str, &'static str, f64) {
    match p {
        ScrollProp::Opacity => ("Opacity", "%", 100.0),
        ScrollProp::MoveY => ("Move Y", "px", 1.0),
        ScrollProp::MoveX => ("Move X", "px", 1.0),
        ScrollProp::Scale => ("Scale", "%", 100.0),
        ScrollProp::Rotation => ("Rotation", "°", 1.0),
    }
}

/// A new scroll-effect property's two ends: opacity fades out, so the effect
/// shows at once; the others start and end at rest, to be set.
pub(super) fn new_effect_ends(p: ScrollProp) -> EffectEnds {
    match p {
        ScrollProp::Opacity => EffectEnds {
            prop: p,
            start: 1.0,
            end: 0.0,
        },
        _ => EffectEnds {
            prop: p,
            start: p.rest(),
            end: p.rest(),
        },
    }
}

/// *With the scroll*'s `+` and the menu of the properties it can add, as wide
/// as its longest word. Answers the one picked.
pub(super) fn scroll_prop_menu(
    ui: &mut egui::Ui,
    props: &[ScrollProp],
    tip: impl FnOnce(egui::Response) -> egui::Response,
) -> Option<ScrollProp> {
    let plus = tip(ui::field_button(
        ui,
        icon::PLUS,
        ui::CONTROL_H,
        FieldButton::Off,
    ));
    let mut pick = None;
    // Hung as the add-action menu is, from its `+`'s right edge.
    egui::Popup::menu(&plus)
        .align(egui::RectAlign::BOTTOM_END)
        .gap(ui::MENU_GAP)
        .show(|ui| {
            ui::popup_rows(ui);
            let words = props.iter().map(|p| scroll_prop_words(*p).0);
            ui.set_width(ui::menu_width(ui.ctx(), words, false));
            for p in props {
                let row = ui::MenuRow::new("", scroll_prop_words(*p).0);
                if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                    pick = Some(*p);
                }
            }
        });
    pick
}

/// How far apart new snap points are placed from where a layer is drawn, in
/// units: each new one a step further, to be moved where it belongs.
pub(super) const NEW_POINT_STEP: f64 = 100.0;

/// The snap point `+` adds to `f`: *Point n*, n the first number no point is
/// named by, n steps from where the layer is drawn along its axis (across for
/// a horizontal one, down otherwise).
pub(super) fn new_drag_point(f: &Follow) -> DragPoint {
    let taken = |n: usize| {
        f.points
            .iter()
            .any(|p| p.value.name == format!("Point {n}"))
    };
    let n = (1..).find(|n| !taken(*n)).unwrap_or(1);
    let step = NEW_POINT_STEP * n as f64;
    let (x, y) = match f.axis {
        ScrollAxis::Horizontal => (step, 0.0),
        _ => (0.0, step),
    };
    DragPoint {
        name: format!("Point {n}"),
        x,
        y,
    }
}

/// The glyph of a step the layer's Prototype card names `label`: a snap
/// point's own, as moving one on the canvas wears, else the interaction's.
pub(super) fn play_step_glyph(label: &str) -> &'static str {
    match label {
        "Add snap point" | "Remove snap point" | "Rename snap point" => icon::CROSSHAIR_SIMPLE,
        _ => icon::INTERACTION,
    }
}
impl MastikApp {
    /// The *Prototype* card of a layer: a frame's scroll and overlay defaults, a
    /// child's pin, and an input binding on a text or an instance.
    pub(super) fn layer_play_card(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let doc = &self.session.doc;
        let Some(n) = doc.get(id) else { return };
        let play = n.play().clone();
        let frame = matches!(n.kind(), NodeKind::Artboard { .. });
        let text = matches!(n.kind(), NodeKind::Text { .. });
        let instance =
            n.link().is_some() && mastik_core::component::instance_root(doc, id) == Some(id);
        let parent = n.parent().filter(|p| doc.page(*p).is_none());
        let parent_scrolls = parent
            .and_then(|p| doc.get(p))
            .is_some_and(|p| p.play().scroll != ScrollAxis::None);
        let bool_props: Vec<String> = match instance {
            true => mastik_core::component::main_of(doc, id)
                .and_then(|m| mastik_core::variant::set_of(doc, m))
                .and_then(|s| doc.get(s))
                .and_then(|s| s.set())
                .map(|s| {
                    s.props
                        .iter()
                        .filter(|p| p.values.len() == 2)
                        .map(|p| p.name.clone())
                        .collect()
                })
                .unwrap_or_default(),
            false => Vec::new(),
        };
        let pinned = match frame {
            true => pinned_children(doc, n),
            false => Vec::new(),
        };
        if !frame && parent.is_none() && !text && !instance {
            return;
        }
        let mut next: Option<(LayerPlay, &'static str)> = None;
        let mut select = None;
        self.panel(ui, Card::Prototype, None, |app, ui| {
            let w = ui.available_width();
            let tab = app.tabs.active;
            let lit = app
                .proto
                .touched
                .filter(|(t, n, _)| *t == tab && *n == id)
                .map(|(.., t)| t);
            let scroll_lit = match lit {
                _ if app.proto.pinned_hover == Some(id) => Some(pic::ScrollPart::Pinned),
                Some(Touched::Scroll(p)) => Some(p),
                _ => None,
            };
            let mut touch = None;
            let mut pinned_hover = false;
            if frame && app.card_fold(ui, FoldKey::Other("Prototype scrolling"), "Scrolling") {
                let names: Vec<String> = pinned.iter().map(|(_, n, _)| n.clone()).collect();
                let drawn = pic::ScrollPicture {
                    axis: play.scroll,
                    snap: play.snap,
                    align: play.snap_align,
                    pinned: &names,
                };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(w, pic::PICTURE_H), egui::Sense::hover());
                pic::paint_scrolling(&ui.painter_at(rect), rect, &drawn, scroll_lit);
                ui::readout_line(ui, w, ui::READOUT_H, &pic::scrolling_sentence(&drawn));
                let part_lit = |p: pic::ScrollPart| scroll_lit == Some(p);
                labelled_part(ui, "Axis", part_lit(pic::ScrollPart::Axis), |ui| {
                    let cur = [
                        ScrollAxis::None,
                        ScrollAxis::Vertical,
                        ScrollAxis::Horizontal,
                        ScrollAxis::Both,
                    ]
                    .iter()
                    .position(|a| *a == play.scroll)
                    .unwrap_or(0);
                    let pick = ui::segmented_tipped(
                        ui,
                        w,
                        ui::SEGMENT_CELL_H,
                        4,
                        cur,
                        |_| true,
                        |_| "The axis the frame scrolls on when its content overflows",
                        |p, i, r, on| {
                            ui::segment_label(
                                p,
                                r,
                                ["None", "Vertical", "Horizontal", "Both"][i],
                                on,
                            )
                        },
                    );
                    if pick.is_some() {
                        touch = Some(Touched::Scroll(pic::ScrollPart::Axis));
                    }
                    if let Some(i) = pick.filter(|i| *i != cur) {
                        let mut p = play.clone();
                        p.scroll = [
                            ScrollAxis::None,
                            ScrollAxis::Vertical,
                            ScrollAxis::Horizontal,
                            ScrollAxis::Both,
                        ][i];
                        next = Some((p, "Scrolling"));
                    }
                });
                // The children pinned in it, a list row each with its pin as the
                // row's note; a click selects the child, whose card sets the pin.
                if !pinned.is_empty() {
                    labelled_part(ui, "Pinned", part_lit(pic::ScrollPart::Pinned), |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (child, who, pin) in &pinned {
                            let word = if *pin == Pin::Fixed {
                                "Fixed"
                            } else {
                                "Sticky"
                            };
                            let row = ui::MenuRow::new("", who).note(word);
                            let resp = ui::menu_row(ui, row, ui::MENU_ROW_H)
                                .on_hover_text("Select this layer");
                            pinned_hover |= resp.hovered();
                            if resp.clicked() {
                                select = Some(*child);
                            }
                        }
                    });
                }
                // Snap appears once the frame scrolls.
                if play.scroll != ScrollAxis::None {
                    labelled_part(ui, "Snap", part_lit(pic::ScrollPart::Snap), |ui| {
                        let snaps = [Snap::None, Snap::Children, Snap::Pages];
                        let cur = snaps.iter().position(|s| *s == play.snap).unwrap_or(0);
                        let pick = ui::segmented_tipped(
                            ui,
                            w,
                            ui::SEGMENT_CELL_H,
                            3,
                            cur,
                            |_| true,
                            |i| match i {
                                0 => "Rests wherever it is let go",
                                1 => "Rests on its children's edges",
                                _ => "Rests on whole steps of its own size",
                            },
                            |p, i, r, on| {
                                ui::segment_label(p, r, ["None", "Children", "Paging"][i], on)
                            },
                        );
                        if pick.is_some() {
                            touch = Some(Touched::Scroll(pic::ScrollPart::Snap));
                        }
                        if let Some(i) = pick.filter(|i| *i != cur) {
                            let mut p = play.clone();
                            p.snap = snaps[i];
                            next = Some((p, "Scrolling"));
                        }
                        // *Paging* has one answer, so it takes no edge.
                        if play.snap == Snap::Children {
                            let aligns = [SnapAlign::Start, SnapAlign::Centre, SnapAlign::End];
                            let cur = aligns
                                .iter()
                                .position(|a| *a == play.snap_align)
                                .unwrap_or(0);
                            let pick = ui::segmented_tipped(
                                ui,
                                w,
                                ui::SEGMENT_CELL_H,
                                3,
                                cur,
                                |_| true,
                                |i| match i {
                                    0 => "A child's leading edge rests at the frame's",
                                    1 => "A child rests centred in the frame",
                                    _ => "A child's trailing edge rests at the frame's",
                                },
                                |p, i, r, on| {
                                    ui::segment_label(p, r, ["Start", "Centre", "End"][i], on)
                                },
                            );
                            if pick.is_some() {
                                touch = Some(Touched::Scroll(pic::ScrollPart::Snap));
                            }
                            if let Some(i) = pick.filter(|i| *i != cur) {
                                let mut p = play.clone();
                                p.snap_align = aligns[i];
                                next = Some((p, "Scrolling"));
                            }
                        }
                    });
                }
            }
            if parent.is_some()
                && app.card_fold(ui, FoldKey::Other("Prototype pin"), "In a scrolling frame")
            {
                let cur = [Pin::Scrolls, Pin::Fixed, Pin::Sticky]
                    .iter()
                    .position(|p| *p == play.pin)
                    .unwrap_or(0);
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    |_| parent_scrolls,
                    |i| match (parent_scrolls, i) {
                        (false, _) => "The frame does not scroll",
                        (true, 0) => "Moves with the content",
                        (true, 1) => "Stays where it is drawn",
                        _ => "Scrolls until it reaches its place, then stays",
                    },
                    |p, i, r, on| ui::segment_label(p, r, ["Scrolls", "Fixed", "Sticky"][i], on),
                );
                if let Some(i) = pick.filter(|i| *i != cur) {
                    let mut p = play.clone();
                    p.pin = [Pin::Scrolls, Pin::Fixed, Pin::Sticky][i];
                    next = Some((p, "Pin"));
                }
            }
            if parent.is_some() {
                app.scroll_effect_section(ui, id, &play, w, &mut next);
                let drag_lit = match lit {
                    Some(Touched::Drag(p)) => Some(p),
                    _ => None,
                };
                if let Some(p) = app.dragging_section(ui, id, &play, w, drag_lit, &mut next) {
                    touch = Some(Touched::Drag(p));
                }
            }
            if (text || instance) && app.card_fold(ui, FoldKey::Other("Prototype input"), "Input") {
                ui.scope(|ui| {
                    ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                    let kind = if text {
                        VarKind::String
                    } else {
                        VarKind::Boolean
                    };
                    let current = play.input.as_ref().map(|i| i.var);
                    // *None* is a value of the dropdown, as *Sort by*'s is: picking it
                    // is how the layer stops being an input.
                    ui.scope(|ui| {
                        ui.set_width(w);
                        if let Some(v) =
                            app.variable_combo_or_none(ui, ("input", id), current, Some(kind))
                        {
                            let mut p = play.clone();
                            p.input = v.map(|var| {
                                let property = match text {
                                    true => None,
                                    false => play
                                        .input
                                        .as_ref()
                                        .and_then(|i| i.property.clone())
                                        .or_else(|| bool_props.first().cloned()),
                                };
                                Input { var, property }
                            });
                            next = Some((p, "Input"));
                        }
                    });
                    if !text && let Some(input) = &play.input {
                        let shown = input.property.clone().unwrap_or_else(|| "None".into());
                        let mut pick = None;
                        let face = ui::combo_text(&shown);
                        ui::fitted_combo(ui, ("input-prop", id), w, face, &shown, |ui| {
                            ui::menu_rows(ui);
                            if bool_props.is_empty() {
                                ui::menu_note(ui, "The set has no two-valued property");
                            }
                            for p in &bool_props {
                                let on = input.property.as_deref() == Some(p);
                                if ui.selectable_label(on, p).clicked() && !on {
                                    pick = Some(p.clone());
                                }
                            }
                        })
                        .response
                        .on_hover_text(
                            "The property that shows the variable, such as a checkbox's Checked",
                        );
                        if let Some(prop) = pick {
                            let mut p = play.clone();
                            p.input = Some(Input {
                                var: input.var,
                                property: Some(prop),
                            });
                            next = Some((p, "Input"));
                        }
                    }
                    // Unbound, the note says what binding would do.
                    let note = match (text, current.is_some()) {
                        (true, true) => "Typing into it while playing sets the variable",
                        (true, false) => "Bind a string variable to type into it while playing",
                        (false, true) => "Ticking it while playing sets the variable",
                        (false, false) => "Bind a boolean variable to tick it while playing",
                    };
                    ui::selection_note(ui, note);
                });
            }
            if let Some(t) = touch {
                app.proto.touched = Some((tab, id, t));
            }
            app.proto.pinned_hover = pinned_hover.then_some(id);
        });
        if let Some(child) = select {
            self.session.selection.set_one(child);
            self.reveal_selection();
        }
        if let Some((p, label)) = next {
            self.session.name_step(label, play_step_glyph(label));
            self.commit_edit(Transaction(vec![Operation::SetPlay { id, play: p }]));
        }
    }

    /// The Prototype card's *Dragging*: whether the layer follows the drag, its
    /// axis and range, its snap points as offsets from where it is drawn (the
    /// drawn place first, renamable and never removed), its release, and how it
    /// settles. The points come before *Release*, whose *Snaps* waits on one.
    /// While it follows, a drawing heads the section, lighting `lit`, the part
    /// the last-touched control sets; answers the part a control here touched.
    pub(super) fn dragging_section(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        play: &LayerPlay,
        w: f32,
        lit: Option<pic::DragPart>,
        next: &mut Option<(LayerPlay, &'static str)>,
    ) -> Option<pic::DragPart> {
        if !self.card_fold(ui, FoldKey::Other("Prototype dragging"), "Dragging") {
            return None;
        }
        let mut touch = None;
        let part_lit = |p: pic::DragPart| lit == Some(p);
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            let on = play.follow.is_some();
            if let Some(f) = &play.follow {
                let mut points = vec![(f.drawn_name().to_string(), 0.0, 0.0)];
                points.extend(
                    f.points
                        .iter()
                        .map(|k| (k.value.name.clone(), k.value.x, k.value.y)),
                );
                let drawn = pic::DragPicture {
                    axis: f.axis,
                    range: f.range,
                    release: f.release,
                    points: &points,
                };
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(w, pic::PICTURE_H), egui::Sense::hover());
                pic::paint_dragging(&ui.painter_at(rect), rect, &drawn, lit);
                ui::readout_line(ui, w, ui::READOUT_H, &pic::dragging_sentence(&drawn));
            }
            if ui::switch_row(ui, "Follows the drag", on)
                .on_hover_text("While playing, the layer moves with a drag that starts on it")
                .clicked()
            {
                let mut p = play.clone();
                p.follow = match on {
                    true => None,
                    false => Some(Follow::default()),
                };
                *next = Some((p, "Dragging"));
            }
            let Some(f) = play.follow.clone() else {
                return;
            };
            let with = |g: &dyn Fn(&mut Follow)| {
                let mut p = play.clone();
                if let Some(f) = &mut p.follow {
                    g(f);
                }
                p
            };
            // In *Scrolling*'s words and order; `None` reads as both, so it is
            // not offered.
            labelled_part(ui, "Axis", part_lit(pic::DragPart::Axis), |ui| {
                let axes = [
                    ScrollAxis::Vertical,
                    ScrollAxis::Horizontal,
                    ScrollAxis::Both,
                ];
                let cur = axes.iter().position(|a| *a == f.axis).unwrap_or(2);
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    |_| true,
                    |i| match i {
                        0 => "Moves up and down only",
                        1 => "Moves across only",
                        _ => "Moves any way it is dragged",
                    },
                    |p, i, r, on| {
                        ui::segment_label(p, r, ["Vertical", "Horizontal", "Both"][i], on)
                    },
                );
                if pick.is_some() {
                    touch = Some(pic::DragPart::Axis);
                }
                if let Some(i) = pick.filter(|i| *i != cur) {
                    *next = Some((with(&|f| f.axis = axes[i]), "Dragging"));
                }
            });
            labelled_part(ui, "Range", part_lit(pic::DragPart::Range), |ui| {
                let ranges = [FollowRange::Free, FollowRange::Parent, FollowRange::Points];
                let cur = ranges.iter().position(|r| *r == f.range).unwrap_or(0);
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    |_| true,
                    |i| match i {
                        0 => "Goes wherever it is dragged",
                        1 => "Its box stays inside its parent's",
                        _ => "Between its outermost snap points",
                    },
                    |p, i, r, on| {
                        ui::segment_label(p, r, ["Free", "Within parent", "Snap points"][i], on)
                    },
                );
                if pick.is_some() {
                    touch = Some(pic::DragPart::Range);
                }
                if let Some(i) = pick.filter(|i| *i != cur) {
                    *next = Some((with(&|f| f.range = ranges[i]), "Dragging"));
                }
            });
            labelled_part(ui, "Snap points", part_lit(pic::DragPart::Points), |ui| {
                // Where it is drawn: renamed like the others, never removed.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    let name_w = w - ui::CONTROL_H - COL;
                    let tip = Some("The point where the layer is drawn");
                    if let Some(name) =
                        self.point_name_field(ui, (id, None), f.drawn_name(), name_w, tip)
                    {
                        let drawn = (name != DRAWN_POINT).then_some(name);
                        *next = Some((with(&|f| f.drawn = drawn.clone()), "Rename snap point"));
                    }
                    ui.add_enabled_ui(false, |ui| {
                        ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                    })
                    .inner
                    .on_disabled_hover_text("Where the layer is drawn is always a point");
                });
                let mut gone = None;
                for k in &f.points {
                    self.drag_point_row(ui, id, play, k, w, &mut gone);
                }
                if let Some(p) = gone {
                    touch = Some(pic::DragPart::Points);
                    *next = Some((
                        with(&|f| f.points.retain(|k| k.id != p)),
                        "Remove snap point",
                    ));
                }
                if ui::field_button(ui, icon::PLUS, ui::CONTROL_H, FieldButton::Off)
                    .on_hover_text("Add a snap point")
                    .clicked()
                {
                    touch = Some(pic::DragPart::Points);
                    let item = self.session.ids.mint_item();
                    let point = new_drag_point(&f);
                    *next = Some((
                        with(&|f| f.points.push(Keyed::new(item, point.clone()))),
                        "Add snap point",
                    ));
                }
                // A press anywhere in the rows touches them: a name, an X or Y
                // being typed or scrubbed included.
                if pressed_in(ui, ui.min_rect()) {
                    touch = Some(pic::DragPart::Points);
                }
            });
            labelled_part(ui, "Release", part_lit(pic::DragPart::Release), |ui| {
                let releases = [Release::Stays, Release::Returns, Release::Snaps];
                let cur = releases.iter().position(|r| *r == f.release).unwrap_or(0);
                let has_points = !f.points.is_empty();
                let pick = ui::segmented_tipped(
                    ui,
                    w,
                    ui::SEGMENT_CELL_H,
                    3,
                    cur,
                    |i| i != 2 || has_points,
                    |i| match (i, has_points) {
                        (0, _) => "Stays where it is let go",
                        (1, _) => "Goes back to where it is drawn",
                        (_, false) => "Add a snap point first",
                        _ => {
                            "Settles on the nearest point, or the next a quick release throws it to"
                        }
                    },
                    |p, i, r, on| ui::segment_label(p, r, ["Stays", "Returns", "Snaps"][i], on),
                );
                if pick.is_some() {
                    touch = Some(pic::DragPart::Release);
                }
                if let Some(i) = pick.filter(|i| *i != cur) {
                    *next = Some((with(&|f| f.release = releases[i]), "Dragging"));
                }
            });
            // How it moves after a release: back into its range, home, or onto a
            // point. The transition's timing rows, without a kind or a side; dim
            // while nothing settles, free and staying where it is let go.
            let still = f.range == FollowRange::Free && f.release == Release::Stays;
            labelled_part(ui, "Settle", part_lit(pic::DragPart::Settle), |ui| {
                let why = "Nothing settles: it goes anywhere and stays where it is let go";
                let fields = ui::disable_unless_why(ui, !still, why, |ui| {
                    self.timing_fields(ui, ("settle", id), f.settle, w, false)
                });
                if fields.inner.is_some() || pressed_in(ui, fields.response.rect) {
                    touch = Some(pic::DragPart::Settle);
                }
                if let Some(t) = fields.inner {
                    *next = Some((with(&|f| f.settle = t), "Dragging"));
                }
            });
        });
        touch
    }

    /// The Prototype card's *With the scroll*: the scrolling frame the effect
    /// follows (the nearest above the layer unless one is picked), the range of
    /// its offset the effect spans, and a row per property with its value at
    /// each end. Dim on a layer whose screen has no scrolling frame.
    pub(super) fn scroll_effect_section(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        play: &LayerPlay,
        w: f32,
        next: &mut Option<(LayerPlay, &'static str)>,
    ) {
        if !self.card_fold(
            ui,
            FoldKey::Other("Prototype scroll effect"),
            "With the scroll",
        ) {
            return;
        }
        let doc = &self.session.doc;
        // The layer's own scroll is not one it can follow.
        let options: Vec<NodeId> = scrolling_frames(doc, id)
            .into_iter()
            .filter(|f| *f != id)
            .collect();
        let above = |f: NodeId| doc.ancestors(id).any(|x| x == f);
        // Those above come first, nearest first.
        let nearest = options.first().copied().filter(|f| above(*f));
        let with = |e: Option<ScrollEffect>| {
            let mut p = play.clone();
            p.scroll_effect = e;
            p
        };
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
            let Some(e) = play.scroll_effect.clone() else {
                let pick = ui
                    .add_enabled_ui(!options.is_empty(), |ui| {
                        scroll_prop_menu(ui, &ScrollProp::ALL, |r| {
                            r.on_hover_text("Add a property that follows the scroll")
                                .on_disabled_hover_text("No frame on the screen scrolls")
                        })
                    })
                    .inner;
                if let Some(p) = pick {
                    *next = Some((
                        with(Some(ScrollEffect {
                            // The nearest frame above, or else the screen's first.
                            frame: match nearest {
                                Some(_) => None,
                                None => options.first().copied(),
                            },
                            from: 0.0,
                            to: NEW_EFFECT_SPAN,
                            props: vec![new_effect_ends(p)],
                        })),
                        "Add scroll effect",
                    ));
                }
                return;
            };
            let tx = |e: ScrollEffect| {
                Transaction(vec![Operation::SetPlay {
                    id,
                    play: with(Some(e)),
                }])
            };
            let shown = match e.frame {
                Some(f) => Some(mastik_core::prototype::resolve_target(
                    &self.session.doc,
                    id,
                    f,
                )),
                None => nearest,
            };
            let doc = &self.session.doc;
            let combo = ui::labelled(ui, "Frame", |ui| {
                layer_combo(
                    ui,
                    doc,
                    ("effect-frame", id),
                    Some(icon::FRAME),
                    shown,
                    &options,
                    w,
                )
            });
            if let Some(f) = combo {
                let mut e2 = e.clone();
                e2.frame = Some(f);
                *next = Some((with(Some(e2)), "Scroll effect"));
            }
            // A field `fw` wide over one number of the effect, `k` its shown
            // scale. A length scrubs at the Transform card's X and Y speed.
            let field = |app: &mut Self,
                         ui: &mut egui::Ui,
                         key: (usize, bool),
                         fw: f32,
                         prefix: &'static str,
                         suffix: &'static str,
                         value: f64,
                         k: f64,
                         set: &dyn Fn(&mut ScrollEffect, f64)| {
                let rid = ui.scope_id().with(("effect", key));
                let mut v = value * k;
                if let Some(x) = app.proto.scrub.filter(|(i, _)| *i == rid) {
                    v = x.1;
                }
                let speed = if suffix == "px" { 0.5 } else { 1.0 };
                let resp = ui::value_field_suffixed(
                    ui,
                    egui::vec2(fw, ui::CONTROL_H),
                    Prefix::Text(prefix),
                    (!suffix.is_empty()).then_some(ui::Suffix {
                        text: suffix,
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut v,
                    Scrub::whole(speed),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .0;
                let v = v.round();
                let t = match (v / k - value).abs() > 1e-9 {
                    true => {
                        let mut e2 = e.clone();
                        set(&mut e2, v / k);
                        tx(e2)
                    }
                    false => Transaction::default(),
                };
                app.proto_valve(rid, v, &resp, "Scroll effect", icon::INTERACTION, t);
            };
            let half = (w - COL) / 2.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = COL;
                field(
                    self,
                    ui,
                    (usize::MAX, false),
                    half,
                    "From",
                    "px",
                    e.from,
                    1.0,
                    &|e, v| e.from = v,
                );
                field(
                    self,
                    ui,
                    (usize::MAX, true),
                    half,
                    "To",
                    "px",
                    e.to,
                    1.0,
                    &|e, v| e.to = v,
                );
            });
            // A property under its name, its values at the effect's *From* and
            // *To* side by side, then its `×`.
            let mut gone = None;
            let pw = (w - ui::CONTROL_H - 2.0 * COL) / 2.0;
            for (i, p) in e.props.iter().enumerate() {
                let (word, suffix, k) = scroll_prop_words(p.prop);
                ui::labelled(ui, word, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = COL;
                        field(
                            self,
                            ui,
                            (i, false),
                            pw,
                            "From",
                            suffix,
                            p.start,
                            k,
                            &|e, v| e.props[i].start = v,
                        );
                        field(self, ui, (i, true), pw, "To", suffix, p.end, k, &|e, v| {
                            e.props[i].end = v
                        });
                        if ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                            .on_hover_text("Remove this property")
                            .clicked()
                        {
                            gone = Some(i);
                        }
                    });
                });
            }
            if let Some(i) = gone {
                let mut e2 = e.clone();
                e2.props.remove(i);
                let left = (!e2.props.is_empty()).then_some(e2);
                *next = Some((with(left), "Remove scroll effect"));
            }
            let missing: Vec<ScrollProp> = ScrollProp::ALL
                .into_iter()
                .filter(|p| !e.props.iter().any(|x| x.prop == *p))
                .collect();
            if !missing.is_empty()
                && let Some(p) =
                    scroll_prop_menu(ui, &missing, |r| r.on_hover_text("Add a property"))
            {
                let mut e2 = e.clone();
                e2.props.push(new_effect_ends(p));
                *next = Some((with(Some(e2)), "Add scroll effect"));
            }
        });
    }

    /// One snap point's row: its name, then its offset across and down.
    pub(super) fn drag_point_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        play: &LayerPlay,
        k: &Keyed<DragPoint>,
        w: f32,
        gone: &mut Option<ItemId>,
    ) {
        let set = |g: &dyn Fn(&mut DragPoint)| {
            let mut p = play.clone();
            if let Some(f) = &mut p.follow
                && let Some(x) = f.points.iter_mut().find(|x| x.id == k.id)
            {
                g(&mut x.value);
            }
            Transaction(vec![Operation::SetPlay { id, play: p }])
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL;
            let name_w = w - ui::CONTROL_H - COL;
            if let Some(name) =
                self.point_name_field(ui, (id, Some(k.id)), &k.value.name, name_w, None)
            {
                self.session
                    .name_step("Rename snap point", icon::CROSSHAIR_SIMPLE);
                self.commit_edit(set(&|p| p.name = name.clone()));
            }
            if ui::field_button(ui, icon::X, ui::CONTROL_H, FieldButton::Off)
                .on_hover_text("Remove this snap point")
                .clicked()
            {
                *gone = Some(k.id);
            }
        });
        // A drag of its ghost on the canvas shows here as it goes.
        let mark = ProtoMark::Point {
            node: id,
            point: k.id,
        };
        let live = self
            .proto_mark_value(mark)
            .unwrap_or(mastik_core::kurbo::Vec2::new(k.value.x, k.value.y));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COL;
            let half = (w - COL) / 2.0;
            let mut held = None;
            for (axis, label) in [(true, "X"), (false, "Y")] {
                let rid = ui.scope_id().with(("point", k.id, axis));
                let mut v = if axis { live.x } else { live.y };
                if let Some(x) = self.proto.scrub.filter(|(i, _)| *i == rid) {
                    v = x.1;
                }
                // The Transform card's X and Y scrub speed, whole units kept.
                let resp = ui::value_field_suffixed(
                    ui,
                    egui::vec2(half, ui::CONTROL_H),
                    Prefix::Text(label),
                    None,
                    &mut v,
                    Scrub::whole(0.5),
                    |d| d.custom_formatter(ui::number(0)),
                )
                .0;
                let v = v.round();
                if crate::ui::engaged(&resp) {
                    held = Some(match axis {
                        true => mastik_core::kurbo::Vec2::new(v, live.y),
                        false => mastik_core::kurbo::Vec2::new(live.x, v),
                    });
                }
                let tx = match v != (if axis { k.value.x } else { k.value.y }) {
                    true => set(&|p| match axis {
                        true => p.x = v,
                        false => p.y = v,
                    }),
                    false => Transaction::default(),
                };
                self.proto_valve(rid, v, &resp, "Move snap point", icon::CROSSHAIR_SIMPLE, tx);
            }
            match held {
                Some(v) => self.proto.held_point = Some((k.id, v)),
                None if self.proto.held_point.is_some_and(|(p, _)| p == k.id) => {
                    self.proto.held_point = None;
                }
                None => {}
            }
        });
    }

    /// A snap point's name field, `point` naming the layer and the point (`None`
    /// for where it is drawn).
    pub(super) fn point_name_field(
        &mut self,
        ui: &mut egui::Ui,
        point: (NodeId, Option<ItemId>),
        current: &str,
        w: f32,
        tip: Option<&str>,
    ) -> Option<String> {
        let key = DraftKey::PointName(point.0, point.1);
        self.name_draft_field(ui, key, current, w, "Name", tip)
    }

    /// A name field typed into a `ui::Draft` under `key`, so `Escape` gives the
    /// typing up: a snap point's and a flow's. Answers a new, non-empty name,
    /// trimmed, on a committing defocus.
    pub(super) fn name_draft_field(
        &mut self,
        ui: &mut egui::Ui,
        key: DraftKey,
        current: &str,
        w: f32,
        hint: &str,
        tip: Option<&str>,
    ) -> Option<String> {
        let ctx = ui.ctx().clone();
        let mut text = ui::Draft::live(&mut self.proto.draft, &ctx, key)
            .map_or(current.to_string(), |d| d.text.clone());
        let mut resp = ui::text_field(ui, egui::vec2(w, ui::CONTROL_H), &mut text, hint);
        if let Some(tip) = tip {
            resp = resp.on_hover_text(tip);
        }
        let typed = ui::Draft::follow(&mut self.proto.draft, &resp, key, &text)?;
        new_name(&typed, current)
    }
}
