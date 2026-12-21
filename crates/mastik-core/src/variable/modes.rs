//! The operations on modes: removing, moving, copying and renaming one, and
//! picking a collection's or a frame's mode by width.

use super::*;

/// The operations that delete `mode` (D1038): every frame set to it returns to
/// *Inherit*, then the mode and its column go. Refused at the commit when it is
/// the last mode and variables remain.
pub fn remove_mode_ops(doc: &crate::Document, mode: ModeId) -> Vec<crate::Operation> {
    let t = doc.variables();
    let mut ops = inherit_ops(doc, &[mode]);
    // A by-width collection drops the mode's width; the next takes the first's
    // 0 when the first goes, and with the last it is picked by width no more.
    if let Some(c) = t.collection_of_mode(mode)
        && let Some(b) = &c.breakpoints
    {
        let mut next = b.clone();
        next.remove(&mode);
        let first = c.modes.iter().find(|m| m.id != mode);
        if let Some(first) = first {
            next.insert(first.id, 0.0);
        }
        ops.push(crate::Operation::SetBreakpoints {
            id: c.id,
            breakpoints: first.map(|_| next),
        });
    }
    // A frame's width query over it drops its width, the next taking 0 when the
    // narrowest goes; one left with a single mode has nothing to pick and goes.
    ops.extend(queries_ops(doc, |q| {
        let gone = q.get(&mode)?;
        let mut next = q.clone();
        next.remove(&mode);
        // The narrowest left, by width, whatever the collection's order.
        if *gone == 0.0
            && let Some(first) = next
                .iter()
                .min_by(|a, b| a.1.total_cmp(b.1))
                .map(|(m, _)| *m)
        {
            next.insert(first, 0.0);
        }
        Some((next.len() > 1).then_some(next))
    }));
    // And every kit mapping's entry for it (§15 D1064), which would name a mode
    // the document no longer has.
    for (kit, km) in doc.variables().kits() {
        if km.map.contains_key(&mode) {
            let mut next = km.clone();
            next.map.remove(&mode);
            ops.push(crate::Operation::SetKitModes {
                kit: kit.clone(),
                modes: Some(next),
            });
        }
    }
    ops.push(crate::Operation::RemoveMode { id: mode });
    ops
}

/// A `SetQueries` for every frame, in id order, one of whose width queries
/// `edit` changes: `None` keeps a query, `Some(None)` drops it, `Some(Some(q))`
/// writes `q` in its place.
pub(super) fn queries_ops(
    doc: &crate::Document,
    edit: impl Fn(&Breakpoints) -> Option<Option<Breakpoints>>,
) -> Vec<crate::Operation> {
    let mut frames: Vec<&crate::Node> = doc
        .node_map()
        .values()
        .filter(|n| !n.queries.is_empty())
        .collect();
    frames.sort_by_key(|n| n.id);
    let mut ops = Vec::new();
    for n in frames {
        let mut changed = false;
        let mut queries = Vec::new();
        for q in &n.queries {
            match edit(q) {
                None => queries.push(q.clone()),
                Some(next) => {
                    changed = true;
                    queries.extend(next);
                }
            }
        }
        if changed {
            ops.push(crate::Operation::SetQueries { id: n.id, queries });
        }
    }
    ops
}

/// `SetModes` returning every frame set to one of `modes` to *Inherit* for
/// that mode's collection, in id order, every other mode it sets kept.
pub(super) fn inherit_ops(doc: &crate::Document, modes: &[ModeId]) -> Vec<crate::Operation> {
    let mut frames: Vec<&crate::Node> = doc
        .node_map()
        .values()
        .filter(|n| n.modes.iter().any(|m| modes.contains(m)))
        .collect();
    frames.sort_by_key(|n| n.id);
    frames
        .into_iter()
        .map(|n| crate::Operation::SetModes {
            id: n.id,
            modes: n
                .modes
                .iter()
                .copied()
                .filter(|m| !modes.contains(m))
                .collect(),
        })
        .collect()
}

/// Move document mode `mode` to `index` of its collection's list — index 0
/// makes it the default every unset frame reads. The mode goes and comes back
/// under its own id with its column, so frames set to it and kit mappings
/// naming it hold. Empty when `mode` is not a mode or already sits there, and
/// in a collection picked by width, whose modes are ordered by their widths.
pub fn move_mode_ops(doc: &crate::Document, mode: ModeId, index: usize) -> Vec<crate::Operation> {
    let t = doc.variables();
    let (Some(c), Some(at)) = (t.collection_of_mode(mode), t.mode_index(mode)) else {
        return Vec::new();
    };
    if c.by_width() {
        return Vec::new();
    }
    let index = index.min(c.modes.len() - 1);
    if at == index {
        return Vec::new();
    }
    let cells = t
        .iter()
        .filter_map(|v| v.cells.get(&mode).map(|c| (v.id, c.clone())))
        .collect();
    vec![
        crate::Operation::RemoveMode { id: mode },
        crate::Operation::AddMode {
            collection: c.id,
            mode: c.modes[at].clone(),
            index,
            cells,
        },
    ]
}

/// The frames set to `mode` — what *Delete mode…* counts in its confirmation.
pub fn frames_set_to(doc: &crate::Document, mode: ModeId) -> usize {
    doc.node_map()
        .values()
        .filter(|n| n.modes.contains(&mode))
        .count()
}

/// A copy of mode `from` with its every cell, added at `index` of the list —
/// *Duplicate mode* (after its source) and *New mode* (which copies the first
/// mode and goes last) — reading every kit's column `from` reads, a
/// mapping entry written where the copy's name would match another. In a
/// collection picked by width the copy starts halfway to the next mode's width,
/// or [`WIDTH_STEP`] past the last. Empty when `from` is not a mode.
pub fn copy_mode_ops(
    doc: &crate::Document,
    from: ModeId,
    id: ModeId,
    name: &str,
    index: usize,
) -> Vec<crate::Operation> {
    let t = doc.variables();
    let Some(c) = t.collection_of_mode(from) else {
        return Vec::new();
    };
    let cells = t
        .iter()
        .filter_map(|v| v.cells.get(&from).map(|c| (v.id, c.clone())))
        .collect();
    let mut ops = vec![crate::Operation::AddMode {
        collection: c.id,
        mode: Mode {
            id,
            name: name.into(),
        },
        index,
        cells,
    }];
    if let Some(b) = &c.breakpoints {
        let width = |i: usize| c.modes.get(i).and_then(|m| b.get(&m.id)).copied();
        let lo = index.checked_sub(1).and_then(width).unwrap_or(0.0);
        let at = match width(index) {
            // Whole px, unless the neighbours are too close for one between.
            Some(hi) => Some(((lo + hi) / 2.0).round())
                .filter(|w| lo < *w && *w < hi)
                .unwrap_or((lo + hi) / 2.0),
            None => lo + WIDTH_STEP,
        };
        let mut next = b.clone();
        next.insert(id, at);
        ops.push(crate::Operation::SetBreakpoints {
            id: c.id,
            breakpoints: Some(next),
        });
    }
    // Every frame's width query over the collection gives the copy a width in
    // the query's own width order, which a moved mode leaves apart from the
    // collection's: a copy appended goes [`QUERY_STEP`] past the widest, a
    // duplicate halfway from its source to the next wider width, or
    // `QUERY_STEP` past its source where that is the widest. A width tied
    // with another mode's would never be picked.
    let appended = index >= c.modes.len();
    ops.extend(queries_ops(doc, |q| {
        if !c.modes.iter().any(|m| q.contains_key(&m.id)) {
            return None;
        }
        let widest = q.values().copied().fold(0.0, f64::max);
        let lo = match q.get(&from) {
            Some(w) if !appended => *w,
            _ => widest,
        };
        let hi = q
            .values()
            .copied()
            .filter(|w| *w > lo)
            .min_by(f64::total_cmp);
        let at = match hi {
            Some(hi) => Some(((lo + hi) / 2.0).round())
                .filter(|w| lo < *w && *w < hi)
                .unwrap_or((lo + hi) / 2.0),
            None => lo + QUERY_STEP,
        };
        let mut next = q.clone();
        next.insert(id, at);
        Some(Some(next))
    }));
    ops.extend(keep_kit_columns(t, c.id, id, name, from));
    ops
}

/// Rename document mode `mode` to `name`, every kit's column it reads kept: a
/// kit mode matched by the old name, or a first mode the new name would trade
/// for one of its own, is written as a mapping entry — a rename relabels the
/// mode, it does not repoint what its layers draw.
pub fn rename_mode_ops(doc: &crate::Document, mode: ModeId, name: &str) -> Vec<crate::Operation> {
    let t = doc.variables();
    let Some(c) = t.collection_of_mode(mode) else {
        return Vec::new();
    };
    if t.mode(mode).is_none_or(|m| m.name == name) {
        return Vec::new();
    }
    let mut ops = vec![crate::Operation::SetModeName {
        id: mode,
        name: name.into(),
    }];
    ops.extend(keep_kit_columns(t, c.id, mode, name, mode));
    ops
}

/// `SetKitModes` giving document mode `mode` of collection `c`, named `name`, a
/// mapping entry to the column `src` reads in every kit collection mapping from
/// `c` where the name alone would map it elsewhere.
///
/// One entry per document mode serves a kit, so where two of its collections
/// map from `c` the first that needs an entry gets it.
fn keep_kit_columns(
    t: &Variables,
    c: CollectionId,
    mode: ModeId,
    name: &str,
    src: ModeId,
) -> Vec<crate::Operation> {
    let mut ops = Vec::new();
    for (kit, km) in &t.kits {
        let want = km.collections().into_iter().find_map(|kc| {
            if t.kit_onto(kc).is_none_or(|onto| onto.id != c) {
                return None;
            }
            let want = t.kit_mode_at(kit, kc, &[src])?;
            if km.map.get(&mode) == Some(&want) {
                return None;
            }
            let by_name = km
                .modes_in(kc)
                .find(|x| x.name == name)
                .or_else(|| km.modes_in(kc).next())
                .map(|x| x.id);
            (by_name != Some(want) || km.map.contains_key(&mode)).then_some(want)
        });
        let Some(want) = want else { continue };
        let mut next = km.clone();
        next.map.insert(mode, want);
        ops.push(crate::Operation::SetKitModes {
            kit: kit.clone(),
            modes: Some(next),
        });
    }
    ops
}

/// The widths *Pick mode by width* gives the modes after the first, in order;
/// each mode past these starts [`WIDTH_STEP`] past the one before.
pub const FIRST_WIDTHS: [f64; 2] = [768.0, 1200.0];

/// How far past the last mode's width a mode added at the end starts.
pub const WIDTH_STEP: f64 = 400.0;

/// *Pick mode by width* ticked (`on`) or unticked on collection `c`.
///
/// Ticked, each mode takes a starting width: 0, then [`FIRST_WIDTHS`], then
/// [`WIDTH_STEP`] more each. Refused with a sentence when another collection is
/// picked by width already. Unticked, the modes stay and the widths go, and
/// every frame that picked a mode by width is set to the mode it drew, so
/// nothing on the canvas changes — but a chart, which may set no modes, is left
/// to its page's. Empty when there is nothing to change.
pub fn by_width_ops(
    doc: &crate::Document,
    c: CollectionId,
    on: bool,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let Some(col) = t.collection(c) else {
        return Ok(Vec::new());
    };
    if col.by_width() == on {
        return Ok(Vec::new());
    }
    if on {
        if let Some(other) = t.by_width() {
            return Err(format!("{} already picks its mode by width.", other.name));
        }
        let mut at = 0.0;
        let breakpoints = col
            .modes
            .iter()
            .enumerate()
            .map(|(i, m)| {
                at = match i {
                    0 => 0.0,
                    i => FIRST_WIDTHS.get(i - 1).copied().unwrap_or(at + WIDTH_STEP),
                };
                (m.id, at)
            })
            .collect();
        return Ok(vec![crate::Operation::SetBreakpoints {
            id: c,
            breakpoints: Some(breakpoints),
        }]);
    }
    let mut frames: Vec<(NodeId, ModeId)> = doc
        .node_map()
        .keys()
        .filter_map(|id| Some((*id, doc.width_pick(*id)?)))
        .collect();
    frames.sort();
    let mut ops: Vec<crate::Operation> = frames
        .into_iter()
        .filter_map(|(id, m)| {
            let n = doc.get(id).filter(|n| n.chart().is_none())?;
            Some(crate::Operation::SetModes {
                id,
                modes: with_mode(t, n.modes(), ModeOwner::Collection(c), Some(m)),
            })
        })
        .collect();
    ops.push(crate::Operation::SetBreakpoints {
        id: c,
        breakpoints: None,
    });
    Ok(ops)
}

/// Mode `mode`'s minimum width typed as `width`, in a collection picked by
/// width. Refused with a sentence for the first mode, whose 0 is fixed, and for
/// a width at or past a neighbour's, naming where that neighbour starts. Empty
/// when nothing changes.
pub fn breakpoint_ops(
    doc: &crate::Document,
    mode: ModeId,
    width: f64,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let Some(c) = t.collection_of_mode(mode) else {
        return Ok(Vec::new());
    };
    let (Some(b), Some(at)) = (&c.breakpoints, t.mode_index(mode)) else {
        return Ok(Vec::new());
    };
    if at == 0 {
        return Err(format!("{} starts at 0.", c.modes[0].name));
    }
    if !width.is_finite() {
        return Err("A width is a number of px.".into());
    }
    if b.get(&mode) == Some(&width) {
        return Ok(Vec::new());
    }
    let neighbour = |i: usize| c.modes.get(i).and_then(|m| Some((m, *b.get(&m.id)?)));
    if let Some((m, w)) = neighbour(at - 1).filter(|(_, w)| width <= *w) {
        return Err(format!("{} starts at {}.", m.name, px(w)));
    }
    if let Some((m, w)) = neighbour(at + 1).filter(|(_, w)| width >= *w) {
        return Err(format!("{} starts at {}.", m.name, px(w)));
    }
    let mut next = b.clone();
    next.insert(mode, width);
    Ok(vec![crate::Operation::SetBreakpoints {
        id: c.id,
        breakpoints: Some(next),
    }])
}

/// How far apart a new width query's modes start: a card is never a viewport,
/// so its steps are a third of [`WIDTH_STEP`]'s scale.
pub const QUERY_STEP: f64 = 320.0;

/// Why a frame cannot pick `owner`'s mode by its own width.
pub fn why_no_query(doc: &crate::Document, frame: NodeId) -> Option<&'static str> {
    let n = doc.get(frame)?;
    if !matches!(n.kind, crate::NodeKind::Artboard { .. }) {
        return Some("Only a frame picks by its width");
    }
    n.item
        .width_from_content()
        .then_some("Picks by width only when its width is set from outside — not by its content")
}

/// The modes of `owner` with their names, in order.
fn owner_named(t: &Variables, owner: ModeOwner<'_>) -> Vec<(ModeId, String)> {
    match owner {
        ModeOwner::Collection(c) => t
            .collection(c)
            .map(|c| c.modes.iter().map(|m| (m.id, m.name.clone())).collect())
            .unwrap_or_default(),
        ModeOwner::Kit(kit, collection) => t
            .kits
            .get(kit)
            .map(|k| {
                k.modes_in(collection)
                    .map(|m| (m.id, m.name.clone()))
                    .collect()
            })
            .unwrap_or_default(),
    }
}

/// The modes of `owner` that query `q` gives a width, with their names,
/// narrowest first — collection order on a tie, as [`query_mode`] breaks one.
pub fn query_order(t: &Variables, owner: ModeOwner<'_>, q: &Breakpoints) -> Vec<(ModeId, String)> {
    let mut modes: Vec<(ModeId, String)> = owner_named(t, owner)
        .into_iter()
        .filter(|(m, _)| q.contains_key(m))
        .collect();
    modes.sort_by(|a, b| q[&a.0].total_cmp(&q[&b.0]));
    modes
}

/// *By width* on frame `frame`'s mode row for `owner` (§5.3f), ticked or not.
/// Ticked, the frame's contents pick `owner`'s mode by the frame's own width:
/// its first mode from 0, each next [`QUERY_STEP`] past the one before, and any
/// mode the frame pins of `owner` let go, since a pin beats the width. Unticked,
/// the query goes. Refused with [`why_no_query`]'s sentence; empty when nothing
/// changes.
pub fn query_ops(
    doc: &crate::Document,
    frame: NodeId,
    owner: ModeOwner<'_>,
    on: bool,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let Some(n) = doc.get(frame) else {
        return Ok(Vec::new());
    };
    let held = n.query_of(t, owner).is_some();
    let rest: Vec<Breakpoints> = n
        .queries
        .iter()
        .filter(|q| {
            !q.keys()
                .next()
                .is_some_and(|m| t.owner_of(*m) == Some(owner))
        })
        .cloned()
        .collect();
    if !on {
        return Ok(match held {
            true => vec![crate::Operation::SetQueries {
                id: frame,
                queries: rest,
            }],
            false => Vec::new(),
        });
    }
    if let Some(why) = why_no_query(doc, frame) {
        return Err(why.into());
    }
    let modes = owner_named(t, owner);
    if held || modes.len() < 2 {
        return Ok(Vec::new());
    }
    let q: Breakpoints = modes
        .iter()
        .enumerate()
        .map(|(i, (m, _))| (*m, i as f64 * QUERY_STEP))
        .collect();
    let mut queries = rest;
    queries.push(q);
    let mut ops = vec![crate::Operation::SetQueries { id: frame, queries }];
    if n.mode_of(t, owner).is_some() {
        ops.push(crate::Operation::SetModes {
            id: frame,
            modes: with_mode(t, &n.modes, owner, None),
        });
    }
    Ok(ops)
}

/// Mode `mode`'s minimum width in frame `frame`'s query, typed as `width` —
/// [`breakpoint_ops`]' rule for a frame's own widths: the first mode's 0 is
/// fixed, and a width at or past a neighbour's is refused naming where that
/// one starts. Empty when nothing changes or the frame has no such query.
pub fn query_width_ops(
    doc: &crate::Document,
    frame: NodeId,
    mode: ModeId,
    width: f64,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let (Some(n), Some(owner)) = (doc.get(frame), t.owner_of(mode)) else {
        return Ok(Vec::new());
    };
    let Some(q) = n.query_of(t, owner) else {
        return Ok(Vec::new());
    };
    // In the order of the query's widths, not the collection's: a mode moved in
    // its collection keeps its place among the widths.
    let modes = query_order(t, owner, q);
    let Some(at) = modes.iter().position(|(m, _)| *m == mode) else {
        return Ok(Vec::new());
    };
    if at == 0 {
        return Err(format!("{} starts at 0.", modes[0].1));
    }
    if !width.is_finite() || width < 0.0 {
        return Err("A width is a number of px.".into());
    }
    if q.get(&mode) == Some(&width) {
        return Ok(Vec::new());
    }
    let neighbour = |i: usize| {
        modes
            .get(i)
            .and_then(|(m, name)| Some((name.clone(), *q.get(m)?)))
    };
    if let Some((name, w)) = (0..at)
        .rev()
        .find_map(neighbour)
        .filter(|(_, w)| width <= *w)
    {
        return Err(format!("{name} starts at {}.", px(w)));
    }
    if let Some((name, w)) = (at + 1..modes.len())
        .find_map(neighbour)
        .filter(|(_, w)| width >= *w)
    {
        return Err(format!("{name} starts at {}.", px(w)));
    }
    let queries = n
        .queries
        .iter()
        .map(|x| match std::ptr::eq(x, q) {
            true => {
                let mut x = x.clone();
                x.insert(mode, width);
                x
            }
            false => x.clone(),
        })
        .collect();
    Ok(vec![crate::Operation::SetQueries { id: frame, queries }])
}

/// A width as the browser and the refusals write it: whole px bare, a fraction
/// to two places at most.
pub fn px(w: f64) -> String {
    let s = format!("{:.2}", w);
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}
