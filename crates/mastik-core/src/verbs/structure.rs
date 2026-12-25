//! The structure verbs: layers created, imported, deleted, copied, moved,
//! restacked, grouped and framed.

use super::*;

/// Move `id`, which `tx` inserts, so its box's left and top land on the verb's
/// `x` and `y`, measured as `edit::position_of` does; an edge not given stays
/// where it is. Where the parent's layout places the layer the place is left out,
/// and the note saying so is answered.
pub(super) fn place_corner(
    doc: &Document,
    a: &Args<'_>,
    tx: &mut Transaction,
    id: NodeId,
) -> Option<String> {
    let (x, y) = (a.number("x"), a.number("y"));
    if let Some(note) = laid_out_place(doc, a, tx, id) {
        return Some(note);
    }
    if (x.is_some() || y.is_some())
        && let Some(op) = build::cornered_at(doc, tx, id, x, y)
    {
        tx.0.push(op);
    }
    None
}

/// [`build::placed_past_groups`] at the verb's `x` and `y`, 0 unless given.
pub(super) fn place_past_groups(
    ctx: &Ctx<'_>,
    a: &Args<'_>,
    tx: &mut Transaction,
    id: NodeId,
    parent: NodeId,
) {
    let at = kurbo::Point::new(a.number("x").unwrap_or(0.0), a.number("y").unwrap_or(0.0));
    build::placed_past_groups(ctx.doc, ctx.res, tx, id, parent, at);
}

/// What the answer says when the verb gives `x` or `y` to `id`, which `tx`
/// inserts, and the parent's layout places it, which would drop the place unsaid.
fn laid_out_place(doc: &Document, a: &Args<'_>, tx: &Transaction, id: NodeId) -> Option<String> {
    if a.number("x").is_none() && a.number("y").is_none() {
        return None;
    }
    let mut scratch = doc.clone();
    (scratch.apply(tx).is_ok() && build::is_flex_item(&scratch, id)).then(|| {
        "`x` and `y` were left out: the parent's layout places the new layer, by its \
         `index`; pin it with `set_insets` to take it out of the layout"
            .to_owned()
    })
}

/// `done`, saying `note` too where there is one.
pub(super) fn noting(mut done: Done, note: Option<String>) -> Done {
    if let Some(note) = note {
        done.said = Some(match done.said.take() {
            Some(said) => format!("{said}. {note}"),
            None => note,
        });
    }
    done
}

/// Answers `create_node`.
pub(super) fn create_node(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let parent = a.node("parent")?;
    let count = node(ctx, parent)?.children().len();
    let id = ctx.ids.mint();
    let mut tx = Transaction(vec![Operation::CreateNode {
        id,
        parent,
        index: a.index("index").unwrap_or(count).min(count),
        kind: a.model::<NodeKind>("kind")?,
        transform: a.model_opt::<Affine>("transform")?,
        name: a.text("name").map(str::to_owned),
    }]);
    let note = place_corner(ctx.doc, a, &mut tx, id);
    Ok(noting(Done::made(tx, vec![id]), note))
}

/// Answers `create_text`.
pub(super) fn create_text(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let parent = a.node("parent")?;
    let count = node(ctx, parent)?.children().len();
    let wrap = a.number("width");
    if wrap.is_some_and(|w| w <= 0.0) {
        return Err(a.invalid("width", "a width is more than 0"));
    }
    let (kind, _, offset) = crate::edit::text_layer_kind(
        a.text("text").unwrap_or_default(),
        crate::TextParts::default(),
        wrap,
    );
    let at = kurbo::Vec2::new(a.number("x").unwrap_or(0.0), a.number("y").unwrap_or(0.0));
    let id = ctx.ids.mint();
    let mut tx = Transaction(vec![Operation::CreateNode {
        id,
        parent,
        index: a.index("index").unwrap_or(count).min(count),
        kind,
        transform: Some(Affine::translate(at - offset)),
        name: a.text("name").map(str::to_owned),
    }]);
    place_past_groups(ctx, a, &mut tx, id, parent);
    let note = laid_out_place(ctx.doc, a, &tx, id);
    Ok(noting(Done::made(tx, vec![id]), note))
}

/// Answers `delete_node`.
pub(super) fn delete_node(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = a.nodes("nodes")?;
    // A missing layer is refused here; every layer that exists is
    // deleted, so the edit is never empty.
    for id in &ids {
        node(ctx, *id)?;
    }
    Ok(Done::edit(build::delete(ctx.doc, &ids)).saying_stranded(ctx.doc))
}

/// Answers `duplicate`.
pub(super) fn duplicate(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let offset = kurbo::Vec2::new(a.number("dx").unwrap_or(0.0), a.number("dy").unwrap_or(0.0));
    let nodes = a.nodes("nodes")?;
    let (tx, created) = build::duplicate(ctx.doc, ctx.ids, &nodes, offset);
    if created.is_empty() {
        return Err(VerbError::Nothing("none of the layers can be copied"));
    }
    // A main's copy is an instance; one in a set is no variant, which
    // agents expected.
    let main = nodes
        .iter()
        .any(|n| ctx.doc.get(*n).is_some_and(|n| n.component()));
    let done = Done::made(tx, created);
    Ok(match main {
        true => done.saying(
            "a main's copy is an instance of it: `add_variant` copies a variant as a new \
             one, and `duplicate_as_component` copies a main as a main"
                .into(),
        ),
        false => done,
    })
}

/// Answers `insert_subtree`.
pub(super) fn insert_subtree(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let parent = a.node("parent")?;
    let count = node(ctx, parent)?.children().len();
    let index = a.index("index").unwrap_or(count).min(count);
    let mut raw = a.get("tree").cloned().ok_or(VerbError::Missing {
        verb: a.verb.name,
        param: "tree",
    })?;
    if let Value::String(s) = &raw
        && let Ok(parsed) = serde_json::from_str::<Value>(s)
    {
        raw = parsed;
    }
    let auto = frame_writes_auto(&raw);
    expand_like(ctx.doc, &mut raw).map_err(|why| a.invalid("tree", why))?;
    expand_copies(ctx.doc, &mut raw);
    loose::loosen("tree", &mut raw);
    let raw = settle::<Tree>("Tree", raw).map_err(|why| a.invalid("tree", why))?;
    let tree: Tree = serde_json::from_value(raw).map_err(|e| a.invalid("tree", e))?;
    let mut done = Done::default();
    let mut minted = Minted::default();
    mint_tree(ctx.ids, &tree, &mut done.created, &mut minted);
    let created = done.created.clone();
    let mut late = Late::new();
    let mut ids = created.iter();
    tree_ops(
        ctx, a, &tree, parent, index, &mut ids, &minted, &mut done, &mut late,
    )?;
    tree_reactions_checked(ctx.doc, a, &tree, &minted, &late)?;
    list_fills_onto_new_props(ctx.doc, &minted, &mut late);
    copies_keep_source_items(ctx.doc, &mut done.tx.0, &late, ctx.ids);
    done.tx.0.extend(late);
    if auto {
        done = done.saying(super::layout::FRAME_AUTO.into());
    }
    if let Some(&root) = done.created.first() {
        let note = place_corner(ctx.doc, a, &mut done.tx, root);
        done = noting(done, note);
        // The notes below say places in the parent's own coordinates, which the
        // tree is written in.
        let (x, y) = (a.number("x"), a.number("y"));
        let asked = crate::edit::reference_in(ctx.doc, ctx.res, parent)
            * kurbo::Point::new(x.unwrap_or(0.0), y.unwrap_or(0.0));
        let (x, y) = (x.map(|_| asked.x), y.map(|_| asked.y));
        // A group's box is its layers' union, so placing its corner moves
        // layers written in the parent's coordinates by where that union sat.
        let group = matches!(tree.kind, Some(NodeKind::Group | NodeKind::Boolean { .. }));
        if group
            && let Some(Operation::SetTransform { id, transform }) = done.tx.0.last()
            && *id == root
        {
            let written = tree.transform.unwrap_or(Affine::IDENTITY).translation();
            let moved = transform.translation() - written;
            if moved.x.abs() > 0.5 || moved.y.abs() > 0.5 {
                let r = |v: f64| (v * 10.0).round() / 10.0;
                let began = (
                    x.map_or(0.0, |x| x - moved.x),
                    y.map_or(0.0, |y| y - moved.y),
                );
                let note = format!(
                    "`x`, `y` placed the group's box, the union of its layers, which began at {}, {} in their coordinates: every layer moved by {}, {}. Leave `x`, `y` out to keep layers where their own transforms put them",
                    r(began.0),
                    r(began.1),
                    r(moved.x),
                    r(moved.y)
                );
                done = noting(done, Some(note));
            }
        }
        // A path's box is its drawn extent, so `x`, `y` place that, not its 0, 0.
        if matches!(tree.kind, Some(NodeKind::Path { .. }))
            && let Some(Operation::SetTransform { id, transform }) = done.tx.0.last()
            && *id == root
        {
            let t = transform.translation();
            let from = (x.map_or(0.0, |x| x - t.x), y.map_or(0.0, |y| y - t.y));
            if from.0.abs() > 0.5 || from.1.abs() > 0.5 {
                let r = |v: f64| (v * 10.0).round() / 10.0;
                let note = format!(
                    "`x`, `y` placed the path's drawn box, which begins at {}, {} in its own coordinates, so its 0, 0 sits at {}, {}",
                    r(from.0),
                    r(from.1),
                    r(t.x),
                    r(t.y)
                );
                done = noting(done, Some(note));
            }
        }
    }
    Ok(done)
}

/// Whether a frame in tree `v` writes `Auto` for its item's width or height, as
/// written: agents mean hug by it, which a frame does by `FitContent`.
fn frame_writes_auto(v: &Value) -> bool {
    let frame = v.get("kind").is_some_and(|k| {
        let word = match k {
            Value::String(s) => s.as_str(),
            Value::Object(m) => m.keys().next().map_or("", String::as_str),
            _ => "",
        };
        word.eq_ignore_ascii_case("artboard") || word.eq_ignore_ascii_case("frame")
    });
    let auto = |side: &str| {
        v.get("item")
            .and_then(|i| i.get(side))
            .and_then(Value::as_str)
            .is_some_and(|w| w.eq_ignore_ascii_case("auto"))
    };
    (frame && (auto("width") || auto("height")))
        || v.get("children")
            .and_then(Value::as_array)
            .is_some_and(|c| c.iter().any(frame_writes_auto))
}

/// Answers `import_svg`.
pub(super) fn import_svg(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let parent = a.node("parent")?;
    let count = node(ctx, parent)?.children().len();
    let index = a.index("index").unwrap_or(count).min(count);
    let svg = a.text("svg").unwrap_or_default();
    // Reborrowed to the one lifetime `import` asks of both; `as_deref_mut`
    // keeps the sink's own, and the borrow checker refuses the call.
    let images: Option<&mut dyn ImageSink> = match &mut ctx.images {
        Some(s) => Some(&mut **s),
        None => None,
    };
    let mut out = crate::svg_in::import(svg, &mut *ctx.ids, parent, index, images)
        .map_err(|e| a.invalid("svg", e))?;
    if out.shapes == 0 {
        return Err(VerbError::Nothing("the markup draws nothing"));
    }
    let root = out.root;
    let at = kurbo::Point::new(a.number("x").unwrap_or(0.0), a.number("y").unwrap_or(0.0));
    let at = crate::edit::reference_in(ctx.doc, ctx.res, parent) * at;
    let shift = Affine::translate(at.to_vec2());
    if let Some(Operation::CreateNode {
        transform, name, ..
    }) = out
        .tx
        .0
        .iter_mut()
        .find(|op| matches!(op, Operation::CreateNode { id, .. } if *id == root))
    {
        *transform = Some(shift * transform.unwrap_or(Affine::IDENTITY));
        if let Some(given) = a.text("name") {
            *name = Some(given.to_owned());
        }
    }
    // As the app's import says it: what is missing, then what is there
    // and slightly wrong.
    out.skipped.sort();
    out.approximated.sort();
    let mut said = Vec::new();
    if !out.skipped.is_empty() {
        said.push(format!("Left out: {}", out.skipped.join(", ")));
    }
    if !out.approximated.is_empty() {
        said.push(format!("Approximated: {}", out.approximated.join(", ")));
    }
    let done = Done::made(out.tx, vec![root]);
    Ok(match said.is_empty() {
        true => done,
        false => done.saying(said.join("; ")),
    })
}

/// Answers `reparent`.
pub(super) fn reparent(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (id, parent) = (a.node("node")?, a.node("parent")?);
    if ctx.doc.self_and_ancestors(parent).any(|p| p == id) {
        return Err(a.invalid(
            "parent",
            format!("`{}` is the layer moved, or inside it", parent.to_wire()),
        ));
    }
    let (holder, moved) = (node(ctx, parent)?.kind(), node(ctx, id)?.kind());
    if !crate::node::can_parent(holder, moved)
        || (!ctx.doc.frame_may_sit_under(parent) && ctx.doc.holds_a_frame(id))
    {
        return Err(a.invalid(
            "parent",
            format!(
                "`{}` cannot hold a frame: a page, a frame or a group does, outside any \
                 boolean and mask",
                parent.to_wire()
            ),
        ));
    }
    let mut count = node(ctx, parent)?.children().len();
    // Within its own parent the layer's place is counted without it.
    if node(ctx, id)?.parent() == Some(parent) {
        count -= 1;
    }
    let index = a.index("index").unwrap_or(count).min(count);
    Ok(Done::edit(build::reparent_preserving_world(
        ctx.doc, ctx.res, id, parent, index,
    )?))
}

/// Answers `reorder`.
pub(super) fn reorder(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    let index = a.index("index").unwrap_or(0);
    let count = match node(ctx, id)?.parent() {
        Some(p) => node(ctx, p)?.children().len(),
        None => return Err(a.invalid("node", "a page has no place among layers")),
    };
    if index >= count {
        return Err(a.invalid(
            "index",
            format!("its parent holds {count} layers, so 0 to {}", count - 1),
        ));
    }
    Ok(Done::ops(vec![Operation::Reorder { id, index }]))
}

/// Answers `arrange`.
pub(super) fn arrange(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let mv = match a.choice("move") {
        Some("front") => ZMove::Front,
        Some("forward") => ZMove::Forward,
        Some("backward") => ZMove::Backward,
        _ => ZMove::Back,
    };
    let ids = existing_layers(ctx, a)?;
    let already = match mv {
        ZMove::Front | ZMove::Forward => "already at the front",
        ZMove::Backward | ZMove::Back => "already at the back",
    };
    nothing_if_empty(build::z_order(ctx.doc, &ids, mv), already)
}

/// Answers `group`.
pub(super) fn group(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = a.nodes("nodes")?;
    one_parent(ctx, a, &nodes)?;
    let (tx, group) = build::group(ctx.doc, ctx.res, ctx.ids, &nodes)?;
    Ok(Done::made(tx, vec![group]))
}

/// Answers `frame`.
pub(super) fn frame(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = existing_layers(ctx, a)?;
    if !build::can_frame(ctx.doc, &nodes) {
        let parents: std::collections::HashSet<NodeId> = nodes
            .iter()
            .filter_map(|n| ctx.doc.get(*n)?.parent())
            .collect();
        return Err(VerbError::Nothing(match parents.len() {
            0 | 1 => "a frame cannot go inside a boolean or a mask",
            _ => "the layers have different parents; frame each parent's layers apart",
        }));
    }
    let (tx, frame) = build::frame(ctx.doc, ctx.res, ctx.ids, &nodes)?;
    Ok(Done::made(tx, vec![frame]))
}

/// Answers `ungroup`.
pub(super) fn ungroup(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = a.nodes("nodes")?;
    if let Some(id) = nodes.iter().find(|id| !build::ungroups(ctx.doc, **id)) {
        return Err(a.invalid(
            "nodes",
            format!(
                "`{}` does not ungroup: a group, a boolean or a nested frame with no look, \
                 layout or motion of its own does",
                id.to_wire()
            ),
        ));
    }
    Ok(Done::edit(build::ungroup_all(ctx.doc, ctx.res, &nodes)?).saying_stranded(ctx.doc))
}

/// Answers `repeat`.
pub(super) fn repeat(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::repeat::Pattern;
    let nodes = build::outermost(ctx.doc, &a.nodes("nodes")?);
    let given = [a.get("count"), a.get("line"), a.get("grid")];
    if given.iter().flatten().count() != 1 {
        return Err(a.invalid("count", "give one of `count`, `line` or `grid`"));
    }
    let pattern = if a.get("line").is_some() {
        let line: crate::repeat::Line = a.model("line")?;
        if !(2..=crate::repeat::MAX_COUNT).contains(&line.count) || !line.gap.is_finite() {
            return Err(a.invalid("line", "expected a count of 2 to 360 and a finite gap"));
        }
        Pattern::Line(line)
    } else if a.get("grid").is_some() {
        let grid: crate::repeat::Grid = a.model("grid")?;
        let pattern = Pattern::Grid(grid);
        if !pattern.is_valid() || grid.gap.iter().any(|g| !g.is_finite()) {
            return Err(a.invalid("grid", "expected cols × rows of 2 to 360 and finite gaps"));
        }
        pattern
    } else {
        let count = a.index("count").unwrap_or(0);
        if !(2..=crate::repeat::MAX_COUNT).contains(&count) {
            return Err(a.invalid("count", "expected 2 to 360"));
        }
        let mut ring = crate::repeat::Ring::full(count, a.bool("turn").unwrap_or(true));
        if let Some(deg) = a.number("angle") {
            ring.step = deg.to_radians();
        }
        let centre = crate::repeat::centre(ctx.res, &nodes)
            .ok_or(VerbError::Nothing("the layers have no bounds"))?;
        // Read where the layers' own `x`, `y` are, and turned about on the page.
        let space = crate::edit::reference_world(
            ctx.res,
            crate::edit::shared_reference(ctx.doc, ctx.res, &nodes),
        );
        let inside = space.inverse() * centre;
        let pivot = space
            * kurbo::Point::new(
                a.number("x").unwrap_or(inside.x),
                a.number("y").unwrap_or(inside.y),
            );
        Pattern::Ring { ring, pivot }
    };
    if let Some(why) = crate::repeat::layout_refusal(ctx.doc, &nodes, pattern.way()) {
        return Err(VerbError::Nothing(why));
    }
    let (tx, picked) = if a.bool("linked").unwrap_or(false) {
        use crate::repeat::NotLinked;
        match crate::repeat::why_not_linked(ctx.doc, &nodes) {
            Some(NotLinked::Several) => {
                return Err(a.invalid("linked", "linked copies repeat one layer at a time"));
            }
            Some(NotLinked::Linked) => {
                return Err(a.invalid("linked", "copies of a component are linked already"));
            }
            Some(NotLinked::Not(why)) => return Err(a.invalid("linked", not_main(why))),
            None => {}
        }
        crate::repeat::linked(ctx.doc, ctx.res, ctx.ids, nodes[0], pattern)?
    } else {
        crate::repeat::repeat(
            ctx.doc,
            ctx.res,
            ctx.ids,
            &nodes,
            pattern,
            crate::repeat::Place::Group,
        )?
    };
    Ok(Done::made(tx, picked))
}

/// Answers `align`.
pub(super) fn align(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = build::outermost(ctx.doc, &a.nodes("nodes")?);
    if ids.len() < 2 {
        return Err(VerbError::Nothing("align needs two or more layers"));
    }
    let target = ids
        .iter()
        .filter_map(|id| ctx.res.world_bounds(*id))
        .reduce(|a, b| a.union(b))
        .ok_or(VerbError::Nothing("the layers have no bounds"))?;
    let (axis, edge) = match a.choice("edge") {
        Some("left") => (Axis::X, Edge::Min),
        Some("center") => (Axis::X, Edge::Mid),
        Some("right") => (Axis::X, Edge::Max),
        Some("top") => (Axis::Y, Edge::Min),
        Some("middle") => (Axis::Y, Edge::Mid),
        _ => (Axis::Y, Edge::Max),
    };
    Ok(Done::edit(build::align(
        ctx.doc, ctx.res, &ids, target, axis, edge,
    )))
}

/// Answers `distribute`.
pub(super) fn distribute(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let axis = match a.choice("axis") {
        Some("horizontal") => Axis::X,
        _ => Axis::Y,
    };
    let ids = existing_layers(ctx, a)?;
    // Counted as the build counts them: a layer inside another named, or one
    // with no box, takes no part, and fewer than three is a refusal, never
    // "already evenly spaced".
    let taking_part = build::outermost(ctx.doc, &ids)
        .into_iter()
        .filter(|id| ctx.res.world_bounds(*id).is_some())
        .count();
    if taking_part < 3 {
        return Err(VerbError::Nothing(
            "distribute needs three or more layers, none inside another",
        ));
    }
    nothing_if_empty(
        build::distribute(ctx.doc, ctx.res, &ids, axis),
        "already evenly spaced",
    )
}

/// Answers `tidy_up`.
pub(super) fn tidy_up(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = a.layers(ctx.doc, "nodes")?;
    if nodes.len() < 2 {
        return Err(VerbError::Nothing("tidy up needs two or more layers"));
    }
    let tx = build::tidy_up(ctx.doc, ctx.res, &nodes);
    if tx.0.is_empty() {
        return Err(VerbError::Unchanged("already tidy"));
    }
    Ok(Done::edit(tx))
}

/// Answers `slice`.
pub(super) fn slice(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let nodes = a.layers(ctx.doc, "nodes")?;
    let all_slices = nodes.iter().all(|i| {
        matches!(
            ctx.doc.get(*i).map(|n| n.kind()),
            Some(NodeKind::Slice { .. })
        )
    });
    if all_slices {
        return Err(VerbError::Nothing("a slice on a slice cuts nothing new"));
    }
    let id = ctx.ids.mint();
    let tx = build::slice_selection(ctx.doc, ctx.res, &nodes, id)
        .ok_or(VerbError::Nothing("the layers have no bounds"))?;
    Ok(Done::made(tx, vec![id]))
}

/// Answers `clean_up`.
pub(super) fn clean_up(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::clean_up::{Rule, Rules, Scope};
    let scope = match a.get("nodes") {
        Some(_) => Scope::Layers(a.nodes("nodes")?),
        None => Scope::Pages(ctx.doc.gathered_pages().collect()),
    };
    let mut rules = Rules::default();
    for rule in Rule::ALL {
        if let Some(on) = a.bool(rule.key()) {
            rules.set(rule, on);
        }
    }
    if let Some(skip) = a.bool("skip_locked") {
        rules.skip_locked = skip;
    }
    Ok(Done::edit(
        crate::clean_up::plan(ctx.doc, ctx.res, &scope, &rules).tx,
    ))
}
