//! Who reads a variable, and the operations that delete one or narrow its scope,
//! detaching every field it leaves to the value it drew.

use super::*;

/// Every layer whose own fields read `var` — the browser's usage count and its
/// *Select n layers* (D1038 G), in id order. Not through an alias: a layer bound
/// to *button/bg* uses *button/bg*, whatever that names. A kit's vault mains
/// are counted, for the kit summary's readers; a count shown to a person or an
/// agent filters them out with `Document::in_vault`.
pub fn users(doc: &crate::Document, var: VarId) -> Vec<NodeId> {
    let mut out: Vec<NodeId> = doc
        .node_map()
        .values()
        .filter(|n| reads(n, &[var]) && !chart_part(doc, n.id))
        .map(|n| n.id)
        .collect();
    out.sort();
    out
}

/// Whether any field of `n` is bound to one of `vars`.
pub(super) fn reads(n: &crate::Node, vars: &[VarId]) -> bool {
    crate::binding::bound_vars(n).any(|v| vars.contains(&v))
}

/// Whether `id` is a chart's part, whose bindings are its chart's description's
/// as drawn: counted, detached and rebound through the chart frame.
fn chart_part(doc: &crate::Document, id: NodeId) -> bool {
    crate::chart::owner(doc, id).is_some()
}

/// The operations that delete `vars` (D1038): **every field bound to one detaches
/// to the value it drew**, every other variable's alias to one becomes the value
/// it resolved to in that mode, and then the variables go — one transaction, so
/// one `Ctrl+Z` brings back the variables and every binding. The commit refuses
/// a bare `RemoveVariable` of a variable in use (`check`), so this is the only
/// shape a delete of one can take.
pub fn remove_ops(doc: &crate::Document, vars: &[VarId]) -> Vec<crate::Operation> {
    remove_and_scope_ops(doc, vars, &[])
}

/// Whether a binding of family `f` detaches when its variable takes `scope`:
/// one the scope leaves out, and for `None` (every field) one that needs a
/// scope of its own.
pub fn scope_drops(scope: Option<Scope>, f: Field) -> bool {
    scope.map_or(f.needs_scope(), |s| !s.contains(f))
}

/// [`remove_ops`] for `removed`, and every `scoped` variable's fields of a
/// family its new scope drops detached, **in one detach pass** — two passes
/// would each write a node's whole list against the committed document, and
/// the later would bring back what the earlier took off. The scopes
/// themselves are the caller's to write (a `SetVariable`), after these.
pub fn remove_and_scope_ops(
    doc: &crate::Document,
    removed: &[VarId],
    scoped: &[(VarId, Option<Scope>)],
) -> Vec<crate::Operation> {
    use crate::Operation as O;
    let t = doc.variables();
    let gone = |v: VarId, f: Field| {
        removed.contains(&v)
            || scoped
                .iter()
                .any(|(s, scope)| *s == v && scope_drops(*scope, f))
    };
    let mut ops = detach_ops(doc, &gone);
    let vars = removed;
    for v in t.iter().filter(|v| !vars.contains(&v.id)) {
        for (mode, cell) in &v.cells {
            if let Some(target) = cell.target()
                && vars.contains(&target)
            {
                let Some(cell) = t.resolve(v.id, *mode).map(Cell::from) else {
                    continue;
                };
                ops.push(O::SetVariableCell {
                    id: v.id,
                    mode: *mode,
                    cell,
                });
            }
        }
    }
    ops.extend(vars.iter().map(|id| O::RemoveVariable { id: *id }));
    ops
}

/// A variable in another collection aliasing `var`, when narrowing `var` to
/// `scope` would rewrite its words ([`holds_its_words`]). Such an alias reads
/// `var` in the mode in force for `var`'s collection, so no literal of its own
/// could keep its text: [`scope_ops`] refuses the narrowing instead.
pub fn scope_held_by(doc: &crate::Document, var: VarId, scope: Option<Scope>) -> Option<VarId> {
    let t = doc.variables();
    let v = t.get(var)?;
    if holds_its_words(&Variable { scope, ..v.clone() }) {
        return None;
    }
    let home = t.collection_of(var).map(|c| c.id);
    t.iter()
        .find(|u| {
            u.id != var
                && t.collection_of(u.id).map(|c| c.id) != home
                && u.cells.values().any(|c| *c == Cell::Alias(var))
        })
        .map(|u| u.id)
}

/// The operations narrowing `var`'s scope to `scope` (`None` every field):
/// every field of a family it leaves that is bound to `var` detaches to the
/// value it drew, then the variable takes the scope — one transaction, so a
/// bound field never sits outside its variable's scope. A string scoped to flex
/// directions or wraps alone has each cell that names none set to the first
/// family's first word ([`holds_its_words`]), and another variable aliasing it
/// in that mode takes the value it read, so its own users keep their text.
/// Empty when `var` is not the document's own, or another collection's alias
/// holds it ([`scope_held_by`]).
pub fn scope_ops(doc: &crate::Document, var: VarId, scope: Option<Scope>) -> Vec<crate::Operation> {
    let t = doc.variables();
    let Some(v) = t.get(var).filter(|v| v.origin.is_none()) else {
        return Vec::new();
    };
    if scope_held_by(doc, var, scope).is_some() {
        return Vec::new();
    }
    let mut ops = remove_and_scope_ops(doc, &[], &[(var, scope)]);
    let mut next = Variable { scope, ..v.clone() };
    if !holds_its_words(&next)
        && let Some(word) = scope
            .and_then(|s| s.fields().next())
            .and_then(|f| f.words().first().copied())
    {
        for (mode, cell) in next.cells.iter_mut() {
            if let Cell::String(s) = cell
                && !scope.is_some_and(|sc| sc.fields().any(|f| f.takes(s)))
            {
                *cell = Cell::String(word.into());
                for u in t.iter().filter(|u| u.id != var) {
                    if u.cells.get(mode) == Some(&Cell::Alias(var))
                        && let Some(kept) = t.resolve(u.id, *mode).map(Cell::from)
                    {
                        ops.push(crate::Operation::SetVariableCell {
                            id: u.id,
                            mode: *mode,
                            cell: kept,
                        });
                    }
                }
            }
        }
    }
    ops.push(crate::Operation::SetVariable { var: next });
    ops
}

/// The layers bound to `var` in each family of its kind, in [`Field::ALL`]'s
/// order — the counts beside a scope's boxes. A style's binding counts as its
/// users'.
pub fn users_by_field(doc: &crate::Document, var: VarId) -> Vec<(Field, Vec<NodeId>)> {
    let Some(kind) = doc.variables().kind_of(var) else {
        return Vec::new();
    };
    Field::of_kind(kind)
        .map(|f| {
            let mut ids: Vec<NodeId> = doc
                .node_map()
                .values()
                .filter(|n| binds_in(n, &[var], f) && !chart_part(doc, n.id))
                .map(|n| n.id)
                .collect();
            ids.sort();
            (f, ids)
        })
        .collect()
}

/// Whether `n` binds one of `vars` in a field of family `f`.
fn binds_in(n: &crate::Node, vars: &[VarId], f: Field) -> bool {
    bound_in(n, f).any(|v| vars.contains(&v))
}

/// Each variable a style's value binds, with the family of the place it binds:
/// a stroke's brush is a stroke and its width a width, a layout's gap is
/// spacing and its direction a direction. Asked per place, as a node's
/// bindings are, so a scope that drops one family detaches only what is bound
/// in it.
fn style_bindings(value: &crate::style::StyleValue) -> Vec<(Field, VarId)> {
    use crate::style::StyleValue as V;
    match value {
        V::Fills(v) => v
            .iter()
            .filter_map(|f| f.brush.var())
            .map(|v| (Field::Fill, v))
            .collect(),
        V::Strokes(v) => v
            .iter()
            .flat_map(|s| {
                let brush = s.brush.var().map(|v| (Field::Stroke, v));
                brush
                    .into_iter()
                    .chain(s.width_var.map(|v| (Field::StrokeWidth, v)))
            })
            .collect(),
        V::Effects(_) | V::Chart(_) => {
            // A chart's colours are fills, as on a chart.
            let family = match value {
                V::Effects(_) => Field::Effect,
                _ => Field::Fill,
            };
            value.vars().into_iter().map(|v| (family, v)).collect()
        }
        V::Text(_) => Vec::new(),
        V::Layout(l) => {
            let flow = match &l.display {
                crate::container::Display::Flex(f) => f.flow_vars(),
                _ => [None, None],
            };
            l.spacing_vars
                .iter()
                .flatten()
                .map(|v| (Field::Spacing, *v))
                .chain(flow[0].map(|v| (Field::FlexDirection, v)))
                .chain(flow[1].map(|v| (Field::FlexWrap, v)))
                .collect()
        }
    }
}

/// Whether `op` is a detach [`remove_and_scope_ops`] writes on a layer for a
/// variable `tx` removes or narrows (a `SetVariable` with another scope):
/// what the commit door lets through on a list's copy, since the whole-document
/// check refuses a binding that outlives its variable, even on a copy the
/// regeneration then remakes. `None` when `tx` removes and narrows nothing.
pub(crate) fn detaches_in(
    doc: &crate::Document,
    tx: &crate::Transaction,
) -> Option<impl Fn(&crate::Operation) -> bool> {
    use crate::Operation as O;
    let mut removed = Vec::new();
    let mut scoped = Vec::new();
    for op in &tx.0 {
        match op {
            O::RemoveVariable { id } => removed.push(*id),
            O::SetVariable { var } => {
                if doc
                    .variables()
                    .get(var.id)
                    .is_some_and(|v| v.scope != var.scope)
                {
                    scoped.push((var.id, var.scope));
                }
            }
            _ => {}
        }
    }
    if removed.is_empty() && scoped.is_empty() {
        return None;
    }
    Some(move |op: &crate::Operation| {
        let gone = |v: VarId, f: Field| {
            removed.contains(&v)
                || scoped
                    .iter()
                    .any(|(s, scope)| *s == v && scope_drops(*scope, f))
        };
        op.overwrites()
            .is_some_and(|id| detach_nodes_ops(doc, &[id], &gone).contains(op))
    })
}

/// The operations detaching every field bound to a variable `gone` answers for
/// in that field's family, each to the value it drew — the first half of
/// [`remove_and_scope_ops`]. A style reading one detaches it too, a style's
/// family being its slot's. A list's copies detach too: the commit door lets
/// those through ([`detaches_in`]), and the regeneration the template's detach
/// starts remakes them the same.
fn detach_ops(doc: &crate::Document, gone: &dyn Fn(VarId, Field) -> bool) -> Vec<crate::Operation> {
    use crate::Operation as O;
    let t = doc.variables();
    let mut ids: Vec<NodeId> = doc
        .node_map()
        .values()
        .filter(|n| {
            !chart_part(doc, n.id)
                && Field::ALL
                    .into_iter()
                    .any(|f| bound_in(n, f).any(|v| gone(v, f)))
        })
        .map(|n| n.id)
        .collect();
    ids.sort();
    let mut ops = detach_nodes_ops(doc, &ids, gone);
    // And a style whose paints read one detaches them too, to the colour they
    // draw in the default mode (§15 D1062) — a style holds one value for layers
    // in every mode. Its users are rewritten from it by the commit, the style
    // winning over the per-layer detaches above, so they stay styled.
    // In a document with no modes of its own too: a kit's variable resolves in
    // its kit's default there (§15 D1064), and the style must not dangle.
    for s in doc.styles().iter() {
        let mut vars: Vec<VarId> = style_bindings(&s.value)
            .into_iter()
            .filter(|&(f, v)| gone(v, f))
            .map(|(_, v)| v)
            .collect();
        vars.dedup();
        if !vars.is_empty() {
            ops.push(O::SetStyleValue {
                id: s.id,
                value: crate::style::detach_vars(&s.value, t, t.default_mode(), &vars),
            });
        }
    }
    ops
}

/// The operations detaching each of `ids`' fields bound to a variable `gone`
/// answers for in that field's family, to the value it drew — [`detach_ops`]'s
/// per-node half, styles left alone.
fn detach_nodes_ops(
    doc: &crate::Document,
    ids: &[NodeId],
    gone: &dyn Fn(VarId, Field) -> bool,
) -> Vec<crate::Operation> {
    use crate::Operation as O;
    let t = doc.variables();
    let mut ops = Vec::new();
    for &id in ids {
        let Some(n) = doc.get(id) else { continue };
        // A chart's colours detach in its description and its parts together.
        if n.chart().is_some() {
            ops.extend(crate::chart::rebind_ops(doc, id, &|at, b| {
                b.var()
                    .filter(|v| gone(*v, Field::Fill))
                    .map(|_| doc.resolve_brush(at, b).into_owned().into())
            }));
        }
        let gone_as = |b: &BrushSource, f: Field| b.var().is_some_and(|v| gone(v, f));
        let gone_fill = |b: &BrushSource| gone_as(b, Field::Fill);
        let gone_stroke = |b: &BrushSource| gone_as(b, Field::Stroke);
        if n.paint.fills.iter().any(|f| gone_fill(&f.brush)) {
            let fills = n
                .paint
                .fills
                .iter()
                .map(|f| {
                    f.map(|f| crate::Fill {
                        brush: if gone_fill(&f.brush) {
                            doc.resolve_brush(id, &f.brush).into_owned().into()
                        } else {
                            f.brush.clone()
                        },
                        ..f.clone()
                    })
                })
                .collect();
            ops.push(O::SetFills { id, fills });
        }
        // And a stroke's width bound to one, detached to its number against the
        // committed table (§15 D1073), in the same list write.
        let width_gone =
            |s: &crate::Stroke| s.width_var.is_some_and(|v| gone(v, Field::StrokeWidth));
        // Whether slot `v` holds a variable gone in family `f`.
        let hit = |v: &Option<VarId>, f: Field| v.is_some_and(|v| gone(v, f));
        if n.paint
            .strokes
            .iter()
            .any(|s| gone_stroke(&s.brush) || width_gone(s))
        {
            let strokes = n
                .paint
                .strokes
                .iter()
                .map(|s| {
                    s.map(|s| {
                        let (width, width_var) = match s.width_var {
                            Some(v) if width_gone(s) => (doc.stroke_width_drawn_in(t, id, v), None),
                            other => (s.width, other),
                        };
                        crate::Stroke {
                            brush: if gone_stroke(&s.brush) {
                                doc.resolve_brush(id, &s.brush).into_owned().into()
                            } else {
                                s.brush.clone()
                            },
                            width,
                            width_var,
                            ..s.clone()
                        }
                    })
                })
                .collect();
            ops.push(O::SetStrokes { id, strokes });
        }
        // And an effect's numbers bound to one, each detached to its number
        // against the committed table in one list write (§15 D1074).
        if n.effects
            .iter()
            .any(|e| e.vars.iter().any(|v| hit(v, Field::Effect)))
        {
            let mut effects = n.effects.clone();
            for e in effects.iter_mut() {
                for slot in 0..4 {
                    if let Some(v) = e.vars[slot]
                        && gone(v, Field::Effect)
                    {
                        let x = doc.effect_number_drawn_in(t, id, v, slot);
                        e.value.set_number(slot, x);
                        e.vars[slot] = None;
                    }
                }
            }
            ops.push(O::SetEffects { id, effects });
        }
        // A size limit bound to one, detached to its px in one item write.
        if n.item.limit_vars.iter().any(|v| hit(v, Field::Limits)) {
            let drawn = doc.limits_drawn_in(t, id, n.item);
            let mut item = n.item;
            for k in 0..item.limit_vars.len() {
                if hit(&item.limit_vars[k], Field::Limits) {
                    *item.limit_mut(k) = drawn.limit(k);
                    item.limit_vars[k] = None;
                }
            }
            ops.push(O::SetLayoutItem { id, item });
        }
        if let Some(corner_radii) = n.kind.corner_radii()
            && n.corner_vars.iter().any(|v| hit(v, Field::Corner))
            && let Some(drawn) = doc.resolve_corners(id, corner_radii)
        {
            let mut radii = corner_radii;
            let mut kept = n.corner_vars;
            let slots = [
                (&mut radii.top_left, drawn.top_left),
                (&mut radii.top_right, drawn.top_right),
                (&mut radii.bottom_right, drawn.bottom_right),
                (&mut radii.bottom_left, drawn.bottom_left),
            ];
            for (k, (slot, value)) in slots.into_iter().enumerate() {
                if hit(&kept[k], Field::Corner) {
                    *slot = value;
                    kept[k] = None;
                }
            }
            ops.push(O::SetGeometry {
                id,
                geometry: crate::GeometryPatch::CornerRadii(radii),
            });
            ops.push(O::SetCornerVars { id, vars: kept });
        }
        let spacing = n.spacing_vars.iter().any(|v| hit(v, Field::Spacing));
        let [direction, wrap] = n.flow_vars();
        let flow = hit(&direction, Field::FlexDirection) || hit(&wrap, Field::FlexWrap);
        if let Some(d) = &n.display
            && (spacing || flow)
        {
            let drawn = doc.spacing_drawn_in(t, id, d, n.spacing_vars);
            let mut display = d.clone();
            if spacing {
                let mut s = d.spacing();
                let mut kept = n.spacing_vars;
                for k in 0..6 {
                    if hit(&kept[k], Field::Spacing) {
                        s[k] = drawn.spacing()[k];
                        kept[k] = None;
                    }
                }
                display.set_spacing(s);
                ops.push(O::SetSpacingVars { id, vars: kept });
            }
            // A direction or wrap detaches to the one it drew, in the layout
            // the binding rides in.
            if let (crate::container::Display::Flex(f), crate::container::Display::Flex(drawn)) =
                (&mut display, &drawn)
            {
                if hit(&direction, Field::FlexDirection) {
                    (f.direction, f.direction_var) = (drawn.direction, None);
                }
                if hit(&wrap, Field::FlexWrap) {
                    (f.wrap, f.wrap_var) = (drawn.wrap, None);
                }
            }
            // Before the spacing's `SetSpacingVars`, as written before.
            let at = ops.len() - usize::from(spacing);
            ops.insert(
                at,
                O::SetDisplay {
                    id,
                    display: Some(display),
                },
            );
        } else if n.display.is_none() && spacing {
            // Inert on a node with no layout, and nothing to detach it to: the
            // binding goes, or the removal would leave it dangling.
            let mut kept = n.spacing_vars;
            for slot in &mut kept {
                if hit(slot, Field::Spacing) {
                    *slot = None;
                }
            }
            ops.push(O::SetSpacingVars { id, vars: kept });
        }
        if let Some(size) = n.kind.box_size()
            && n.size_vars.iter().any(|v| hit(v, Field::Size))
        {
            let drawn = doc
                .size_drawn_in(t, id, &n.kind, n.size_vars)
                .box_size()
                .unwrap_or(size);
            let mut out = [size.width, size.height];
            let mut kept = n.size_vars;
            for k in 0..2 {
                if hit(&kept[k], Field::Size) {
                    out[k] = [drawn.width, drawn.height][k];
                    kept[k] = None;
                }
            }
            ops.push(O::SetGeometry {
                id,
                geometry: crate::GeometryPatch::Size(kurbo::Size::new(out[0], out[1])),
            });
            ops.push(O::SetSizeVars { id, vars: kept });
        }
        let which: [bool; 7] = std::array::from_fn(|k| hit(&n.text_vars[k], text_slot_field(k)));
        if which.iter().any(|x| *x) {
            ops.extend(crate::build::detach_text_ops_in(doc, t, id, which));
        }
        if hit(&n.visible_var, Field::Visible) {
            ops.push(O::SetVisible {
                id,
                visible: doc.shown_in(t, id),
            });
            ops.push(O::SetVisibleVar { id, var: None });
        }
        if hit(&n.opacity_var, Field::Opacity) {
            ops.push(O::SetOpacity {
                id,
                opacity: doc.opacity_drawn_in(t, id, n.opacity, n.opacity_var),
            });
            ops.push(O::SetOpacityVar { id, var: None });
        }
    }
    ops
}

/// The operations detaching every binding of `ids` that its variable's scope
/// refuses, each to the value it drew: what a chart's parts need when they
/// become ordinary layers, their strokes drawing colours scoped to fills.
pub fn out_of_scope_ops(doc: &crate::Document, ids: &[NodeId]) -> Vec<crate::Operation> {
    let t = doc.variables();
    let refused = |v: VarId, f: Field| t.get(v).is_some_and(|v| !v.binds(f));
    let mut ids: Vec<NodeId> = ids
        .iter()
        .copied()
        .filter(|id| {
            doc.get(*id).is_some_and(|n| {
                Field::ALL
                    .into_iter()
                    .any(|f| bound_in(n, f).any(|v| refused(v, f)))
            })
        })
        .collect();
    ids.sort();
    detach_nodes_ops(doc, &ids, &refused)
}
