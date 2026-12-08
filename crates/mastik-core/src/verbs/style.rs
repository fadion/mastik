//! The style verbs: styles added, removed, renamed, changed and applied.

use super::*;

/// The layers a style verb's `nodes` names, each checked to exist: a paint
/// slot's [`crate::style::targets`] drops a missing id, which would otherwise
/// answer as done with nothing bound.
fn style_nodes(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Vec<NodeId>, VerbError> {
    let nodes = a.nodes("nodes")?;
    for id in &nodes {
        node(ctx, *id)?;
    }
    Ok(nodes)
}

/// A style's value as a caller writes it: the lists as the single-layer verbs take
/// them, with no item ids, which the verb keys.
#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "lowercase", deny_unknown_fields)]
pub enum StyleInput {
    Fills(Vec<Fill>),
    Strokes(Vec<Stroke>),
    Effects(Vec<Effect>),
    Text(Box<TextStyle>),
    Layout(Box<crate::style::LayoutStyle>),
    /// A chart's options, as `set_chart` writes them whole.
    Chart(Box<crate::chart::Options>),
}

/// `input` as a style holds it, each list position keeping the item id `own`'s
/// list holds there (fresh ids past it, or for a new style), a text style
/// with its colour and language cleared (`style::type_part`), and a chart
/// style with its options' own fields at their defaults (`Options::look`).
fn style_value(ctx: &mut Ctx<'_>, input: StyleInput, own: Option<&StyleValue>) -> StyleValue {
    match (input, own) {
        (StyleInput::Fills(v), Some(StyleValue::Fills(o))) => StyleValue::Fills(rekeyed(ctx, o, v)),
        (StyleInput::Fills(v), _) => StyleValue::Fills(rekeyed(ctx, &[], v)),
        (StyleInput::Strokes(v), Some(StyleValue::Strokes(o))) => {
            StyleValue::Strokes(rekeyed(ctx, o, v))
        }
        (StyleInput::Strokes(v), _) => StyleValue::Strokes(rekeyed(ctx, &[], v)),
        (StyleInput::Effects(v), Some(StyleValue::Effects(o))) => {
            StyleValue::Effects(rekeyed(ctx, o, v))
        }
        (StyleInput::Effects(v), _) => StyleValue::Effects(rekeyed(ctx, &[], v)),
        (StyleInput::Text(t), _) => StyleValue::Text(Box::new(crate::style::type_part(&t))),
        (StyleInput::Layout(l), _) => StyleValue::Layout(l),
        (StyleInput::Chart(o), _) => StyleValue::Chart(Box::new(o.look())),
    }
}

/// The style the `style` argument names, the document's own.
pub(super) fn own_style<'d>(
    ctx: &Ctx<'d>,
    a: &Args<'_>,
) -> Result<&'d crate::style::Style, VerbError> {
    let id: StyleId = a.id("style")?;
    let st = ctx
        .doc
        .styles()
        .get(id)
        .ok_or_else(|| a.invalid("style", "no style has that id"))?;
    if st.origin.is_some() {
        return Err(a.invalid("style", "a kit's style is read-only here"));
    }
    Ok(st)
}

/// Answers `add_style`.
pub(super) fn add_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let value = match (a.model_opt::<StyleInput>("value")?, a.get("from")) {
        (Some(input), None) => style_value(ctx, input, None),
        (None, Some(_)) => {
            let slot = a.choice("slot").map(slot_of).ok_or(VerbError::Missing {
                verb: "add_style",
                param: "slot",
            })?;
            crate::style::value_drawn(ctx.doc, a.node("from")?, slot).ok_or_else(|| {
                a.invalid("from", "it has nothing in that slot to make a style of")
            })?
        }
        _ => {
            return Err(a.invalid("value", "give a `value` or a `from` layer, one of them"));
        }
    };
    let slot = value.slot();
    let styles = ctx.doc.styles();
    let name = match a.text("name").map(str::trim) {
        Some(n) => {
            if let Some(why) = crate::style::name_refusal(styles, slot, n, None) {
                return Err(a.invalid("name", why));
            }
            n.to_owned()
        }
        None => crate::style::free_name(styles, slot, &format!("{} style", slot.title())),
    };
    let id = ctx.ids.mint_style();
    let mut ops = vec![crate::style::add_op(id, &name, value)];
    if a.get("nodes").is_some() {
        ops.extend(
            crate::style::targets(ctx.doc, &style_nodes(ctx, a)?, slot)
                .into_iter()
                .map(|n| crate::style::bind_op(n, slot, Some(id))),
        );
    }
    Ok(Done::making(ops, id.0.to_wire()))
}

/// Answers `remove_style`.
pub(super) fn remove_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = own_style(ctx, a)?.id;
    Ok(Done::ops(crate::style::remove_ops(ctx.doc, &[id])))
}

/// Answers `rename_style`.
pub(super) fn rename_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id: StyleId = a.id("style")?;
    crate::style::rename_ops(ctx.doc.styles(), id, a.text("name").unwrap_or_default())
        .map(Done::ops)
        .map_err(|why| a.invalid("name", why))
}

/// Answers `set_style_value`.
pub(super) fn set_style_value(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let st = own_style(ctx, a)?;
    let (id, own) = (st.id, st.value.clone());
    let value = style_value(ctx, a.model("value")?, Some(&own));
    if value.slot() != own.slot() {
        return Err(a.invalid(
            "value",
            format!(
                "a {} style holds {} only",
                own.slot().title(),
                own.slot().title()
            ),
        ));
    }
    Ok(Done::ops(vec![Operation::SetStyleValue { id, value }]))
}

/// Answers `apply_style`.
pub(super) fn apply_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = style_nodes(ctx, a)?;
    let (style, slot) = match a.id_opt::<StyleId>("style")? {
        Some(id) => {
            let st = ctx
                .doc
                .styles()
                .get(id)
                .ok_or_else(|| a.invalid("style", "no style has that id"))?;
            (Some(id), st.slot())
        }
        None => {
            let slot = a.choice("slot").map(slot_of).ok_or(VerbError::Missing {
                verb: "apply_style",
                param: "slot",
            })?;
            (None, slot)
        }
    };
    let ops = crate::style::targets(ctx.doc, &nodes, slot)
        .into_iter()
        .filter(|n| {
            style.is_some()
                || ctx
                    .doc
                    .get(*n)
                    .is_some_and(|x| x.styles().get(slot).is_some())
        })
        .map(|n| crate::style::bind_op(n, slot, style))
        .collect();
    Ok(Done::ops(ops))
}
