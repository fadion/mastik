//! The variables browser's edits: collections, names, new variables and modes,
//! scales and cells.

use super::*;

/// The name *New collection* gives a collection's first mode.
pub const FIRST_MODE_NAME: &str = "Mode 1";

/// The modes a new variable of collection `c` takes a cell in, with the
/// `AddMode` that gives `c` its first, `first_mode` named [`FIRST_MODE_NAME`],
/// when it has none — what every door that files a value into a variable
/// starts with. Both empty when `c` is not a collection.
pub fn columns_for_new(
    t: &Variables,
    c: CollectionId,
    first_mode: ModeId,
) -> (Vec<crate::Operation>, Vec<ModeId>) {
    match t.collection(c) {
        None => (Vec::new(), Vec::new()),
        Some(col) if col.modes.is_empty() => {
            let mut ops = vec![crate::Operation::AddMode {
                collection: c,
                mode: Mode {
                    id: first_mode,
                    name: FIRST_MODE_NAME.into(),
                },
                index: 0,
                cells: Vec::new(),
            }];
            if col.by_width() {
                ops.push(crate::Operation::SetBreakpoints {
                    id: c,
                    breakpoints: Some(Breakpoints::from([(first_mode, 0.0)])),
                });
            }
            (ops, vec![first_mode])
        }
        Some(col) => (Vec::new(), col.modes.iter().map(|m| m.id).collect()),
    }
}

/// *New collection*: collection `id` named `name` at `index` of the list, with
/// one mode, `mode`, named [`FIRST_MODE_NAME`].
pub fn new_collection_ops(
    id: CollectionId,
    mode: ModeId,
    name: &str,
    index: usize,
) -> Vec<crate::Operation> {
    vec![crate::Operation::AddCollection {
        collection: Collection {
            id,
            name: name.into(),
            modes: vec![Mode {
                id: mode,
                name: FIRST_MODE_NAME.into(),
            }],
            breakpoints: None,
        },
        index,
    }]
}

/// *Delete collection…*: its variables go as [`remove_ops`] deletes them, every
/// user detached to the value it drew; every frame set to one of its modes
/// returns to *Inherit* for it, every kit mapping entry naming one goes; then
/// the collection. One transaction. Empty for the last collection, which
/// cannot go.
pub fn remove_collection_ops(doc: &crate::Document, c: CollectionId) -> Vec<crate::Operation> {
    let t = doc.variables();
    let Some(col) = t.collection(c).filter(|_| t.collections.len() > 1) else {
        return Vec::new();
    };
    let vars: Vec<VarId> = t.of_collection(c).map(|v| v.id).collect();
    let modes: Vec<ModeId> = col.modes.iter().map(|m| m.id).collect();
    let mut ops = remove_ops(doc, &vars);
    ops.extend(inherit_ops(doc, &modes));
    // A width query over it goes with it.
    ops.extend(queries_ops(doc, |q| {
        q.keys().any(|m| modes.contains(m)).then_some(None)
    }));
    for (kit, km) in t.kits() {
        if km.map.keys().any(|m| modes.contains(m)) {
            let mut next = km.clone();
            next.map.retain(|m, _| !modes.contains(m));
            ops.push(crate::Operation::SetKitModes {
                kit: kit.clone(),
                modes: Some(next),
            });
        }
    }
    ops.push(crate::Operation::RemoveCollection { id: c });
    ops
}

/// What *Delete collection…* says before it goes: its variables, the layers
/// bound to them, and the frames set to one of its modes. Layers count as the
/// variables browser counts them: a chart once, through its frame, and never a
/// kit's frozen main in the vault (`var::users` less the vault).
pub fn collection_reach(doc: &crate::Document, c: CollectionId) -> (usize, usize, usize) {
    let t = doc.variables();
    let vars: Vec<VarId> = t.of_collection(c).map(|v| v.id).collect();
    let layers = doc
        .node_map()
        .values()
        .filter(|n| {
            !doc.in_vault(n.id) && crate::chart::owner(doc, n.id).is_none() && reads(n, &vars)
        })
        .count();
    let frames = t.collection(c).map_or(0, |col| {
        doc.node_map()
            .values()
            .filter(|n| n.modes.iter().any(|m| col.has(*m)))
            .count()
    });
    (vars.len(), layers, frames)
}

/// *Duplicate collection*: a copy of `c` named `name` after it, its modes and
/// variables under fresh ids from `ids`, each copy's cells its source's — an
/// alias to a variable of `c` pointing at that one's copy, one elsewhere kept.
/// The copy is not picked by width, since only one collection may be. Empty
/// when `c` is not a collection.
pub fn duplicate_collection_ops(
    doc: &crate::Document,
    c: CollectionId,
    name: &str,
    ids: &mut crate::IdSource,
) -> Vec<crate::Operation> {
    let t = doc.variables();
    let (Some(col), Some(at)) = (t.collection(c), t.collection_index(c)) else {
        return Vec::new();
    };
    let modes: BTreeMap<ModeId, ModeId> =
        col.modes.iter().map(|m| (m.id, ids.mint_mode())).collect();
    let sources: Vec<&Variable> = t.of_collection(c).collect();
    let copies: BTreeMap<VarId, VarId> = sources.iter().map(|v| (v.id, ids.mint_var())).collect();
    let mut ops = vec![crate::Operation::AddCollection {
        collection: Collection {
            id: ids.mint_collection(),
            name: name.into(),
            modes: col
                .modes
                .iter()
                .map(|m| Mode {
                    id: modes[&m.id],
                    name: m.name.clone(),
                })
                .collect(),
            breakpoints: None,
        },
        index: at + 1,
    }];
    for v in sources {
        let cells = v
            .cells
            .iter()
            .map(|(m, cell)| {
                let cell = match cell.target() {
                    Some(to) => cell.retarget(copies.get(&to).copied().unwrap_or(to)),
                    None => cell.clone(),
                };
                (modes[m], cell)
            })
            .collect();
        ops.push(crate::Operation::AddVariable {
            var: Variable {
                id: copies[&v.id],
                cells,
                forked: None,
                ..v.clone()
            },
        });
    }
    ops
}

/// *Move to*: `vars` (the document's own) into collection `to`, each cell of
/// `to`'s modes taken from the source's mode of the same name, else from the
/// source's default. The ids stay, so bindings and aliases keep pointing at
/// them, and nothing draws differently in a frame whose modes match. `Err` with
/// the sentence to show: the first name `to` already holds, or a moved alias
/// that would loop — a chain legal while its ends read one collection's mode
/// can loop once they read two. A variable already in `to` is passed by, and
/// nothing moves into a collection with no mode.
pub fn move_ops(
    doc: &crate::Document,
    vars: &[VarId],
    to: CollectionId,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let Some(target) = t.collection(to) else {
        return Ok(Vec::new());
    };
    let ops = move_into(t, vars, target)
        .map_err(|name| format!("{name} is already in {}.", target.name))?;
    loop_refusal(t, &ops, target)?;
    Ok(ops)
}

/// Why `ops`, moves into `target`, would make an alias loop, read against `t`
/// with them applied and `target` added if it is new: one collection reads one
/// mode, so two variables aliasing each other in different modes loop once
/// they are apart.
fn loop_refusal(
    t: &Variables,
    ops: &[crate::Operation],
    target: &Collection,
) -> Result<(), String> {
    let mut moved = t.clone();
    if moved.collection(target.id).is_none() {
        moved.collections.push(target.clone());
    }
    for op in ops {
        if let crate::Operation::SetVariable { var } = op {
            moved.vars.insert(var.id, var.clone());
        }
    }
    for op in ops {
        let crate::Operation::SetVariable { var } = op else {
            continue;
        };
        for (mode, cell) in &var.cells {
            if let Some(through) = cell.target()
                && moved.would_loop(var.id, *mode, through)
            {
                let name = |v: VarId| moved.get(v).map_or("", |v| v.name.as_str()).to_string();
                return Err(format!(
                    "Moving {} to {} would make its aliases loop through {}.",
                    var.name,
                    target.name,
                    name(through)
                ));
            }
        }
    }
    Ok(())
}

/// [`move_ops`] into `target`, which `t` may not hold yet (a collection the
/// same transaction adds).
fn move_into(
    t: &Variables,
    vars: &[VarId],
    target: &Collection,
) -> Result<Vec<crate::Operation>, String> {
    // A collection with no mode has no column to take the cells.
    if target.modes.is_empty() {
        return Ok(Vec::new());
    }
    let to = target.id;
    let mut ops = Vec::new();
    let mut taken: Vec<&str> = t.of_collection(to).map(|o| o.name.as_str()).collect();
    for &id in vars {
        let Some(v) = t.get(id).filter(|v| v.origin.is_none()) else {
            continue;
        };
        let Some(from) = t.collection_of(id).filter(|c| c.id != to) else {
            continue;
        };
        if taken.contains(&v.name.as_str()) {
            return Err(v.name.clone());
        }
        taken.push(&v.name);
        let cells = target
            .modes
            .iter()
            .filter_map(|m| {
                let src = from
                    .modes
                    .iter()
                    .find(|s| s.name == m.name)
                    .or(from.modes.first())?;
                Some((m.id, v.cells.get(&src.id)?.clone()))
            })
            .collect();
        ops.push(crate::Operation::SetVariable {
            var: Variable { cells, ..v.clone() },
        });
    }
    Ok(ops)
}

/// The group a variable's name puts it in — everything before its last `/` —
/// and its leaf. *brand/primary/500* is in *brand/primary*, named *500*; a name
/// with no slash is in the unnamed top group.
pub fn split_name(name: &str) -> (&str, &str) {
    match name.rsplit_once('/') {
        Some((group, leaf)) => (group, leaf),
        None => ("", name),
    }
}

/// The renames that move every variable of collection `c` in group `from` (and its subgroups) to
/// `to` — *Rename group*, the bindings following because they name ids. `Err`
/// with the first name that would land on a variable already there: merging two
/// groups is not ruled, so a taken name is refused, as a single rename's is.
pub fn rename_group_ops(
    doc: &crate::Document,
    c: CollectionId,
    from: &str,
    to: &str,
) -> Result<Vec<crate::Operation>, String> {
    let t = doc.variables();
    let local = || t.of_collection(c);
    let moved = |name: &str| -> Option<String> {
        if name.starts_with(&format!("{from}/")) {
            let rest = &name[from.len() + 1..];
            Some(if to.is_empty() {
                rest.to_string()
            } else {
                format!("{to}/{rest}")
            })
        } else {
            None
        }
    };
    // The document's own groups only, in one collection: a kit's variables are
    // read-only here (§15 D1064), and each collection's names a namespace of
    // their own.
    let mut ops = Vec::new();
    let moving: Vec<VarId> = local()
        .filter(|v| moved(&v.name).is_some())
        .map(|v| v.id)
        .collect();
    for v in local() {
        let Some(next) = moved(&v.name) else { continue };
        if local().any(|o| o.name == next && !moving.contains(&o.id)) {
            return Err(next);
        }
        ops.push(crate::Operation::SetVariableName {
            id: v.id,
            name: next,
        });
    }
    Ok(ops)
}

// --- the variables browser's edits --------------------------------------------

/// `Stem N` for the lowest `N ≥ from` no name in `taken` uses.
pub fn numbered_name(taken: &[&str], stem: &str, from: usize) -> String {
    (from.max(1)..)
        .map(|n| format!("{stem} {n}"))
        .find(|c| !taken.contains(&c.as_str()))
        .expect("an unbounded range has a free name")
}

/// The name a new collection takes: *Collection N*, the first free past the
/// collections there are.
pub fn new_collection_name(t: &Variables) -> String {
    let taken: Vec<&str> = t.collections().iter().map(|c| c.name.as_str()).collect();
    numbered_name(&taken, "Collection", t.collections().len() + 1)
}

/// The name a copy of `name` takes beside `taken`: *‹name› copy*, else the first
/// free *‹name› copy N* from 2.
pub fn copy_name(taken: &[&str], name: &str) -> String {
    let stem = format!("{name} copy");
    match taken.contains(&stem.as_str()) {
        true => numbered_name(taken, &stem, 2),
        false => stem,
    }
}

/// *Duplicate*: a copy of the document's own variable `id` in its collection,
/// named by [`copy_name`]. `None` for a kit's variable, whose rows are inert
/// and whose copy would carry its kit's columns, or one not there.
pub fn duplicate_ops(
    t: &Variables,
    ids: &mut crate::IdSource,
    id: VarId,
) -> Option<crate::Operation> {
    let v = t.get(id).filter(|v| v.origin.is_none())?;
    let taken: Vec<&str> = match t.collection_of(v.id) {
        Some(c) => t.of_collection(c.id).map(|v| v.name.as_str()).collect(),
        None => Vec::new(),
    };
    Some(crate::Operation::AddVariable {
        var: Variable {
            id: ids.mint_var(),
            name: copy_name(&taken, &v.name),
            // The fork of a kit variable is one variable; its copy is not.
            forked: None,
            ..v.clone()
        },
    })
}

/// *Move to* a new collection: one named by [`new_collection_name`], its one
/// mode named after the first variable's collection's first mode so the move
/// keeps that mode's values by name, then [`move_ops`] into it, planned without
/// applying the new collection first. The ops and the new collection's id, or
/// the sentence saying the move would make an alias loop.
pub fn move_to_new_collection_ops(
    doc: &crate::Document,
    ids: &mut crate::IdSource,
    vars: &[VarId],
) -> Result<(Vec<crate::Operation>, CollectionId), String> {
    let t = doc.variables();
    let (id, mode) = (ids.mint_collection(), ids.mint_mode());
    let mut ops = new_collection_ops(id, mode, &new_collection_name(t), t.collections().len());
    let first = vars
        .first()
        .and_then(|v| t.collection_of(*v))
        .and_then(|c| c.modes.first());
    let mut moves = Vec::new();
    if let Some(crate::Operation::AddCollection { collection, .. }) = ops.first_mut() {
        if let Some(first) = first {
            collection.modes[0].name = first.name.clone();
        }
        // A new collection holds no name, so nothing clashes.
        moves = move_into(t, vars, collection).unwrap_or_default();
        loop_refusal(t, &moves, collection)?;
    }
    ops.extend(moves);
    Ok((ops, id))
}

/// Why `name` cannot name a variable of collection `c` (`except` the one being
/// renamed), or `None`: it needs one, no group of it may be empty, and no other
/// variable of the collection has it.
pub fn name_refusal(
    table: &Variables,
    c: CollectionId,
    name: &str,
    except: Option<VarId>,
) -> Option<String> {
    if name.is_empty() {
        return Some("A variable needs a name.".into());
    }
    if name.split('/').any(|s| s.trim().is_empty()) {
        return Some("A name cannot have an empty group.".into());
    }
    let taken = table
        .of_collection(c)
        .any(|v| v.name == name && Some(v.id) != except);
    taken.then(|| format!("{name} already exists."))
}

/// Why `name` cannot name `mode`, or `None`: it needs one, and no other mode of
/// its collection has it (two collections may both have *Dark*).
pub fn mode_name_refusal(table: &Variables, mode: ModeId, name: &str) -> Option<String> {
    if name.is_empty() {
        return Some("A mode needs a name.".into());
    }
    let taken = table
        .collection_of_mode(mode)
        .is_some_and(|c| c.modes.iter().any(|m| m.id != mode && m.name == name));
    taken.then(|| format!("{name} already exists."))
}

/// What a new variable of `kind` holds in every mode, and the stem it is named
/// from. A string starts as a word rather than nothing: an empty string bound to
/// a text's content draws no text at all, which reads as a fault.
pub fn new_variable_default(kind: VarKind) -> (&'static str, Cell) {
    match kind {
        VarKind::Color => ("colour", Cell::Color(Color::WHITE)),
        VarKind::Number => ("number", Cell::Number(0.0)),
        VarKind::Boolean => ("boolean", Cell::Boolean(true)),
        VarKind::String => ("string", Cell::String("Text".into())),
    }
}

/// *New variable* in collection `c`: `name`, or the first free `stem N`, holding
/// `value` (the kind's default when `None`) in every mode, the collection's first
/// mode made when it has none. Answers the ops and the variable.
pub fn add_variable_ops(
    table: &Variables,
    ids: &mut crate::IdSource,
    c: CollectionId,
    kind: VarKind,
    name: Option<&str>,
    value: Option<Cell>,
) -> Result<(Vec<crate::Operation>, VarId), String> {
    if table.collection(c).is_none() {
        return Err("No collection has that id.".into());
    }
    let (stem, default) = new_variable_default(kind);
    let name = match name.map(str::trim) {
        Some(name) => {
            if let Some(why) = name_refusal(table, c, name, None) {
                return Err(why);
            }
            name.to_owned()
        }
        None => {
            let taken: Vec<&str> = table.of_collection(c).map(|v| v.name.as_str()).collect();
            numbered_name(&taken, stem, 1)
        }
    };
    let cell = value.unwrap_or(default);
    if let Some(k) = cell.kind().filter(|k| *k != kind) {
        return Err(format!("A {kind:?} variable cannot hold a {k:?} value.").to_lowercase());
    }
    if cell.target().is_some() {
        return Err("A new variable takes a value, not an alias; set one after.".into());
    }
    let (mut ops, modes) = columns_for_new(table, c, ids.mint_mode());
    let id = ids.mint_var();
    ops.push(crate::Operation::AddVariable {
        var: Variable {
            id,
            name,
            kind,
            cells: modes.into_iter().map(|m| (m, cell.clone())).collect(),
            scope: None,
            origin: None,
            forked: None,
            description: String::new(),
        },
    });
    Ok((ops, id))
}

/// The name a scale from the variable `name` starts with: the name without a
/// last step that is a number, so `blue/500` gives `blue` and `brand` stays.
pub fn scale_stem(name: &str) -> &str {
    match split_name(name) {
        (group, leaf) if !group.is_empty() && leaf.parse::<u32>().is_ok() => group,
        _ => name,
    }
}

/// The step, an index of [`crate::oklch::SCALE_STEPS`], the variable `name`
/// stands at in a scale under `stem`: `blue/500` under `blue` is 500's. `None`
/// for a name that is no step of it.
pub fn named_step(name: &str, stem: &str) -> Option<usize> {
    let (group, leaf) = split_name(name);
    if group != stem.trim() {
        return None;
    }
    let step: u16 = leaf.parse().ok()?;
    crate::oklch::SCALE_STEPS.iter().position(|s| *s == step)
}

/// The step a scale under `stem` from the colour `base` of the variable `name`
/// lands it on unless told otherwise: the step its name stands at, so a scale
/// from `amber/500` keeps it at 500, else the step nearest its lightness.
pub fn scale_anchor(name: &str, stem: &str, base: Color) -> usize {
    named_step(name, stem).unwrap_or_else(|| crate::oklch::nearest_step(base))
}

/// The step a scale keeping `keep` (indices of [`crate::oklch::SCALE_STEPS`])
/// under `stem` must land its source, the variable `name`, on, exact: the step
/// its name stands at, when the scale keeps it. [`scale_ops`] never rewrites
/// the source, so a ramp putting another colour on that step would make a
/// scale other than the one it shows. `None` leaves the anchor free.
pub fn scale_pinned(name: &str, stem: &str, keep: &[usize]) -> Option<usize> {
    named_step(name, stem).filter(|i| keep.contains(i))
}

/// Where a scale from the colour variable `var` comes from: its collection,
/// that collection's default mode, and its colour there. `None` for a
/// variable of another kind or a kit's.
pub fn scale_source(table: &Variables, var: VarId) -> Option<(CollectionId, ModeId, Color)> {
    let v = table.get(var).filter(|v| v.origin.is_none())?;
    if v.kind != VarKind::Color {
        return None;
    }
    let c = table.collection_of(var)?;
    let mode = c.default_mode()?;
    match table.resolve(var, mode)? {
        Value::Color(colour) => Some((c.id, mode, colour)),
        _ => None,
    }
}

/// What *Generate scale* would do in collection `c` under `stem`: each of
/// `steps`' names and the variable already holding it, if one does.
pub fn scale_names(
    table: &Variables,
    c: CollectionId,
    stem: &str,
    steps: &[u16],
) -> Vec<(String, Option<VarId>)> {
    let stem = stem.trim();
    steps
        .iter()
        .map(|s| {
            let name = format!("{stem}/{s}");
            let held = table.by_name_in(c, &name).map(|v| v.id);
            (name, held)
        })
        .collect()
}

/// *Generate scale* in collection `c`: `colours`, each a step of
/// [`crate::oklch::SCALE_STEPS`] and its colour, as the colour variables
/// `stem/<step>` in every mode. A name already holding a colour variable is
/// updated instead, in `only` when given and in every mode otherwise, but for
/// the scale's `source`, which is never rewritten; refused when a name holds
/// another kind or cannot name a variable. Answers the ops, how many variables
/// were made, and the names of those updated.
pub fn scale_ops(
    table: &Variables,
    ids: &mut crate::IdSource,
    c: CollectionId,
    stem: &str,
    colours: &[(u16, Color)],
    only: Option<ModeId>,
    source: Option<VarId>,
) -> Result<(Vec<crate::Operation>, usize, Vec<String>), String> {
    if table.collection(c).is_none() {
        return Err("No collection has that id.".into());
    }
    if stem.trim().is_empty() {
        return Err("A scale needs a name.".into());
    }
    let steps: Vec<u16> = colours.iter().map(|(s, _)| *s).collect();
    let names = scale_names(table, c, stem, &steps);
    let (mut ops, modes) = columns_for_new(table, c, ids.mint_mode());
    let (mut made, mut updated) = (0, Vec::new());
    for ((name, held), (_, colour)) in names.into_iter().zip(colours) {
        if let Some(why) = name_refusal(table, c, &name, held) {
            return Err(why);
        }
        if held.is_some() && held == source {
            continue;
        }
        let Some(id) = held else {
            made += 1;
            ops.push(crate::Operation::AddVariable {
                var: Variable {
                    id: ids.mint_var(),
                    name,
                    kind: VarKind::Color,
                    cells: modes.iter().map(|m| (*m, Cell::Color(*colour))).collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            });
            continue;
        };
        if table.kind_of(id) != Some(VarKind::Color) {
            return Err(format!("{name} is not a colour variable."));
        }
        for m in modes.iter().filter(|m| only.is_none_or(|o| o == **m)) {
            ops.extend(set_cell_ops(table, id, *m, Cell::Color(*colour))?);
        }
        updated.push(name);
    }
    Ok((ops, made, updated))
}

/// The line *Generate scale* says when done: what it made, the variables it
/// updated by name (three at most, else how many), and the names it spans,
/// `first` to `last`.
pub fn scale_said(
    stem: &str,
    made: usize,
    updated: &[String],
    (first, last): (u16, u16),
) -> String {
    let stem = stem.trim();
    let plural = |n: usize| if n == 1 { "variable" } else { "variables" };
    let names = match updated.len() {
        1..=3 => updated.join(", "),
        n => format!("{n} {}", plural(n)),
    };
    let what = match (made, updated.len()) {
        (m, 0) => format!("Made {m} {}", plural(m)),
        (0, _) => format!("Updated {names}"),
        (m, _) => format!("Made {m} {} and updated {names}", plural(m)),
    };
    format!("{what} · {stem}/{first} – {stem}/{last}")
}

/// Why a kit's variable is refused an edit: an update writes it, and nothing
/// the user does.
pub const KIT_READ_ONLY: &str = "A kit's variable is read-only here.";

/// Rename the variable `id`: refused for a kit's and by [`name_refusal`] in its
/// collection, nothing when the name is the one it has.
pub fn rename_variable_ops(
    table: &Variables,
    id: VarId,
    name: &str,
) -> Result<Vec<crate::Operation>, String> {
    let name = name.trim();
    let v = table.get(id).ok_or("No variable has that id.")?;
    if v.origin.is_some() {
        return Err(KIT_READ_ONLY.into());
    }
    let c = table
        .collection_of(id)
        .map_or(table.first_collection().id, |c| c.id);
    if let Some(why) = name_refusal(table, c, name, Some(id)) {
        return Err(why);
    }
    Ok(match v.name == name {
        true => Vec::new(),
        false => vec![crate::Operation::SetVariableName {
            id,
            name: name.to_owned(),
        }],
    })
}

/// *New mode* in collection `c`: `name`, or the first free `Mode N`, a copy of the
/// collection's first mode put last, or its first mode when it has none.
/// Answers the ops and the mode.
pub fn add_mode_ops(
    doc: &crate::Document,
    ids: &mut crate::IdSource,
    c: CollectionId,
    name: Option<&str>,
) -> Result<(Vec<crate::Operation>, ModeId), String> {
    let table = doc.variables();
    let col = table.collection(c).ok_or("No collection has that id.")?;
    let taken: Vec<&str> = col.modes.iter().map(|m| m.name.as_str()).collect();
    let name = match name.map(str::trim) {
        Some("") => return Err("A mode needs a name.".into()),
        Some(n) if taken.contains(&n) => return Err(format!("{n} already exists.")),
        Some(n) => n.to_owned(),
        None => numbered_name(&taken, "Mode", col.modes.len() + 1),
    };
    let id = ids.mint_mode();
    let ops = match col.default_mode() {
        Some(first) => copy_mode_ops(doc, first, id, &name, col.modes.len()),
        // `columns_for_new` names the first mode *Mode 1*.
        None => {
            let mut ops = columns_for_new(table, c, id).0;
            if name != "Mode 1" {
                ops.push(crate::Operation::SetModeName { id, name });
            }
            ops
        }
    };
    Ok((ops, id))
}

/// Set the variable `id`'s value in `mode`: refused for a kit's, a value of
/// another kind, an alias of another kind or one that would loop, and a word a
/// flex variable does not hold; nothing when it holds that value already.
pub fn set_cell_ops(
    table: &Variables,
    id: VarId,
    mode: ModeId,
    cell: Cell,
) -> Result<Vec<crate::Operation>, String> {
    let v = table.get(id).ok_or("No variable has that id.")?;
    if v.origin.is_some() {
        return Err(KIT_READ_ONLY.into());
    }
    if table.collection_of_mode(mode).map(|c| c.id) != table.collection_of(id).map(|c| c.id) {
        return Err("That mode is not one of the variable's collection.".into());
    }
    match &cell {
        Cell::Alias(target) | Cell::Not(target) => {
            let t = table
                .get(*target)
                .ok_or("No variable has the alias's id.")?;
            if t.kind != v.kind {
                return Err(format!("{} is another kind of variable.", t.name));
            }
            if matches!(cell, Cell::Not(_)) && v.kind != VarKind::Boolean {
                return Err("Only a boolean can be another's opposite.".into());
            }
            if table.would_loop(id, mode, *target) {
                return Err(format!(
                    "{} already points to {}. That would loop.",
                    t.name, v.name
                ));
            }
        }
        c if c.kind() != Some(v.kind) => {
            return Err(format!("{} holds another kind of value.", v.name));
        }
        Cell::String(s) => {
            let words = flex_words(v);
            if !words.is_empty() && !words.contains(&s.as_str()) {
                return Err(format!("{} holds {}.", v.name, words.join(", ")));
            }
        }
        _ => {}
    }
    Ok(match v.cells.get(&mode) == Some(&cell) {
        true => Vec::new(),
        false => vec![crate::Operation::SetVariableCell { id, mode, cell }],
    })
}

/// The words a string variable scoped to flex fields may hold, or none for any.
pub fn flex_words(v: &Variable) -> Vec<&'static str> {
    match v.scope {
        Some(s) if v.kind == VarKind::String && holds_its_words(v) && !s.is_empty() => {
            if s.fields().all(Field::needs_scope) {
                s.fields().flat_map(Field::words).collect()
            } else {
                Vec::new()
            }
        }
        _ => Vec::new(),
    }
}

/// Set the frame or page `id`'s mode of collection `c` to `mode`, or back to
/// inheriting it for `None`, its other collections' modes kept; nothing when it
/// already shows that.
pub fn frame_mode_ops(
    doc: &crate::Document,
    id: NodeId,
    c: CollectionId,
    mode: Option<ModeId>,
) -> Result<Vec<crate::Operation>, String> {
    let node = doc.get(id).ok_or("No layer has that id.")?;
    if !doc.is_page(id) && !matches!(node.kind(), crate::NodeKind::Artboard { .. }) {
        return Err("Only a frame or a page picks a mode.".into());
    }
    let table = doc.variables();
    if let Some(m) = mode
        && table.collection_of_mode(m).map(|col| col.id) != Some(c)
    {
        return Err("That mode is not one of the collection's.".into());
    }
    let set = node.modes().to_vec();
    let modes = with_mode(table, &set, ModeOwner::Collection(c), mode);
    Ok(match modes == set {
        true => Vec::new(),
        false => vec![crate::Operation::SetModes { id, modes }],
    })
}
