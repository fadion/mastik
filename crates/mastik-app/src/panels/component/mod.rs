//! The **Component** card — what the selection is to the components machinery
//! (`architecture.md` §5.3d): a main's instance count and its two verbs, an
//! instance's link to its main, its drift and the reset family, and the summaries
//! several selected instances get. A layer *inside* an instance gets one line, not
//! a card, drawn as a row of the identity card (`ComponentPart::Identity`), as are
//! a mixed selection's line and the binding line.
//!
//! **Counts tell you what each reset will do; a reset with nothing to do is
//! disabled, not hidden.** The counts are `reset::Drift`, cached per session
//! revision ([`DriftCaches::drift`]), since the card is read every frame and a
//! drift is a walk of the instance; the property readings sit beside them on the
//! same key ([`PropCache`], [`DriftCaches::prop`]).
//!
//! ⚠️ **The drift summary counts every difference a *Reset all* would undo** —
//! fields, removed children and order. Counting fields alone would hide a removed
//! child, and an instance whose only drift is a deleted layer would read as
//! untouched.
//!
//! **The main's glyph is the filled hexagon**, painted by `ui::paint_hexagon_filled`;
//! a main's and a variant's face carry it, an instance's the outline one.

use super::Card;
use super::inspector::{PAINT_CHIP, PAINT_CHIP_GAP};
use super::overrides::OverrideMark;
use crate::app::MastikApp;
use crate::theme::{self, icon};
use crate::ui::{self, FieldButton};
use eframe::egui;
use mastik_core::component;
use mastik_core::reset::{Drift, Kind};
use mastik_core::{NodeId, Operation, Transaction};

mod face;
mod resets;
mod slot;
#[cfg(test)]
mod tests;

use super::push;
use face::{
    DESC_GAP, PushMenu, child_line, description_note, drift_summary, heading, main_tail,
    mixed_line, name_and_count, reset_row, sum,
};
pub(crate) use face::{doc_link_of, name_line, open_doc_link};

pub(crate) use slot::{
    GhostLead, INSTANCE_OWN, ITEM_SLOT_W, ghost_row, item_slot, item_slot_menu,
    item_slot_menu_tipped,
};

/// The card's faces, one per kind of selection.
enum Face {
    /// A main component, and how many instances it has.
    Main { name: String, instances: usize },
    /// A component set — its own card, *Variants*.
    Set { set: NodeId },
    /// A variant: a main inside a set, named by its values.
    Variant {
        main: NodeId,
        set: NodeId,
        set_name: String,
        instances: usize,
    },
    /// A layer inside a main, which can be bound to its properties.
    InMain { node: NodeId },
    /// One instance root — `root`, which the face was decided on: the card's
    /// rows read it rather than the raw selection, which may hold a layer inside
    /// it too, in either order.
    Instance {
        root: NodeId,
        main: NodeId,
        main_name: String,
        drift: Drift,
        props: PropDrift,
    },
    /// A layer inside an instance — linked to a counterpart in the main, or the
    /// instance's own.
    Child { main_name: String, linked: bool },
    /// Several instance roots and nothing else: of one main (`main` is `Some`) or
    /// of several.
    Instances {
        count: usize,
        main: Option<(NodeId, String)>,
        mains: usize,
        drifted: usize,
        drift: Drift,
        props: PropDrift,
        /// The roots, when they share one owner — one main, or variants of one
        /// set: what earns them the variant and property rows.
        shared: Option<Vec<NodeId>>,
    },
    /// Instances among ordinary layers — summarised, with a way to narrow to them.
    Mixed { roots: Vec<NodeId>, others: usize },
}

/// An instance's **properties** apart from its other overrides (*2 properties ·
/// 1 override*): how many of its component properties differ from the main, and
/// how many of `Drift::fields`' units are those properties' fields — counted once,
/// as properties, and not again as overrides.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct PropDrift {
    pub(crate) props: usize,
    pub(crate) units: usize,
    /// Whether the main defines any property at all — what puts *Reset
    /// properties* in the overflow (disabled at zero), and leaves it out for a
    /// component with none.
    pub(crate) defined: bool,
}

/// [`PropDrift`] for the instance rooted at `root`.
pub(crate) fn prop_drift(doc: &mastik_core::Document, root: NodeId) -> PropDrift {
    use mastik_core::variant::{self, PropKind};
    #[cfg(test)]
    count(|r| r.drift += 1);
    let defined = !variant::instance_properties(doc, root).is_empty();
    // The instance's own properties, then the shown rows of the nested instances
    // its card shows, each counting as a property.
    let props = variant::instance_properties(doc, root)
        .iter()
        .filter(|p| variant::property_state(doc, root, p).is_some_and(|(_, o)| o))
        .count()
        + variant::shown_rows_overridden(doc, root);
    let units = variant::property_fields(doc, root)
        .into_iter()
        .filter(|(c, kind)| {
            mastik_core::reset::overrides(doc, *c)
                .iter()
                .any(|o| match kind {
                    PropKind::Boolean => matches!(
                        o.reset,
                        Operation::SetVisible { .. } | Operation::SetVisibleVar { .. }
                    ),
                    // The content's binding counts as the visibility's does: a copy
                    // bound apart from its main differs by it alone. Not the
                    // family's, which rides in the same op.
                    PropKind::Text => match &o.reset {
                        Operation::SetText { .. } => true,
                        Operation::SetTextVars { vars, .. } => {
                            doc.get(*c).is_some_and(|n| n.text_vars()[0] != vars[0])
                        }
                        _ => false,
                    },
                    PropKind::Swap => matches!(o.reset, Operation::SetSwap { .. }),
                    PropKind::Image => matches!(o.reset, Operation::SetFills { .. }),
                    PropKind::Nested => false,
                })
        })
        .count();
    PropDrift {
        props,
        units,
        defined,
    }
}

/// What the Component card computed on this thread: `prop_drift`, and the
/// property rows' `variant::property_state` and `variant::reset_property` —
/// counted so a test can say an idle frame computes none of them. A count and not
/// a clock, which would not hold as a timing assertion.
#[cfg(test)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Reads {
    pub(crate) drift: usize,
    pub(crate) state: usize,
    pub(crate) reset: usize,
}

#[cfg(test)]
thread_local! {
    /// This thread's `Reads` so far.
    pub(crate) static READS: std::cell::Cell<Reads> = std::cell::Cell::new(Reads::default());
}

/// Add to this thread's `Reads`.
#[cfg(test)]
pub(crate) fn count(f: impl FnOnce(&mut Reads)) {
    READS.with(|r| {
        let mut v = r.get();
        f(&mut v);
        r.set(v);
    });
}

/// A property row's chip as [`PropCache::chips`] holds it: the label and the
/// tooltip, `None` where no chip is drawn.
pub(super) type PropChip = Option<(String, String)>;

/// The instance readings on [`MastikApp`] the Component card and the layers rows
/// draw every frame, each kept against the session revision it was read at.
pub(crate) struct DriftCaches {
    /// How far each instance asked about has drifted from its main (`reset::drift`),
    /// cached against the session revision for the Component card's per-frame counts.
    pub(crate) drift: (
        u64,
        std::collections::HashMap<NodeId, mastik_core::reset::Drift>,
    ),
    /// What differs among each layers-panel row's children (`MastikApp::child_drift_of`),
    /// on `drift`'s revision key. Keyed by row and whether it is folded: a
    /// collapsed row counts its whole subtree, and folding changes no revision.
    pub(crate) child_drift: (
        u64,
        std::collections::HashMap<(NodeId, bool), mastik_core::reset::ChildDrift>,
    ),
    /// The Component card's property readings, on `drift`'s key ([`PropCache`]).
    pub(crate) prop: PropCache,
    /// The pushes' readings for the Component card's rows, on the same key
    /// (`panels::push::PushCache`).
    pub(crate) push: crate::panels::push::PushCache,
}

impl DriftCaches {
    /// Empty, at a revision no session has, so the first read fills each.
    pub(crate) fn new() -> Self {
        Self {
            drift: (u64::MAX, Default::default()),
            child_drift: (u64::MAX, Default::default()),
            prop: Default::default(),
            push: Default::default(),
        }
    }
}

/// The Component card's **property readings**, as of the session revision they
/// were read at — the twin of `DriftCaches::drift`: each reading is a walk of
/// an instance and the card is drawn every frame. Keyed on the revision, so an
/// edit, undo or redo empties it; a preview never writes the document.
#[derive(Default)]
pub(crate) struct PropCache {
    /// The revision the readings below are of; `None` before the first.
    rev: Option<u64>,
    /// [`prop_drift`] per instance root.
    drift: std::collections::HashMap<NodeId, PropDrift>,
    /// `variant::property_state` per root and property.
    pub(super) states: std::collections::HashMap<
        (NodeId, mastik_core::ItemId),
        Option<(mastik_core::variant::PropValue, bool)>,
    >,
    /// An overridden property row's mark — its tooltip and its reset — per set
    /// of roots and property: built only for a row that is overridden.
    pub(super) marks:
        std::collections::HashMap<(Vec<NodeId>, mastik_core::ItemId), (String, Vec<Operation>)>,
    /// A boolean or text property row's chip — its label (the variable's name,
    /// or *Mixed* over several) and its tooltip, or `None` unless every layer it
    /// views is bound — per set of roots and property: a walk of every root, as
    /// the states are.
    pub(super) chips: std::collections::HashMap<(Vec<NodeId>, mastik_core::ItemId), PropChip>,
}

impl PropCache {
    /// The cache as of revision `rev`, emptied first if it holds another's.
    pub(super) fn at(&mut self, rev: u64) -> &mut Self {
        if self.rev != Some(rev) {
            *self = Self {
                rev: Some(rev),
                ..Self::default()
            };
        }
        self
    }
}

/// Which half of the components inspector a call draws: the rows that
/// sit **inside the identity card** — a child's *In Card instance* or *Local to
/// this instance*, a mixed selection's line, and the binding line — or the
/// **cards** under it, *Component*, *Variants* and *Properties*.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ComponentPart {
    Identity,
    Cards,
}

/// What a click on the card asked for, acted on after it is drawn so nothing is
/// borrowed while the document changes.
enum Act {
    /// Every component property of the selected instances back to the main's.
    ResetProperties,
    Select(Vec<NodeId>),
    GoToMain(NodeId),
    /// The selected child's counterpart in the main — `MastikApp::go_to_main`'s
    /// rule for a child, which selects what it was copied from, not the main.
    GoToSource,
    Reset(Kind),
    /// One of the ⋯ menu's pushes, from the one selected instance.
    Push(mastik_core::push::Kind),
    /// A local layer's *Push to ‹main›*.
    PushLayer(NodeId),
    Detach,
    SelectAllInstances,
    DuplicateAsComponent,
    /// A kit instance's ⋯ rows (§5.3e): open the kit at its main, accept the
    /// waiting update of the instance's own kit, and reveal the vendored main as a
    /// local one, after a confirmation.
    GoToKitMain,
    AcceptKitUpdate(String),
    MakeLocal(NodeId),
}

impl MastikApp {
    /// The card's face for the selection, or `None` where it draws nothing.
    fn component_face(&mut self) -> Option<Face> {
        let ids = mastik_core::build::outermost(&self.session.doc, self.session.selection.ids());
        let doc = &self.session.doc;
        // As drawn: every name this face carries is shown.
        let name = |id: NodeId| crate::private::layer(doc, id).into_owned();
        let main_of = |root: NodeId| component::main_of(doc, root);
        if let [one] = ids.as_slice() {
            let node = doc.get(*one)?;
            if node.set().is_some() {
                return Some(Face::Set { set: *one });
            }
            if node.component() {
                let instances = self.instances_of(*one).len();
                if let Some(set) = mastik_core::variant::set_of(doc, *one) {
                    return Some(Face::Variant {
                        main: *one,
                        set,
                        set_name: name(set),
                        instances,
                    });
                }
                return Some(Face::Main {
                    name: name(*one),
                    instances,
                });
            }
            let Some(root) = component::instance_root(doc, *one) else {
                return mastik_core::variant::owner_above(doc, *one)
                    .map(|_| Face::InMain { node: *one });
            };
            let main = main_of(root)?;
            let main_name = name(main);
            if root != *one {
                return Some(Face::Child {
                    main_name,
                    linked: node.link().is_some(),
                });
            }
            let drift = self.drift_of(root);
            let props = self.prop_drift_of(root);
            return Some(Face::Instance {
                root,
                main,
                main_name,
                drift,
                props,
            });
        }
        let roots: Vec<NodeId> = ids
            .iter()
            .copied()
            .filter(|id| component::instance_root(doc, *id) == Some(*id))
            .collect();
        if roots.is_empty() {
            return None;
        }
        if roots.len() < ids.len() {
            return Some(Face::Mixed {
                others: ids.len() - roots.len(),
                roots,
            });
        }
        let mut mains: Vec<NodeId> = roots.iter().filter_map(|r| main_of(*r)).collect();
        mains.sort();
        mains.dedup();
        let main = match mains.as_slice() {
            [m] => Some((*m, name(*m))),
            _ => None,
        };
        let count = roots.len();
        // One owner — one main, or variants of one set — is one component.
        let mut owners: Vec<NodeId> = mains
            .iter()
            .filter_map(|m| mastik_core::variant::owner_of_main(doc, *m))
            .collect();
        owners.sort();
        owners.dedup();
        let shared = (owners.len() == 1).then(|| roots.clone());
        // Variants of one set read as instances of the set, named for it.
        let main = main.or_else(|| {
            let o = *owners.first().filter(|_| owners.len() == 1)?;
            doc.get(o)?.set()?;
            Some((o, name(o)))
        });
        let props =
            roots
                .iter()
                .map(|r| self.prop_drift_of(*r))
                .fold(PropDrift::default(), |a, b| PropDrift {
                    props: a.props + b.props,
                    units: a.units + b.units,
                    defined: a.defined || b.defined,
                });
        let drifts: Vec<Drift> = roots.iter().map(|r| self.drift_of(*r)).collect();
        Some(Face::Instances {
            count,
            main,
            mains: mains.len(),
            drifted: drifts.iter().filter(|d| d.any()).count(),
            drift: drifts.into_iter().fold(Drift::default(), sum),
            props,
            shared,
        })
    }

    /// The Component card — see the module doc.
    pub(super) fn inspector_component(&mut self, ui: &mut egui::Ui, part: ComponentPart) {
        let Some(face) = self.component_face() else {
            return;
        };
        let mut act = None;
        if part == ComponentPart::Identity {
            // **Inside the identity card, under its second row**: each of these
            // is a fact about what the layer *is*, which is that card's subject.
            match &face {
                Face::Child { main_name, linked } => {
                    child_line(ui, main_name, *linked, &mut act);
                    if !*linked
                        && let Some(layer) = self.session.selection.single()
                        && mastik_core::push::is_local(&self.session.doc, layer)
                    {
                        self.push_layer_button(ui, layer, &mut act);
                    }
                }
                Face::Mixed { roots, others } => mixed_line(ui, roots, *others, &mut act),
                Face::InMain { node } => self.bind_line(ui, *node),
                _ => {}
            }
            // A nested instance inside a main is an instance root, so it takes the
            // instance's face — and its binding line too, which is where a swap
            // property is made.
            if let Face::Instance { .. } = &face
                && let Some(root) = self.session.selection.single()
                && mastik_core::variant::owner_above(&self.session.doc, root).is_some()
            {
                self.bind_line(ui, root);
            }
            // An instance dropped into another instance is that one's local
            // layer: it says so, and pushing it is its promotion into the main.
            if let Face::Instance { .. } = &face
                && let Some(layer) = self.session.selection.single()
                && mastik_core::push::is_local(&self.session.doc, layer)
            {
                child_line(ui, "", false, &mut act);
                self.push_layer_button(ui, layer, &mut act);
            }
            self.component_act(act);
            return;
        }
        match &face {
            Face::Child { .. } | Face::Mixed { .. } | Face::InMain { .. } => {}
            Face::Set { set } => {
                let set = *set;
                // The set's variant count sits in the card's title, *Variants 4*.
                let n = mastik_core::variant::variants(&self.session.doc, set).len();
                self.panel_head(ui, Card::Variants, Some(n), None, None, |app, ui| {
                    app.set_body(ui, set)
                });
            }
            Face::Main { .. }
            | Face::Variant { .. }
            | Face::Instance { .. }
            | Face::Instances { .. } => {
                self.panel(ui, Card::Component, None, |app, ui| match &face {
                    Face::Main { name, instances } => {
                        if name_line(ui, None, name, Some(*instances)) {
                            act = Some(Act::SelectAllInstances);
                        }
                        if let Some(id) = app.session.selection.single() {
                            app.description_field(ui, id);
                            app.link_field(ui, id);
                        }
                        main_tail(ui, &mut act);
                    }
                    // *Variant in Button* over the derived, read-only name, a
                    // dropdown per property, then *Duplicate*; the name carries
                    // its instance count.
                    Face::Variant {
                        main,
                        set,
                        set_name,
                        instances,
                    } => {
                        let name = crate::private::layer(&app.session.doc, *main).into_owned();
                        let link = Some((*set, set_name.as_str()));
                        heading(ui, true, "Variant in", link, None, "", "", &mut act);
                        if name_and_count(ui, &name, Some(*instances)).clicked {
                            act = Some(Act::SelectAllInstances);
                        }
                        app.description_field(ui, *main);
                        app.link_field(ui, *main);
                        app.variant_rows(ui, *main);
                        main_tail(ui, &mut act);
                    }
                    Face::Instance {
                        root,
                        main,
                        main_name,
                        drift,
                        props,
                    } => {
                        let summary = drift_summary(*drift, *props);
                        let link = Some((*main, main_name.as_str()));
                        // One line, the main's name alone; the outline hexagon says
                        // it is an instance.
                        let docs = doc_link_of(&app.session.doc, *main).to_string();
                        heading(ui, false, "", link, None, &summary, &docs, &mut act);
                        description_note(&app.session.doc, *main, ui);
                        // A kit instance names where its main lives.
                        let kit = app.kit_line(*main);
                        if let Some(k) = &kit {
                            crate::kits::card::source_line(ui, k);
                        }
                        // The root the face was decided on, not the selection.
                        app.chosen_by_note(ui, *root);
                        app.instance_rows(ui, &[*root]);
                        app.show_switch(ui, *root);
                        let root = *root;
                        let pushable = app.pushable_of(root);
                        let refusal = app.push_refusal(root);
                        let mut tip = |k| app.push_tip(root, k);
                        let push = PushMenu {
                            p: pushable,
                            refusal,
                            tip: &mut tip,
                        };
                        reset_row(ui, *drift, *props, true, kit.as_ref(), Some(push), &mut act);
                    }
                    Face::Instances {
                        count,
                        main,
                        mains,
                        drifted,
                        drift,
                        props,
                        shared,
                    } => {
                        let summary = match drifted {
                            0 => String::new(),
                            n => format!("{n} with changes"),
                        };
                        match main {
                            Some((m, n)) => {
                                let caption = format!("{count} instances of");
                                heading(
                                    ui,
                                    false,
                                    &caption,
                                    Some((*m, n)),
                                    None,
                                    &summary,
                                    "",
                                    &mut act,
                                );
                                if let Some(roots) = shared {
                                    app.instance_rows(ui, roots);
                                }
                                reset_row(ui, *drift, *props, true, None, None, &mut act);
                            }
                            // No single main to go to, so no name link and no
                            // overflow of counted resets.
                            None => {
                                let title = format!("Instances of {mains} components");
                                heading(ui, false, "", None, Some(&title), &summary, "", &mut act);
                                reset_row(ui, *drift, *props, false, None, None, &mut act);
                            }
                        }
                    }
                    Face::Child { .. }
                    | Face::Mixed { .. }
                    | Face::InMain { .. }
                    | Face::Set { .. } => {}
                });
            }
        }
        // A main's or a set's own properties, under its card.
        self.inspector_properties(ui);
        self.component_act(act);
    }

    /// A main's or a set's description, typed under its face: wraps as it grows,
    /// buffered in `desc_edit` and committed once, on defocus.
    pub(super) fn description_field(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let Some(saved) = self
            .session
            .doc
            .get(id)
            .map(|n| n.description().to_string())
        else {
            return;
        };
        // Private mode masks a description as it does a name: hidden, not typed.
        let private = crate::private::on();
        let mut text = match ui::Draft::live(&mut self.doc_now.desc_edit, ui.ctx(), id) {
            Some(d) => d.text.clone(),
            None if private => String::new(),
            None => saved.clone(),
        };
        let hint = match private {
            true => "Description hidden in private mode",
            false => "Add a description",
        };
        ui.add_space(DESC_GAP);
        // One line sits in a text field's height; more lines grow the field.
        let edit_id = ui.scope_id().with(("description", id));
        let mut area = ui::TextArea::new(hint, 1);
        area.id = Some(edit_id);
        let resp = ui
            .add_enabled_ui(!private, |ui| ui::text_area(ui, &mut text, area))
            .inner
            .on_disabled_hover_text(crate::private::DECLINE_EDIT);
        if let Some(typed) = ui::Draft::follow(&mut self.doc_now.desc_edit, &resp, id, &text) {
            let text = typed.trim().to_string();
            if text != saved {
                self.session.name_step("Description", icon::NOTE);
                self.commit_edit(Transaction(vec![Operation::SetDescription {
                    of: mastik_core::Described::Node(id),
                    text,
                }]));
            }
        }
    }

    /// A main's or a set's documentation link, one line under its description:
    /// the host while unfocused, the whole address while typed in, committed on
    /// `Enter` or defocus. An address `web_link` refuses stays in the field, ringed,
    /// with the reason under it, until it is fixed or `Escape` restores the stored
    /// one. A variant without a link of its own hints its set's.
    pub(super) fn link_field(&mut self, ui: &mut egui::Ui, id: NodeId) {
        let doc = &self.session.doc;
        let Some(saved) = doc.get(id).map(|n| n.doc_link().to_string()) else {
            return;
        };
        let inherited = doc_link_of(doc, id).to_string();
        let edit = ui::Draft::live(&mut self.doc_now.link_edit, ui.ctx(), id).cloned();
        let refused = edit.as_ref().and_then(|e| e.refused);
        let private = crate::private::on();
        let field_id = ui.scope_id().with(("doc-link", id));
        let focused = ui.ctx().memory(|m| m.has_focus(field_id));
        let mut text = match &edit {
            Some(e) => e.text.clone(),
            None if focused => saved.clone(),
            None => mastik_core::node::link_host(&saved).to_string(),
        };
        let hint = match (private, saved.is_empty() && !inherited.is_empty()) {
            (true, _) => "Link hidden in private mode".to_string(),
            (false, true) => mastik_core::node::link_host(&inherited).to_string(),
            (false, false) => "Add a link".to_string(),
        };
        if private {
            text.clear();
        }
        ui.add_space(DESC_GAP);
        // The open button sits inside the field's right inset, so the field is as
        // wide with it as without.
        let open = !inherited.is_empty() && edit.is_none() && !focused;
        let open_tip = match private {
            true => "Open documentation".to_string(),
            false => format!(
                "Open documentation: {}",
                mastik_core::node::link_host(&inherited)
            ),
        };
        let field = ui::GlyphField {
            refused: refused.is_some(),
            id: Some(field_id),
            locked: private,
            button: open.then_some((icon::ARROW_SQUARE_OUT, open_tip.as_str())),
            ..ui::GlyphField::new(icon::GLOBE, &hint)
        };
        let size = egui::vec2(ui.available_width(), ui::CONTROL_H);
        let (resp, opened) = ui::text_field_glyph(ui, size, &mut text, field);
        if opened {
            open_doc_link(ui.ctx(), &inherited);
        }
        if resp.gained_focus() && edit.is_none() {
            // The host was drawn this frame; the whole address from the next.
            self.doc_now.link_edit = Some(ui::Draft::new(ui.ctx(), id, saved.clone()));
        }
        if let Some(typed) = ui::Draft::follow(&mut self.doc_now.link_edit, &resp, id, &text) {
            match mastik_core::node::web_link(&typed) {
                Ok(url) if url == saved => {}
                Ok(url) => {
                    self.session.name_step("Link", icon::GLOBE);
                    self.commit_edit(Transaction(vec![Operation::SetDocLink { id, url }]));
                }
                Err(why) => {
                    self.doc_now.link_edit = Some(ui::Draft::new(ui.ctx(), id, typed).refuse(why));
                }
            }
        }
        if let Some(why) = self
            .doc_now
            .link_edit
            .as_ref()
            .filter(|e| e.key == id)
            .and_then(|e| e.refused)
        {
            ui::field_refusal(ui, &why.to_string());
        }
    }

    /// What a click on either part of the components inspector asked for, done.
    fn component_act(&mut self, act: Option<Act>) {
        match act {
            None => {}
            Some(Act::ResetProperties) => {
                let doc = &self.session.doc;
                let roots: Vec<NodeId> =
                    mastik_core::build::outermost(doc, self.session.selection.ids())
                        .into_iter()
                        .filter(|id| component::instance_root(doc, *id) == Some(*id))
                        .collect();
                // Shown rows included.
                let ops: Vec<Operation> = roots
                    .iter()
                    .flat_map(|r| mastik_core::variant::reset_all_properties(doc, *r))
                    .collect();
                if !ops.is_empty() {
                    self.commit_reset(Transaction(ops));
                }
            }
            // *Reset fields* leaves the properties alone: their fields are
            // counted, and reset, as properties.
            Some(Act::Reset(Kind::Fields)) => {
                if let Some(tx) = self.reset_tx(Kind::Fields) {
                    let doc = &self.session.doc;
                    use mastik_core::variant::PropKind;
                    // The roots `reset_tx` scoped (the outermost selected), not every
                    // layer's nearest instance, or a nested copy filters out the
                    // very reset the row counted.
                    let bound: std::collections::HashSet<(NodeId, PropKind)> =
                        mastik_core::build::outermost(doc, self.session.selection.ids())
                            .into_iter()
                            .filter_map(|id| component::instance_root(doc, id))
                            .flat_map(|r| mastik_core::variant::property_fields(doc, r))
                            .collect();
                    let kept: Vec<Operation> =
                        tx.0.into_iter()
                            .filter(|op| match op {
                                Operation::SetVisible { id, .. } => {
                                    !bound.contains(&(*id, PropKind::Boolean))
                                }
                                Operation::SetText { id, .. } => {
                                    !bound.contains(&(*id, PropKind::Text))
                                }
                                Operation::SetSwap { id, .. } => {
                                    !bound.contains(&(*id, PropKind::Swap))
                                }
                                _ => true,
                            })
                            .collect();
                    if kept.is_empty() {
                        // Every difference was a property's, which *Reset fields*
                        // leaves alone: said, not a click that does nothing.
                        self.session.info("Only component properties differ here");
                    } else {
                        self.commit_reset(Transaction(kept));
                    }
                }
            }
            Some(Act::Select(ids)) => self.session.selection.set(ids),
            Some(Act::GoToMain(main)) => self.select_main(main),
            Some(Act::GoToSource) => self.go_to_main(),
            // Through `commit_reset`, which restyles a live text session too.
            // *Detach* below changes no pixel and commits as its verb does.
            Some(Act::Reset(kind)) => {
                if let Some(tx) = self.reset_tx(kind) {
                    self.commit_reset(tx);
                }
            }
            Some(Act::Push(kind)) => self.push_selection(kind),
            Some(Act::PushLayer(layer)) => self.push_local_layer(layer),
            Some(Act::Detach) => self.detach_instances(),
            Some(Act::SelectAllInstances) => self.select_all_instances(),
            Some(Act::DuplicateAsComponent) => self.duplicate_as_component(),
            Some(Act::GoToKitMain) => self.go_to_kit_main(),
            Some(Act::AcceptKitUpdate(kit)) => {
                // The instance's own kit, not every kit waiting: the row is on
                // one instance's card.
                for w in self.kits_waiting(false) {
                    if w.kit.id == kit {
                        self.kit_shelf.ask(&w.kit);
                    }
                }
                self.accept_kit_updates(Some(&kit));
            }
            Some(Act::MakeLocal(top)) => self.modals.making_local = Some(top),
        }
    }
}
