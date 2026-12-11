//! The words prototype cards show: a trigger's, a transition's and an easing's
//! labels, an action's target and leads, and a drag point's name.

use super::*;

/// A trigger's words, as its block's head says them.
pub(crate) fn trigger_label(doc: &Document, holder: NodeId, t: &Trigger) -> String {
    match t {
        Trigger::Click => "On click".into(),
        Trigger::HoverEnter => "On hover".into(),
        Trigger::HoverWhile => "While hovering".into(),
        Trigger::HoverLeave => "On leave".into(),
        Trigger::DoubleClick => "On double click".into(),
        Trigger::Press => "On press".into(),
        Trigger::PressWhile => "While pressing".into(),
        Trigger::LongPress { .. } => "On long press".into(),
        Trigger::Drag => "On drag".into(),
        Trigger::Swipe { side } => format!("On swipe {}", side_word(*side)),
        Trigger::Drop { at } => match at {
            DropAt::Anywhere => "On drop anywhere".into(),
            DropAt::Drawn => format!("On drop at {}", drawn_point(doc, holder)),
            DropAt::Point(p) => match drag_point(doc, holder, *p) {
                Some(name) => format!("On drop at {name}"),
                None => "On drop at a missing snap point".into(),
            },
        },
        Trigger::ScrollPast {
            frame: id,
            at,
            going,
        } => {
            // Read as the holder reads it: on a copy, the copy's frame.
            let id = &mastik_core::prototype::resolve_target(doc, holder, *id);
            let frame = match doc.get(*id) {
                Some(n) => n.name().to_owned(),
                None => "a missing frame".into(),
            };
            let going = match going {
                Going::Forward => "",
                Going::Back if sideways(doc, *id) => " going left",
                Going::Back => " going up",
                Going::Either => " either way",
            };
            format!(
                "When {frame} scrolls past {}{going}",
                ui::number(0)(*at, 0..=0)
            )
        }
        Trigger::Key { key, shift } if key.is_empty() => match shift {
            true => "Key Shift+…".into(),
            false => "Key …".into(),
        },
        Trigger::Key { key, shift: true } => format!("Key Shift+{key}"),
        Trigger::Key { key, .. } => format!("Key {key}"),
        Trigger::After { ms } => format!("After {}", duration_words(*ms)),
        Trigger::VariableChanges { var } => match doc.variables().get(*var) {
            Some(v) => format!("When {} changes", v.name),
            None => "When a missing variable changes".into(),
        },
        Trigger::FrameOpens => "When the frame opens".into(),
        Trigger::TableChanges { table } => match doc.data_set(*table) {
            Some(d) => format!("When {} changes", d.name),
            None => "When a missing table changes".into(),
        },
    }
}

/// The name of snap point `p` of the layer `holder` that follows the drag.
pub(super) fn drag_point(doc: &Document, holder: NodeId, p: ItemId) -> Option<String> {
    let follow = doc.get(holder)?.play().follow.clone()?;
    let point = follow.points.iter().find(|k| k.id == p)?;
    Some(point.value.name.clone())
}

/// The name of the point where `holder` is drawn, as its snap points list it.
pub(super) fn drawn_point(doc: &Document, holder: NodeId) -> String {
    doc.get(holder)
        .and_then(|n| n.play().follow.as_ref())
        .map_or(DRAWN_POINT, |f| f.drawn_name())
        .to_owned()
}

pub(super) fn side_word(side: Side) -> &'static str {
    side.word()
}

/// The transition's word on its action row: its kind alone, so the row keeps
/// room for its target; the timing is in the popover.
pub(crate) fn transition_chip(t: &Transition) -> &'static str {
    transition_short(t.kind)
}

pub(super) fn transition_short(k: TransitionKind) -> &'static str {
    match k {
        TransitionKind::Instant => "Instant",
        TransitionKind::Dissolve => "Dissolve",
        TransitionKind::MoveIn => "Move in",
        TransitionKind::MoveOut => "Move out",
        TransitionKind::Push => "Push",
        TransitionKind::Slide => "Slide",
        TransitionKind::SmartAnimate => "Smart",
    }
}

pub(super) fn transition_label(k: TransitionKind) -> &'static str {
    match k {
        TransitionKind::SmartAnimate => "Smart animate",
        other => transition_short(other),
    }
}

pub(super) fn easing_label(e: Easing) -> &'static str {
    EASINGS
        .iter()
        .find(|(x, _)| std::mem::discriminant(x) == std::mem::discriminant(&e))
        .map_or("Custom curve", |(_, l)| *l)
}

pub(super) fn name(doc: &Document, id: NodeId) -> String {
    crate::private::layer(doc, id).into_owned()
}

/// What an action names, as its row writes it, and the word for it gone when
/// it does not exist. A target is read as the layer holding the reaction reads it.
pub(super) fn target_words(
    doc: &Document,
    holder: NodeId,
    a: &Action,
) -> (String, Option<&'static str>) {
    let layer = |t: NodeId, gone: &'static str| {
        let t = mastik_core::prototype::resolve_target(doc, holder, t);
        match doc.get(t) {
            Some(_) => (name(doc, t), None),
            None => (gone.to_string(), Some(gone)),
        }
    };
    match a {
        Action::Navigate { to, .. } => layer(*to, "Missing frame"),
        Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
            layer(*overlay, "Missing frame")
        }
        Action::ScrollTo { layer: l, .. } => layer(*l, "Missing layer"),
        Action::ChangeState { instance, to, .. } => {
            let inst = mastik_core::prototype::resolve_target(doc, holder, *instance);
            match (doc.get(inst), doc.get(*to)) {
                (Some(_), Some(_)) => (name(doc, *to), None),
                (None, _) => ("Missing instance".into(), Some("Missing instance")),
                (_, None) => ("Missing variant".into(), Some("Missing variant")),
            }
        }
        Action::SetVariable { var, change } => match doc.variables().get(*var) {
            Some(v) => {
                let how = match change {
                    VarChange::Set { to } => format!("= {}", expr_shown(doc, to)),
                    VarChange::Increment { by } if *by < 0.0 => format!("− {}", -by),
                    VarChange::Increment { by } => format!("+ {by}"),
                    VarChange::Toggle => "toggled".into(),
                };
                (format!("{} {how}", v.name), None)
            }
            None => ("Missing variable".into(), Some("Missing variable")),
        },
        // How it branches: its first condition is the branch head under it.
        Action::Conditional {
            branches,
            otherwise,
        } => {
            let n = branches.len();
            let ways = match n {
                1 => "1 branch".to_string(),
                n => format!("{n} branches"),
            };
            match otherwise.is_empty() {
                true => (ways, None),
                false => (format!("{ways} · else"), None),
            }
        }
        Action::SetMode { mode, scope } => match mode_words(doc, *mode) {
            Some((collection, mode)) => {
                let here = match scope {
                    ModeScope::Everywhere => "",
                    ModeScope::Screen => " · this screen",
                };
                (format!("{collection} to {mode}{here}"), None)
            }
            None => ("Missing mode".into(), Some("Missing mode")),
        },
        Action::OpenUrl { url } => (url.clone(), None),
        Action::RunScript { script } => match doc.script(*script) {
            Some(s) => (s.name.clone(), None),
            None => ("Missing script".into(), Some("Missing script")),
        },
        Action::AddRow { table, .. } => match doc.data_set(*table) {
            Some(d) => (d.name.clone(), None),
            None => ("Missing table".into(), Some("Missing table")),
        },
        Action::EditRow { table, row, .. } | Action::DeleteRow { table, row } => {
            match doc.data_set(*table) {
                None => ("Missing table".into(), Some("Missing table")),
                Some(_) if *row == WhichRow::This && !in_list_over(doc, holder, *table) => {
                    ("No list row".into(), Some("No list row"))
                }
                Some(d) => (format!("{} · {}", d.name, row_short(row)), None),
            }
        }
        Action::Back | Action::CloseOverlay { .. } => (String::new(), None),
    }
}

/// Where `holder`'s interactions lead, for the Interactions card's diagram:
/// each place once (lit when a block that reaches it is `picked`, or none is;
/// dotted only when every way there is a branch's), what leaves with no place
/// to draw, what changes state here, and what is gone. A branch itself is not
/// counted; its actions are.
pub(super) fn leads_of(
    doc: &Document,
    holder: NodeId,
    reactions: &[Keyed<Reaction>],
    picked: Option<ItemId>,
) -> pic::Leads {
    let mut leads = pic::Leads::default();
    let mut places: Vec<NodeId> = Vec::new();
    for r in reactions {
        let lit = picked.is_none_or(|b| b == r.id);
        let mut stack: Vec<(&Keyed<Action>, bool)> =
            r.actions.iter().rev().map(|k| (k, false)).collect();
        while let Some((k, conditional)) = stack.pop() {
            let (to, overlay) = match &k.value {
                Action::Navigate { to, .. } => (*to, false),
                Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
                    (*overlay, true)
                }
                Action::Conditional { .. } => {
                    let nested: Vec<_> = k.value.nested().collect();
                    stack.extend(nested.into_iter().rev().map(|n| (n, true)));
                    continue;
                }
                Action::Back | Action::CloseOverlay { .. } => {
                    let word = match k.value {
                        Action::Back => "goes back",
                        _ => "closes the overlay on top",
                    };
                    if !leads.leaves.contains(&word) {
                        leads.leaves.push(word);
                    }
                    continue;
                }
                _ => {
                    leads.here += 1;
                    continue;
                }
            };
            let to = mastik_core::prototype::resolve_target(doc, holder, to);
            if doc.get(to).is_none() {
                leads.missing += 1;
                continue;
            }
            match places.iter().position(|n| *n == to) {
                Some(i) => {
                    let r = &mut leads.reaches[i];
                    r.lit |= lit;
                    r.conditional &= conditional;
                }
                None => {
                    places.push(to);
                    leads.reaches.push(pic::Reach {
                        name: name(doc, to),
                        overlay,
                        conditional,
                        lit,
                    });
                }
            }
        }
    }
    leads
}

/// The row a row action acts on, as its row in the card says it.
pub(super) fn row_short(row: &WhichRow) -> &'static str {
    match row {
        WhichRow::This => "This row",
        WhichRow::Opened => "Opened row",
        WhichRow::FirstWhere { .. } => "First where…",
    }
}
