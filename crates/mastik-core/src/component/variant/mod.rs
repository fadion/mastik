//! Variants and component properties (§5.3d build step 7, §15 D982).
//!
//! **A variant is a main.** A *component set* is a frame carrying
//! [`crate::Node::set`] — its variant properties, each a name and an ordered list
//! of values — and every main directly inside it is a variant, carrying
//! [`crate::Node::variant`]: one value per property, in the set's order. Nothing
//! else about a variant is new: an instance of one is an instance of a main,
//! linked, propagated and reset exactly as §5.3d says, which is the whole reason
//! the set is a frame around mains rather than a main of its own.
//!
//! **A variant's name is derived** — its values joined by `", "` — and kept so by
//! [`settle()`], the commit-time pass, so a rename of a value renames every variant
//! holding it, and through the compare rule every instance that still carries the
//! variant's name (an instance's name is copied verbatim — §5.3d's rule under §15
//! D979 (e), held by the maintainer, §15 D982).
//!
//! **A component property is a view over fields** (the session's): a boolean is
//! the visibility of the layers it is bound to, a text property their content.
//! Nothing stores a property's value on an instance — the value *is* the bound
//! field of the instance's counterpart, an overridden property is a bound field
//! that differs from its source, and resetting one is resetting that field. So
//! a variant switch carries properties with every other override, and undo, the
//! preview and propagation need nothing new. The properties live on the
//! **owner**: the set for a variant, the main itself otherwise.

use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::item::{ItemId, Keyed};
use crate::node::{Node, NodeKind};
use crate::op::{Operation, Transaction};
use rustc_hash::{FxHashMap, FxHashSet};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

mod edit;
mod property;
mod settle;
mod switch;

pub use edit::*;
pub use property::*;
pub use settle::*;
pub use switch::*;

/// A component set's variant properties: each a name and the ordered values a
/// variant may take for it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantSet {
    pub props: Vec<VariantProp>,
}

/// One variant property — `Size`, with `Small` and `Large`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VariantProp {
    pub name: String,
    pub values: Vec<String>,
    /// The values tied to a browser state, by name; a property with any tie is
    /// its set's **interaction state**. Rest is not stored — it is the default
    /// variant's value — and a value tied to none stays a plain prop value. At
    /// most one property of a set holds ties, and each state is tied at most once.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub states: BTreeMap<String, Interaction>,
}

impl VariantProp {
    /// A property of `values` with no value tied to a state.
    pub fn new(name: impl Into<String>, values: Vec<String>) -> Self {
        Self {
            name: name.into(),
            values,
            states: BTreeMap::new(),
        }
    }

    /// The state value `value` is tied to.
    pub fn state_of(&self, value: &str) -> Option<Interaction> {
        self.states.get(value).copied()
    }

    /// Whether this is its set's interaction state: a value is tied.
    pub fn is_interaction(&self) -> bool {
        !self.states.is_empty()
    }
}

/// A browser state a value of the interaction-state property stands for, in the
/// order a stylesheet stacks them: a later one wins where two change the same
/// declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Interaction {
    Hover,
    FocusVisible,
    Active,
    Disabled,
}

impl Interaction {
    pub const ALL: [Interaction; 4] = [
        Interaction::Hover,
        Interaction::FocusVisible,
        Interaction::Active,
        Interaction::Disabled,
    ];

    /// The app's word for it.
    pub fn label(self) -> &'static str {
        match self {
            Interaction::Hover => "Hover",
            Interaction::FocusVisible => "Focus",
            Interaction::Active => "Pressed",
            Interaction::Disabled => "Disabled",
        }
    }

    /// The pseudo-class a stylesheet writes it as.
    pub fn selector(self) -> &'static str {
        match self {
            Interaction::Hover => ":hover",
            Interaction::FocusVisible => ":focus-visible",
            Interaction::Active => ":active",
            Interaction::Disabled => ":disabled",
        }
    }

    /// The state a value's name suggests: *hover*, *pressed* or *active*,
    /// *focus*, *disabled*, as a word of it, without case.
    pub fn guess(value: &str) -> Option<Interaction> {
        let lower = value.to_lowercase();
        let words: Vec<&str> = lower
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty())
            .collect();
        let has = |w: &[&str]| words.iter().any(|x| w.contains(x));
        if has(&["hover", "hovered"]) {
            Some(Interaction::Hover)
        } else if has(&["pressed", "active", "press"]) {
            Some(Interaction::Active)
        } else if has(&["focus", "focused", "focusvisible"]) {
            Some(Interaction::FocusVisible)
        } else if has(&["disabled", "inactive"]) {
            Some(Interaction::Disabled)
        } else {
            None
        }
    }
}

/// What a code export writes the root of a set with an interaction state as:
/// its roots' element (`crate::element`) read as one of three.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RootElement {
    /// A `<button type="button">`, the one with `:disabled`.
    #[default]
    Button,
    /// An `<a>`, taking `href` from the props it is passed.
    Link,
    /// A `div` with `tabindex="0"`, for a card or a row: any root that is
    /// neither, Automatic included.
    Plain,
}

impl RootElement {
    pub const ALL: [RootElement; 3] = [RootElement::Button, RootElement::Link, RootElement::Plain];

    /// The roots' element this stands for; Plain is Automatic.
    pub fn element(self) -> Option<crate::element::HtmlElement> {
        match self {
            RootElement::Button => Some(crate::element::HtmlElement::Button),
            RootElement::Link => Some(crate::element::HtmlElement::Link),
            RootElement::Plain => None,
        }
    }

    /// What a root holding `element` is written as.
    pub fn of(element: Option<crate::element::HtmlElement>) -> Self {
        match element {
            Some(crate::element::HtmlElement::Button) => RootElement::Button,
            Some(crate::element::HtmlElement::Link) => RootElement::Link,
            _ => RootElement::Plain,
        }
    }

    /// The app's word for it.
    pub fn label(self) -> &'static str {
        match self {
            RootElement::Button => "Button",
            RootElement::Link => "Link",
            RootElement::Plain => "Plain",
        }
    }
}

impl VariantSet {
    /// The interaction-state property's place: the one holding ties.
    pub fn interaction(&self) -> Option<usize> {
        self.props.iter().position(VariantProp::is_interaction)
    }
}

/// What a component property drives on the layers bound to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum PropKind {
    /// Their visibility.
    Boolean,
    /// Their text content (text layers only).
    Text,
    /// The main they show — an **instance swap** (§15 D983), bound to nested
    /// instances inside the main; on an instance, the copies of those swap.
    Swap,
    /// Not a value but a **showing** (§15 D988):
    /// the nested instances inside the main whose own properties an instance's
    /// card shows under a sub-heading of their own, without selecting them. At
    /// most one per owner, bound to every shown slot in every variant, and
    /// **nameless** — the card lists it as *Shown from nested*, never by a name,
    /// so the naming rules pass it by.
    Nested,
    /// The picture of their first visible image fill (layers with one only);
    /// its fit and crop stay each layer's own.
    Image,
}

/// A component property: a name, a kind, and the layers inside the owner it is
/// bound to. Its default is not stored — it is the main's own value of the bound
/// field, which is what an instance compares against anyway.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    pub kind: PropKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "wire_ids")]
    pub bound: Vec<NodeId>,
    /// A swap property's **filter** (§15 D983 (5)): the picker offers the mains
    /// whose name starts with it, compared without case, every main when it is
    /// empty. It scopes what is offered, never what is valid — a swap made before
    /// the filter changed stands. Empty, and unwritten, on the other kinds.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub filter: String,
    /// A swap property's **preferred mains**: offered first in the picker, in
    /// this order and past the filter (`swap::preferred`). An id that is no longer
    /// a main the slot can show is passed over, not removed. Empty, and unwritten,
    /// on the other kinds.
    #[serde(default, skip_serializing_if = "Vec::is_empty", with = "wire_ids")]
    pub preferred: Vec<NodeId>,
}

/// Node ids in a saved property, written as wire strings like every other id in
/// the format.
mod wire_ids {
    use crate::id::NodeId;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(ids: &[NodeId], s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(ids.iter().map(|id| id.to_wire()))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<NodeId>, D::Error> {
        let raw: Vec<String> = Vec::deserialize(d)?;
        raw.iter()
            .map(|s| {
                NodeId::from_wire(s)
                    .ok_or_else(|| serde::de::Error::custom(format!("bad node id {s:?}")))
            })
            .collect()
    }
}

/// The name a variant with `values` carries: its values, joined.
pub fn derived_name(values: &[String]) -> String {
    values.join(", ")
}

/// Whether `id` is a component set.
pub fn is_set(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| n.set.is_some())
}

/// The set `id` is a variant of: its parent, when `id` is a main and the parent a
/// set.
pub fn set_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let n = doc.get(id)?;
    let p = doc.get(n.parent?)?;
    (n.component && p.set.is_some()).then_some(p.id)
}

/// The variants of `set` — its main children, in z-order.
pub fn variants(doc: &Document, set: NodeId) -> Vec<NodeId> {
    doc.get(set)
        .map(|s| {
            s.children
                .iter()
                .copied()
                .filter(|c| doc.get(*c).is_some_and(|c| c.component))
                .collect()
        })
        .unwrap_or_default()
}

/// The variant of `set` whose values are `values`, the first in z-order when
/// several clash.
pub fn find_variant(doc: &Document, set: NodeId, values: &[String]) -> Option<NodeId> {
    variants(doc, set)
        .into_iter()
        .find(|v| doc.get(*v).is_some_and(|v| v.variant == values))
}

/// The variants of `set` that share their values with another — the clash the
/// tab and the card warn about. Empty for a set with none.
pub fn clashes(doc: &Document, set: NodeId) -> Vec<NodeId> {
    let vs = variants(doc, set);
    let mut seen: FxHashMap<&[String], usize> = FxHashMap::default();
    for v in &vs {
        *seen
            .entry(&doc.get(*v).expect("a variant").variant)
            .or_default() += 1;
    }
    vs.iter()
        .copied()
        .filter(|v| seen[doc.get(*v).expect("a variant").variant.as_slice()] > 1)
        .collect()
}

/// Where a component's properties live: the set, for a variant; the main itself
/// otherwise. `None` for a node that is neither a main nor a set.
pub fn owner_of_main(doc: &Document, main: NodeId) -> Option<NodeId> {
    let n = doc.get(main)?;
    if n.set.is_some() {
        return Some(main);
    }
    if !n.component {
        return None;
    }
    Some(set_of(doc, main).unwrap_or(main))
}

/// The owner whose properties a layer **inside** a main may be bound to — the
/// nearest main strictly above it, or that main's set. `None` outside every main
/// and for a main's own root.
pub fn owner_above(doc: &Document, id: NodeId) -> Option<NodeId> {
    let parent = doc.get(id)?.parent?;
    owner_of_main(doc, crate::component::main_at_or_above(doc, parent)?)
}

// ── The rules (`component::check` calls this) ─────────────────────────────────

/// Which variant or property rule a document broke. Carried inside
/// `component::LinkRule::Variant`, so `OpError::BadLink` and the loader say it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariantRule {
    /// `set` on a node that is not a frame, or on a main, a linked node, or one
    /// inside a main, an instance or another set.
    SetKind,
    /// A set's property names, or one property's values, are empty or repeat; or a
    /// property has no values.
    SetNames,
    /// A main inside a set whose values do not fit it, or `variant` on a node
    /// that is not a main inside a set.
    Values,
    /// Properties on a node that is neither a main nor a set, or on a variant
    /// (whose properties are its set's).
    PropertyOwner,
    /// A property's name is empty or repeats among the owner's properties, or
    /// names one of a set's variant properties.
    PropertyName,
    /// A bound layer is missing, is not strictly inside a main of the owner, is
    /// not text for a text property, or is bound twice for the same field.
    Binding,
    /// Two properties of a set are the interaction state, or one ties a name that
    /// is not its value, or a state to two values.
    States,
}

impl std::fmt::Display for VariantRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::SetKind => "is a component set but not a frame on its own",
            Self::SetNames => "has a variant property or value that is empty or repeats",
            Self::Values => "has variant values that do not fit its set",
            Self::PropertyOwner => "has component properties but is not a main or a set",
            Self::PropertyName => "has a component property whose name is empty or repeats",
            Self::Binding => "binds a component property to a layer it cannot drive",
            Self::States => "ties its interaction states to values it does not hold",
        })
    }
}

/// Check the variant and property rules over `nodes`.
///
/// Free when nothing is a set, a variant or a property's owner — one scan.
pub(crate) fn check(nodes: &FxHashMap<NodeId, Node>) -> Result<(), (NodeId, VariantRule)> {
    if !nodes
        .values()
        .any(|n| n.set.is_some() || !n.variant.is_empty() || !n.props.is_empty())
    {
        return Ok(());
    }
    let parent = |id: NodeId| nodes.get(&id).and_then(|n| n.parent);
    let ancestors = |id: NodeId| std::iter::successors(parent(id), move |p| parent(*p));
    for n in nodes.values() {
        if let Some(set) = &n.set {
            let nested = ancestors(n.id).any(|a| {
                nodes
                    .get(&a)
                    .is_some_and(|a| a.component || a.link.is_some() || a.set.is_some())
            });
            if !matches!(n.kind, NodeKind::Artboard { .. })
                || n.component
                || n.link.is_some()
                || nested
            {
                return Err((n.id, VariantRule::SetKind));
            }
            if !names_ok(set.props.iter().map(|p| p.name.as_str()))
                || set
                    .props
                    .iter()
                    .any(|p| p.values.is_empty() || !names_ok(p.values.iter().map(String::as_str)))
            {
                return Err((n.id, VariantRule::SetNames));
            }
            if !states_ok(set) {
                return Err((n.id, VariantRule::States));
            }
        }
        let in_set = n
            .parent
            .and_then(|p| nodes.get(&p))
            .and_then(|p| p.set.as_ref());
        match (n.component, in_set) {
            (true, Some(set)) => {
                let fits = n.variant.len() == set.props.len()
                    && n.variant
                        .iter()
                        .zip(&set.props)
                        .all(|(v, p)| p.values.contains(v));
                if !fits {
                    return Err((n.id, VariantRule::Values));
                }
            }
            _ if !n.variant.is_empty() => return Err((n.id, VariantRule::Values)),
            _ => {}
        }
        if !n.props.is_empty() {
            let owner = n.set.is_some() || (n.component && in_set.is_none());
            if !owner {
                return Err((n.id, VariantRule::PropertyOwner));
            }
            let reserved: Vec<&str> = n
                .set
                .iter()
                .flat_map(|s| s.props.iter().map(|p| p.name.as_str()))
                .collect();
            // The showing is nameless and one (`PropKind::Nested`).
            let named = || n.props.iter().filter(|p| p.kind != PropKind::Nested);
            if !names_ok(named().map(|p| p.name.as_str()))
                || named().any(|p| reserved.contains(&p.name.as_str()))
                || n.props
                    .iter()
                    .filter(|p| p.kind == PropKind::Nested)
                    .count()
                    > 1
            {
                return Err((n.id, VariantRule::PropertyName));
            }
            let mut fields: FxHashSet<(NodeId, PropKind)> = FxHashSet::default();
            for p in n.props.iter() {
                for b in &p.bound {
                    let ok = nodes.get(b).is_some_and(|bn| {
                        binding_fits(nodes, n.id, bn) && kind_fits(nodes, p.kind, bn)
                    });
                    if !ok || !fields.insert((*b, p.kind)) {
                        return Err((n.id, VariantRule::Binding));
                    }
                }
            }
        }
    }
    Ok(())
}

/// Whether at most one property holds ties, tying only its own values, each
/// state once.
fn states_ok(set: &VariantSet) -> bool {
    let marked: Vec<&VariantProp> = set.props.iter().filter(|p| p.is_interaction()).collect();
    let Some(p) = marked.first() else {
        return true;
    };
    let mut seen = FxHashSet::default();
    marked.len() == 1
        && p.states
            .iter()
            .all(|(v, s)| p.values.contains(v) && seen.insert(*s))
}

fn names_ok<'a>(names: impl Iterator<Item = &'a str>) -> bool {
    let mut seen: FxHashSet<&str> = FxHashSet::default();
    for n in names {
        if n.trim().is_empty() || !seen.insert(n) {
            return false;
        }
    }
    true
}

fn is_text(n: &Node) -> bool {
    matches!(n.kind, NodeKind::Text { .. })
}

/// Whether a property of `kind` can drive `bound`: a text property only a text
/// layer; a swap, and a showing, only a **nested instance** inside the main — a
/// layer linked straight to a main, whose copies in an instance are what swap
/// (§15 D983) and what an instance's card shows the properties of (§15 D988).
fn kind_fits(nodes: &FxHashMap<NodeId, Node>, kind: PropKind, bound: &Node) -> bool {
    match kind {
        PropKind::Boolean => true,
        PropKind::Text => is_text(bound),
        PropKind::Swap | PropKind::Nested => bound
            .link
            .and_then(|l| nodes.get(&l))
            .is_some_and(|l| l.component),
        PropKind::Image => bound.paint.image_fill().is_some(),
    }
}

/// The picture `n`'s first visible image fill shows, and that fill's place.
pub fn image_of(n: &Node) -> Option<(usize, &crate::ImageRef)> {
    let i = n.paint.image_fill()?;
    match n.paint.fills[i].brush.literal()? {
        crate::Brush::Image(b) => Some((i, &b.image)),
        _ => None,
    }
}

/// Whether `bound` may carry a property of `owner`: strictly inside the owner's
/// main — for a set, strictly inside one of its variants, never a variant's root.
fn binding_fits(nodes: &FxHashMap<NodeId, Node>, owner: NodeId, bound: &Node) -> bool {
    let mut at = bound.parent;
    while let Some(p) = at.and_then(|a| nodes.get(&a)) {
        if p.component {
            return p.id == owner
                || p.parent
                    .is_some_and(|pp| pp == owner && nodes[&owner].set.is_some());
        }
        at = p.parent;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(props: &[(&str, &[&str])]) -> VariantSet {
        VariantSet {
            props: props
                .iter()
                .map(|(n, vs)| {
                    VariantProp::new(n.to_string(), vs.iter().map(|v| v.to_string()).collect())
                })
                .collect(),
        }
    }

    fn combo(vs: &[&str]) -> Vec<String> {
        vs.iter().map(|v| v.to_string()).collect()
    }

    /// A new variant property's name skips one the set's component properties hold.
    /// flip: `next_property_name` reading the variant properties alone → fails at
    /// "Property 2".
    #[test]
    fn a_new_variant_property_skips_a_component_propertys_name() {
        let s = set(&[("Size", &["S"])]);
        let props = vec![Keyed::new(
            crate::IdSource::new(1).mint_item(),
            Property {
                name: "Property 1".into(),
                kind: PropKind::Boolean,
                bound: Vec::new(),
                filter: String::new(),
                preferred: Vec::new(),
            },
        )];
        assert_eq!(next_property_name(&s, &[]), "Property 1", "control");
        assert_eq!(next_property_name(&s, &props), "Property 2", "Property 2");
    }

    #[test]
    fn the_first_free_combination_turns_the_last_property_fastest() {
        let s = set(&[("Size", &["S", "L"]), ("State", &["Default", "Hover"])]);
        let mut taken = FxHashSet::default();
        assert_eq!(first_free(&s, &taken), combo(&["S", "Default"]));
        taken.insert(combo(&["S", "Default"]));
        assert_eq!(first_free(&s, &taken), combo(&["S", "Hover"]));
        taken.insert(combo(&["S", "Hover"]));
        assert_eq!(first_free(&s, &taken), combo(&["L", "Default"]));
        taken.insert(combo(&["L", "Default"]));
        taken.insert(combo(&["L", "Hover"]));
        // Every one taken: the first, which is a clash the card then shows.
        assert_eq!(first_free(&s, &taken), combo(&["S", "Default"]));
    }

    #[test]
    fn a_property_round_trips_its_bound_ids_as_wire_strings() {
        let p = Property {
            name: "Show icon".into(),
            kind: PropKind::Boolean,
            bound: vec![NodeId {
                actor: 0xab,
                seq: 7,
            }],
            filter: String::new(),
            preferred: Vec::new(),
        };
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"ab:7\""), "{json}");
        assert!(
            !json.contains("preferred"),
            "nor an empty preferred list: {json}"
        );
        assert!(
            !json.contains("filter"),
            "an empty filter is not written: {json}"
        );
        assert_eq!(serde_json::from_str::<Property>(&json).unwrap(), p);
    }
}
