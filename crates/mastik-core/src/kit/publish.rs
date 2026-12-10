//! A kit's published state: what a publish freezes, what it leaves out, and
//! what changed since the last one.

use super::*;

/// A kit's **published state** (§5.3e, §15 D1011 (2)): the frozen copy consumers
/// vendor from, never the working document.
///
/// **It is a [`Document`]**, with the kit's own ids: its root holds every main
/// and component set the kit published, and its vault the kit mains *they* were
/// built from — a main of this kit that nests an instance of another kit's. So
/// the loader, `component::check` and [`check`] hold it to every rule a document
/// is held to, without a second set of rules for a second shape. The kit's ids
/// are kept, not minted, because they are what a consumer's [`Origin::node`]
/// names: the same main keeps its id across publishes, which is how an update
/// finds it.
#[derive(Clone, Debug, PartialEq)]
pub struct Published {
    doc: Document,
    /// For each published main or set, the name of the top-level frame it sat
    /// in when it was published — the picker's grouping, since Mastik has no
    /// pages (§15 D1011 (4)). Absent for one outside any frame.
    groups: Vec<(NodeId, String)>,
    /// The kit's typed name at the publish, which each vendored main records
    /// ([`Origin::name`]) so a consumer can still say which kit it lost.
    name: Option<String>,
}

impl Published {
    /// Assemble a published state read from a file. `doc` has been through the
    /// loader; a group naming a node that is not published is dropped rather than
    /// refused, since it is a label.
    pub(crate) fn from_parts(
        doc: Document,
        groups: Vec<(NodeId, String)>,
        name: Option<String>,
    ) -> Self {
        let tops: FxHashSet<NodeId> = doc
            .get(doc.first_page())
            .map(|r| r.children.iter().copied().collect())
            .unwrap_or_default();
        let groups = groups
            .into_iter()
            .filter(|(t, _)| tops.contains(t))
            .collect();
        Self { doc, groups, name }
    }

    /// The kit's name at the publish, when it had one.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The frozen document: published mains and sets on its one page, their kit
    /// dependencies in its vault.
    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// The published mains and component sets, in the kit's document order.
    pub fn tops(&self) -> &[NodeId] {
        self.doc
            .get(self.doc.first_page())
            .map(|r| r.children.as_slice())
            .unwrap_or(&[])
    }

    /// The top-level frame `top` sat in when it was published (§15 D1011 (4)).
    pub fn group(&self, top: NodeId) -> Option<&str> {
        self.groups
            .iter()
            .find(|(t, _)| *t == top)
            .map(|(_, g)| g.as_str())
    }

    /// Every `(top, frame name)` pair, for the file.
    pub(crate) fn groups(&self) -> &[(NodeId, String)] {
        &self.groups
    }
}

/// The mains and sets a publish freezes, in document order: every set, and every
/// main that is not a set's variant, on every page that is not a draft — and
/// the ones on draft pages those reach ([`draft_tops`]).
fn published_tops(doc: &Document) -> Vec<NodeId> {
    let mut tops = tops_on(doc, doc.gathered_pages());
    tops.extend(draft_tops(doc, &tops));
    crate::build::all_in_document_order(doc, &tops)
}

/// The outermost sets and mains under each of `roots`, in document order.
fn tops_on(doc: &Document, roots: impl Iterator<Item = NodeId>) -> Vec<NodeId> {
    let mut out = Vec::new();
    for root in roots {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            if id != root && (n.set.is_some() || n.component) {
                out.push(id);
                // A set's variants are published with it; a main holds no main.
                continue;
            }
            stack.extend(n.children.iter().rev().copied());
        }
    }
    out
}

/// The sets and mains on draft pages that a publish carries anyway, because a
/// published one uses them ([`draft_tops`]) — what the publish message names.
pub fn carried_from_drafts(doc: &Document) -> Vec<NodeId> {
    let tops = tops_on(doc, doc.gathered_pages());
    draft_tops(doc, &tops)
}

/// A prototype action a publish leaves out of a kit main, since its target lies
/// outside the main, in the kit's own document, where no consumer reaches it.
#[derive(Clone, Debug, PartialEq)]
pub struct LeftOut {
    /// The main holding the layer.
    pub main: NodeId,
    /// The layer whose reaction runs the action.
    pub layer: NodeId,
    pub action: crate::prototype::Action,
}

/// The actions a publish of `doc` leaves out ([`kept_inside`]), what the
/// publish message names.
pub fn left_out(doc: &Document) -> Vec<LeftOut> {
    published_tops(doc)
        .into_iter()
        .filter_map(|t| doc.capture_subtree(t))
        .flat_map(|mut captured| kept_inside(doc, &mut captured))
        .collect()
}

/// The layers of `doc`'s published mains whose pattern fill or stroke tiles a
/// layer outside its own main: a consumer gets no such layer, so the pattern
/// draws nothing there. What the publish message names; there is no bake of a
/// pattern to publish in its place.
pub fn tiles_outside(doc: &Document) -> Vec<NodeId> {
    let mut out = Vec::new();
    for t in published_tops(doc) {
        let nodes = crate::build::subtree_nodes(doc, &[t]);
        let inside: FxHashSet<NodeId> = nodes.iter().copied().collect();
        out.extend(nodes.into_iter().filter(|id| {
            doc.get(*id)
                .is_some_and(|n| crate::pattern::sources_of(n).any(|s| !inside.contains(&s)))
        }));
    }
    out
}

/// `captured`, a published top's subtree, with every action whose layer target
/// lies outside it taken out of its reactions, nested ones included, and a
/// reaction this leaves with no action dropped; answers what it took out. A
/// change of state is judged by its instance alone: the variant it switches to
/// is a main the kit carries. A reaction whose trigger watches a frame outside
/// (a scroll trigger) is taken out whole. A publish carries none of the kit's
/// tables, so an action naming one (a row action, an expression reading a cell)
/// is taken out too, and a reaction on *table changes* whole. A target is read as its holder reads it
/// ([`crate::prototype::resolve_target`]), so a nested instance's reaction that
/// names its own layers is kept.
fn kept_inside(doc: &Document, captured: &mut [Node]) -> Vec<LeftOut> {
    use crate::item::Keyed;
    use crate::prototype::{Action, Branch, Reaction};
    fn kept(
        list: &[Keyed<Action>],
        reaches: &dyn Fn(NodeId) -> bool,
        out: &mut Vec<Action>,
    ) -> Vec<Keyed<Action>> {
        let mut keep = Vec::new();
        for k in list {
            // The kit's tables never reach a consumer, so an action naming one,
            // or a condition reading one, is left out whole.
            let names_table = match &k.value {
                Action::Conditional { .. } => k
                    .value
                    .exprs()
                    .iter()
                    .any(|e| e.refs().iter().any(|r| r.table().is_some())),
                other => !other.tables().is_empty(),
            };
            if names_table {
                out.push(k.value.clone());
                continue;
            }
            let targets = match &k.value {
                Action::Conditional {
                    branches,
                    otherwise,
                } => {
                    keep.push(k.map(|_| {
                        Action::Conditional {
                            branches: branches
                                .iter()
                                .map(|b| Branch {
                                    when: b.when.clone(),
                                    actions: kept(&b.actions, reaches, out),
                                })
                                .collect(),
                            otherwise: kept(otherwise, reaches, out),
                        }
                    }));
                    continue;
                }
                Action::ChangeState { instance, .. } => vec![*instance],
                other => other.layer_targets(),
            };
            match targets.into_iter().all(reaches) {
                true => keep.push(k.clone()),
                false => out.push(k.value.clone()),
            }
        }
        keep
    }
    let inside: FxHashSet<NodeId> = captured.iter().map(|n| n.id).collect();
    // A scroll effect naming a frame outside follows the nearest one instead.
    for n in captured.iter_mut() {
        let holder = n.id;
        if let Some(e) = n.play.scroll_effect.as_mut()
            && let Some(f) = e.frame
            && !inside.contains(&crate::prototype::resolve_target(doc, holder, f))
        {
            e.frame = None;
        }
    }
    let mut out = Vec::new();
    for n in captured.iter_mut().filter(|n| !n.reactions.is_empty()) {
        let holder = n.id;
        let reaches =
            |t: NodeId| inside.contains(&crate::prototype::resolve_target(doc, holder, t));
        let mut taken = Vec::new();
        n.reactions = n
            .reactions
            .iter()
            .filter_map(|r| {
                // A trigger watching a frame outside, or one of the kit's
                // tables, never fires in a consumer: the whole reaction is
                // left out.
                if r.trigger.layer_target().is_some_and(|t| !reaches(t))
                    || r.trigger.table().is_some()
                {
                    taken.extend(r.actions.iter().map(|k| k.value.clone()));
                    return None;
                }
                let before = taken.len();
                let actions = kept(&r.actions, &reaches, &mut taken);
                let emptied = actions.is_empty() && taken.len() > before;
                (!emptied).then(|| {
                    r.map(|r| Reaction {
                        trigger: r.trigger.clone(),
                        actions,
                    })
                })
            })
            .collect();
        let main = main_holding(doc, holder);
        out.extend(taken.into_iter().map(|action| LeftOut {
            main,
            layer: holder,
            action,
        }));
    }
    out
}

/// The sets and mains on draft pages that `tops` reach — by a link, a swap or a
/// bound property, transitively — and so are published with them: a draft keeps
/// its own components out of a kit, never a piece the kit's components use.
fn draft_tops(doc: &Document, tops: &[NodeId]) -> Vec<NodeId> {
    let drafts: FxHashSet<NodeId> =
        tops_on(doc, doc.pages().iter().filter(|p| p.draft).map(|p| p.id))
            .into_iter()
            .collect();
    if drafts.is_empty() {
        return Vec::new();
    }
    let reach = |t: NodeId| refs_out(&doc.capture_subtree(t).unwrap_or_default());
    let mut pending: Vec<NodeId> = tops.iter().flat_map(|t| reach(*t)).collect();
    let mut out = Vec::new();
    while let Some(r) = pending.pop() {
        let Some(t) = doc.self_and_ancestors(r).find(|a| drafts.contains(a)) else {
            continue;
        };
        if out.contains(&t) {
            continue;
        }
        pending.extend(reach(t));
        out.push(t);
    }
    out
}

/// The top-level frame a published main or set sits in, when it is not itself
/// one — the page's child above it.
fn top_frame_name(doc: &Document, id: NodeId) -> Option<String> {
    let mut at = id;
    let mut above = doc.get(id)?.parent;
    while let Some(p) = above {
        if doc.is_page(p) {
            let n = doc.get(at)?;
            return (at != id && matches!(n.kind, NodeKind::Artboard { .. }))
                .then(|| n.name.clone());
        }
        at = p;
        above = doc.get(p)?.parent;
    }
    None
}

/// Every node a set of captured nodes refers to outside itself — links, swaps
/// and bound layers — which a frozen or vendored copy must carry along.
pub(super) fn refs_out<'a>(nodes: impl IntoIterator<Item = &'a Node>) -> Vec<NodeId> {
    let nodes: Vec<&Node> = nodes.into_iter().collect();
    let inside: FxHashSet<NodeId> = nodes.iter().map(|n| n.id).collect();
    let mut out = Vec::new();
    for n in nodes {
        let bound = n.props.iter().flat_map(|p| p.value.bound.iter().copied());
        for r in n.link.into_iter().chain(n.swap).chain(bound) {
            if !inside.contains(&r) {
                out.push(r);
            }
        }
    }
    out
}

/// The child of a root — a page or the vault — that `id` sits under.
pub(super) fn top_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut at = id;
    for _ in 0..=doc.node_map().len() {
        let p = doc.get(at)?.parent?;
        if doc.is_page(p) || Some(p) == doc.vault() {
            return Some(at);
        }
        at = p;
    }
    None
}

/// Freeze `doc`'s mains and sets as its published state (§5.3e) — what *Publish*
/// stores beside the working document. `None` when the document holds no main.
///
/// Each published main or set is copied whole, ids kept, onto the frozen
/// document's one page; every main of `doc`'s own vault one of them reaches —
/// through a link, a swap, or a nested instance of a nested instance — is
/// copied whole under the frozen vault with its origin, so a consumer vendors a
/// transitive main from the kit it came from rather than from this one. A
/// published main keeps only the prototype actions whose targets lie inside it
/// ([`kept_inside`]). A path drawing with a brush outside its own published main
/// is published baked ([`baked_outside`]).
pub fn freeze(doc: &Document) -> Option<Published> {
    let tops = published_tops(doc);
    if tops.is_empty() {
        return None;
    }
    if let Some(baked) = baked_outside(doc, &tops) {
        return frozen(&baked, &published_tops(&baked));
    }
    frozen(doc, &tops)
}

/// The actor a [`baked_outside`] copy mints its bakes' ids from, so publishing
/// one document twice freezes the same bytes.
const FREEZE_ACTOR: u64 = 0xF2_EE2E;

/// The actor the bake of brushed layer `u` mints as: [`FREEZE_ACTOR`] mixed
/// with `u`'s id (a splitmix64 finaliser), the same on every publish.
fn bake_actor(u: NodeId) -> u64 {
    let mut x = FREEZE_ACTOR ^ u.actor ^ u.seq.rotate_left(32);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    (x ^ (x >> 31)).max(1)
}

/// A copy of `doc` with every live brush under each of `tops` whose brush lies
/// outside that top baked; `None` when there is none. A consumer vendors one main
/// and the mains its links reach, never another published main for a brush, so
/// the link would name nothing there and the path would draw its bare strokes.
fn baked_outside(doc: &Document, tops: &[NodeId]) -> Option<Document> {
    let mut users: Vec<NodeId> = Vec::new();
    for t in tops {
        let inside: FxHashSet<NodeId> = crate::build::subtree_nodes(doc, &[*t])
            .into_iter()
            .collect();
        users.extend(inside.iter().copied().filter(|id| {
            doc.get(*id)
                .and_then(|n| n.brush)
                .is_some_and(|l| !inside.contains(&l.of))
        }));
    }
    if users.is_empty() {
        return None;
    }
    let res = crate::Resolved::rebuild(doc);
    // Each user's bake mints from an actor of its own, so one main's bake
    // growing or moving never renumbers another's, which would count that
    // main as changed and cut its consumers' overrides on the bake loose.
    let ops: Vec<Operation> = crate::build::in_document_order(doc, &users)
        .into_iter()
        .filter_map(|u| crate::live_brush::bake(doc, &res, &mut IdSource::new(bake_actor(u)), u))
        .flat_map(|(ops, _)| ops)
        .collect();
    let mut scratch = doc.clone();
    scratch.apply(&crate::Transaction(ops)).ok()?;
    Some(scratch)
}

/// [`freeze`]'s body over `doc`, whose published tops are `tops`.
fn frozen(doc: &Document, tops: &[NodeId]) -> Option<Published> {
    let tops = tops.to_vec();
    let (mut root, page) = frozen_page(doc);
    let mut nodes: FxHashMap<NodeId, Node> = FxHashMap::default();
    let mut groups = Vec::new();
    for t in &tops {
        let mut captured = doc.capture_subtree(*t)?;
        captured[0].parent = Some(root.id);
        root.children.push(*t);
        if let Some(g) = top_frame_name(doc, *t) {
            groups.push((*t, g));
        }
        // Bindings kept: the frozen copy carries the table they read (§15 D1064,
        // below), as it carries the images its fills key into — **all but the
        // top's own visibility**, frozen to what it shows (D1064's amendment): an
        // instance root keeps its own visibility, so nothing downstream reads
        // that binding, and keeping it put its variable in the frozen table,
        // where a cell edit counted as a change ([`Changes::tokens`]) with no
        // component changed.
        top_visibility_frozen(doc, &mut captured);
        kept_inside(doc, &mut captured);
        nodes.extend(captured.into_iter().map(|n| (n.id, n)));
    }

    // The vault mains the published ones reach, transitively.
    let mut vault_tops: Vec<NodeId> = Vec::new();
    let mut pending = refs_out(nodes.values());
    let mut seen: FxHashSet<NodeId> = FxHashSet::default();
    while let Some(r) = pending.pop() {
        if nodes.contains_key(&r) || !doc.in_vault(r) {
            continue;
        }
        let Some(t) = top_of(doc, r) else { continue };
        if !seen.insert(t) {
            continue;
        }
        let mut captured = doc.capture_subtree(t)?;
        top_visibility_frozen(doc, &mut captured);
        pending.extend(refs_out(&captured));
        vault_tops.push(t);
        nodes.extend(captured.into_iter().map(|n| (n.id, n)));
    }
    let vault = if vault_tops.is_empty() {
        None
    } else {
        let v = doc.vault()?;
        let mut vn = doc.get(v)?.clone();
        // In the vault's own order, so a re-publish freezes the same bytes.
        vn.children.retain(|c| vault_tops.contains(c));
        nodes.insert(v, vn);
        Some(v)
    };
    nodes.insert(root.id, root);

    let images: FxHashMap<_, _> =
        crate::build::image_ids_in(&nodes.values().cloned().collect::<Vec<_>>())
            .into_iter()
            .filter_map(|id| doc.image(&id).map(|e| (id, e.clone())))
            .collect();
    let (variables, styles) = frozen_tables(doc, nodes.values());
    let frozen = Document::from_parts(
        doc.schema_version(),
        nodes,
        vec![page],
        vault,
        Vec::new(),
        images,
        variables,
        styles,
        // The kit's scripts, which a consumer lists from the published state so
        // they follow the kit's updates.
        doc.scripts().to_vec(),
        Vec::new(),
        Default::default(),
        Default::default(),
        None,
    );
    debug_assert!(
        crate::component::check(frozen.node_map()).is_ok()
            && check(frozen.node_map(), frozen.vault()).is_ok(),
        "a frozen kit breaks a rule its working document keeps"
    );
    Some(Published {
        doc: frozen,
        groups,
        name: doc.meta().name.clone(),
    })
}

/// A frozen top's visibility binding, and every main root's in it, detached to
/// what it shows (§15 D1064's amendment, the edge its first fix left): a
/// published main's or set's own visibility is its place on the kit's page,
/// and a variant's its place in its set — an instance root keeps its own
/// (`propagate::is_placement`), a variant switch or a swap the slot's
/// (§15 D983) — so no instance downstream receives it ([`reach`] blanks it)
/// and the variable it reads must not travel for it.
fn top_visibility_frozen(doc: &Document, captured: &mut [Node]) {
    for (i, n) in captured.iter_mut().enumerate() {
        if (i == 0 || n.component) && n.visible_var.is_some() {
            n.visible = doc.shown(n.id);
            n.visible_var = None;
        }
    }
}

/// The variables and styles a frozen kit carries (§15 D1064): **what its nodes
/// read**, closed over styles and aliases (`crate::kit_tokens::reached`) — the kit's
/// own and the third kits' it vendored, those with their origins and their kits'
/// modes — and the kit's whole mode list, which are the kit's modes downstream.
/// No mapping travels: the per-kit mapping is each consumer's own (D1038 (b)).
///
/// A variable the mains do not read stays home, as a main the kit does not
/// publish does: what a consumer holds of a kit is what its mains need.
fn frozen_tables<'a>(
    doc: &Document,
    nodes: impl IntoIterator<Item = &'a Node>,
) -> (crate::variable::Variables, crate::style::Styles) {
    let nodes: Vec<&Node> = nodes.into_iter().collect();
    let t = doc.variables();
    let (vs, ss) = crate::kit_tokens::reached(t, doc.styles(), nodes.iter().copied());
    // The modes the nodes are set to, pick by width, and their reactions set.
    let modes: Vec<crate::variable::ModeId> = nodes
        .iter()
        .flat_map(|n| {
            let set = crate::prototype::modes_set(&n.reactions);
            let queried = n.queries.iter().flat_map(|q| q.keys().copied());
            n.modes.iter().copied().chain(set).chain(queried)
        })
        .collect();
    if vs.is_empty() && ss.is_empty() && modes.is_empty() {
        return Default::default();
    }
    let vars: std::collections::BTreeMap<_, _> = vs
        .iter()
        .filter_map(|v| t.get(*v).map(|var| (*v, var.clone())))
        .collect();
    let mut kits = std::collections::BTreeMap::new();
    let kit_modes = modes
        .iter()
        .filter_map(|m| t.kit_mode_of(*m).map(|(k, _)| k.to_string()));
    for k in vars
        .values()
        .filter_map(|v| v.kit().map(str::to_string))
        .chain(kit_modes)
    {
        if let Some(km) = t.kits().get(&k) {
            kits.entry(k).or_insert_with(|| crate::variable::KitModes {
                map: Default::default(),
                ..km.clone()
            });
        }
    }
    // The kit's own modes whenever anything of its own is read or set — a
    // variable of its own, or a frame set to one of its modes or a reaction
    // setting one.
    let own =
        vars.values().any(|v| v.origin.is_none()) || modes.iter().any(|m| t.mode(*m).is_some());
    let variables = crate::variable::Variables {
        collections: if own {
            t.collections().to_vec()
        } else {
            vec![crate::variable::Collection::first()]
        },
        vars,
        kits,
        previewed_width: None,
        played: Default::default(),
    };
    let styles = crate::style::Styles::from_list(
        ss.iter()
            .filter_map(|s| doc.styles().get(*s).cloned())
            .collect(),
    );
    (variables, styles)
}

/// What a publish would change (§5.3e): the kit's mains and sets against
/// what it last published, by id — added, changed, removed. Never published,
/// every one is added.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Published now and not before, in the kit's document order.
    pub added: Vec<NodeId>,
    /// Published both times, and different.
    pub changed: Vec<NodeId>,
    /// Published before and not now — ids in the last published state, whose
    /// consumers keep them as local copies (D1011 (3)).
    pub removed: Vec<NodeId>,
    /// The kit's name changed since its last publish — what a consumer calls it
    /// once the kit is lost, so worth a publish though no component changed.
    pub renamed: bool,
    /// The published mains' order changed — the order a consumer's picker lists
    /// them in, so worth a publish as the name is: §15 D1015 counts what changes
    /// downstream.
    pub reordered: bool,
    /// The variables or styles the mains read changed — a value, a name, a mode
    /// (§15 D1064): a change every consumer draws though no node of a main moved.
    pub tokens: bool,
    /// The kit's scripts changed — the ones its consumers list and run, so worth
    /// a publish though no component changed.
    pub scripts: bool,
}

impl Changes {
    /// How many components a publish would carry — the top bar's *Publish N*.
    pub fn count(&self) -> usize {
        self.added.len() + self.changed.len() + self.removed.len()
    }

    /// Whether a publish would carry anything: a component, the kit's name, the
    /// order of its components, the variables and styles they read, or a script.
    pub fn any(&self) -> bool {
        self.count() > 0 || self.renamed || self.reordered || self.tokens || self.scripts
    }
}

/// `doc`'s changes since its last publish (§5.3e's change count).
///
/// **Frozen state against frozen state**: the working document is frozen as a
/// publish would freeze it ([`freeze`]) and each published main or set compared,
/// with the kit mains it reaches, to the last publish's. **A main's own place is
/// not compared** — its transform, its parent in the kit, its insets, its layout
/// item and its visibility, every field an instance root keeps as its own — nor
/// an origin's version: a consumer's copy sits in a vault where none of them
/// reaches an instance, so moving, pinning or hiding a main on the kit's canvas
/// is not a change anyone downstream receives ([`reach`]). **The mains' order
/// is**, as [`Changes::reordered`]: it is the order a consumer's picker lists
/// them in.
pub fn changes(doc: &Document) -> Changes {
    let now = freeze(doc);
    let before = doc.published();
    let tops_now: Vec<NodeId> = now.as_ref().map(|p| p.tops().to_vec()).unwrap_or_default();
    let tops_before: Vec<NodeId> = before.map(|p| p.tops().to_vec()).unwrap_or_default();
    let mut out = Changes::default();
    for t in &tops_now {
        if !tops_before.contains(t) {
            out.added.push(*t);
        } else if let (Some(n), Some(b)) = (&now, before)
            && (reach(n.document(), *t) != reach(b.document(), *t)
                // Its top-level frame is a consumer's picker grouping (D1011
                // (4)), so moving it into another frame is a change downstream
                // though no node is.
                || n.group(*t) != b.group(*t))
        {
            out.changed.push(*t);
        }
    }
    // The order of the mains published both times.
    let kept = |of: &[NodeId], other: &[NodeId]| -> Vec<NodeId> {
        of.iter().copied().filter(|t| other.contains(t)).collect()
    };
    out.reordered = kept(&tops_now, &tops_before) != kept(&tops_before, &tops_now);
    out.removed = tops_before
        .into_iter()
        .filter(|t| !tops_now.contains(t))
        .collect();
    out.renamed = before.is_some_and(|b| b.name() != doc.meta().name.as_deref());
    // A third kit's origin version alone is no change the mains read, as
    // `reach` holds for nodes: accepting its update rewrites every held copy.
    let tables = |p: Option<&Published>| {
        p.map(|p| {
            let (mut vars, mut styles) = (
                p.document().variables().clone(),
                p.document().styles().clone(),
            );
            for o in vars.vars.values_mut().filter_map(|v| v.origin.as_mut()) {
                o.version = 0;
            }
            for o in styles.styles.values_mut().filter_map(|s| s.origin.as_mut()) {
                o.version = 0;
            }
            (vars, styles)
        })
        .unwrap_or_default()
    };
    out.tokens = tables(now.as_ref()) != tables(before);
    let scripts = |p: Option<&Published>| p.map(|p| p.document().scripts().to_vec());
    out.scripts = scripts(now.as_ref()).unwrap_or_default() != scripts(before).unwrap_or_default();
    out
}

/// Every node `top` shows in a frozen document — its subtree and, transitively,
/// the vault mains it reaches — by id, with **every reached top's own place
/// blanked**, not only `top`'s ([`changes`]).
fn reach(frozen: &Document, top: NodeId) -> std::collections::BTreeMap<NodeId, Node> {
    let mut out = std::collections::BTreeMap::new();
    let mut pending = vec![top];
    while let Some(t) = pending.pop() {
        let Some(captured) = frozen.capture_subtree(t) else {
            continue;
        };
        for r in refs_out(&captured) {
            if let Some(rt) = top_of(frozen, r)
                && !out.contains_key(&rt)
            {
                pending.push(rt);
            }
        }
        // Every top's place, not only `top`'s: a main nesting another reaches it,
        // and moving the nested one across the canvas changes neither for a
        // consumer — blanking `top` alone would count Card changed when Icon
        // moved.
        //
        // 🚨 **And all of a top's place, not only its transform**: an instance
        // root's insets, its layout item and its visibility are its own as its
        // transform is (`propagate::is_placement`), so hiding a main on the kit's
        // page, or moving one pinned in a frame, reached no consumer's instance —
        // and was counted, an update for nothing. Nor is an origin's **version** a
        // change anyone draws: accepting a third kit's update moves it on every
        // main that nests it, and counted each as changed.
        for mut n in captured {
            if n.id == t {
                n.transform = kurbo::Affine::IDENTITY;
                n.parent = None;
                n.insets = Default::default();
                n.item = Default::default();
                n.visible = true;
                // And its binding, now that a frozen copy keeps bindings (§15
                // D1064; D1059's amendment, item 6): an instance root keeps
                // its own visibility, bound or not.
                n.visible_var = None;
            } else if n.component {
                // A variant's visibility is its place in its set, as a top's on
                // the page (`top_visibility_frozen`).
                n.visible = true;
                n.visible_var = None;
            }
            if let Some(o) = &mut n.origin {
                o.version = 0;
            }
            out.insert(n.id, n);
        }
    }
    out
}

/// Publish `doc` as a kit (§5.3e): freeze it, bump its mark's version, stamp
/// `date` and `note`, and keep the frozen copy beside the working document. The
/// new version, or `None` when the document is not a kit or has nothing to
/// publish.
///
/// **Not undoable** (§15 D1011 (2)), and not an operation: like *Save*, it is an
/// outward act the history cannot take back from documents that already read it.
/// `date` is the caller's clock — a publish is stamped by the user's act, never
/// by a save (`crate::meta`'s rule about clocks).
pub fn publish(doc: &mut Document, note: Option<String>, date: u64) -> Option<u32> {
    let mut meta = doc.meta().clone();
    let mark = meta.kit.as_mut()?;
    // A kit that deleted its last main still has something to publish — that it
    // publishes nothing now, so its consumers keep their copies as local mains
    // (D1011 (3)). Only a kit that never published and holds no main has none.
    let frozen = match freeze(doc) {
        Some(f) => f,
        None if doc.published().is_some() => empty_published(doc),
        None => return None,
    };
    mark.version += 1;
    mark.date = Some(date);
    mark.note = note.filter(|n| !n.trim().is_empty());
    let version = mark.version;
    doc.set_meta(meta);
    doc.set_published(Some(frozen));
    Some(version)
}

/// The frozen document's one page: an empty root under the id of `doc`'s first
/// page, on its ground.
fn frozen_page(doc: &Document) -> (Node, crate::page::Page) {
    let id = doc.first_page();
    let root = crate::document::root_node(id, format!("{} 1", crate::page::PAGE_STEM));
    let page = crate::page::Page {
        id,
        ground: doc.own_ground(id),
        draft: false,
        flows: Vec::new(),
        play: Default::default(),
    };
    (root, page)
}

/// A published state holding nothing: the kit's page and no main — what a kit
/// that removed its last component publishes.
fn empty_published(doc: &Document) -> Published {
    let mut nodes = FxHashMap::default();
    let (root, page) = frozen_page(doc);
    nodes.insert(root.id, root);
    Published {
        doc: Document::from_parts(
            doc.schema_version(),
            nodes,
            vec![page],
            None,
            Vec::new(),
            FxHashMap::default(),
            Default::default(),
            Default::default(),
            Vec::new(),
            Vec::new(),
            Default::default(),
            Default::default(),
            None,
        ),
        groups: Vec::new(),
        name: doc.meta().name.clone(),
    }
}
