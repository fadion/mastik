//! Reads of the model in the short forms its setters take, for the snapshot
//! and a script's properties.

use super::*;

/// `v`, a read of the model such as a variable's cells or a style's value, in
/// the short forms the writes take, as [`tree`] writes a layer.
pub fn shorten(v: &mut Value) {
    loose::tighten("", v);
}

/// A frame's layout grids as `set_layout_grids` takes them, in the short forms.
pub fn grids_value(grids: &[Keyed<crate::container::grid::LayoutGrid>]) -> Value {
    let mut v = serde_json::to_value(grids.iter().map(|k| &k.value).collect::<Vec<_>>())
        .unwrap_or_default();
    loose::tighten("grids", &mut v);
    v
}

/// The ruler guides `owner` holds as `set_guides` takes them, each with its id,
/// colours as hex; empty for none.
pub fn guides_value(doc: &Document, owner: NodeId) -> Vec<Value> {
    doc.guides()
        .iter()
        .filter(|g| g.owner == owner)
        .map(|g| {
            let mut v = serde_json::to_value(GuideIn::of(g)).unwrap_or_default();
            loose::tighten("", &mut v);
            v
        })
        .collect()
}

/// A layer's reactions as `set_reactions` takes them, each with its id: a
/// transition's fields left out where they are `base`'s, the page's default that
/// `set_reactions` fills back in, and colours as hex. A smart animate whose kind
/// is written keeps its side unless it has none, since one named without a side
/// takes none (`transition_in`).
pub fn reactions_value(
    doc: &Document,
    reactions: &[Keyed<crate::prototype::Reaction>],
    base: &crate::prototype::Transition,
) -> Value {
    reactions_json(doc, reactions, Some(base))
}

/// [`reactions_value`], each transition written whole when `base` is `None`.
pub(super) fn reactions_json(
    doc: &Document,
    reactions: &[Keyed<crate::prototype::Reaction>],
    base: Option<&crate::prototype::Transition>,
) -> Value {
    fn tighten(v: &mut Value, base: &Map<String, Value>) {
        match v {
            Value::Object(map) => {
                if let Some(Value::Object(t)) = map.get_mut("transition") {
                    // A smart animate written by kind keeps a side it has.
                    let sided = t.get("kind").and_then(Value::as_str) == Some("SmartAnimate")
                        && base.get("kind") != t.get("kind")
                        && t.get("direction").and_then(Value::as_str) != Some("None");
                    t.retain(|k, field| (sided && k == "direction") || base.get(k) != Some(field));
                    if t.is_empty() {
                        map.remove("transition");
                    }
                }
                map.values_mut().for_each(|c| tighten(c, base));
            }
            Value::Array(items) => items.iter_mut().for_each(|c| tighten(c, base)),
            _ => {}
        }
    }
    let mut named = reactions.to_vec();
    for r in &mut named {
        exprs_shown(doc, &mut r.value.actions);
    }
    let mut v = serde_json::to_value(named).unwrap_or_default();
    if let Some(Value::Object(base)) = base.map(|b| serde_json::to_value(b).unwrap_or_default()) {
        tighten(&mut v, &base);
    }
    loose::tighten("", &mut v);
    v
}

/// A prototype value with no transitions of its own to leave out (a layer's or a
/// page's play settings, a page's flows) as its setter takes it, colours as hex.
pub fn play_value<T: serde::Serialize>(value: &T) -> Value {
    let mut v = serde_json::to_value(value).unwrap_or_default();
    loose::tighten("", &mut v);
    v
}
