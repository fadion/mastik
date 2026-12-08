//! The variables rules: the table's own and every node's bindings, a
//! post-condition of every transaction.

use super::*;

/// Why the variables table or a binding was refused ([`check()`]).
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum VarRule {
    #[error("there are variables and no mode")]
    NoModes,
    #[error("mode {0:?} appears twice")]
    DuplicateMode(ModeId),
    #[error("{0:?} has no value in mode {1:?}")]
    MissingCell(VarId, ModeId),
    #[error("{0:?} has a value in mode {1:?}, which the document does not have")]
    StrayCell(VarId, ModeId),
    #[error("{0:?} holds a value of the wrong kind")]
    WrongKind(VarId),
    #[error("{0:?} aliases a variable that is not there or of another kind")]
    BadAlias(VarId),
    #[error("{0:?}'s aliases make a loop")]
    AliasLoop(VarId),
    #[error("the name {0:?} is used twice")]
    DuplicateName(String),
    #[error("{0:?} holds a number that is not finite")]
    NonFinite(VarId),
    #[error("node {0:?} is bound to a variable that is not there or of another kind")]
    BadBinding(NodeId),
    #[error("node {0:?} sets a mode that is not there, or is not a frame or a page")]
    BadMode(NodeId),
    #[error("node {0:?} binds corners it does not have")]
    BadCorners(NodeId),
    #[error("{0:?} names a kit whose modes the document does not hold, or a malformed kit id")]
    NoKit(VarId),
    #[error("kit {0:?}'s modes or mapping name a mode that is not there")]
    BadKitModes(String),
    #[error("node {0:?} is in the vault and bound to a variable of the document's own")]
    InVault(NodeId),
    #[error("the document has no collection")]
    NoCollection,
    #[error("collection {0:?} appears twice")]
    DuplicateCollection(CollectionId),
    #[error("two collections are named {0:?}")]
    DuplicateCollectionName(String),
    #[error("{0:?} is a boolean and has a scope")]
    BooleanScope(VarId),
    #[error("node {0:?} binds a variable outside its scope")]
    OutOfScope(NodeId),
    #[error("node {0:?} sets two modes of one collection")]
    TwoModes(NodeId),
    #[error("two collections are picked by width")]
    TwoByWidth,
    #[error("{0:?} is scoped to a flex direction or wrap and holds another word")]
    NotAWord(VarId),
    #[error("collection {0:?}'s widths are not one per mode, from 0 and ascending")]
    BadBreakpoints(CollectionId),
    #[error(
        "node {0:?} has a width query off a frame, over two collections, twice over one, or with a width that is not a finite one ≥ 0"
    )]
    BadQuery(NodeId),
}

/// Whether string `v`, when scoped to flex directions or wraps and nothing
/// else, holds only their words in every literal cell (an alias is judged at
/// its target). True for every other variable.
pub fn holds_its_words(v: &Variable) -> bool {
    let Some(scope) = v.scope.filter(|s| !s.is_empty()) else {
        return true;
    };
    if v.kind != VarKind::String || !scope.fields().all(Field::needs_scope) {
        return true;
    }
    v.cells.values().all(|c| match c {
        Cell::String(s) => scope.fields().any(|f| f.takes(s)),
        _ => true,
    })
}

/// Whether every value `var` can take, through its aliases, is a word `field`
/// takes ([`Field::takes`]) — what a flex direction or wrap stays bound to. A
/// string scoped wider than them may hold a label in some mode. True for any
/// other field.
pub fn names_one_everywhere(t: &Variables, var: VarId, field: Field) -> bool {
    !field.needs_scope()
        || t.every_value(var)
            .iter()
            .all(|v| v.as_str().is_some_and(|s| field.takes(s)))
}

/// The table's own rules, without the bindings.
///
/// A kit's variable (§15 D1064) has a cell in every mode **of its kit** and no
/// other, aliases only a kit's variable (its own kit's or another's), and is named uniquely among
/// its kit's; one of the document's own has a cell in every mode of **one** of
/// its collections and no other, and is named uniquely in it. A kit's modes and
/// the document's never share an id, and a mapping maps a mode of the document
/// onto a mode of its kit. The collections are at least one, their ids and
/// names each unique. Only a number, a colour or a string has a scope.
pub(crate) fn check_table(t: &Variables) -> Result<(), VarRule> {
    if t.collections.is_empty() {
        return Err(VarRule::NoCollection);
    }
    let mut ids = std::collections::BTreeSet::new();
    let mut cnames = std::collections::BTreeSet::new();
    for c in &t.collections {
        if !ids.insert(c.id) {
            return Err(VarRule::DuplicateCollection(c.id));
        }
        if !cnames.insert(c.name.as_str()) {
            return Err(VarRule::DuplicateCollectionName(c.name.clone()));
        }
        if let Some(b) = &c.breakpoints {
            let widths: Vec<Option<f64>> = c.modes.iter().map(|m| b.get(&m.id).copied()).collect();
            let whole = b.len() == c.modes.len()
                && widths.iter().all(|w| w.is_some_and(f64::is_finite))
                && widths.first().is_none_or(|w| *w == Some(0.0))
                && widths.windows(2).all(|p| p[0] < p[1]);
            if !whole {
                return Err(VarRule::BadBreakpoints(c.id));
            }
        }
    }
    if t.collections.iter().filter(|c| c.by_width()).count() > 1 {
        return Err(VarRule::TwoByWidth);
    }
    let mut seen = std::collections::BTreeSet::new();
    let every = t
        .modes()
        .map(|m| m.id)
        .chain(t.kits.values().flat_map(|k| k.modes.iter().map(|m| m.id)));
    for m in every {
        if !seen.insert(m) {
            return Err(VarRule::DuplicateMode(m));
        }
    }
    for (kit, km) in &t.kits {
        if !crate::meta::DocumentMeta::is_wellformed_id(kit)
            || km
                .map
                .iter()
                .any(|(from, to)| t.mode(*from).is_none() || km.mode(*to).is_none())
        {
            return Err(VarRule::BadKitModes(kit.clone()));
        }
    }
    let mut names = std::collections::BTreeSet::new();
    for v in t.vars.values() {
        if v.kind == VarKind::Boolean && v.scope.is_some() {
            return Err(VarRule::BooleanScope(v.id));
        }
        if !holds_its_words(v) {
            return Err(VarRule::NotAWord(v.id));
        }
        let collection = match v.kit() {
            None => Some(t.collection_of(v.id).ok_or(VarRule::NoModes)?.id),
            Some(_) => None,
        };
        if !names.insert((v.kit(), collection, t.kit_collection_of(v), v.name.as_str())) {
            return Err(VarRule::DuplicateName(v.name.clone()));
        }
        let columns: Vec<ModeId> = match v.kit() {
            None => t.columns(v),
            // A kit with no modes has no column to read: every read would
            // fall back to transparent or 0.
            Some(kit) => match t.kits.get(kit) {
                Some(km) if !km.modes.is_empty() => t.columns(v),
                _ => return Err(VarRule::NoKit(v.id)),
            },
        };
        for m in &columns {
            if !v.cells.contains_key(m) {
                return Err(VarRule::MissingCell(v.id, *m));
            }
        }
        for (mode, cell) in &v.cells {
            if !columns.contains(mode) {
                return Err(VarRule::StrayCell(v.id, *mode));
            }
            if !cell.is_finite() {
                return Err(VarRule::NonFinite(v.id));
            }
            match cell {
                Cell::Alias(target) | Cell::Not(target) => {
                    // A kit's variable aliases a kit's — its own, or one its
                    // kit held when it published (each step reads its own
                    // kit's column, `kit_mode`) — never the document's own,
                    // which its kit never had.
                    let kits_only =
                        v.kit().is_none() || t.get(*target).and_then(Variable::kit).is_some();
                    let boolean = !matches!(cell, Cell::Not(_)) || v.kind == VarKind::Boolean;
                    if t.kind_of(*target) != Some(v.kind) || !kits_only || !boolean {
                        return Err(VarRule::BadAlias(v.id));
                    }
                    if t.would_loop(v.id, *mode, *target) {
                        return Err(VarRule::AliasLoop(v.id));
                    }
                }
                c => {
                    if c.kind() != Some(v.kind) {
                        return Err(VarRule::WrongKind(v.id));
                    }
                }
            }
        }
    }
    Ok(())
}

/// The variables rules, over the table and every node's bindings — a
/// post-condition of every transaction (`Document::apply`) and of the loader.
///
/// Over the whole document for `component::check`'s reason: deleting a variable
/// breaks a binding on a node the delete never dirtied.
///
/// **A vault node binds only a kit's variables and sets only a kit's mode**
/// (§15 D1064), `crate::kit::check`'s `LinksOut` made for the table: a frozen
/// copy reading a variable of the document's own would change with every edit of
/// it, and be put back by the next update.
pub(crate) fn check<'a>(
    t: &Variables,
    nodes: impl IntoIterator<Item = &'a crate::Node>,
    in_vault: impl Fn(NodeId) -> bool,
) -> Result<(), VarRule> {
    check_table(t)?;
    let nodes: Vec<&crate::Node> = nodes.into_iter().collect();
    // A chart's parts draw its colours as fills and strokes alike; the scope is
    // judged on the description, whose colours are fills.
    let parts: rustc_hash::FxHashSet<NodeId> = nodes
        .iter()
        .filter_map(|n| n.chart())
        .flat_map(|c| c.parts.iter().map(|(_, id)| *id))
        .collect();
    // A stale chart's parts may still draw a variable the commit deleted: its
    // description was detached (`chart::rebind_ops`) and settle remakes them.
    let awaiting: rustc_hash::FxHashSet<NodeId> = nodes
        .iter()
        .filter_map(|n| n.chart())
        .filter(|c| c.generated.is_none())
        .flat_map(|c| c.parts.iter().map(|(_, id)| *id))
        .collect();
    for n in nodes {
        if in_vault(n.id) {
            let own = |v: VarId| t.get(v).is_some_and(|v| v.origin.is_none());
            let reads_own = crate::binding::bound_vars(n).any(own);
            if reads_own || n.modes.iter().any(|m| t.mode(*m).is_some()) {
                return Err(VarRule::InVault(n.id));
            }
        }
        let colour_ok = |b: &BrushSource| match b.var() {
            Some(v) => match t.kind_of(v) {
                Some(k) => k == VarKind::Color,
                None => awaiting.contains(&n.id),
            },
            None => true,
        };
        let fills = n.paint.fills.iter().all(|f| colour_ok(&f.brush));
        // And a stroke's width binds a number (§15 D1073).
        let strokes = n.paint.strokes.iter().all(|s| {
            colour_ok(&s.brush)
                && s.width_var
                    .is_none_or(|v| t.kind_of(v) == Some(VarKind::Number))
        });
        // And an effect's numbers bind numbers, each only where its kind has
        // the number (§15 D1074) — no binding on a layer blur's X.
        let effects = n.effects.iter().all(|e| {
            let numbers = e.numbers();
            (0..4).all(|k| match e.vars[k] {
                Some(v) => numbers[k].is_some() && t.kind_of(v) == Some(VarKind::Number),
                None => true,
            })
        });
        let chart = n.chart().is_none_or(|c| c.brushes().all(colour_ok));
        if !(fills && strokes && effects && chart) {
            return Err(VarRule::BadBinding(n.id));
        }
        if n.corner_vars.iter().any(Option::is_some) {
            if n.kind.corner_radii().is_none() {
                return Err(VarRule::BadCorners(n.id));
            }
            if n.corner_vars
                .iter()
                .flatten()
                .any(|v| t.kind_of(*v) != Some(VarKind::Number))
            {
                return Err(VarRule::BadBinding(n.id));
            }
        }
        if n.spacing_vars
            .iter()
            .flatten()
            .any(|v| t.kind_of(*v) != Some(VarKind::Number))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // A flex direction or wrap binds a string.
        if n.flow_vars()
            .iter()
            .flatten()
            .any(|v| t.kind_of(*v) != Some(VarKind::String))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // A width or a height binds a number, and only on a kind with a stored
        // size to stand in for (§15 D1061).
        if n.size_vars.iter().any(Option::is_some)
            && (n.kind.box_size().is_none()
                || n.size_vars
                    .iter()
                    .flatten()
                    .any(|v| t.kind_of(*v) != Some(VarKind::Number)))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // A size limit binds a number.
        if n.item
            .limit_vars
            .iter()
            .flatten()
            .any(|v| t.kind_of(*v) != Some(VarKind::Number))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        if n.visible_var
            .is_some_and(|v| t.kind_of(v) != Some(VarKind::Boolean))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // An opacity binds a number, on any layer (§15 D1072).
        if n.opacity_var
            .is_some_and(|v| t.kind_of(v) != Some(VarKind::Number))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // A content or a family binds a string, a type number a number, and
        // only on a text.
        if n.text_vars.iter().any(Option::is_some)
            && (!matches!(n.kind, crate::NodeKind::Text { .. })
                || n.text_vars
                    .iter()
                    .enumerate()
                    .any(|(k, v)| v.is_some_and(|v| t.kind_of(v) != Some(text_slot_kind(k)))))
        {
            return Err(VarRule::BadBinding(n.id));
        }
        // And every binding inside its variable's scope, the kinds being right.
        if !parts.contains(&n.id)
            && Field::ALL
                .into_iter()
                .any(|f| bound_in(n, f).any(|v| t.get(v).is_some_and(|v| !v.binds(f))))
        {
            return Err(VarRule::OutOfScope(n.id));
        }
        // A frame sets modes of the document's or a kit's; a page's root only
        // the document's own, since no kit's variables live on a page. One per
        // collection.
        let page = matches!(n.kind, crate::NodeKind::Root) && !in_vault(n.id);
        for (i, &m) in n.modes.iter().enumerate() {
            if !(matches!(n.kind, crate::NodeKind::Artboard { .. }) && t.has_mode(m)
                || page && t.mode(m).is_some())
            {
                return Err(VarRule::BadMode(n.id));
            }
            if n.modes[..i].iter().any(|x| same_collection(t, *x, m)) {
                return Err(VarRule::TwoModes(n.id));
            }
        }
        // Width queries only on a frame, each over one collection's modes, one
        // per collection, every width finite and not negative. A mode since
        // removed is passed over by the pick (`query_mode`), not refused: a kit
        // update may take a kit's mode away under a vendored main.
        if !n.queries.is_empty() {
            let frame = matches!(n.kind, crate::NodeKind::Artboard { .. });
            let mut owners: Vec<ModeOwner<'_>> = Vec::new();
            for q in &n.queries {
                let known: Vec<ModeOwner<'_>> = q.keys().filter_map(|m| t.owner_of(*m)).collect();
                let one = known.windows(2).all(|p| p[0] == p[1]);
                let widths = q.values().all(|w| w.is_finite() && *w >= 0.0);
                if !frame || !one || !widths || q.is_empty() {
                    return Err(VarRule::BadQuery(n.id));
                }
                if let Some(o) = known.first() {
                    if owners.contains(o) {
                        return Err(VarRule::BadQuery(n.id));
                    }
                    owners.push(*o);
                }
            }
        }
    }
    Ok(())
}
