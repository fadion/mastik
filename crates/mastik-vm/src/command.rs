//! An undo step read back as the command that would make it: what the command
//! bar's log shows, written in the language so the line reruns as the step.

use crate::props::set_by;
use crate::sugar::quoted;
use mastik_core::kurbo::{Affine, Vec2};
use mastik_core::words::number;
use mastik_core::{Document, NodeId, Operation, Resolved, Transaction};

/// The command that would make the step whose inverse is `inverse`, read against
/// the document after it: each kind of operation the language can say, in the
/// property form, joined by `; `. `None` when any part has no command yet.
pub fn command_for(doc: &Document, res: &Resolved, inverse: &Transaction) -> Option<String> {
    let mut moves: Vec<Vec2> = Vec::new();
    let mut opacity: Vec<f32> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut visible: Vec<bool> = Vec::new();
    let mut locked: Vec<bool> = Vec::new();
    // The other properties, in the order the step first sets them, each with
    // the value every layer it set took.
    let mut props: Vec<(&'static str, Vec<String>)> = Vec::new();
    // Texts whose style changed in no property: a hole unless a fill set on the
    // same text explains it (a `.fill` write clears the style's colour).
    let mut bare_styles: Vec<NodeId> = Vec::new();
    let mut filled: Vec<NodeId> = Vec::new();
    for op in &inverse.0 {
        match op {
            Operation::SetTransform { id, transform } => {
                moves.push(moved_by(doc, res, *id, *transform)?)
            }
            Operation::SetOpacity { id, .. } => opacity.push(doc.get(*id)?.opacity()),
            Operation::SetName { id, .. } => names.push(doc.get(*id)?.name().to_string()),
            Operation::SetVisible { id, .. } => visible.push(doc.get(*id)?.visible()),
            Operation::SetLocked { id, .. } => locked.push(doc.get(*id)?.locked()),
            other => {
                let set = set_by(doc, res, other)?;
                match other {
                    Operation::SetTextStyle { id, .. } if set.is_empty() => bare_styles.push(*id),
                    Operation::SetFills { id, .. } => filled.push(*id),
                    _ => {}
                }
                for (prop, value) in set {
                    match props.iter_mut().find(|(p, _)| *p == prop) {
                        Some((_, values)) => values.push(value),
                        None => props.push((prop, vec![value])),
                    }
                }
            }
        }
    }
    if bare_styles.iter().any(|id| !filled.contains(id)) {
        return None;
    }
    let mut lines = Vec::new();
    if let Some(d) = one(&moves, |a, b| (*a - *b).hypot() < 1e-6) {
        for (prop, v) in [("x", d.x), ("y", d.y)] {
            if v.abs() >= 0.005 {
                let op = if v < 0.0 { "-=" } else { "+=" };
                lines.push(format!(".{prop} {op} {}", number(v.abs())));
            }
        }
    } else if !moves.is_empty() {
        return None;
    }
    if let Some(v) = one(&opacity, |a, b| (a - b).abs() < 1e-4) {
        lines.push(format!(".opacity = {}", number(f64::from(*v))));
    } else if !opacity.is_empty() {
        return None;
    }
    if let Some(v) = one(&names, |a, b| a == b) {
        lines.push(format!(".name = {}", quoted(v)));
    } else if !names.is_empty() {
        return None;
    }
    for (prop, list) in [("visible", &visible), ("locked", &locked)] {
        if let Some(v) = one(list, |a, b| a == b) {
            lines.push(format!(".{prop} = {v}"));
        } else if !list.is_empty() {
            return None;
        }
    }
    for (prop, values) in &props {
        lines.push(format!(".{prop} = {}", one(values, |a, b| a == b)?));
    }
    (!lines.is_empty()).then(|| lines.join("; "))
}

/// The one value every item of `list` agrees on; `None` for an empty list or one
/// that disagrees.
fn one<T>(list: &[T], same: impl Fn(&T, &T) -> bool) -> Option<&T> {
    let first = list.first()?;
    list.iter().all(|v| same(first, v)).then_some(first)
}

/// How far a transform edit moved `id` as its `x` and `y` read, given the
/// transform it replaced; `None` when it did more than move it (a turn, a scale).
fn moved_by(doc: &Document, res: &Resolved, id: NodeId, before: Affine) -> Option<Vec2> {
    use mastik_core::edit::{reference_of, reference_world};
    let node = doc.get(id)?;
    let space = reference_world(res, reference_of(doc, res, id));
    let parent = space.inverse() * reference_world(res, node.parent());
    let (old, new) = (parent * before, parent * node.transform());
    let [a, b, c, d, _, _] = old.as_coeffs();
    let [e, f, g, h, _, _] = new.as_coeffs();
    let same = [a - e, b - f, c - g, d - h].iter().all(|x| x.abs() < 1e-9);
    same.then(|| new.translation() - old.translation())
}
