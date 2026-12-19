//! The page verbs: pages added, copied, deleted, moved and marked, their canvas
//! colour, their prototype flows and settings, and ruler guides.

use super::*;

/// One ruler guide as `set_guides` and a tree take it and the snapshot reads it:
/// its axis, its position in its owner's space (world space for a page's), its
/// colour when it has its own, and, to keep a guide that is there, its id.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GuideIn {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    pub axis: crate::guide::GuideAxis,
    pub position: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<peniko::Color>,
}

impl GuideIn {
    /// `g` as a caller reads it.
    pub fn of(g: &crate::guide::Guide) -> Self {
        Self {
            id: Some(g.id.to_wire()),
            axis: g.axis,
            position: g.position,
            color: g.color,
        }
    }
}

/// The ops that leave `owner` with the guides `wanted`: a guide whose `id` it
/// holds moved and recoloured in place, one with none added with a minted id,
/// and the ones not listed removed. An id that names none of the owner's guides,
/// or one of another axis, is refused rather than read as a new guide.
fn guide_ops(
    ctx: &mut Ctx<'_>,
    a: &Args<'_>,
    owner: NodeId,
    wanted: &[GuideIn],
) -> Result<Vec<Operation>, VerbError> {
    use crate::guide::{Guide, GuideId};
    let have: Vec<Guide> = ctx
        .doc
        .guides()
        .iter()
        .filter(|g| g.owner == owner)
        .copied()
        .collect();
    let mut kept = Vec::new();
    let mut adds = Vec::new();
    let mut edits = Vec::new();
    for w in wanted {
        if !w.position.is_finite() {
            return Err(a.invalid("guides", "a position is a number"));
        }
        let Some(wire) = &w.id else {
            let id = GuideId(ctx.ids.mint());
            adds.push(Operation::AddGuide {
                guide: Guide {
                    id,
                    axis: w.axis,
                    position: w.position,
                    color: w.color,
                    owner,
                },
            });
            continue;
        };
        let g = GuideId::from_wire(wire)
            .and_then(|id| have.iter().find(|g| g.id == id))
            .ok_or_else(|| {
                a.invalid(
                    "guides",
                    format!("`{wire}` is none of its guides; leave `id` out to add one"),
                )
            })?;
        if g.axis != w.axis {
            return Err(a.invalid(
                "guides",
                format!("`{wire}` keeps its axis; leave `id` out to add a guide on the other"),
            ));
        }
        if kept.contains(&g.id) {
            return Err(a.invalid("guides", format!("`{wire}` is listed twice")));
        }
        kept.push(g.id);
        if g.position != w.position {
            edits.push(Operation::SetGuidePosition {
                id: g.id,
                position: w.position,
            });
        }
        if g.color != w.color {
            edits.push(Operation::SetGuideColor {
                id: g.id,
                color: w.color,
            });
        }
    }
    let mut ops: Vec<Operation> = have
        .iter()
        .filter(|g| !kept.contains(&g.id))
        .map(|g| Operation::RemoveGuide { id: g.id })
        .collect();
    ops.extend(edits);
    ops.extend(adds);
    Ok(ops)
}

/// A page's `name` trimmed, as the pages list keeps it; an empty one is refused.
pub(super) fn page_name<'n>(a: &Args<'_>, name: &'n str) -> Result<&'n str, VerbError> {
    match name.trim() {
        "" => Err(a.invalid("name", "a page's name is not empty")),
        t => Ok(t),
    }
}

/// Answers `add_page`.
pub(super) fn add_page(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let index = a.index("index").unwrap_or(usize::MAX);
    let name = a
        .text("name")
        .map(|n| page_name(a, n).map(str::to_owned))
        .transpose()?;
    let (tx, id) = crate::page::add(ctx.doc, ctx.ids, index, name, None);
    Ok(Done::made(tx, vec![id]))
}

/// Answers `duplicate_page`.
pub(super) fn duplicate_page(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    let (tx, id) = crate::page::duplicate(ctx.doc, ctx.ids, page)
        .ok_or_else(|| a.invalid("page", "not a page"))?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `delete_page`.
pub(super) fn delete_page(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    crate::page::delete(ctx.doc, page)
        .map(Done::edit)
        .ok_or(VerbError::Nothing("a document keeps at least one page"))
}

/// Answers `move_page`.
pub(super) fn move_page(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    let last = ctx.doc.pages().len() - 1;
    Ok(Done::ops(vec![Operation::MovePage {
        id: page,
        index: a.index("index").unwrap_or(0).min(last),
    }]))
}

/// Answers `set_page_draft`.
pub(super) fn set_page_draft(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    Ok(Done::ops(vec![Operation::SetPageDraft {
        id: page,
        draft: a.bool("draft").unwrap_or(true),
    }]))
}

/// Answers `set_canvas_colour`.
pub(super) fn set_canvas_colour(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    // Nothing lies behind the canvas for an alpha to show.
    let ground = a
        .model_opt::<peniko::Color>("colour")?
        .map(|c| c.with_alpha(1.0));
    Ok(Done::ops(vec![Operation::SetPageGround {
        id: page,
        ground,
    }]))
}

/// Answers `set_flows`.
pub(super) fn set_flows(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    let ids = &mut *ctx.ids;
    let flows: Vec<Keyed<crate::prototype::Flow>> = keyed_arg(a, "flows", "[Flow]", |v| {
        ids_in(v, &mut || ids.mint_item());
        keyed_items_in::<crate::prototype::Flow>("[Flow]", v, "")
    })?;
    if let Some(twice) = crate::item::first_duplicate(&flows) {
        let why = format!("two flows share the id `{}`", twice.0.to_wire());
        return Err(a.invalid("flows", why));
    }
    // A start that is gone is kept, as a target is; one that is there but
    // no frame would never open.
    for (i, f) in flows.iter().enumerate() {
        if ctx
            .doc
            .get(f.start)
            .is_some_and(|n| !matches!(n.kind(), NodeKind::Artboard { .. }))
        {
            let why = format!(
                "at `[{i}].start`: `{}` is no frame; a flow starts on a frame",
                f.start.to_wire()
            );
            return Err(a.invalid("flows", why));
        }
    }
    Ok(Done::ops(vec![Operation::SetFlows { id: page, flows }]))
}

/// Answers `set_page_play`.
pub(super) fn set_page_play(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let page = a.node("page")?;
    if !ctx.doc.is_page(page) {
        return Err(a.invalid("page", "not a page"));
    }
    let play = a.model::<crate::prototype::PagePlay>("play")?;
    if !play.transition.timing.is_usable() {
        return Err(a.invalid("play", UNUSABLE_TIMING));
    }
    // The door keeps a name no preset has (a file may name one); a
    // verb refuses it, since the screen would play as drawn unsaid.
    if let Some(d) = play.device.as_deref()
        && crate::presets::device_size(d).is_none()
    {
        let names: Vec<&str> = crate::presets::FRAME_PRESETS
            .iter()
            .filter(|(g, _)| crate::presets::DEVICE_GROUPS.contains(g))
            .flat_map(|(_, entries)| entries.iter().map(|(n, ..)| *n))
            .collect();
        let why = format!("no device is called `{d}`: one of {}", names.join(", "));
        return Err(a.invalid("play", why));
    }
    Ok(Done::ops(vec![Operation::SetPagePlay { id: page, play }]))
}

/// Answers `set_play_export`.
pub(super) fn set_play_export(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let settings = a.model::<crate::prototype::PlayExport>("settings")?;
    let named = |f: &crate::prototype::FlowRef| {
        ctx.doc
            .page(f.page)
            .is_some_and(|p| p.flows.iter().any(|k| k.id == f.flow))
    };
    let every = || {
        let flows: Vec<String> = ctx
            .doc
            .pages()
            .iter()
            .flat_map(|p| {
                p.flows.iter().map(|k| {
                    let page = p.id.to_wire();
                    format!(
                        "{} ({{page: {page}, flow: {}}})",
                        k.value.name,
                        k.id.0.to_wire()
                    )
                })
            })
            .collect();
        match flows.is_empty() {
            true => "the document has no flows; add one with `set_flows`".to_string(),
            false => format!("its flows are {}", flows.join(", ")),
        }
    };
    if let Some(f) = settings
        .flows
        .iter()
        .chain(&settings.opens)
        .find(|f| !named(f))
    {
        let why = format!(
            "{{page: {}, flow: {}}} is no flow; {}",
            f.page.to_wire(),
            f.flow.0.to_wire(),
            every()
        );
        return Err(a.invalid("settings", why));
    }
    if let Some(o) = &settings.opens
        && !settings.flows.is_empty()
        && !settings.flows.contains(o)
    {
        return Err(a.invalid("settings", "`opens` is a flow `flows` lists"));
    }
    Ok(Done::ops(vec![Operation::SetPlayExport { settings }]))
}

/// Answers `set_guides`.
pub(super) fn set_guides(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let owner = a.node("owner")?;
    let is_frame = node(ctx, owner).is_ok_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }));
    if !ctx.doc.is_page(owner) && !is_frame {
        return Err(a.invalid("owner", "guides belong to a frame or a page"));
    }
    // A chart's parts are remade from its description, and the chart holds no
    // guides, as on the canvas.
    let charted = node(ctx, owner).is_ok_and(|n| n.chart().is_some())
        || crate::chart::owner(ctx.doc, owner).is_some();
    if charted {
        return Err(a.invalid("owner", "a chart holds no guides"));
    }
    let wanted = a.model::<Vec<GuideIn>>("guides")?;
    nothing_if_empty(
        Transaction(guide_ops(ctx, a, owner, &wanted)?),
        "Those are its guides already",
    )
}
