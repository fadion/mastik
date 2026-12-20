//! Kits — the provenance of a component vendored from another document, and the
//! **vault** that holds it (§5.3e, §15 D1010, D1011, D1012).
//!
//! Using a component from kit L in document D copies L's published main into D,
//! and the copy lives in D's **vault**: a second root, parentless, of kind
//! [`NodeKind::Root`], beside the document's own ([`Document::vault`]). Every
//! node in it carries an [`Origin`] — which kit, which node of that kit's
//! published state, which version — and no node outside it carries one.
//!
//! ⚠️ **A root of its own, not a container on a page, and that is the whole of
//! §15 D1012.** D1011 (9) put the vendored mains in a hidden container *in* the
//! tree and named the cost — a closed list of tree readers that must each skip
//! it, none of which fails to compile when it forgets, so a reader that forgets
//! draws, exports or selects a hidden main. Beside the pages, every walk that
//! starts at a page ([`Document::pages`]) — the render, the resolve, the exports,
//! the layers panel, the dashboard cover, zoom-to-fit — skips the vault without
//! being told, and a reader that forgets fails *safe*. What D1011 (9) chose it for
//! holds unchanged: the component passes ask by id across the whole node map
//! (`crate::component`), so they see a vendored main as they see any other.
//!
//! The cost moved to a short list. In this crate: the loader's reachability
//! check walks from every root; [`check`] holds the vault's rules after every
//! transaction and on load; and `Resolved::update` drops a vault node a
//! transaction dirtied rather than resolving it, since nothing resolves the vault
//! in the first place (`Resolved::rebuild` walks from the root). Outside it: the
//! app's `Selection::retain_existing` and `MastikApp::select_main` keep a vault id
//! out of the selection, and `mastik-render`'s `RenderOverrides::absorb` refuses
//! the vault's two operations. One reader takes the whole node map on purpose and
//! so sees the vault: `swap::options`, whose list of mains a kit's belong in.

use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::node::{Node, NodeKind};
use crate::op::{Operation, Transaction};
use rustc_hash::{FxHashMap, FxHashSet};

mod publish;
mod update;
mod vendor;

pub use publish::*;
pub use update::*;
pub use vendor::*;

/// Where a vendored node came from (§5.3e): the kit's `meta.id`, the node in that
/// kit's published state, and the version it was published at.
///
/// **On every node of the vault and on nothing else** ([`check`]). Per node rather
/// than once per main, so any node answers the question by itself — an update
/// matches nodes by `(kit, node)` across a re-publish, and a node of a main the
/// kit vendored from a third kit names that third kit, not the one it arrived
/// through.
///
/// `node` is an id **in the kit's document**, never one in this document: each
/// vendored node is minted its own id here (§5.2), because two documents
/// vendoring one kit would otherwise hold the same ids and collide when one is
/// pasted into the other (§15 D1010).
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub struct Origin {
    /// The kit's `meta.id` — 32 lowercase hex characters
    /// ([`crate::DocumentMeta::is_wellformed_id`]).
    pub kit: String,
    /// The node this one was copied from, in the kit's published state.
    pub node: NodeId,
    /// The kit's version this copy was published at.
    pub version: u32,
    /// The kit's name when this copy was vendored — **on a vault main's top
    /// node only**, `None` below it (§15 D1014). What the picker calls a kit the
    /// library can no longer find: the id alone names nothing a person
    /// recognises, and the kit is exactly what is missing. A label, so not part
    /// of [`Self::key`].
    pub name: Option<String>,
}

impl Origin {
    /// The identity an update matches on: which kit, which node there. The
    /// version is not part of it — a newer publish of the same node is the same
    /// node, which is the whole of an update.
    pub fn key(&self) -> (&str, NodeId) {
        (&self.kit, self.node)
    }

    /// [`Self::key`], owned: what a map of held copies is keyed on, so every
    /// matcher builds the identity in this one place.
    pub fn owned_key(&self) -> (String, NodeId) {
        let (kit, node) = self.key();
        (kit.to_string(), node)
    }
}

/// Which vault rule a document broke. Carried by `OpError::Vault` and turned into
/// the loader's message, so both doors say the same thing — `LinkRule`'s pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VaultRule {
    /// The vault is missing, is not of kind `Root`, has a parent, or is the
    /// document's own root.
    Shape,
    /// A node outside the vault carries an origin.
    OutsideVault,
    /// A node inside the vault carries no origin.
    NoOrigin,
    /// A child of the vault that is neither a main nor a component set.
    NotAMain,
    /// An origin whose kit is not a well-formed document id.
    KitId,
    /// The vault was opened twice, or closed while it held something or was not
    /// open.
    State,
    /// A node inside the vault links, swaps or binds to a node outside it (§15
    /// D1036 (1)).
    LinksOut,
    /// Two vault mains or sets carry one [`Origin::key`]: an instance placed by
    /// origin would link to whichever the lookup met last, and an update syncs
    /// only one of them.
    DuplicateOrigin,
}

impl std::fmt::Display for VaultRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Shape => "is not a parentless Root beside the document's pages",
            Self::OutsideVault => "carries a kit origin outside the vault",
            Self::NoOrigin => "is in the vault without a kit origin",
            Self::NotAMain => "is in the vault and is neither a main nor a component set",
            Self::KitId => "names a kit whose id is malformed",
            Self::State => "opens a vault that is open, or closes one that is not empty",
            Self::LinksOut => "is in the vault and refers to a node outside it",
            Self::DuplicateOrigin => "carries the kit origin another vault main carries",
        })
    }
}

/// The vault's rules (§15 D1012), over the whole node map — run after the last op
/// of every transaction and on load, beside `crate::component::check`:
///
/// - the vault, when there is one, is a parentless `Root` (that it is not also a
///   page is the page table's rule, held by the loader and `OpenVault`);
/// - every node under it carries an [`Origin`] whose kit is a well-formed id, and
///   no other node carries one;
/// - each of its children is a main or a component set — what a kit publishes;
/// - no two of its mains or sets carry one [`Origin::key`], so an instance
///   placed by origin and an update's sync each have one main to land on. A
///   layer may: a main held back from an update keeps a layer the kit moved
///   out of it, beside the fresh copy its new parent gets;
/// - **nothing in it links, swaps or binds to a node outside it** (§15 D1036
///   (1)): a frozen copy that pointed at a live node of the document was written
///   by every edit of that node, and reverted by the next update. A reference to
///   a node the document lacks is `crate::component::check`'s to refuse.
///
/// **No rule says a vendored main is read-only**, because nothing here can tell an
/// edit from an update: both are transactions writing its fields. Read-only is
/// the app's — a vault node is never resolved, so it is never drawn, picked or
/// selected, and no edit reaches it except the ones a kit verb builds.
pub fn check(
    nodes: &FxHashMap<NodeId, Node>,
    vault: Option<NodeId>,
) -> Result<(), (NodeId, VaultRule)> {
    let Some(v) = vault else {
        return match nodes.values().find(|n| n.origin.is_some()) {
            Some(n) => Err((n.id, VaultRule::OutsideVault)),
            None => Ok(()),
        };
    };
    let Some(vn) = nodes.get(&v) else {
        return Err((v, VaultRule::Shape));
    };
    if vn.parent.is_some() || !matches!(vn.kind, NodeKind::Root) {
        return Err((v, VaultRule::Shape));
    }
    if vn.origin.is_some() {
        return Err((v, VaultRule::OutsideVault));
    }
    let mut inside: FxHashSet<NodeId> = FxHashSet::default();
    let mut keys: FxHashSet<(&str, NodeId)> = FxHashSet::default();
    let mut stack: Vec<NodeId> = vn.children.clone();
    for c in &vn.children {
        let Some(child) = nodes.get(c) else {
            continue;
        };
        if !child.component && child.set.is_none() {
            return Err((*c, VaultRule::NotAMain));
        }
    }
    while let Some(id) = stack.pop() {
        if !inside.insert(id) {
            continue;
        }
        let Some(n) = nodes.get(&id) else {
            continue;
        };
        match &n.origin {
            None => return Err((id, VaultRule::NoOrigin)),
            Some(o) if !crate::meta::DocumentMeta::is_wellformed_id(&o.kit) => {
                return Err((id, VaultRule::KitId));
            }
            Some(o) if (n.component || n.set.is_some()) && !keys.insert(o.key()) => {
                return Err((id, VaultRule::DuplicateOrigin));
            }
            Some(_) => {}
        }
        stack.extend(n.children.iter().copied());
    }
    if let Some(n) = nodes
        .values()
        .find(|n| n.origin.is_some() && !inside.contains(&n.id))
    {
        return Err((n.id, VaultRule::OutsideVault));
    }
    for id in &inside {
        let n = &nodes[id];
        let bound = n.props.iter().flat_map(|p| p.value.bound.iter());
        if n.link
            .iter()
            .chain(&n.swap)
            .chain(bound)
            .any(|r| nodes.contains_key(r) && !inside.contains(r))
        {
            return Err((*id, VaultRule::LinksOut));
        }
    }
    Ok(())
}

/// Merges vault mains that carry one [`Origin::key`] into one, on load: builds
/// whose vendor copied a held main again inside its new set saved such files,
/// which [`check`] refuses. The shallowest copy (then the lower id) stays; every
/// link, swap, bound and preferred reference to a layer of another copy moves to
/// the kept copy's layer of the same origin, and the other copies are removed.
pub(crate) fn merge_duplicate_mains(nodes: &mut FxHashMap<NodeId, Node>, vault: Option<NodeId>) {
    let Some(v) = vault else { return };
    let mut groups = duplicate_mains(nodes, v);
    if groups.is_empty() {
        return;
    }
    // One walk, one removal and one relink, whatever the file holds: a forged
    // file with thousands of copies must not cost a pass per copy.
    // Shallowest keeper first, so a copy dropped whole takes the copies nested
    // in it along, and a later group keeps only what is still there.
    groups.sort_unstable_by_key(|g| g[0]);
    let under = |top: NodeId| {
        let mut out = Vec::new();
        let mut stack = vec![top];
        while let Some(id) = stack.pop() {
            if let Some(n) = nodes.get(&id) {
                out.push(id);
                stack.extend(n.children.iter().copied());
            }
        }
        out
    };
    let key_of = |id: &NodeId| nodes[id].origin.as_ref().map(Origin::owned_key);
    let mut gone: FxHashSet<NodeId> = FxHashSet::default();
    let mut map: FxHashMap<NodeId, NodeId> = FxHashMap::default();
    for group in &groups {
        let mut live = group
            .iter()
            .map(|(_, id)| *id)
            .filter(|id| !gone.contains(id));
        let Some(keep) = live.next() else { continue };
        let drops: Vec<NodeId> = live.collect();
        if drops.is_empty() {
            continue;
        }
        let mut onto: FxHashMap<(String, NodeId), NodeId> = FxHashMap::default();
        for id in under(keep).iter().rev() {
            if let Some(k) = key_of(id) {
                onto.insert(k, *id);
            }
        }
        for drop in drops {
            for id in under(drop) {
                if gone.insert(id)
                    && let Some(to) = key_of(&id).and_then(|k| onto.get(&k))
                {
                    map.insert(id, *to);
                }
            }
        }
    }
    // A target inside a copy a later group dropped moves on to that copy's keeper.
    let map: FxHashMap<NodeId, NodeId> = map
        .iter()
        .map(|(from, to)| {
            let mut to = *to;
            let mut steps = 0;
            while let Some(next) = map.get(&to)
                && steps < map.len()
            {
                to = *next;
                steps += 1;
            }
            (*from, to)
        })
        .collect();
    for id in &gone {
        nodes.remove(id);
    }
    for n in nodes.values_mut() {
        n.children.retain(|c| !gone.contains(c));
    }
    let mut all: Vec<Node> = nodes.drain().map(|(_, n)| n).collect();
    vendor::relink(&mut all, &map);
    nodes.extend(all.into_iter().map(|n| (n.id, n)));
}

/// The vault mains and sets that share an origin key, one group per key held
/// more than once, each sorted shallowest (then lowest id) first.
fn duplicate_mains(nodes: &FxHashMap<NodeId, Node>, vault: NodeId) -> Vec<Vec<(usize, NodeId)>> {
    let mut by_key: FxHashMap<(&str, NodeId), Vec<(usize, NodeId)>> = FxHashMap::default();
    let mut seen: FxHashSet<NodeId> = FxHashSet::default();
    let mut stack: Vec<(NodeId, usize)> = vec![(vault, 0)];
    while let Some((id, depth)) = stack.pop() {
        let Some(n) = nodes.get(&id) else { continue };
        if !seen.insert(id) {
            continue;
        }
        if let Some(o) = &n.origin
            && (n.component || n.set.is_some())
        {
            by_key.entry(o.key()).or_default().push((depth, id));
        }
        stack.extend(n.children.iter().map(|c| (*c, depth + 1)));
    }
    by_key
        .into_values()
        .filter(|g| g.len() > 1)
        .map(|mut g| {
            g.sort_unstable();
            g
        })
        .collect()
}

/// Why a kit insert could not be built.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum KitError {
    /// The kit id is not a well-formed document id.
    KitId,
    /// The node named is not a published main or a variant of a published set.
    NotPublished(NodeId),
    /// The published state refers to a node it does not hold.
    Incomplete(NodeId),
    /// The document holds this node's main at an older version that lacks it —
    /// a variant or a layer a later publish added. Accepting the kit's update
    /// comes first.
    NeedsUpdate(NodeId),
    /// The kit's components use a main of **this** document — the kit being
    /// built on is built on it (§15 D1036 (2)): an icons kit whose components
    /// kit nests its icons, used back in the icons kit. A frozen copy would link
    /// to the live main, which the vault may not (`VaultRule::LinksOut`), so the
    /// insert, the update or the paste is refused, naming the main here.
    Circular(NodeId),
    /// The document holds this kit's variables at **other modes** than the
    /// publish read (§15 D1064) — a mode the kit added or removed since: the
    /// variables held have no cell in a mode they lack, so accepting the kit's
    /// update comes first, as [`Self::NeedsUpdate`] says for a main. Also when
    /// the publish brings a variable or style under a name a held one of the
    /// kit's already has — the held version is behind it the same way.
    Modes(String),
}

/// The vault top `id` sits under, itself included: a vendored main as the
/// vault holds it. `None` outside the vault, and for the vault itself.
pub fn vault_top(doc: &Document, id: NodeId) -> Option<NodeId> {
    let vault = doc.vault()?;
    let mut below = None;
    for at in doc.self_and_ancestors(id) {
        if at == vault {
            return below;
        }
        below = Some(at);
    }
    None
}

/// The first layer in `doc`'s kit vault that `tx` would change, or would put a
/// layer under: its subjects, and the parents its creates, inserts and moves
/// name. Reading a vendored main, as an instance does, is not a change to it.
pub fn vault_touched(doc: &Document, tx: &Transaction) -> Option<NodeId> {
    doc.vault()?;
    let parents = tx.0.iter().filter_map(|op| match op {
        Operation::CreateNode { parent, .. } | Operation::InsertSubtree { parent, .. } => {
            Some(*parent)
        }
        Operation::Reparent { new_parent, .. } => Some(*new_parent),
        _ => None,
    });
    // A guide op names only its guide: its owner frame is what it writes.
    tx.subjects()
        .into_iter()
        .chain(parents)
        .chain(tx.guide_owners(doc))
        .find(|id| doc.in_vault(*id))
}

/// Refuse, in words, a transaction that changes a kit's vendored component:
/// the person can never select one, and an edit there would change every
/// instance until the kit's next update undid it. An agent's verbs and a
/// script's writes ask this; a kit update and *Make local* write the vault by
/// ops of their own.
pub fn refuse_vault(doc: &Document, tx: &Transaction) -> Result<(), String> {
    match vault_touched(doc, tx) {
        Some(id) => Err(vault_words(id)),
        None => Ok(()),
    }
}

/// [`refuse_vault`] for a door that names its target before it has a
/// transaction: a placement's parent, say.
pub fn refuse_in_vault(doc: &Document, id: NodeId) -> Result<(), String> {
    match doc.in_vault(id) {
        true => Err(vault_words(id)),
        false => Ok(()),
    }
}

fn vault_words(id: NodeId) -> String {
    format!(
        "`{}` is a kit's component, which changes only when the kit does: edit it in the \
         kit's own document and publish, or `make_local` the instance first",
        id.to_wire()
    )
}

/// The main `id` sits in, or `id` itself when it is one — what a
/// [`KitError::Circular`] names.
fn main_holding(doc: &Document, id: NodeId) -> NodeId {
    crate::component::main_at_or_above(doc, id).unwrap_or(id)
}
