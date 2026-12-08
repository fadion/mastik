//! The script verbs, which store Luau scripts in the document, and the run of a
//! script against the verbs.

use super::*;

/// The stored script the `script` argument names.
fn own_script(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<crate::script::ScriptId, VerbError> {
    let id: crate::script::ScriptId = a.id("script")?;
    ctx.doc
        .script(id)
        .map(|s| s.id)
        .ok_or_else(|| a.invalid("script", "no script has that id"))
}

/// The `name` argument trimmed, refused when nothing is left.
fn script_name(a: &Args<'_>) -> Result<String, VerbError> {
    let name = a.text("name").map(str::trim).unwrap_or_default();
    if name.is_empty() {
        return Err(a.invalid("name", "a script needs a name"));
    }
    Ok(name.to_owned())
}

/// Answers `add_script`.
pub(super) fn add_script(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let name = script_name(a)?;
    let id = ctx.ids.mint_script();
    let script = crate::script::Script {
        id,
        name,
        source: a.text("source").unwrap_or_default().to_owned(),
    };
    let index = ctx.doc.scripts().len();
    Ok(Done::making(
        vec![Operation::AddScript { script, index }],
        id.0.to_wire(),
    ))
}

/// Answers `set_script`.
pub(super) fn set_script(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_script(ctx, a)?;
    let mut ops = Vec::new();
    if a.get("name").is_some() {
        ops.push(Operation::SetScriptName {
            id,
            name: script_name(a)?,
        });
    }
    if let Some(source) = a.text("source") {
        ops.push(Operation::SetScriptSource {
            id,
            source: source.to_owned(),
        });
    }
    if ops.is_empty() {
        return Err(a.invalid("script", "give a `name` or a `source` to set"));
    }
    Ok(Done::ops(ops))
}

/// Answers `remove_script`.
pub(super) fn remove_script(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_script(ctx, a)?;
    Ok(Done::ops(vec![Operation::RemoveScript { id }]))
}

/// Why a script stopped: the step, counted from 1, and what went wrong there.
#[derive(thiserror::Error, Debug)]
#[error("step {step}: {why}")]
pub struct ScriptError {
    pub step: usize,
    pub why: String,
}

/// Run `script` against `doc`, each step committed before the next reads it: a list
/// of `{ "verb": name, "args": { … }, "as": label }`. A string argument `"@label"`
/// stands for the first thing an earlier step labelled `label` made, a node's wire
/// form or another thing's id ([`Done::made`]), and `"@page"` for the first page; a string
/// starting `@@` is written with one `@`. A step holding any other key is refused.
/// Answers what each step made, in those forms; on a refusal `doc` keeps the steps before it.
pub fn run_script(
    doc: &mut Document,
    ids: &mut IdSource,
    mut lent: Lent<'_>,
    script: &Value,
) -> Result<Vec<Vec<String>>, ScriptError> {
    let fail = |step: usize, why: String| ScriptError { step, why };
    let Value::Array(steps) = script else {
        return Err(fail(0, "a script is a list of steps".into()));
    };
    let mut labels: rustc_hash::FxHashMap<String, String> = rustc_hash::FxHashMap::default();
    labels.insert("page".into(), doc.first_page().to_wire());
    let mut out = Vec::new();
    for (i, step) in steps.iter().enumerate() {
        let n = i + 1;
        // A misspelled `args` would run the verb with none, at its widest.
        if let Some(extra) = step.as_object().and_then(|m| {
            m.keys()
                .find(|k| !["verb", "args", "as"].contains(&k.as_str()))
        }) {
            return Err(fail(n, format!("a step takes no `{extra}`")));
        }
        let verb = step
            .get("verb")
            .and_then(Value::as_str)
            .ok_or_else(|| fail(n, "a step names its `verb`".into()))?;
        let mut args = step.get("args").cloned().unwrap_or(Value::Null);
        substitute(&mut args, &labels).map_err(|why| fail(n, why))?;
        let res = Resolved::rebuild(doc);
        let done = call(
            &mut Ctx {
                doc,
                res: &res,
                ids,
                // A cast, not `as_deref_mut`: it shortens the object lifetime to
                // this step's borrow, which `&mut`'s invariance otherwise forbids.
                images: lent.images.as_mut().map(|s| &mut **s as &mut dyn ImageSink),
                contrast: lent
                    .contrast
                    .as_mut()
                    .map(|p| &mut **p as &mut dyn crate::contrast::Probe),
            },
            verb,
            &args,
        )
        .map_err(|e| fail(n, e.to_string()))?;
        // What the components owe the edit, as an import commits: instances follow
        // their mains and links settle.
        let mut tx = done.tx;
        crate::propagate::owed(doc, &mut tx, ids);
        doc.apply(&tx).map_err(|e| fail(n, e.to_string()))?;
        let made: Vec<String> = done
            .created
            .iter()
            .map(|id| id.to_wire())
            .chain(done.made)
            .collect();
        if let Some(label) = step.get("as").and_then(Value::as_str) {
            let first = made
                .first()
                .ok_or_else(|| fail(n, format!("`{verb}` makes nothing to call `{label}`")))?;
            labels.insert(label.to_owned(), first.clone());
        }
        out.push(made);
    }
    Ok(out)
}

/// Every `"@label"` string in `v` replaced by what its label stands for, and a
/// string starting `@@` by itself less one `@`.
pub fn substitute<S: std::hash::BuildHasher>(
    v: &mut Value,
    labels: &std::collections::HashMap<String, String, S>,
) -> Result<(), String> {
    match v {
        // `@@` escapes a literal `@`.
        Value::String(s) if s.starts_with("@@") => {
            s.remove(0);
        }
        Value::String(s) if s.starts_with('@') => {
            let made = labels
                .get(&s[1..])
                .ok_or_else(|| format!("no earlier step is called `{}`", &s[1..]))?;
            *s = made.clone();
        }
        Value::Array(list) => list.iter_mut().try_for_each(|v| substitute(v, labels))?,
        Value::Object(map) => map.values_mut().try_for_each(|v| substitute(v, labels))?,
        _ => {}
    }
    Ok(())
}
