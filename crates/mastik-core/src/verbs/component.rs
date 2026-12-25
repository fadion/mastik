//! The component verbs: mains, instances and their overrides, component sets
//! and their variant properties, and component properties.

use super::*;

/// Component properties as a refusal lists them: each name quoted, with its kind.
fn listed_props(props: Vec<&crate::variant::Property>) -> String {
    props
        .iter()
        .map(|p| {
            let kind = format!("{:?}", p.kind).to_lowercase();
            format!("\"{}\" ({kind})", p.name)
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// The main component or set the `node` argument names, which alone carry a
/// description and a documentation link of their own.
pub(super) fn component_owner(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<NodeId, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let n = node(ctx, id)?;
    match n.component() || n.set().is_some() {
        true => Ok(id),
        false => Err(a.invalid("node", "neither a main component nor a component set")),
    }
}

/// What a variant verb says for a property name that is empty or taken.
const PROP_NAME_TAKEN: &str = "a property needs a name no other property of the set or main has";
/// What a variant verb says for a value name that is empty or taken.
const VALUE_NAME_TAKEN: &str = "a value needs a name no other value of the property has";

/// The component set the `node` argument names: the set, or one of its variants.
fn set_arg(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<NodeId, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    node(ctx, id)?;
    match crate::variant::is_set(ctx.doc, id) {
        true => Ok(id),
        false => crate::variant::set_of(ctx.doc, id)
            .ok_or_else(|| a.invalid("node", "neither a component set nor a variant")),
    }
}

/// The variant property of `set` the `property` argument names, and its place.
fn variant_prop<'d>(
    ctx: &Ctx<'d>,
    a: &Args<'_>,
    set: NodeId,
) -> Result<(usize, &'d crate::variant::VariantProp), VerbError> {
    let vs = node(ctx, set)?
        .set()
        .ok_or_else(|| a.invalid("node", "not in a component set"))?;
    let name = a.text("property").unwrap_or_default();
    vs.props
        .iter()
        .enumerate()
        .find(|(_, p)| p.name == name)
        .ok_or_else(|| {
            let names: Vec<&str> = vs.props.iter().map(|p| p.name.as_str()).collect();
            a.invalid(
                "property",
                format!("the set's properties are {}", names.join(", ")),
            )
        })
}

/// The place of the value of `p` the `value` argument names.
fn variant_value(a: &Args<'_>, p: &crate::variant::VariantProp) -> Result<usize, VerbError> {
    let name = a.text("value").unwrap_or_default();
    p.values.iter().position(|v| v == name).ok_or_else(|| {
        a.invalid(
            "value",
            format!("{}'s values are {}", p.name, p.values.join(", ")),
        )
    })
}

/// The owner of the component property the `property` argument names — the
/// main or set the `node` argument names, or a variant's set — and the property.
/// A showing of nested properties is nameless, and never named here.
fn component_prop(
    ctx: &Ctx<'_>,
    a: &Args<'_>,
) -> Result<(NodeId, Keyed<crate::variant::Property>), VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    node(ctx, id)?;
    let owner = crate::variant::owner_of_main(ctx.doc, id)
        .ok_or_else(|| a.invalid("node", "neither a main component nor a component set"))?;
    let props = node(ctx, owner)?.props();
    let name = a.text("property").unwrap_or_default();
    let named = |p: &&Keyed<crate::variant::Property>| {
        p.kind != crate::variant::PropKind::Nested && !p.name.is_empty()
    };
    props
        .iter()
        .filter(named)
        .find(|p| p.name == name)
        .map(|p| (owner, p.clone()))
        .ok_or_else(|| {
            let names: Vec<&crate::variant::Property> =
                props.iter().filter(named).map(|p| &**p).collect();
            a.invalid(
                "property",
                match names.as_slice() {
                    [] => "it has no component properties".to_owned(),
                    _ => format!("its properties are {}", listed_props(names)),
                },
            )
        })
}

/// What `make_component` says for a rule it refused by.
pub(super) fn not_main(why: crate::component::NotMain) -> &'static str {
    use crate::component::NotMain;
    match why {
        NotMain::Kind => "only a frame or a group can become a component",
        NotMain::Already => "already a component",
        NotMain::Inside => "a component cannot sit inside a component or an instance",
        NotMain::Instance => "an instance cannot become a component; detach it first",
        NotMain::Holds => "a component cannot hold another component or a component set",
        NotMain::SetKind => {
            "a component set holds one kind of layer; its variants are another kind"
        }
        NotMain::List => "a list can't be part of a component; detach it first with `detach_list`",
    }
}

/// Answers `make_component`.
pub(super) fn make_component(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = a.nodes("nodes")?;
    // Keyed layers leave the timeline around them for the new main's, which
    // plays only through instances, so nothing plays them until one is placed.
    let keyed = build::subtree_nodes(ctx.doc, &nodes)
        .into_iter()
        .any(|id| ctx.doc.get(id).is_some_and(|n| !n.tracks().is_empty()));
    match build::make_component(ctx.doc, ctx.res, ctx.ids, &nodes) {
        Ok((tx, main)) if a.bool("leave_instance") == Some(true) => {
            left_instance(ctx, tx, main, keyed)
        }
        Ok((tx, main)) if keyed => Ok(Done::made(tx, vec![main]).saying(
            "its keys now play on the main's own timeline, and a main's timeline plays only \
             through its instances: place one where it should play"
                .into(),
        )),
        Ok((tx, main)) => Ok(Done::made(tx, vec![main])),
        Err(build::MakeError::Nothing) => {
            Err(VerbError::Nothing("no layers to make a component of"))
        }
        Err(build::MakeError::Not(why)) => Err(VerbError::Nothing(not_main(why))),
        Err(build::MakeError::Frame(e)) => {
            one_parent(ctx, a, &build::outermost(ctx.doc, &nodes))?;
            Err(e.into())
        }
    }
}

/// `make_component`'s `leave_instance`: `tx` (which made `main`) followed by
/// [`build::leave_instance`], saying where the main went.
fn left_instance(
    ctx: &mut Ctx<'_>,
    mut tx: Transaction,
    main: NodeId,
    keyed: bool,
) -> Result<Done, VerbError> {
    let mut after = ctx.doc.clone();
    after.apply(&tx).map_err(VerbError::from)?;
    let (left, instance, at) = build::leave_instance(&after, ctx.ids, main).ok_or(
        VerbError::Nothing(
            "`leave_instance` needs layers inside a frame or group; this one already sits on the page",
        ),
    )?;
    tx.0.extend(left.0);
    let mut said = format!(
        "the main moved beside the page's layers, its corner at {}, {}; an instance stands where it was",
        at.x.round(),
        at.y.round()
    );
    if keyed {
        said.push_str(", and plays its keys on the main's own timeline");
    }
    Ok(Done::made(tx, vec![main, instance]).saying(said))
}

/// Answers `create_instance`.
pub(super) fn create_instance(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (main, parent) = (a.node("main")?, a.node("parent")?);
    let m = node(ctx, main)?;
    if !m.component() && m.set().is_none() {
        return Err(a.invalid("main", "not a main component or a set"));
    }
    let count = node(ctx, parent)?.children().len();
    let (mut tx, id) = build::place_instance(ctx.doc, ctx.ids, main, parent, None)
        .ok_or(VerbError::Nothing("the set has no variant to place"))?;
    if let Some(at) = a.index("index") {
        for op in &mut tx.0 {
            if let Operation::InsertSubtree { nodes, index, .. } = op
                && nodes.first().is_some_and(|n| n.id == id)
            {
                *index = at.min(count);
            }
        }
    }
    let note = place_corner(ctx.doc, a, &mut tx, id);
    Ok(super::structure::noting(Done::made(tx, vec![id]), note))
}

/// Answers `detach_instance`.
pub(super) fn detach_instance(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mut roots: Vec<NodeId> = a
        .nodes("nodes")?
        .iter()
        .filter_map(|id| crate::component::instance_root(ctx.doc, *id))
        .collect();
    roots.sort();
    roots.dedup();
    let d = crate::component::detach_all(ctx.doc, ctx.res, &roots);
    if d.tx.0.is_empty() {
        return Err(VerbError::Nothing("none of the layers is in an instance"));
    }
    let said = d.said();
    let done = Done::ops(d.tx.0);
    Ok(match said {
        Some(s) => done.saying(s),
        None => done,
    })
}

/// Answers `swap_instance`.
pub(super) fn swap_instance(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (copy, main) = (a.node("node")?, a.node("main")?);
    // The main it shows already relinks nothing, as the instance card's pick.
    if crate::component::main_of(ctx.doc, copy) == Some(main) {
        return Ok(Done::default());
    }
    // An instance linked straight to a main relinks; a nested copy swaps,
    // carrying its variant values by name, as the instance card does.
    let tx = if crate::swap::can_relink(ctx.doc, copy) {
        crate::swap::can_relink_to(ctx.doc, copy, main)
            .then(|| crate::variant::switch(ctx.doc, copy, main, ctx.ids))
            .flatten()
    } else {
        crate::variant::swap_carrying(ctx.doc, copy, main)
    };
    tx.map(Done::edit).ok_or(VerbError::Nothing(
        "that instance cannot show that main: it must be a main of the same kind",
    ))
}

/// Answers `combine_as_variants`.
pub(super) fn combine_as_variants(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mains = a.nodes("nodes")?;
    for id in &mains {
        let why = match node(ctx, *id)?.component() {
            false => "is not a main component; `make_component` makes it one",
            true if crate::variant::set_of(ctx.doc, *id).is_some() => {
                "is in a component set already"
            }
            true => continue,
        };
        return Err(a.invalid("nodes", format!("`{}` {why}", id.to_wire())));
    }
    if !crate::variant::one_kind(ctx.doc, &mains) {
        return Err(VerbError::Nothing(
            "a component set holds one kind of layer: these mains mix frames and groups",
        ));
    }
    let (tx, set) = crate::variant::combine(ctx.doc, ctx.res, ctx.ids, &mains)?;
    Ok(Done::made(tx, vec![set]))
}

/// Answers `switch_variant`.
pub(super) fn switch_variant(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let root = a.node("node")?;
    let main = crate::component::main_of(ctx.doc, root)
        .ok_or_else(|| a.invalid("node", "not an instance"))?;
    let set = crate::variant::set_of(ctx.doc, main)
        .and_then(|s| ctx.doc.get(s)?.set())
        .ok_or_else(|| a.invalid("node", "its main is in no component set"))?;
    let name = a.text("property").unwrap_or_default();
    let prop = set
        .props
        .iter()
        .position(|p| p.name == name)
        .ok_or_else(|| {
            let names: Vec<&str> = set.props.iter().map(|p| p.name.as_str()).collect();
            a.invalid(
                "property",
                format!("the set's properties are {}", names.join(", ")),
            )
        })?;
    let value = a.text("value").unwrap_or_default();
    let to = crate::variant::switch_target(ctx.doc, main, prop, value)
        .ok_or_else(|| a.invalid("value", "no variant of the set has it"))?;
    if to == main {
        return Ok(Done::default());
    }
    crate::variant::switch(ctx.doc, root, to, ctx.ids)
        .map(Done::edit)
        .ok_or(VerbError::Nothing("that instance cannot switch variants"))
}

/// Answers `define_property`.
pub(super) fn define_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::variant::{Bind, PropKind};
    let node_id = a.node("node")?;
    let n = node(ctx, node_id)?;
    let owner = crate::variant::owner_above(ctx.doc, node_id)
        .ok_or_else(|| a.invalid("node", "not a layer inside a main component"))?;
    let shows = n
        .link
        .filter(|l| ctx.doc.get(*l).is_some_and(|m| m.component));
    let kind = match a.choice("kind") {
        Some("text") if matches!(n.kind(), NodeKind::Text { .. }) => PropKind::Text,
        Some("swap") if shows.is_some() => PropKind::Swap,
        Some("image") if crate::variant::image_of(n).is_some() => PropKind::Image,
        Some("boolean") => PropKind::Boolean,
        _ => {
            return Err(a.invalid(
                "kind",
                "a text property needs a text layer, a swap one a nested instance, an image one a layer with an image fill",
            ));
        }
    };
    let props = ctx
        .doc
        .get(owner)
        .map(|o| o.props().to_vec())
        .unwrap_or_default();
    let (pick, item) = match a.text("property") {
        Some(name) => {
            let p = props
                .iter()
                .find(|p| p.kind == kind && p.name == name)
                .ok_or_else(|| {
                    a.invalid(
                        "property",
                        "the main has no property of that kind by that name",
                    )
                })?;
            (Bind::To(p.id), None)
        }
        None => {
            let item = ctx.ids.mint_item();
            (Bind::New(item), Some(item))
        }
    };
    let filter = shows
        .and_then(|m| ctx.doc.get(m))
        .map(|m| crate::swap::suggested_filter(m.name()))
        .unwrap_or_default();
    // A set's variant properties reserve their names too.
    let reserved = crate::variant::reserved_names(ctx.doc, owner);
    let mut next =
        crate::variant::rebind(&props, &reserved, kind, node_id, pick, n.name(), &filter);
    if let (Some(item), Some(name)) = (item, a.text("name").map(str::trim)) {
        let reserved = reserved.iter().any(|r| r == name);
        if name.is_empty() || reserved || next.iter().any(|p| p.id != item && p.name == name) {
            return Err(a.invalid(
                "name",
                "a property needs a name no other property of the main has",
            ));
        }
        if let Some(p) = next.iter_mut().find(|p| p.id == item) {
            p.value.name = name.to_owned();
        }
    }
    // The name `set_instance_property` takes it by, which `rebind` chose.
    let named = item
        .and_then(|item| next.iter().find(|p| p.id == item))
        .map(|p| format!("named \"{}\"", p.value.name));
    let ops = vec![Operation::SetProperties {
        id: owner,
        props: next,
    }];
    Ok(match item {
        Some(item) => Done {
            said: named,
            ..Done::making(ops, item.0.to_wire())
        },
        None => Done::ops(ops),
    })
}

/// Answers `set_instance_property`.
pub(super) fn set_instance_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::variant::{PropKind, PropValue};
    let root = crate::component::instance_root(ctx.doc, a.node("node")?)
        .ok_or_else(|| a.invalid("node", "not in an instance"))?;
    let name = a.text("property").unwrap_or_default();
    let props = crate::variant::instance_properties(ctx.doc, root);
    let p = props
        .iter()
        .find(|p| p.name == name && p.kind != PropKind::Nested)
        .ok_or_else(|| {
            let names: Vec<&crate::variant::Property> = props
                .iter()
                .map(|p| &**p)
                .filter(|p| !p.name.is_empty() && p.kind != PropKind::Nested)
                .collect();
            a.invalid(
                "property",
                format!("its properties are {}", listed_props(names)),
            )
        })?;
    let v = a.get("value").cloned().unwrap_or(Value::Null);
    let value = match (p.kind, &v) {
        (PropKind::Boolean, Value::Bool(b)) => PropValue::Boolean(*b),
        (PropKind::Text, Value::String(s)) => PropValue::Text(s.clone()),
        (PropKind::Swap, Value::String(_)) => {
            let main = wire(&v).map_err(|why| a.invalid("value", why))?;
            if !ctx.doc.get(main).is_some_and(|m| m.component) {
                return Err(a.invalid("value", "not a main component"));
            }
            let slots = crate::variant::counterparts(ctx.doc, root, p);
            if slots
                .iter()
                .any(|c| !crate::swap::can_swap_to(ctx.doc, *c, main))
            {
                return Err(a.invalid(
                    "value",
                    "the slot cannot show that main: it must be a main of the same kind, not one holding the slot",
                ));
            }
            PropValue::Swap(main)
        }
        // A picture by its id in the document.
        (PropKind::Image, Value::String(s)) => {
            let id = crate::ImageId(s.clone());
            if ctx.doc.image(&id).is_none() {
                return Err(a.invalid("value", "no picture of that id in the document"));
            }
            PropValue::Image(id)
        }
        _ => return Err(a.invalid("value", "not a value of the property's kind")),
    };
    Ok(Done::ops(crate::variant::set_property_detaching(
        ctx.doc,
        &[root],
        p,
        &value,
    )))
}

/// Answers `reset_overrides`.
pub(super) fn reset_overrides(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let scopes: Vec<NodeId> = build::outermost(ctx.doc, &a.nodes("nodes")?)
        .into_iter()
        .filter(|id| crate::component::instance_root(ctx.doc, *id).is_some())
        .collect();
    if scopes.is_empty() {
        return Err(VerbError::Nothing("none of the layers is in an instance"));
    }
    let kind = match a.choice("scope") {
        Some("fields") => crate::reset::Kind::Fields,
        Some("children") => crate::reset::Kind::Children,
        Some("order") => crate::reset::Kind::Order,
        _ => crate::reset::Kind::All,
    };
    nothing_if_empty(
        Transaction(crate::reset::stated(ctx.doc, kind, &scopes, ctx.ids)),
        "nothing here differs from the main component",
    )
}

/// Answers `push_to_main`.
pub(super) fn push_to_main(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::push::{self, Blocked, Kind};
    let id = a.layer(ctx.doc, "node")?;
    let root = crate::component::instance_root(ctx.doc, id)
        .ok_or(VerbError::Nothing("the layer is in no instance"))?;
    match push::blocked(ctx.doc, root) {
        Some(Blocked::Kit) => {
            return Err(VerbError::Nothing(
                "its main comes from a kit — change it in the kit",
            ));
        }
        Some(Blocked::Locked) => {
            return Err(VerbError::Nothing("its main is locked"));
        }
        None => {}
    }
    let kind = match a.choice("scope") {
        Some("properties") => Kind::Properties,
        Some("fields") => Kind::Fields,
        Some("layers") => Kind::Layers,
        Some("order") => Kind::Order,
        Some("removals") => Kind::Removals,
        _ => Kind::All,
    };
    let ops = push::push(ctx.doc, kind, root, ctx.ids);
    if ops.is_empty() {
        return Err(VerbError::Nothing("nothing to push"));
    }
    Ok(Done::ops(ops))
}

/// Answers `add_variant`.
pub(super) fn add_variant(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::variant;
    let id = a.layer(ctx.doc, "node")?;
    let (set, from) = match variant::is_set(ctx.doc, id) {
        true => (id, None),
        false => match variant::set_of(ctx.doc, id) {
            Some(set) => (set, Some(id)),
            None => return Err(a.invalid("node", "neither a set nor a variant")),
        },
    };
    let (tx, new) = variant::add_variant(ctx.doc, ctx.res, ctx.ids, set, from)
        .ok_or(VerbError::Nothing("this set has no variant to copy"))?;
    Ok(Done::made(tx, vec![new]))
}

/// Answers `set_variant_value`.
pub(super) fn set_variant_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let set = crate::variant::set_of(ctx.doc, id)
        .ok_or_else(|| a.invalid("node", "not a variant of a component set"))?;
    let (prop, p) = variant_prop(ctx, a, set)?;
    let value = &p.values[variant_value(a, p)?];
    let mut values = node(ctx, id)?.variant().to_vec();
    if values.get(prop) == Some(value) {
        return Ok(Done::default());
    }
    if let Some(v) = values.get_mut(prop) {
        v.clone_from(value);
    }
    crate::variant::set_values(ctx.doc, id, values)
        .map(Done::edit)
        .ok_or(VerbError::Nothing(
            "the variant's values do not fit its set",
        ))
}

/// Answers `rename_variant_property`.
pub(super) fn rename_variant_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, _) = variant_prop(ctx, a, set)?;
    let name = a.text("name").unwrap_or_default();
    crate::variant::rename_property(ctx.doc, set, prop, name)
        .map(Done::edit)
        .ok_or_else(|| a.invalid("name", PROP_NAME_TAKEN))
}

/// Answers `rename_variant_value`.
pub(super) fn rename_variant_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, p) = variant_prop(ctx, a, set)?;
    let value = variant_value(a, p)?;
    let name = a.text("name").unwrap_or_default();
    crate::variant::rename_value(ctx.doc, set, prop, value, name)
        .map(Done::edit)
        .ok_or_else(|| a.invalid("name", VALUE_NAME_TAKEN))
}

/// Answers `add_variant_property`.
pub(super) fn add_variant_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let vs = node(ctx, set)?.set().cloned().unwrap_or_default();
    let name = match a.text("name") {
        Some(n) => n.to_owned(),
        None => crate::variant::next_property_name(&vs, node(ctx, set)?.props()),
    };
    let value = a.text("value").unwrap_or("Default");
    if value.trim().is_empty() {
        return Err(a.invalid("value", "a value needs a name"));
    }
    crate::variant::add_property(ctx.doc, set, &name, value)
        .map(Done::edit)
        .ok_or_else(|| a.invalid("name", PROP_NAME_TAKEN))
}

/// Answers `add_variant_value`.
pub(super) fn add_variant_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, _) = variant_prop(ctx, a, set)?;
    let value = match a.text("value") {
        Some(v) => v.to_owned(),
        None => {
            let vs = node(ctx, set)?.set().cloned().unwrap_or_default();
            crate::variant::next_value_name(&vs, prop)
        }
    };
    crate::variant::add_value(ctx.doc, set, prop, &value)
        .map(|tx| {
            Done::edit(tx).saying(format!(
                "no variant holds “{value}” yet: `add_variant` copies one, and \
                 `set_variant_value` gives the copy this value"
            ))
        })
        .ok_or_else(|| a.invalid("value", VALUE_NAME_TAKEN))
}

/// Answers `delete_variant_property`.
pub(super) fn delete_variant_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, _) = variant_prop(ctx, a, set)?;
    crate::variant::delete_property(ctx.doc, set, prop)
        .map(Done::edit)
        .ok_or(VerbError::Nothing("a set needs at least one property"))
}

/// Answers `move_variant_value`.
pub(super) fn move_variant_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, p) = variant_prop(ctx, a, set)?;
    let from = variant_value(a, p)?;
    let to = a.index("index").unwrap_or(0);
    if to >= p.values.len() {
        let why = format!(
            "the property has {}",
            plural(p.values.len(), "value", "values")
        );
        return Err(a.invalid("index", why));
    }
    if to == from {
        return Ok(Done::default());
    }
    crate::variant::move_value(ctx.doc, set, prop, from, to)
        .map(Done::edit)
        .ok_or(VerbError::Nothing("that value cannot move there"))
}

/// Answers `delete_variant_value`.
pub(super) fn delete_variant_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, p) = variant_prop(ctx, a, set)?;
    let value = variant_value(a, p)?;
    let gone = crate::variant::using_value(ctx.doc, set, prop, value).len();
    let tx = crate::variant::delete_value(ctx.doc, set, prop, value)
        .ok_or(VerbError::Nothing("a property needs at least one value"))?;
    let done = Done::edit(tx);
    Ok(match gone {
        0 => done,
        n => done.saying(format!("deleted {}", plural(n, "variant", "variants"))),
    })
}

/// Answers `tie_state`.
pub(super) fn tie_state(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let set = set_arg(ctx, a)?;
    let (prop, p) = variant_prop(ctx, a, set)?;
    let value = variant_value(a, p)?;
    let state = a
        .choice("state")
        .map(|w| serde_json::from_value(Value::from(w)))
        .transpose()
        .map_err(|e| a.invalid("state", e))?;
    if p.state_of(&p.values[value]) == state {
        return Ok(Done::default());
    }
    if state.is_some()
        && let Some(why) = crate::variant::why_not_tie(ctx.doc, set, prop, value)
    {
        return Err(a.invalid("value", why));
    }
    crate::variant::tie_state(ctx.doc, set, prop, value, state)
        .map(Done::edit)
        .ok_or_else(|| a.invalid("state", "another value is tied to that state"))
}

/// Answers `show_nested_properties`.
pub(super) fn show_nested_properties(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    let nested = node(ctx, id)?
        .link()
        .and_then(|l| ctx.doc.get(l))
        .is_some_and(|l| l.component());
    if !nested || crate::variant::owner_above(ctx.doc, id).is_none() {
        return Err(a.invalid("node", "not an instance nested inside a main"));
    }
    let on = a.bool("shown").unwrap_or(true);
    Ok(crate::variant::set_shown(ctx.doc, ctx.ids, id, on)
        .map(Done::edit)
        .unwrap_or_default())
}

/// Answers `edit_property`.
pub(super) fn edit_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::variant::{PropKind, Property};
    let (owner, p) = component_prop(ctx, a)?;
    let name = match a.text("name").map(str::trim) {
        Some(n) => {
            let o = node(ctx, owner)?;
            let taken = o.props().iter().any(|q| q.id != p.id && q.name == n)
                || o.set().is_some_and(|s| s.props.iter().any(|v| v.name == n));
            if n.is_empty() || taken {
                return Err(a.invalid("name", PROP_NAME_TAKEN));
            }
            n.to_owned()
        }
        None => p.name.clone(),
    };
    let swap = |param: &'static str| match p.kind {
        PropKind::Swap => Ok(()),
        _ => Err(a.invalid(param, "only a swap property has one")),
    };
    let filter = match a.text("filter") {
        Some(f) => {
            swap("filter")?;
            f.trim().to_owned()
        }
        None => p.filter.clone(),
    };
    let preferred = match a.model_opt::<Vec<String>>("preferred")? {
        Some(list) => {
            swap("preferred")?;
            // What the picker offers the slot, as the card's own picker of
            // preferred mains lists it; each once.
            let slot = p.bound.first().copied().ok_or_else(|| {
                a.invalid(
                    "preferred",
                    "the property is bound to no nested instance yet",
                )
            })?;
            let offered = crate::swap::options(ctx.doc, slot, "", "");
            let mut mains = Vec::new();
            for s in &list {
                let m = NodeId::from_wire(s)
                    .filter(|m| offered.contains(m))
                    .ok_or_else(|| {
                        a.invalid(
                            "preferred",
                            format!("`{s}` is not a main the slot can show"),
                        )
                    })?;
                if !mains.contains(&m) {
                    mains.push(m);
                }
            }
            mains
        }
        None => p.preferred.clone(),
    };
    let next = Property {
        name,
        filter,
        preferred,
        ..p.value.clone()
    };
    if next == p.value {
        return Ok(Done::default());
    }
    crate::variant::edit_property(ctx.doc, owner, p.id, |_| Some(next))
        .map(Done::edit)
        .ok_or(VerbError::Nothing("that property is gone"))
}

/// Answers `delete_property`.
pub(super) fn delete_property(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (owner, p) = component_prop(ctx, a)?;
    crate::variant::edit_property(ctx.doc, owner, p.id, |_| None)
        .map(Done::edit)
        .ok_or(VerbError::Nothing("that property is gone"))
}

/// Answers `duplicate_as_component`.
pub(super) fn duplicate_as_component(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.layer(ctx.doc, "node")?;
    if !node(ctx, id)?.component() && !crate::component::holds_mains(ctx.doc, id) {
        return Err(a.invalid("node", "neither a main component nor a layer holding one"));
    }
    let (Some(nodes), Some(parent)) = (ctx.doc.capture_subtree(id), node(ctx, id)?.parent()) else {
        return Err(VerbError::Nothing("this component cannot be copied"));
    };
    let index = node(ctx, parent)?
        .children()
        .iter()
        .position(|c| *c == id)
        .map(|i| i + 1);
    let offset = kurbo::Vec2::new(a.number("dx").unwrap_or(0.0), a.number("dy").unwrap_or(0.0));
    let (tx, created) = build::insert_subtrees_as(
        ctx.doc,
        ctx.ids,
        &[build::Placement {
            nodes,
            parent,
            index,
        }],
        offset,
        crate::component::MainCopy::NewMain,
    );
    Ok(Done::made(tx, created.into_iter().take(1).collect()))
}
