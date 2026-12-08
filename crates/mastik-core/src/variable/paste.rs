//! Copy and paste across tables: detaching a node to what it draws, what a copy
//! carries about its bindings, and rebinding them where it lands.

use super::*;

/// `node` — a node of `doc`, or a copy of one still carrying its id — with every
/// binding **detached to the value it draws** in `doc` (D1038's detach): a bound
/// paint becomes a solid of its variable's colour times its `%`, a bound corner,
/// gap or padding its number (§15 D1058), a bound visibility what it shows (§15
/// D1059), a bound content or family its string (§15 D1069), and a frame's mode
/// is dropped.
///
/// For a node leaving the document whose table it reads, into one that has none
/// of it: a paste into another document with no variable of the name. (A kit's
/// frozen copy was the other until step 4: it carries its table now, §15 D1064.)
pub fn detached(doc: &crate::Document, mut node: crate::Node) -> crate::Node {
    let id = node.id;
    // A chart's colours too; its parts are detached as the nodes they are.
    if let Some(chart) = node.chart.as_mut() {
        for b in chart.brushes_mut().filter(|b| b.is_bound()) {
            *b = doc.resolve_brush(id, b).into_owned().into();
        }
    }
    for f in node.paint.fills.iter_mut() {
        if f.brush.is_bound() {
            f.brush = doc.resolve_brush(id, &f.brush).into_owned().into();
        }
    }
    for s in node.paint.strokes.iter_mut() {
        if s.brush.is_bound() {
            s.brush = doc.resolve_brush(id, &s.brush).into_owned().into();
        }
        // A bound width its number (§15 D1073).
        if let Some(v) = s.width_var.take() {
            s.width = doc.stroke_width_drawn_in(doc.variables(), id, v);
        }
    }
    // And an effect's bound numbers theirs, and a size limit its px.
    node.effects = doc.resolved_effects(id, &node.effects).into_owned();
    node.item = doc.limits_drawn_in(doc.variables(), id, node.item);
    node.item.limit_vars = Default::default();
    if let Some(corner_radii) = node.kind.corner_radii()
        && let Some(drawn) = doc.resolve_corners(id, corner_radii)
    {
        node.kind.set_corner_radii(drawn);
    }
    node.corner_vars = Default::default();
    if let Some(d) = &node.display {
        let mut drawn = doc.spacing_drawn_in(doc.variables(), id, d, node.spacing_vars);
        if let crate::container::Display::Flex(f) = &mut drawn {
            (f.direction_var, f.wrap_var) = (None, None);
        }
        node.display = Some(drawn);
    }
    node.spacing_vars = Default::default();
    node.kind = doc.size_drawn_in(doc.variables(), id, &node.kind, node.size_vars);
    node.size_vars = Default::default();
    node.kind = doc.text_drawn_in(doc.variables(), id, &node.kind, node.text_vars);
    node.text_vars = Default::default();
    if node.visible_var.is_some() {
        node.visible = doc.shown(id);
        node.visible_var = None;
    }
    // A bound opacity its percentage (§15 D1072).
    if node.opacity_var.is_some() {
        node.opacity = doc.drawn_opacity(id);
        node.opacity_var = None;
    }
    node.modes = Vec::new();
    // Its width queries pick among modes the other document does not have.
    node.queries = Vec::new();
    // And its styles, its lists already holding their values (§15 D1062).
    node.styles = Default::default();
    node
}

/// One variable a copy's layers read, as the copy knows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarriedVar {
    pub id: VarId,
    pub name: String,
    pub kind: VarKind,
    /// A kit's variable's origin (§15 D1064), which a paste rebinds by: the
    /// target's variable of the same origin, never one of the same name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<VarOrigin>,
    /// The name of the document collection it was in — a paste prefers the
    /// namesake in the collection of the same name. `None` for a kit's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub collection: Option<String>,
}

/// One mode a copied frame sets, with the name of its collection to map by.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CarriedMode {
    pub id: ModeId,
    pub name: String,
    #[serde(default)]
    pub collection: String,
}

/// What a copy carries about the variables its layers read (§15 D1039) — enough
/// for a paste to follow D1038's rule: *"rebinds to a variable of the same name
/// and type there, else detaches to the resolved value; within one document a
/// paste keeps its binding"*.
///
/// The names and kinds, to rebind by; the modes the copied frames set, to map by
/// name; and a **detached twin** of every copied layer that reads a variable,
/// taken at the copy against the source document — the value to fall back to,
/// which only the source can resolve.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Carried {
    pub vars: Vec<CarriedVar>,
    pub modes: Vec<CarriedMode>,
    pub detached: Vec<crate::Node>,
    /// The styles the copied layers are bound to, by name and slot, for the
    /// same rule (§15 D1062, `crate::style::rebind`). A layer's own lists
    /// already hold its style's values, so no twin is needed to detach one.
    pub styles: Vec<crate::style::CarriedStyle>,
    /// The kits' variables and styles the copy reads, whole — its layers' and
    /// the vault mains' it carries (§15 D1064, `crate::kit_tokens::carried`) — which
    /// a paste into a document holding none of them vendors with the mains.
    pub tokens: crate::kit_tokens::Tokens,
}

impl Carried {
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty()
            && self.modes.is_empty()
            && self.detached.is_empty()
            && self.styles.is_empty()
            && self.tokens.is_empty()
    }
}

/// [`Carried`] for a copy of `subtrees`, taken from `doc` while the originals are
/// in it.
pub fn carried(doc: &crate::Document, subtrees: &[Vec<crate::Node>]) -> Carried {
    carried_with_kits(doc, subtrees, &crate::kit::carried(doc, subtrees))
}

/// [`carried`] for a caller that already holds `kits`, the copy's kit mains
/// (`kit::carried`), so the vault is walked once.
pub fn carried_with_kits(
    doc: &crate::Document,
    subtrees: &[Vec<crate::Node>],
    kits: &[Vec<crate::Node>],
) -> Carried {
    let mut out = Carried::default();
    for n in subtrees.iter().flatten() {
        for v in crate::binding::bound_vars(n) {
            if out.vars.iter().any(|c| c.id == v) {
                continue;
            }
            if let Some(var) = doc.variables().get(v) {
                out.vars.push(CarriedVar {
                    id: v,
                    name: var.name.clone(),
                    kind: var.kind,
                    origin: var.origin.clone(),
                    collection: doc.variables().collection_of(v).map(|c| c.name.clone()),
                });
            }
        }
        for &m in &n.modes {
            if !out.modes.iter().any(|c| c.id == m)
                && let Some(c) = doc.variables().collection_of_mode(m)
                && let Some(mode) = c.modes.iter().find(|x| x.id == m)
            {
                out.modes.push(CarriedMode {
                    id: m,
                    name: mode.name.clone(),
                    collection: c.name.clone(),
                });
            }
        }
        if n.reads_variables() {
            out.detached.push(detached(doc, n.clone()));
        }
        for (slot, s) in n.styles.iter() {
            if out.styles.iter().any(|c| c.id == s) {
                continue;
            }
            if let Some(style) = doc.styles().get(s) {
                out.styles.push(crate::style::CarriedStyle {
                    id: s,
                    name: style.name.clone(),
                    slot,
                    origin: style.origin.clone(),
                });
            }
        }
    }
    out.tokens = crate::kit_tokens::carried(doc, subtrees.iter().chain(kits).flatten());
    out
}

/// D1038's paste rule for one binding of `field`, landing in table `t`: `v`
/// itself where `t` has it at the kind the copy knew, else `t`'s variable of the
/// same name and kind — in the collection of the same name first — else `None`,
/// the caller detaching. Either only where its scope takes `field`. Shared by
/// [`land`] and a property paste (`build::paste_properties`, §15 D1047), so the
/// two cannot drift.
///
/// **A kit's variable rebinds by its origin, not its name** (§15 D1064): to the
/// target's copy of the same kit's same variable, else nothing — a kit's
/// *brand/500* is not the document's *brand/500*, the namespaces being two.
pub fn rebind(t: &Variables, carried: &[CarriedVar], v: VarId, field: Field) -> Option<VarId> {
    let known = carried.iter().find(|c| c.id == v);
    if let Some(var) = t.get(v)
        && known.is_none_or(|c| c.kind == var.kind)
    {
        return var.binds(field).then_some(v);
    }
    let c = known?;
    let found = match &c.origin {
        Some(o) => t.by_origin(o.key()),
        None => c
            .collection
            .as_deref()
            .and_then(|name| t.collections().iter().find(|x| x.name == name))
            .and_then(|x| t.by_name_in(x.id, &c.name))
            .or_else(|| t.by_name(&c.name)),
    };
    found
        .filter(|var| var.kind == c.kind && var.binds(field))
        .map(|var| var.id)
}

/// `nodes` — copied layers carrying `carried` — rebound for a paste into `doc`
/// (D1038): each binding kept where `doc` has the variable itself (a paste into
/// the document it came from), else rebound to `doc`'s variable of the **same
/// name and kind**, else **detached** to the value its detached twin drew at the
/// copy. A frame's mode the same way, by name, else *Inherit*.
///
/// Per field rather than per layer: a fill whose variable has a namesake here
/// keeps a binding beside a corner whose variable has none.
pub fn land(doc: &crate::Document, carried: &Carried, nodes: Vec<crate::Node>) -> Vec<crate::Node> {
    let t = doc.variables();
    // A kit's variable the target lacks and the copy carries is **kept**, to be
    // vendored with the mains and pointed at its copy (`crate::kit::insert_carrying`,
    // §15 D1064) — an instance's own fields read its main's, and detaching them
    // would make every one an override.
    //
    // 🚨 **Into the kit itself, the kit's own variable or nothing** (D1023's
    // own-kit arm, `crate::kit_tokens::plan`'s): a carried variable of `doc`'s own
    // kit lands on the original, and one the kit has since deleted detaches
    // here, by D1038's rule — kept for the plan, it would have nothing to be
    // pointed at and the commit would refuse the paste.
    let own = doc.meta().id.as_deref();
    let own_var = |v: VarId| {
        let o = carried.vars.iter().find(|c| c.id == v)?.origin.as_ref()?;
        (Some(o.kit.as_str()) == own).then_some(o.var)
    };
    let rebind = |v: VarId, field: Field| match own_var(v) {
        Some(orig) => t
            .get(orig)
            .filter(|x| x.origin.is_none() && x.binds(field))
            .map(|x| x.id),
        None => {
            rebind(t, &carried.vars, v, field).or_else(|| carried.tokens.holds_var(v).then_some(v))
        }
    };
    let own_style = |s: crate::style::StyleId| {
        let o = carried.styles.iter().find(|c| c.id == s)?.origin.as_ref()?;
        (Some(o.kit.as_str()) == own).then_some(o.style)
    };
    nodes
        .into_iter()
        .map(|mut n| {
            // A card's style by the same rule, by name and slot, else detached —
            // the layer's list already holds the values it was copied with
            // (§15 D1062). Rebound to another document's namesake, the commit
            // writes that style's values onto it (`style::settle`). A kit's, by
            // its origin, or kept to be vendored, as a kit's variable is.
            let refs = n.styles;
            for (slot, s) in refs.iter() {
                let to = match own_style(s) {
                    Some(orig) => doc
                        .styles()
                        .get(orig)
                        .filter(|x| x.origin.is_none() && x.slot() == slot)
                        .map(|x| x.id),
                    None => crate::style::rebind(doc.styles(), &carried.styles, slot, s)
                        .or_else(|| carried.tokens.holds_style(s).then_some(s)),
                };
                n.styles.set(slot, to);
            }
            if !n.reads_variables() && n.modes.is_empty() {
                return n;
            }
            let twin = carried.detached.iter().find(|d| d.id == n.id);
            let twin_brush = |fills: bool, i: usize| -> crate::Brush {
                let list = |d: &crate::Node| {
                    if fills {
                        d.paint.fills.get(i).map(|f| f.brush.clone())
                    } else {
                        d.paint.strokes.get(i).map(|s| s.brush.clone())
                    }
                };
                twin.and_then(list)
                    .and_then(|b| b.literal().cloned())
                    .unwrap_or(crate::Brush::Solid(Color::TRANSPARENT))
            };
            // A chart's colours by the fill's rule, its fallback the twin's; its
            // parts, rebound one by one below, are made again from the result.
            if let Some(chart) = n.chart.as_mut() {
                let twin_chart = twin.and_then(|d| d.chart());
                let fallbacks: Vec<BrushSource> = twin_chart
                    .map(|c| c.brushes().cloned().collect())
                    .unwrap_or_default();
                let mut bound = false;
                for (i, b) in chart.brushes_mut().enumerate() {
                    if let BrushSource::Bound { var, alpha } = *b {
                        bound = true;
                        *b = match rebind(var, Field::Fill) {
                            Some(var) => BrushSource::Bound { var, alpha },
                            None => fallbacks
                                .get(i)
                                .filter(|f| !f.is_bound())
                                .cloned()
                                .unwrap_or(crate::Brush::Solid(Color::TRANSPARENT).into()),
                        };
                    }
                }
                if bound {
                    chart.generated = None;
                }
            }
            for (i, f) in n.paint.fills.iter_mut().enumerate() {
                if let BrushSource::Bound { var, alpha } = f.brush {
                    f.brush = match rebind(var, Field::Fill) {
                        Some(var) => BrushSource::Bound { var, alpha },
                        None => twin_brush(true, i).into(),
                    };
                }
            }
            for (i, s) in n.paint.strokes.iter_mut().enumerate() {
                if let BrushSource::Bound { var, alpha } = s.brush {
                    s.brush = match rebind(var, Field::Stroke) {
                        Some(var) => BrushSource::Bound { var, alpha },
                        None => twin_brush(false, i).into(),
                    };
                }
                // A bound width the same way, its fallback the twin's (§15 D1073).
                if let Some(v) = s.width_var {
                    s.width_var = rebind(v, Field::StrokeWidth);
                    if s.width_var.is_none() {
                        s.width = twin
                            .and_then(|d| d.paint.strokes.get(i))
                            .map_or(s.width, |t| t.width);
                    }
                }
            }
            // An effect's bound numbers the same way, each fallback the twin's
            // number in that slot (§15 D1074).
            for (i, e) in n.effects.iter_mut().enumerate() {
                for slot in 0..4 {
                    if let Some(v) = e.vars[slot] {
                        e.vars[slot] = rebind(v, Field::Effect);
                        if e.vars[slot].is_none()
                            && let Some(x) = twin
                                .and_then(|d| d.effects.get(i))
                                .and_then(|t| t.numbers()[slot])
                        {
                            e.value.set_number(slot, x);
                        }
                    }
                }
            }
            // A size limit's binding the same way, its fallback the twin's px.
            for k in 0..n.item.limit_vars.len() {
                if let Some(v) = n.item.limit_vars[k] {
                    n.item.limit_vars[k] = rebind(v, Field::Limits);
                    if n.item.limit_vars[k].is_none()
                        && let Some(t) = twin
                    {
                        *n.item.limit_mut(k) = t.item.limit(k);
                    }
                }
            }
            if n.corner_vars.iter().any(Option::is_some) {
                let drawn = twin.and_then(|d| d.kind.corner_radii());
                let mut vars = n.corner_vars;
                if let Some(mut corner_radii) = n.kind.corner_radii() {
                    let slots: [&mut f64; 4] = [
                        &mut corner_radii.top_left,
                        &mut corner_radii.top_right,
                        &mut corner_radii.bottom_right,
                        &mut corner_radii.bottom_left,
                    ];
                    let fallback =
                        drawn.map(|r| [r.top_left, r.top_right, r.bottom_right, r.bottom_left]);
                    for (k, slot) in slots.into_iter().enumerate() {
                        if let Some(v) = vars[k] {
                            vars[k] = rebind(v, Field::Corner);
                            if vars[k].is_none() {
                                *slot = fallback.map_or(*slot, |f| f[k]);
                            }
                        }
                    }
                    n.kind.set_corner_radii(corner_radii);
                }
                n.corner_vars = vars;
            }
            // A gap's or a padding's binding the same way, slot by slot, its
            // fallback the twin's laid-out number (§15 D1058).
            if n.spacing_vars.iter().any(Option::is_some)
                && let Some(d) = n.display.as_mut()
            {
                let fallback = twin.and_then(|t| t.display.as_ref()).map(|t| t.spacing());
                let mut s = d.spacing();
                for (k, slot) in n.spacing_vars.iter_mut().enumerate() {
                    if let Some(v) = *slot {
                        *slot = rebind(v, Field::Spacing);
                        if slot.is_none() {
                            s[k] = fallback.map_or(s[k], |f| f[k]);
                        }
                    }
                }
                d.set_spacing(s);
            } else if n.display.is_none() {
                // Inert with no layout: a rebind has nothing to fall back to.
                for slot in &mut n.spacing_vars {
                    if let Some(v) = *slot {
                        *slot = rebind(v, Field::Spacing);
                    }
                }
            }
            // A flex direction's or wrap's binding the same way, its fallback
            // the twin's drawn one.
            if let Some(crate::container::Display::Flex(f)) = n.display.as_mut() {
                let drawn = match twin.and_then(|t| t.display.as_ref()) {
                    Some(crate::container::Display::Flex(t)) => Some(*t),
                    _ => None,
                };
                if let Some(v) = f.direction_var {
                    f.direction_var = rebind(v, Field::FlexDirection);
                    if f.direction_var.is_none() {
                        f.direction = drawn.map_or(f.direction, |t| t.direction);
                    }
                }
                if let Some(v) = f.wrap_var {
                    f.wrap_var = rebind(v, Field::FlexWrap);
                    if f.wrap_var.is_none() {
                        f.wrap = drawn.map_or(f.wrap, |t| t.wrap);
                    }
                }
            }
            // A width's or a height's binding the same way, axis by axis, its
            // fallback the twin's drawn size (§15 D1061).
            if n.size_vars.iter().any(Option::is_some) {
                let fallback = twin.and_then(|t| t.kind.box_size());
                let mut vars = n.size_vars;
                if let Some(size) = n.kind.box_size_mut() {
                    let slots: [&mut f64; 2] = [&mut size.width, &mut size.height];
                    for (k, slot) in slots.into_iter().enumerate() {
                        if let Some(v) = vars[k] {
                            vars[k] = rebind(v, Field::Size);
                            if vars[k].is_none() {
                                *slot = fallback.map_or(*slot, |f| [f.width, f.height][k]);
                            }
                        }
                    }
                }
                n.size_vars = vars;
            }
            // A text's bindings the same way, slot by slot, its fallback the
            // twin's drawn string or number.
            if n.text_vars.iter().any(Option::is_some) {
                let mut vars = n.text_vars;
                for (k, var) in vars.iter_mut().enumerate() {
                    if let Some(v) = *var {
                        *var = rebind(v, text_slot_field(k));
                        if var.is_none()
                            && let Some(t) = twin
                        {
                            copy_text_slot(k, &t.kind, &mut n.kind);
                        }
                    }
                }
                n.text_vars = vars;
            }
            // A visibility's binding the same way, its fallback whether the twin
            // was shown (§15 D1059).
            if let Some(v) = n.visible_var {
                n.visible_var = rebind(v, Field::Visible);
                if n.visible_var.is_none() {
                    n.visible = twin.map_or(n.visible, |t| t.visible);
                }
            }
            // And an opacity's, its fallback the twin's percentage (§15 D1072).
            if let Some(v) = n.opacity_var {
                n.opacity_var = rebind(v, Field::Opacity);
                if n.opacity_var.is_none() {
                    n.opacity = twin.map_or(n.opacity, |t| t.opacity);
                }
            }
            // A kit's mode the copy carries is kept, as its variables are — but
            // one of `doc`'s own kit is that mode itself, or *Inherit*. A mode
            // `doc` lacks maps to its namesake in the collection of the same
            // name, else in the first, else *Inherit*.
            let carry = |m: ModeId| -> Option<ModeId> {
                let carried_kit = carried
                    .tokens
                    .kits
                    .iter()
                    .find_map(|(k, km)| km.mode(m).map(|x| (k.as_str(), x.from)));
                match carried_kit {
                    Some((k, from)) if Some(k) == own => t.mode(from).map(|x| x.id),
                    Some(_) => Some(m),
                    None if t.has_mode(m) => Some(m),
                    None => carried.modes.iter().find(|c| c.id == m).and_then(|c| {
                        t.collections()
                            .iter()
                            .find(|x| x.name == c.collection)
                            .unwrap_or(t.first_collection())
                            .modes
                            .iter()
                            .find(|here| here.name == c.name)
                            .map(|here| here.id)
                    }),
                }
            };
            let mut modes: Vec<ModeId> = Vec::new();
            for &m in &n.modes {
                if let Some(to) = carry(m)
                    && !modes.iter().any(|x| same_collection(t, *x, to))
                {
                    modes.push(to);
                }
            }
            modes.sort();
            n.modes = modes;
            // A width query's modes the same way, each keeping its width; one
            // left with no mode, or over a collection another already queries,
            // goes.
            let mut queries: Vec<Breakpoints> = Vec::new();
            for q in &n.queries {
                let mapped: Breakpoints = q
                    .iter()
                    .filter_map(|(m, w)| Some((carry(*m)?, *w)))
                    .collect();
                let first = mapped.keys().next().copied();
                if let Some(f) = first
                    && !queries
                        .iter()
                        .any(|x| x.keys().next().is_some_and(|k| same_collection(t, *k, f)))
                    && mapped.keys().all(|k| same_collection(t, *k, f))
                {
                    queries.push(mapped);
                }
            }
            n.queries = queries;
            n
        })
        .collect()
}
