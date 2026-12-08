//! A serde struct read as a JSON tree: the walk the component passes, the chart's
//! carried edit and its preset matching share. Each caller keeps its own policy;
//! the rules every one must agree on live here — a field's **absence** is a value
//! of its own (most structs skip a field at its default), and **an enum is never
//! mixed**: a changed variant is one value.

use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet};

/// Whether two objects are different variants of one enum — different single
/// upper-case keys (serde's external tagging), or different internal `"type"`
/// tags.
pub(crate) fn variant_changed(a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    let tagged = |m: &Map<String, Value>| {
        (m.len() == 1)
            .then(|| {
                m.keys()
                    .next()
                    .filter(|k| k.starts_with(|c: char| c.is_ascii_uppercase()))
            })
            .flatten()
            .cloned()
    };
    let external = match (tagged(a), tagged(b)) {
        (Some(x), Some(y)) => x != y,
        (Some(_), None) | (None, Some(_)) => true,
        (None, None) => false,
    };
    external || a.get("type").is_some_and(|t| b.get("type") != Some(t))
}

/// Every key any of `maps` holds, once, in order.
pub(crate) fn union_keys<'a>(maps: &[&'a Map<String, Value>]) -> BTreeSet<&'a String> {
    maps.iter().flat_map(|m| m.keys()).collect()
}

/// Every leaf value of `v` by its `/`-joined path from the root (`""` for a
/// leaf root).
pub(crate) fn leaf_paths(v: Value) -> BTreeMap<String, Value> {
    fn walk(at: String, v: Value, out: &mut BTreeMap<String, Value>) {
        match v {
            Value::Object(m) => {
                for (k, v) in m {
                    walk(format!("{at}/{k}"), v, out);
                }
            }
            v => {
                out.insert(at, v);
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(String::new(), v, &mut out);
    out
}

/// A patch's mark for a key `after` skips, which [`apply_patch`] removes so it
/// reads back at its default; a JSON null is a value of its own.
fn absent() -> Value {
    Value::Object(Map::from_iter([(
        "\u{0}unset".to_string(),
        Value::Bool(true),
    )]))
}

/// A patch's mark for an object taken whole, a changed enum variant, which
/// [`apply_patch`] writes over the target rather than into it.
const WHOLE: &str = "\u{0}whole";

/// What changed from `before` to `after`, as a patch [`apply_patch`] writes onto
/// another tree: objects key by key, a key `after` dropped marked absent, a
/// changed enum variant and anything else whole. `None` when nothing changed.
pub(crate) fn diff_patch(before: &Value, after: &Value) -> Option<Value> {
    match (before, after) {
        (Value::Object(b), Value::Object(a)) if variant_changed(b, a) => Some(Value::Object(
            Map::from_iter([(WHOLE.to_string(), after.clone())]),
        )),
        (Value::Object(b), Value::Object(a)) => {
            let mut patch = Map::new();
            for (k, av) in a {
                let d = match b.get(k) {
                    Some(bv) => diff_patch(bv, av),
                    None => Some(av.clone()),
                };
                if let Some(d) = d {
                    patch.insert(k.clone(), d);
                }
            }
            for k in b.keys().filter(|k| !a.contains_key(*k)) {
                patch.insert(k.clone(), absent());
            }
            (!patch.is_empty()).then_some(Value::Object(patch))
        }
        (b, a) => (b != a).then(|| a.clone()),
    }
}

/// `patch` from [`diff_patch`] written onto `into`.
pub(crate) fn apply_patch(into: &mut Value, patch: &Value) {
    if let Value::Object(p) = patch
        && let Some(whole) = p.get(WHOLE)
    {
        *into = whole.clone();
        return;
    }
    match (into, patch) {
        (Value::Object(into), Value::Object(patch)) => {
            for (k, v) in patch {
                if *v == absent() {
                    into.remove(k);
                } else {
                    apply_patch(into.entry(k.clone()).or_insert(Value::Null), v);
                }
            }
        }
        (into, patch) => *into = patch.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A patch carries a changed internal-tag variant whole: none of the target's
    /// old variant's fields survive into the new one.
    /// flip: `diff_patch` without its changed-variant arm → fails at "taken whole".
    #[test]
    fn a_changed_variant_is_carried_whole() {
        let before = json!({ "fill": { "type": "a", "x": 1 } });
        let after = json!({ "fill": { "type": "b", "y": 2 } });
        let mut onto = json!({ "fill": { "type": "a", "x": 5, "z": 3 }, "w": 1 });
        apply_patch(&mut onto, &diff_patch(&before, &after).unwrap());
        assert_eq!(
            onto,
            json!({ "fill": { "type": "b", "y": 2 }, "w": 1 }),
            "taken whole"
        );
    }

    /// A same-variant edit changes only what changed, and a dropped key goes.
    #[test]
    fn a_same_variant_edit_keeps_the_targets_other_fields() {
        let before = json!({ "type": "a", "x": 1, "gone": true });
        let after = json!({ "type": "a", "x": 2 });
        let mut onto = json!({ "type": "a", "x": 5, "z": 3, "gone": true });
        apply_patch(&mut onto, &diff_patch(&before, &after).unwrap());
        assert_eq!(onto, json!({ "type": "a", "x": 2, "z": 3 }));
    }
}
