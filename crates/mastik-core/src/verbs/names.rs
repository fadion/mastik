//! Arguments that name a variable, style, collection, mode, script, table or
//! column by its name, taken as its id before a verb reads them.

use super::*;

/// `args` with each variable, style, collection, mode or script given by its name
/// taken as its id, and a variable's `value` given bare (`"#ff7a1a"`, `16`)
/// written as the cell of the variable's kind.
pub(super) fn by_names(
    doc: &Document,
    verb: &'static Verb,
    args: &Value,
) -> Result<Value, VerbError> {
    let mut args = args.clone();
    let Value::Object(map) = &mut args else {
        return Ok(args);
    };
    for p in verb.params {
        let ParamKind::Id(what) = p.kind else {
            continue;
        };
        let Some(Value::String(name)) = map.get(p.name) else {
            continue;
        };
        if NodeId::from_wire(name).is_some() {
            continue;
        }
        let id = id_named(doc, what, name).map_err(|why| VerbError::Invalid {
            verb: verb.name,
            param: p.name,
            why,
        })?;
        map.insert(p.name.into(), id);
    }
    for p in verb.params {
        let named: fn(&Document, &mut Value) -> Result<(), String> = match p.kind {
            ParamKind::Model("[Reaction]") => reaction_names,
            ParamKind::Model("[Flow]") => flow_names,
            ParamKind::Model("LayerPlay") => play_names,
            ParamKind::Model("PlayExport") => export_names,
            _ => continue,
        };
        let Some(v) = map.get_mut(p.name) else {
            continue;
        };
        // Some clients send a parameter with no schema type as JSON text.
        if let Value::String(s) = v
            && let Ok(parsed) = serde_json::from_str::<Value>(s.trim())
        {
            *v = parsed;
        }
        named(doc, v).map_err(|why| VerbError::Invalid {
            verb: verb.name,
            param: p.name,
            why,
        })?;
    }
    if let Some(value) = map.get("value")
        && !value.is_object()
        && !value.is_null()
        && verb
            .params
            .iter()
            .any(|p| p.kind == ParamKind::Model("Cell"))
    {
        let kind = match map.get("kind").and_then(Value::as_str) {
            Some(k) => Some(k.to_owned()),
            None => map
                .get("variable")
                .and_then(|v| serde_json::from_value::<crate::variable::VarId>(v.clone()).ok())
                .and_then(|id| doc.variables().get(id))
                .and_then(|var| serde_json::to_value(var.kind).ok())
                .and_then(|k| k.as_str().map(str::to_owned)),
        };
        if let Some(kind) = kind {
            let cell = serde_json::json!({ kind: value.clone() });
            map.insert("value".into(), cell);
        }
    }
    Ok(args)
}

/// `field`, a variable, mode or script (`what`) given by its name, as its id.
/// A string shaped like an id (`16:9`) is kept as one when that id exists or
/// nothing has it as a name, since a target may dangle.
fn id_field(doc: &Document, what: &str, field: &mut Value) -> Result<(), String> {
    let Value::String(name) = field else {
        return Ok(());
    };
    if let Some(id) = NodeId::from_wire(name) {
        let items = named_items(doc, what)?;
        let held = |v: &Value| v.as_str().and_then(NodeId::from_wire) == Some(id);
        if items.iter().any(|(_, v)| held(v)) || !items.iter().any(|(n, _)| n == name) {
            return Ok(());
        }
    }
    *field = id_named(doc, what, name)?;
    Ok(())
}

/// The list of reactions `v` with each variable, mode, script, table and column
/// its triggers and actions name by name written as its id, as a top-level id
/// parameter takes a name; or the first that names nothing, by its path.
pub(super) fn reaction_names(doc: &Document, v: &mut Value) -> Result<(), String> {
    for (i, r) in v.as_array_mut().into_iter().flatten().enumerate() {
        if let Some(t) = r.get_mut("trigger") {
            tagged_names(doc, t, &format!("[{i}].trigger"))?;
        }
        if let Some(actions) = r.get_mut("actions") {
            action_names(doc, actions, &format!("[{i}].actions"))?;
        }
    }
    Ok(())
}

/// [`reaction_names`] over a list of actions at `path`, a conditional's too.
fn action_names(doc: &Document, v: &mut Value, path: &str) -> Result<(), String> {
    for (j, a) in v.as_array_mut().into_iter().flatten().enumerate() {
        tagged_names(doc, a, &format!("{path}[{j}]"))?;
    }
    Ok(())
}

/// [`reaction_names`] over one trigger or action at `at`, its kind in any case.
fn tagged_names(doc: &Document, v: &mut Value, at: &str) -> Result<(), String> {
    let Value::Object(map) = v else {
        return Ok(());
    };
    for (kind, body) in map.iter_mut() {
        let Value::Object(fields) = body else {
            continue;
        };
        let at = format!("{at}.{kind}");
        let field = |name: &str| format!("at `{at}.{name}`");
        let what = match plain(kind).as_str() {
            "variablechanges" | "setvariable" => Some(("var", "variable")),
            "setmode" => Some(("mode", "mode")),
            "runscript" => Some(("script", "script")),
            _ => None,
        };
        if let Some((name, what)) = what
            && let Some(f) = fields.get_mut(name)
            && let Err(why) = id_field(doc, what, f)
        {
            // A mode also as `Collection: Mode`, as a flow takes it.
            *f = f
                .as_str()
                .filter(|_| what == "mode")
                .and_then(|s| mode_in_collection(doc, s))
                .ok_or_else(|| format!("{}: {why}", field(name)))?;
        }
        // Cells as a map of column to expression, as a table's row is written.
        if let Some(cells) = fields.get_mut("cells")
            && let Value::Object(map) = cells
        {
            let list = map
                .iter()
                .map(|(column, to)| serde_json::json!({ "column": column, "to": to }))
                .collect();
            *cells = Value::Array(list);
        }
        if let Some(t) = fields.get_mut("table") {
            // As `id_field`: an id-shaped name is an id unless only a name matches.
            if let Value::String(name) = t
                && NodeId::from_wire(name).is_none_or(|id| {
                    doc.data_set(crate::list::DataSetId(id)).is_none()
                        && doc.data_sets().iter().any(|d| d.name == *name)
                })
            {
                let set = tables::find_table(doc, name)
                    .map_err(|why| format!("{}: {why}", field("table")))?;
                *t = serde_json::to_value(set.id).unwrap_or_default();
            }
            let set = serde_json::from_value::<crate::list::DataSetId>(t.clone())
                .ok()
                .and_then(|id| doc.data_set(id));
            for (c, cell) in fields
                .get_mut("cells")
                .and_then(Value::as_array_mut)
                .into_iter()
                .flatten()
                .enumerate()
            {
                if let (Some(set), Some(Value::String(name))) = (set, cell.get("column")) {
                    let column = set
                        .table
                        .columns
                        .iter()
                        .find(|col| col.name == *name)
                        .ok_or_else(|| {
                            format!(
                                "{}: `{}` has no column `{name}`",
                                field(&format!("cells[{c}].column")),
                                set.name
                            )
                        })?;
                    cell["column"] = serde_json::to_value(column.id).unwrap_or_default();
                }
            }
        }
        for (b, branch) in fields
            .get_mut("branches")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(actions) = branch.get_mut("actions") {
                action_names(doc, actions, &format!("{at}.branches[{b}].actions"))?;
            }
        }
        if let Some(otherwise) = fields.get_mut("otherwise") {
            action_names(doc, otherwise, &format!("{at}.otherwise"))?;
        }
    }
    Ok(())
}

/// The list of flows `v` with each starting mode and each starting value's
/// variable given by its name written as its id, `values` written as an object
/// of values by variable taken as its pairs, and a value given bare (`"Fix"`,
/// `true`) written as the cell of its variable's kind.
fn flow_names(doc: &Document, v: &mut Value) -> Result<(), String> {
    for (i, flow) in v.as_array_mut().into_iter().flatten().enumerate() {
        if let Some(values) = flow.get_mut("values")
            && let Value::Object(map) = values
        {
            let pairs = map
                .iter()
                .map(|(var, value)| serde_json::json!([var, value]))
                .collect();
            *values = Value::Array(pairs);
        }
        // A map of collection to mode, read as the `Collection: Mode` that
        // `get_prototype` writes.
        if let Some(modes) = flow.get_mut("modes")
            && let Value::Object(map) = modes
        {
            let named = map
                .iter()
                .map(|(c, m)| match m {
                    Value::String(m) => Value::String(format!("{c}: {m}")),
                    other => other.clone(),
                })
                .collect();
            *modes = Value::Array(named);
        }
        for (m, mode) in flow
            .get_mut("modes")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Err(why) = id_field(doc, "mode", mode) {
                *mode = mode
                    .as_str()
                    .and_then(|s| mode_in_collection(doc, s))
                    .ok_or_else(|| {
                        format!("at `[{i}].modes[{m}]`: {why}; or write `Collection: Mode`")
                    })?;
            }
        }
        for (n, pair) in flow
            .get_mut("values")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
            .enumerate()
        {
            if let Some(var) = pair.get_mut(0) {
                id_field(doc, "variable", var)
                    .map_err(|why| format!("at `[{i}].values[{n}]`: {why}"))?;
            }
            if let Some([var, value]) = pair.as_array_mut().map(Vec::as_mut_slice)
                && let Some(cell) = bare_cell(doc, var, value)
            {
                *value = cell;
            }
        }
    }
    Ok(())
}

/// The HTML export's settings `v` with each flow given by its name written as
/// its id: the flow of that name on the page given, or on any page when the
/// name is the only one of its kind.
fn export_names(doc: &Document, v: &mut Value) -> Result<(), String> {
    if let Some(Value::Array(flows)) = v.get_mut("flows") {
        for (i, f) in flows.iter_mut().enumerate() {
            flow_ref_named(doc, &format!("flows[{i}]"), f)?;
        }
    }
    match v.get_mut("opens") {
        Some(opens) => flow_ref_named(doc, "opens", opens),
        None => Ok(()),
    }
}

/// [`export_names`] over one flow reference `f`, at `at`.
fn flow_ref_named(doc: &Document, at: &str, f: &mut Value) -> Result<(), String> {
    let page = f
        .get("page")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire);
    let Some(Value::String(name)) = f.get("flow") else {
        return Ok(());
    };
    if NodeId::from_wire(name).is_some() {
        return Ok(());
    }
    let hits: Vec<(NodeId, crate::item::ItemId)> = doc
        .pages()
        .iter()
        .filter(|p| page.is_none_or(|id| p.id == id))
        .flat_map(|p| p.flows.iter().map(move |k| (p.id, k)))
        .filter(|(_, k)| k.value.name == *name)
        .map(|(p, k)| (p, k.id))
        .collect();
    let [(on, id)] = hits.as_slice() else {
        let count = match hits.len() {
            0 => "no".to_owned(),
            n => n.to_string(),
        };
        return Err(format!(
            "at `{at}.flow`: {count} flows are named `{name}`; give its id, which `get_prototype` lists"
        ));
    };
    f["flow"] = Value::String(id.0.to_wire());
    if page.is_none() {
        f["page"] = Value::String(on.to_wire());
    }
    Ok(())
}

/// The id of the mode `text` names as `Collection: Mode`, the mode by its name
/// or id within the collection of that name.
fn mode_in_collection(doc: &Document, text: &str) -> Option<Value> {
    let (collection, mode) = text.split_once(':')?;
    let (collection, mode) = (collection.trim(), mode.trim());
    let found: Vec<Value> = doc
        .variables()
        .collections()
        .iter()
        .filter(|c| c.name == collection)
        .flat_map(|c| &c.modes)
        .filter(|m| {
            m.name == mode
                || serde_json::to_value(m.id)
                    .ok()
                    .and_then(|v| v.as_str().map(|s| s == mode))
                    .unwrap_or(false)
        })
        .map(|m| serde_json::to_value(m.id).unwrap_or_default())
        .collect();
    match found.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// A layer's play settings `v` with its input's variable given by its name
/// written as its id.
pub(super) fn play_names(doc: &Document, v: &mut Value) -> Result<(), String> {
    match v.pointer_mut("/input/var") {
        Some(var) => id_field(doc, "variable", var).map_err(|why| format!("at `input.var`: {why}")),
        None => Ok(()),
    }
}

/// `value` given bare (`"#ff7a1a"`, `16`, `true`) as the cell of the kind of the
/// variable `var`; `None` for a value already a cell, or a variable not there.
fn bare_cell(doc: &Document, var: &Value, value: &Value) -> Option<Value> {
    if value.is_object() || value.is_null() {
        return None;
    }
    let kind = serde_json::from_value::<crate::variable::VarId>(var.clone())
        .ok()
        .and_then(|id| doc.variables().get(id))
        .and_then(|var| serde_json::to_value(var.kind).ok())?;
    Some(serde_json::json!({ kind.as_str()?: value.clone() }))
}

/// The id of the `what` (variable, style, collection, mode, script) called `name`, or
/// why there is not exactly one.
pub(super) fn id_named(doc: &Document, what: &str, name: &str) -> Result<Value, String> {
    let named = named_items(doc, what)?;
    let hits: Vec<&Value> = named
        .iter()
        .filter(|(n, _)| n == name)
        .map(|(_, id)| id)
        .collect();
    match hits.as_slice() {
        [id] => Ok((*id).clone()),
        [] => {
            let mut names: Vec<&str> = named.iter().map(|(n, _)| n.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            let more = names.len().saturating_sub(12);
            names.truncate(12);
            let list = match names.is_empty() {
                true => "there are none".to_owned(),
                false if more > 0 => format!("they are `{}` and {more} more", names.join("`, `")),
                false => format!("they are `{}`", names.join("`, `")),
            };
            Err(format!("no {what} has the id or name `{name}`; {list}"))
        }
        _ => Err(format!(
            "{} {what}s are named `{name}`; give its id",
            hits.len()
        )),
    }
}

/// Every `what` (variable, style, collection, mode, script) by name and wire id.
fn named_items(doc: &Document, what: &str) -> Result<Vec<(String, Value)>, String> {
    let vars = doc.variables();
    Ok(match what {
        "variable" => vars
            .iter()
            .map(|v| (v.name.clone(), serde_json::to_value(v.id)))
            .map(|(n, id)| (n, id.unwrap_or_default()))
            .collect(),
        "style" => doc
            .styles()
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    serde_json::to_value(s.id).unwrap_or_default(),
                )
            })
            .collect(),
        "collection" => vars
            .collections()
            .iter()
            .map(|c| {
                (
                    c.name.clone(),
                    serde_json::to_value(c.id).unwrap_or_default(),
                )
            })
            .collect(),
        "mode" => vars
            .modes()
            .map(|m| {
                (
                    m.name.clone(),
                    serde_json::to_value(m.id).unwrap_or_default(),
                )
            })
            .collect(),
        "script" => doc
            .scripts()
            .iter()
            .map(|s| {
                (
                    s.name.clone(),
                    serde_json::to_value(s.id).unwrap_or_default(),
                )
            })
            .collect(),
        _ => return Err(format!("expected a {what}'s id")),
    })
}
