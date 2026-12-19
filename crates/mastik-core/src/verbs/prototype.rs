//! The prototype verbs — a layer's reactions and play settings — and the reading
//! of reactions, flows and play settings as an agent writes them.

use super::*;

/// What `set_page_play` says of a timing the door would refuse.
pub(super) const UNUSABLE_TIMING: &str = "at `play.transition.timing`: a timing's numbers are finite, a spring's positive, and a cubic bezier's x within 0 to 1";

/// The transition a new link on `id`'s page takes, as serde writes it: what an
/// action written without one is given.
pub(super) fn page_transition(doc: &Document, id: NodeId) -> Value {
    let t = doc
        .page_of(id)
        .and_then(|p| doc.page(p))
        .map(|p| p.play.transition)
        .unwrap_or_default();
    serde_json::to_value(t).unwrap_or_default()
}

/// The keyed list parameter `name` of the model `model`, read from its short
/// forms once `prepare` has filled in what the model's serde shape requires and
/// a caller may leave out: an item's id, an action's transition.
pub(super) fn keyed_arg<T: serde::de::DeserializeOwned>(
    a: &Args<'_>,
    name: &'static str,
    model: &str,
    prepare: impl FnOnce(&mut Value) -> Result<(), String>,
) -> Result<T, VerbError> {
    let mut v = a.get(name).cloned().ok_or(VerbError::Missing {
        verb: a.verb.name,
        param: name,
    })?;
    // Some clients send a parameter with no schema type as JSON text.
    if let Value::String(s) = &v
        && let Ok(parsed) = serde_json::from_str::<Value>(s.trim())
    {
        v = parsed;
    }
    loosen_model(model, "", &mut v).map_err(|e| a.invalid(name, e))?;
    prepare(&mut v).map_err(|e| a.invalid(name, e))?;
    let v = settle::<T>(model, v).map_err(|e| a.invalid(name, e))?;
    if let Some(why) = keyed_extra(model, &v) {
        return Err(a.invalid(name, why));
    }
    serde_json::from_value(v).map_err(|e| a.invalid(name, e))
}

/// The first key of an item of the keyed list `v` that its model has no field
/// for, refused listing the fields: `Keyed` flattens its value, which hides such
/// a key from `read_model`'s check, so it would be dropped without a word.
pub(super) fn keyed_extra(model: &str, v: &Value) -> Option<String> {
    let fields = match model {
        "[Flow]" => struct_fields::<crate::prototype::Flow>()?,
        "[Reaction]" => struct_fields::<crate::prototype::Reaction>()?,
        _ => return None,
    };
    v.as_array()?.iter().enumerate().find_map(|(i, item)| {
        let key = item
            .as_object()?
            .keys()
            .find(|k| *k != "id" && !fields.contains(&k.as_str()))?;
        Some(format!(
            "at `[{i}].{key}`: no such field; the fields there are `id`, `{}`",
            fields.join("`, `")
        ))
    })
}

/// An `id` given to each item of the list `v` written without one.
pub(super) fn ids_in(v: &mut Value, mint: &mut dyn FnMut() -> crate::item::ItemId) {
    for item in v.as_array_mut().into_iter().flatten() {
        if let Value::Object(map) = item
            && !map.contains_key("id")
        {
            map.insert(
                "id".into(),
                serde_json::to_value(mint()).unwrap_or_default(),
            );
        }
    }
}

/// Each item of the keyed list `v` (at `path`) settled alone as a `T`, its slips
/// put right, or the first that does not read, by the path inside it: inside a
/// keyed item serde loses that path.
pub(super) fn keyed_items_in<T: serde::de::DeserializeOwned>(
    model: &str,
    v: &mut Value,
    path: &str,
) -> Result<(), String> {
    // First, since an unknown key refused here names the fields there are.
    if let Some(why) = keyed_extra(model, v) {
        return Err(why);
    }
    for (i, item) in v.as_array_mut().into_iter().flatten().enumerate() {
        let Value::Object(map) = item else {
            continue;
        };
        let mut alone = map.clone();
        alone.remove("id");
        let settled = settle::<T>(model, Value::Object(alone))
            .map_err(|e| format!("in `{path}[{i}]`: {e}"))?;
        if let Value::Object(settled) = settled {
            map.extend(settled);
        }
    }
    Ok(())
}

/// A layer's play settings `v` in their serde shape: an `id` for each snap point
/// written without one, which a *Drop* trigger names it by.
pub(super) fn play_in(v: &mut Value, mint: &mut dyn FnMut() -> crate::item::ItemId) {
    if let Some(points) = v.pointer_mut("/follow/points") {
        ids_in(points, mint);
    }
}

/// A layer's play settings `v` with each snap point settled alone, so a point
/// that does not read is refused by the path inside it.
pub(super) fn points_in(v: &mut Value) -> Result<(), String> {
    match v.pointer_mut("/follow/points") {
        Some(points) => {
            keyed_items_in::<crate::prototype::DragPoint>("DragPoint", points, "follow.points")
        }
        None => Ok(()),
    }
}

/// Each prototype action by its name, and whether it carries a transition: what
/// an action written as a bare word, or its kind in another case, is read as.
/// Kept with [`crate::prototype::Action`]'s variants.
const ACTIONS: [(&str, bool); 15] = [
    ("Navigate", true),
    ("Back", false),
    ("OpenOverlay", true),
    ("CloseOverlay", true),
    ("SwapOverlay", true),
    ("ScrollTo", true),
    ("ChangeState", true),
    ("SetVariable", false),
    ("SetMode", false),
    ("Conditional", false),
    ("OpenUrl", false),
    ("RunScript", false),
    ("AddRow", false),
    ("EditRow", false),
    ("DeleteRow", false),
];

/// The list of reactions `v` in its serde shape: an `id` for each reaction and
/// action written without one, its trigger's slips put right, and each action as
/// [`actions_in`] reads it; or the first action that does not read, by its path.
/// `instance` is the one a *Change to* written without its own switches: the
/// layer's ([`crate::prototype::state_instance`]).
pub(super) fn reactions_in(
    v: &mut Value,
    base: &Value,
    instance: Option<&str>,
    mint: &mut dyn FnMut() -> crate::item::ItemId,
) -> Result<(), String> {
    ids_in(v, mint);
    for (i, r) in v.as_array_mut().into_iter().flatten().enumerate() {
        // Settled alone: inside a keyed item serde loses the path a repair needs.
        if let Some(t) = r.get_mut("trigger")
            && let Ok(settled) = settle::<crate::prototype::Trigger>("[Reaction]", t.clone())
        {
            *t = settled;
        }
        if let Some(actions) = r.get_mut("actions") {
            actions_in(actions, &format!("[{i}].actions"), base, instance, mint)?;
        }
    }
    Ok(())
}

/// Each expression in `actions` (at `path`) written with names stored in the id
/// form, as the Prototype tab's fields store it, and refused where a field
/// would refuse it: one that does not read, names what `doc` has none of, or
/// comes to the wrong kind. One in the stored form naming what is gone is left
/// as written: a target may dangle, so a reaction sent back as read is never
/// refused for it.
pub(super) fn exprs_stored(
    doc: &Document,
    actions: &mut [Keyed<crate::prototype::Action>],
    path: &str,
) -> Result<(), String> {
    use crate::prototype::{Action, Reads, VarChange, WhichRow};
    let store = |e: &mut crate::prototype::Expr,
                 want: Option<VarKind>,
                 reads: Reads,
                 at: &str|
     -> Result<(), String> {
        if dangles(doc, e, reads.row()) {
            return Ok(());
        }
        let text = std::mem::take(&mut e.0);
        *e = crate::prototype::expr_stored(doc, &text, want, reads)
            .map_err(|(why, _)| format!("at `{at}`: `{text}`: {why}"))?;
        Ok(())
    };
    // A blank cell is dropped from *Add row*, which leaves an unlisted column
    // empty, as its field drops one; *Edit row* refuses it, as its field does,
    // since play could not evaluate it.
    let cells = |cells: &mut Vec<crate::prototype::CellWrite>, add: bool, reads, at: &str| {
        if add {
            cells.retain(|c| !c.to.0.trim().is_empty());
        }
        cells.iter_mut().enumerate().try_for_each(|(i, c)| {
            let at = format!("{at}.cells[{i}].to");
            if c.to.0.trim().is_empty() {
                return Err(format!(
                    "at `{at}`: a cell is an expression; write \"\" to empty it, or leave its column out"
                ));
            }
            store(&mut c.to, None, reads, &at)
        })
    };
    let row = |row: &mut WhichRow, table, at: &str| match row {
        WhichRow::FirstWhere { when } => store(
            when,
            Some(VarKind::Boolean),
            Reads::Tables(Some(table)),
            &format!("{at}.row.when"),
        ),
        _ => Ok(()),
    };
    for (j, k) in actions.iter_mut().enumerate() {
        let at = format!("{path}[{j}]");
        match &mut k.value {
            Action::SetVariable {
                var,
                change: VarChange::Set { to },
            } => {
                let want = doc.variables().get(*var).map(|v| v.kind);
                store(to, want, Reads::Tables(None), &format!("{at}.to"))?;
            }
            Action::Conditional {
                branches,
                otherwise,
            } => {
                for (b, branch) in branches.iter_mut().enumerate() {
                    let here = format!("{at}.branches[{b}]");
                    store(
                        &mut branch.when,
                        Some(VarKind::Boolean),
                        Reads::Tables(None),
                        &format!("{here}.when"),
                    )?;
                    exprs_stored(doc, &mut branch.actions, &format!("{here}.actions"))?;
                }
                exprs_stored(doc, otherwise, &format!("{at}.otherwise"))?;
            }
            Action::AddRow { cells: c, .. } => cells(c, true, Reads::Tables(None), &at)?,
            Action::EditRow {
                table,
                row: r,
                cells: c,
            } => {
                row(r, *table, &at)?;
                cells(c, false, Reads::Tables(Some(*table)), &at)?;
            }
            Action::DeleteRow { table, row: r } => row(r, *table, &at)?,
            _ => {}
        }
    }
    Ok(())
}

/// What a reaction's checks read of a layer it names: the same whether the
/// layer is in the document or in a tree on its way in.
#[derive(Clone, Copy)]
pub(super) struct Target {
    pub(super) frame: bool,
    pub(super) instance: bool,
    pub(super) main: bool,
    pub(super) scrolls: bool,
}

impl Target {
    pub(super) fn of(n: &crate::node::Node) -> Self {
        let frame = matches!(n.kind(), NodeKind::Artboard { .. });
        Self {
            frame,
            instance: n.link().is_some(),
            main: n.component,
            scrolls: frame && n.play().scroll != crate::prototype::ScrollAxis::None,
        }
    }
}

/// Each action in `actions` (at `path`) whose target is there but would never
/// play refused: a screen action going to a layer that is no frame, *Change to*
/// switching a layer that is no instance or main, or to one that is no main. A
/// target `layer` does not know is let through, since targets dangle.
pub(super) fn targets_checked(
    layer: &dyn Fn(NodeId) -> Option<Target>,
    actions: &[Keyed<crate::prototype::Action>],
    path: &str,
) -> Result<(), String> {
    use crate::prototype::Action;
    for (j, k) in actions.iter().enumerate() {
        let at = format!("{path}[{j}]");
        let frame = |id: NodeId, field: &str| match layer(id) {
            Some(t) if !t.frame => Err(format!(
                "at `{at}.{field}`: `{}` is no frame; a screen action goes to a frame",
                id.to_wire()
            )),
            _ => Ok(()),
        };
        match &k.value {
            Action::Navigate { to, .. } => frame(*to, "Navigate.to")?,
            Action::OpenOverlay { overlay, .. } => frame(*overlay, "OpenOverlay.overlay")?,
            Action::SwapOverlay { overlay, .. } => frame(*overlay, "SwapOverlay.overlay")?,
            Action::ChangeState { instance, to, .. } => {
                if layer(*instance).is_some_and(|t| !t.instance && !t.main) {
                    return Err(format!(
                        "at `{at}.ChangeState.instance`: `{}` is no instance; Change to switches an instance to another variant",
                        instance.to_wire()
                    ));
                }
                if layer(*to).is_some_and(|t| !t.main) {
                    return Err(format!(
                        "at `{at}.ChangeState.to`: `{}` is no component main; Change to switches to a variant of the instance's set",
                        to.to_wire()
                    ));
                }
            }
            Action::Conditional {
                branches,
                otherwise,
            } => {
                for (b, branch) in branches.iter().enumerate() {
                    targets_checked(
                        layer,
                        &branch.actions,
                        &format!("{at}.branches[{b}].actions"),
                    )?;
                }
                targets_checked(layer, otherwise, &format!("{at}.otherwise"))?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// The furthest point a *When scrolled past* trigger is set at, as the
/// Prototype tab holds it.
pub(super) const MAX_SCROLL_POINT: f64 = 100_000.0;

/// `trigger` (at `path`) refused where it would never fire: *When scrolled
/// past* watching a layer that is there but does not scroll, or at a point
/// outside `0..=MAX_SCROLL_POINT`, which no scroll offset reaches.
pub(super) fn trigger_checked(
    layer: &dyn Fn(NodeId) -> Option<Target>,
    trigger: &crate::prototype::Trigger,
    path: &str,
) -> Result<(), String> {
    if let crate::prototype::Trigger::ScrollPast { frame, at, .. } = trigger {
        if !(0.0..=MAX_SCROLL_POINT).contains(at) {
            return Err(format!(
                "at `{path}.ScrollPast.at`: {at} is no scroll point; a frame scrolls from 0 to {MAX_SCROLL_POINT}"
            ));
        }
        if layer(*frame).is_some_and(|t| !t.scrolls) {
            return Err(format!(
                "at `{path}.ScrollPast.frame`: `{}` does not scroll; set its `play.scroll` first",
                frame.to_wire()
            ));
        }
    }
    Ok(())
}

/// Whether `e`, in the stored form, reads a variable, table or column `doc` no
/// longer has, `row` being the table a `{row.…}` reads.
fn dangles(
    doc: &Document,
    e: &crate::prototype::Expr,
    row: Option<crate::list::DataSetId>,
) -> bool {
    use crate::prototype::expr::{Ref, Unread, table_kind};
    let gone = |r: &Ref| match r {
        Ref::Var(v) => doc.variables().get(*v).is_none(),
        r => matches!(table_kind(doc.data_sets(), row, r), Err(Unread::Missing)),
    };
    e.check().is_ok() && e.refs().iter().any(gone)
}

/// Each expression in `actions` written with names, as the Prototype tab's
/// fields show it, each read against the row [`exprs_stored`] stores it with: the
/// inverse of that store, so what is read writes back as it was. One that
/// [`dangles`] stays whole in the stored form, which the store lets through; a
/// name two variables share stays its id.
pub(super) fn exprs_shown(doc: &Document, actions: &mut [Keyed<crate::prototype::Action>]) {
    use crate::prototype::{Action, VarChange, WhichRow, expr_shown};
    let show = |e: &mut crate::prototype::Expr, row| {
        if !dangles(doc, e, row) {
            *e = crate::prototype::Expr(expr_shown(doc, e, row));
        }
    };
    let which = |r: &mut WhichRow, table| {
        if let WhichRow::FirstWhere { when } = r {
            show(when, Some(table));
        }
    };
    for k in actions {
        match &mut k.value {
            Action::SetVariable {
                change: VarChange::Set { to },
                ..
            } => show(to, None),
            Action::Conditional {
                branches,
                otherwise,
            } => {
                for b in branches.iter_mut() {
                    show(&mut b.when, None);
                    exprs_shown(doc, &mut b.actions);
                }
                exprs_shown(doc, otherwise);
            }
            Action::AddRow { cells, .. } => cells.iter_mut().for_each(|c| show(&mut c.to, None)),
            Action::EditRow { table, row, cells } => {
                which(row, *table);
                cells.iter_mut().for_each(|c| show(&mut c.to, Some(*table)));
            }
            Action::DeleteRow { table, row } => which(row, *table),
            _ => {}
        }
    }
}

/// The list of actions `v`, at `path` in the list of reactions, in its serde
/// shape: a bare word as its kind (`"Back"`), the kind in any case, an `id`
/// where none is written, a transition written as its kind alone or in part
/// completed from `base`, each action's slips put right as [`settle`] puts them,
/// and the actions a conditional nests likewise. A *Change to* written without an
/// instance switches `instance`, and one written without a transition smart
/// animates at `base`'s timing, since a state change goes no way.
fn actions_in(
    v: &mut Value,
    path: &str,
    base: &Value,
    instance: Option<&str>,
    mint: &mut dyn FnMut() -> crate::item::ItemId,
) -> Result<(), String> {
    for (j, item) in v.as_array_mut().into_iter().flatten().enumerate() {
        let at = format!("{path}[{j}]");
        if let Value::String(word) = item {
            *item = Value::Object(Map::from_iter([(word.clone(), Value::Null)]));
        }
        let Value::Object(map) = item else { continue };
        let id = map
            .remove("id")
            .unwrap_or_else(|| serde_json::to_value(mint()).unwrap_or_default());
        let written = map.keys().next().cloned();
        if let Some(written) = written
            && let Some((name, moves)) = ACTIONS.iter().find(|(n, _)| plain(n) == plain(&written))
        {
            let mut body = map.remove(&written).unwrap_or(Value::Null);
            if *moves && body.is_null() {
                body = Value::Object(Map::new());
            }
            if let Value::Object(fields) = &mut body {
                let state = *name == "ChangeState";
                if *moves {
                    let given = fields.remove("transition");
                    let mut base = base.clone();
                    if state && let Value::Object(b) = &mut base {
                        b.insert("kind".into(), Value::String("SmartAnimate".into()));
                        b.insert("direction".into(), Value::String("None".into()));
                    }
                    fields.insert("transition".into(), transition_in(given, &base));
                }
                if state
                    && !fields.contains_key("instance")
                    && let Some(own) = instance
                {
                    fields.insert("instance".into(), Value::String(own.into()));
                }
                for (b, branch) in fields
                    .get_mut("branches")
                    .and_then(Value::as_array_mut)
                    .into_iter()
                    .flatten()
                    .enumerate()
                {
                    if let Some(nested) = branch.get_mut("actions") {
                        let inner = format!("{at}.Conditional.branches[{b}].actions");
                        actions_in(nested, &inner, base, instance, mint)?;
                    }
                }
                if let Some(nested) = fields.get_mut("otherwise") {
                    let inner = format!("{at}.Conditional.otherwise");
                    actions_in(nested, &inner, base, instance, mint)?;
                }
            }
            map.insert((*name).into(), body);
        }
        // Settled alone, as a trigger is; a conditional's own keyed lists are
        // settled above.
        let settled = settle::<crate::prototype::Action>("[Reaction]", Value::Object(map.clone()))
            .map_err(|e| format!("in `{at}`: {e}"))?;
        if let Value::Object(settled) = settled {
            *map = settled;
        }
        map.insert("id".into(), id);
    }
    Ok(())
}

/// A transition as written, completed from `base`: left out it is `base`, a word
/// is its kind, and an object's missing fields are `base`'s — except that a smart
/// animate named by its kind without a direction takes none, so its new layers
/// fade, as the prototype mode picks it. An object naming no kind keeps the
/// base's side too.
pub(super) fn transition_in(given: Option<Value>, base: &Value) -> Value {
    let smart_without_side = |t: &mut Map<String, Value>, named: bool| {
        let smart = t
            .get("kind")
            .and_then(Value::as_str)
            .is_some_and(|k| k.eq_ignore_ascii_case("smartanimate"));
        if smart && !named {
            t.insert("direction".into(), Value::String("None".into()));
        }
    };
    match (given, base) {
        (None | Some(Value::Null), _) => base.clone(),
        (Some(Value::String(kind)), Value::Object(b)) => {
            let mut t = b.clone();
            t.insert("kind".into(), Value::String(kind));
            smart_without_side(&mut t, false);
            Value::Object(t)
        }
        (Some(Value::Object(fields)), Value::Object(b)) => {
            let named = fields.contains_key("direction") || !fields.contains_key("kind");
            let mut t = b.clone();
            t.extend(fields);
            smart_without_side(&mut t, named);
            Value::Object(t)
        }
        (Some(other), _) => other,
    }
}

/// Answers `set_reactions`.
pub(super) fn set_reactions(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mut ops = Vec::new();
    for id in existing_layers(ctx, a)? {
        let base = page_transition(ctx.doc, id);
        let state = crate::prototype::state_instance(ctx.doc, id).map(|s| s.to_wire());
        let ids = &mut *ctx.ids;
        let mut reactions: Vec<Keyed<crate::prototype::Reaction>> =
            keyed_arg(a, "reactions", "[Reaction]", |v| {
                reactions_in(v, &base, state.as_deref(), &mut || ids.mint_item())
            })?;
        for (i, r) in reactions.iter_mut().enumerate() {
            let at = format!("reactions[{i}].actions");
            let layer = |id| ctx.doc.get(id).map(Target::of);
            exprs_stored(ctx.doc, &mut r.value.actions, &at)
                .and_then(|()| targets_checked(&layer, &r.value.actions, &at))
                .and_then(|()| {
                    trigger_checked(&layer, &r.value.trigger, &format!("reactions[{i}].trigger"))
                })
                .map_err(|why| a.invalid("reactions", why))?;
        }
        if let Some(twice) = crate::item::first_duplicate(&reactions) {
            let why = format!("two reactions share the id `{}`", twice.0.to_wire());
            return Err(a.invalid("reactions", why));
        }
        let own = node(ctx, id)?.reactions().to_vec();
        let ids = &mut *ctx.ids;
        crate::prototype::moved_actions_reminted(&own, &mut reactions, &mut || ids.mint_item());
        for (i, r) in reactions.iter().enumerate() {
            crate::prototype::check(std::slice::from_ref(r))
                .map_err(|e| a.invalid("reactions", format!("at `reactions[{i}]`: {e}")))?;
        }
        // Each reaction passed alone: what is left is an action id two
        // reactions share.
        crate::prototype::check(&reactions).map_err(|e| a.invalid("reactions", e.to_string()))?;
        ops.push(Operation::SetReactions { id, reactions });
    }
    Ok(Done::ops(ops))
}

/// Answers `copy_reactions`.
pub(super) fn copy_reactions(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let from = a.layer(ctx.doc, "from")?;
    let copied: Vec<crate::prototype::Reaction> = ctx
        .doc
        .get(from)
        .map(|n| n.reactions().iter().map(|k| k.value.clone()).collect())
        .unwrap_or_default();
    if copied.is_empty() {
        return Err(VerbError::Nothing("the layer has no reactions to copy"));
    }
    let mut ops = Vec::new();
    let origin = crate::prototype::CopiedFrom::of(ctx.doc, from);
    for id in existing_layers(ctx, a)? {
        if id == from {
            continue;
        }
        let ids = &mut *ctx.ids;
        let reactions =
            crate::prototype::pasted(ctx.doc, &origin, id, &copied, &mut || ids.mint_item())
                .map_err(|why| a.invalid("nodes", why.in_doc(ctx.doc)))?;
        ops.push(Operation::SetReactions { id, reactions });
    }
    Ok(Done::ops(ops))
}

/// Answers `set_play`.
pub(super) fn set_play(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = &mut *ctx.ids;
    let play: crate::prototype::LayerPlay = keyed_arg(a, "play", "LayerPlay", |v| {
        play_in(v, &mut || ids.mint_item());
        points_in(v)
    })?;
    let ops = existing_layers(ctx, a)?
        .into_iter()
        .map(|id| Operation::SetPlay {
            id,
            play: play.clone(),
        })
        .collect();
    Ok(Done::ops(ops))
}
