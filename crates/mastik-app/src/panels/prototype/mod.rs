//! Prototype mode's inspector cards (`docs/design/prototyping-authoring.md`): a
//! layer's interactions, its play settings, and with nothing selected the page's
//! flows and prototype settings. Every edit is one transaction on the saved model
//! (`mastik_core::prototype`); nothing here plays.

use super::inspector::{FRAME_PRESETS, carried_unit, identity_card, identity_glyph};
use super::paint::{self, PaintSlot};
use super::proto_picture::{self as pic, Gesture};
use super::{Card, ClickAway, FoldKey, binding, component, dismissed_by_click, press_began_away};
use crate::app::MastikApp;
use crate::gesture::Drag;
use crate::session::Workspace;
use crate::theme::{self, color, icon};
use crate::ui::{self, FieldButton, Prefix, Scrub, escaped, interacting};
use eframe::egui;
use mastik_core::id::NodeId;
use mastik_core::item::{ItemId, Keyed};
use mastik_core::list::DataSetId;
use mastik_core::prototype::expr::Ref;
use mastik_core::prototype::{
    Action, Branch, CellWrite, DRAWN_POINT, Direction, DragPoint, DropAt, Easing, EffectEnds, Expr,
    Flow, Follow, FollowRange, Going, Input, LayerPlay, ModeScope, OverlayPosition,
    OverlaySettings, PagePlay, Pin, Reaction, Release, RowEnd, Scaling, ScrollAxis, ScrollEffect,
    ScrollProp, Side, Snap, SnapAlign, Timing, Transition, TransitionKind, Trigger, VarChange,
    WhichRow,
};
use mastik_core::variable::{Cell, ModeId, ModeOwner, Switchable, VarId, VarKind, Variable};
use mastik_core::{Document, NodeKind, Operation, Transaction};

mod actions;
mod connectors;
mod expr;
mod flows;
mod interactions;
mod layer_play;
mod placing;
mod timing;
mod words;
pub(crate) use actions::*;
pub(crate) use connectors::*;
pub(crate) use expr::*;
pub(crate) use flows::*;
use interactions::*;
pub(crate) use placing::*;
pub(crate) use timing::*;
pub(crate) use words::*;

/// Prototype mode's state between frames: a typed field's draft, the key a key
/// trigger waits for, and a scrubbed number in flight. Its open popover is
/// [`crate::app::InspectorPopovers::action`].
#[derive(Default)]
pub(crate) struct ProtoState {
    /// A typed expression, address or flow name, until it commits.
    pub draft: Option<ui::Draft<DraftKey, String>>,
    /// The reaction whose *Key…* trigger waits for the next key.
    pub capture: Option<(NodeId, ItemId)>,
    /// A number field being scrubbed or typed: the saved model is never previewed
    /// (its operations draw nothing), so the field shows the value held here.
    pub scrub: Option<(egui::Id, f64)>,
    /// A scrub that commits as it goes (the List card's *Rows*).
    pub live_scrub: Option<crate::panels::list::LiveScrub>,
    /// Where in a refused expression's typed text the fault is, for its field's
    /// underline.
    pub expr_fault: Option<(DraftKey, std::ops::Range<usize>)>,
    /// What the canvas drew last frame for a press to aim at.
    pub hits: ConnectorCache,
    /// A manual overlay's X or Y held in its field, so the canvas ghost follows
    /// the scrub before it commits.
    pub held_at: Option<(ItemId, mastik_core::kurbo::Vec2)>,
    /// A snap point's X or Y held in its field, so its canvas ghost follows the
    /// scrub before it commits.
    pub held_point: Option<(ItemId, mastik_core::kurbo::Vec2)>,
    /// The open popover was opened by a click on a connector. The canvas runs
    /// before the inspector, so the popover first draws on that click's frame,
    /// where the click would read as one away from it and close it.
    pub opened_on_canvas: bool,
    /// The interactions *Copy interactions* took, with the tab they were copied
    /// in and what re-homing needs of the layer they came from, read then, as
    /// it may be gone by the paste: *Paste interactions* offers them on that
    /// tab's document only, since their targets are that document's layers, and
    /// re-homes what was the source's own (`rehomed`).
    pub copied: Option<(
        Option<crate::tabs::TabId>,
        mastik_core::prototype::CopiedFrom,
        Vec<Reaction>,
    )>,
    /// The interaction block picked by a click on one of its connectors, by its
    /// layer and reaction: ringed in the card among two or more, and on the
    /// canvas its connectors and scroll line are the layer's only ones drawn
    /// lit. Any other click on the canvas lets it go.
    pub block: Option<(NodeId, ItemId)>,
    /// A library script's copy the popover's edit names, committed by the
    /// next [`MastikApp::write_reactions`] in the same step as that edit.
    pub script_in: Option<Operation>,
    /// The Prototype card's last-touched control, by its tab and layer: its
    /// drawing lights the part that control sets and fades the rest. One at a
    /// time; touching another layer's card takes it.
    pub touched: Option<(Option<crate::tabs::TabId>, NodeId, Touched)>,
    /// The frame whose *Pinned* rows the pointer was over last frame: its
    /// drawing lights the pinned bar while it lasts, as the eyebrow does.
    pub pinned_hover: Option<NodeId>,
    /// The flow whose popover is open, on the current page.
    pub flow_open: Option<ItemId>,
    /// The flow whose name is being typed over in its row.
    pub flow_rename: Option<ItemId>,
}

/// A Flows row being carried by its grip: the flow, where it was, where it
/// would land, and last frame's row slots it is measured against.
#[derive(PartialEq)]
pub(crate) struct FlowDrag {
    pub page: NodeId,
    pub flow: ItemId,
    pub from: usize,
    pub to: usize,
    pub slots: super::paint::Slots,
}

/// The part of a Prototype card drawing the last-touched control sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Touched {
    Scroll(pic::ScrollPart),
    Drag(pic::DragPart),
}

/// Whether a press began over `rect` this frame: a control in a block of
/// rows touched, whichever of them it was.
fn pressed_in(ui: &egui::Ui, rect: egui::Rect) -> bool {
    ui.input(|i| {
        i.pointer.any_pressed() && i.pointer.press_origin().is_some_and(|p| rect.contains(p))
    })
}

/// [`ui::labelled`] whose eyebrow is also lit while the drawing above lights
/// what it sets: lit by the drawing or under the pointer.
fn labelled_part<R>(
    ui: &mut egui::Ui,
    label: &str,
    lit: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    match lit {
        true => ui::labelled_lit(ui, label, true, add),
        false => ui::labelled(ui, label, add),
    }
}

/// One action of one layer's reaction, by item ids, nested ones included.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ActionAt {
    pub node: NodeId,
    pub reaction: ItemId,
    pub action: ItemId,
}

/// An action dragged by its grip up or down its own list (a reaction's, or one
/// branch's), shown at its landing while it is carried, as an Effects row is.
/// `from` and `to` index that list; `slots` are its rows as last laid out.
#[derive(PartialEq)]
pub(crate) struct ActionDrag {
    pub at: ActionAt,
    pub from: usize,
    pub to: usize,
    pub slots: super::paint::Slots,
}

use mastik_core::prototype::duration_words;

use mastik_core::prototype::{fresh_ids, nested_lists_mut};

/// The pointer, where the canvas's own layer is the one on top: over a card or
/// popup lying on the canvas (the player over it, a menu) nothing on the canvas
/// lights, as `MastikApp::pointed_at` reads it.
fn canvas_pointer(ui: &egui::Ui) -> Option<egui::Pos2> {
    let p = ui.ctx().pointer_latest_pos()?;
    ui.ctx()
        .layer_id_at(p)
        .is_none_or(|l| l == ui.layer_id())
        .then_some(p)
}

// --- expressions ----------------------------------------------------------------

pub(crate) use mastik_core::prototype::Reads;

use mastik_core::prototype::live_states;
pub(crate) use mastik_core::prototype::{state_instance, states_of};

/// Why variable `v` is shown disabled in a dropdown picking `current`:
/// `taken`'s reason when it lists `v`, never for the row's own pick.
fn taken_why(
    v: VarId,
    current: Option<VarId>,
    taken: Option<(&[VarId], &'static str)>,
) -> Option<&'static str> {
    taken
        .filter(|(list, _)| current != Some(v) && list.contains(&v))
        .map(|(_, why)| why)
}

/// The name a committed `typed` renames to: trimmed, never empty, and only
/// when it differs from `current`.
fn new_name(typed: &str, current: &str) -> Option<String> {
    let typed = typed.trim();
    (!typed.is_empty() && typed != current).then(|| typed.to_string())
}

/// The collection combo of *Set mode* and a flow's starting mode: the
/// document's collections, then each kit's under its name. Answers the pick.
fn collection_combo<'a>(
    ui: &mut egui::Ui,
    doc: &Document,
    salt: impl std::hash::Hash + std::fmt::Debug,
    w: f32,
    cols: &'a [Switchable<'a>],
    at: Option<&Switchable<'_>>,
) -> Option<&'a Switchable<'a>> {
    let shown = at.map_or("Missing collection".to_string(), |c| c.name.clone());
    // A collection's glyph, as the variables browser wears it; the mode
    // dropdown beside it is the mode's.
    let face = ui::glyph_and_text(icon::DATABASE, &shown);
    let mut pick = None;
    ui::fitted_combo(ui, salt, w, face, &shown, |ui| {
        ui::menu_rows(ui);
        let mut kit = None;
        for c in cols {
            if let Some(k) = c.owner.kit()
                && kit != Some(k)
            {
                kit = Some(k);
                ui::menu_eyebrow(ui, &super::binding::kit_name(doc, k));
            }
            let on = at.is_some_and(|x| x.owner == c.owner);
            if ui.selectable_label(on, &c.name).clicked() && !on {
                pick = Some(c);
            }
        }
    });
    pick
}

// --- prototype mode -----------------------------------------------------------

/// The popover's width.
const POP_W: f32 = crate::app::POPOVER_W;
/// Between two controls on one line.
const COL: f32 = ui::CARD_COL_GAP;
/// An action's indent under its trigger, and a nested one's under its branch head.
const NEST: f32 = 16.0;
/// What *Back* does: its row's tooltip, since it has no popover to say it in.
const BACK_NOTE: &str = "Goes back a screen; with an overlay open, closes it";
/// A branch head's height, one line of its caption, and how much of the rows'
/// gap it takes back above and below, so it sits close to the rows it heads.
const BRANCH_HEAD_H: f32 = 14.0;
const BRANCH_TUCK: f32 = 4.0;
/// How far outside its rows the picked interaction block's ring sits: inside
/// the card's margin, and clear of the rule between two blocks.
const BLOCK_RING_GAP: f32 = 4.0;

impl MastikApp {
    /// Prototype mode is on for the document in front: the inspector shows its
    /// cards in place of the Design cards. Each tab keeps its own, and the
    /// library remembers it as it does the camera, so a document reopens in it.
    pub(crate) fn prototype_mode(&self) -> bool {
        self.session.workspace == Workspace::Prototype
    }

    /// Turn prototype mode on or off for the document in front, say so, and
    /// remember it for the document. A view change: the file is untouched.
    pub(crate) fn set_prototype_mode(&mut self, on: bool) {
        // One sentence: a second `info` in the same pass replaces the first.
        let mut said = match on {
            true => "Prototype mode on",
            false => "Prototype mode off",
        };
        if self.prototype_mode() != on {
            if on && self.motion_mode() {
                said = "Prototype mode on, Motion mode off";
            }
            self.set_workspace(match on {
                true => Workspace::Prototype,
                false => Workspace::Design,
            });
        }
        self.session.info(said);
    }

    /// Record the front document's prototype mode in the library's local index,
    /// by its id; a document never filed has none and is not remembered.
    pub(crate) fn remember_prototype_mode(&mut self) {
        let Some(id) = self.session.doc.meta().id.clone() else {
            return;
        };
        let on = self.prototype_mode();
        let local = &mut self.library.local;
        let changed = match on {
            true => local.prototype_mode.insert(id),
            false => local.prototype_mode.remove(&id),
        };
        if changed {
            local.save();
        }
    }

    /// Put a just-opened document back in prototype mode if it was left in it
    /// here.
    pub(crate) fn reopen_prototype_mode(&mut self) {
        let remembered = self
            .session
            .doc
            .meta()
            .id
            .as_ref()
            .is_some_and(|id| self.library.local.prototype_mode.contains(id));
        if remembered {
            self.session.workspace = Workspace::Prototype;
        } else if self.prototype_mode() {
            self.session.workspace = Workspace::Design;
        }
    }

    /// Prototype mode's cards for what is selected.
    pub(super) fn prototype_inspector(&mut self, ui: &mut egui::Ui) {
        // An undo can take the open action away while its layer stays selected; a
        // popover left naming it would be drawn nowhere yet still hold the lane.
        let held = |o: &ActionAt| {
            self.session.selection.contains(o.node)
                && self.session.doc.get(o.node).is_some_and(|n| {
                    n.reactions()
                        .iter()
                        .find(|r| r.id == o.reaction)
                        .is_some_and(|r| find(&r.actions, o.action).is_some())
                })
        };
        if self.popovers.action.as_ref().is_some_and(|o| !held(o)) {
            self.popovers.action = None;
            self.proto.opened_on_canvas = false;
        }
        if self
            .proto
            .capture
            .is_some_and(|(n, _)| !self.session.selection.contains(n))
        {
            self.proto.capture = None;
        }
        // The Flows card shows with nothing selected; a selection puts its
        // popover and its rename away rather than keep them for later.
        if !self.session.selection.is_empty() {
            self.proto.flow_open = None;
            self.proto.flow_rename = None;
        }
        match self.session.selection.single() {
            Some(id) if self.session.doc.get(id).is_some() => {
                self.proto_identity(ui, id);
                self.live_states_card(ui, id);
                self.interactions_card(ui, id);
                self.layer_play_card(ui, id);
            }
            _ if self.session.selection.is_empty() => {
                self.page_header(ui);
                self.flows_card(ui);
                self.page_play_card(ui);
            }
            _ => {
                identity_card(ui, |ui| {
                    ui::selection_note(ui, "Prototype one layer at a time");
                });
            }
        }
    }

    /// The layer's identity in prototype mode: its glyph and name, and what it
    /// is, without the Design cards' rows.
    fn proto_identity(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let doc = &self.session.doc;
        let Some(n) = doc.get(id) else { return };
        let glyph = ui::node_icon(n).0;
        let title = name(doc, id);
        let note = match n.kind() {
            NodeKind::Artboard { size, .. } if screen_of(doc, id) == Some(id) => {
                format!("{} × {}", size.width.round(), size.height.round())
            }
            _ if n.link().is_some()
                && mastik_core::component::instance_root(doc, id) == Some(id) =>
            {
                "Instance".into()
            }
            _ => String::new(),
        };
        identity_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 9.0;
                identity_glyph(ui, glyph, color::accent_300());
                // The note first, from the right, so a long name is cut in what
                // it leaves rather than widening the inspector.
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        egui::RichText::new(note)
                            .size(ui::CAPTION_PT)
                            .color(theme::text::faint()),
                    );
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(title)
                                    .size(ui::HEAD_PT)
                                    .color(theme::text::strong()),
                            )
                            .truncate(),
                        );
                    });
                });
            });
            self.flow_start_row(ui, id);
        });
    }

    /// Under a screen's name in prototype mode: the flows that start on it, or
    /// *Start a flow here*, which adds one there as the Flows card's `+` does
    /// from the page's first frame.
    fn flow_start_row(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let doc = &self.session.doc;
        let Some(page) = doc.page_of(id) else { return };
        if doc.get(id).and_then(|n| n.parent()) != Some(page) || !is_frame(doc, id) {
            return;
        }
        let flows = doc.page(page).map(|p| p.flows.clone()).unwrap_or_default();
        let main = doc.get(id).is_some_and(|n| n.component());
        let here: Vec<std::borrow::Cow<'_, str>> = flows
            .iter()
            .enumerate()
            .filter(|(_, f)| f.start == id)
            .map(|(i, f)| crate::private::flow(&f.name, i))
            .collect();
        if !here.is_empty() {
            let words = match here.as_slice() {
                [one] => format!("Starts the flow {one}"),
                many => format!("Starts the flows {}", many.join(", ")),
            };
            ui::selection_note(ui, &words);
            return;
        }
        // An icon's frame is a layer: it says what already starts on it, no more.
        if mastik_core::query::is_icon_frame(doc, id) {
            return;
        }
        // A main is a component, not a screen, as *Navigate to* picks it last.
        if main {
            crate::ui::label_button_fit(ui, "Start a flow here", FieldButton::Disabled)
                .on_hover_text("A main component is not a screen to start a flow on");
            return;
        }
        if crate::ui::label_button_fit(ui, "Start a flow here", FieldButton::Off)
            .on_hover_text("Add a flow that opens on this frame")
            .clicked()
        {
            let mut list = flows;
            list.push(Keyed::new(
                self.session.ids.mint_item(),
                Flow {
                    name: free_flow_name(&list),
                    start: id,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            ));
            self.session.name_step("Add flow", icon::INTERACTION);
            self.commit_edit(Transaction(vec![Operation::SetFlows {
                id: page,
                flows: list,
            }]));
        }
    }

    /// The *Interaction states* card of a main in a set, or an instance of one,
    /// whose set ties Hover or Pressed to a value: each plays live in the
    /// player with nothing authored, which the card says so no one writes
    /// *While hovering → Change to* for it.
    fn live_states_card(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let rows = live_states(&self.session.doc, id);
        if rows.is_empty() {
            return;
        }
        self.panel(ui, Card::InteractionStates, None, |_, ui| {
            for (state, value) in &rows {
                let w = ui.available_width();
                let rect = ui
                    .allocate_ui_with_layout(
                        egui::vec2(w, ui::CONTROL_H),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |ui| {
                            ui.label(
                                egui::RichText::new(*state)
                                    .size(ui::CONTROL_PT)
                                    .color(theme::text::strong()),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new("plays live")
                                            .size(ui::CAPTION_PT)
                                            .color(theme::text::faint()),
                                    );
                                },
                            );
                        },
                    )
                    .response
                    .rect;
                // A scope's response is never hovered; the row's own area is.
                ui.interact(
                    rect,
                    ui.scope_id().with(("live-state", *state)),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!(
                    "The player shows {value} while it is {}, with no interaction",
                    match *state {
                        "Hover" => "hovered",
                        _ => "pressed",
                    }
                ));
            }
        });
    }
}

impl MastikApp {
    /// Hold a number field's value while it is scrubbed or typed, and let go once
    /// it is not. `Escape` or a right-click calls the scrub off
    /// (`cancel_gesture`): nothing is held until the button is let go. A scrub
    /// arms `InFlight::held_scrub`, since egui drops its own drag on `Escape`
    /// before the cancel could see it, and the press would close the popover.
    fn proto_hold(&mut self, rid: egui::Id, v: f64, resp: &egui::Response) {
        if resp.dragged() && !self.gesture_cancelled {
            self.in_flight.held_scrub = Some(rid);
        } else if self.in_flight.held_scrub == Some(rid) {
            self.in_flight.held_scrub = None;
        }
        if self.gesture_cancelled {
            self.proto.scrub = None;
        } else if ui::engaged(resp) {
            self.proto.scrub = Some((rid, v));
        } else if self.proto.scrub.is_some_and(|(i, _)| i == rid) {
            self.proto.scrub = None;
        }
    }

    /// A number field over the saved model: held while engaged, then committed
    /// once through the valve. The List card's number fields use it too.
    pub(crate) fn proto_valve(
        &mut self,
        rid: egui::Id,
        v: f64,
        resp: &egui::Response,
        label: &'static str,
        glyph: &'static str,
        tx: Transaction,
    ) {
        self.proto_hold(rid, v, resp);
        self.named_valve(label, glyph, resp, tx);
    }

    /// A variable's dropdown, by name, `kind` narrowing it; answers a new pick.
    /// `taken` lists variables shown disabled, with the reason they cannot be picked.
    fn variable_combo(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        current: Option<VarId>,
        kind: Option<VarKind>,
        taken: Option<(&[VarId], &'static str)>,
    ) -> Option<VarId> {
        self.variable_combo_inner(ui, salt, current, kind, taken, false)
            .flatten()
    }

    /// A [`Self::variable_combo`] whose first row is *None*, a value like the
    /// variables under it, as the List card's *Sort by* has: answers
    /// `Some(None)` when *None* is picked.
    fn variable_combo_or_none(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        current: Option<VarId>,
        kind: Option<VarKind>,
    ) -> Option<Option<VarId>> {
        self.variable_combo_inner(ui, salt, current, kind, None, true)
    }

    /// The one dropdown behind [`Self::variable_combo`] and
    /// [`Self::variable_combo_or_none`]; `none` adds the *None* row.
    fn variable_combo_inner(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug,
        current: Option<VarId>,
        kind: Option<VarKind>,
        taken: Option<(&[VarId], &'static str)>,
        none: bool,
    ) -> Option<Option<VarId>> {
        let doc = &self.session.doc;
        let vars: Vec<(VarId, String)> = doc
            .variables()
            .iter()
            .filter(|v| kind.is_none_or(|k| v.kind == k))
            .map(|v| (v.id, v.name.clone()))
            .collect();
        let shown = match current {
            Some(c) => vars
                .iter()
                .find(|(v, _)| *v == c)
                .map_or("Missing variable".to_string(), |(_, n)| n.clone()),
            None => "None".into(),
        };
        let mut pick = None;
        let w = ui.available_width();
        let face = ui::glyph_and_text(icon::BRACKETS_CURLY, &shown);
        ui::fitted_combo(ui, salt, w, face, &shown, |ui| {
            ui::menu_rows(ui);
            if none && ui.selectable_label(current.is_none(), "None").clicked() && current.is_some()
            {
                pick = Some(None);
            }
            if vars.is_empty() {
                ui::menu_note(ui, "No variables of that kind");
            }
            for (v, n) in &vars {
                let on = current == Some(*v);
                if let Some(why) = taken_why(*v, current, taken) {
                    ui.add_enabled_ui(false, |ui| ui.selectable_label(false, n))
                        .inner
                        .on_disabled_hover_text(why);
                    continue;
                }
                if ui.selectable_label(on, n).clicked() && !on {
                    pick = Some(Some(*v));
                }
            }
        });
        pick
    }
}

/// How wide `text` lays out on one line.
fn laid_width(ui: &egui::Ui, text: impl Into<egui::WidgetText>) -> f32 {
    text.into()
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        )
        .size()
        .x
}

/// An action's or a flow's target at the end of its row, in `ink`, cut to the
/// room left. One with no room for a letter before its `…` is left out: a lone
/// `…` overflows onto the note beside it.
fn row_target(ui: &mut egui::Ui, target: &str, ink: egui::Color32) {
    let width = |ui: &egui::Ui, s: &str| laid_width(ui, egui::RichText::new(s).size(ui::SMALL_PT));
    let least = width(ui, "W…").min(width(ui, target));
    if !target.is_empty() && ui.available_width() >= least {
        let text = egui::RichText::new(target).size(ui::SMALL_PT).color(ink);
        ui.add(egui::Label::new(text).truncate());
    }
}

/// A dropdown of the screens, page by page; answers a new pick.
fn frame_combo(
    ui: &mut egui::Ui,
    doc: &Document,
    salt: impl std::hash::Hash + std::fmt::Debug,
    current: NodeId,
    holder: NodeId,
    w: f32,
) -> Option<NodeId> {
    let current = mastik_core::prototype::resolve_target(doc, holder, current);
    let shown = match doc.get(current) {
        Some(_) => name(doc, current),
        None => "Missing frame".into(),
    };
    let all = screens(doc);
    let paged = all.len() > 1;
    let mut pick = None;
    let face = ui::glyph_and_text(icon::FRAME, &shown);
    ui::fitted_combo(ui, salt, w, face, &shown, |ui| {
        ui::menu_rows(ui);
        let mut first = true;
        for (page, frames) in &all {
            if paged && !frames.is_empty() {
                if !first {
                    ui::menu_sep(ui);
                }
                first = false;
                let p = crate::private::page(doc, *page).into_owned();
                ui::menu_eyebrow(ui, &p);
            }
            for f in frames {
                let on = *f == current;
                if ui.selectable_label(on, name(doc, *f)).clicked() && !on {
                    pick = Some(*f);
                }
            }
        }
    });
    pick
}

/// A dropdown of `options` by name, its face led by `glyph` when given (a list
/// of frames wears `icon::FRAME`, as [`frame_combo`] does); answers a new pick.
fn layer_combo(
    ui: &mut egui::Ui,
    doc: &Document,
    salt: impl std::hash::Hash + std::fmt::Debug,
    glyph: Option<&str>,
    current: impl Into<Option<NodeId>>,
    options: &[NodeId],
    w: f32,
) -> Option<NodeId> {
    layer_combo_noted(ui, doc, salt, glyph, current, options, w, None).0
}

/// [`layer_combo`] with `note` at its face's right end ([`ui::face_note`]);
/// answers the pick and whether the note was painted.
#[expect(clippy::too_many_arguments, reason = "layer_combo's, and its note")]
fn layer_combo_noted(
    ui: &mut egui::Ui,
    doc: &Document,
    salt: impl std::hash::Hash + std::fmt::Debug,
    glyph: Option<&str>,
    current: impl Into<Option<NodeId>>,
    options: &[NodeId],
    w: f32,
    note: Option<&str>,
) -> (Option<NodeId>, bool) {
    let current = current.into();
    // A list of frames, which wears the frame glyph, names a gone one as
    // `frame_combo` does.
    let shown = match current {
        Some(c) if doc.get(c).is_some() => name(doc, c),
        Some(_) if glyph == Some(icon::FRAME) => "Missing frame".into(),
        Some(_) => "Missing layer".into(),
        None => "None".into(),
    };
    let mut pick = None;
    let face = match glyph {
        Some(g) => ui::glyph_and_text(g, &shown),
        None => ui::combo_text(&shown),
    };
    let resp = ui::fitted_combo(ui, salt, w, face, &shown, |ui| {
        ui::menu_rows(ui);
        for o in options {
            let on = Some(*o) == current;
            if ui.selectable_label(on, name(doc, *o)).clicked() && !on {
                pick = Some(*o);
            }
        }
    })
    .response;
    let noted = note.is_some_and(|n| ui::face_note(ui, resp.rect, glyph.is_some(), &shown, n));
    (pick, noted)
}

#[cfg(test)]
mod tests {
    use super::layer_play::new_drag_point;
    use super::*;
    use mastik_core::kurbo::{Affine, Size, Vec2};
    use mastik_core::{IdSource, Placement};

    /// A list row drag still held when the pointer is up (released off its
    /// card, or with the card drawing another layer) is dropped at the frame's
    /// end, so it never lands a move later: a Flows row, a Fill row, an
    /// effect row and an action row, each anchored on a layer no card draws.
    /// flip: `end_released_gestures` leaving `flow_drag` → fails at "the flow
    /// drag is dropped"; leaving `paint_drag` → fails at "the paint drag is
    /// dropped"; likewise `effect_drag` and `action_drag`.
    #[test]
    fn a_list_drag_released_off_its_card_is_dropped() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let mut app = f.app;
        let page = app.session.doc.pages()[0].id;
        assert!(
            !app.session.selection.contains(f.add),
            "fixture: no card draws the anchor"
        );
        app.in_flight.flow_drag = Some(FlowDrag {
            page,
            flow: app.session.ids.mint_item(),
            from: 0,
            to: 1,
            slots: Default::default(),
        });
        app.in_flight.paint_drag = Some(crate::panels::PaintDrag {
            anchor: f.add,
            list: crate::panels::paint::PaintList::Fill,
            from: 0,
            to: 1,
            slots: Default::default(),
        });
        app.in_flight.effect_drag = Some(crate::panels::paint::EffectDrag {
            anchor: f.add,
            from: 0,
            to: 1,
            slots: Default::default(),
        });
        app.in_flight.action_drag = Some(ActionDrag {
            at: ActionAt {
                node: f.add,
                reaction: app.session.ids.mint_item(),
                action: app.session.ids.mint_item(),
            },
            from: 0,
            to: 1,
            slots: Default::default(),
        });
        crate::cards::repeat::tests::pass(&ctx, &mut app, vec![]);
        assert!(
            app.in_flight.flow_drag.is_none(),
            "the flow drag is dropped"
        );
        assert!(
            app.in_flight.paint_drag.is_none(),
            "the paint drag is dropped"
        );
        assert!(
            app.in_flight.effect_drag.is_none(),
            "the effect drag is dropped"
        );
        assert!(
            app.in_flight.action_drag.is_none(),
            "the action drag is dropped"
        );
    }

    /// Two screens, *Home* (holding a rect *Add to cart*) and *Cart* to its right,
    /// and a main *Button* with an instance on *Home*: adopted into a headless app.
    struct F {
        app: MastikApp,
        home: NodeId,
        cart: NodeId,
        add: NodeId,
        main: NodeId,
        inst: NodeId,
    }

    fn fixture(ctx: &egui::Context) -> F {
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0xA7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [home, cart, add, main] = [(); 4].map(|_| ids.mint());
        let frame = |w, h| NodeKind::Artboard {
            size: Size::new(w, h),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let create = |id, parent, kind, at: Option<Affine>, name: &str| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: at,
            name: Some(name.into()),
        };
        doc.apply(&Transaction(vec![
            create(home, root, frame(400.0, 800.0), None, "Home"),
            create(
                cart,
                root,
                frame(400.0, 800.0),
                Some(Affine::translate((600.0, 0.0))),
                "Cart",
            ),
            create(
                add,
                home,
                NodeKind::Rect {
                    size: Size::new(100.0, 40.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                Some(Affine::translate((20.0, 20.0))),
                "Add to cart",
            ),
            create(
                main,
                root,
                frame(80.0, 30.0),
                Some(Affine::translate((0.0, 1200.0))),
                "Button",
            ),
            Operation::SetComponent {
                id: main,
                component: true,
            },
        ]))
        .expect("the screens");
        let (tx, made) = mastik_core::build::insert_subtrees(
            &doc,
            &mut ids,
            &[Placement {
                nodes: doc.capture_subtree(main).unwrap(),
                parent: home,
                index: None,
            }],
            Vec2::new(20.0, 200.0),
        );
        doc.apply(&tx).expect("an instance");
        app.session.adopt_document(doc, None);
        F {
            app,
            home,
            cart,
            add,
            main,
            inst: made[0],
        }
    }

    /// The `n`th item id of a source of its own, the same on every call.
    fn item(n: u32) -> ItemId {
        let mut s = IdSource::new(0xEE);
        let mut id = s.mint();
        for _ in 1..n {
            id = s.mint();
        }
        ItemId(id)
    }

    fn keyed(n: u32, a: Action) -> Keyed<Action> {
        Keyed::new(item(n), a)
    }

    /// A flow starts on a screen before a main: Flows' `+` takes the first of
    /// `flow_starts`, and the main the fixture puts first on the page comes last.
    /// flip: `flow_starts` without its sort → fails at "a screen first".
    #[test]
    fn a_flow_starts_on_a_screen_before_a_main() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let doc = &f.app.session.doc;
        let page = f.app.session.page;
        assert_eq!(
            doc.get(page).unwrap().children().first(),
            Some(&f.main),
            "fixture: the main is the page's first child"
        );
        let starts = flow_starts(doc, page);
        assert!(
            starts.first().is_some_and(|s| [f.home, f.cart].contains(s)),
            "a screen first: {starts:?}"
        );
        assert_eq!(starts.last(), Some(&f.main), "the main last");
    }

    /// An icon's frame straight on the page is a layer, not a screen: nothing
    /// offers it to link to, start on, present or play, selected or not.
    /// flip: any of `screens`, `flow_starts`, `presentable_on`, `selected_frame`,
    /// `start_for` and `flow_start_row` taking every frame → fails at the assertion
    /// naming it.
    #[test]
    fn an_icons_frame_on_the_page_is_no_screen() {
        use crate::modes::player::start_for;
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let page = f.app.session.page;
        let icon = f.app.session.ids.mint();
        // Above and left of every screen, so first in reading order.
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::CreateNode {
                    id: icon,
                    parent: page,
                    index: 0,
                    kind: NodeKind::Artboard {
                        size: Size::new(24.0, 24.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: Some(Affine::translate((-500.0, -500.0))),
                    name: Some("bell".into()),
                },]))
        );
        let start = |app: &MastikApp| start_for(&app.session.doc, page, None);
        assert_eq!(
            start(&f.app),
            Some(mastik_play::Start::Frame(icon)),
            "fixture: a plain frame there is the first screen"
        );
        let offers = |app: &mut MastikApp| {
            let out = ctx.run_ui(Default::default(), |ui| app.flow_start_row(ui, icon));
            out.shapes.iter().any(|s| match &s.shape {
                egui::Shape::Text(t) => t.galley.text().contains("Start a flow here"),
                _ => false,
            })
        };
        assert!(offers(&mut f.app), "fixture: a plain frame offers a flow");
        let spec = crate::assets::sets::SetSpec::by_key("lucide").unwrap();
        let credit = crate::assets::place::icon_credit(spec, "2026-11-08");
        let art = f.app.session.ids.mint();
        assert!(f.app.session.commit(Transaction(vec![
            Operation::CreateNode {
                id: art,
                parent: icon,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
            Operation::SetCredit {
                id: icon,
                credit: Some(Box::new(credit)),
            },
        ])));
        assert!(!offers(&mut f.app), "`flow_start_row`");
        f.app.session.selection.set(vec![icon]);

        let doc = &f.app.session.doc;
        assert!(
            screens(doc).iter().all(|(_, s)| !s.contains(&icon)),
            "`screens`"
        );
        assert!(!flow_starts(doc, page).contains(&icon), "`flow_starts`");
        assert!(
            f.app.presentable().iter().all(|(id, _)| *id != icon),
            "`presentable_on`"
        );
        assert_eq!(f.app.selected_frame(), None, "`selected_frame`");
        assert_eq!(
            start(&f.app),
            Some(mastik_play::Start::Frame(f.home)),
            "`start_for`"
        );
    }

    /// A flow's starting value reads as its variable's kind; a new flow takes
    /// the first free *Flow n*; a starting mode picks one the start frame does
    /// not read now.
    /// flip: `flow_value_read` without `v.id != var` → fails at "not itself";
    /// reading `not` as a plain alias → fails at "an opposite";
    /// without `is_finite` → fails at "inf"; `mode_not_read` taking the mode
    /// read now → fails at "the other mode".
    #[test]
    fn a_flows_starting_values_names_and_modes_read() {
        use mastik_core::variable::{CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let [light, dark] = [(); 2].map(|_| f.app.session.ids.mint_mode());
        let [count, total, on, label, brand, off] = [(); 6].map(|_| f.app.session.ids.mint_var());
        let var = |id, name: &str, kind, cell: Cell| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind,
                cells: [(light, cell.clone()), (dark, cell)].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        let mode = |id, name: &str, index| Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id,
                name: name.into(),
            },
            index,
            cells: vec![],
        };
        assert!(f.app.session.commit(Transaction(vec![
            mode(light, "Light", 0),
            mode(dark, "Dark", 1),
            var(count, "count", VarKind::Number, Cell::Number(1.0)),
            var(total, "total", VarKind::Number, Cell::Number(2.0)),
            var(on, "on", VarKind::Boolean, Cell::Boolean(false)),
            var(off, "off", VarKind::Boolean, Cell::Boolean(true)),
            var(label, "label", VarKind::String, Cell::String("a".into())),
            var(
                brand,
                "brand",
                VarKind::Color,
                Cell::Color(mastik_core::peniko::Color::BLACK)
            ),
        ])));
        let doc = &f.app.session.doc;
        let read = |v, t: &str| flow_value_read(doc, v, t);
        assert_eq!(read(count, " 12 "), Some(Cell::Number(12.0)));
        assert_eq!(read(count, "inf"), None, "inf");
        assert_eq!(read(count, "{total}"), Some(Cell::Alias(total)));
        assert_eq!(read(count, "{count}"), None, "not itself");
        assert_eq!(read(count, "{on}"), None, "not another kind");
        assert_eq!(read(on, "true"), Some(Cell::Boolean(true)));
        assert_eq!(read(on, "True"), None, "exactly true");
        assert_eq!(read(off, "not {on}"), Some(Cell::Not(on)), "an opposite");
        assert_eq!(read(count, "not {total}"), None, "only a boolean's");
        assert_eq!(
            read(label, " x "),
            Some(Cell::String(" x ".into())),
            "as typed"
        );
        let Some(Cell::Color(c)) = read(brand, "#11223380") else {
            panic!("a colour");
        };
        assert_eq!(c.to_rgba8().to_u8_array()[3], 0x80, "its alpha kept");

        let flow = |name: &str| {
            Keyed::new(
                item(1),
                Flow {
                    name: name.into(),
                    start: f.home,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            )
        };
        assert_eq!(free_flow_name(&[]), "Flow 1");
        assert_eq!(free_flow_name(&[flow("Flow 2")]), "Flow 3");
        assert_eq!(free_flow_name(&[flow("Checkout")]), "Flow 2");

        let cols = switchable_collections(doc);
        let col = cols
            .iter()
            .find(|c| c.modes.iter().any(|m| m.0 == dark))
            .expect("fixture: a collection with two modes");
        assert_eq!(
            doc.mode_of_at(f.home, col.owner),
            Some(light),
            "fixture: the frame reads Light"
        );
        assert_eq!(
            mode_not_read(doc, f.home, col),
            Some(dark),
            "the other mode"
        );
    }

    /// A starting value aliasing a variable whose name another shares shows
    /// its id, and that reads back to the same variable.
    /// flip: `cell_shown` showing the bare name → fails at "not the shared
    /// name"; `flow_value_read` without the id form → fails at "reads back".
    #[test]
    fn a_starting_alias_to_a_shared_name_reads_back() {
        use mastik_core::variable::{Collection, Mode, Variable};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let ids = &mut f.app.session.ids;
        let [a, b] = [(); 2].map(|_| ids.mint_mode());
        let [title, one, two] = [(); 3].map(|_| ids.mint_var());
        let [ca, cb] = [(); 2].map(|_| ids.mint_collection());
        let collection = |id, mode, name: &str| Operation::AddCollection {
            collection: Collection {
                id,
                name: name.into(),
                modes: vec![Mode {
                    id: mode,
                    name: "Mode".into(),
                }],
                breakpoints: None,
            },
            index: 0,
        };
        let var = |id, mode, name: &str| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::String,
                cells: [(mode, Cell::String("a".into()))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        assert!(f.app.session.commit(Transaction(vec![
            collection(ca, a, "One"),
            collection(cb, b, "Two"),
            var(title, a, "Title"),
            var(one, a, "Label"),
            var(two, b, "Label"),
        ])));
        let doc = &f.app.session.doc;
        let shown = cell_shown(doc, &Cell::Alias(two));
        assert_ne!(shown, "{Label}", "not the shared name");
        assert_eq!(
            flow_value_read(doc, title, &shown),
            Some(Cell::Alias(two)),
            "reads back"
        );
    }

    /// A picker's targets on a screen holding a list keep the template and
    /// leave out its copies, whose ids every regeneration replaces.
    /// flip: `pickable_under` without its `copy_owner` filter → fails at "no
    /// copy".
    #[test]
    fn a_picker_offers_no_list_copy() {
        use mastik_core::chart::{Column, ColumnId, Table};
        use mastik_core::list::{self, DataSet, Source};
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let mut doc = f.app.session.doc.clone();
        let mut ids = IdSource::new(0xB1);
        let data = DataSet {
            id: ids.mint_data_set(),
            name: "Rows".into(),
            table: Table {
                columns: vec![Column {
                    id: ColumnId(0),
                    name: "A".into(),
                }],
                rows: vec![vec!["1".into()], vec!["2".into()]],
            },
            source: None,
            pictures: Vec::new(),
        };
        let res = mastik_core::Resolved::rebuild(&doc);
        let (tx, l) = list::make(&doc, &res, &mut ids, f.inst, Source::New(data)).unwrap();
        doc.apply(&tx).expect("the list");
        list::regenerate_outside_history(&mut doc, &[l]);
        let copy = doc.get(l).unwrap().list().unwrap().copies[0];
        let options = pickable_under(&doc, f.home);
        assert!(options.contains(&f.inst), "the template stays");
        assert!(!options.contains(&copy), "no copy");
    }

    /// A connector a list's row draws opens its template's action, which every
    /// row shares, so the popover's edits land where the rows are made from.
    /// flip: `open_link` without its `copy_owner` arm → fails at "the
    /// template".
    #[test]
    fn a_rows_connector_opens_the_templates_action() {
        let ctx = crate::theme::test_context();
        let (mut app, inst, l, _) = crate::panels::list::tests::a_list(&ctx);
        let reactions = vec![Keyed::new(
            item(10),
            Reaction {
                trigger: Trigger::Click,
                actions: vec![keyed(1, Action::Back)],
            },
        )];
        assert!(app.commit_edit(Transaction(vec![Operation::SetReactions {
            id: inst,
            reactions,
        }])));
        let copy = app.session.doc.get(l).unwrap().list().unwrap().copies[0];
        assert!(
            !app.session.doc.get(copy).unwrap().reactions().is_empty(),
            "the fixture: the row carries the action"
        );
        app.open_link(ActionAt {
            node: copy,
            reaction: item(10),
            action: item(1),
        });
        assert_eq!(app.session.selection.single(), Some(inst), "the template");
    }

    /// A conditional holding one action in its branch and one in its *else*.
    fn nested() -> Vec<Keyed<Action>> {
        vec![
            keyed(1, Action::Back),
            keyed(
                2,
                Action::Conditional {
                    branches: vec![Branch {
                        when: Expr("true".into()),
                        actions: vec![keyed(3, Action::Back), keyed(4, Action::Back)],
                    }],
                    otherwise: vec![keyed(5, Action::Back)],
                },
            ),
        ]
    }

    /// An action nested in a branch is found and removed by id.
    /// flip: `remove` without its descent into branches → fails at the removal.
    #[test]
    fn nested_actions_are_reached_by_id() {
        let mut list = nested();
        assert!(find(&list, item(5)).is_some(), "the else's action");
        assert!(remove(&mut list, item(5)));
        assert!(find(&list, item(5)).is_none());
        let at = list_at(&mut list, Place::Otherwise(item(2))).expect("the else");
        assert!(at.is_empty(), "the else is empty once its action goes");
    }

    /// A dragged action lands at its drop place inside its own branch, counted
    /// without it; dropped where it was, nothing moves.
    /// flip: `move_to` without its descent into branches → fails at "lands inside its branch".
    #[test]
    fn a_dragged_action_lands_in_its_own_list() {
        let mut list = nested();
        assert!(move_to(&mut list, item(4), 0), "lands inside its branch");
        let Action::Conditional { branches, .. } = &list[1].value else {
            panic!("fixture: the conditional");
        };
        assert_eq!(branches[0].actions[0].id, item(4));
        assert!(!move_to(&mut list, item(4), 0), "dropped in place: no move");
        assert!(move_to(&mut list, item(1), 9), "past the end: last");
        assert_eq!(list.last().map(|k| k.id), Some(item(1)));
    }

    /// A script inside a conditional's *else* is seen by the trigger guard, so
    /// a trigger no person starts is refused with the worded status.
    /// flip: `runs_a_script` without its descent into `nested` → fails at "in
    /// the else".
    #[test]
    fn a_script_in_a_branch_is_seen_by_the_trigger_guard() {
        use super::interactions::runs_a_script;
        let mut list = nested();
        assert!(!runs_a_script(list.iter()), "the fixture runs none");
        let Action::Conditional { otherwise, .. } = &mut list[1].value else {
            panic!("fixture: the conditional");
        };
        otherwise.push(keyed(
            6,
            Action::RunScript {
                script: mastik_core::ScriptId(item(7).0),
            },
        ));
        assert!(runs_a_script(list.iter()), "in the else");
    }

    /// An expression that does not read is refused with the range of the typed
    /// text at fault, which the field underlines.
    #[test]
    fn a_refused_expression_names_where_it_fails() {
        let doc = Document::new(mastik_core::IdSource::new(1).mint());
        let (_, at) = expr_stored(&doc, "1 + )", None, Reads::Vars).expect_err("does not read");
        let at = at.expect("a syntax fault has a place");
        assert!(
            at.start >= 2 && at.start <= 4,
            "at the stray bracket: {at:?}"
        );
    }

    /// *Duplicate* mints every id afresh, nested ones too, so the door takes it.
    #[test]
    fn a_duplicate_takes_fresh_ids() {
        let list = nested();
        let mut n = 100;
        let copy = fresh_ids(&list, &mut || {
            n += 1;
            item(n)
        });
        let mut both = list.clone();
        both.extend(copy);
        let r = vec![Keyed::new(
            item(50),
            Reaction {
                trigger: Trigger::Click,
                actions: both,
            },
        )];
        assert!(mastik_core::prototype::check(&r).is_ok());
    }

    /// The field shows a variable by name and stores its id; an unknown name, an
    /// expression that does not read and a value of another kind are refused.
    /// flip: `expr_stored` without its kind check → fails at "a number is not a
    /// string".
    #[test]
    fn an_expression_reads_names_and_stores_ids() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let s = &mut f.app.session;
        let col = s.doc.variables().first_collection().id;
        let (ops, var) = mastik_core::variable::add_variable_ops(
            s.doc.variables(),
            &mut s.ids,
            col,
            VarKind::Number,
            Some("cartCount"),
            None,
        )
        .expect("fixture: a number variable");
        assert!(s.commit(Transaction(ops)), "fixture: committed");
        let doc = &f.app.session.doc;
        let stored =
            expr_stored(doc, "{cartCount} + 1", Some(VarKind::Number), Reads::Vars).expect("reads");
        assert_eq!(stored.0, format!("{{{}}} + 1", var.0.to_wire()));
        assert_eq!(expr_shown(doc, &stored), "{cartCount} + 1");
        assert!(
            expr_stored(doc, "{nope} + 1", None, Reads::Vars).is_err(),
            "an unknown name"
        );
        assert!(
            expr_stored(doc, "1 +", None, Reads::Vars).is_err(),
            "does not read"
        );
        assert!(
            expr_stored(doc, "{cartCount} + 1", Some(VarKind::String), Reads::Vars).is_err(),
            "a number is not a string"
        );
    }

    /// The add menu dims *Run script* under a trigger no person fires and *Change
    /// to* off a component's variant.
    #[test]
    fn the_add_menu_refuses_what_the_layer_cannot_take() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let doc = &f.app.session.doc;
        let after = Trigger::After { ms: 500 };
        assert_eq!(
            action_refusal(doc, f.add, &after, ActionKind::RunScript),
            Some("A script runs only when someone acts")
        );
        assert_eq!(
            action_refusal(doc, f.add, &Trigger::Click, ActionKind::ChangeState),
            Some("Only a component with variants changes state")
        );
        assert_eq!(
            action_refusal(doc, f.add, &Trigger::Click, ActionKind::Navigate),
            None
        );
        let Some(Action::Navigate { to, .. }) = new_action(doc, f.add, ActionKind::Navigate) else {
            panic!("a navigate");
        };
        assert_eq!(to, f.cart, "another screen than the layer's own");
    }

    /// `Escape` mid-scrub of an action's *Duration* puts the duration back and
    /// keeps the action's popover open, as it does every field's host.
    /// flip: `proto_hold` not arming `InFlight::held_scrub` → fails at "the
    /// popover stays".
    #[test]
    fn escape_mid_scrub_of_a_duration_keeps_the_popover() {
        use crate::cards::repeat::tests::pass;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let to = f.cart;
        let at = one_action(
            &mut f,
            Action::Navigate {
                to,
                transition: Transition::default(),
                keep_scroll: false,
            },
        );
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(at);
        let ms = |app: &MastikApp| match &app.session.doc.get(f.add).unwrap().reactions()[0].actions
            [0]
        .value
        {
            Action::Navigate { transition, .. } => match transition.timing {
                Timing::Ease { ms, .. } => ms,
                _ => 0,
            },
            _ => 0,
        };
        let mut out = pass(&ctx, &mut f.app, vec![]);
        for _ in 0..4 {
            out = pass(&ctx, &mut f.app, vec![]);
        }
        let field = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == "Duration" => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
            .expect("fixture: the popover's Duration");
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        pass(&ctx, &mut f.app, vec![egui::Event::PointerMoved(field)]);
        pass(&ctx, &mut f.app, vec![button(field, true)]);
        let mut p = field;
        for _ in 0..10 {
            p.x += 6.0;
            pass(&ctx, &mut f.app, vec![egui::Event::PointerMoved(p)]);
        }
        assert!(
            f.app.proto.scrub.is_some(),
            "fixture: the scrub holds a number"
        );
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        pass(&ctx, &mut f.app, vec![escape]);
        pass(&ctx, &mut f.app, vec![button(p, false)]);
        for _ in 0..2 {
            pass(&ctx, &mut f.app, vec![]);
        }
        assert!(f.app.popovers.action.is_some(), "the popover stays");
        assert_eq!(ms(&f.app), 300, "the duration is put back");
    }

    /// Delete with an action's popover open removes that action as one step and
    /// keeps the layer. flip: `dispatch` without its `remove_open_action` arm →
    /// fails at "the layer stays".
    #[test]
    fn delete_with_an_action_open_removes_the_action() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let to = f.cart;
        let at = one_action(
            &mut f,
            Action::Navigate {
                to,
                transition: Transition::default(),
                keep_scroll: false,
            },
        );
        f.app.session.workspace = Workspace::Prototype;
        f.app.open_link(at);
        f.app.dispatch(&ctx, crate::input::Action::Delete);
        let n = f.app.session.doc.get(f.add).expect("the layer stays");
        assert!(n.reactions()[0].actions.is_empty(), "the action goes");
        assert!(f.app.popovers.action.is_none(), "its popover closes");
        assert!(f.app.session.undo());
        assert_eq!(
            f.app.session.doc.get(f.add).unwrap().reactions()[0]
                .actions
                .len(),
            1,
            "one step"
        );
    }

    /// A link a dot makes takes the page's default transition, and a second
    /// link points the click's navigation elsewhere rather than adding one.
    /// flip: `with_link` pushing a new navigation always → fails at "replaces".
    #[test]
    fn a_link_takes_the_pages_transition_and_replaces_the_clicks_navigation() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let page = f.app.session.doc.first_page();
        let smart = Transition {
            kind: TransitionKind::SmartAnimate,
            ..Transition::default()
        };
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetPagePlay {
                    id: page,
                    play: PagePlay {
                        transition: smart,
                        ..PagePlay::default()
                    },
                }]))
        );
        let mut n = 0;
        let mut mint = || {
            n += 1;
            item(900 + n)
        };
        let (once, first, moved) = with_link(&f.app.session.doc, f.add, f.cart, &mut mint);
        assert!(!moved, "a new link");
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.add,
                    reactions: once,
                }]))
        );
        let (twice, second, moved) = with_link(&f.app.session.doc, f.add, f.home, &mut mint);
        assert_eq!(twice.len(), 1, "one click reaction");
        assert_eq!(
            twice[0].actions.len(),
            1,
            "the second link replaces the first"
        );
        assert!(moved && second == first, "retargeted in place");
        let Action::Navigate { to, .. } = &twice[0].actions[0].value else {
            panic!("fixture: a navigation");
        };
        assert_eq!(*to, f.home);
        assert_eq!(
            transition_of(&twice[0].actions[0].value),
            Some(smart),
            "the page's default"
        );
    }

    /// Dropping a dot's link on another screen commits one *Navigate to* as one
    /// step, opens it and picks its block over one picked before; on the
    /// layer's own screen it links nothing. flip: `link_target` without its
    /// own-screen test → fails at "nothing on its own frame"; `drop_link` not
    /// setting `proto.block` → fails at "its block is picked".
    #[test]
    fn dropping_a_link_on_a_screen_links_to_it() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set_one(f.add);
        f.app.proto.block = Some((f.add, item(9)));
        f.app
            .drop_link(f.add, mastik_core::kurbo::Point::new(100.0, 100.0));
        assert!(
            f.app.session.doc.get(f.add).unwrap().reactions().is_empty(),
            "nothing on its own frame"
        );
        f.app
            .drop_link(f.add, mastik_core::kurbo::Point::new(700.0, 100.0));
        let r = f.app.session.doc.get(f.add).unwrap().reactions().to_vec();
        assert!(matches!(
            r.as_slice(),
            [k] if matches!(k.actions.as_slice(), [a] if a.value == Action::Navigate { to: f.cart, transition: Transition::default(), keep_scroll: false })
        ));
        assert_eq!(
            f.app.popovers.action.map(|at| at.action),
            Some(r[0].actions[0].id),
            "its popover opens"
        );
        assert_eq!(
            f.app.proto.block,
            Some((f.add, r[0].id)),
            "its block is picked"
        );
        assert!(f.app.session.undo());
        assert!(
            f.app.session.doc.get(f.add).unwrap().reactions().is_empty(),
            "one undo step"
        );
    }

    /// Each edge of the selected layer, and of the hovered one, wears a link dot
    /// at its middle that takes a press; the layer's middle does not. flip:
    /// `knob_layers` without the hovered layer → fails at "the hovered layer's".
    #[test]
    fn every_edge_wears_a_link_dot() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set_one(f.add);
        let q = f.app.selection_quad(f.add, rect, 1.0).expect("on screen");
        let dots = knob_dots(q);
        assert_eq!(dots.len(), 4, "one dot an edge");
        for (edge, at, out) in &dots {
            let off = *at + *out * (KNOB_PICK - 1.0);
            assert_eq!(f.app.link_knob_at(off, rect, 1.0), Some((f.add, *edge)));
        }
        let middle = quad_box(q).center();
        assert_eq!(
            f.app.link_knob_at(middle, rect, 1.0),
            None,
            "not its middle"
        );
        f.app.session.selection.clear();
        assert_eq!(
            f.app.link_knob_at(dots[0].1, rect, 1.0),
            None,
            "nothing to wear them"
        );
        f.app.proto.hits.knob_hover.set(Some(f.add));
        assert_eq!(
            f.app.link_knob_at(dots[0].1, rect, 1.0),
            Some((f.add, dots[0].0)),
            "the hovered layer's"
        );
        f.app.session.workspace = Workspace::Design;
        assert_eq!(
            f.app.link_knob_at(dots[0].1, rect, 1.0),
            None,
            "design mode's none"
        );
    }

    /// A box in world space, edges 0 to 3 its top, right, bottom and left.
    fn world_box(x: f64, y: f64, w: f64, h: f64) -> WorldQuad {
        use mastik_core::kurbo::Point;
        [
            Point::new(x, y),
            Point::new(x + w, y),
            Point::new(x + w, y + h),
            Point::new(x, y + h),
        ]
    }

    /// A connector leaves by the edge facing its target, a rotated layer's
    /// own edge included, and is drawn in short pieces however long it runs.
    /// flip: `curve` at a fixed 24 pieces → fails at "a short piece".
    #[test]
    fn a_connector_faces_its_target_and_stays_smooth() {
        let from = world_box(0.0, 0.0, 100.0, 40.0);
        let at = |x, y| world_box(x, y, 100.0, 40.0);
        assert_eq!(
            connector_edges(from, at(3000.0, 900.0)),
            Some((1, 3)),
            "right to left"
        );
        assert_eq!(
            connector_edges(from, at(-500.0, 0.0)),
            Some((3, 1)),
            "left to right"
        );
        assert_eq!(
            connector_edges(from, at(20.0, 300.0)),
            Some((2, 0)),
            "down to top"
        );
        // Turned 30°: the edge it leaves by is one of its own, the one facing right.
        let turn = mastik_core::kurbo::Affine::rotate_about(
            30f64.to_radians(),
            mastik_core::kurbo::Point::new(50.0, 20.0),
        );
        let turned = from.map(|p| turn * p);
        let (e, _) = connector_edges(turned, at(3000.0, 0.0)).expect("an edge");
        let out = edge_mid(turned, e) - quad_centre(turned);
        assert!(
            out.normalize().x > 0.8,
            "the turned layer's right-facing edge"
        );
        let a = egui::pos2(100.0, 20.0);
        let pts = curve(a, egui::Vec2::X, egui::pos2(70.0, 300.0), -egui::Vec2::Y);
        let long = curve(a, egui::Vec2::X, egui::pos2(3000.0, 920.0), -egui::Vec2::X);
        for p in [&pts, &long] {
            let worst = p
                .windows(2)
                .map(|w| w[0].distance(w[1]))
                .fold(0.0, f32::max);
            assert!(worst <= CURVE_STEP * 1.5, "a short piece: {worst}");
        }
    }

    /// A stub to nothing on the page leaves by the edge facing out of its
    /// frame, decided in world space so the same at every zoom. flip:
    /// `stub_edge` always answering the right → fails at "out the top".
    #[test]
    fn a_stub_leaves_out_of_its_frame() {
        let frame = Some(quad_centre(world_box(0.0, 0.0, 400.0, 800.0)));
        let layer = |x, y| world_box(x - 30.0, y - 10.0, 60.0, 20.0);
        assert_eq!(stub_edge(layer(200.0, 30.0), frame), Some(0), "out the top");
        assert_eq!(
            stub_edge(layer(40.0, 400.0), frame),
            Some(3),
            "out the left"
        );
        assert_eq!(
            stub_edge(layer(220.0, 780.0), frame),
            Some(2),
            "out the bottom"
        );
        assert_eq!(
            stub_edge(layer(200.0, 400.0), None),
            Some(1),
            "no frame: the right"
        );
    }

    /// A pulled link snaps to the facing side of a screen it would land on,
    /// keeping it while the pointer is anywhere inside, and follows the pointer
    /// out. flip: `pulled_end` answering the pointer over a screen → fails at
    /// "snapped to the screen's facing side".
    #[test]
    fn a_pulled_link_snaps_into_the_screen_under_it() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let q = f.app.selection_quad(f.add, rect, 1.0).expect("on screen");
        let (edge, mid, _) = knob_dots(q)[0];
        assert!(edge_distance(q, edge, mid) < 0.01, "the dot is on its edge");
        assert!(edge_distance(q, edge, quad_box(q).center()) > 0.0);
        let cq = f.app.selection_quad(f.cart, rect, 1.0).expect("the cart");
        let cart = quad_box(cq);
        // From the right edge's dot, to the cart's left edge, which faces it.
        let side = screen_edge(cq, 3);
        for p in [cart.center(), cart.right_center() - egui::vec2(4.0, 0.0)] {
            let (b, out_b, ring) = f.app.pulled_end(f.add, 1, p, rect, 1.0);
            assert_eq!((b, out_b), side, "snapped to the screen's facing side");
            assert_eq!(out_b, -egui::Vec2::X);
            assert!(ring.is_some(), "the screen is ringed");
        }
        let outside = cart.right_center() + egui::vec2(60.0, 0.0);
        let (b, out_b, ring) = f.app.pulled_end(f.add, 1, outside, rect, 1.0);
        assert_eq!(
            (b, out_b, ring),
            (outside, egui::Vec2::ZERO, None),
            "out, it follows"
        );
    }

    /// The canvas's connectors: one per navigate, dotted inside a conditional, a
    /// dangling one kept with its gone target.
    #[test]
    fn connectors_follow_the_actions() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let gone = f.app.session.ids.mint();
        let t = Transition::default();
        let actions = vec![
            keyed(
                1,
                Action::Navigate {
                    to: f.cart,
                    transition: t,
                    keep_scroll: false,
                },
            ),
            keyed(
                2,
                Action::Conditional {
                    branches: vec![Branch {
                        when: Expr("true".into()),
                        actions: vec![keyed(
                            3,
                            Action::Navigate {
                                to: gone,
                                transition: t,
                                keep_scroll: false,
                            },
                        )],
                    }],
                    otherwise: Vec::new(),
                },
            ),
        ];
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.add,
                    reactions: vec![Keyed::new(
                        item(10),
                        Reaction {
                            trigger: Trigger::Click,
                            actions,
                        },
                    )],
                }]))
        );
        let page = f.app.session.doc.first_page();
        let links = links_on(&f.app.session.doc, page);
        assert_eq!(
            links,
            vec![
                Link {
                    from: f.add,
                    to: f.cart,
                    line: LinkLine::Solid,
                    at: ActionAt {
                        node: f.add,
                        reaction: item(10),
                        action: item(1),
                    },
                },
                Link {
                    from: f.add,
                    to: gone,
                    line: LinkLine::Dotted,
                    at: ActionAt {
                        node: f.add,
                        reaction: item(10),
                        action: item(3),
                    },
                },
            ]
        );
    }

    /// `action` on *Add to cart* as reaction `item(10)`'s one action `item(1)`,
    /// with prototype mode on.
    fn one_action(f: &mut F, action: Action) -> ActionAt {
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.add,
                    reactions: vec![Keyed::new(
                        item(10),
                        Reaction {
                            trigger: Trigger::Click,
                            actions: vec![keyed(1, action)],
                        },
                    )],
                }]))
        );
        f.app.session.workspace = Workspace::Prototype;
        ActionAt {
            node: f.add,
            reaction: item(10),
            action: item(1),
        }
    }

    /// A connector answers a press a few points off its line, not one well
    /// clear of it, and a click on it selects its layer with the action open.
    /// flip: `LINK_PICK` at the line's half-width → fails at "off the line".
    #[test]
    fn a_click_on_a_connector_opens_its_action() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let to = f.cart;
        let at = one_action(
            &mut f,
            Action::Navigate {
                to,
                transition: Transition::default(),
                keep_scroll: false,
            },
        );
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let _ = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            f.app.draw_prototype_links(ui, &painter, rect, 1.0);
        });
        let mid = {
            let drawn = f.app.proto.hits.links_drawn.borrow();
            assert_eq!(drawn.len(), 1, "fixture: one connector drawn");
            drawn[0].1[drawn[0].1.len() / 2]
        };
        assert_eq!(
            f.app.connector_at(mid + egui::vec2(0.0, 6.0), rect, 1.0),
            Some(at),
            "off the line"
        );
        assert_eq!(
            f.app.connector_at(mid + egui::vec2(0.0, 14.0), rect, 1.0),
            None,
            "well clear of it"
        );
        f.app.session.selection.set(vec![f.cart]);
        f.app.open_link(at);
        assert_eq!(f.app.session.selection.single(), Some(f.add));
        assert_eq!(f.app.popovers.action, Some(at));
    }

    /// A main in a set whose state property ties Hover lists Hover as playing
    /// live; untied, nothing; a plain layer, nothing.
    /// flip: `live_states` taking Pressed alone → fails at "tied";
    /// `state_instance` without its main-variant walk → fails at "a main variant".
    #[test]
    fn a_tied_hover_plays_live() {
        use mastik_core::variant::{Interaction, VariantProp, VariantSet};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let root = f.app.session.doc.first_page();
        let [set, rest, hover] = [(); 3].map(|_| f.app.session.ids.mint());
        let frame = |id, parent, index, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(80.0, 30.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some(name.into()),
        };
        let mut prop = VariantProp::new("State", vec!["Default".into(), "Hovered".into()]);
        let mut ops = vec![
            frame(set, root, 0, "Button"),
            frame(rest, set, 0, "Default"),
            frame(hover, set, 1, "Hovered"),
        ];
        for v in [rest, hover] {
            ops.push(Operation::SetComponent {
                id: v,
                component: true,
            });
        }
        ops.push(Operation::SetVariantSet {
            id: set,
            set: Some(VariantSet {
                props: vec![prop.clone()],
            }),
        });
        for (v, value) in [(rest, "Default"), (hover, "Hovered")] {
            ops.push(Operation::SetVariant {
                id: v,
                values: vec![value.into()],
            });
        }
        assert!(f.app.session.commit(Transaction(ops)));
        assert!(live_states(&f.app.session.doc, rest).is_empty(), "untied");
        prop.states.insert("Hovered".into(), Interaction::Hover);
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetVariantSet {
                    id: set,
                    set: Some(VariantSet { props: vec![prop] }),
                }]))
        );
        assert_eq!(
            live_states(&f.app.session.doc, rest),
            vec![("Hover", "Hovered".to_string())],
            "tied"
        );
        assert!(
            live_states(&f.app.session.doc, f.add).is_empty(),
            "a plain layer"
        );
        // A main variant changes its own state, to the set's next variant: what
        // a state that moves on is built from.
        let doc = &f.app.session.doc;
        assert_eq!(state_instance(doc, rest), Some(rest), "a main variant");
        let Some(Action::ChangeState { instance, to, .. }) =
            new_action(doc, rest, ActionKind::ChangeState)
        else {
            panic!("Change to on a main variant");
        };
        assert_eq!((instance, to), (rest, hover));
    }

    /// `{` in an expression lists the variables whose names hold what follows
    /// it, and nothing once the name is closed; `@` opens nothing.
    /// flip: `at_rows` ignoring the query → fails at "filtered".
    #[test]
    fn an_at_lists_the_variables_it_may_name() {
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let mode = f.app.session.ids.mint_mode();
        let [a, b] = [(); 2].map(|_| f.app.session.ids.mint_var());
        let number = |id, name: &str| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::Number,
                cells: [(mode, Cell::Number(0.0))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        assert!(f.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            number(a, "cartCount"),
            number(b, "signedIn"),
        ])));
        let names = |t: &str| -> Vec<String> {
            at_rows(&f.app.session.doc, t, Reads::Vars)
                .into_iter()
                .map(|r| r.label)
                .collect()
        };
        assert_eq!(names("1 + {"), vec!["cartCount", "signedIn"]);
        assert_eq!(names("1 + {cart"), vec!["cartCount"], "filtered");
        assert!(names("{cartCount} + 1").is_empty(), "closed by its brace");
        assert!(names("1 + @cart").is_empty(), "`@` is no opener");
    }

    /// An open `{` lists variables and tables, narrowing as the name is typed,
    /// spaces and all; `}` or a quote around it closes the list; a pick keeps the brace.
    /// flip: `name_opener` skipping the brace scan → fails at "opens on a brace".
    #[test]
    fn a_brace_lists_what_it_may_name() {
        use mastik_core::chart::{Column, ColumnId, Table};
        use mastik_core::list::DataSet;
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let mode = f.app.session.ids.mint_mode();
        let [a, b] = [(); 2].map(|_| f.app.session.ids.mint_var());
        let number = |id, name: &str| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind: VarKind::Number,
                cells: [(mode, Cell::Number(0.0))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        let set = f.app.session.ids.mint_data_set();
        assert!(f.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            number(a, "cart count"),
            number(b, "signedIn"),
            Operation::SetDataSet {
                id: set,
                set: Some(Box::new(DataSet {
                    id: set,
                    name: "Cart items".into(),
                    table: Table {
                        columns: vec![Column {
                            id: ColumnId(0),
                            name: "Line".into(),
                        }],
                        rows: vec![vec!["42".into()]],
                    },
                    source: None,
                    pictures: Vec::new(),
                })),
            },
        ])));
        let doc = &f.app.session.doc;
        let rows = |t: &str| at_rows(doc, t, Reads::Tables(None));
        let labels = |t: &str| -> Vec<String> { rows(t).into_iter().map(|r| r.label).collect() };
        assert_eq!(
            labels("1 + {"),
            vec!["cart count", "signedIn", "Cart items"],
            "opens on a brace"
        );
        assert_eq!(labels("{cart c"), vec!["cart count"], "a space narrows");
        assert!(labels("{cart count}").is_empty(), "closed by its brace");
        assert!(labels("\"{\" + 1").is_empty(), "a brace inside quotes");
        assert_eq!(labels("\"a}\" + {sig"), vec!["signedIn"], "after a quote");
        assert_eq!(
            labels("{Cart items.Line."),
            vec!["sum", "min", "max", "avg"]
        );
        // A pick writes the whole name in braces, or the next step after `{`.
        let pick = |t: &str, label: &str| {
            let row = rows(t).into_iter().find(|r| r.label == label).unwrap();
            picked(t, &row)
        };
        assert_eq!(pick("1 + {ca", "cart count"), "1 + {cart count}");
        assert_eq!(pick("1 + {Ca", "Cart items"), "1 + {Cart items.");
    }

    /// `{` lists the tables after the variables; a table's dot lists its count,
    /// its rows and its number columns, a column's dot its totals, and a pick of
    /// the last step writes the whole read, which stores by ids.
    /// flip: `at_rows` leaving out the tables → fails at "tables after";
    /// listing text columns at the table's step → fails at "no totals to open".
    #[test]
    fn a_brace_lists_tables_and_then_what_they_hold() {
        use mastik_core::chart::{Column, ColumnId, Table};
        use mastik_core::list::DataSet;
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let id = f.app.session.ids.mint_data_set();
        let set = DataSet {
            id,
            name: "Cart items".into(),
            table: Table {
                columns: vec![
                    Column {
                        id: ColumnId(0),
                        name: "Name".into(),
                    },
                    Column {
                        id: ColumnId(1),
                        name: "Line".into(),
                    },
                ],
                rows: vec![vec!["Shirt".into(), "42".into()]],
            },
            source: None,
            pictures: Vec::new(),
        };
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetDataSet {
                    id,
                    set: Some(Box::new(set)),
                }]))
        );
        let doc = &f.app.session.doc;
        let rows = |t: &str| at_rows(doc, t, Reads::Tables(None));
        let labels = |t: &str| -> Vec<String> { rows(t).into_iter().map(|r| r.label).collect() };
        assert_eq!(
            labels("{"),
            vec!["Cart items"],
            "tables after the variables"
        );
        assert_eq!(
            rows("{Cart i")[0].insert,
            "Cart items.",
            "a space inside a table's name"
        );
        assert!(
            at_rows(doc, "{", Reads::Vars).is_empty(),
            "a list filter reads no table"
        );
        assert_eq!(
            labels("{Cart items."),
            vec!["rows", "opened", "first", "last", "Line"],
            "a text column has no totals to open"
        );
        assert!(labels("{Cart items.Name.").is_empty(), "nor after its dot");
        let line = rows("{Cart items.Li").pop().unwrap();
        assert_eq!(
            (line.insert.as_str(), line.done),
            ("Cart items.Line.", false)
        );
        assert_eq!(
            labels("{Cart items.Line."),
            vec!["sum", "min", "max", "avg"]
        );
        let cell = rows("{Cart items.first.Na").pop().unwrap();
        assert_eq!(
            (cell.insert.as_str(), cell.done),
            ("Cart items.first.Name", true)
        );
        let typed = format!("{{{}}} + 1", rows("{Cart items.Line.s")[0].insert);
        let e = expr_stored(doc, &typed, Some(VarKind::Number), Reads::Tables(None)).unwrap();
        assert_eq!(expr_shown(doc, &e), "{Cart items.Line.sum} + 1");
        assert!(
            expr_stored(doc, "{row.Name}", None, Reads::Tables(None)).is_err(),
            "row outside a row action"
        );
        assert!(expr_stored(doc, "{row.Name}", None, Reads::Tables(Some(id))).is_ok());
        assert!(labels("{row.").is_empty() && !rows("{").iter().any(|r| r.label == "row"));
        let in_row = at_rows(doc, "{", Reads::Tables(Some(id)));
        assert_eq!(
            in_row[0].label, "row",
            "the acted-on row inside a row action"
        );
    }

    /// A new *Set variable* on a text variable reads before anything is typed,
    /// so it never refuses the export; a new condition starts at the first
    /// boolean variable. flip: `keeps` answering an empty expression → fails at
    /// "reads".
    #[test]
    fn new_set_variable_and_condition_read_as_added() {
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let mode = f.app.session.ids.mint_mode();
        let [text, flag] = [(); 2].map(|_| f.app.session.ids.mint_var());
        let var = |id, name: &str, kind, cell| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind,
                cells: [(mode, cell)].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        assert!(f.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            var(text, "greeting", VarKind::String, Cell::String("Hi".into())),
            var(flag, "signedIn", VarKind::Boolean, Cell::Boolean(false)),
        ])));
        let doc = &f.app.session.doc;
        let Some(Action::SetVariable {
            change: VarChange::Set { to },
            ..
        }) = new_action(doc, f.add, ActionKind::SetVariable)
        else {
            panic!("a Set on the text variable");
        };
        assert!(to.check().is_ok(), "reads: {to:?}");
        let Some(Action::Conditional { branches, .. }) =
            new_action(doc, f.add, ActionKind::Conditional)
        else {
            panic!("a conditional");
        };
        assert_eq!(branches[0].when.vars(), vec![flag], "the first flag");
    }

    /// A frame's own *After delay* going back to a frame on its left leaves from
    /// its name tag and arches over both frames; a link going forward does not.
    /// flip: `goes_back` answering `None` → fails at "crests above the frames";
    /// `leaves_from_tag` false → fails at "from the name tag".
    #[test]
    fn a_link_going_back_arches_over_the_frames() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let (home, cart) = (f.home, f.cart);
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: cart,
                    reactions: vec![Keyed::new(
                        item(20),
                        Reaction {
                            trigger: Trigger::After { ms: 1000 },
                            actions: vec![keyed(
                                21,
                                Action::Navigate {
                                    to: home,
                                    transition: Transition::default(),
                                    keep_scroll: false,
                                },
                            )],
                        },
                    )],
                }]))
        );
        f.app.session.workspace = Workspace::Prototype;
        // Panned down, so the frames' tops and the cart's name tag are on screen.
        f.app
            .session
            .camera
            .pan_pixels(mastik_core::kurbo::Vec2::new(0.0, 600.0));
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1600.0));
        let mut tag = None;
        let _ = ctx.run_ui(Default::default(), |ui| {
            let painter = ui.painter().clone();
            f.app.draw_prototype_links(ui, &painter, rect, 1.0);
            tag = f.app.frame_label(ui, cart, rect, 1.0).map(|(r, _)| r);
        });
        let drawn = f.app.proto.hits.links_drawn.borrow();
        let pts = &drawn
            .iter()
            .find(|(at, _)| at.reaction == item(20))
            .expect("drawn")
            .1;
        let top = f
            .app
            .selection_quad(home, rect, 1.0)
            .expect("home on screen")[0]
            .y;
        let crest = pts.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
        assert!(
            crest <= top - BACK_RISE + 1.0,
            "crests above the frames: {crest} vs {top}"
        );
        let tag = tag.unwrap_or_else(|| {
            panic!(
                "the cart's name tag: {:?}",
                f.app.selection_quad(cart, rect, 1.0)
            )
        });
        assert!(
            pts[0].distance(egui::pos2(tag.right() + 4.0, tag.center().y)) < 1.0,
            "from the name tag"
        );
    }

    /// A flow chip is drawn only for a start on this page, and private mode
    /// numbers it by its place among the page's flows; a screen's *Starts the
    /// flow* line masks the name too.
    /// flip: `flow_chips` without its page test → fails at "moved off";
    /// numbering by the chips drawn → fails at "its place";
    /// `flow_start_row` with the raw name → fails at "masked under the frame".
    #[test]
    fn flow_chips_stay_on_their_page_and_mask_by_place() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let page = f.app.session.page;
        let flow = |n: &str, start| Flow {
            name: n.into(),
            start,
            modes: Vec::new(),
            values: Vec::new(),
        };
        assert!(f.app.session.commit(Transaction(vec![Operation::SetFlows {
            id: page,
            flows: vec![
                Keyed::new(item(1), flow("Zqx onboarding", f.home)),
                Keyed::new(item(2), flow("Zqx checkout", f.cart)),
            ],
        }])));
        f.app.session.workspace = Workspace::Prototype;
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1600.0, 1600.0));
        let words = |app: &MastikApp| {
            let mut out = Vec::new();
            let _ = ctx.run_ui(Default::default(), |ui| {
                out = app.flow_chips(ui, rect, 1.0);
            });
            out.into_iter().map(|(.., w)| w).collect::<Vec<_>>()
        };
        assert_eq!(words(&f.app).len(), 2, "both starts are on this page");

        let start_line = |app: &mut MastikApp, id| {
            let out = ctx.run_ui(Default::default(), |ui| app.flow_start_row(ui, id));
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert!(
            start_line(&mut f.app, f.cart).contains("Zqx checkout"),
            "control: the name under the frame"
        );
        crate::private::set(true);
        let masked = start_line(&mut f.app, f.cart);
        crate::private::set(false);
        assert!(
            masked.contains("Flow 2") && !masked.contains("Zqx"),
            "masked under the frame: {masked}"
        );

        // Move Home, the first flow's start, to a new page, and come back.
        f.app.add_page();
        let other = f.app.session.page;
        f.app.cancel_page_rename();
        f.app.go_to_page(page);
        assert_ne!(other, page, "the fixture made a second page");
        f.app.session.selection.set(vec![f.home]);
        f.app.move_selection_to_page(other);
        assert_eq!(f.app.session.doc.page_of(f.home), Some(other), "moved");

        assert_eq!(words(&f.app), vec!["Zqx checkout"], "moved off");
        crate::private::set(true);
        let masked = words(&f.app);
        crate::private::set(false);
        assert_eq!(masked, vec!["Flow 2"], "its place among the page's flows");
    }

    /// A typed flow or snap point name commits trimmed, and neither an empty
    /// nor an unchanged one renames.
    /// flip: `new_name` without its `trim` → fails at "trimmed"; without its
    /// empty test → fails at "blank".
    #[test]
    fn a_typed_name_is_trimmed_and_never_blank() {
        assert_eq!(
            new_name(" Rest ", "Old").as_deref(),
            Some("Rest"),
            "trimmed"
        );
        assert_eq!(new_name("   ", "Old"), None, "blank");
        assert_eq!(new_name("Old ", "Old"), None, "unchanged");
    }

    /// A starting-value row's dropdown shows the variables another row sets
    /// disabled, with the reason, but never its own pick.
    /// flip: `taken_why` without its `current` test → fails at "its own pick".
    #[test]
    fn a_variable_another_row_sets_is_taken() {
        let mut ids = mastik_core::IdSource::new(0x7A);
        let (a, b, c) = (ids.mint_var(), ids.mint_var(), ids.mint_var());
        let set = [a, b];
        let taken = Some((&set[..], "Another row sets it"));
        assert_eq!(
            taken_why(b, Some(a), taken),
            Some("Another row sets it"),
            "taken"
        );
        assert_eq!(taken_why(a, Some(a), taken), None, "its own pick");
        assert_eq!(taken_why(c, Some(a), taken), None, "free");
        assert_eq!(taken_why(b, Some(a), None), None, "no list");
    }

    /// A flow's starting-mode row offers its own collection and those no other
    /// row names: one mode per collection.
    /// flip: `free_collections` keeping every collection → fails at "one mode
    /// per collection".
    #[test]
    fn a_flow_starts_one_mode_per_collection() {
        use mastik_core::variable::{Collection, Mode};
        let mut ids = mastik_core::IdSource::new(0x7B);
        let mut doc = mastik_core::Document::new(ids.mint());
        let mut add = |doc: &mut mastik_core::Document, name: &str| {
            let modes: Vec<Mode> = ["Light", "Dark"]
                .iter()
                .map(|n| Mode {
                    id: ids.mint_mode(),
                    name: (*n).into(),
                })
                .collect();
            let first = modes[0].id;
            doc.apply(&Transaction(vec![Operation::AddCollection {
                collection: Collection {
                    id: ids.mint_collection(),
                    name: name.into(),
                    modes,
                    breakpoints: None,
                },
                index: 0,
            }]))
            .expect("the collection");
            first
        };
        let theme = add(&mut doc, "Theme");
        let _brand = add(&mut doc, "Brand");
        let t = doc.variables();
        let cols = t.switchable();
        let names =
            |free: Vec<Switchable<'_>>| free.into_iter().map(|c| c.name).collect::<Vec<_>>();
        let theme_col = cols.iter().find(|c| c.name == "Theme");
        let brand_col = cols.iter().find(|c| c.name == "Brand");
        // The Theme row may stay on Theme or move to Brand; a Brand row may not
        // move to Theme, which the other row names.
        assert_eq!(
            names(free_collections(t, &cols, &[theme], theme_col)).len(),
            cols.len(),
            "its own and the free ones"
        );
        assert!(
            !names(free_collections(t, &cols, &[theme], brand_col)).contains(&"Theme".to_string()),
            "one mode per collection"
        );
    }

    /// A flow's row shows its name masked by its place in private mode, as
    /// every other flow name is.
    /// flip: `flow_row` showing `f.name` rather than `private::flow` → fails at
    /// "masked in the card".
    #[test]
    fn the_flows_card_masks_a_flows_name() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let page = f.app.session.page;
        assert!(f.app.session.commit(Transaction(vec![Operation::SetFlows {
            id: page,
            flows: vec![Keyed::new(
                item(1),
                Flow {
                    name: "Zqx checkout".into(),
                    start: f.cart,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            )],
        }])));
        let drawn = |app: &mut MastikApp| {
            let out = ctx.run_ui(Default::default(), |ui| app.flows_card(ui));
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                    _ => None,
                })
                .collect::<String>()
        };
        assert!(drawn(&mut f.app).contains("Zqx"), "control: the name shows");
        crate::private::set(true);
        let masked = drawn(&mut f.app);
        crate::private::set(false);
        assert!(
            masked.contains("Flow 1") && !masked.contains("Zqx"),
            "masked in the card: {masked}"
        );
    }

    /// A manual overlay's ghost sits at its offset from the opening layer's
    /// top-left, at half strength, wearing ids no document holds; a drop writes
    /// the offset in whole points.
    /// flip: `placing_rect` measuring from the page's origin → fails at "by the layer".
    #[test]
    fn a_manual_overlay_is_placed_by_its_ghost() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        let at = one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings {
                    position: OverlayPosition::Manual { x: 0.0, y: 48.0 },
                    ..OverlaySettings::default()
                },
                transition: Transition::default(),
            },
        );
        assert!(f.app.overlay_placing().is_none(), "no popover, no ghost");
        f.app.session.selection.set(vec![f.add]);
        f.app.popovers.action = Some(at);
        let p = f.app.overlay_placing().expect("placing");
        let r = f.app.placing_rect(&p).expect("a box");
        assert_eq!(
            (r.x0, r.y0, r.width(), r.height()),
            (20.0, 68.0, 400.0, 800.0),
            "by the layer"
        );
        let (_, ghost) = f.app.overlay_ghost().expect("a ghost");
        assert_eq!(ghost.node.transform.translation(), Vec2::new(20.0, 68.0));
        assert_eq!(ghost.node.opacity, PLACING_ALPHA);
        assert!(
            f.app.session.doc.get(ghost.node.id).is_none(),
            "its own ids"
        );
        f.app.drop_overlay(at, Vec2::new(10.4, 30.6));
        let n = f.app.session.doc.get(f.add).expect("the layer");
        let Action::OpenOverlay { settings, .. } = &n.reactions()[0].actions[0].value else {
            panic!("fixture: the overlay action");
        };
        assert_eq!(
            settings.position,
            OverlayPosition::Manual { x: 10.0, y: 31.0 }
        );
    }

    /// An overlay's shade is a colour slot: a picker drag is held and read back
    /// before it commits, and a write lands on that action alone as one step.
    /// flip: `preview_backdrop` not called from `preview_slot` → fails at "held".
    #[test]
    fn an_overlay_shade_is_a_colour_slot_the_picker_drags() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        let black = mastik_core::peniko::Color::from_rgba8(0, 0, 0, 102);
        let at = one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings {
                    backdrop: Some(black),
                    ..OverlaySettings::default()
                },
                transition: Transition::default(),
            },
        );
        let slot = PaintSlot::Backdrop(at.action);
        let solid = |b: Option<mastik_core::Brush>| match b {
            Some(mastik_core::Brush::Solid(c)) => Some(c.to_rgba8().to_u8_array()),
            _ => None,
        };
        assert_eq!(solid(f.app.slot_brush(f.add, slot)), Some([0, 0, 0, 102]));
        let red = mastik_core::peniko::Color::from_rgba8(200, 0, 0, 51);
        assert!(
            f.app
                .preview_slot(f.add, slot, mastik_core::Brush::Solid(red))
        );
        assert_eq!(
            solid(f.app.slot_brush(f.add, slot)),
            Some([200, 0, 0, 51]),
            "held"
        );
        assert_eq!(
            backdrop_of(&f.app.session.doc, f.add, at.action),
            Some(black),
            "not yet saved"
        );
        f.app
            .write_slot(f.add, slot, mastik_core::Brush::Solid(red));
        assert!(f.app.in_flight.backdrop_paint.is_none(), "the buffer ends");
        assert_eq!(
            backdrop_of(&f.app.session.doc, f.add, at.action).map(|c| c.to_rgba8().to_u8_array()),
            Some([200, 0, 0, 51])
        );
    }

    /// A dragged ghost snaps its box to a frame's corner as a moved layer does,
    /// and covers the layer under it: no hover, no link dot.
    /// flip: `snapped_overlay` answering `from + delta` unsnapped → fails at "the
    /// frame's corner"; `pointed_at` without its ghost check → fails at "covered".
    #[test]
    fn a_placed_overlay_snaps_and_covers_what_is_under_it() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        let at = one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings {
                    position: OverlayPosition::Manual { x: 0.0, y: 0.0 },
                    ..OverlaySettings::default()
                },
                transition: Transition::default(),
            },
        );
        f.app.canvas_px = (1200, 900);
        f.app.session.camera.zoom = 1.0;
        f.app.session.camera.center = mastik_core::kurbo::Point::new(600.0, 450.0);
        f.app.popovers.action = Some(at);
        // From (0, 48) the ghost's box is at (20, 68); dragged 2 and 1 short of
        // Home's top-left.
        let grab = mastik_core::kurbo::Point::new(100.0, 100.0);
        let (to, _) = f.app.snapped_overlay(
            Vec2::new(0.0, 48.0),
            grab,
            grab + Vec2::new(-18.0, -67.0),
            false,
        );
        assert_eq!(to, Vec2::new(-20.0, -20.0), "the frame's corner");
        // *Add to cart*, under the ghost at its saved (0, 0), answers the pointer
        // until the ghost is drawn.
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let over = f
            .app
            .to_screen(mastik_core::kurbo::Point::new(60.0, 40.0), rect, 1.0);
        let mut seen = Vec::new();
        for frame in 0..4 {
            let input = egui::RawInput {
                screen_rect: Some(rect),
                events: vec![egui::Event::PointerMoved(over)],
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                let resp = ui.interact(rect, ui.scope_id().with("canvas"), egui::Sense::hover());
                let painter = ui.painter().clone();
                seen.push(f.app.pointed_at(ui, rect, 1.0, &resp));
                if frame >= 2 {
                    f.app.draw_placing(ui, &painter, rect, 1.0);
                }
            });
        }
        assert!(seen[2].is_some(), "fixture: a layer under the pointer");
        assert_eq!(seen[3], None, "covered");
        assert!(f.app.link_knob_at(over, rect, 1.0).is_none());
    }

    /// A snap point's ghost sits at its offset from the layer's box, keeps to
    /// the layer's axis when dragged, and its drop moves the point.
    ///
    /// flip: `moved_proto_mark` not holding a ghost to its layer's axis → fails
    /// at "held to the axis".
    #[test]
    fn a_snap_point_is_placed_by_its_ghost() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let point = f.app.session.ids.mint_item();
        let play = LayerPlay {
            follow: Some(Follow {
                axis: ScrollAxis::Vertical,
                points: vec![Keyed::new(
                    point,
                    DragPoint {
                        name: "Closed".into(),
                        x: 0.0,
                        y: 100.0,
                    },
                )],
                ..Follow::default()
            }),
            ..LayerPlay::default()
        };
        f.app
            .commit_edit(Transaction(vec![Operation::SetPlay { id: f.add, play }]));
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set(vec![f.add]);
        let ghosts = f.app.snap_ghosts();
        assert_eq!(ghosts.len(), 1);
        let r = ghosts[0].2;
        assert_eq!(
            (r.x0, r.y0, r.width(), r.height()),
            (20.0, 120.0, 100.0, 40.0)
        );
        let mark = ghosts[0].0;
        let grab = mastik_core::kurbo::Point::new(50.0, 130.0);
        let (to, _) = f.app.moved_proto_mark(
            mark,
            grab,
            Vec2::new(0.0, 100.0),
            grab + Vec2::new(30.0, 57.0),
            false,
            false,
        );
        assert_eq!(to, Vec2::new(0.0, 157.0), "held to the axis");
        f.app.drop_proto_mark(mark, to);
        let n = f.app.session.doc.get(f.add).unwrap();
        let p = &n.play().follow.as_ref().unwrap().points[0].value;
        assert_eq!((p.x, p.y), (0.0, 157.0));
    }

    /// A new snap point is the first free *Point n*, n steps along the layer's
    /// axis: across for a horizontal layer, down otherwise.
    /// flip: `new_drag_point` without its `Horizontal` arm → fails at "across".
    #[test]
    fn a_new_snap_point_steps_along_the_axis() {
        let follow = |axis, names: &[&str]| Follow {
            axis,
            points: names
                .iter()
                .enumerate()
                .map(|(i, n)| {
                    Keyed::new(
                        item(i as u32 + 1),
                        DragPoint {
                            name: (*n).into(),
                            x: 0.0,
                            y: 0.0,
                        },
                    )
                })
                .collect(),
            ..Follow::default()
        };
        let at = |p: DragPoint| (p.name, p.x, p.y);
        assert_eq!(
            at(new_drag_point(&follow(ScrollAxis::Horizontal, &[]))),
            ("Point 1".into(), 100.0, 0.0),
            "across"
        );
        assert_eq!(
            at(new_drag_point(&follow(ScrollAxis::Vertical, &[]))),
            ("Point 1".into(), 0.0, 100.0),
            "down"
        );
        assert_eq!(
            at(new_drag_point(&follow(ScrollAxis::Both, &["Point 1"]))),
            ("Point 2".into(), 0.0, 200.0),
            "the first free number, a step further"
        );
    }

    /// The drawn point's name field reads *Start* until renamed, keeps what is
    /// typed from frame to frame, gives it up on `Escape`, and commits it on
    /// `Enter`; typing *Start* back clears the rename.
    /// flip: `point_name_field` reading `resp.lost_focus()` with no `ui::Draft`
    /// → fails at "kept across frames"; taking the draft on any defocus, `Escape`
    /// included → fails at "Escape gives it up".
    #[test]
    fn a_snap_point_name_is_a_draft() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let play = LayerPlay {
            follow: Some(Follow::default()),
            ..LayerPlay::default()
        };
        f.app
            .commit_edit(Transaction(vec![Operation::SetPlay { id: f.add, play }]));
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set_one(f.add);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        let field_at = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
        };
        let drawn = |app: &MastikApp| {
            let n = app.session.doc.get(f.add).unwrap();
            n.play().follow.as_ref().unwrap().drawn.clone()
        };
        // Click into the field, select its text, and type over it.
        let type_over = |app: &mut MastikApp, at: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, vec![egui::Event::PointerMoved(at), press(true)]);
            frame(app, vec![press(false)]);
            frame(
                app,
                vec![
                    key(egui::Key::A, egui::Modifiers::COMMAND),
                    egui::Event::Text("Rest".into()),
                ],
            );
        };
        let mut out = frame(&mut f.app, vec![]);
        for _ in 0..3 {
            out = frame(&mut f.app, vec![]);
        }
        let at = field_at(&out, "Start").expect("the drawn point reads Start");
        type_over(&mut f.app, at);
        let out = frame(&mut f.app, vec![]);
        assert!(field_at(&out, "Rest").is_some(), "kept across frames");
        frame(
            &mut f.app,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        let out = frame(&mut f.app, vec![]);
        assert_eq!(drawn(&f.app), None, "Escape gives it up");
        assert!(field_at(&out, "Start").is_some(), "the old name is back");
        type_over(&mut f.app, at);
        frame(
            &mut f.app,
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        assert_eq!(drawn(&f.app).as_deref(), Some("Rest"), "Enter commits");
        for _ in 0..3 {
            frame(&mut f.app, vec![]);
        }
        let out = frame(&mut f.app, vec![]);
        let at = field_at(&out, "Rest").expect("the new name shows");
        type_over(&mut f.app, at);
        frame(&mut f.app, vec![]);
        // Typed back over the select-all, the default name clears the rename.
        frame(
            &mut f.app,
            vec![
                key(egui::Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text(DRAWN_POINT.into()),
                key(egui::Key::Enter, egui::Modifiers::NONE),
            ],
        );
        assert_eq!(drawn(&f.app), None, "the default name clears it");
    }

    /// A number typed into the popover's *Duration* is given up on `Escape`, as
    /// every valved field's is, and committed on `Enter`.
    /// flip: `timing_fields`' gate without `escaped` → fails at "Escape gives it up".
    #[test]
    fn escape_abandons_a_typed_duration() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let to = f.cart;
        let open = one_action(
            &mut f,
            Action::Navigate {
                to,
                transition: Transition::default(),
                keep_scroll: false,
            },
        );
        let ms = |app: &MastikApp| {
            let n = app
                .session
                .doc
                .get(app.session.selection.single().unwrap())
                .unwrap();
            match &n.reactions()[0].actions[0].value {
                Action::Navigate { transition, .. } => match transition.timing {
                    Timing::Ease { ms, .. } => f64::from(ms),
                    Timing::Spring { .. } => panic!("fixture: an eased transition"),
                },
                _ => panic!("fixture: the navigate action"),
            }
        };
        escape_then_enter(&ctx, &mut f, open, "300", &ms);
    }

    // --- the ease graph's handles -------------------------------------------

    /// One headless frame of the inspector, 280 wide, with `events` (in Motion
    /// mode the Key popover's rows instead, which hold a key's graph); the clock
    /// a second on, so a popover's fade has finished and its grounds are opaque.
    fn graph_frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 2400.0),
            )),
            time: Some(ctx.input(|i| i.time) + 1.0),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui::claim_popup_escape(ui.ctx());
            ui.set_max_width(280.0);
            match app.motion_mode() {
                true => app.key_body(ui, 250.0),
                false => app.inspector_ui(ui),
            }
        })
    }

    /// The ease graph's ground and its two handles, P1 first, as `out` painted them.
    fn graph_handles(out: &egui::FullOutput) -> (egui::Rect, Vec<egui::Pos2>) {
        fn walk(s: &egui::Shape, grounds: &mut Vec<egui::Rect>, dots: &mut Vec<egui::Pos2>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, grounds, dots)),
                egui::Shape::Rect(r)
                    if r.rect.height() == ui::EASE_GRAPH_H && r.fill == color::field() =>
                {
                    grounds.push(r.rect)
                }
                egui::Shape::Circle(c) if c.radius == ui::HANDLE_R => dots.push(c.center),
                _ => {}
            }
        }
        let (mut grounds, mut dots) = (Vec::new(), Vec::new());
        for c in &out.shapes {
            walk(&c.shape, &mut grounds, &mut dots);
        }
        assert_eq!(grounds.len(), 1, "fixture: one ease graph on screen");
        let ground = grounds[0];
        dots.retain(|d| ground.contains(*d));
        (ground, dots)
    }

    /// Pump frames until the inspector settles; answers the graph as drawn then.
    fn settled_graph(ctx: &egui::Context, app: &mut MastikApp) -> (egui::Rect, Vec<egui::Pos2>) {
        let mut out = graph_frame(ctx, app, vec![]);
        for _ in 0..4 {
            out = graph_frame(ctx, app, vec![]);
        }
        graph_handles(&out)
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Press at `from` and move through `path`, a frame at a time, still held.
    fn press_and_move(
        ctx: &egui::Context,
        app: &mut MastikApp,
        from: egui::Pos2,
        path: &[egui::Pos2],
    ) {
        graph_frame(ctx, app, vec![egui::Event::PointerMoved(from)]);
        graph_frame(ctx, app, vec![button(from, true)]);
        for p in path {
            graph_frame(ctx, app, vec![egui::Event::PointerMoved(*p)]);
        }
    }

    /// The navigate action's curve in `f`'s popover fixture.
    fn nav_curve(app: &MastikApp) -> Easing {
        let n = app
            .session
            .doc
            .get(app.session.selection.single().unwrap())
            .unwrap();
        match &n.reactions()[0].actions[0].value {
            Action::Navigate {
                transition:
                    Transition {
                        timing: Timing::Ease { curve, .. },
                        ..
                    },
                ..
            } => *curve,
            other => panic!("fixture: an eased navigate, not {other:?}"),
        }
    }

    /// `f`'s add button holding a navigate eased by `curve`, its popover open.
    fn popover_with(ctx: &egui::Context, curve: Easing) -> F {
        crate::theme::install(ctx);
        let mut f = fixture(ctx);
        let to = f.cart;
        let transition = Transition {
            timing: Timing::Ease { curve, ms: 300 },
            ..Transition::default()
        };
        let open = one_action(
            &mut f,
            Action::Navigate {
                to,
                transition,
                keep_scroll: false,
            },
        );
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        f
    }

    /// A drag of a preset curve's first handle writes a custom cubic on release,
    /// as one *Set transition* step, the second handle where the preset had it.
    /// flip: `ease_graph` answering `dropped` on every dragged frame, not only
    /// on release → fails at "nothing written mid-drag".
    #[test]
    fn dragging_a_presets_handle_makes_it_a_custom_curve_in_one_step() {
        let ctx = crate::theme::test_context();
        let mut f = popover_with(&ctx, Easing::EaseOut);
        let (_, handles) = settled_graph(&ctx, &mut f.app);
        assert_eq!(handles.len(), 2, "fixture: a curve shows two handles");
        let p1 = handles[0];
        let depth = f.app.session.history.undo_depth();
        let by = |d: f32| p1 + egui::vec2(2.0 * d, -d);
        press_and_move(&ctx, &mut f.app, p1, &[by(5.0), by(10.0), by(15.0)]);
        assert_eq!(
            nav_curve(&f.app),
            Easing::EaseOut,
            "nothing written mid-drag"
        );
        graph_frame(&ctx, &mut f.app, vec![button(by(15.0), false)]);
        graph_frame(&ctx, &mut f.app, vec![]);
        let Easing::Cubic([x1, y1, x2, y2]) = nav_curve(&f.app) else {
            panic!("a cubic, not {:?}", nav_curve(&f.app));
        };
        assert!(
            x1 > 0.05 && y1 > 0.05,
            "P1 carried right and up: {x1}, {y1}"
        );
        assert_eq!([x2, y2], [0.58, 1.0], "P2 stays the preset's");
        assert_eq!(f.app.session.history.undo_depth(), depth + 1, "one step");
        let top = f.app.session.history.done().last().unwrap();
        assert_eq!(top.note.label, "Set transition");
    }

    /// `Escape` mid-drag of a graph handle puts the curve back and keeps the
    /// action's popover open, as it does mid-scrub of a field.
    /// flip: `timing_fields` not arming `InFlight::held_scrub` for the graph →
    /// fails at "the popover stays".
    #[test]
    fn escape_mid_drag_of_a_graph_handle_keeps_the_popover() {
        let ctx = crate::theme::test_context();
        let mut f = popover_with(&ctx, Easing::EaseOut);
        // A whole frame of the app, the clock a second on, so the popover's
        // grounds are opaque.
        let pass = |ctx: &egui::Context, app: &mut MastikApp, events: Vec<egui::Event>| {
            let mut frame = eframe::Frame::_new_kittest();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                time: Some(ctx.input(|i| i.time) + 1.0),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
        };
        let mut out = pass(&ctx, &mut f.app, vec![]);
        for _ in 0..4 {
            out = pass(&ctx, &mut f.app, vec![]);
        }
        let (_, handles) = graph_handles(&out);
        assert_eq!(handles.len(), 2, "fixture: a curve shows two handles");
        let p1 = handles[0];
        pass(&ctx, &mut f.app, vec![egui::Event::PointerMoved(p1)]);
        pass(&ctx, &mut f.app, vec![button(p1, true)]);
        let mut p = p1;
        for _ in 0..6 {
            p += egui::vec2(6.0, -3.0);
            pass(&ctx, &mut f.app, vec![egui::Event::PointerMoved(p)]);
        }
        assert!(ctx.dragged_id().is_some(), "fixture: the handle is held");
        let escape = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        pass(&ctx, &mut f.app, vec![escape]);
        pass(&ctx, &mut f.app, vec![button(p, false)]);
        for _ in 0..2 {
            pass(&ctx, &mut f.app, vec![]);
        }
        assert!(f.app.popovers.action.is_some(), "the popover stays");
        assert_eq!(nav_curve(&f.app), Easing::EaseOut, "the curve is put back");
    }

    /// A handle dragged far past the graph keeps its x within 0..=1 and its y
    /// within `ui::CUBIC_Y`.
    /// flip: `ease_graph` writing the dragged x unclamped → fails at "x held at 1"
    /// (the model refuses the cubic, so nothing is written).
    #[test]
    fn a_dragged_handle_keeps_its_x_within_the_unit() {
        let ctx = crate::theme::test_context();
        let mut f = popover_with(&ctx, Easing::Cubic([0.22, 1.0, 0.36, 1.0]));
        let (_, handles) = settled_graph(&ctx, &mut f.app);
        assert_eq!(handles.len(), 2, "fixture: a curve shows two handles");
        let p2 = handles[1];
        let by = |d: f32| p2 + egui::vec2(d, -d);
        press_and_move(&ctx, &mut f.app, p2, &[by(20.0), by(200.0), by(600.0)]);
        graph_frame(&ctx, &mut f.app, vec![button(by(600.0), false)]);
        graph_frame(&ctx, &mut f.app, vec![]);
        let Easing::Cubic([x1, y1, x2, y2]) = nav_curve(&f.app) else {
            panic!("a cubic");
        };
        assert_eq!([x1, y1], [0.22, 1.0], "P1 untouched");
        assert_eq!(x2, 1.0, "x held at 1");
        assert_eq!(y2, *ui::CUBIC_Y.end(), "y held at its bound");
    }

    /// The Key popover's graph is the same control: a drag of a key's curve handle
    /// writes a cubic to the key as one *Change ease* step.
    /// flip: `timing_fields` ignoring the graph's answer for a key → fails at
    /// "a cubic".
    #[test]
    fn dragging_a_keys_curve_handle_changes_its_ease() {
        use crate::motion::KeyRef;
        use mastik_core::motion::{Ease, Key, Property, Track, Value};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let track = f.app.session.ids.mint_item();
        let key = |ms, v| Key {
            ms,
            value: Value::Number(v),
            ease: Ease::Curve(Easing::EaseOut),
        };
        assert!(f.app.session.commit(Transaction(vec![Operation::SetTracks {
            id: f.add,
            tracks: vec![Keyed::new(
                track,
                Track {
                    property: Property::Opacity,
                    keys: vec![key(0, 1.0), key(500, 0.0)],
                    by_parent: false,
                },
            )],
        }])));
        f.app.session.selection.set_one(f.add);
        f.app.set_motion_mode(true);
        let first = KeyRef {
            node: f.add,
            track,
            ms: 0,
        };
        f.app.session.motion.selected = vec![first];
        let ease_of = |app: &MastikApp| {
            let n = app.session.doc.get(f.add).unwrap();
            n.tracks()[0].value.keys[0].ease
        };
        let (_, handles) = settled_graph(&ctx, &mut f.app);
        assert_eq!(
            handles.len(),
            2,
            "fixture: the key's curve shows two handles"
        );
        let depth = f.app.session.history.undo_depth();
        let p2 = handles[1];
        let by = |d: f32| p2 + egui::vec2(-d, d);
        press_and_move(&ctx, &mut f.app, p2, &[by(5.0), by(10.0), by(15.0)]);
        graph_frame(&ctx, &mut f.app, vec![button(by(15.0), false)]);
        graph_frame(&ctx, &mut f.app, vec![]);
        let Ease::Curve(Easing::Cubic([x1, y1, x2, y2])) = ease_of(&f.app) else {
            panic!("a cubic, not {:?}", ease_of(&f.app));
        };
        assert_eq!([x1, y1], [0.0, 0.0], "P1 stays the preset's");
        assert!(
            x2 < 0.58 && y2 < 1.0,
            "P2 carried left and down: {x2}, {y2}"
        );
        assert_eq!(f.app.session.history.undo_depth(), depth + 1, "one step");
        let top = f.app.session.history.done().last().unwrap();
        assert_eq!(top.note.label, "Change ease");
    }

    /// Every named curve's control points draw the curve the evaluator plays, so
    /// the graph's handles sit where the preset's shape says.
    #[test]
    fn a_named_curves_control_points_are_the_curve_it_plays() {
        use mastik_play::motion::{cubic_bezier, ease};
        for (e, _) in EASINGS {
            for i in 0..=20 {
                let t = f64::from(i) / 20.0;
                let (a, b) = (ease(e, t), cubic_bezier(e.control_points(), t));
                assert!((a - b).abs() < 1e-6, "{e:?} at {t}: {a} against {b}");
            }
        }
    }

    /// A number typed into *Increment*'s *By* is given up on `Escape` and
    /// committed on `Enter`.
    /// flip: the *Increment* arm's gate without `escaped` → fails at "Escape
    /// gives it up".
    #[test]
    fn escape_abandons_a_typed_increment() {
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let (mode, var) = (f.app.session.ids.mint_mode(), f.app.session.ids.mint_var());
        assert!(f.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "cartCount".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(0.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let open = one_action(
            &mut f,
            Action::SetVariable {
                var,
                change: VarChange::Increment { by: 7.25 },
            },
        );
        let by = |app: &MastikApp| {
            let n = app
                .session
                .doc
                .get(app.session.selection.single().unwrap())
                .unwrap();
            match &n.reactions()[0].actions[0].value {
                Action::SetVariable {
                    change: VarChange::Increment { by },
                    ..
                } => *by,
                other => panic!("fixture: an increment, not {other:?}"),
            }
        };
        escape_then_enter(&ctx, &mut f, open, "7.25", &by);
    }

    /// A number typed into a *Manual* overlay's *X* is given up on `Escape` and
    /// committed on `Enter`.
    /// flip: `overlay_fields`' gate without `escaped` → fails at "Escape gives
    /// it up".
    #[test]
    fn escape_abandons_a_typed_overlay_offset() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        let open = one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings {
                    position: OverlayPosition::Manual { x: 37.0, y: 48.0 },
                    ..OverlaySettings::default()
                },
                transition: Transition::default(),
            },
        );
        let x = |app: &MastikApp| {
            let n = app
                .session
                .doc
                .get(app.session.selection.single().unwrap())
                .unwrap();
            match &n.reactions()[0].actions[0].value {
                Action::OpenOverlay { settings, .. } => match settings.position {
                    OverlayPosition::Manual { x, .. } => x,
                    _ => panic!("fixture: a manual overlay"),
                },
                _ => panic!("fixture: the overlay action"),
            }
        };
        escape_then_enter(&ctx, &mut f, open, "37", &x);
    }

    /// Opens action `open` in its popover, types `2000` over the field reading
    /// `shown`, and asserts that `Escape` leaves `read`'s value as it was and
    /// that typing again and `Enter` commits 2000.
    fn escape_then_enter(
        ctx: &egui::Context,
        f: &mut F,
        open: ActionAt,
        shown: &str,
        read: &dyn Fn(&MastikApp) -> f64,
    ) {
        let ctx = ctx.clone();
        f.app.session.selection.set_one(f.add);
        let before = read(&f.app);
        f.app.popovers.action = Some(open);
        let key = |key, modifiers| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        };
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                // As the frame body: the popover's `Escape` is claimed first.
                ui::claim_popup_escape(ui.ctx());
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        let field_at = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
        };
        let type_over = |app: &mut MastikApp, at: egui::Pos2| {
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, vec![egui::Event::PointerMoved(at), press(true)]);
            frame(app, vec![press(false)]);
            frame(
                app,
                vec![
                    key(egui::Key::A, egui::Modifiers::COMMAND),
                    egui::Event::Text("2000".into()),
                ],
            );
        };
        let mut out = frame(&mut f.app, vec![]);
        for _ in 0..3 {
            out = frame(&mut f.app, vec![]);
        }
        let at = field_at(&out, shown).expect("fixture: the field reads its value");
        type_over(&mut f.app, at);
        let out = frame(&mut f.app, vec![]);
        assert!(field_at(&out, "2000").is_some(), "fixture: typed");
        frame(
            &mut f.app,
            vec![key(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        frame(&mut f.app, vec![]);
        assert_eq!(read(&f.app), before, "Escape gives it up");
        // Escape also closed the popover.
        f.app.popovers.action = Some(open);
        for _ in 0..3 {
            frame(&mut f.app, vec![]);
        }
        let out = frame(&mut f.app, vec![]);
        let at = field_at(&out, shown).expect("the old value is back");
        type_over(&mut f.app, at);
        frame(
            &mut f.app,
            vec![key(egui::Key::Enter, egui::Modifiers::NONE)],
        );
        frame(&mut f.app, vec![]);
        assert_eq!(read(&f.app), 2000.0, "Enter commits");
    }

    /// A *Conditional*'s first branch open in its popover, and a number variable
    /// *cartCount* to name.
    fn branch_field(ctx: &egui::Context) -> F {
        use mastik_core::variable::{Cell, CollectionId, Mode, Variable};
        crate::theme::install(ctx);
        let mut f = fixture(ctx);
        let mode = f.app.session.ids.mint_mode();
        let var = f.app.session.ids.mint_var();
        assert!(f.app.session.commit(Transaction(vec![
            Operation::AddMode {
                collection: CollectionId::FIRST,
                mode: Mode {
                    id: mode,
                    name: "Default".into(),
                },
                index: 0,
                cells: vec![],
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "cartCount".into(),
                    kind: VarKind::Number,
                    cells: [(mode, Cell::Number(0.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let open = one_action(
            &mut f,
            Action::Conditional {
                branches: vec![Branch {
                    when: Expr("1 == 1".into()),
                    actions: Vec::new(),
                }],
                otherwise: Vec::new(),
            },
        );
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        f
    }

    /// One frame over the inspector as the app's frame body runs it: the keyboard
    /// focus and the popup's `Escape` claim first.
    fn app_frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 2400.0),
            )),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            let _focus = ui::KeyboardFocus::begin(ui.ctx(), false);
            ui::claim_popup_escape(ui.ctx());
            ui.set_max_width(280.0);
            app.inspector_ui(ui)
        })
    }

    /// Clicks the branch field and types `1 + {cart` over its text, leaving the
    /// list of names open under it.
    fn type_a_name(ctx: &egui::Context, app: &mut MastikApp) {
        let text_at = |out: &egui::FullOutput, text: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == text => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                }
                _ => None,
            })
        };
        let mut out = app_frame(ctx, app, vec![]);
        for _ in 0..3 {
            out = app_frame(ctx, app, vec![]);
        }
        let at = text_at(&out, "1 == 1").expect("fixture: the branch field reads 1 == 1");
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        app_frame(ctx, app, vec![egui::Event::PointerMoved(at), press(true)]);
        app_frame(ctx, app, vec![press(false)]);
        app_frame(
            ctx,
            app,
            vec![
                key_event(egui::Key::A, egui::Modifiers::COMMAND),
                egui::Event::Text("1 + {cart".into()),
            ],
        );
        let out = app_frame(ctx, app, vec![]);
        assert!(
            names_listed(&out),
            "fixture: the list of names is open under the field"
        );
    }

    /// Whether the open list draws *cartCount* as a row.
    fn names_listed(out: &egui::FullOutput) -> bool {
        out.shapes.iter().any(|s| match &s.shape {
            egui::Shape::Text(t) => t.galley.job.text == "cartCount",
            _ => false,
        })
    }

    fn key_event(key: egui::Key, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers,
        }
    }

    /// `Escape` with the list of names open closes the list alone: the action's
    /// popover stays, and the field keeps its focus and its text. The next press
    /// closes the popover as before.
    /// flip: `at_list` not calling `ui::keep_escape` → fails at "the popover stays".
    #[test]
    fn escape_closes_the_name_list_not_its_popover() {
        let ctx = crate::theme::test_context();
        let mut f = branch_field(&ctx);
        type_a_name(&ctx, &mut f.app);
        app_frame(
            &ctx,
            &mut f.app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        let out = app_frame(&ctx, &mut f.app, vec![]);
        assert!(f.app.popovers.action.is_some(), "the popover stays");
        assert!(!names_listed(&out), "the list is closed");
        assert_eq!(
            f.app.proto.draft.as_ref().map(|d| d.text.as_str()),
            Some("1 + {cart"),
            "the typed text stays"
        );
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "the field keeps the focus"
        );
        let out = app_frame(&ctx, &mut f.app, vec![]);
        assert!(
            !names_listed(&out),
            "and stays closed while the text is unchanged"
        );

        app_frame(
            &ctx,
            &mut f.app,
            vec![key_event(egui::Key::Escape, egui::Modifiers::NONE)],
        );
        app_frame(&ctx, &mut f.app, vec![]);
        assert!(
            f.app.popovers.action.is_none(),
            "the next press closes the popover"
        );
    }

    /// `Tab` with the list of names open takes its highlighted name, as `Enter` does,
    /// rather than moving the focus to the next field.
    /// flip: `at_list` not calling `ui::keep_tab` → fails at "Tab takes the name".
    #[test]
    fn tab_takes_the_highlighted_name() {
        let ctx = crate::theme::test_context();
        let mut f = branch_field(&ctx);
        type_a_name(&ctx, &mut f.app);
        app_frame(
            &ctx,
            &mut f.app,
            vec![key_event(egui::Key::Tab, egui::Modifiers::NONE)],
        );
        app_frame(&ctx, &mut f.app, vec![]);
        assert_eq!(
            f.app.proto.draft.as_ref().map(|d| d.text.as_str()),
            Some("1 + {cartCount}"),
            "Tab takes the name"
        );
        assert!(f.app.popovers.action.is_some(), "the popover stays");
    }

    /// Swapping *Set variable*'s variable for another of its kind re-seeds a
    /// value that still only read the old one, and keeps one that was typed.
    /// flip: `repicked_change` without its `keeps(old)` arm → fails at "re-seeded".
    #[test]
    fn a_repicked_variable_does_not_copy_the_old_one() {
        let mut ids = IdSource::new(0xC4);
        let (a, b) = (ids.mint_var(), ids.mint_var());
        let bool_ = Some(VarKind::Boolean);
        let held = VarChange::Set { to: keeps(a) };
        assert_eq!(
            repicked_change(a, bool_, b, bool_, &held),
            VarChange::Set { to: keeps(b) },
            "re-seeded"
        );
        let typed = VarChange::Set {
            to: Expr("true".into()),
        };
        assert_eq!(repicked_change(a, bool_, b, bool_, &typed), typed, "kept");
    }

    /// Undoing the step that added the open action closes its popover, though
    /// its layer stays selected.
    /// flip: `prototype_inspector`'s guard asking the selection alone → fails at
    /// "the action is gone".
    #[test]
    fn undoing_an_open_actions_add_closes_its_popover() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let open = one_action(&mut f, Action::Back);
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        let frame = |app: &mut MastikApp| {
            ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        frame(&mut f.app);
        assert_eq!(f.app.popovers.action, Some(open), "fixture: open");
        // As a canvas click leaves it, for the popover's first frame.
        f.app.proto.opened_on_canvas = true;
        f.app.undo();
        f.app.session.selection.set_one(f.add);
        assert!(
            f.app.session.doc.get(f.add).unwrap().reactions().is_empty(),
            "fixture: undone"
        );
        frame(&mut f.app);
        assert_eq!(f.app.popovers.action, None, "the action is gone");
        assert!(!f.app.proto.opened_on_canvas);
    }

    /// A flow's new starting value takes the variable's value at its collection's
    /// first mode, not at its lowest mode id.
    /// flip: `starting_cell` answering `cells.values().next()` → fails at "first mode".
    #[test]
    fn a_starting_value_is_seeded_from_the_first_mode() {
        use mastik_core::variable::{CollectionId, Mode};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let [low, high] = [(); 2].map(|_| f.app.session.ids.mint_mode());
        let var = f.app.session.ids.mint_var();
        let mode = |id, name: &str| Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id,
                name: name.into(),
            },
            index: 0,
            cells: vec![],
        };
        assert!(f.app.session.commit(Transaction(vec![
            mode(low, "Light"),
            // At index 0, ahead of the lower id.
            mode(high, "Dark"),
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "gap".into(),
                    kind: VarKind::Number,
                    cells: [(low, Cell::Number(1.0)), (high, Cell::Number(2.0))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ])));
        let vars = f.app.session.doc.variables();
        assert_eq!(vars.default_mode(), Some(high), "fixture: Dark is first");
        assert!(low < high, "fixture: Light's id is lower");
        assert_eq!(
            starting_cell(vars, vars.get(var).unwrap()),
            Some(Cell::Number(2.0)),
            "first mode"
        );
    }

    /// Branches sharing one condition keep a refused draft with its own branch
    /// when the one above is removed, told apart by their actions; empty twins,
    /// alike in everything, drop it rather than hand it on.
    /// flip: `branch_mark` without the first action's id → fails at "the second
    /// keeps its own"; without the twin count → fails at "dropped, not moved".
    #[test]
    fn a_refused_draft_stays_with_its_branch_among_equal_conditions() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let with = |n| Branch {
            when: Expr("1 == 1".into()),
            actions: vec![keyed(n, Action::Back)],
        };
        let open = one_action(
            &mut f,
            Action::Conditional {
                branches: vec![with(21), with(22), with(23)],
                otherwise: Vec::new(),
            },
        );
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        let at = |out: &egui::FullOutput, text: &str| -> Vec<egui::Pos2> {
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == text => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                    }
                    _ => None,
                })
                .collect()
        };
        let settle = |app: &mut MastikApp| {
            let mut out = frame(app, vec![]);
            for _ in 0..3 {
                out = frame(app, vec![]);
            }
            out
        };
        let remove_first = |app: &mut MastikApp, out: &egui::FullOutput| {
            let first = at(out, "IF")[0];
            let mut xs: Vec<egui::Pos2> = at(out, icon::X)
                .into_iter()
                .filter(|p| p.x > first.x && p.y > first.y)
                .collect();
            xs.sort_by(|a, b| a.y.total_cmp(&b.y));
            let press = |pressed| egui::Event::PointerButton {
                pos: xs[0],
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(app, vec![egui::Event::PointerMoved(xs[0]), press(true)]);
            frame(app, vec![press(false)]);
        };
        let refuse = |app: &mut MastikApp, marked: &[Branch]| {
            let key = DraftKey::Branch(open.node, open.action, branch_mark(marked, 1));
            app.proto.draft =
                Some(ui::Draft::new(&ctx, key, "zz(".into()).refuse("Not read".into()));
        };
        let add = f.add;
        let branches = move |app: &MastikApp| {
            let n = app.session.doc.get(add).unwrap();
            let Action::Conditional { branches, .. } = &n.reactions()[0].actions[0].value else {
                panic!("fixture: the conditional");
            };
            branches.clone()
        };

        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        let stored = branches(&f.app);
        refuse(&mut f.app, &stored);
        let out = settle(&mut f.app);
        assert_eq!(at(&out, "zz(").len(), 1, "fixture: the refused draft shows");
        assert_eq!(
            at(&out, "1 == 1").len(),
            2,
            "fixture: the others show theirs"
        );
        remove_first(&mut f.app, &out);
        let out = settle(&mut f.app);
        assert_eq!(
            branches(&f.app).len(),
            2,
            "fixture: the first branch removed"
        );
        assert_eq!(at(&out, "zz(").len(), 1, "it stays with its branch");
        assert_eq!(at(&out, "1 == 1").len(), 1, "the second keeps its own");

        let empty = Branch {
            when: Expr("1 == 1".into()),
            actions: Vec::new(),
        };
        let all = vec![empty.clone(), empty.clone(), empty];
        let open = one_action(
            &mut f,
            Action::Conditional {
                branches: all.clone(),
                otherwise: Vec::new(),
            },
        );
        f.app.popovers.action = Some(open);
        refuse(&mut f.app, &all);
        let out = settle(&mut f.app);
        assert_eq!(at(&out, "zz(").len(), 1, "fixture: the twin's draft shows");
        remove_first(&mut f.app, &out);
        let out = settle(&mut f.app);
        assert_eq!(branches(&f.app).len(), 2, "fixture: a twin removed");
        assert_eq!(at(&out, "zz(").len(), 0, "dropped, not moved");
        assert_eq!(at(&out, "1 == 1").len(), 2, "both twins show their own");
    }

    /// A refused branch condition stays with its branch when a branch above it
    /// is removed and when the removal is undone, never moving to another.
    /// flip: `branch_mark` answering the branch's place → fails at "the third
    /// keeps its own".
    #[test]
    fn a_refused_branch_draft_stays_with_its_branch() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let branch = |w: &str| Branch {
            when: Expr(w.into()),
            actions: Vec::new(),
        };
        let open = one_action(
            &mut f,
            Action::Conditional {
                branches: vec![branch("1 == 1"), branch("2 == 2"), branch("3 == 3")],
                otherwise: Vec::new(),
            },
        );
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        let marked = [branch("1 == 1"), branch("2 == 2"), branch("3 == 3")];
        let key = DraftKey::Branch(open.node, open.action, branch_mark(&marked, 1));
        f.app.proto.draft = Some(ui::Draft::new(&ctx, key, "zz(".into()).refuse("Not read".into()));
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        let at = |out: &egui::FullOutput, text: &str| -> Vec<egui::Pos2> {
            out.shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == text => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()).center())
                    }
                    _ => None,
                })
                .collect()
        };
        let mut out = frame(&mut f.app, vec![]);
        for _ in 0..3 {
            out = frame(&mut f.app, vec![]);
        }
        assert_eq!(at(&out, "zz(").len(), 1, "fixture: the refused draft shows");
        // The popover's × buttons below its *If* label: one per branch.
        let first = at(&out, "IF")[0];
        let mut xs: Vec<egui::Pos2> = at(&out, icon::X)
            .into_iter()
            .filter(|p| p.x > first.x && p.y > first.y)
            .collect();
        xs.sort_by(|a, b| a.y.total_cmp(&b.y));
        assert_eq!(xs.len(), 3, "fixture: a remove per branch");
        let press = |pressed| egui::Event::PointerButton {
            pos: xs[0],
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(
            &mut f.app,
            vec![egui::Event::PointerMoved(xs[0]), press(true)],
        );
        frame(&mut f.app, vec![press(false)]);
        let mut out = frame(&mut f.app, vec![]);
        for _ in 0..3 {
            out = frame(&mut f.app, vec![]);
        }
        let n = f.app.session.doc.get(f.add).unwrap();
        let Action::Conditional { branches, .. } = &n.reactions()[0].actions[0].value else {
            panic!("fixture: the conditional");
        };
        assert_eq!(branches.len(), 2, "fixture: the first branch removed");
        assert_eq!(at(&out, "zz(").len(), 1, "it stays with its branch");
        assert_eq!(at(&out, "3 == 3").len(), 1, "the third keeps its own");

        // Undo brings the first branch back: the draft stays where it was.
        assert!(f.app.session.undo(), "fixture: undone");
        let mut out = frame(&mut f.app, vec![]);
        for _ in 0..3 {
            out = frame(&mut f.app, vec![]);
        }
        assert_eq!(at(&out, "zz(").len(), 1, "still with its branch");
        assert_eq!(
            (at(&out, "1 == 1").len(), at(&out, "3 == 3").len()),
            (1, 1),
            "the others keep their own"
        );
    }

    /// An *Add row* whose table is gone says the table is missing, not that it
    /// has no columns.
    /// flip: `row_action_fields` saying "no columns" whatever the table → fails
    /// at "says it is missing".
    #[test]
    fn a_row_action_on_a_missing_table_says_so() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let gone = f.app.session.ids.mint_data_set();
        let open = one_action(
            &mut f,
            Action::AddRow {
                table: gone,
                at: Default::default(),
                cells: Vec::new(),
            },
        );
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        let mut out = None;
        for _ in 0..4 {
            out = Some(ctx.run_ui(Default::default(), |ui| {
                ui.set_max_width(280.0);
                f.app.inspector_ui(ui)
            }));
        }
        let drawn: Vec<String> = out
            .expect("drawn")
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
                _ => None,
            })
            .collect();
        assert!(
            drawn.iter().any(|t| t == "Missing table"),
            "fixture: the popover shows the action: {drawn:?}"
        );
        assert!(
            drawn.iter().any(|t| t == "The table is missing")
                && !drawn.iter().any(|t| t == "The table has no columns"),
            "says it is missing: {drawn:?}"
        );
    }

    /// An overlay's dashed connector costs what is on screen: a few hundred
    /// shapes at 256×, where the whole line would be thousands of dashes.
    /// flip: `paint_link` dashing the whole polyline → fails at "a few hundred at 256×".
    #[test]
    fn a_dashed_connector_is_cut_to_the_view() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings::default(),
                transition: Transition::default(),
            },
        );
        f.app.canvas_px = (1200, 900);
        f.app.session.camera.zoom = 1.0;
        f.app.session.camera.center = mastik_core::kurbo::Point::new(600.0, 450.0);
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1200.0, 900.0));
        let count = |app: &MastikApp| {
            ctx.run_ui(Default::default(), |ui| {
                let painter = ui.painter().clone();
                app.draw_prototype_links(ui, &painter, rect, 1.0);
            })
            .shapes
            .len()
        };
        count(&f.app);
        let mid = {
            let drawn = f.app.proto.hits.links_drawn.borrow();
            assert_eq!(drawn.len(), 1, "fixture: one connector drawn");
            drawn[0].1[drawn[0].1.len() / 2]
        };
        let centre = f.app.to_world(mid, rect, 1.0);
        f.app.session.camera.zoom = 256.0;
        f.app.session.camera.center = centre;
        let zoomed = count(&f.app);
        assert!(zoomed > 20, "the line is drawn: {zoomed}");
        assert!(zoomed < 1000, "a few hundred at 256×: {zoomed}");
    }

    /// A polyline's runs in view start whole dash periods along it from its first
    /// point, so a cut line draws the dashes the whole line would.
    /// flip: `polyline_in_view` starting a run at the view's edge → fails at
    /// "whole periods".
    #[test]
    fn a_cut_polyline_keeps_its_phase() {
        let pts = [
            egui::pos2(-5000.0, 50.0),
            egui::pos2(-3.3, 50.0),
            egui::pos2(-3.3, 5000.0),
        ];
        let view = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(100.0, 100.0));
        let runs = MastikApp::polyline_in_view(&pts, view, 7.0);
        assert_eq!(runs.len(), 1, "one run: {runs:?}");
        let run = &runs[0];
        let along = run[0].x - pts[0].x;
        assert!(
            (along / 7.0 - (along / 7.0).round()).abs() < 1e-3,
            "whole periods: {along}"
        );
        assert!(run[0].x >= -7.0 - 7.0 && run[0].x <= 0.0, "cut: {run:?}");
        assert_eq!(run[1], pts[1], "the corner kept");
        assert!(run.last().unwrap().y <= 107.0 + 1e-3, "cut at the far end");
    }

    /// Prototype mode is remembered by the library for the document, as the
    /// camera is, and comes back when it reopens; the document stays clean.
    ///
    /// flip: `set_prototype_mode` not calling `remember_prototype_mode` → fails
    /// at "remembered".
    #[test]
    fn prototype_mode_is_remembered_for_the_document() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let mut meta = f.app.session.doc.meta().clone();
        meta.id = Some("proto-doc".into());
        f.app.session.doc.set_meta(meta);
        f.app.set_prototype_mode(true);
        assert!(!f.app.session.is_dirty(), "a view change, not an edit");
        assert!(
            f.app.library.local.prototype_mode.contains("proto-doc"),
            "remembered"
        );
        f.app.session.workspace = Workspace::Design;
        f.app.reopen_prototype_mode();
        assert!(f.app.prototype_mode(), "reopens in it");
        f.app.set_prototype_mode(false);
        assert!(
            f.app.library.local.prototype_mode.is_empty(),
            "forgotten when left"
        );
    }

    /// The connectors' and marks' pointer is no pointer under a card lying on
    /// the canvas, such as the player over it.
    ///
    /// flip: `canvas_pointer` without its `layer_id_at` test → fails at "under
    /// the card".
    #[test]
    fn the_canvas_pointer_stops_at_a_card_over_it() {
        let ctx = crate::theme::test_context();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(800.0, 600.0));
        let card = egui::Rect::from_min_size(egui::pos2(200.0, 200.0), egui::vec2(200.0, 200.0));
        let at = |p: egui::Pos2| {
            let mut got = None;
            for _ in 0..3 {
                let _ = ctx.run_ui(
                    egui::RawInput {
                        screen_rect: Some(screen),
                        events: vec![egui::Event::PointerMoved(p)],
                        ..Default::default()
                    },
                    |ui| {
                        egui::Area::new(egui::Id::unique("card"))
                            .order(egui::Order::Foreground)
                            .fixed_pos(card.min)
                            .show(ui.ctx(), |ui| {
                                ui.allocate_exact_size(card.size(), egui::Sense::hover());
                            });
                        got = canvas_pointer(ui);
                    },
                );
            }
            got
        };
        let off = egui::pos2(100.0, 100.0);
        assert_eq!(at(off), Some(off), "off the card");
        assert_eq!(at(card.center()), None, "under the card");
    }

    /// *Paste interactions* appends every copied interaction to each selected
    /// layer with fresh item ids, as one undo step, and only in the tab it was
    /// copied in.
    ///
    /// flip: `paste_interactions` keeping the copied ids → fails at "fresh ids".
    #[test]
    fn copied_interactions_paste_onto_each_selected_layer() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let on_click = |n| {
            Keyed::new(
                item(n),
                Reaction {
                    trigger: Trigger::Click,
                    actions: vec![keyed(n + 10, Action::Back)],
                },
            )
        };
        f.app.write_reactions(
            f.add,
            vec![on_click(1), on_click(2)],
            "Add interaction",
            icon::INTERACTION,
        );
        f.app.session.selection.set_one(f.home);
        assert!(f.app.interactions_source().is_none(), "Home has none");
        f.app.session.selection.set_one(f.add);
        f.app.copy_interactions();
        assert!(f.app.interactions_copied());
        f.app.session.selection.set_one(f.cart);
        f.app.paste_interactions();
        let pasted = f.app.session.doc.get(f.cart).unwrap().reactions().to_vec();
        assert_eq!(pasted.len(), 2, "both interactions");
        let own = f.app.session.doc.get(f.add).unwrap().reactions().to_vec();
        assert!(
            pasted.iter().all(|p| own
                .iter()
                .all(|o| o.id != p.id && o.value.actions[0].id != p.value.actions[0].id)),
            "fresh ids"
        );
        f.app.session.undo();
        assert!(
            f.app
                .session
                .doc
                .get(f.cart)
                .unwrap()
                .reactions()
                .is_empty(),
            "one step"
        );
        f.app.proto.copied.as_mut().unwrap().0 = None;
        assert!(
            !f.app.interactions_copied(),
            "another tab's copy is not offered"
        );
    }

    /// Pasted interactions take the target's own instance for a *Change to* of
    /// the source's, and its snap point of the same name for *On drop at*; a
    /// target with neither refuses the paste and keeps what it had, its name
    /// masked in private mode; the source deleted since the copy still re-homes;
    /// copied from an instance, whose *Change to* names its main, it still
    /// switches the target's own.
    ///
    /// flip: `rehomed` keeping the copied instance → fails at "switches its
    /// own"; keeping the copied point → fails at "its own point"; the panel
    /// wording `in_doc` → fails at "masked"; `CopiedFrom::is_own` ignoring
    /// `own_stored` → fails at "an instance's own". The gone-source case has no
    /// flip of its own: only `CopiedFrom` is kept, so nothing re-reads the source.
    #[test]
    fn pasted_interactions_take_the_targets_own_instance_and_point() {
        use mastik_core::prototype::{DragPoint, Follow, LayerPlay};
        use mastik_core::variant::{VariantProp, VariantSet};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let root = f.app.session.doc.first_page();
        let [set, rest, hover] = [(); 3].map(|_| f.app.session.ids.mint());
        let frame = |id, parent, index, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(80.0, 30.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some(name.into()),
        };
        let prop = VariantProp::new("State", vec!["Default".into(), "Hovered".into()]);
        let mut ops = vec![
            frame(set, root, 0, "Button"),
            frame(rest, set, 0, "Default"),
            frame(hover, set, 1, "Hovered"),
        ];
        for v in [rest, hover] {
            ops.push(Operation::SetComponent {
                id: v,
                component: true,
            });
        }
        ops.push(Operation::SetVariantSet {
            id: set,
            set: Some(VariantSet { props: vec![prop] }),
        });
        for (v, value) in [(rest, "Default"), (hover, "Hovered")] {
            ops.push(Operation::SetVariant {
                id: v,
                values: vec![value.into()],
            });
        }
        let point = |n: u32| LayerPlay {
            follow: Some(Follow {
                points: vec![keyed_point(n)],
                ..Follow::default()
            }),
            ..LayerPlay::default()
        };
        fn keyed_point(n: u32) -> Keyed<DragPoint> {
            Keyed::new(
                item(n),
                DragPoint {
                    name: "End".into(),
                    x: 40.0,
                    y: 0.0,
                },
            )
        }
        ops.push(Operation::SetPlay {
            id: f.add,
            play: point(50),
        });
        ops.push(Operation::SetPlay {
            id: f.cart,
            play: point(60),
        });
        assert!(f.app.session.commit(Transaction(ops)));
        let change = Action::ChangeState {
            instance: rest,
            to: hover,
            transition: Transition::INSTANT,
        };
        let reactions = |trigger, action| {
            vec![Keyed::new(
                item(1),
                Reaction {
                    trigger,
                    actions: vec![keyed(11, action)],
                },
            )]
        };
        let read = |f: &F, id| f.app.session.doc.get(id).unwrap().reactions().to_vec();

        f.app.write_reactions(
            rest,
            reactions(Trigger::Click, change),
            "Add interaction",
            icon::INTERACTION,
        );
        f.app.session.selection.set_one(rest);
        f.app.copy_interactions();
        f.app.session.selection.set_one(hover);
        f.app.paste_interactions();
        let pasted = read(&f, hover);
        assert!(
            matches!(
                pasted[0].value.actions[0].value,
                Action::ChangeState { instance, to, .. } if instance == hover && to == hover
            ),
            "switches its own: {pasted:?}"
        );
        f.app.session.selection.set_one(f.home);
        f.app.paste_interactions();
        assert!(read(&f, f.home).is_empty(), "no instance: refused");

        let drop = Trigger::Drop {
            at: DropAt::Point(item(50)),
        };
        f.app.write_reactions(
            f.add,
            reactions(drop, Action::Back),
            "Add interaction",
            icon::INTERACTION,
        );
        f.app.session.selection.set_one(f.add);
        f.app.copy_interactions();
        f.app.session.selection.set_one(f.cart);
        f.app.paste_interactions();
        assert_eq!(
            read(&f, f.cart)[0].value.trigger,
            Trigger::Drop {
                at: DropAt::Point(item(60))
            },
            "its own point"
        );
        f.app.session.selection.set_one(f.home);
        crate::private::set(true);
        f.app.paste_interactions();
        crate::private::set(false);
        assert!(read(&f, f.home).is_empty(), "no such point: refused");
        let home = f.app.session.doc.get(f.home).unwrap().name().to_owned();
        let said = f.app.session.status().text.clone();
        assert!(
            said.starts_with("Not pasted") && !said.contains(&home),
            "masked in private mode: {said}"
        );

        // With the source deleted since the copy, its point still re-homes.
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::DeleteNode { id: f.add }]))
        );
        f.app.session.selection.set_one(f.cart);
        f.app.paste_interactions();
        assert_eq!(
            read(&f, f.cart).last().map(|r| r.value.trigger.clone()),
            Some(Trigger::Drop {
                at: DropAt::Point(item(60))
            }),
            "its own point, the source gone"
        );

        // Copied from an instance of Default, whose *Change to* names the main
        // as the main wrote it, pasted onto an instance of Hovered.
        let mut place = |main| {
            let (tx, made) = mastik_core::build::place_instance(
                &f.app.session.doc,
                &mut f.app.session.ids,
                main,
                root,
                None,
            )
            .expect("placed");
            assert!(f.app.session.commit(tx));
            made
        };
        let (i, j) = (place(rest), place(hover));
        assert!(
            matches!(
                read(&f, i).first().map(|r| r.value.actions[0].value.clone()),
                Some(Action::ChangeState { instance, .. }) if instance == rest
            ),
            "the fixture: the instance carries its main's own"
        );
        f.app.session.selection.set_one(i);
        f.app.copy_interactions();
        f.app.session.selection.set_one(j);
        f.app.paste_interactions();
        let pasted = read(&f, j);
        assert!(
            matches!(
                pasted.last().map(|r| r.value.actions[0].value.clone()),
                Some(Action::ChangeState { instance, .. }) if instance == j
            ),
            "an instance's own switches the target's: {pasted:?}"
        );
    }

    /// A scroll trigger's line moves along its frame's scroll and snaps to a
    /// child's top edge unless Alt is held; its drop changes the trigger. A
    /// snapping frame's rest edges are its children's leading edges.
    ///
    /// flip: `moved_proto_mark` skipping the children's edges → fails at
    /// "snapped to the layer's top".
    #[test]
    fn a_scroll_triggers_point_is_dragged_on_the_canvas() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        f.app.canvas_px = (1200, 900);
        f.app.session.camera.zoom = 1.0;
        let play = LayerPlay {
            scroll: ScrollAxis::Vertical,
            snap: Snap::Children,
            ..LayerPlay::default()
        };
        f.app
            .commit_edit(Transaction(vec![Operation::SetPlay { id: f.home, play }]));
        let reaction = f.app.session.ids.mint_item();
        let reactions = vec![Keyed::new(
            reaction,
            Reaction {
                trigger: Trigger::ScrollPast {
                    frame: f.home,
                    at: 240.0,
                    going: Going::Forward,
                },
                actions: Vec::new(),
            },
        )];
        f.app
            .write_reactions(f.add, reactions, "Add interaction", icon::INTERACTION);
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set(vec![f.add]);
        let lines = f.app.past_lines();
        assert_eq!(lines.len(), 1);
        let (mark, frame, at, side) = lines[0];
        assert_eq!((frame.y0, at, side), (0.0, 240.0, false));
        let grab = mastik_core::kurbo::Point::new(50.0, 240.0);
        let to = |alt| {
            let w = grab + Vec2::new(5.0, -218.0);
            f.app
                .moved_proto_mark(mark, grab, Vec2::new(240.0, 0.0), w, false, alt)
                .0
        };
        // *Add to cart* sits at y 20 in Home.
        assert_eq!(
            to(false),
            Vec2::new(20.0, 0.0),
            "snapped to the layer's top"
        );
        assert_eq!(to(true), Vec2::new(22.0, 0.0), "Alt holds it off");
        f.app.drop_proto_mark(mark, Vec2::new(20.0, 0.0));
        let n = f.app.session.doc.get(f.add).unwrap();
        assert!(matches!(
            n.reactions()[0].value.trigger,
            Trigger::ScrollPast { at, .. } if at == 20.0
        ));
        f.app.session.selection.set(vec![f.home]);
        let inst_top = f.app.world_bounds(f.inst).unwrap().y0;
        let mut edges: Vec<f64> = f.app.snap_edges().iter().map(|[a, _]| a.y).collect();
        edges.sort_by(f64::total_cmp);
        assert_eq!(edges, [20.0, inst_top], "each child's top");
    }

    fn draw(app: &mut MastikApp, ctx: &egui::Context) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1400.0, 2400.0),
            )),
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.set_max_width(280.0);
            app.inspector_ui(ui)
        })
    }

    /// A list frame's *Pinned* rows list its pinned template once, not each
    /// copy the next regeneration remakes.
    ///
    /// flip: `pinned_children` without the `copy_owner` test → fails at "the
    /// template only".
    #[test]
    fn a_lists_pinned_rows_name_its_template_only() {
        use mastik_core::chart::{Column, ColumnId, Table};
        use mastik_core::list::{DataSet, Source};
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let set = DataSet {
            id: f.app.session.ids.mint_data_set(),
            name: "rows".into(),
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
        let pin = Operation::SetPlay {
            id: f.inst,
            play: LayerPlay {
                pin: Pin::Sticky,
                ..LayerPlay::default()
            },
        };
        assert!(f.app.session.commit(Transaction(vec![pin])));
        let s = &mut f.app.session;
        let (tx, l) =
            mastik_core::list::make(&s.doc, &s.resolved, &mut s.ids, f.inst, Source::New(set))
                .unwrap();
        assert!(f.app.session.commit(tx));
        let doc = &f.app.session.doc;
        let n = doc.get(l).unwrap();
        assert_eq!(
            n.list().unwrap().copies.len(),
            2,
            "fixture: two copies made"
        );
        let pinned: Vec<NodeId> = layer_play::pinned_children(doc, n)
            .into_iter()
            .map(|(id, _, _)| id)
            .collect();
        assert_eq!(pinned, vec![f.inst], "the template only");
    }

    /// *Key…* takes Enter as the trigger, though the field's own Enter ends its
    /// focus in the same frame; a key read with a click away still gives up.
    ///
    /// flip: `key_capture` giving up on a lost focus before reading the key →
    /// fails at "Enter is the trigger".
    #[test]
    fn key_capture_takes_enter() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        one_action(&mut f, Action::Back);
        f.app.session.selection.set_one(f.add);
        f.app.proto.capture = Some((f.add, item(10)));
        for _ in 0..3 {
            draw(&mut f.app, &ctx);
        }
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1400.0, 2400.0),
            )),
            events: vec![egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            ui.set_max_width(280.0);
            f.app.inspector_ui(ui)
        });
        let trigger = f.app.session.doc.get(f.add).unwrap().reactions()[0]
            .value
            .trigger
            .clone();
        assert_eq!(
            trigger,
            Trigger::Key {
                key: "Enter".into(),
                shift: false
            },
            "Enter is the trigger"
        );
        assert_eq!(f.app.proto.capture, None, "the capture ends");
    }

    /// An action carried to the bottom of its list lands last on the release, in
    /// one step; a cancelled carry lands nothing.
    /// flip: `action_rows` leaving `to` at `from` (no `forward_landing`) → fails
    /// at "the first action is now last".
    #[test]
    fn an_action_dragged_to_the_bottom_lands_last() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let at = one_action(&mut f, Action::Back);
        let three = vec![Keyed::new(
            item(10),
            Reaction {
                trigger: Trigger::Click,
                actions: vec![
                    keyed(1, Action::Back),
                    keyed(2, Action::Back),
                    keyed(3, Action::Back),
                ],
            },
        )];
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.add,
                    reactions: three,
                }]))
        );
        f.app.session.selection.set_one(f.add);
        let order = |app: &MastikApp| -> Vec<ItemId> {
            app.session.doc.get(f.add).unwrap().reactions()[0]
                .actions
                .iter()
                .map(|k| k.id)
                .collect()
        };
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            });
        };
        let low = egui::pos2(100.0, 2300.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: low,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let carry = |app: &mut MastikApp| {
            for _ in 0..3 {
                frame(app, vec![]);
            }
            app.in_flight.action_drag = Some(ActionDrag {
                at,
                from: 0,
                to: 0,
                slots: paint::Slots::default(),
            });
            frame(app, vec![egui::Event::PointerMoved(low), button(true)]);
            frame(app, vec![]);
        };
        // Cancelled: the release lands nothing.
        carry(&mut f.app);
        assert!(f.app.cancel_gesture(&ctx), "a carried action is a gesture");
        frame(&mut f.app, vec![button(false)]);
        assert_eq!(order(&f.app), vec![item(1), item(2), item(3)], "put back");
        // Let go: the first action lands last, in one step.
        carry(&mut f.app);
        let depth = f.app.session.history.undo_depth();
        frame(&mut f.app, vec![button(false)]);
        assert!(f.app.in_flight.action_drag.is_none(), "the release ends it");
        assert_eq!(
            order(&f.app),
            vec![item(2), item(3), item(1)],
            "the first action is now last"
        );
        assert_eq!(f.app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A click on a connector opens its action's popover and the popover stays
    /// open, the action at the top of its reaction or inside a branch alike: the
    /// popover first draws on the click's own frame.
    /// flip: `action_popover` without its `opened_on_canvas` excuse → fails at
    /// "stays open".
    #[test]
    fn a_connectors_click_opens_a_popover_that_stays() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        for nested_case in [false, true] {
            let mut f = fixture(&ctx);
            let to = f.cart;
            let nav = Action::Navigate {
                to,
                transition: Transition::default(),
                keep_scroll: false,
            };
            let action = match nested_case {
                false => nav,
                true => Action::Conditional {
                    branches: vec![Branch {
                        when: Expr("true".into()),
                        actions: vec![keyed(3, nav)],
                    }],
                    otherwise: vec![],
                },
            };
            let mut at = one_action(&mut f, action);
            if nested_case {
                at.action = item(3);
            }
            f.app.session.selection.set(vec![f.cart]);
            let away = egui::pos2(1000.0, 500.0);
            let ev = |pressed| egui::Event::PointerButton {
                pos: away,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            for _ in 0..3 {
                draw(&mut f.app, &ctx);
            }
            let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 2400.0),
                    )),
                    events,
                    ..Default::default()
                };
                let _ = ctx.run_ui(input, |ui| {
                    ui.set_max_width(280.0);
                    app.inspector_ui(ui)
                });
            };
            frame(&mut f.app, vec![egui::Event::PointerMoved(away), ev(true)]);
            // The canvas hears the click before the inspector draws.
            f.app.open_link(at);
            frame(&mut f.app, vec![ev(false)]);
            let mut seen = vec![f.app.popovers.action];
            for _ in 0..3 {
                frame(&mut f.app, vec![]);
                seen.push(f.app.popovers.action);
            }
            assert_eq!(seen, vec![Some(at); 4], "stays open, nested: {nested_case}");
            // A later click away still closes it.
            let far = egui::pos2(1350.0, 2300.0);
            let at_far = |pressed| egui::Event::PointerButton {
                pos: far,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            };
            frame(
                &mut f.app,
                vec![egui::Event::PointerMoved(far), at_far(true)],
            );
            frame(&mut f.app, vec![at_far(false)]);
            assert_eq!(f.app.popovers.action, None, "a click away closes it");
        }
    }

    /// An action's verb is cut before its timing note rather than run under it.
    /// flip: `action_row` laying the verb out whole before the timing → fails at
    /// "ends before the timing".
    #[test]
    fn an_actions_verb_stops_short_of_its_timing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let overlay = f.cart;
        one_action(
            &mut f,
            Action::OpenOverlay {
                overlay,
                settings: OverlaySettings::default(),
                transition: Transition::default(),
            },
        );
        f.app.session.selection.set_one(f.add);
        let mut out = draw(&mut f.app, &ctx);
        for _ in 0..2 {
            out = draw(&mut f.app, &ctx);
        }
        let ink = |starts: &str| {
            out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text.starts_with(starts) => {
                    Some(t.galley.rect.translate(t.pos.to_vec2()))
                }
                _ => None,
            })
        };
        let verb = ink("Open overlay").expect("the verb");
        let timing = ink("Dissolve").expect("the timing");
        assert!(
            verb.right() <= timing.left(),
            "ends before the timing: {verb:?} {timing:?}"
        );
    }

    /// Prototype mode shows the Prototype cards in place of the Design ones, and
    /// the page's flows with nothing selected.
    #[test]
    fn prototype_mode_shows_its_own_cards() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        f.app.session.selection.set_one(f.home);
        draw(&mut f.app, &ctx);
        assert!(
            f.app.cards_drawn.contains(&Card::Fill),
            "fixture: design mode"
        );
        assert!(!f.app.cards_drawn.contains(&Card::Interactions));
        f.app
            .set_view_switch(crate::input::ViewSwitch::PrototypeMode, true);
        f.app.cards_drawn.clear();
        draw(&mut f.app, &ctx);
        assert!(f.app.cards_drawn.contains(&Card::Interactions));
        assert!(
            f.app.cards_drawn.contains(&Card::Prototype),
            "a frame's scroll and overlay"
        );
        assert!(!f.app.cards_drawn.contains(&Card::Fill));
        f.app.session.selection.clear();
        f.app.cards_drawn.clear();
        draw(&mut f.app, &ctx);
        assert!(f.app.cards_drawn.contains(&Card::Flows), "the page's flows");
        assert!(
            f.app.cards_drawn.contains(&Card::Prototype),
            "the page's Prototype card"
        );
    }

    /// The page card's turn button is disabled without a device and lit while
    /// turned; its no-layout note shows under a device or *Responsive* only.
    /// flip: `turn_button` ignoring `can_turn` → fails at "no device";
    /// `lays_out_screen` without the device → fails at "a device lays out".
    #[test]
    fn the_page_cards_turn_button_and_layout_note_follow_the_device() {
        let none = PagePlay::default();
        let phone = PagePlay {
            device: Some("iPhone 18 Pro".into()),
            ..PagePlay::default()
        };
        assert!(phone.can_turn(), "fixture: a known device");
        let turned = PagePlay {
            landscape: true,
            ..phone.clone()
        };
        assert_eq!(turn_button(&none).0, FieldButton::Disabled, "no device");
        assert_eq!(turn_button(&phone).0, FieldButton::Off);
        assert_eq!(turn_button(&turned).0, FieldButton::On);
        assert!(!lays_out_screen(&none), "drawn as is");
        assert!(lays_out_screen(&phone), "a device lays out");
        let responsive = PagePlay {
            scaling: Scaling::Responsive,
            ..PagePlay::default()
        };
        assert!(lays_out_screen(&responsive));
    }

    /// An action row's verb, target and timing, set in three sizes, share one
    /// baseline.
    ///
    /// flip: `action_row` adding the verb as a plain label → fails at "the
    /// verb".
    #[test]
    fn an_action_rows_words_share_a_baseline() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let nav = navigate_to(&f.app.session.doc, f.add, f.cart);
        let on_click = Reaction {
            trigger: Trigger::Click,
            actions: vec![keyed(2, nav)],
        };
        f.app.write_reactions(
            f.add,
            vec![Keyed::new(item(1), on_click)],
            "Add interaction",
            icon::INTERACTION,
        );
        f.app.session.selection.set_one(f.add);
        f.app.session.workspace = Workspace::Prototype;
        let mut out = draw(&mut f.app, &ctx);
        for _ in 0..3 {
            out = draw(&mut f.app, &ctx);
        }
        // The last drawn: the card's diagram above names the target too.
        let baseline = |word: &str| {
            out.shapes.iter().rev().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.job.text == word => {
                    Some(t.pos.y + ui::baseline_in(&t.galley))
                }
                _ => None,
            })
        };
        let target = baseline("Cart").expect("the target");
        let verb = baseline("Navigate to").expect("the verb");
        let timing = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.job.text.starts_with("Dissolve") => {
                    Some(t.pos.y + ui::baseline_in(&t.galley))
                }
                _ => None,
            })
            .expect("the timing");
        assert!((verb - target).abs() < 0.01, "the verb: {verb} vs {target}");
        assert!(
            (timing - target).abs() < 0.01,
            "the timing: {timing} vs {target}"
        );
    }

    /// A folded section's title sits midway between its hairline and the next,
    /// by its ink: the middle of its capitals, which stand `CAP` of the type
    /// size above the baseline.
    ///
    /// flip: `FOLD_ROW_TRIM` back at 2 → fails at "centred between its rules".
    #[test]
    fn a_folded_title_sits_midway_between_its_rules() {
        const CAP: f32 = 0.7;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        f.app.session.selection.set_one(f.add);
        f.app.session.workspace = Workspace::Prototype;
        for k in [
            "Prototype pin",
            "Prototype scroll effect",
            "Prototype dragging",
        ] {
            f.app.collapsed_panels.insert(FoldKey::Other(k));
        }
        let mut out = draw(&mut f.app, &ctx);
        for _ in 0..3 {
            out = draw(&mut f.app, &ctx);
        }
        let mut rules: Vec<f32> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::LineSegment { points, stroke }
                    if stroke.color == theme::color::divider() && points[0].y == points[1].y =>
                {
                    Some(points[0].y)
                }
                _ => None,
            })
            .collect();
        rules.sort_by(f32::total_cmp);
        let ink_mid = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.job.text == "With the scroll" => {
                    let base = t.pos.y + ui::baseline_in(&t.galley);
                    Some(base - CAP * ui::SMALL_PT / 2.0)
                }
                _ => None,
            })
            .expect("a folded section between two");
        let above = rules
            .iter()
            .rev()
            .find(|y| **y < ink_mid)
            .expect("its rule");
        let below = rules.iter().find(|y| **y > ink_mid).expect("the next rule");
        let mid = (above + below) / 2.0;
        assert!(
            (ink_mid - mid).abs() <= 0.75,
            "centred between its rules: ink {ink_mid} vs {mid}"
        );
    }

    /// The Prototype card's first section takes no rule under the card's head;
    /// a later one is parted from the one above by a hairline over its title.
    ///
    /// flip: `fold_rule` ignoring where `section_head_full` noted the body
    /// starts → fails at "none under the head".
    #[test]
    fn only_a_later_section_is_ruled() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        f.app.session.selection.set_one(f.add);
        f.app.session.workspace = Workspace::Prototype;
        let mut out = draw(&mut f.app, &ctx);
        for _ in 0..3 {
            out = draw(&mut f.app, &ctx);
        }
        let shapes: Vec<_> = out.shapes.iter().map(|c| &c.shape).collect();
        let title_y = |word: &str| {
            shapes.iter().find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.job.text == word => Some(t.pos.y),
                _ => None,
            })
        };
        // A divider hairline within a title row's height above `y`.
        let ruled = |y: f32| {
            shapes.iter().any(|s| match s {
                egui::Shape::LineSegment { points, stroke } => {
                    stroke.color == theme::color::divider()
                        && points[0].y == points[1].y
                        && (y - points[0].y) > 0.0
                        && (y - points[0].y) < ui::FOLD_HEAD_H
                }
                _ => false,
            })
        };
        let first = title_y("In a scrolling frame").expect("a child's first section");
        let later = title_y("Dragging").expect("a later section");
        assert!(!ruled(first), "none under the head");
        assert!(ruled(later), "a rule over a later section");
    }

    /// An instance whose reaction differs from its main's wears the override dot
    /// on that reaction's row, and the Interactions card counts it. flip:
    /// `card_of` answering `None` for `SetReactions` → fails at "the card counts it".
    #[test]
    fn an_overridden_reaction_wears_the_dot() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let r = |a: Action| {
            vec![Keyed::new(
                item(77),
                Reaction {
                    trigger: Trigger::Click,
                    actions: vec![keyed(78, a)],
                },
            )]
        };
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.main,
                    reactions: r(Action::Back),
                }]))
        );
        assert_eq!(
            f.app.session.doc.get(f.inst).unwrap().reactions().len(),
            1,
            "fixture: the instance follows its main"
        );
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.set_one(f.inst);
        let clean = draw(&mut f.app, &ctx);
        let before = crate::ui::painted_override_dots(&clean).len();
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.inst,
                    reactions: r(Action::OpenUrl {
                        url: "https://example.com".into(),
                    }),
                }]))
        );
        let out = draw(&mut f.app, &ctx);
        assert!(
            crate::ui::painted_override_dots(&out).len() > before,
            "the reaction's row wears the dot"
        );
        assert_eq!(
            f.app.card_override(Card::Interactions).map(|(n, _)| n),
            Some(1),
            "the card counts it"
        );
    }

    /// An action's tile is named from the action: a navigate from its screen
    /// to its target, a state change from the instance's state to the next,
    /// and an action that moves nothing has none.
    /// flip: `action_picture` naming a navigate's `from` by the target →
    /// fails at "from its screen".
    #[test]
    fn an_actions_tile_is_named_from_the_action() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let doc = &f.app.session.doc;
        let t = Transition::default();
        let nav = action_picture(
            doc,
            f.add,
            &Action::Navigate {
                to: f.cart,
                transition: t,
                keep_scroll: false,
            },
        )
        .expect("a navigate has a tile");
        assert_eq!(nav.family, pic::Family::Screen);
        assert_eq!(nav.from, "Home", "from its screen");
        assert_eq!(nav.to, "Cart");
        let state = action_picture(
            doc,
            f.add,
            &Action::ChangeState {
                instance: f.inst,
                to: f.main,
                transition: t,
            },
        )
        .expect("a state change has a tile");
        assert_eq!(state.family, pic::Family::State);
        assert_eq!(state.from, "Button", "the instance's own state");
        assert!(action_picture(doc, f.add, &Action::Back).is_none());
    }

    /// The diagram's collection: a place reached twice is one, dotted only
    /// when every way there is a branch's; Back leaves, once; a scroll changes
    /// state here; a gone target is missing; the picked block alone is lit.
    /// flip: `leads_of` keeping a place's first `conditional` → fails at
    /// "reached outside a branch too".
    #[test]
    fn the_diagram_collects_where_a_layer_leads() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let doc = &f.app.session.doc;
        let t = Transition::default();
        let nav = |to| Action::Navigate {
            to,
            transition: t,
            keep_scroll: false,
        };
        let gone = IdSource::new(0x77).mint();
        let branch = Action::Conditional {
            branches: vec![Branch {
                when: Expr("true".into()),
                actions: vec![
                    keyed(3, nav(f.cart)),
                    keyed(
                        4,
                        Action::OpenOverlay {
                            overlay: f.home,
                            settings: OverlaySettings::default(),
                            transition: t,
                        },
                    ),
                ],
            }],
            otherwise: Vec::new(),
        };
        let first = vec![
            keyed(2, branch),
            keyed(5, nav(f.cart)),
            keyed(6, Action::Back),
            keyed(
                7,
                Action::ScrollTo {
                    layer: f.add,
                    transition: t,
                },
            ),
        ];
        let second = vec![keyed(8, Action::Back), keyed(9, nav(gone))];
        let reactions = vec![
            Keyed::new(
                item(20),
                Reaction {
                    trigger: Trigger::Click,
                    actions: first,
                },
            ),
            Keyed::new(
                item(21),
                Reaction {
                    trigger: Trigger::HoverEnter,
                    actions: second,
                },
            ),
        ];
        let leads = leads_of(doc, f.add, &reactions, Some(item(21)));
        let names: Vec<&str> = leads.reaches.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Cart", "Home"]);
        assert!(
            !leads.reaches[0].conditional,
            "reached outside a branch too"
        );
        assert!(leads.reaches[1].conditional && leads.reaches[1].overlay);
        assert!(!leads.reaches[0].lit, "only the picked block is lit");
        assert_eq!(leads.leaves, ["goes back"], "Back leaves, once");
        assert_eq!((leads.here, leads.missing), (1, 1));
    }

    /// Back's tile plays the navigation that came here backwards, from the
    /// screen it left: a push to the left comes back as a push to the right.
    #[test]
    fn back_plays_the_way_here_backwards() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let push = Transition {
            kind: TransitionKind::Push,
            direction: Direction::Left,
            ..Transition::default()
        };
        let to = f.cart;
        one_action(
            &mut f,
            Action::Navigate {
                to,
                transition: push,
                keep_scroll: false,
            },
        );
        // A layer on Cart going back.
        let (picture, t) = back_picture(&f.app.session.doc, f.cart);
        assert_eq!(picture.family, pic::Family::Screen);
        assert_eq!(
            (picture.from.as_str(), picture.to.as_str()),
            ("Cart", "Home")
        );
        assert_eq!(
            (t.kind, t.direction),
            (TransitionKind::Push, Direction::Right)
        );
    }

    /// An open action popover that grows (*Darken behind it* turned on) lays
    /// its frame out again before showing it, so the old size never shows;
    /// unchanged, it lays out once.
    /// flip: `action_popover` without `ui::settle_size` → fails at "laid out
    /// again".
    #[test]
    fn a_popover_that_grows_is_laid_out_again() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let cart = f.cart;
        let overlay = |backdrop| Action::OpenOverlay {
            overlay: cart,
            settings: OverlaySettings {
                backdrop,
                ..OverlaySettings::default()
            },
            transition: Transition::default(),
        };
        let shut = overlay(None);
        let open = one_action(&mut f, shut);
        f.app.session.selection.set_one(f.add);
        f.app.popovers.action = Some(open);
        let passes = |app: &mut MastikApp| {
            let before = ctx.cumulative_pass_nr();
            draw(app, &ctx);
            ctx.cumulative_pass_nr() - before
        };
        for _ in 0..4 {
            passes(&mut f.app);
        }
        assert_eq!(passes(&mut f.app), 1, "fixture: settled, laid out once");
        let shade = Some(mastik_core::peniko::Color::from_rgba8(0, 0, 0, 102));
        let darker = vec![Keyed::new(
            item(10),
            Reaction {
                trigger: Trigger::Click,
                actions: vec![keyed(1, overlay(shade))],
            },
        )];
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetReactions {
                    id: f.add,
                    reactions: darker,
                }]))
        );
        assert_eq!(passes(&mut f.app), 2, "laid out again");
    }

    /// `f`'s page with modes Light and Dark and variables *count* and *on*,
    /// and flows *A*, *B* and *C* on its screens; answers Dark and *count*.
    fn three_flows(f: &mut F) -> (ModeId, VarId) {
        use mastik_core::variable::{CollectionId, Mode, Variable};
        let [light, dark] = [(); 2].map(|_| f.app.session.ids.mint_mode());
        let [count, on] = [(); 2].map(|_| f.app.session.ids.mint_var());
        let var = |id, name: &str, kind, cell: Cell| Operation::AddVariable {
            var: Variable {
                id,
                name: name.into(),
                kind,
                cells: [(light, cell.clone()), (dark, cell)].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        };
        let mode = |id, name: &str, index| Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id,
                name: name.into(),
            },
            index,
            cells: vec![],
        };
        let flow = |n: u32, name: &str, start| {
            Keyed::new(
                item(n),
                Flow {
                    name: name.into(),
                    start,
                    modes: Vec::new(),
                    values: Vec::new(),
                },
            )
        };
        let page = f.app.session.page;
        assert!(f.app.session.commit(Transaction(vec![
            mode(light, "Light", 0),
            mode(dark, "Dark", 1),
            var(count, "count", VarKind::Number, Cell::Number(1.0)),
            var(on, "on", VarKind::Boolean, Cell::Boolean(false)),
            Operation::SetFlows {
                id: page,
                flows: vec![
                    flow(1, "A", f.home),
                    flow(2, "B", f.cart),
                    flow(3, "C", f.home)
                ],
            },
        ])));
        f.app.session.workspace = Workspace::Prototype;
        f.app.session.selection.clear();
        (dark, count)
    }

    /// A flow's note names its modes and counts its values; its `+` offers
    /// what it does not set yet, and what it sets dimmed; with everything set
    /// it offers nothing.
    /// flip: `flow_start_choices` never marking a choice taken → fails at
    /// "set already".
    #[test]
    fn a_flows_note_and_plus_follow_what_it_starts_with() {
        let ctx = crate::theme::test_context();
        let mut f = fixture(&ctx);
        let (dark, count) = three_flows(&mut f);
        let doc = &f.app.session.doc;
        let mut flow = Flow {
            name: "A".into(),
            start: f.home,
            modes: vec![dark],
            values: vec![(count, Cell::Number(3.0))],
        };
        assert_eq!(flow_note(doc, &flow), "Dark · 1 value");
        let choices = flow_start_choices(doc, &flow);
        assert_eq!(
            choices.modes.len(),
            1,
            "the one collection, at the mode not read"
        );
        assert!(choices.modes[0].taken, "set already");
        let note = |c: &StartChoices, name: &str| {
            c.values
                .iter()
                .find(|x| x.label == name)
                .map(|x| (x.note.clone(), x.taken))
        };
        assert_eq!(note(&choices, "count"), Some(("1".into(), true)));
        assert_eq!(note(&choices, "on"), Some(("false".into(), false)));
        assert!(!choices.is_empty());
        flow.values.push((
            doc.variables().iter().find(|v| v.name == "on").unwrap().id,
            Cell::Boolean(true),
        ));
        let all_set = flow_start_choices(doc, &flow);
        assert!(all_set.is_empty(), "nothing left");
        assert_eq!(
            all_set.words(false).0,
            "Every collection and variable is set as the flow starts"
        );
        assert_eq!(flow_note(doc, &flow), "Dark · 2 values");
        flow.modes.clear();
        flow.values.clear();
        assert_eq!(flow_note(doc, &flow), "");
        let (_, note) = flow_start_choices(doc, &flow).words(true);
        assert!(note.is_some_and(|n| n.ends_with("add one with +")));
    }

    /// In a document with nothing to start a flow with, the `+` says so and
    /// the empty note does not point at it.
    /// flip: `StartChoices::words` keeping "add one with +" whatever the `+`
    /// offers → fails at "no pointer at an inert +".
    #[test]
    fn a_flow_in_a_document_with_no_variables_says_so() {
        let ctx = crate::theme::test_context();
        let f = fixture(&ctx);
        let doc = &f.app.session.doc;
        let flow = Flow {
            name: "A".into(),
            start: f.home,
            modes: Vec::new(),
            values: Vec::new(),
        };
        let choices = flow_start_choices(doc, &flow);
        assert!(
            choices.modes.is_empty() && choices.values.is_empty(),
            "fixture: nothing to start with"
        );
        let (tip, note) = choices.words(true);
        assert_eq!(tip, "This document has no variables or modes to start with");
        assert_eq!(
            note,
            Some("Starts with every mode and value as the frame reads them"),
            "no pointer at an inert +"
        );
    }

    /// A flow carried to the bottom by its grip lands last on the release, in
    /// one *Move flow* step, making the second the one Play opens; a cancelled
    /// carry lands nothing.
    /// flip: `flows_card` leaving `to` at `from` (no `forward_landing`) → fails
    /// at "the first flow is now last".
    #[test]
    fn a_flow_dragged_to_the_bottom_lands_last() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        three_flows(&mut f);
        let page = f.app.session.page;
        let order = |app: &MastikApp| -> Vec<ItemId> {
            app.session
                .doc
                .page(page)
                .unwrap()
                .flows
                .iter()
                .map(|k| k.id)
                .collect()
        };
        let frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                events,
                ..Default::default()
            };
            let _ = ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            });
        };
        let low = egui::pos2(100.0, 2300.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: low,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let carry = |app: &mut MastikApp| {
            for _ in 0..3 {
                frame(app, vec![]);
            }
            app.in_flight.flow_drag = Some(FlowDrag {
                page,
                flow: item(1),
                from: 0,
                to: 0,
                slots: paint::Slots::default(),
            });
            frame(app, vec![egui::Event::PointerMoved(low), button(true)]);
            frame(app, vec![]);
        };
        carry(&mut f.app);
        assert!(f.app.cancel_gesture(&ctx), "a carried flow is a gesture");
        frame(&mut f.app, vec![button(false)]);
        assert_eq!(order(&f.app), vec![item(1), item(2), item(3)], "put back");
        carry(&mut f.app);
        let depth = f.app.session.history.undo_depth();
        frame(&mut f.app, vec![button(false)]);
        assert!(f.app.in_flight.flow_drag.is_none(), "the release ends it");
        assert_eq!(
            order(&f.app),
            vec![item(2), item(3), item(1)],
            "the first flow is now last"
        );
        assert_eq!(f.app.session.history.undo_depth(), depth + 1, "one step");
    }

    /// A click on a flow's row opens its popover; a double-click on its name
    /// puts the popover away and types over the name in place.
    /// flip: `flow_row` reading a double-click as two clicks only → fails at
    /// "renaming".
    #[test]
    fn a_flows_row_opens_on_a_click_and_renames_on_a_double_click() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        three_flows(&mut f);
        let mut t = 0.0;
        let mut frame = |app: &mut MastikApp, events: Vec<egui::Event>| {
            t += 0.016;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                time: Some(t),
                events,
                ..Default::default()
            };
            ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                app.inspector_ui(ui)
            })
        };
        // Where the row draws *B*'s name.
        let out = frame(&mut f.app, vec![]);
        let at = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(x) if x.galley.text() == "B" => {
                    Some(x.pos + x.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("fixture: B's row");
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(&mut f.app, vec![egui::Event::PointerMoved(at)]);
        frame(&mut f.app, vec![click(true)]);
        frame(&mut f.app, vec![click(false)]);
        assert_eq!(f.app.proto.flow_open, Some(item(2)), "a click opens it");
        for _ in 0..40 {
            frame(&mut f.app, vec![]);
        }
        frame(&mut f.app, vec![click(true)]);
        frame(&mut f.app, vec![click(false)]);
        frame(&mut f.app, vec![click(true)]);
        frame(&mut f.app, vec![click(false)]);
        assert_eq!(f.app.proto.flow_rename, Some(item(2)), "renaming");
        assert_eq!(f.app.proto.flow_open, None, "the popover put away");
    }

    /// A flow with a long name and a long note keeps its row's texts apart:
    /// a target with no room is left out rather than drawn as a lone `…` over
    /// the note, and its name typed over stays inside the row.
    /// flip: `flow_row` adding its target whatever room is left → fails at
    /// "apart".
    #[test]
    fn a_long_flows_row_keeps_its_texts_apart() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        let (dark, count) = three_flows(&mut f);
        let page = f.app.session.page;
        let mut flows = f.app.session.doc.page(page).unwrap().flows.clone();
        flows[0].value.name = "Checkout with a saved card and a coupon".into();
        flows[0].value.modes = vec![dark];
        flows[0].value.values = vec![(count, Cell::Number(3.0))];
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::SetFlows { id: page, flows }])),
            "fixture: the long flow"
        );
        let texts = |app: &mut MastikApp, w: f32| {
            let mut out = None;
            for i in 0..4 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1400.0, 2400.0),
                    )),
                    time: Some(f64::from(i) * 0.5),
                    ..Default::default()
                };
                out = Some(ctx.run_ui(input, |ui| {
                    ui.set_max_width(w);
                    app.inspector_ui(ui)
                }));
            }
            out.unwrap()
                .shapes
                .iter()
                .filter_map(|s| match &s.shape {
                    // As drawn: an inline edit scrolls its text under its clip.
                    egui::Shape::Text(x) if !x.galley.text().trim().is_empty() => Some((
                        x.galley.text().to_string(),
                        x.galley
                            .rect
                            .translate(x.pos.to_vec2())
                            .intersect(s.clip_rect),
                    )),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        // Across widths, so at one of them the target has room for less than a
        // letter and its `…`.
        let widths = (0..24).map(|i| 220.0 + 2.5 * i as f32);
        for (renaming, w) in widths.flat_map(|w| [(false, w), (true, w)]) {
            f.app.proto.flow_rename = renaming.then_some(item(1));
            let all = texts(&mut f.app, w);
            let (_, name) = all
                .iter()
                .find(|(t, _)| t.starts_with("Checkout with"))
                .expect("fixture: the long flow's row");
            let row: Vec<_> = all
                .iter()
                .filter(|(_, r)| (r.center().y - name.center().y).abs() < 4.0)
                .collect();
            for (i, (a, ra)) in row.iter().enumerate() {
                for (b, rb) in &row[i + 1..] {
                    assert!(
                        ra.intersect(*rb).width() <= 0.5,
                        "apart (renaming {renaming}, {w} wide): {a:?} {ra:?} and {b:?} {rb:?}"
                    );
                }
            }
        }
    }

    /// A flow whose start frame is gone reads *Missing frame* on its row and
    /// in its popover's *Start frame*, as the actions' frame pickers say it.
    /// flip: `layer_combo_noted` naming every gone pick *Missing layer* →
    /// fails at "the row's word and the popover's word".
    #[test]
    fn a_flow_with_its_start_gone_reads_missing_frame_everywhere() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut f = fixture(&ctx);
        three_flows(&mut f);
        let cart = f.cart;
        assert!(
            f.app
                .session
                .commit(Transaction(vec![Operation::DeleteNode { id: cart }])),
            "fixture: B's start deleted"
        );
        f.app.proto.flow_open = Some(item(2));
        let mut out = None;
        for i in 0..6 {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1400.0, 2400.0),
                )),
                time: Some(f64::from(i) * 0.5),
                ..Default::default()
            };
            out = Some(ctx.run_ui(input, |ui| {
                ui.set_max_width(280.0);
                f.app.inspector_ui(ui)
            }));
        }
        let texts: Vec<String> = out
            .unwrap()
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(x) => Some(x.galley.text().to_string()),
                _ => None,
            })
            .collect();
        let missing = texts.iter().filter(|t| t.contains("Missing frame")).count();
        assert!(
            missing >= 2,
            "the row's word and the popover's word: {texts:?}"
        );
        assert!(
            !texts.iter().any(|t| t.contains("Missing layer")),
            "the popover's word: {texts:?}"
        );
    }
}
