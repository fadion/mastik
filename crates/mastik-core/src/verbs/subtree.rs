//! A tree of layers: `insert_subtree` writing one in, `get_tree` reading one out,
//! and the `like` and `copy_of` expansions between.

use super::*;

/// One layer of `insert_subtree`'s tree: what `create_node` takes, the properties
/// the single-layer verbs set, each in the same form, what it reads (styles,
/// modes, bindings) and its part in a component, and the layers inside it.
/// Ids are minted as it is created, so a caller never writes one; `id` names
/// the layer [`tree`] read, only for another layer of the same tree to refer to.
#[derive(serde::Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct Tree {
    /// Left out only by a layer naming its main in `copy_of`, which takes the
    /// main's ([`expand_copies`]).
    pub kind: Option<NodeKind>,
    /// The layer this one was read from, where another layer of the tree
    /// refers to it (`copy_of`, `swap`, a property's `bound`).
    pub id: Option<String>,
    pub name: Option<String>,
    pub transform: Option<Affine>,
    pub visible: Option<bool>,
    pub locked: Option<bool>,
    pub opacity: Option<f32>,
    /// A [`BLENDS`] word.
    pub blend: Option<String>,
    pub clip: Option<bool>,
    pub mask: Option<bool>,
    /// A [`MASK_MODES`] word.
    pub mask_mode: Option<String>,
    pub mask_inverted: Option<bool>,
    /// The rule a path's fill is read by, stored as set.
    pub fill_rule: Option<crate::node::FillRule>,
    /// A frame's fill left out of its export.
    pub fill_hidden_in_export: Option<bool>,
    /// A copy's corners by the name `set` takes, where it leaves its kind to its
    /// main ([`expand_copies`] moves them into it); refused anywhere else, since
    /// the short forms move a written kind's own.
    pub corner_radius: Option<Value>,
    pub proportions_locked: Option<bool>,
    pub fills: Option<Vec<Fill>>,
    pub strokes: Option<Vec<Stroke>>,
    pub effects: Option<Vec<Effect>>,
    pub exports: Option<Vec<ExportSpec>>,
    pub display: Option<Display>,
    pub item: Option<LayoutItem>,
    pub insets: Option<Insets>,
    pub pivot: Option<Pivot>,
    pub element: Option<crate::element::HtmlElement>,
    /// The address a layer written as a link goes to, as `set`'s `link`.
    pub link: Option<String>,
    pub grids: Option<Vec<crate::container::grid::LayoutGrid>>,
    /// A frame's own guides; each is added anew, whatever `id` it carries.
    pub guides: Option<Vec<GuideIn>>,
    pub styles: Option<crate::style::StyleRefs>,
    pub modes: Option<Vec<ModeId>>,
    pub queries: Option<Vec<crate::variable::Breakpoints>>,
    /// The layer's own bound fields, as `bind_variable` names them; a fill's,
    /// stroke's, effect's, limit's or flow's binding travels in its item.
    pub bindings: Option<Vec<TreeBinding>>,
    /// A main component.
    pub component: Option<bool>,
    /// The layer this one is a linked copy of, an instance's or a nested copy's.
    pub copy_of: Option<String>,
    /// The main a nested copy's contents are swapped to.
    pub swap: Option<String>,
    pub set: Option<crate::variant::VariantSet>,
    pub variant: Option<Vec<String>>,
    /// A variant layer's lineage key, the layer it pairs with in the set's other
    /// variants: remapped like `copy_of` when the tree holds that layer.
    pub lineage: Option<String>,
    pub props: Option<Vec<crate::variant::Property>>,
    pub description: Option<String>,
    pub doc_link: Option<String>,
    /// The layer's annotation.
    pub note: Option<String>,
    /// The layer's prototype reactions as `set_reactions` takes them, read when
    /// the layer is made: a target the tree holds is remapped to its new layer.
    pub reactions: Option<Value>,
    /// The layer's prototype settings, as `set_play` takes them.
    pub play: Option<Value>,
    /// The path's live brush as [`brush_value`] writes it (`of`, `mode` and the
    /// mode's options, `visible`); an `of` the tree holds is remapped.
    pub brush: Option<Value>,
    /// A list frame's description; its copies are made from the template once
    /// the tree is in, so any it names are dropped.
    pub list: Option<crate::list::List>,
    /// A chart frame's description; its parts are generated again once the
    /// tree is in, so any it names are dropped.
    pub chart: Option<crate::chart::Chart>,
    /// How many children a read cut by `depth` left out here; refused, since
    /// inserting the cut tree would drop them.
    pub omitted: Option<usize>,
    /// Bottom first.
    #[serde(default)]
    pub children: Vec<Tree>,
}

/// One bound field of a tree's layer, as the snapshot's `bindings` reads it.
#[derive(serde::Serialize, serde::Deserialize, Debug, Clone, Copy)]
#[serde(deny_unknown_fields)]
pub struct TreeBinding {
    pub field: build::BoundField,
    pub variable: VarId,
}

/// The ids a tree's layers will take, by the id each was read under: what a
/// reference inside the tree is remapped through.
pub(super) type Minted = rustc_hash::FxHashMap<NodeId, NodeId>;

/// Mint `tree`'s ids, root first and each layer before its children, as
/// `insert_subtree` answers them, keeping each read `id`'s new one in `minted`.
pub(super) fn mint_tree(
    ids: &mut IdSource,
    tree: &Tree,
    out: &mut Vec<NodeId>,
    minted: &mut Minted,
) {
    let id = ids.mint();
    out.push(id);
    if let Some(read) = tree.id.as_deref().and_then(NodeId::from_wire) {
        minted.insert(read, id);
    }
    for child in &tree.children {
        mint_tree(ids, child, out, minted);
    }
}

/// Each reaction `late` writes on the tree's layers, its targets and trigger
/// judged as `set_reactions` judges them: a layer the tree holds by what the
/// tree makes it, any other by the document's.
pub(super) fn tree_reactions_checked(
    doc: &Document,
    a: &Args<'_>,
    tree: &Tree,
    minted: &Minted,
    late: &Late,
) -> Result<(), VerbError> {
    use super::prototype::{Target, targets_checked, trigger_checked};
    fn gather(tree: &Tree, minted: &Minted, out: &mut rustc_hash::FxHashMap<NodeId, Target>) {
        let new = tree.id.as_deref().and_then(NodeId::from_wire);
        if let Some(&id) = new.and_then(|read| minted.get(&read)) {
            out.insert(
                id,
                Target {
                    frame: matches!(tree.kind, Some(NodeKind::Artboard { .. })),
                    instance: tree.copy_of.is_some(),
                    main: tree.component == Some(true),
                    scrolls: false,
                },
            );
        }
        for child in &tree.children {
            gather(child, minted, out);
        }
    }
    let mut held = rustc_hash::FxHashMap::default();
    gather(tree, minted, &mut held);
    for op in late {
        if let Operation::SetPlay { id, play } = op
            && let Some(t) = held.get_mut(id)
        {
            t.scrolls = t.frame && play.scroll != crate::prototype::ScrollAxis::None;
        }
    }
    let layer = |id| {
        held.get(&id)
            .copied()
            .or_else(|| doc.get(id).map(Target::of))
    };
    for op in late {
        let Operation::SetReactions { reactions, .. } = op else {
            continue;
        };
        for (i, r) in reactions.iter().enumerate() {
            let at = format!("reactions[{i}].actions");
            targets_checked(&layer, &r.value.actions, &at)
                .and_then(|()| {
                    trigger_checked(&layer, &r.value.trigger, &format!("reactions[{i}].trigger"))
                })
                .map_err(|why| a.invalid("tree", why))?;
        }
    }
    Ok(())
}

/// Move each list fill in `late` naming a property of a main the tree also
/// holds onto that property's new item id: the tree writes properties without
/// theirs, so the new main mints fresh ones, matched to the read main's by
/// name (unique within a main), and by position only for one whose name the
/// read main lacks, so a tree that drops, reorders or adds a property fills
/// each from its own column. A fill naming a main outside the tree keeps its
/// id.
pub(super) fn list_fills_onto_new_props(doc: &Document, minted: &Minted, late: &mut Late) {
    use crate::item::ItemId;
    let mut moved: rustc_hash::FxHashMap<ItemId, ItemId> = Default::default();
    for (read, new) in minted {
        let Some(old) = doc.get(*read) else { continue };
        let made = late.iter().find_map(|op| match op {
            Operation::SetProperties { id, props } if id == new => Some(props),
            _ => None,
        });
        let olds = old.props();
        let mut used = vec![false; olds.len()];
        let named = |name: &str| {
            let mut hits = olds.iter().enumerate().filter(|(_, o)| o.name == name);
            match (hits.next(), hits.next()) {
                (Some((i, _)), None) => Some(i),
                _ => None,
            }
        };
        let made: Vec<_> = made.into_iter().flatten().collect();
        let mut by_name = vec![None; made.len()];
        for (k, n) in made.iter().enumerate() {
            if let Some(i) = named(&n.name).filter(|i| !used[*i]) {
                used[i] = true;
                by_name[k] = Some(i);
            }
        }
        for (k, n) in made.iter().enumerate() {
            let at = by_name[k].or_else(|| {
                (k < olds.len() && !used[k]).then(|| {
                    used[k] = true;
                    k
                })
            });
            if let Some(i) = at {
                moved.insert(olds[i].id, n.id);
            }
        }
    }
    for op in late.iter_mut() {
        if let Operation::SetList { list: Some(l), .. } = op {
            for f in &mut l.fill {
                if let crate::list::Target::Prop(p) = &mut f.target
                    && let Some(n) = moved.get(p)
                {
                    *p = *n;
                }
            }
        }
    }
}

/// Give each copy's fills, strokes, effects, exports and grids its source's item
/// ids by position, as a wholesale write onto an instance keeps them: a list
/// follows its source item by item, by id, so a copy with fresh ids would never
/// take a later edit to its main. The source is the document's layer, or one the
/// tree made, read from the ops written so far.
pub(super) fn copies_keep_source_items(
    doc: &Document,
    ops: &mut [Operation],
    late: &Late,
    ids: &mut IdSource,
) {
    use crate::item::{Keyed, PastTheEnd, rekey_by_position};
    /// An op's layer and the list of one kind it writes, if it writes one.
    type ListOf<T> = fn(&mut Operation) -> Option<(NodeId, &mut Vec<Keyed<T>>)>;
    /// The copy's list from `list`, keyed onto the source's: the last list the
    /// ops wrote it, else the document's.
    fn rekey<T: Clone>(
        ops: &mut [Operation],
        (copy, source): (NodeId, NodeId),
        list: ListOf<T>,
        in_doc: Vec<Keyed<T>>,
        ids: &mut IdSource,
    ) {
        let own = ops
            .iter_mut()
            .rev()
            .find_map(|op| {
                list(op)
                    .filter(|(id, _)| *id == source)
                    .map(|(_, l)| l.clone())
            })
            .unwrap_or(in_doc);
        for op in ops.iter_mut() {
            if let Some((id, l)) = list(op)
                && id == copy
            {
                let values = l.iter().map(|k| k.value.clone()).collect::<Vec<_>>();
                *l = rekey_by_position(&own, values, &mut PastTheEnd::default(), ids);
            }
        }
    }
    for op in late {
        let Operation::SetLink {
            id: copy,
            link: Some(source),
        } = op
        else {
            continue;
        };
        let pair = (*copy, *source);
        let src = doc.get(*source);
        rekey(
            ops,
            pair,
            |op| match op {
                Operation::SetFills { id, fills } => Some((*id, fills)),
                _ => None,
            },
            src.map(|n| n.paint().fills.clone()).unwrap_or_default(),
            ids,
        );
        rekey(
            ops,
            pair,
            |op| match op {
                Operation::SetStrokes { id, strokes } => Some((*id, strokes)),
                _ => None,
            },
            src.map(|n| n.paint().strokes.clone()).unwrap_or_default(),
            ids,
        );
        rekey(
            ops,
            pair,
            |op| match op {
                Operation::SetEffects { id, effects } => Some((*id, effects)),
                _ => None,
            },
            src.map(|n| n.effects().to_vec()).unwrap_or_default(),
            ids,
        );
        rekey(
            ops,
            pair,
            |op| match op {
                Operation::SetExports { id, exports } => Some((*id, exports)),
                _ => None,
            },
            src.map(|n| n.exports().to_vec()).unwrap_or_default(),
            ids,
        );
        rekey(
            ops,
            pair,
            |op| match op {
                Operation::SetLayoutGrids { id, grids } => Some((*id, grids)),
                _ => None,
            },
            src.map(|n| n.grids().to_vec()).unwrap_or_default(),
            ids,
        );
    }
}

/// A layer a tree refers to by `wire`: the tree's own layer read under it, else
/// the document's.
fn tree_ref(a: &Args<'_>, minted: &Minted, wire: &str) -> Result<NodeId, VerbError> {
    let id = NodeId::from_wire(wire)
        .ok_or_else(|| a.invalid("tree", format!("`{wire}` is not a layer id")))?;
    Ok(minted.get(&id).copied().unwrap_or(id))
}

/// What a tree's layers carry that is checked only once every layer is there
/// (a main, a link, a set and its properties): written after the last layer's
/// own ops, so each names layers the transaction has made.
pub(super) type Late = Vec<Operation>;

/// The ops creating `tree` at `index` in `parent`, then its children inside it,
/// appended to `done`, each layer taking the next of `ids`, minted beforehand
/// ([`mint_tree`]) so a layer may refer to one after it. A layer is created
/// before its properties are set, so each op meets the layer it names.
#[allow(clippy::too_many_arguments)]
pub(super) fn tree_ops(
    ctx: &mut Ctx<'_>,
    a: &Args<'_>,
    tree: &Tree,
    parent: NodeId,
    index: usize,
    ids: &mut std::slice::Iter<'_, NodeId>,
    minted: &Minted,
    done: &mut Done,
    late: &mut Late,
) -> Result<(), VerbError> {
    let id = *ids
        .next()
        .ok_or(VerbError::Nothing("a tree layer has no id"))?;
    if tree.corner_radius.is_some() {
        return Err(a.invalid(
            "tree",
            "a tree's corners are part of its `kind`, as `{\"Artboard\": {\"size\": {\"width\": 320, \"height\": 200}, \"corner_radii\": 20}}`",
        ));
    }
    if tree.omitted.is_some() {
        return Err(a.invalid(
            "tree",
            "a layer with `omitted` was read with a `depth` that left its children out; read it with `get_tree` without `depth` to insert it whole",
        ));
    }
    let kind = tree.kind.clone().ok_or_else(|| {
        let why = match &tree.copy_of {
            Some(main) => {
                format!("`copy_of` `{main}` is no layer here, so the copy needs its `kind`")
            }
            None => format!(
                "{} gives its `kind`, or names the layer it copies in `copy_of`: inside a copy, a child overriding its main's names that child's id, as `insert_subtree`'s `named` answered it",
                tree.name.as_deref().map_or("a layer".to_owned(), |n| format!("`{n}`"))
            ),
        };
        a.invalid("tree", why)
    })?;
    let ops = &mut done.tx.0;
    ops.push(Operation::CreateNode {
        id,
        parent,
        index,
        kind: kind.clone(),
        transform: tree.transform,
        name: tree.name.clone(),
    });
    if let Some(visible) = tree.visible {
        ops.push(Operation::SetVisible { id, visible });
    }
    if let Some(locked) = tree.locked {
        ops.push(Operation::SetLocked { id, locked });
    }
    if let Some(opacity) = tree.opacity {
        if !crate::limits::valid_opacity(opacity) {
            return Err(a.invalid("tree", "an opacity is 0 to 1"));
        }
        ops.push(Operation::SetOpacity { id, opacity });
    }
    if let Some(word) = &tree.blend {
        if !BLENDS.contains(&word.as_str()) {
            let why = format!("a blend is one of {}", BLENDS.join(", "));
            return Err(a.invalid("tree", why));
        }
        // As `build::set_blend_all` lands it, for a layer it cannot see yet.
        let blend = blend_of(word).landing_on(&kind);
        ops.push(Operation::SetBlend { id, blend });
    }
    if let Some(clip) = tree.clip {
        ops.push(Operation::SetClip { id, clip });
    }
    if let Some(mask) = tree.mask {
        ops.push(Operation::SetMask { id, mask });
    }
    if let Some(word) = &tree.mask_mode {
        let at = MASK_MODES.iter().position(|w| w == word).ok_or_else(|| {
            a.invalid(
                "tree",
                format!("a mask mode is one of {}", MASK_MODES.join(", ")),
            )
        })?;
        let mode = crate::node::MaskMode::ALL[at];
        ops.push(Operation::SetMaskMode { id, mode });
    }
    if let Some(inverted) = tree.mask_inverted {
        ops.push(Operation::SetMaskInverted { id, inverted });
    }
    if let Some(rule) = tree.fill_rule {
        ops.push(Operation::SetFillRule { id, rule });
    }
    if let Some(hidden) = tree.fill_hidden_in_export {
        ops.push(Operation::SetFillHiddenInExport { id, hidden });
    }
    if let Some(locked) = tree.proportions_locked {
        ops.push(Operation::SetProportionsLocked { id, locked });
    }
    // A pattern tiling a layer the tree holds tiles that layer's copy.
    let mut to_copy = |s: NodeId| minted.get(&s).copied().unwrap_or(s);
    if let Some(fills) = &tree.fills {
        let mut fills = rekeyed(ctx, &[], fills.clone());
        for f in &mut fills {
            crate::pattern::map_source(&mut f.value.brush, &mut to_copy);
        }
        done.tx.0.push(Operation::SetFills { id, fills });
    }
    if let Some(strokes) = &tree.strokes {
        let mut strokes = rekeyed(ctx, &[], strokes.clone());
        for s in &mut strokes {
            crate::pattern::map_source(&mut s.value.brush, &mut to_copy);
        }
        done.tx.0.push(Operation::SetStrokes { id, strokes });
    }
    if let Some(effects) = &tree.effects {
        let effects = rekeyed(ctx, &[], effects.clone());
        done.tx.0.push(Operation::SetEffects { id, effects });
    }
    if let Some(exports) = &tree.exports {
        let exports = rekeyed(ctx, &[], exports.clone());
        done.tx.0.push(Operation::SetExports { id, exports });
    }
    let ops = &mut done.tx.0;
    if let Some(display) = &tree.display {
        ops.push(Operation::SetDisplay {
            id,
            display: Some(display.clone()),
        });
    }
    if let Some(insets) = tree.insets {
        ops.push(Operation::SetInsets { id, insets });
    }
    if let Some(item) = tree.item {
        ops.push(Operation::SetLayoutItem { id, item });
    }
    if let Some(pivot) = tree.pivot {
        ops.push(Operation::SetPivot {
            id,
            pivot: Some(pivot),
        });
    }
    if let Some(element) = tree.element {
        ops.push(Operation::SetElement {
            id,
            element: Some(element),
        });
    }
    if let Some(href) = &tree.link {
        ops.push(Operation::SetHref {
            id,
            href: href.clone(),
        });
    }
    if let Some(styles) = tree.styles {
        for (slot, style) in styles.iter() {
            let style = Some(style);
            ops.push(match slot {
                StyleSlot::Fills => Operation::SetFillStyle { id, style },
                StyleSlot::Strokes => Operation::SetStrokeStyle { id, style },
                StyleSlot::Effects => Operation::SetEffectsStyle { id, style },
                StyleSlot::Text => Operation::SetTypeStyle { id, style },
                StyleSlot::Layout => Operation::SetLayoutStyle { id, style },
                StyleSlot::Chart => Operation::SetChartStyle { id, style },
            });
        }
    }
    if let Some(modes) = &tree.modes {
        ops.push(Operation::SetModes {
            id,
            modes: modes.clone(),
        });
    }
    if let Some(queries) = &tree.queries {
        ops.push(Operation::SetQueries {
            id,
            queries: queries.clone(),
        });
    }
    if let Some(bindings) = &tree.bindings {
        ops.extend(binding_ops(a, id, bindings)?);
    }
    if let Some(grids) = &tree.grids {
        let grids = rekeyed(ctx, &[], grids.clone());
        done.tx.0.push(Operation::SetLayoutGrids { id, grids });
    }
    for g in tree.guides.iter().flatten() {
        let guide = crate::guide::Guide {
            id: crate::guide::GuideId(ctx.ids.mint()),
            axis: g.axis,
            position: g.position,
            color: g.color,
            owner: id,
        };
        done.tx.0.push(Operation::AddGuide { guide });
    }
    if tree.component == Some(true) {
        late.push(Operation::SetComponent {
            id,
            component: true,
        });
    }
    if let Some(set) = &tree.set {
        late.push(Operation::SetVariantSet {
            id,
            set: Some(set.clone()),
        });
    }
    if let Some(values) = &tree.variant {
        late.push(Operation::SetVariant {
            id,
            values: values.clone(),
        });
    }
    if let Some(key) = &tree.lineage {
        late.push(Operation::SetLineage {
            id,
            lineage: Some(tree_ref(a, minted, key)?),
        });
    }
    if let Some(source) = &tree.copy_of {
        late.push(Operation::SetLink {
            id,
            link: Some(tree_ref(a, minted, source)?),
        });
    }
    if let Some(main) = &tree.swap {
        late.push(Operation::SetSwap {
            id,
            swap: Some(tree_ref(a, minted, main)?),
        });
    }
    if let Some(props) = &tree.props {
        let remap = |ids: &[NodeId]| -> Vec<NodeId> {
            ids.iter()
                .map(|i| minted.get(i).copied().unwrap_or(*i))
                .collect()
        };
        let props = props
            .iter()
            .map(|p| crate::variant::Property {
                bound: remap(&p.bound),
                preferred: remap(&p.preferred),
                ..p.clone()
            })
            .collect();
        let props = rekeyed(ctx, &[], props);
        late.push(Operation::SetProperties { id, props });
    }
    if let Some(text) = &tree.description {
        late.push(Operation::SetDescription {
            of: crate::op::Described::Node(id),
            text: text.clone(),
        });
    }
    if let Some(url) = &tree.doc_link {
        late.push(Operation::SetDocLink {
            id,
            url: url.clone(),
        });
    }
    if let Some(text) = tree.note.as_ref().filter(|t| !t.trim().is_empty()) {
        late.push(Operation::SetNote {
            id,
            text: text.trim().to_owned(),
        });
    }
    if let Some(written) = &tree.play {
        let mut v = written.clone();
        let ids = &mut *ctx.ids;
        let play: crate::prototype::LayerPlay = play_names(ctx.doc, &mut v)
            .and_then(|()| loosen_model("LayerPlay", "", &mut v))
            .map(|()| play_in(&mut v, &mut || ids.mint_item()))
            .and_then(|()| settle::<crate::prototype::LayerPlay>("LayerPlay", v))
            .and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))
            .map_err(|why| a.invalid("tree", format!("at `play`: {why}")))?;
        late.push(Operation::SetPlay {
            id,
            play: play.map_layers(&mut |t| minted.get(&t).copied().unwrap_or(t)),
        });
    }
    if let Some(written) = &tree.reactions {
        let reactions = tree_reactions(ctx, a, written, minted)?;
        late.push(Operation::SetReactions { id, reactions });
    }
    if let Some(written) = &tree.brush {
        late.push(Operation::SetBrush {
            id,
            brush: Some(tree_brush(a, written, minted)?),
        });
    }
    if let Some(list) = &tree.list {
        let mut list = list.clone();
        list.copies.clear();
        list.validate(id)
            .map_err(|rule| a.invalid("tree", format!("at `list`: {rule}")))?;
        late.push(Operation::SetList {
            id,
            list: Some(Box::new(list)),
        });
    }
    if let Some(chart) = &tree.chart {
        late.push(Operation::SetChart {
            id,
            chart: Some(Box::new(ungenerated(chart))),
        });
    }
    for (i, child) in tree.children.iter().enumerate() {
        tree_ops(ctx, a, child, id, i, ids, minted, done, late)?;
    }
    Ok(())
}

/// A tree layer's `brush`, read through `set_brush`'s parameters, its `of`
/// remapped to the tree's new layer when the tree holds it.
fn tree_brush(
    a: &Args<'_>,
    written: &Value,
    minted: &Minted,
) -> Result<crate::live_brush::BrushLink, VerbError> {
    let refused = |why: String| a.invalid("tree", format!("at `brush`: {why}"));
    let Value::Object(map) = written else {
        return Err(refused("expected an object, as get_tree writes it".into()));
    };
    let mut map = map.clone();
    let of = map
        .remove("of")
        .ok_or_else(|| refused("`of` names the brush".into()))?;
    let wire = of
        .as_str()
        .ok_or_else(|| refused("`of` is a layer id".into()))?
        .to_owned();
    map.insert("node".into(), of.clone());
    map.insert("brush".into(), of);
    let as_set = Value::Object(map);
    let verb = find("set_brush").expect("set_brush is a verb");
    let args = Args::check(verb, &as_set).map_err(|e| refused(e.to_string()))?;
    Ok(crate::live_brush::BrushLink {
        of: tree_ref(a, minted, &wire)?,
        mode: brush_mode(&args).map_err(|e| refused(e.to_string()))?,
        visible: args.bool("visible").unwrap_or(true),
    })
}

/// A tree layer's `reactions`, read as `set_reactions` reads them (a transition
/// left out is the default of the page the tree goes into) and checked as the
/// door checks them, each target the tree holds remapped to its new layer.
/// Their targets and triggers are judged once the whole tree is read
/// ([`tree_reactions_checked`]), since a target may be a layer of the tree.
fn tree_reactions(
    ctx: &mut Ctx<'_>,
    a: &Args<'_>,
    written: &Value,
    minted: &Minted,
) -> Result<Vec<Keyed<crate::prototype::Reaction>>, VerbError> {
    let refused = |why: String| a.invalid("tree", format!("at `reactions`: {why}"));
    // Every layer below the root has a parent the document does not hold yet.
    let base = page_transition(ctx.doc, a.node("parent")?);
    let mut v = written.clone();
    reaction_names(ctx.doc, &mut v).map_err(refused)?;
    loosen_model("[Reaction]", "", &mut v).map_err(refused)?;
    let ids = &mut *ctx.ids;
    reactions_in(&mut v, &base, None, &mut || ids.mint_item()).map_err(refused)?;
    let v = settle::<Vec<Keyed<crate::prototype::Reaction>>>("[Reaction]", v).map_err(refused)?;
    if let Some(why) = keyed_extra("[Reaction]", &v) {
        return Err(refused(why));
    }
    let mut read: Vec<Keyed<crate::prototype::Reaction>> =
        serde_json::from_value(v).map_err(|e| refused(e.to_string()))?;
    for (i, r) in read.iter_mut().enumerate() {
        let at = format!("reactions[{i}].actions");
        exprs_stored(ctx.doc, &mut r.value.actions, &at).map_err(|why| a.invalid("tree", why))?;
    }
    if let Some(twice) = crate::item::first_duplicate(&read) {
        return Err(refused(format!(
            "two reactions share the id `{}`",
            twice.0.to_wire()
        )));
    }
    for (i, r) in read.iter().enumerate() {
        crate::prototype::check(std::slice::from_ref(r))
            .map_err(|e| a.invalid("tree", format!("at `reactions[{i}]`: {e}")))?;
    }
    crate::prototype::check(&read).map_err(|e| a.invalid("tree", e.to_string()))?;
    Ok(crate::prototype::map_layers(&read, &mut |t| {
        minted.get(&t).copied().unwrap_or(t)
    }))
}

/// The ops binding a tree layer's own fields: each binding written alone, beside
/// the literal the tree gives, which reads as the placeholder [`tree`] wrote. A
/// binding a fill, stroke, effect or layout item carries in itself is refused
/// here, naming where it goes.
fn binding_ops(
    a: &Args<'_>,
    id: NodeId,
    bindings: &[TreeBinding],
) -> Result<Vec<Operation>, VerbError> {
    use crate::variable::{TEXT_CONTENT, TEXT_FAMILY};
    use build::BoundField as F;
    let mut corners = [None; 4];
    let mut spacing = [None; 6];
    let mut size = [None; 2];
    let mut text = [None; 7];
    let (mut visible, mut opacity) = (None, None);
    for b in bindings {
        if !b.field.in_range() {
            return Err(a.invalid("tree", "a binding names no such place in its field"));
        }
        let var = Some(b.variable);
        match b.field {
            F::Radius => corners = [var; 4],
            F::Corner(k) => corners[k] = var,
            F::Spacing(bits) => (0..6)
                .filter(|k| bits & (1 << k) != 0)
                .for_each(|k| spacing[k] = var),
            F::Size(k) => size[k] = var,
            F::Content => text[TEXT_CONTENT] = var,
            F::Family => text[TEXT_FAMILY] = var,
            F::Type(k) => text[k] = var,
            F::Visible => visible = var,
            F::Opacity => opacity = var,
            F::Flow(_) => {
                return Err(a.invalid("tree", "a flex's flow binding travels in its `display`"));
            }
            F::Fill(_) | F::Stroke(_) | F::StrokeWidth(_) | F::Effect(..) | F::Limit(_) => {
                return Err(a.invalid(
                    "tree",
                    "a fill's, stroke's, effect's or limit's binding travels in that item: a bound fill is `{\"brush\": {\"var\": \"<variable id>\"}}` in `fills`",
                ));
            }
        }
    }
    let mut ops = Vec::new();
    if corners.iter().any(Option::is_some) {
        ops.push(Operation::SetCornerVars { id, vars: corners });
    }
    if spacing.iter().any(Option::is_some) {
        ops.push(Operation::SetSpacingVars { id, vars: spacing });
    }
    if size.iter().any(Option::is_some) {
        ops.push(Operation::SetSizeVars { id, vars: size });
    }
    if text.iter().any(Option::is_some) {
        ops.push(Operation::SetTextVars { id, vars: text });
    }
    if visible.is_some() {
        ops.push(Operation::SetVisibleVar { id, var: visible });
    }
    if opacity.is_some() {
        ops.push(Operation::SetOpacityVar { id, var: opacity });
    }
    Ok(ops)
}

/// A layer's own bound fields, in [`TreeBinding`]'s terms: the ones a paint,
/// stroke, effect, layout item or flex does not carry in itself.
fn own_bindings(n: &crate::node::Node) -> Vec<TreeBinding> {
    use crate::variable::{TEXT_CONTENT, TEXT_FAMILY};
    use build::BoundField as F;
    let mut out = Vec::new();
    let mut push = |field, var: Option<VarId>| {
        if let Some(variable) = var {
            out.push(TreeBinding { field, variable });
        }
    };
    for (k, v) in n.corner_vars().into_iter().enumerate() {
        push(F::Corner(k), v);
    }
    for (k, v) in n.spacing_vars().into_iter().enumerate() {
        push(F::Spacing(1 << k), v);
    }
    push(F::Visible, n.visible_var());
    push(F::Opacity, n.opacity_var());
    for (k, v) in n.size_vars().into_iter().enumerate() {
        push(F::Size(k), v);
    }
    for (k, v) in n.text_vars().into_iter().enumerate() {
        let field = match k {
            TEXT_CONTENT => F::Content,
            TEXT_FAMILY => F::Family,
            k => F::Type(k),
        };
        push(field, v);
    }
    out
}

/// Layer `id` and the layers inside it as a [`Tree`], the shape `insert_subtree`
/// takes and the setters write: its kind with a text's runs, every fill and stroke
/// with the hidden ones, its fill rule, effects and exports, what it reads (styles,
/// modes, width queries, its own bindings), its pivot, element, link, grids and
/// guides, its export-fill and proportion flags, and its part in a component with
/// a variant layer's lineage key, each field only where it differs from a new
/// layer's, and no item ids. A copy also
/// writes each field its source has and it leaves at a new layer's default
/// ([`copy_defaults`]), which `insert_subtree` would otherwise fill back from the
/// source. With `drawn`, a bound field is written as drawn and left unbound, for a
/// `like` sample's look; without, it is the model: the placeholder literal beside
/// its binding, so the tree inserts back as it was. Every layer carries its `id`,
/// which [`tree`] keeps only where the tree refers to it. `None` for no such
/// layer. Every value in its full shape; [`tree`] writes the short forms.
fn full_tree(doc: &Document, id: NodeId, drawn: bool) -> Option<Value> {
    layer_tree(doc, id, drawn, true)
}

/// [`full_tree`], or with `deep` false the layer alone: no children and no
/// [`copy_defaults`].
fn layer_tree(doc: &Document, id: NodeId, drawn: bool, deep: bool) -> Option<Value> {
    fn values<T: serde::Serialize>(list: &[Keyed<T>]) -> Value {
        serde_json::to_value(list.iter().map(|k| &k.value).collect::<Vec<_>>()).unwrap_or_default()
    }
    let n = doc.get(id)?;
    let mut out = Map::new();
    let mut put = |k: &str, v: Value| {
        out.insert(k.to_owned(), v);
    };
    let mut kind = match drawn {
        true => doc
            .resolved_kind(id)
            .map_or_else(|| n.kind().clone(), std::borrow::Cow::into_owned),
        false => n.kind().clone(),
    };
    if drawn && let Some(radii) = kind.corner_radii().and_then(|r| doc.resolve_corners(id, r)) {
        kind.set_corner_radii(radii);
    }
    put("kind", serde_json::to_value(&kind).unwrap_or_default());
    put("id", Value::from(id.to_wire()));
    put("name", Value::from(n.name()));
    if n.transform() != Affine::IDENTITY {
        put(
            "transform",
            serde_json::to_value(n.transform()).unwrap_or_default(),
        );
    }
    let visible = match drawn {
        true => doc.shown(id),
        false => n.visible(),
    };
    if !visible {
        put("visible", Value::Bool(false));
    }
    if n.locked() {
        put("locked", Value::Bool(true));
    }
    let opacity = match drawn {
        true => doc.drawn_opacity(id),
        false => n.opacity(),
    };
    if opacity != 1.0 {
        put("opacity", Value::from(opacity));
    }
    if n.blend() != BlendMode::default_for(n.kind()) {
        put("blend", Value::from(n.blend().label()));
    }
    if n.clip() {
        put("clip", Value::Bool(true));
    }
    if n.mask() {
        put("mask", Value::Bool(true));
        let at = crate::node::MaskMode::ALL
            .iter()
            .position(|m| *m == n.mask_mode())
            .unwrap_or(0);
        put("mask_mode", Value::from(MASK_MODES[at]));
        if n.mask_inverted() {
            put("mask_inverted", Value::Bool(true));
        }
    }
    // The stored rule, as a file keeps it: an exclude reads even-odd whatever it says.
    if n.fill_rule != crate::node::FillRule::default() {
        put(
            "fill_rule",
            serde_json::to_value(n.fill_rule).unwrap_or_default(),
        );
    }
    if n.fill_hidden_in_export() {
        put("fill_hidden_in_export", Value::Bool(true));
    }
    if n.proportions_locked() {
        put("proportions_locked", Value::Bool(true));
    }
    let paint = n.paint();
    if !paint.fills.is_empty() {
        put("fills", values(&paint.fills));
    }
    if !paint.strokes.is_empty() {
        put("strokes", values(&paint.strokes));
    }
    if !n.effects().is_empty() {
        put("effects", values(n.effects()));
    }
    if !n.exports().is_empty() {
        put("exports", values(n.exports()));
    }
    let display = match drawn {
        true => doc.resolved_display(id).map(std::borrow::Cow::into_owned),
        false => n.display().cloned(),
    };
    if let Some(d) = display {
        put("display", serde_json::to_value(&d).unwrap_or_default());
    }
    if *n.item() != LayoutItem::default() {
        put("item", serde_json::to_value(n.item()).unwrap_or_default());
    }
    if *n.insets() != Insets::default() {
        put(
            "insets",
            serde_json::to_value(n.insets()).unwrap_or_default(),
        );
    }
    if let Some(pivot) = n.pivot() {
        put("pivot", serde_json::to_value(pivot).unwrap_or_default());
    }
    if let Some(element) = n.element() {
        put("element", serde_json::to_value(element).unwrap_or_default());
    }
    if !n.href().is_empty() {
        put("link", Value::from(n.href()));
    }
    if let Some(link) = n.brush() {
        put("brush", brush_value(&link));
    }
    if !n.grids().is_empty() {
        put("grids", values(n.grids()));
    }
    let guides: Vec<Value> = doc
        .guides()
        .iter()
        .filter(|g| g.owner == id && !doc.is_page(id))
        .map(|g| {
            let g = GuideIn {
                id: None,
                ..GuideIn::of(g)
            };
            serde_json::to_value(g).unwrap_or_default()
        })
        .collect();
    if !guides.is_empty() {
        put("guides", Value::Array(guides));
    }
    if n.styles() != crate::style::StyleRefs::default() {
        put(
            "styles",
            serde_json::to_value(n.styles()).unwrap_or_default(),
        );
    }
    if !n.modes().is_empty() {
        put("modes", serde_json::to_value(n.modes()).unwrap_or_default());
    }
    if !n.queries().is_empty() {
        put(
            "queries",
            serde_json::to_value(n.queries()).unwrap_or_default(),
        );
    }
    let bindings = own_bindings(n);
    if !drawn && !bindings.is_empty() {
        put(
            "bindings",
            serde_json::to_value(bindings).unwrap_or_default(),
        );
    }
    if n.component() {
        put("component", Value::Bool(true));
    }
    if let Some(source) = n.link() {
        put("copy_of", Value::from(source.to_wire()));
    }
    if let Some(main) = n.swap() {
        put("swap", Value::from(main.to_wire()));
    }
    if let Some(set) = n.set() {
        put("set", serde_json::to_value(set).unwrap_or_default());
    }
    if !n.variant().is_empty() {
        put(
            "variant",
            serde_json::to_value(n.variant()).unwrap_or_default(),
        );
    }
    if !drawn && let Some(key) = n.lineage {
        put("lineage", Value::from(key.to_wire()));
    }
    if !n.props().is_empty() {
        put("props", values(n.props()));
    }
    if !n.description().is_empty() {
        put("description", Value::from(n.description()));
    }
    if !n.doc_link().is_empty() {
        put("doc_link", Value::from(n.doc_link()));
    }
    if !n.note().is_empty() {
        put("note", Value::from(n.note()));
    }
    if !deep {
        return Some(Value::Object(out));
    }
    if let Some(src) = n.link().and_then(|s| doc.get(s))
        && let Some(Value::Object(theirs)) = layer_tree(doc, src.id(), drawn, false)
    {
        copy_defaults(n, &mut out, &theirs);
        if n.children().is_empty() && !src.children().is_empty() {
            out.insert("children".into(), Value::Array(Vec::new()));
        }
    }
    let children: Vec<Value> = n
        .children()
        .iter()
        .filter_map(|c| full_tree(doc, *c, drawn))
        .collect();
    if !children.is_empty() {
        out.insert("children".into(), Value::Array(children));
    }
    Some(Value::Object(out))
}

/// A copy's read, `own`, given explicitly each field its source's read `theirs`
/// has and it leaves out, the copy's own being a new layer's default: an override
/// `insert_subtree` would otherwise fill back from the source. Its kind likewise,
/// field by field and a text's style field by field.
fn copy_defaults(n: &crate::node::Node, own: &mut Map<String, Value>, theirs: &Map<String, Value>) {
    let empty = || Value::Array(Vec::new());
    for k in theirs.keys() {
        if own.contains_key(k) {
            continue;
        }
        let unset = match k.as_str() {
            "transform" => serde_json::to_value(Affine::IDENTITY).unwrap_or_default(),
            "visible" => Value::Bool(true),
            "opacity" => Value::from(1.0),
            "blend" => Value::from(BlendMode::default_for(n.kind()).label()),
            "locked"
            | "clip"
            | "mask"
            | "mask_inverted"
            | "fill_hidden_in_export"
            | "proportions_locked" => Value::Bool(false),
            "mask_mode" => {
                let at = crate::node::MaskMode::ALL
                    .iter()
                    .position(|m| *m == n.mask_mode())
                    .unwrap_or(0);
                Value::from(MASK_MODES[at])
            }
            "fill_rule" => serde_json::to_value(n.fill_rule).unwrap_or_default(),
            "fills" | "strokes" | "effects" | "exports" | "grids" | "modes" | "queries"
            | "bindings" => empty(),
            "display" | "pivot" | "element" | "swap" => Value::Null,
            "item" => serde_json::to_value(n.item()).unwrap_or_default(),
            "insets" => serde_json::to_value(n.insets()).unwrap_or_default(),
            "styles" => serde_json::to_value(n.styles()).unwrap_or_default(),
            "link" => Value::from(""),
            // A main's own, or always written.
            _ => continue,
        };
        own.insert(k.clone(), unset);
    }
    if let (Some(mine), Some(source)) = (own.get_mut("kind"), theirs.get("kind")) {
        explicit_kind(n.kind(), mine, source);
    }
}

/// `mine`, `kind` as serde writes it, given explicitly each field serde left out
/// (its default) where `theirs`, another kind of the same variant, has one, and
/// a text's style field by field. A field's default is found as the one candidate
/// that reads back as `kind`; one with none found is left out. The candidates
/// include the defaults of the types whose default no zeroed value spells: a
/// text's Original case, a zero length in px, a path with no mirror.
fn explicit_kind(kind: &NodeKind, mine: &mut Value, theirs: &Value) {
    fn zeroed(v: &Value) -> Value {
        match v {
            Value::Number(_) => Value::from(0.0),
            Value::Bool(_) => Value::Bool(false),
            Value::String(_) => Value::from(""),
            Value::Array(_) => Value::Array(Vec::new()),
            Value::Object(m) => {
                Value::Object(m.iter().map(|(k, v)| (k.clone(), zeroed(v))).collect())
            }
            Value::Null => Value::Null,
        }
    }
    let Some((variant, Value::Object(from))) = theirs.as_object().and_then(|m| m.iter().next())
    else {
        return;
    };
    let reads_back = |trial: &Value| {
        serde_json::from_value::<NodeKind>(trial.clone())
            .ok()
            .as_ref()
            == Some(kind)
    };
    let fill = |mine: &mut Value, path: &[&str], source: &Value| {
        let candidates = [
            Value::Null,
            Value::Bool(false),
            Value::from(0.0),
            Value::Array(Vec::new()),
            Value::Object(Map::new()),
            zeroed(source),
            serde_json::to_value(crate::typography::TextCase::default()).unwrap_or_default(),
            serde_json::to_value(Length::ZERO).unwrap_or_default(),
            serde_json::to_value(crate::symmetry::PathMirror::default()).unwrap_or_default(),
        ];
        for c in candidates {
            let mut trial = mine.clone();
            let Some(Value::Object(at)) = path
                .iter()
                .take(path.len() - 1)
                .try_fold(&mut trial, |v, k| v.get_mut(*k))
            else {
                return;
            };
            at.insert(path[path.len() - 1].to_owned(), c.clone());
            if reads_back(&trial) {
                *mine = trial;
                return;
            }
        }
    };
    for (k, source) in from {
        // A copy's own words take none of its source's runs.
        if matches!(k.as_str(), "spans" | "para_spans") {
            continue;
        }
        let at = mine.get(variant).and_then(|v| v.get(k));
        match (at, source) {
            (None, _) => fill(mine, &[variant, k], source),
            (Some(Value::Object(style)), Value::Object(theirs)) if k == "style" => {
                let missing: Vec<&String> = theirs
                    .keys()
                    .filter(|sk| !style.contains_key(*sk))
                    .collect();
                for sk in missing {
                    fill(mine, &[variant, k, sk], &theirs[sk]);
                }
            }
            _ => {}
        }
    }
}

/// [`full_tree`] of the model in the short forms `insert_subtree` reads: hex
/// colours, paints without their default fields, lengths as `"22px"`, a path as
/// SVG data. A layer keeps its `id` only where another layer of the tree refers
/// to it, and a link that leaves the tree for an instance the read is inside of
/// is dropped: that copy is placed as a plain one, as a layer pasted out of an
/// instance is. A list frame gives its `list` and its template, not its copies.
pub fn tree(doc: &Document, id: NodeId) -> Option<Value> {
    tree_to(doc, id, None)
}

/// [`tree`] cut `depth` levels below `id` when given: a layer at the cut keeps
/// its `id` and gives `omitted`, how many children it has, in their place.
pub fn tree_to(doc: &Document, id: NodeId, depth: Option<usize>) -> Option<Value> {
    let mut v = full_tree(doc, id, false)?;
    // A layer inside an instance the read starts within is linked through that
    // instance's root, which the tree does not hold.
    let outer = crate::component::instance_root(doc, id).filter(|r| *r != id);
    if let Some(outer) = outer {
        unlink_members(doc, outer, &mut v);
    }
    collapse_lists(doc, &mut v);
    collapse_charts(doc, &mut v);
    let mut cut = std::collections::HashSet::new();
    if let Some(depth) = depth {
        cut_at(&mut v, depth, &mut cut);
    }
    let mut layers = Vec::new();
    layer_ids(&v, &mut layers);
    let mut referred = std::collections::HashSet::new();
    referenced(&v, &mut referred);
    for r in layers
        .iter()
        .filter_map(|l| own_reactions(doc, *l))
        .flatten()
    {
        referred.extend(r.trigger.layer_target().map(|t| t.to_wire()));
        for k in &r.actions {
            referred.extend(k.value.layer_targets().iter().map(|t| t.to_wire()));
        }
    }
    for l in &layers {
        let target = doc.get(*l).and_then(|n| n.play().layer_target());
        referred.extend(target.map(|t| t.to_wire()));
        // A pattern's source, in a fill or a stroke.
        if let Some(paint) = doc.get(*l).map(|n| n.paint()) {
            let brushes = paint.fills.iter().map(|f| &f.brush);
            for b in brushes.chain(paint.strokes.iter().map(|s| &s.brush)) {
                if let Some(crate::Brush::Pattern(p)) = b.literal() {
                    referred.insert(p.source.to_wire());
                }
            }
        }
    }
    referred.extend(cut);
    keep_referred_ids(&mut v, &referred);
    loose::tighten("tree", &mut v);
    keep_copy_italics(doc, &mut v);
    put_prototype(doc, &mut v, &mut layers.into_iter());
    Some(v)
}

/// Each list frame of `v` given its `list` and left without its copies: the
/// list makes them again from its template once inserted, and copies written
/// out would land as plain instances beside the ones it makes.
fn collapse_lists(doc: &Document, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let list = map
        .get("id")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire)
        .and_then(|id| doc.get(id))
        .and_then(|n| n.list());
    if let Some(list) = list {
        let copies: std::collections::HashSet<String> =
            list.copies.iter().map(|c| c.to_wire()).collect();
        if let Some(Value::Array(children)) = map.get_mut("children") {
            children.retain(|c| {
                c.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !copies.contains(id))
            });
        }
        let mut own = list.clone();
        own.copies.clear();
        map.insert(
            "list".into(),
            serde_json::to_value(&own).unwrap_or_default(),
        );
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        collapse_lists(doc, child);
    }
}

/// `chart` as a new frame takes it: no parts, nothing generated, and no file
/// it was read from, which a copy never carries.
fn ungenerated(chart: &crate::chart::Chart) -> crate::chart::Chart {
    let mut c = chart.clone();
    c.parts.clear();
    c.generated = None;
    c.grounded = None;
    c.minted = 0;
    c.source = None;
    c
}

/// Each chart frame of `v` given its `chart` and left without its parts: the
/// chart generates them again once inserted, and parts written out would land
/// as plain layers no chart owns.
fn collapse_charts(doc: &Document, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let chart = map
        .get("id")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire)
        .and_then(|id| doc.get(id))
        .and_then(|n| n.chart());
    if let Some(chart) = chart {
        let parts: std::collections::HashSet<String> =
            chart.parts.iter().map(|(_, id)| id.to_wire()).collect();
        if let Some(Value::Array(children)) = map.get_mut("children") {
            children.retain(|c| {
                c.get("id")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !parts.contains(id))
            });
        }
        map.insert(
            "chart".into(),
            serde_json::to_value(ungenerated(chart)).unwrap_or_default(),
        );
        return;
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        collapse_charts(doc, child);
    }
}

/// `v` cut `depth` levels below its root: a layer at the cut with children
/// gives `omitted`, their count, in their place, and its id goes into `cut`
/// so the tree keeps it for the next read to start from.
fn cut_at(v: &mut Value, depth: usize, cut: &mut std::collections::HashSet<String>) {
    let Value::Object(map) = v else { return };
    if depth == 0 {
        let count = map
            .get("children")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        if count > 0 {
            map.remove("children");
            map.insert("omitted".into(), Value::from(count));
            if let Some(Value::String(id)) = map.get("id") {
                cut.insert(id.clone());
            }
        }
        return;
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        cut_at(child, depth - 1, cut);
    }
}

/// The ids of a tree's layers, pre-order, as [`full_tree`] writes each.
fn layer_ids(v: &Value, out: &mut Vec<NodeId>) {
    if let Some(id) = v
        .get("id")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire)
    {
        out.push(id);
    }
    for child in v
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        layer_ids(child, out);
    }
}

/// The reactions a tree writes on `id`: its own when it has any, and a copy's
/// even when empty where its source has some, since `insert_subtree` does not
/// fill a copy's reactions from its main.
fn own_reactions(doc: &Document, id: NodeId) -> Option<&[Keyed<crate::prototype::Reaction>]> {
    let n = doc.get(id)?;
    let source = n.link().and_then(|s| doc.get(s));
    (!n.reactions().is_empty() || source.is_some_and(|s| !s.reactions().is_empty()))
        .then(|| n.reactions())
}

/// Each layer of the tree `v` given its `reactions` and `play` in the short forms
/// `set_reactions` and `set_play` take, taking the layers' ids from `layers`
/// pre-order. Written after the tree's own short forms, which do not reach them.
/// Each transition is written whole: the tree may be inserted on a page whose
/// default transition is not this one's.
fn put_prototype(doc: &Document, v: &mut Value, layers: &mut impl Iterator<Item = NodeId>) {
    let Some(id) = layers.next() else { return };
    let Value::Object(map) = v else { return };
    if let Some(reactions) = own_reactions(doc, id) {
        map.insert("reactions".into(), reactions_json(doc, reactions, None));
    }
    if let Some(n) = doc.get(id) {
        let source = n.link().and_then(|s| doc.get(s));
        if !n.play().is_empty() || source.is_some_and(|s| !s.play().is_empty()) {
            map.insert("play".into(), play_value(n.play()));
        }
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        put_prototype(doc, child, layers);
    }
}

/// Put back the `"italic": false` the short forms leave out of a copy's text
/// style where its source is italic, which `insert_subtree` would otherwise
/// fill back from the source.
fn keep_copy_italics(doc: &Document, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let italic_source = map
        .get("copy_of")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire)
        .and_then(|s| doc.get(s))
        .is_some_and(|s| matches!(s.kind(), NodeKind::Text { style, .. } if style.italic));
    if italic_source
        && let Some(Value::Object(style)) = map
            .get_mut("kind")
            .and_then(|k| k.get_mut("Text"))
            .and_then(|t| t.get_mut("style"))
    {
        style.entry("italic").or_insert(Value::Bool(false));
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        keep_copy_italics(doc, child);
    }
}

/// Drop `copy_of` from every layer of `v` whose instance root is `outer`.
fn unlink_members(doc: &Document, outer: NodeId, v: &mut Value) {
    let Value::Object(map) = v else { return };
    let id = map
        .get("id")
        .and_then(Value::as_str)
        .and_then(NodeId::from_wire);
    if id.and_then(|id| crate::component::instance_root(doc, id)) == Some(outer) {
        map.remove("copy_of");
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        unlink_members(doc, outer, child);
    }
}

/// Every layer id a layer of `v` refers to: its link, its swap, its lineage
/// key, its live brush, and its properties' bound layers and preferred mains; and a layer
/// holding properties itself, whose read id `insert_subtree` moves a list's
/// fills by.
fn referenced(v: &Value, out: &mut std::collections::HashSet<String>) {
    let Value::Object(map) = v else { return };
    if map.contains_key("props")
        && let Some(Value::String(id)) = map.get("id")
    {
        out.insert(id.clone());
    }
    for key in ["copy_of", "swap", "lineage"] {
        if let Some(Value::String(s)) = map.get(key) {
            out.insert(s.clone());
        }
    }
    if let Some(Value::String(s)) = map.get("brush").and_then(|b| b.get("of")) {
        out.insert(s.clone());
    }
    for p in map
        .get("props")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for key in ["bound", "preferred"] {
            for s in p.get(key).and_then(Value::as_array).into_iter().flatten() {
                if let Some(s) = s.as_str() {
                    out.insert(s.to_owned());
                }
            }
        }
    }
    for child in map
        .get("children")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        referenced(child, out);
    }
}

/// Keep each layer's `id` in `v` only where `referred` holds it.
fn keep_referred_ids(v: &mut Value, referred: &std::collections::HashSet<String>) {
    let Value::Object(map) = v else { return };
    if map
        .get("id")
        .and_then(Value::as_str)
        .is_none_or(|id| !referred.contains(id))
    {
        map.remove("id");
    }
    for child in map
        .get_mut("children")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        keep_referred_ids(child, referred);
    }
}

/// Fill in a tree's `like`s: a layer with `"like": "<id>"` takes that layer's
/// fills, strokes, effects, opacity and blend where it gives none, and a text
/// its text style field by field and its paragraph. A text that gives its own
/// fills does not take the style's `color`, which would draw over them. A style
/// card of the sample's comes along for each slot the layer takes whole: its
/// text style where the layer writes no style of its own, a paint list's where
/// it writes no list.
/// Refused when the sample has nothing to give: a text naming a layer that is
/// not one, or any layer naming one with no paint, which would otherwise draw
/// in the defaults without a word. Recurses into `children`.
pub(super) fn expand_like(doc: &Document, v: &mut Value) -> Result<(), String> {
    const LOOK: [&str; 5] = ["fills", "strokes", "effects", "opacity", "blend"];
    let Value::Object(map) = v else {
        return Ok(());
    };
    if let Some(like) = map.remove("like") {
        let own_fills = map.contains_key("fills");
        let id = like
            .as_str()
            .and_then(NodeId::from_wire)
            .ok_or_else(|| format!("`like`: {like} is not a layer id"))?;
        let Some(Value::Object(src)) = full_tree(doc, id, true) else {
            return Err(format!("`like`: no layer `{}`", id.to_wire()));
        };
        // A text kind written in any case, named as the model names it before
        // it is read, as the check's repair would only after this.
        if let Some(Value::Object(kind)) = map.get_mut("kind")
            && kind.len() == 1
            && let Some(written) = kind.keys().next().cloned()
            && written != "Text"
            && plain(&written) == "text"
            && let Some(inner) = kind.remove(&written)
        {
            kind.insert("Text".into(), inner);
        }
        let src_is_text = src.get("kind").and_then(|k| k.get("Text")).is_some();
        let is_text = map.get("kind").and_then(|k| k.get("Text")).is_some();
        let what = || {
            doc.get(id)
                .map_or("layer", |n| n.kind().default_name())
                .to_lowercase()
        };
        if is_text && !src_is_text {
            return Err(format!(
                "`like`: `{}` is a {}, not a text, so it has no text style to give; name a text",
                id.to_wire(),
                what()
            ));
        }
        if !src_is_text && !LOOK.iter().any(|k| src.contains_key(*k)) {
            return Err(format!(
                "`like`: `{}` is a {} with no fill, stroke or effect to give",
                id.to_wire(),
                what()
            ));
        }
        // The sample's style cards come along for each slot the layer takes whole
        // from it, so a look taken from a styled sample stays bound, not raw.
        let own_style = map
            .get("kind")
            .and_then(|k| k.get("Text"))
            .is_some_and(|t| t.get("style").is_some());
        if let Some(Value::Object(cards)) = src.get("styles") {
            let takes = |slot: &str| match slot {
                "text" => is_text && !own_style,
                "fills" | "strokes" | "effects" => !map.contains_key(slot),
                _ => false,
            };
            let taken: Map<String, Value> = cards
                .iter()
                .filter(|(slot, _)| takes(slot))
                .map(|(slot, id)| (slot.clone(), id.clone()))
                .collect();
            if !taken.is_empty()
                && let Value::Object(styles) = map
                    .entry("styles")
                    .or_insert_with(|| Value::Object(Map::new()))
            {
                for (slot, id) in taken {
                    styles.entry(slot).or_insert(id);
                }
            }
        }
        for k in LOOK {
            if let Some(val) = src.get(k) {
                map.entry(k).or_insert_with(|| val.clone());
            }
        }
        let src_text = src.get("kind").and_then(|k| k.get("Text"));
        let text = map.get_mut("kind").and_then(|k| k.get_mut("Text"));
        if let (Some(Value::Object(from)), Some(Value::Object(to))) = (src_text, text) {
            if let Some(Value::Object(src_style)) = from.get("style") {
                let style = to
                    .entry("style")
                    .or_insert_with(|| Value::Object(Map::new()));
                if let Value::Object(style) = style {
                    for (k, val) in src_style {
                        if own_fills && k == "color" {
                            continue;
                        }
                        style.entry(k.clone()).or_insert_with(|| val.clone());
                    }
                }
            }
            if let Some(p) = from.get("paragraph") {
                to.entry("paragraph").or_insert_with(|| p.clone());
            }
        }
    }
    if let Some(Value::Array(children)) = map.get_mut("children") {
        for child in children {
            expand_like(doc, child)?;
        }
    }
    Ok(())
}

/// The blend mode a [`BLENDS`] label names; Normal for none.
pub(super) fn blend_of(label: &str) -> BlendMode {
    BlendMode::ALL
        .into_iter()
        .find(|m| m.label() == label)
        .unwrap_or(BlendMode::Normal)
}

/// Fill in a tree's copies: a layer whose `copy_of` names a document layer no
/// layer of the tree was read as takes what it leaves out from that layer, its
/// kind whole, and its children as copies of that layer's when it gives none,
/// so the fields it writes are its overrides. A copy taking a new layer's
/// defaults instead would override its main's look with nothing. Runs after
/// [`expand_like`], whose sample's look is the copy's own. Recurses into
/// `children`.
pub(super) fn expand_copies(doc: &Document, v: &mut Value) {
    fn read_ids(v: &Value, out: &mut FxHashSet<String>) {
        if let Some(id) = v.get("id").and_then(Value::as_str) {
            out.insert(id.to_owned());
        }
        for child in v
            .get("children")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            read_ids(child, out);
        }
    }
    /// What a main has that is its own and not a copy's.
    const MAIN_ONLY: [&str; 10] = [
        "id",
        "component",
        "set",
        "variant",
        "lineage",
        "props",
        "description",
        "doc_link",
        "guides",
        "copy_of",
    ];
    /// `main`, a [`full_tree`] read, as a copy of it: each layer links to the
    /// one it was read from.
    fn as_copy(main: &mut Value) {
        let Value::Object(map) = main else { return };
        if let Some(Value::String(id)) = map.remove("id") {
            for k in MAIN_ONLY {
                map.remove(k);
            }
            map.insert("copy_of".into(), Value::String(id));
        }
        for child in map
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            as_copy(child);
        }
    }
    /// A copy's `own` kind completed from its main's `theirs` where both are the
    /// same variant: each field it leaves out, a text's style field by field.
    /// A text giving its own content takes none of the main's runs, which index
    /// the main's words.
    fn merge_kind(own: &mut Map<String, Value>, theirs: &Map<String, Value>) {
        let Some((variant, Value::Object(from))) = theirs.iter().next() else {
            return;
        };
        let Some(Value::Object(to)) = own.get_mut(variant) else {
            return;
        };
        let own_words = to.contains_key("content");
        for (k, val) in from {
            if own_words && matches!(k.as_str(), "spans" | "para_spans") {
                continue;
            }
            match (to.get_mut(k), val) {
                (Some(Value::Object(mine)), Value::Object(main)) if k == "style" => {
                    for (sk, sv) in main {
                        mine.entry(sk.clone()).or_insert_with(|| sv.clone());
                    }
                }
                (Some(_), _) => {}
                (None, _) => {
                    to.insert(k.clone(), val.clone());
                }
            }
        }
    }
    /// A copy's `own` kind written in any case, or a frame as `Frame`, named as
    /// its main's `theirs` is, so [`merge_kind`] meets the same variant.
    fn name_variant(own: &mut Map<String, Value>, theirs: &Map<String, Value>) {
        let (Some(variant), Some(written)) = (theirs.keys().next(), own.keys().next().cloned())
        else {
            return;
        };
        let want = plain(variant);
        let mine = plain(&written);
        if written != *variant
            && own.len() == 1
            && (mine == want || alias(&mine) == want)
            && let Some(inner) = own.remove(&written)
        {
            own.insert(variant.clone(), inner);
        }
    }
    /// `above` is the main of the copy this layer sits in, if any.
    fn walk(doc: &Document, read: &FxHashSet<String>, v: &mut Value, above: Option<NodeId>) {
        let Value::Object(map) = v else { return };
        let source = map
            .get("copy_of")
            .and_then(Value::as_str)
            .filter(|id| !read.contains(*id))
            .and_then(NodeId::from_wire)
            .filter(|id| doc.get(*id).is_some());
        let main = source.and_then(|id| full_tree(doc, id, false));
        if let Some(Value::Object(mut main)) = main {
            for k in MAIN_ONLY {
                main.remove(k);
            }
            // Its place is its main's only as a copy of that main's own child;
            // a layer copied in from elsewhere lands where a new layer does.
            let own_child = above.is_some()
                && source.and_then(|s| doc.get(s)).and_then(|n| n.parent()) == above;
            if !own_child {
                main.remove("transform");
            }
            if let (Some(Value::Object(own)), Some(Value::Object(theirs))) =
                (map.get_mut("kind"), main.get("kind"))
            {
                name_variant(own, theirs);
            }
            // `corner_radius`, the name `set` takes, is the copy's own corners,
            // not to lose to the main's merged in below.
            let own_corners = map
                .get("kind")
                .and_then(Value::as_object)
                .and_then(|k| k.values().next())
                .is_some_and(|inner| inner.get("corner_radii").is_some());
            let radius = (!own_corners)
                .then(|| map.remove("corner_radius"))
                .flatten();
            if let (Some(Value::Object(own)), Some(Value::Object(theirs))) =
                (map.get_mut("kind"), main.get("kind"))
            {
                merge_kind(own, theirs);
            }
            if let Some(r) = radius {
                map.entry("kind")
                    .or_insert_with(|| main.get("kind").cloned().unwrap_or_default());
                match map
                    .get_mut("kind")
                    .and_then(Value::as_object_mut)
                    .and_then(|k| k.iter_mut().next())
                {
                    Some((variant, Value::Object(inner)))
                        if matches!(variant.as_str(), "Rect" | "Artboard") =>
                    {
                        inner.insert("corner_radii".into(), r);
                    }
                    // No corners to take it: left for the read to refuse.
                    _ => {
                        map.insert("corner_radius".into(), r);
                    }
                }
            }
            if !map.contains_key("children")
                && let Some(children) = main.get_mut("children")
            {
                for child in children.as_array_mut().into_iter().flatten() {
                    as_copy(child);
                }
            }
            for (k, val) in main {
                map.entry(k).or_insert(val);
            }
        }
        for child in map
            .get_mut("children")
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            walk(doc, read, child, source);
        }
    }
    let mut read = FxHashSet::default();
    read_ids(v, &mut read);
    walk(doc, &read, v, None);
}
