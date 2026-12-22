//! Prototype model helpers the cards and the canvas share: the action kinds, the
//! keyed action lists and where a new action goes, backdrops, screens and their
//! frames, mode collections, and a new action's first value and refusal.

use super::*;

/// Where in a reaction a new action goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Place {
    /// The reaction's own list.
    Top,
    /// A conditional's branch, by index.
    Branch(ItemId, usize),
    /// A conditional's *else*.
    Otherwise(ItemId),
}

/// The kinds of action the add menu offers, in its groups' order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ActionKind {
    Navigate,
    Back,
    ScrollTo,
    OpenUrl,
    OpenOverlay,
    SwapOverlay,
    CloseOverlay,
    ChangeState,
    SetVariable,
    SetMode,
    Conditional,
    RunScript,
    AddRow,
    EditRow,
    DeleteRow,
}

impl ActionKind {
    /// The add menu's groups: where the player is, what floats over it, the
    /// state of the copy it plays, and the copy's tables.
    pub(super) const GROUPS: [(&'static str, &'static [ActionKind]); 4] = [
        (
            "Go",
            &[
                ActionKind::Navigate,
                ActionKind::Back,
                ActionKind::ScrollTo,
                ActionKind::OpenUrl,
            ],
        ),
        (
            "Overlay",
            &[
                ActionKind::OpenOverlay,
                ActionKind::SwapOverlay,
                ActionKind::CloseOverlay,
            ],
        ),
        (
            "State",
            &[
                ActionKind::ChangeState,
                ActionKind::SetVariable,
                ActionKind::SetMode,
                ActionKind::Conditional,
                ActionKind::RunScript,
            ],
        ),
        (
            "Table",
            &[
                ActionKind::AddRow,
                ActionKind::EditRow,
                ActionKind::DeleteRow,
            ],
        ),
    ];

    pub(super) fn of(a: &Action) -> Self {
        match a {
            Action::Navigate { .. } => Self::Navigate,
            Action::Back => Self::Back,
            Action::OpenOverlay { .. } => Self::OpenOverlay,
            Action::CloseOverlay { .. } => Self::CloseOverlay,
            Action::SwapOverlay { .. } => Self::SwapOverlay,
            Action::ScrollTo { .. } => Self::ScrollTo,
            Action::ChangeState { .. } => Self::ChangeState,
            Action::SetVariable { .. } => Self::SetVariable,
            Action::SetMode { .. } => Self::SetMode,
            Action::Conditional { .. } => Self::Conditional,
            Action::OpenUrl { .. } => Self::OpenUrl,
            Action::RunScript { .. } => Self::RunScript,
            Action::AddRow { .. } => Self::AddRow,
            Action::EditRow { .. } => Self::EditRow,
            Action::DeleteRow { .. } => Self::DeleteRow,
        }
    }

    /// The menu's and the popover head's words.
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Navigate => "Navigate to",
            Self::Back => "Back",
            Self::ScrollTo => "Scroll to",
            Self::OpenUrl => "Open link",
            Self::OpenOverlay => "Open overlay",
            Self::SwapOverlay => "Swap overlay",
            Self::CloseOverlay => "Close overlay",
            Self::ChangeState => "Change to",
            Self::SetVariable => "Set variable",
            Self::SetMode => "Set mode",
            Self::Conditional => "Conditional",
            Self::RunScript => "Run script",
            Self::AddRow => "Add row",
            Self::EditRow => "Edit row",
            Self::DeleteRow => "Delete row",
        }
    }

    pub(crate) fn glyph(self) -> &'static str {
        match self {
            Self::Navigate => icon::ARROW_RIGHT,
            Self::Back => icon::ARROW_LEFT,
            Self::ScrollTo => icon::ARROW_LINE_DOWN,
            Self::OpenUrl => icon::ARROW_SQUARE_OUT,
            Self::OpenOverlay => icon::OVERLAY_OPEN,
            Self::SwapOverlay => icon::OVERLAY_SWAP,
            Self::CloseOverlay => icon::OVERLAY_CLOSE,
            Self::ChangeState => icon::CHANGE_STATE,
            Self::SetVariable => icon::BRACKETS_CURLY,
            Self::SetMode => icon::MODE,
            Self::Conditional => icon::CONDITIONAL,
            Self::RunScript => icon::FILE_CODE,
            Self::AddRow => icon::ROWS_PLUS_BOTTOM,
            Self::EditRow => icon::ROWS_PENCIL,
            Self::DeleteRow => icon::TRASH,
        }
    }
}

/// Whether a reaction on `holder` fires in a row of a list over `table`: the
/// holder sits in one, or sits in a main one of whose instances does — what
/// *This row* needs.
pub(crate) fn in_list_over(doc: &Document, holder: NodeId, table: DataSetId) -> bool {
    use mastik_core::list;
    let in_row = |id: NodeId| {
        doc.self_and_ancestors(id)
            .filter_map(|a| doc.get(a))
            .any(|n| {
                list::row_of(doc, n.id()).is_some_and(|(l, _)| {
                    doc.get(l)
                        .and_then(|l| l.list())
                        .is_some_and(|l| l.data == table)
                })
            })
    };
    if in_row(holder) {
        return true;
    }
    doc.self_and_ancestors(holder)
        .filter_map(|a| doc.get(a))
        .find(|n| n.component())
        .is_some_and(|n| {
            mastik_core::component::instances_of(doc, n.id())
                .into_iter()
                .any(in_row)
        })
}

/// Whether `frame` scrolls sideways only, so a scroll trigger on it reads
/// right and left rather than down and up.
pub(super) fn sideways(doc: &Document, frame: NodeId) -> bool {
    doc.get(frame)
        .is_some_and(|n| n.play().scroll == ScrollAxis::Horizontal)
}

/// The scrolling frames a scroll trigger on `id` can watch: those at or above
/// it, nearest first, then the rest of its screen's.
pub(super) fn scrolling_frames(doc: &Document, id: NodeId) -> Vec<NodeId> {
    let scrolls = |x: NodeId| {
        doc.get(x).is_some_and(|n| {
            matches!(n.kind(), NodeKind::Artboard { .. }) && n.play().scroll != ScrollAxis::None
        })
    };
    let mut out: Vec<NodeId> = doc.self_and_ancestors(id).filter(|x| scrolls(*x)).collect();
    if let Some(screen) = screen_of(doc, id) {
        for x in pickable_under(doc, screen) {
            if scrolls(x) && !out.contains(&x) {
                out.push(x);
            }
        }
    }
    out
}

/// The transition an action takes when it moves the screen.
pub(super) fn transition_of(a: &Action) -> Option<Transition> {
    match a {
        Action::Navigate { transition, .. }
        | Action::OpenOverlay { transition, .. }
        | Action::CloseOverlay { transition }
        | Action::SwapOverlay { transition, .. }
        | Action::ScrollTo { transition, .. }
        | Action::ChangeState { transition, .. } => Some(*transition),
        _ => None,
    }
}

pub(super) fn with_transition(a: &Action, t: Transition) -> Action {
    let mut a = a.clone();
    match &mut a {
        Action::Navigate { transition, .. }
        | Action::OpenOverlay { transition, .. }
        | Action::CloseOverlay { transition }
        | Action::SwapOverlay { transition, .. }
        | Action::ScrollTo { transition, .. }
        | Action::ChangeState { transition, .. } => *transition = t,
        _ => {}
    }
    a
}

// --- the action list, by id ---------------------------------------------------

/// The action `id` in `list`, nested ones included.
pub(crate) fn find(list: &[Keyed<Action>], id: ItemId) -> Option<&Keyed<Action>> {
    list.iter().find_map(|k| {
        if k.id == id {
            return Some(k);
        }
        k.value
            .nested()
            .find_map(|n| find(std::slice::from_ref(n), id))
    })
}

/// [`find`], to change it.
pub(crate) fn find_mut(list: &mut [Keyed<Action>], id: ItemId) -> Option<&mut Keyed<Action>> {
    for k in list.iter_mut() {
        if k.id == id {
            return Some(k);
        }
        for l in nested_lists_mut(&mut k.value) {
            if let Some(hit) = find_mut(l, id) {
                return Some(hit);
            }
        }
    }
    None
}

/// The shade overlay action `action` on `node` draws behind its frame, while
/// it darkens.
pub(crate) fn backdrop_of(
    doc: &mastik_core::Document,
    node: NodeId,
    action: ItemId,
) -> Option<mastik_core::peniko::Color> {
    let n = doc.get(node)?;
    let k = n
        .reactions()
        .iter()
        .find_map(|r| find(&r.value.actions, action))?;
    match &k.value {
        Action::OpenOverlay { settings, .. } | Action::SwapOverlay { settings, .. } => {
            settings.backdrop
        }
        _ => None,
    }
}

/// `node`'s reactions rewritten with overlay action `action`'s shade at `c`;
/// `None` when the action is gone or does not darken.
pub(crate) fn backdrop_tx(
    doc: &mastik_core::Document,
    node: NodeId,
    action: ItemId,
    c: mastik_core::peniko::Color,
) -> Option<Transaction> {
    let mut reactions = doc.get(node)?.reactions().to_vec();
    let k = reactions
        .iter_mut()
        .find_map(|r| find_mut(&mut r.value.actions, action))?;
    match &mut k.value {
        Action::OpenOverlay { settings, .. } | Action::SwapOverlay { settings, .. }
            if settings.backdrop.is_some() =>
        {
            settings.backdrop = Some(c);
        }
        _ => return None,
    }
    Some(Transaction(vec![Operation::SetReactions {
        id: node,
        reactions,
    }]))
}

/// The overlay shade `tx` gives one action, against the saved document: what
/// a picker drag on a [`PaintSlot::Backdrop`] holds, since `SetReactions`
/// draws nothing to preview.
///
/// [`PaintSlot::Backdrop`]: super::paint::PaintSlot::Backdrop
pub(crate) fn backdrop_held(
    doc: &mastik_core::Document,
    tx: &Transaction,
) -> Option<(NodeId, ItemId, mastik_core::peniko::Color)> {
    fn walk<'a>(
        list: impl IntoIterator<Item = &'a Keyed<Action>>,
        out: &mut Vec<(ItemId, mastik_core::peniko::Color)>,
    ) {
        for k in list {
            if let Action::OpenOverlay { settings, .. } | Action::SwapOverlay { settings, .. } =
                &k.value
                && let Some(c) = settings.backdrop
            {
                out.push((k.id, c));
            }
            walk(k.value.nested(), out);
        }
    }
    tx.0.iter().find_map(|op| {
        let Operation::SetReactions { id, reactions } = op else {
            return None;
        };
        let mut shades = Vec::new();
        for r in reactions {
            walk(&r.value.actions, &mut shades);
        }
        shades
            .into_iter()
            .find(|(a, c)| backdrop_of(doc, *id, *a).is_some_and(|was| was != *c))
            .map(|(a, c)| (*id, a, c))
    })
}

/// The list `place` names in a reaction's `actions`.
pub(crate) fn list_at(
    actions: &mut Vec<Keyed<Action>>,
    place: Place,
) -> Option<&mut Vec<Keyed<Action>>> {
    let (cond, branch) = match place {
        Place::Top => return Some(actions),
        Place::Branch(c, i) => (c, Some(i)),
        Place::Otherwise(c) => (c, None),
    };
    match &mut find_mut(actions, cond)?.value {
        Action::Conditional {
            branches,
            otherwise,
        } => match branch {
            Some(i) => branches.get_mut(i).map(|b| &mut b.actions),
            None => Some(otherwise),
        },
        _ => None,
    }
}

/// Take the action `id` out of whichever list holds it; whether it was there.
pub(crate) fn remove(list: &mut Vec<Keyed<Action>>, id: ItemId) -> bool {
    if let Some(i) = list.iter().position(|k| k.id == id) {
        list.remove(i);
        return true;
    }
    list.iter_mut()
        .any(|k| nested_lists_mut(&mut k.value).any(|l| remove(l, id)))
}

/// Move the action `id` to `to` within its own list, `to` counted among the
/// list without it; whether it moved.
pub(crate) fn move_to(list: &mut Vec<Keyed<Action>>, id: ItemId, to: usize) -> bool {
    if let Some(i) = list.iter().position(|k| k.id == id) {
        let k = list.remove(i);
        let to = to.min(list.len());
        list.insert(to, k);
        return i != to;
    }
    list.iter_mut()
        .any(|k| nested_lists_mut(&mut k.value).any(|l| move_to(l, id, to)))
}

/// Whether `url` is an address *Open link* takes: `http` or `https`.
pub(crate) fn is_link(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    (u.starts_with("https://") && u.len() > 8) || (u.starts_with("http://") && u.len() > 7)
}

// --- the document, as prototype mode reads it ------------------------------------

/// The top-level frames of every page, page by page: what *Navigate to* and the
/// overlay actions go to. Never an icon's frame, which is a layer.
pub(crate) fn screens(doc: &Document) -> Vec<(NodeId, Vec<NodeId>)> {
    doc.pages()
        .iter()
        .map(|p| {
            let frames = doc
                .get(p.id)
                .map(|root| {
                    root.children()
                        .iter()
                        .copied()
                        .filter(|c| mastik_core::query::is_page_frame(doc, *c))
                        .collect()
                })
                .unwrap_or_default();
            (p.id, frames)
        })
        .collect()
}

pub(crate) fn is_frame(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
}

/// The frames a flow on `page` can start on, in page order with the mains
/// last: a main is a component, not a screen, so `+` never starts on one while
/// a screen is there.
pub(super) fn flow_starts(doc: &Document, page: NodeId) -> Vec<NodeId> {
    let mut frames: Vec<NodeId> = doc
        .get(page)
        .map(|r| {
            r.children()
                .iter()
                .copied()
                .filter(|c| mastik_core::query::is_page_frame(doc, *c))
                .collect()
        })
        .unwrap_or_default();
    frames.sort_by_key(|f| doc.get(*f).is_some_and(|n| n.component()));
    frames
}

/// The top-level frame `id` is in (itself, for one), or `None` on open canvas.
pub(crate) fn screen_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut at = id;
    loop {
        let parent = doc.get(at)?.parent()?;
        if doc.page(parent).is_some() {
            return is_frame(doc, at).then_some(at);
        }
        at = parent;
    }
}

/// Every layer under `root`, depth first, `root` left out.
pub(super) fn descendants(doc: &Document, root: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = doc
        .get(root)
        .map(|n| n.children().iter().rev().copied().collect())
        .unwrap_or_default();
    while let Some(id) = stack.pop() {
        out.push(id);
        if let Some(n) = doc.get(id) {
            stack.extend(n.children().iter().rev().copied());
        }
    }
    out
}

/// [`descendants`] a picker offers as a target: a list's copies left out,
/// since every regeneration remakes them under new ids and a picked copy would
/// turn into *Missing layer*; the template's layers stay.
pub(super) fn pickable_under(doc: &Document, root: NodeId) -> Vec<NodeId> {
    descendants(doc, root)
        .into_iter()
        .filter(|x| mastik_core::list::copy_owner(doc, *x).is_none())
        .collect()
}

/// The collections *Set mode* and a flow's starting modes can switch: the
/// document's with two modes or more, then each kit's.
pub(super) fn switchable_collections(doc: &Document) -> Vec<Switchable<'_>> {
    doc.variables().switchable()
}

/// A mode's collection and its own name, `None` for a mode not there.
pub(super) fn mode_words(doc: &Document, mode: ModeId) -> Option<(String, String)> {
    let t = doc.variables();
    if let Some(c) = t.collection_of_mode(mode) {
        let m = c.modes.iter().find(|m| m.id == mode)?;
        return Some((c.name.clone(), m.name.clone()));
    }
    let s = t
        .switchable()
        .into_iter()
        .find(|s| s.modes.iter().any(|(m, _)| *m == mode))?;
    let name = s.modes.iter().find(|(m, _)| *m == mode)?.1.to_owned();
    Some((s.name, name))
}

/// The transition a new link on `page` takes: the page's own default.
pub(crate) fn page_transition(doc: &Document, page: Option<NodeId>) -> Transition {
    page.and_then(|p| doc.page(p))
        .map_or_else(Transition::default, |p| p.play.transition)
}

/// A new branch's condition: the first boolean variable, which reads as a
/// question still to be set, or `true` in a document with none.
pub(super) fn first_condition(doc: &Document) -> Expr {
    doc.variables()
        .iter()
        .find(|v| v.kind == VarKind::Boolean)
        .map_or_else(|| Expr("true".into()), |v| keeps(v.id))
}

/// *First row where…*'s first test: the first column's cell against empty
/// text, which reads as a question still to be set; `true` with no column.
pub(super) fn first_row_test(columns: &[(mastik_core::chart::ColumnId, String)]) -> Expr {
    match columns.first() {
        Some((c, _)) => Expr(format!("{{{}}} == ''", Ref::Row(*c).wire())),
        None => Expr("true".into()),
    }
}

/// A new action of `kind` for a reaction on `holder`, its target the likeliest
/// one: another screen, the holder's own instance, the first variable or script.
/// `None` where the document has nothing it could name.
pub(crate) fn new_action(doc: &Document, holder: NodeId, kind: ActionKind) -> Option<Action> {
    let transition = page_transition(doc, doc.page_of(holder));
    let own = screen_of(doc, holder);
    // The frames in the order a new target is sought: the holder's own page
    // first, from the screen after its own round to the one before it, then
    // the other pages', so a new link draws as a connector, not a stub.
    let other_screen = || {
        let page = doc.page_of(holder);
        let groups = screens(doc);
        let here: Vec<NodeId> = groups
            .iter()
            .filter(|(p, _)| Some(*p) == page)
            .flat_map(|(_, f)| f.iter().copied())
            .collect();
        let mut all: Vec<NodeId> = match own.and_then(|s| here.iter().position(|f| *f == s)) {
            Some(i) => here[i + 1..].iter().chain(&here[..i]).copied().collect(),
            None => here,
        };
        all.extend(
            groups
                .iter()
                .filter(|(p, _)| Some(*p) != page)
                .flat_map(|(_, f)| f.iter().copied()),
        );
        // A main is a component, not a screen, so it is picked last.
        let main = |f: &NodeId| doc.get(*f).is_some_and(|n| n.component());
        all.iter()
            .copied()
            .find(|f| Some(*f) != own && !main(f))
            .or_else(|| all.iter().copied().find(|f| Some(*f) != own))
            .or(own)
    };
    Some(match kind {
        ActionKind::Navigate => Action::Navigate {
            to: other_screen()?,
            transition,
            keep_scroll: false,
        },
        ActionKind::Back => Action::Back,
        // The first layer in the nearest frame that scrolls: one that can move.
        ActionKind::ScrollTo => Action::ScrollTo {
            layer: scrolling_frames(doc, holder)
                .into_iter()
                .find_map(|f| doc.get(f)?.children().first().copied())?,
            transition,
        },
        ActionKind::OpenUrl => Action::OpenUrl {
            url: "https://".into(),
        },
        ActionKind::OpenOverlay => Action::OpenOverlay {
            overlay: other_screen()?,
            settings: OverlaySettings::default(),
            transition,
        },
        ActionKind::SwapOverlay => Action::SwapOverlay {
            overlay: other_screen()?,
            settings: OverlaySettings::default(),
            transition,
        },
        ActionKind::CloseOverlay => Action::CloseOverlay { transition },
        ActionKind::ChangeState => {
            let instance = state_instance(doc, holder)?;
            let main = mastik_core::component::main_of(doc, instance)?;
            let to = states_of(doc, instance)
                .into_iter()
                .find(|v| *v != main)
                .unwrap_or(main);
            Action::ChangeState {
                instance,
                to,
                transition,
            }
        }
        ActionKind::SetVariable => {
            let v = doc.variables().iter().next()?;
            let change = match v.kind {
                VarKind::Boolean => VarChange::Toggle,
                VarKind::Number => VarChange::Increment { by: 1.0 },
                VarKind::String | VarKind::Color => VarChange::Set { to: keeps(v.id) },
            };
            Action::SetVariable { var: v.id, change }
        }
        ActionKind::SetMode => {
            // The first such collection, at the mode it does not read now.
            let c = switchable_collections(doc).into_iter().next()?;
            let now = own.and_then(|s| doc.mode_of_at(s, c.owner));
            let mode = c.modes.iter().find(|m| Some(m.0) != now)?.0;
            Action::SetMode {
                mode,
                scope: ModeScope::Everywhere,
            }
        }
        ActionKind::Conditional => Action::Conditional {
            branches: vec![Branch {
                when: first_condition(doc),
                actions: Vec::new(),
            }],
            otherwise: Vec::new(),
        },
        ActionKind::RunScript => Action::RunScript {
            script: doc.scripts().first()?.id,
        },
        // The table of the list the holder is in, else the first; the row the
        // holder's list row is, where it is in one.
        ActionKind::AddRow | ActionKind::EditRow | ActionKind::DeleteRow => {
            let sets = doc.data_sets();
            let table = sets
                .iter()
                .find(|d| in_list_over(doc, holder, d.id))
                .or_else(|| sets.first())?
                .id;
            let row = match in_list_over(doc, holder, table) {
                true => WhichRow::This,
                false => WhichRow::Opened,
            };
            match kind {
                ActionKind::AddRow => Action::AddRow {
                    table,
                    at: RowEnd::End,
                    cells: Vec::new(),
                },
                ActionKind::EditRow => Action::EditRow {
                    table,
                    row,
                    cells: Vec::new(),
                },
                _ => Action::DeleteRow { table, row },
            }
        }
    })
}

/// Why the add menu cannot offer `kind` under `trigger` on `holder`, or `None`
/// when it can.
pub(crate) fn action_refusal(
    doc: &Document,
    holder: NodeId,
    trigger: &Trigger,
    kind: ActionKind,
) -> Option<&'static str> {
    match kind {
        ActionKind::RunScript if !trigger.is_a_persons_act() => {
            Some("A script runs only when someone acts")
        }
        ActionKind::RunScript if doc.scripts().is_empty() => Some("This document has no scripts"),
        ActionKind::ChangeState if state_instance(doc, holder).is_none() => {
            Some("Only a component with variants changes state")
        }
        ActionKind::SetVariable if doc.variables().iter().next().is_none() => {
            Some("This document has no variables")
        }
        ActionKind::SetMode if switchable_collections(doc).is_empty() => {
            Some("No collection has a second mode")
        }
        ActionKind::AddRow | ActionKind::EditRow | ActionKind::DeleteRow
            if doc.data_sets().is_empty() =>
        {
            Some(NO_TABLES)
        }
        ActionKind::ScrollTo if new_action(doc, holder, kind).is_none() => {
            Some(match scrolling_frames(doc, holder).is_empty() {
                true => "No frame on the screen scrolls",
                false => "No frame that scrolls holds a layer",
            })
        }
        ActionKind::Navigate | ActionKind::OpenOverlay | ActionKind::SwapOverlay
            if new_action(doc, holder, kind).is_none() =>
        {
            Some("No frame to go to")
        }
        _ => None,
    }
}
