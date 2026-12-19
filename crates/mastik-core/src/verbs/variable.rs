//! The variable verbs: variables and their values, modes, collections, the
//! modes picked by width, scopes, and fields bound to a variable.

use super::*;

/// The variable the `variable` argument names, the document's own: a kit's is
/// written by an update only.
pub(super) fn own_variable(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<VarId, VerbError> {
    let id: VarId = a.id("variable")?;
    match ctx.doc.variables().get(id) {
        None => Err(a.invalid("variable", "no variable has that id")),
        Some(v) if v.origin.is_some() => {
            Err(a.invalid("variable", "a kit's variable is read-only here"))
        }
        Some(_) => Ok(id),
    }
}

/// The mode the `mode` argument names, the document's own: a kit's is written by
/// an update only.
fn own_mode(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<ModeId, VerbError> {
    let mode: ModeId = a.id("mode")?;
    let table = ctx.doc.variables();
    if table.kit_mode_of(mode).is_some() {
        return Err(a.invalid("mode", "a kit's mode is read-only here"));
    }
    match table.mode(mode) {
        None => Err(a.invalid("mode", "no mode has that id")),
        Some(_) => Ok(mode),
    }
}

/// The collection the `collection` argument names, or `None` when it is not
/// given; refused when no collection has that id.
fn collection_arg(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Option<CollectionId>, VerbError> {
    match a.id_opt::<CollectionId>("collection")? {
        Some(c) if ctx.doc.variables().collection(c).is_none() => {
            Err(a.invalid("collection", "no collection has that id"))
        }
        c => Ok(c),
    }
}

/// The collection the required `collection` argument names.
fn collection_req(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<CollectionId, VerbError> {
    collection_arg(ctx, a)?.ok_or(VerbError::Missing {
        verb: a.verb.name,
        param: "collection",
    })
}

/// `name` trimmed as a collection's, refused when empty or another collection
/// than `own` has it.
fn collection_name(
    ctx: &Ctx<'_>,
    a: &Args<'_>,
    name: &str,
    own: Option<CollectionId>,
) -> Result<String, VerbError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(a.invalid("name", "a collection needs a name"));
    }
    let taken = ctx
        .doc
        .variables()
        .collections()
        .iter()
        .any(|c| Some(c.id) != own && c.name == name);
    match taken {
        true => Err(a.invalid("name", format!("{name} already exists"))),
        false => Ok(name.to_owned()),
    }
}

/// Answers `add_variable`.
pub(super) fn add_variable(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let kind: VarKind = serde_json::from_value(Value::from(a.choice("kind").unwrap_or("color")))
        .map_err(|e| a.invalid("kind", e))?;
    let table = ctx.doc.variables();
    let c = collection_arg(ctx, a)?.unwrap_or(table.first_collection().id);
    let value = a.model_opt::<Cell>("value")?;
    let (ops, id) =
        crate::variable::add_variable_ops(table, ctx.ids, c, kind, a.text("name"), value).map_err(
            |why| {
                // A taken name: the variable already there may be the one wanted.
                let held = a.text("name").and_then(|n| {
                    table
                        .of_collection(c)
                        .find(|v| v.name == n)
                        .map(|v| v.id.0.to_wire())
                });
                match held {
                    Some(id) => a.invalid("name", format!("{why} Its id is `{id}`.")),
                    None => a.invalid("name", why),
                }
            },
        )?;
    Ok(Done::making(ops, id.0.to_wire()))
}

/// Answers `generate_scale`.
pub(super) fn generate_scale(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let table = ctx.doc.variables();
    let id = own_variable(ctx, a)?;
    let (c, _, base) = crate::variable::scale_source(table, id)
        .ok_or_else(|| a.invalid("variable", "not a colour variable"))?;
    let steps = crate::oklch::SCALE_STEPS;
    let count = a.index("steps").unwrap_or(steps.len());
    if !(crate::oklch::SCALE_MIN_STEPS..=steps.len()).contains(&count) {
        return Err(a.invalid("steps", "3 to 11"));
    }
    let keep = crate::oklch::scale_subset(count);
    let name = table.get(id).map(|v| v.name.as_str()).unwrap_or_default();
    let stem = a
        .text("name")
        .unwrap_or_else(|| crate::variable::scale_stem(name))
        .to_owned();
    let anchor = match a.index("anchor") {
        None => crate::oklch::nearest_kept(&keep, crate::variable::scale_anchor(name, &stem, base)),
        Some(s) => keep
            .iter()
            .copied()
            .find(|i| usize::from(steps[*i]) == s)
            .ok_or_else(|| {
                let kept: Vec<String> = keep.iter().map(|i| steps[*i].to_string()).collect();
                a.invalid("anchor", format!("one of {}", kept.join(", ")))
            })?,
    };
    // The source on a step of its own scale keeps its colour there.
    if let Some(at) = crate::variable::scale_pinned(name, &stem, &keep) {
        let why = format!(
            "{name} is this scale's {}, which keeps its colour; leave it out",
            steps[at]
        );
        if anchor != at {
            return Err(a.invalid("anchor", why));
        }
        if a.bool("exact") == Some(false) {
            return Err(a.invalid("exact", why));
        }
    }
    let exact = a.bool("exact").unwrap_or(true);
    let ramp = crate::oklch::scale_kept(base, anchor, exact, &keep);
    let (ops, made, updated) =
        crate::variable::scale_ops(table, ctx.ids, c, &stem, &ramp, None, Some(id))
            .map_err(|why| a.invalid("name", why))?;
    let span = (steps[keep[0]], steps[keep[keep.len() - 1]]);
    let said = crate::variable::scale_said(&stem, made, &updated, span);
    Ok(Done::ops(ops).saying(said))
}

/// Answers `remove_variable`.
pub(super) fn remove_variable(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_variable(ctx, a)?;
    Ok(Done::ops(crate::variable::remove_ops(ctx.doc, &[id])))
}

/// Answers `rename_variable`.
pub(super) fn rename_variable(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_variable(ctx, a)?;
    crate::variable::rename_variable_ops(
        ctx.doc.variables(),
        id,
        a.text("name").unwrap_or_default(),
    )
    .map(Done::ops)
    .map_err(|why| a.invalid("name", why))
}

/// Answers `set_variable_value`.
pub(super) fn set_variable_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_variable(ctx, a)?;
    let only = || match ctx.doc.variables().collection_of(id).map(|c| &c.modes[..]) {
        Some([m]) => Ok(m.id),
        _ => Err(a.invalid(
            "mode",
            "the variable's collection has more than one mode: name one",
        )),
    };
    let mode: ModeId = match a.id_opt("mode")? {
        Some(mode) => mode,
        None => only()?,
    };
    crate::variable::set_cell_ops(ctx.doc.variables(), id, mode, a.model("value")?)
        .map(Done::ops)
        .map_err(|why| a.invalid("value", why))
}

/// Answers `add_mode`.
pub(super) fn add_mode(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let c = collection_arg(ctx, a)?.unwrap_or(ctx.doc.variables().first_collection().id);
    let (ops, id) = crate::variable::add_mode_ops(ctx.doc, ctx.ids, c, a.text("name"))
        .map_err(|why| a.invalid("name", why))?;
    Ok(Done::making(ops, id.0.to_wire()))
}

/// Answers `remove_mode`.
pub(super) fn remove_mode(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mode = own_mode(ctx, a)?;
    Ok(Done::ops(crate::variable::remove_mode_ops(ctx.doc, mode)))
}

/// Answers `rename_mode`.
pub(super) fn rename_mode(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mode = own_mode(ctx, a)?;
    let name = a.text("name").unwrap_or_default().trim();
    if let Some(why) = crate::variable::mode_name_refusal(ctx.doc.variables(), mode, name) {
        return Err(a.invalid("name", why));
    }
    Ok(Done::ops(crate::variable::rename_mode_ops(
        ctx.doc, mode, name,
    )))
}

/// Answers `set_frame_mode`.
pub(super) fn set_frame_mode(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let table = ctx.doc.variables();
    let mode = a.id_opt::<ModeId>("mode")?;
    let c = match (collection_arg(ctx, a)?, mode) {
        (Some(c), _) => c,
        (None, Some(m)) => {
            table
                .collection_of_mode(m)
                .ok_or_else(|| a.invalid("mode", "no mode has that id"))?
                .id
        }
        (None, None) => table.first_collection().id,
    };
    crate::variable::frame_mode_ops(ctx.doc, a.node("node")?, c, mode)
        .map(Done::ops)
        .map_err(|why| a.invalid("node", why))
}

/// Answers `move_mode`.
pub(super) fn move_mode(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mode = own_mode(ctx, a)?;
    let t = ctx.doc.variables();
    let col = t
        .collection_of_mode(mode)
        .ok_or_else(|| a.invalid("mode", "no mode has that id"))?;
    if col.by_width() {
        return Err(a.invalid(
            "mode",
            "a collection picked by width orders its modes by their widths",
        ));
    }
    let to = a.index("index").unwrap_or(0);
    if to >= col.modes.len() {
        let why = format!(
            "the collection has {}",
            plural(col.modes.len(), "mode", "modes")
        );
        return Err(a.invalid("index", why));
    }
    Ok(Done::ops(crate::variable::move_mode_ops(ctx.doc, mode, to)))
}

/// Answers `add_collection`.
pub(super) fn add_collection(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let t = ctx.doc.variables();
    let taken: Vec<&str> = t.collections().iter().map(|c| c.name.as_str()).collect();
    let name = match a.text("name") {
        Some(n) => collection_name(ctx, a, n, None)?,
        None => crate::variable::numbered_name(&taken, "Collection", taken.len() + 1),
    };
    let (id, mode) = (ctx.ids.mint_collection(), ctx.ids.mint_mode());
    let ops = crate::variable::new_collection_ops(id, mode, &name, taken.len());
    Ok(Done::making(ops, id.0.to_wire()))
}

/// Answers `rename_collection`.
pub(super) fn rename_collection(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let c = collection_req(ctx, a)?;
    let name = collection_name(ctx, a, a.text("name").unwrap_or_default(), Some(c))?;
    if ctx
        .doc
        .variables()
        .collection(c)
        .is_some_and(|col| col.name == name)
    {
        return Ok(Done::default());
    }
    Ok(Done::ops(vec![Operation::SetCollectionName {
        id: c,
        name,
    }]))
}

/// Answers `duplicate_collection`.
pub(super) fn duplicate_collection(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let c = collection_req(ctx, a)?;
    let t = ctx.doc.variables();
    let name = match a.text("name") {
        Some(n) => collection_name(ctx, a, n, None)?,
        None => {
            let taken: Vec<&str> = t.collections().iter().map(|c| c.name.as_str()).collect();
            let stem = format!("{} copy", t.collection(c).map_or("", |c| c.name.as_str()));
            match taken.contains(&stem.as_str()) {
                true => crate::variable::numbered_name(&taken, &stem, 2),
                false => stem,
            }
        }
    };
    let ops = crate::variable::duplicate_collection_ops(ctx.doc, c, &name, ctx.ids);
    let made = ops.iter().find_map(|op| match op {
        Operation::AddCollection { collection, .. } => Some(collection.id.0.to_wire()),
        _ => None,
    });
    Ok(match made {
        Some(id) => Done::making(ops, id),
        None => Done::ops(ops),
    })
}

/// Answers `delete_collection`.
pub(super) fn delete_collection(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let c = collection_req(ctx, a)?;
    let ops = crate::variable::remove_collection_ops(ctx.doc, c);
    if ops.is_empty() {
        return Err(VerbError::Nothing("the last collection cannot go"));
    }
    let (_, layers, _) = crate::variable::collection_reach(ctx.doc, c);
    let done = Done::ops(ops);
    Ok(match layers {
        0 => done,
        n => done.saying(format!(
            "{} {} their values",
            plural(n, "layer", "layers"),
            if n == 1 { "keeps" } else { "keep" }
        )),
    })
}

/// Answers `set_by_width`.
pub(super) fn set_by_width(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let c = collection_req(ctx, a)?;
    let ops = crate::variable::by_width_ops(ctx.doc, c, a.bool("on").unwrap_or(true))
        .map_err(|why| a.invalid("collection", why))?;
    let pinned = ops
        .iter()
        .filter(|op| matches!(op, Operation::SetModes { .. }))
        .count();
    let done = Done::ops(ops);
    Ok(match pinned {
        0 => done,
        n => done.saying(format!(
            "{} {} the mode {} drew",
            plural(n, "frame", "frames"),
            if n == 1 { "keeps" } else { "keep" },
            if n == 1 { "it" } else { "they" }
        )),
    })
}

/// Answers `set_breakpoint`.
pub(super) fn set_breakpoint(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mode = own_mode(ctx, a)?;
    let by_width = ctx
        .doc
        .variables()
        .collection_of_mode(mode)
        .is_some_and(|c| c.by_width());
    if !by_width {
        return Err(a.invalid(
            "mode",
            "its collection is not picked by width: `set_by_width` first",
        ));
    }
    crate::variable::breakpoint_ops(ctx.doc, mode, a.number("width").unwrap_or(0.0))
        .map(Done::ops)
        .map_err(|why| a.invalid("width", why))
}

/// Answers `set_width_query`.
pub(super) fn set_width_query(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let n = node(ctx, id)?;
    // As the mode rows offer *By width*: a main, or a frame holding a
    // query of its own that follows no main, so a detached copy can let
    // its main's go.
    if !(n.component() || (n.link().is_none() && !n.queries().is_empty())) {
        return Err(a.invalid(
            "node",
            "only a main component picks modes by its own width: make it a component first",
        ));
    }
    let c = collection_arg(ctx, a)?.unwrap_or(ctx.doc.variables().first_collection().id);
    let on = a.bool("on").unwrap_or(true);
    if on && let Some(why) = crate::variable::why_no_query(ctx.doc, id) {
        return Err(a.invalid("node", why));
    }
    let modes = ctx
        .doc
        .variables()
        .collection(c)
        .map_or(0, |c| c.modes.len());
    if on && modes < 2 {
        return Err(a.invalid(
            "collection",
            "a width picks between two modes or more, and the collection has fewer",
        ));
    }
    crate::variable::query_ops(ctx.doc, id, crate::variable::ModeOwner::Collection(c), on)
        .map(Done::ops)
        .map_err(|why| a.invalid("node", why))
}

/// Answers `set_scope`.
pub(super) fn set_scope(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::variable::{Field, Scope};
    let id = own_variable(ctx, a)?;
    let t = ctx.doc.variables();
    let kind = t.get(id).map(|v| v.kind);
    let scope = match a.model_opt::<Vec<String>>("scope")? {
        None => None,
        // A boolean has no scope: visibility is its one field.
        Some(_) if kind == Some(crate::variable::VarKind::Boolean) => {
            return Err(a.invalid("scope", "A boolean binds visibility only"));
        }
        Some(words) => {
            let mut fields = Vec::new();
            for w in &words {
                let f = Field::from_wire(w)
                    .filter(|f| Some(f.kind()) == kind)
                    .ok_or_else(|| {
                        let ok: Vec<&str> = kind
                            .into_iter()
                            .flat_map(Field::of_kind)
                            .map(Field::wire)
                            .collect();
                        a.invalid("scope", format!("`{w}` is not one of {}", ok.join(", ")))
                    })?;
                fields.push(f);
            }
            if fields.is_empty() {
                return Err(a.invalid(
                    "scope",
                    "a scope names a field at least; leave it out for every field",
                ));
            }
            Some(Scope::of(fields))
        }
    };
    if let Some(held) = crate::variable::scope_held_by(ctx.doc, id, scope) {
        let name = |v| t.get(v).map_or("", |v| v.name.as_str());
        return Err(a.invalid(
            "scope",
            format!(
                "{} reads {} from another collection, so its words cannot change",
                name(held),
                name(id)
            ),
        ));
    }
    let dropped = crate::variable::users_by_field(ctx.doc, id)
        .into_iter()
        .filter(|(f, _)| crate::variable::scope_drops(scope, *f))
        .flat_map(|(_, ids)| ids)
        .collect::<std::collections::BTreeSet<_>>()
        .len();
    let done = Done::ops(crate::variable::scope_ops(ctx.doc, id, scope));
    Ok(match dropped {
        0 => done,
        n => done.saying(format!(
            "{} {} detached",
            plural(n, "layer", "layers"),
            if n == 1 { "was" } else { "were" }
        )),
    })
}

/// Answers `bind_variable`.
pub(super) fn bind_variable(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let field = a.model::<build::BoundField>("field")?;
    if !field.in_range() {
        return Err(a.invalid("field", "no such place in that field"));
    }
    let var = a.id_opt::<VarId>("variable")?;
    if var.is_some_and(|v| ctx.doc.variables().get(v).is_none()) {
        return Err(a.invalid("variable", "no variable has that id"));
    }
    // A page has no eye or opacity control, as `set_visible` and
    // `set_opacity` refuse it; its paint fields reach its shapes.
    let nodes = match field {
        build::BoundField::Visible | build::BoundField::Opacity => a.layers(ctx.doc, "nodes")?,
        _ => a.nodes("nodes")?,
    };
    for id in &nodes {
        node(ctx, *id)?;
    }
    let has_item = |i: usize, stroke: bool| {
        build::paint_targets(ctx.doc, &nodes).iter().any(|id| {
            ctx.doc.get(*id).is_some_and(|n| match stroke {
                true => n.paint().strokes.len() > i,
                false => n.paint().fills.len() > i,
            })
        })
    };
    match field {
        build::BoundField::Fill(i) if !has_item(i, false) => {
            return Err(a.invalid("field", "none of the layers has a fill there"));
        }
        build::BoundField::Stroke(i) if !has_item(i, true) => {
            return Err(a.invalid("field", "none of the layers has a stroke there"));
        }
        _ => {}
    }
    if let Some(v) = var.and_then(|v| ctx.doc.variables().get(v))
        && v.kind != field.kind()
    {
        let why = format!(
            "`{}` is a {} variable; that field binds a {} one",
            v.name,
            v.kind.word(),
            field.kind().word()
        );
        return Err(a.invalid("variable", why));
    }
    Ok(Done::edit(build::bind_field_ops(
        ctx.doc, &nodes, field, var,
    )))
}
