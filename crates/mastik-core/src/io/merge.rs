//! Three-way merge of a document, for `mastik merge` and git's merge driver.
//!
//! The merge reads the three saved forms (each migrated to the current schema) as
//! JSON and merges them value by value:
//!
//! - A value one side changed takes that side; both sides changed alike, either.
//! - An object merges key by key. An object of one key whose key differs between
//!   the sides (an enum's variant, a layer's kind) is one value, and so are the
//!   keys `coupled` names: a text's content with its spans, a path's outline
//!   with its radii.
//! - A list of records that carry an `id` (layers, pages, guides, styles,
//!   variables, fills, effects) merges record by record, matched by id, in the
//!   order [`merge_order`] gives. A list of ids under a key `ORDERED_SETS`
//!   names (a layer's children) merges as an ordered set. Any other list of
//!   strings that kept its length (a variant's values) merges place by place.
//!   Any other list is one value.
//! - A record one side removed and the other left alone is removed; one removed
//!   by one side and changed by the other is kept, as a conflict. An image
//!   record the merged document still uses is kept whichever side removed it.
//!
//! Where both sides changed one value differently, ours wins and the place is
//! reported. What a commit derives — a new copy's following fields, a styled
//! layer's look, a chart's parts — is derived again over the merged value
//! ([`rederive`]). The result must load as a document; if it does not — a layer moved
//! to two different parents, say — the merge keeps ours whole and says so. An
//! empty base (git's, for a file both branches added) merges two ways: what one
//! side alone holds arrives, and every value the sides hold differently is a
//! conflict.

use crate::io::{self, IoError};
use rustc_hash::{FxHashMap, FxHashSet};
use serde_json::{Map, Value};
use std::collections::HashSet;
use std::hash::Hash;

/// The keys whose list of strings is an ordered set of ids rather than a list
/// of values by position.
const ORDERED_SETS: [&str; 4] = ["children", "bound", "preferred", "values"];

/// A merged document and every place both sides changed differently.
#[derive(Debug, Clone, PartialEq)]
pub struct Merged {
    /// The merged document's saved bytes, canonical as `io::save` writes them.
    pub bytes: Vec<u8>,
    /// One line per conflict, ours kept at each. Empty for a clean merge.
    pub conflicts: Vec<String>,
}

/// Merge `ours` and `theirs`, both edited from `base`.
///
/// Errs only when one of the three cannot be read at all. A merge whose result
/// does not load comes back as `ours` with a conflict saying why.
pub fn merge(base: &[u8], ours: &[u8], theirs: &[u8]) -> Result<Merged, IoError> {
    let read = |bytes: &[u8]| -> Result<Value, IoError> {
        io::migrate::migrate(serde_json::from_slice(bytes)?)
    };
    let o = if base.iter().all(u8::is_ascii_whitespace) {
        None
    } else {
        Some(read(base)?)
    };
    let (a, b) = (read(ours)?, read(theirs)?);
    let mut conflicts = Vec::new();
    let mut merged = merge3(o.as_ref(), Some(&a), Some(&b), "", &mut conflicts)
        .expect("a document's root is in ours and theirs");
    keep_used_images(&mut merged, [Some(&a), Some(&b), o.as_ref()]);
    let canonical = |value: Value| -> Result<Vec<u8>, IoError> {
        let doc = io::load(&serde_json::to_vec(&value)?)?;
        io::save(&doc)
    };
    let sides = (
        o.as_ref()
            .map(|o| {
                serde_json::to_vec(o)
                    .map_err(IoError::from)
                    .and_then(|b| io::load(&b))
            })
            .transpose(),
        io::load(&serde_json::to_vec(&a)?),
        io::load(&serde_json::to_vec(&b)?),
    );
    let rederived = |value: Value| -> Result<Vec<u8>, IoError> {
        let mut doc = io::load(&serde_json::to_vec(&value)?)?;
        if let (Ok(base), Ok(ours), Ok(theirs)) = (&sides.0, &sides.1, &sides.2) {
            rederive(&mut doc, base.as_ref(), [ours, theirs]);
        }
        io::save(&doc)
    };
    match rederived(merged) {
        Ok(bytes) => Ok(Merged { bytes, conflicts }),
        Err(e) => {
            let mut conflicts = conflicts;
            conflicts.push(format!(
                "the merged document does not hold together ({e}), so ours is kept whole"
            ));
            Ok(Merged {
                bytes: canonical(a)?,
                conflicts,
            })
        }
    }
}

/// Write again, on the merged `doc`, the values a commit derives that the merge
/// took from two sides' commits, neither of which derived them together:
///
/// - **A copy one side added** follows its source wherever it followed it on
///   that side: a field it did not override there takes the source's merged
///   value, so a main edited on the other side reaches it rather than reading
///   as an override of the old value. Rounds, so a copy of such a copy follows.
/// - **A styled layer** takes its style's merged value (`style::settle`).
/// - **A chart** changed on both sides is marked stale, so `chart::settle`
///   makes its parts again from the merged description when it is next resolved.
fn rederive(
    doc: &mut crate::Document,
    base: Option<&crate::Document>,
    sides: [&crate::Document; 2],
) {
    use crate::component::reset;
    use crate::op::{Operation, Transaction};
    let added: Vec<(crate::NodeId, &crate::Document)> = {
        let mut ids: Vec<crate::NodeId> = doc.node_map().keys().copied().collect();
        ids.sort();
        ids.into_iter()
            .filter(|id| !base.is_some_and(|b| b.contains(*id)))
            .filter_map(|id| match sides.map(|s| s.contains(id)) {
                [true, false] => Some((id, sides[0])),
                [false, true] => Some((id, sides[1])),
                _ => None,
            })
            .collect()
    };
    for _ in 0..crate::resolve::MAX_SETTLE_ROUNDS {
        let mut ops = Vec::new();
        for (id, side) in &added {
            let own: FxHashSet<_> = reset::overrides(side, *id)
                .iter()
                .filter_map(|o| reset::field_key(&o.reset))
                .collect();
            ops.extend(
                reset::overrides(doc, *id)
                    .into_iter()
                    .map(|o| o.reset)
                    .filter(|op| reset::field_key(op).is_some_and(|k| !own.contains(&k))),
            );
        }
        if ops.is_empty() || doc.apply(&Transaction(ops)).is_err() {
            break;
        }
    }
    let every_style = Transaction(
        doc.styles()
            .iter()
            .map(|s| Operation::SetStyleValue {
                id: s.id,
                value: s.value.clone(),
            })
            .collect(),
    );
    let restyle = crate::style::settle(doc, &every_style, 0);
    if !restyle.is_empty() {
        let _ = doc.apply(&Transaction(restyle));
    }
    let changed = |side: &crate::Document, id: crate::NodeId| {
        side.get(id).and_then(|n| n.chart()) != base.and_then(|b| b.get(id)).and_then(|n| n.chart())
    };
    let mut stale: Vec<(crate::NodeId, Operation)> = doc
        .node_map()
        .values()
        .filter_map(|n| {
            let c = n.chart()?;
            let both = c.generated.is_some() && sides.iter().all(|s| changed(s, n.id));
            both.then(|| {
                let op = Operation::SetChartParts {
                    id: n.id,
                    parts: c.parts.clone(),
                    at: None,
                    ground: c.grounded,
                };
                (n.id, op)
            })
        })
        .collect();
    stale.sort_by_key(|(id, _)| *id);
    if !stale.is_empty() {
        let _ = doc.apply(&Transaction(stale.into_iter().map(|(_, op)| op).collect()));
    }
}

/// The merge of one value present (or not) in each of the three. `None` is
/// absent: a key not there, or a record removed.
fn merge3(
    o: Option<&Value>,
    a: Option<&Value>,
    b: Option<&Value>,
    path: &str,
    conflicts: &mut Vec<String>,
) -> Option<Value> {
    if a == b {
        return a.cloned();
    }
    if a == o {
        return b.cloned();
    }
    if b == o {
        return a.cloned();
    }
    // Both changed it, differently.
    match (o, a, b) {
        (_, Some(Value::Object(am)), Some(Value::Object(bm))) if !variant_differs(o, am, bm) => {
            let om = o.and_then(Value::as_object);
            let mut keys: Vec<&String> = am.keys().collect();
            for k in bm.keys() {
                if !am.contains_key(k) {
                    keys.push(k);
                }
            }
            let group = coupled(path);
            fn members<'m>(
                group: &[&str],
                m: Option<&'m Map<String, Value>>,
            ) -> Vec<Option<&'m Value>> {
                group.iter().map(|k| m.and_then(|m| m.get(*k))).collect()
            }
            let (go, ga, gb) = (
                members(group, om),
                members(group, Some(am)),
                members(group, Some(bm)),
            );
            // Both sides changed the group, differently: ours' members whole.
            let whole = !group.is_empty() && ga != go && gb != go && ga != gb;
            if whole {
                conflicts.push(conflict_line(&format!("{path}.{}", group.join("+"))));
            }
            let mut out = Map::new();
            for k in keys {
                if whole && group.contains(&k.as_str()) {
                    if let Some(v) = am.get(k) {
                        out.insert(k.clone(), v.clone());
                    }
                    continue;
                }
                let here = format!("{path}.{k}");
                let v = merge3(
                    om.and_then(|m| m.get(k)),
                    am.get(k),
                    bm.get(k),
                    &here,
                    conflicts,
                );
                if let Some(v) = v {
                    out.insert(k.clone(), v);
                }
            }
            Some(Value::Object(out))
        }
        (_, Some(Value::Array(aa)), Some(Value::Array(ba))) => {
            let oa: &[Value] = o.and_then(Value::as_array).map_or(&[], Vec::as_slice);
            let key = path.rsplit('.').next().unwrap_or_default();
            let strings = |l: &[Value]| l.iter().all(Value::is_string);
            if [oa, aa, ba].iter().all(|l| keyed(l)) {
                Some(Value::Array(merge_records(oa, aa, ba, path, conflicts)))
            } else if ORDERED_SETS.contains(&key)
                && [oa, aa, ba].iter().all(|l| distinct_strings(l))
            {
                let ids = |l: &[Value]| -> Vec<String> {
                    l.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                };
                let (order, clash) = merge_order(&ids(oa), &ids(aa), &ids(ba));
                if clash {
                    conflicts.push(order_conflict_line(path));
                }
                Some(Value::Array(order.into_iter().map(Value::String).collect()))
            } else if [oa, aa, ba]
                .iter()
                .all(|l| strings(l) && l.len() == aa.len())
            {
                // Values by position — a variant's, one per property of its set.
                let merged = (0..aa.len()).filter_map(|i| {
                    merge3(
                        oa.get(i),
                        aa.get(i),
                        ba.get(i),
                        &format!("{path}[{i}]"),
                        conflicts,
                    )
                });
                Some(Value::Array(merged.collect()))
            } else {
                conflicts.push(conflict_line(path));
                a.cloned()
            }
        }
        // Removed by one side and changed by the other: kept, as the change.
        (Some(_), None, Some(_)) => {
            conflicts.push(format!(
                "{}: removed by ours, changed by theirs",
                label(path)
            ));
            b.cloned()
        }
        (Some(_), Some(_), None) => {
            conflicts.push(format!(
                "{}: changed by ours, removed by theirs",
                label(path)
            ));
            a.cloned()
        }
        _ => {
            conflicts.push(conflict_line(path));
            a.cloned()
        }
    }
}

/// Whether `a` and `b` are one-key objects naming different variants, or either
/// names a different variant from `o`'s: an enum switched variant, one value
/// whole. A PascalCase key is a variant's tag. A lowercase key may be a
/// lowercase-tagged enum (a variable's cell, a list's rows) or a struct with
/// every other field at its skipped default: it counts as a variant when the
/// sides name different keys and the base is one-key too or not an object (a
/// unit variant's string), since merged by key such an enum would hold two
/// variants and not load. An absent base or `{}` may be a struct skipped at its
/// defaults, and merges by key.
fn variant_differs(o: Option<&Value>, a: &Map<String, Value>, b: &Map<String, Value>) -> bool {
    let tag = |m: &Map<String, Value>| (m.len() == 1).then(|| m.keys().next().cloned()).flatten();
    let pascal = |k: &String| k.starts_with(|c: char| c.is_ascii_uppercase());
    let (ta, tb) = (tag(a), tag(b));
    let to = o.and_then(Value::as_object).and_then(tag);
    let one_value = o.is_some_and(|o| o.as_object().is_none_or(|m| m.len() == 1));
    match (ta, tb) {
        (Some(x), Some(y)) if pascal(&x) && pascal(&y) => x != y || to.is_some_and(|t| t != x),
        (Some(x), Some(y)) => x != y && one_value,
        _ => false,
    }
}

/// The keys of the object at `path` that are one value: a text's content with
/// the byte ranges its spans style, a path's outline with the radii indexed by
/// its anchors. Merged apart, one side's ranges land on the other's characters.
fn coupled(path: &str) -> &'static [&'static str] {
    if path.ends_with(".kind.Text") {
        &["content", "spans", "para_spans"]
    } else if path.ends_with(".kind.Path") {
        &["path", "corner_radii"]
    } else {
        &[]
    }
}

fn conflict_line(path: &str) -> String {
    format!(
        "{}: changed differently on both sides; ours kept",
        label(path)
    )
}

fn order_conflict_line(path: &str) -> String {
    format!(
        "{}: reordered differently on both sides; ours' order kept",
        label(path)
    )
}

/// A path as the conflict lines print it, without the leading dot.
fn label(path: &str) -> &str {
    path.strip_prefix('.').unwrap_or(path)
}

use crate::io::keyed_by_id as keyed;

/// Whether every element is a string, all different.
fn distinct_strings(list: &[Value]) -> bool {
    let mut seen = std::collections::HashSet::new();
    list.iter()
        .all(|v| v.as_str().is_some_and(|s| seen.insert(s.to_string())))
}

fn id_of(v: &Value) -> String {
    id_str(v).to_string()
}

fn id_str(v: &Value) -> &str {
    v.get("id").and_then(Value::as_str).unwrap_or_default()
}

/// Lists of records merged by id: the ids in [`merge_order`]'s order, each
/// record [`merge3`]'d, a record merged away dropped.
fn merge_records(
    o: &[Value],
    a: &[Value],
    b: &[Value],
    path: &str,
    conflicts: &mut Vec<String>,
) -> Vec<Value> {
    // Indexed once: a page's layers run to tens of thousands of records.
    fn ids(l: &[Value]) -> Vec<&str> {
        l.iter().map(id_str).collect()
    }
    fn index(l: &[Value]) -> FxHashMap<&str, &Value> {
        l.iter().map(|v| (id_str(v), v)).collect()
    }
    let (oi, ai, bi) = (ids(o), ids(a), ids(b));
    let (ox, ax, bx) = (index(o), index(a), index(b));
    // Every id any side holds, so a record removed by one side and changed by
    // the other is found: `merge_order` leaves such an id out.
    let (mut order, clash) = merge_order(&oi, &ai, &bi);
    if clash {
        conflicts.push(order_conflict_line(path));
    }
    let mut placed: FxHashSet<&str> = order.iter().copied().collect();
    for &id in ai.iter().chain(&bi) {
        if placed.insert(id) {
            order.push(id);
        }
    }
    order
        .into_iter()
        .filter_map(|id| {
            let here = format!("{path}[{id}]");
            merge3(
                ox.get(id).copied(),
                ax.get(id).copied(),
                bx.get(id).copied(),
                &here,
                conflicts,
            )
        })
        .collect()
}

/// The ordered merge of three lists of distinct ids, and whether both sides
/// reordered the ids all three hold, differently — ours' order is then kept.
///
/// The order comes from the side that reordered, ours when neither or both did;
/// the other side's removals are taken out of it and its additions put in
/// (`rebase`).
///
/// Linear in the lists, through hash sets: a page may hold tens of thousands of
/// layers.
pub fn merge_order<T: Eq + Hash + Clone>(o: &[T], a: &[T], b: &[T]) -> (Vec<T>, bool) {
    if a == o {
        return (b.to_vec(), false);
    }
    if b == o || a == b {
        return (a.to_vec(), false);
    }
    let (os, sa_set, sb_set): (FxHashSet<&T>, FxHashSet<&T>, FxHashSet<&T>) =
        (o.iter().collect(), a.iter().collect(), b.iter().collect());
    let in_all = |id: &&T| os.contains(id) && sa_set.contains(id) && sb_set.contains(id);
    let (so, sa, sb): (Vec<&T>, Vec<&T>, Vec<&T>) = (
        o.iter().filter(in_all).collect(),
        a.iter().filter(in_all).collect(),
        b.iter().filter(in_all).collect(),
    );
    if sb != so && sa == so {
        (rebase(&os, b, a, &sa_set), false)
    } else {
        (rebase(&os, a, b, &sb_set), sb != so && sa != sb)
    }
}

/// `lead`'s order less what `other` removed from `o`, with what `other` added
/// put after the id it follows in `other` — first when nothing does, last when
/// only additions follow it. `o_set` and `other_set` are `o`'s and `other`'s ids.
fn rebase<T: Eq + Hash + Clone>(
    o_set: &FxHashSet<&T>,
    lead: &[T],
    other: &[T],
    other_set: &FxHashSet<&T>,
) -> Vec<T> {
    let kept: Vec<&T> = lead
        .iter()
        .filter(|id| !(o_set.contains(id) && !other_set.contains(id)))
        .collect();
    let held: FxHashSet<&T> = kept.iter().copied().collect();
    // An addition goes after the nearest id before it in `other` that the result
    // holds, a kept id or an earlier addition: so each run of additions hangs
    // after one kept id, or first, or last when no id of `o` follows it.
    let last_of_o = other.iter().rposition(|id| o_set.contains(id));
    let (mut first, mut last) = (Vec::new(), Vec::new());
    let mut after: FxHashMap<&T, Vec<&T>> = FxHashMap::default();
    let mut anchor: Option<&T> = None;
    for (k, id) in other.iter().enumerate() {
        if held.contains(id) {
            anchor = Some(id);
            continue;
        }
        if o_set.contains(id) {
            continue;
        }
        if last_of_o.is_none_or(|l| k > l) {
            last.push(id);
        } else if let Some(x) = anchor {
            after.entry(x).or_default().push(id);
        } else {
            first.push(id);
        }
    }
    let mut out: Vec<T> = Vec::with_capacity(kept.len() + first.len() + last.len());
    out.extend(first.into_iter().cloned());
    for id in kept {
        out.push(id.clone());
        if let Some(run) = after.get(id) {
            out.extend(run.iter().copied().cloned());
        }
    }
    out.extend(last.into_iter().cloned());
    out
}

/// Put back every image record `doc` uses that the merge dropped, from the first
/// of `sides` holding it, and the same inside a kit's published document.
///
/// One side removing a picture it stopped using merges its record away, while
/// the other side may have put that picture on a layer; the loader admits a
/// reference to nothing (a picture to relink), so the bytes would go quietly.
/// A reference is any string in the document equal to the image's id: ids are
/// content hashes, so nothing else collides with one.
fn keep_used_images(doc: &mut Value, sides: [Option<&Value>; 3]) {
    if let Some(inner) = doc.get_mut("published").and_then(|p| p.get_mut("document")) {
        let inner_sides = sides.map(|s| {
            s.and_then(|s| s.get("published"))
                .and_then(|p| p.get("document"))
        });
        keep_used_images(inner, inner_sides);
    }
    let Some(map) = doc.as_object_mut() else {
        return;
    };
    let held: HashSet<String> = map
        .get("images")
        .and_then(Value::as_array)
        .map(|l| l.iter().map(id_of).collect())
        .unwrap_or_default();
    let mut dropped: Vec<&Value> = Vec::new();
    for side in sides.into_iter().flatten() {
        for record in side
            .get("images")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let id = id_of(record);
            if !held.contains(&id) && !dropped.iter().any(|r| id_of(r) == id) {
                dropped.push(record);
            }
        }
    }
    if dropped.is_empty() {
        return;
    }
    let mut used = HashSet::new();
    for (k, v) in map.iter() {
        if k != "images" && k != "published" {
            strings_in(v, &mut used);
        }
    }
    let kept: Vec<Value> = dropped
        .into_iter()
        .filter(|r| used.contains(id_of(r).as_str()))
        .cloned()
        .collect();
    if kept.is_empty() {
        return;
    }
    let images = map
        .entry("images")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(list) = images.as_array_mut() {
        list.extend(kept);
    }
}

/// Every string in `v`, at any depth.
fn strings_in<'v>(v: &'v Value, out: &mut HashSet<&'v str>) {
    match v {
        Value::String(s) => {
            out.insert(s);
        }
        Value::Array(l) => l.iter().for_each(|x| strings_in(x, out)),
        Value::Object(m) => m.values().for_each(|x| strings_in(x, out)),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::merge3;
    use serde_json::json;

    /// A lowercase-tagged enum switched to two variants over a unit variant is
    /// one value: ours kept whole, one conflict, and theirs' other edit lands;
    /// over `{}` or nothing a struct still merges by key.
    ///
    /// flip: `variant_differs` asking for a one-key base on lowercase tags →
    /// fails at "one variant".
    #[test]
    fn a_variant_switched_from_a_unit_variant_is_one_value() {
        let base = json!({ "rows": "all", "name": "List" });
        let ours = json!({ "rows": { "first": 3 }, "name": "List" });
        let theirs = json!({ "rows": { "row": 2 }, "name": "Theirs" });
        let mut conflicts = Vec::new();
        let merged = merge3(
            Some(&base),
            Some(&ours),
            Some(&theirs),
            "list",
            &mut conflicts,
        );
        assert_eq!(
            merged,
            Some(json!({ "rows": { "first": 3 }, "name": "Theirs" })),
            "one variant"
        );
        assert_eq!(conflicts.len(), 1, "{conflicts:?}");
        for base in [json!({ "gap": {} }), json!({})] {
            let mut conflicts = Vec::new();
            let merged = merge3(
                Some(&base),
                Some(&json!({ "gap": { "row": 3 } })),
                Some(&json!({ "gap": { "column": 4 } })),
                "flex",
                &mut conflicts,
            );
            assert_eq!(
                merged,
                Some(json!({ "gap": { "row": 3, "column": 4 } })),
                "by key, over {base}"
            );
            assert!(conflicts.is_empty(), "{conflicts:?}");
        }
    }
}
