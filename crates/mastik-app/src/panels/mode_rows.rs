//! A frame's or a page's mode rows in its identity card, the *Widths* fold under
//! a main's, and the *Mode* menu a row opens.

use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use crate::ui::{self, MENU_ROW_H};
use eframe::egui;
use mastik_core::variable::{self as var, CollectionId, Mode, ModeId};
use mastik_core::{Document, NodeId, Operation, Transaction};

/// Whether *Inherit* on `id`'s row for collection `c` means *By width*: `c` is
/// picked by width and `id` is a page, or a top-level frame whose page sets no
/// mode of `c`. A page has no width, so on it the choice leaves each top-level
/// frame to pick its own.
pub(crate) fn width_inherits(doc: &Document, id: NodeId, c: CollectionId) -> bool {
    let Some(col) = doc.variables().collection(c).filter(|c| c.by_width()) else {
        return false;
    };
    if doc.is_page(id) {
        return true;
    }
    doc.picks_by_width(id)
        && doc
            .get(id)
            .and_then(|n| n.parent())
            .and_then(|p| doc.get(p))
            .is_some_and(|page| !page.modes().iter().any(|m| col.has(*m)))
}

/// Whether `id`'s width queries are its own to edit, so its mode rows offer
/// *By width* beside *Inherit* and the *Widths* fold: a main, or a frame that
/// holds a query and follows no main — a detached instance keeps its main's,
/// and must be able to let them go.
pub(crate) fn node_is_main(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| n.component() || (n.link().is_none() && !n.queries().is_empty()))
}

/// The collections a frame's identity card gives a mode row: the one a
/// document with one collection has, once it has a mode; else each with two or
/// more modes — one mode has nothing to choose.
pub(crate) fn mode_rows(t: &mastik_core::Variables) -> Vec<CollectionId> {
    if !t.has_collections() {
        return match t.first_collection().modes.is_empty() {
            true => Vec::new(),
            false => vec![t.first_collection().id],
        };
    }
    t.collections()
        .iter()
        .filter(|c| c.modes.len() > 1)
        .map(|c| c.id)
        .collect()
}

impl MastikApp {
    /// A frame's or a page's mode rows, in its identity card under its name
    /// (D1038 (a); §15 D1042): one *Mode* row, or one per collection
    /// ([`mode_rows`]) under a *Modes* eyebrow, each labelled by its collection.
    pub(crate) fn frame_mode_row(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let doc = &self.session.doc;
        let Some(node) = doc.get(id) else { return };
        if !doc.is_page(id) && !matches!(node.kind(), mastik_core::NodeKind::Artboard { .. }) {
            return;
        }
        let table = doc.variables();
        let rows = mode_rows(table);
        match rows.as_slice() {
            [] => {}
            [c] => self.collection_mode_row(ui, id, *c, "Mode", 48.0),
            many => {
                let named: Vec<(CollectionId, String)> = many
                    .iter()
                    .filter_map(|c| Some((*c, table.collection(*c)?.name.clone())))
                    .collect();
                ui.scope(|ui| {
                    ui::block_eyebrow(ui, "Modes");
                    ui.add_space(ui::SECTION_LABEL_GAP - ui.spacing().item_spacing.y);
                    for (c, name) in named {
                        self.collection_mode_row(ui, id, c, &name, 74.0);
                    }
                });
            }
        }
    }

    /// One mode row of frame `id` for collection `c`, labelled `label` in a
    /// `label_w` column: set, the mode reads bright; inherited, dim and naming
    /// its source — *Light · from Hero / Desktop*, *Dark · from page*, *Light ·
    /// default*. A click opens the menu, *Inherit* first.
    fn collection_mode_row(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        c: CollectionId,
        row_label: &str,
        label_w: f32,
    ) {
        let doc = &self.session.doc;
        let Some(node) = doc.get(id) else { return };
        let page = doc.is_page(id);
        let table = doc.variables();
        let owner = var::ModeOwner::Collection(c);
        let by_width = width_inherits(doc, id, c);
        // A width query over `c` on this frame: its contents pick by its width.
        let query = node.query_of(table, owner).cloned();
        let (value, suffix, set) = match node.mode_of(table, owner).and_then(|m| table.mode(m)) {
            Some(m) => (m.name.clone(), None, true),
            None if query.is_some() => {
                let picked = query.as_ref().and_then(|q| doc.query_pick(id, q));
                let Some(m) = picked.and_then(|m| table.mode(m)) else {
                    return;
                };
                (m.name.clone(), Some("· by width".to_string()), false)
            }
            // A page has no width: each of its top-level frames picks its own.
            None if by_width && page => ("By width".to_string(), None, false),
            None if by_width => {
                let Some(m) = doc.width_mode(id).and_then(|m| table.mode(m)) else {
                    return;
                };
                (m.name.clone(), Some("· by width".to_string()), false)
            }
            None => {
                let Some((m, from)) = doc.inherited_mode(id, c) else {
                    return;
                };
                let name = table.mode(m).map(|m| m.name.clone()).unwrap_or_default();
                let from = match from.and_then(|f| doc.get(f)) {
                    Some(f) if doc.is_page(f.id()) => "· from page".into(),
                    Some(f) => format!("· from {}", crate::private::layer(doc, f.id())),
                    None => "· default".into(),
                };
                (name, Some(from), false)
            }
        };
        let open = self
            .vars
            .mode_menu
            .is_some_and(|(n, x, _)| n == id && x == c);
        // **On an instance a mode the copy sets is an override** (D1038 (a), §15
        // D1048, D1042's *Fix*): the label bright with D981's dot, ↺ in its place
        // while the pointer is on the row, a click on it the main's mode back —
        // a field's mark, the label being this row's. The field written is the
        // frame's whole set; the row compares its own collection's mode in it.
        let of = |set: &Vec<ModeId>| {
            set.iter()
                .copied()
                .find(|m| table.owner_of(*m) == Some(owner))
        };
        let mark = self.sub_mark(
            &[id],
            |op| match op {
                mastik_core::Operation::SetModes { modes, .. } => Some(modes.clone()),
                _ => None,
            },
            |n| Some(n.modes().to_vec()),
            of,
            |set, v| *set = var::with_mode(table, set, owner, v),
            |id, modes| mastik_core::Operation::SetModes { id, modes },
            |v| match v.and_then(|m| table.mode(m)) {
                Some(m) => m.name.clone(),
                None => "Inherit".into(),
            },
        );
        let mut reset = false;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let over = ui.rect_contains_pointer(egui::Rect::from_min_size(
                ui.cursor().min,
                egui::vec2(ui.available_width(), ui::CONTROL_H),
            ));
            let sense = match mark {
                Some(_) => egui::Sense::click(),
                None => egui::Sense::hover(),
            };
            let (label, lresp) = ui.allocate_exact_size(egui::vec2(label_w, ui::CONTROL_H), sense);
            match &mark {
                Some(_) if over => {
                    ui.painter().text(
                        label.left_center() + egui::vec2(6.0, 0.0),
                        egui::Align2::CENTER_CENTER,
                        icon::ARROW_COUNTER_CLOCKWISE,
                        theme::icon_font(13.0),
                        color::text(),
                    );
                }
                Some(_) => {
                    let g = ui.painter().text(
                        label.left_center(),
                        egui::Align2::LEFT_CENTER,
                        row_label,
                        egui::FontId::proportional(ui::CAPTION_PT),
                        theme::text::strong(),
                    );
                    ui::override_dot(ui.painter(), egui::pos2(g.right() + 5.0, g.center().y));
                }
                None => {
                    ui.painter().text(
                        label.left_center(),
                        egui::Align2::LEFT_CENTER,
                        row_label,
                        egui::FontId::proportional(ui::CAPTION_PT),
                        theme::text::dim(),
                    );
                }
            }
            if let Some(m) = &mark {
                reset = lresp.on_hover_text(&m.tip).clicked();
            }
            let w = ui.available_width();
            // A dropdown's face: open, it wears the `accent_700` border.
            let state = match open {
                true => ui::FieldButton::Set,
                false => ui::FieldButton::Off,
            };
            let (rect, resp, _) = ui::button_face(ui, egui::vec2(w, ui::CONTROL_H), state);
            let p = ui.painter();
            let ink = if set {
                color::text()
            } else {
                theme::text::muted()
            };
            let galley = p.layout_no_wrap(value, egui::FontId::proportional(ui::CONTROL_PT), ink);
            let x = rect.left() + ui::FIELD_PAD_X;
            let gw = galley.size().x;
            p.galley(
                egui::pos2(x, rect.center().y - galley.size().y / 2.0),
                galley,
                ink,
            );
            if let Some(s) = suffix {
                p.text(
                    egui::pos2(x + gw + 5.0, rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    s,
                    egui::FontId::proportional(ui::CAPTION_PT),
                    theme::text::faint(),
                );
            }
            p.text(
                egui::pos2(rect.right() - ui::FIELD_PAD_X, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                icon::CARET_DOWN,
                crate::theme::icon_font(ui::COMBO_CHEVRON_PT),
                ui::combo_chevron_ink(),
            );
            let resp = resp.on_hover_text(match (page, set) {
                (false, false) if query.is_some() => {
                    "Picked by this component's width — each instance picks by its own"
                }
                (false, false) if by_width => {
                    "Picked by this frame's width — pick a mode to set one whatever its width"
                }
                (true, false) if by_width => {
                    "Each top-level frame on this page picks its mode from its width"
                }
                (false, true) => "The mode this frame sets for itself and everything in it",
                (false, false) => {
                    "Inherited — pick a mode to set one for this frame and everything in it"
                }
                (true, true) => {
                    "The mode every frame on this page reads in, unless it sets its own"
                }
                (true, false) => {
                    "The document's default — pick a mode for every frame on this page"
                }
            });
            if resp.clicked() {
                self.vars.mode_menu = if open { None } else { Some((id, c, rect)) };
            }
        });
        self.reset_marked(reset, &mark);
        if let Some(q) = query {
            // Measured empty, as CSS measures a container: a width from its
            // content is only its padding, rarely what was meant.
            let hugs = self
                .session
                .doc
                .get(id)
                .is_some_and(|n| n.item().width_from_content());
            if hugs {
                ui.label(
                    egui::RichText::new("Measured empty, so its width is only its padding")
                        .size(ui::SMALL_PT)
                        .color(color::warn()),
                );
            }
            if node_is_main(&self.session.doc, id) {
                self.widths_fold(ui, id, c, &q);
            }
        }
    }

    /// The *Widths* fold under a main's mode row while it picks by width: a
    /// field per mode after the first, its minimum width, labelled with the
    /// mode's name. A drag holds a draft committed when it ends; a typed width
    /// lands on `Enter` or defocus, one step *Breakpoint*; a refusal is said on
    /// the status line.
    fn widths_fold(
        &mut self,
        ui: &mut egui::Ui,
        id: NodeId,
        c: CollectionId,
        q: &var::Breakpoints,
    ) {
        let key = (id, c);
        let open = !self.vars.widths_folded.contains(&key);
        // A fold inside a card: `fold_rule`, not a pane's `fold_head`.
        if ui::fold_rule(ui, "Widths", open, 0).clicked() {
            match open {
                true => self.vars.widths_folded.insert(key),
                false => self.vars.widths_folded.remove(&key),
            };
        }
        if !open {
            return;
        }
        // Narrowest first, by the query's own widths: a mode moved in its
        // collection keeps its place here.
        let modes: Vec<Mode> = var::query_order(
            self.session.doc.variables(),
            var::ModeOwner::Collection(c),
            q,
        )
        .into_iter()
        .map(|(id, name)| Mode { id, name })
        .collect();
        let Some(first) = modes.first() else { return };
        ui.label(
            egui::RichText::new(format!("{} below {}", first.name, {
                modes
                    .get(1)
                    .and_then(|m| q.get(&m.id))
                    .map_or_else(String::new, |w| var::px(*w))
            }))
            .size(ui::SMALL_PT)
            .color(theme::text::dim()),
        );
        // The width being dragged lives in `InFlight`, so Escape mid-scrub
        // cancels it there and goes no further down its ladder.
        let cancelled = self.gesture_cancelled;
        if cancelled {
            self.in_flight.breakpoint_draft = None;
        }
        let mut commit: Option<(ModeId, f64)> = None;
        for m in &modes[1..] {
            let Some(min) = q.get(&m.id).copied() else {
                continue;
            };
            let mut w = match self.in_flight.breakpoint_draft {
                Some((n, mode, w)) if n == id && mode == m.id => w,
                _ => min,
            };
            let done = ui::labelled(ui, &m.name, |ui| {
                let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
                let (resp, _) = ui::value_field_suffixed(
                    ui,
                    size,
                    ui::Prefix::Icon(icon::DEVICES),
                    Some(ui::Suffix {
                        text: "px",
                        clickable: false,
                        tooltip: "",
                    }),
                    &mut w,
                    ui::Scrub::whole(0.5).range(0.0..=f64::from(u16::MAX)),
                    |d| d.custom_formatter(ui::number(2)),
                );
                let resp = resp.on_hover_text(format!("{} from this width up", m.name));
                // `changed()` fires on each typed digit; the width lands once.
                let done = resp.drag_stopped() || ui::defocus_commits(&resp);
                if !done && resp.changed() {
                    self.in_flight.breakpoint_draft = Some((id, m.id, w));
                }
                done
            });
            if done && !cancelled {
                self.in_flight.breakpoint_draft = None;
                commit = Some((m.id, w));
            }
        }
        if let Some((mode, w)) = commit {
            match var::query_width_ops(&self.session.doc, id, mode, w) {
                Ok(ops) if ops.is_empty() => {}
                Ok(ops) => {
                    self.session.name_step("Breakpoint", icon::DEVICES);
                    self.commit_edit(Transaction(ops));
                }
                Err(why) => self.session.info(why),
            }
        }
    }

    /// The *Mode* menu of one collection: *Inherit* with the mode it would
    /// inherit, then each of its modes, the frame's own checked. One pick is one
    /// `SetModes`, every other collection's mode kept.
    pub(crate) fn mode_menu_ui(&mut self, ctx: &egui::Context) {
        let Some((id, c, under)) = self.vars.mode_menu else {
            return;
        };
        // One Escape closes the menu alone, never the card it hangs from.
        if ui::popup_escaped(ctx) {
            self.vars.mode_menu = None;
            return;
        }
        let doc = &self.session.doc;
        let Some(node) = doc.get(id) else {
            self.vars.mode_menu = None;
            return;
        };
        let table = doc.variables();
        let Some(col) = table.collection(c) else {
            self.vars.mode_menu = None;
            return;
        };
        let modes: Vec<Mode> = col.modes.clone();
        let owner = var::ModeOwner::Collection(c);
        let current = node.mode_of(table, owner);
        let set = node.modes().to_vec();
        // On a top-level frame or a page of a collection picked by width,
        // *Inherit* is *By width*, naming the mode the frame picks now.
        let by_width = width_inherits(doc, id, c);
        let inherits = match by_width {
            true => doc.width_mode(id),
            false => doc.inherited_mode(id, c).map(|(m, _)| m),
        }
        .and_then(|m| table.mode(m))
        .map(|m| m.name.clone());
        // A width query over `c` on this frame — a main's own, or its instance's
        // following it — and whether this frame is the main that sets one.
        let query = node.query_of(table, owner).cloned();
        let main = node_is_main(doc, id);
        let refusal = var::why_no_query(doc, id);
        let picked = query
            .as_ref()
            .and_then(|q| doc.query_pick(id, q))
            .and_then(|m| table.mode(m))
            .map(|m| m.name.clone());
        // The accelerators: this frame's own widths while it queries, else the
        // collection's; the first mode has none.
        let widths: Vec<Option<String>> = modes
            .iter()
            .map(|m| {
                match &query {
                    Some(q) => q.get(&m.id).copied(),
                    None => col.min_width(m.id),
                }
                .filter(|w| *w > 0.0)
                .map(|w| format!("≥{}", var::px(w)))
            })
            .collect();
        let w = under.width().max(200.0);
        // *Inherit*, *By width* or both, a rule, then one row per mode.
        let heads = if main { 2 } else { 1 };
        let size = egui::vec2(w, ui::menu_height(modes.len() + heads, 1));
        let pos = ui::dropdown_place(ctx, under, size, ui::PopupGap::Menu);
        /// What a row of this menu picks.
        enum Pick {
            Inherit,
            ByWidth,
            Mode(ModeId),
        }
        let mut pick: Option<Pick> = None;
        let rect = egui::Area::new(egui::Id::unique("frame-mode-menu"))
            .order(egui::Order::Tooltip)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                ui::menu_frame(ui::MENU_PAD).show(ui, |ui| {
                    ui.set_width(ui::menu_inner_w(w, ui::MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    if main {
                        // A main keeps both: inheriting from around it is still a
                        // real choice there.
                        let inherit = ui::MenuRow::new(icon::ARROW_ELBOW_LEFT_UP, "Inherit")
                            .accel(inherits.as_deref())
                            .selected(current.is_none() && query.is_none());
                        if ui::menu_row(ui, inherit, MENU_ROW_H).clicked() {
                            pick = Some(Pick::Inherit);
                        }
                        let row = ui::MenuRow::new(icon::DEVICES, "By width")
                            .accel(picked.as_deref())
                            .selected(current.is_none() && query.is_some())
                            .enabled(refusal.is_none());
                        let resp = ui::menu_row(ui, row, MENU_ROW_H);
                        let resp = match refusal {
                            Some(why) => resp.on_disabled_hover_text(why),
                            None => resp.on_hover_text(
                                "Picked by this component's width — each instance picks by its own",
                            ),
                        };
                        if refusal.is_none() && resp.clicked() {
                            pick = Some(Pick::ByWidth);
                        }
                    } else {
                        let row = match (query.is_some(), by_width) {
                            (true, _) => {
                                ui::MenuRow::new(icon::DEVICES, "By width").accel(picked.as_deref())
                            }
                            (false, true) => ui::MenuRow::new(icon::DEVICES, "By width")
                                .accel(inherits.as_deref()),
                            (false, false) => {
                                ui::MenuRow::new(icon::ARROW_ELBOW_LEFT_UP, "Inherit")
                                    .accel(inherits.as_deref())
                            }
                        }
                        .selected(current.is_none());
                        if ui::menu_row(ui, row, MENU_ROW_H).clicked() {
                            pick = Some(Pick::Inherit);
                        }
                    }
                    ui::menu_sep(ui);
                    for (m, width) in modes.iter().zip(&widths) {
                        let row = ui::MenuRow::new(icon::MODE, &m.name)
                            .accel(width.as_deref())
                            .selected(current == Some(m.id));
                        if ui::menu_row(ui, row, MENU_ROW_H).clicked() {
                            pick = Some(Pick::Mode(m.id));
                        }
                    }
                });
            })
            .response
            .rect;
        if let Some(pick) = pick {
            self.vars.mode_menu = None;
            let doc = &self.session.doc;
            let t = doc.variables();
            let pin = |mode: Option<ModeId>| -> Vec<Operation> {
                match mode == current {
                    true => Vec::new(),
                    false => vec![Operation::SetModes {
                        id,
                        modes: var::with_mode(t, &set, owner, mode),
                    }],
                }
            };
            // On a main, *Inherit* and a mode each end the query; on any other
            // frame the query, an instance's following its main, is left alone.
            let unquery = || match main {
                true => var::query_ops(doc, id, owner, false).unwrap_or_default(),
                false => Vec::new(),
            };
            let (ops, step) = match pick {
                Pick::Inherit => ([pin(None), unquery()].concat(), ("Mode", icon::MODE)),
                Pick::Mode(m) => ([pin(Some(m)), unquery()].concat(), ("Mode", icon::MODE)),
                Pick::ByWidth => match var::query_ops(doc, id, owner, true) {
                    Ok(ops) => (ops, ("By width", icon::DEVICES)),
                    Err(why) => {
                        self.session.info(why);
                        return;
                    }
                },
            };
            if !ops.is_empty() {
                self.session.name_step(step.0, step.1);
                self.commit_edit(Transaction(ops));
            }
            return;
        }
        let away = ctx.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|p| !rect.contains(p) && !under.contains(p))
        });
        // Claimed only by a menu still open, so a press after a pick reaches
        // what lies under it.
        if away {
            self.vars.mode_menu = None;
        } else {
            ui::keep_escape(ctx);
        }
    }
}
