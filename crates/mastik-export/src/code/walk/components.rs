//! The walk's components: which instance is a use of its main's component, a
//! component's props, and each component's file.

use super::*;

impl Walk<'_> {
    /// Whether `node` is an instance root that could be written as its
    /// component's use: components are on and it is its own instance's root.
    pub(super) fn use_root(&self, node: &Node) -> bool {
        self.components.is_some()
            && node.link().is_some()
            && component::instance_root(self.doc, node.id()) == Some(node.id())
    }

    /// Whether `node` is written as its component's use: a [`Self::use_root`]
    /// with nothing making it inline.
    pub(super) fn is_use(&self, node: &Node) -> bool {
        self.use_root(node) && self.why_inline(node.id()).is_none()
    }

    /// Why the instance at `root` cannot be a use of its main's component, or
    /// `None` when it can: when every value it differs from its main in is a
    /// property's, up the chain of copies to the main, apart from its root's
    /// size, which its use sets, and its root's mode, which an element around the
    /// use sets.
    pub(super) fn why_inline(&self, root: NodeId) -> Option<String> {
        if let Some(why) = self.inline_memo.borrow().get(&root) {
            return why.clone();
        }
        let why = self.why_inline_uncached(root);
        self.inline_memo.borrow_mut().insert(root, why.clone());
        why
    }

    pub(super) fn why_inline_uncached(&self, root: NodeId) -> Option<String> {
        let doc = self.doc;
        let main = component::main_of(doc, root)?;
        // Asked first: `unwritable` reads what the main holds, so without it a set
        // whose variants hold each other would be asked about without end.
        if self.holds_what_holds_it(root, main) {
            return Some(
                "its component holds the one it sits in, so neither file can come first".into(),
            );
        }
        if let Some(why) = self.unwritable(main) {
            return Some(why);
        }
        const OVERRIDES: &str = "inlined because of overrides; make it a property to keep the link";
        // The root's own mode goes on an element around the use, which a mode
        // the component's root sets itself would override.
        let main_mode = doc.get(main)?.modes();
        if !main_mode.is_empty() && doc.get(root)?.modes() != main_mode {
            return Some(OVERRIDES.into());
        }
        // Each of the document's collections' mode there, its default filled in.
        let in_force = |id: NodeId| -> Vec<Option<mastik_core::ModeId>> {
            doc.variables()
                .collections()
                .iter()
                .map(|c| doc.mode_at(id, c.id))
                .collect()
        };
        if in_force(root) != in_force(main) && self.varies_by_mode(main) {
            return Some(
                "drawn in another mode than its main, whose pictures, strokes, effects, \
                 visibility or content read a variable that changes with the mode"
                    .into(),
            );
        }
        let mut at = root;
        loop {
            let n = doc.get(at)?;
            if n.swap().is_some() {
                return Some(OVERRIDES.into());
            }
            let drift = reset::drift(doc, at);
            if drift.removed + drift.order + drift.local > 0 {
                return Some(OVERRIDES.into());
            }
            // The fields a use can set: those its component's parameters read.
            let mut props: HashSet<(NodeId, PropKind)> = HashSet::new();
            for p in self.params(main).iter() {
                match self.fields(at, &p.kind) {
                    Some(f) => {
                        // A use passes one value; layers of one property that
                        // differ here, one hidden on its own, cannot be it.
                        if !agree(doc, f.iter().copied()) {
                            return Some(OVERRIDES.into());
                        }
                        props.extend(f);
                    }
                    None => return Some(OVERRIDES.into()),
                }
            }
            for id in reset::scope_nodes(doc, at) {
                if id != at
                    && let Some(swap) = doc.get(id)?.swap()
                    && (!props.contains(&(id, PropKind::Swap)) || self.unwritable(swap).is_some())
                {
                    return Some(OVERRIDES.into());
                }
                for o in reset::overrides(doc, id) {
                    use mastik_core::Operation as O;
                    let allowed = match o.reset {
                        O::SetVisible { .. } | O::SetVisibleVar { .. } => {
                            id == at || props.contains(&(id, PropKind::Boolean))
                        }
                        O::SetText { .. } => props.contains(&(id, PropKind::Text)),
                        O::SetSwap { .. } => props.contains(&(id, PropKind::Swap)),
                        // The use sets its clock and plays the timeline around
                        // it; its main's own tracks the component plays.
                        O::SetGeometry { .. } | O::SetModes { .. } | O::SetClock { .. } => id == at,
                        O::SetTracks { .. } => id == at && self.plays_mains_tracks(at),
                        // Code export writes none of these, so the use and an
                        // inlined copy would be the same markup.
                        O::SetReactions { .. } | O::SetExports { .. } => true,
                        // Of a layer's play, code export writes its scroll, pin
                        // and scroll effect, which the component's file would
                        // not carry for one use.
                        O::SetPlay { ref play, .. } => {
                            let mine = doc.get(id)?.play();
                            let effect = match (&mine.scroll_effect, &play.scroll_effect) {
                                (None, None) => true,
                                (Some(a), Some(b)) => {
                                    let frame = a.frame == b.frame
                                        || a.frame.and_then(|f| reset::source_of(doc, f))
                                            == b.frame;
                                    frame && a.from == b.from && a.to == b.to && a.props == b.props
                                }
                                _ => false,
                            };
                            mine.scroll == play.scroll && mine.pin == play.pin && effect
                        }
                        _ => false,
                    };
                    if !allowed {
                        return Some(OVERRIDES.into());
                    }
                }
            }
            let src = reset::source_of(doc, at)?;
            if src == main {
                return None;
            }
            at = src;
        }
    }

    /// Whether the component of `main`, shown by the instance at `root`, is the one
    /// `root` sits in or holds a use of it, through any depth of others. Mains never
    /// hold themselves, but a set is one component and its variants may hold each
    /// other.
    fn holds_what_holds_it(&self, root: NodeId, main: NodeId) -> bool {
        let doc = self.doc;
        let owner = |m: NodeId| variant::owner_of_main(doc, m).unwrap_or(m);
        let Some(around) = doc
            .ancestors(root)
            .find(|a| doc.get(*a).is_some_and(Node::component))
            .map(owner)
        else {
            return false;
        };
        let mut seen = HashSet::new();
        let mut todo = vec![owner(main)];
        while let Some(at) = todo.pop() {
            if at == around {
                return true;
            }
            if !seen.insert(at) {
                continue;
            }
            let inside = mastik_core::build::subtree_nodes(doc, &[at]);
            todo.extend(
                inside
                    .into_iter()
                    .filter(|x| component::instance_root(doc, *x) == Some(*x))
                    .filter_map(|x| component::main_of(doc, x))
                    .map(owner),
            );
        }
        false
    }

    /// Whether the instance root `at` keys only what its main's root keys, apart
    /// from its own tracks on the timeline around it.
    pub(super) fn plays_mains_tracks(&self, at: NodeId) -> bool {
        let doc = self.doc;
        let own = |id: NodeId| -> Vec<_> {
            doc.get(id)
                .map(|n| {
                    n.tracks()
                        .iter()
                        .filter(|t| !t.by_parent)
                        .map(|t| (**t).clone())
                        .collect()
                })
                .unwrap_or_default()
        };
        component::main_of(doc, at).is_some_and(|m| own(m) == own(at))
    }

    /// Why no component can be made from `main`, or `None` when one can.
    pub(super) fn unwritable(&self, main: NodeId) -> Option<String> {
        let doc = self.doc;
        if let Some(set) = variant::set_of(doc, main)
            && variant::find_variant(doc, set, doc.get(main)?.variant()) != Some(main)
        {
            return Some("its variant has the values of another, which is written".into());
        }
        // Every variant is a tree of the component, so each must be a CSS root.
        let trees = self.trees(main).0;
        for t in &trees {
            if self.css_blocker(doc.get(*t)?).is_some() {
                return Some("its main is drawn as a picture".into());
            }
        }
        // A use cannot reach into a picture, which holds the main's values.
        let owner = variant::owner_of_main(doc, main).unwrap_or(main);
        let mut bound: HashMap<NodeId, Vec<PropKind>> = HashMap::new();
        for p in doc.get(owner)?.props() {
            for b in &p.bound {
                bound.entry(*b).or_default().push(p.kind);
            }
        }
        for t in &trees {
            for c in doc.get(*t)?.children() {
                if self.pictures_bound(*c, &bound) {
                    return Some("its main draws a property's layer as a picture".into());
                }
            }
            // The component reads a property's default off one layer and draws
            // every layer bound to it so.
            let inside = mastik_core::build::subtree_nodes(doc, &[*t]);
            for p in doc.get(owner)?.props() {
                let held = inside
                    .iter()
                    .filter(|id| p.bound.contains(id))
                    .map(|id| (*id, p.kind));
                if !agree(doc, held) {
                    return Some(format!(
                        "the layers its property “{}” is bound to differ in its main",
                        p.name
                    ));
                }
            }
        }
        None
    }

    /// Whether the layer at `id`, or one under it written as it is, is a picture
    /// holding a layer a property is `bound` to — but for a boolean on the
    /// picture itself, which shows the picture's element.
    pub(super) fn pictures_bound(
        &self,
        id: NodeId,
        bound: &HashMap<NodeId, Vec<PropKind>>,
    ) -> bool {
        let doc = self.doc;
        let Some(n) = doc.get(id) else {
            return false;
        };
        // A use is its own component's to write.
        if self.is_use(n) {
            return false;
        }
        if self.css_blocker(n).is_none() {
            return n.children().iter().any(|c| self.pictures_bound(*c, bound));
        }
        let shows = bound
            .get(&id)
            .is_some_and(|k| k.iter().all(|k| *k == PropKind::Boolean));
        let mut under = vec![id];
        while let Some(at) = under.pop() {
            if (at != id || !shows) && bound.contains_key(&at) {
                return true;
            }
            under.extend(doc.get(at).map(Node::children).unwrap_or_default());
        }
        false
    }

    /// Whether a component written from `main` in its own mode would draw wrong
    /// in another: a picture reading a variable that changes with the mode, which
    /// the picture bakes, or a layer whose stroke, effects, visibility or content
    /// read one, which decide what CSS is written rather than a `var()` in it.
    pub(super) fn varies_by_mode(&self, main: NodeId) -> bool {
        let doc = self.doc;
        let varies =
            |vars: &[Option<VarId>]| vars.iter().flatten().any(|v| tokens::varies(doc, *v));
        let mut under: Vec<(NodeId, bool)> =
            self.trees(main).0.into_iter().map(|t| (t, false)).collect();
        while let Some((at, pictured)) = under.pop() {
            let Some(n) = doc.get(at) else { continue };
            let pictured = pictured || self.css_blocker(n).is_some();
            if varies(&deciding_vars(n, pictured)) {
                return true;
            }
            under.extend(n.children().iter().map(|c| (*c, pictured)));
        }
        false
    }

    /// Whether the picture at `id`, inside the window frame, bakes a value the
    /// window's width would change: one of its layers reads a variable that
    /// resolves otherwise in another mode of the collection picked by width,
    /// with no layer between pinning that collection's mode.
    pub(super) fn picture_follows_width(&self, id: NodeId) -> bool {
        let doc = self.doc;
        let t = doc.variables();
        let (Some(window), Some(c)) = (self.window, t.by_width()) else {
            return false;
        };
        let mut at = Some(id);
        while let Some(a) = at.filter(|a| *a != window) {
            let Some(n) = doc.get(a) else { return false };
            if n.modes().iter().any(|m| c.has(*m)) {
                return false;
            }
            at = n.parent();
        }
        if at.is_none() {
            return false;
        }
        let set: Vec<ModeId> = doc
            .modes_at(id)
            .into_iter()
            .filter(|m| !c.has(*m))
            .collect();
        let differs = |var: VarId| {
            let mut values = c.modes.iter().map(|m| {
                let mut s = set.clone();
                s.push(m.id);
                t.resolve_at(var, &s)
            });
            let first = values.next();
            values.any(|v| Some(v) != first)
        };
        mastik_core::build::subtree_nodes(doc, &[id])
            .into_iter()
            .filter_map(|at| doc.get(at))
            .any(|n| deciding_vars(n, true).into_iter().flatten().any(differs))
    }

    /// The trees the component made from `main` draws — its set's variants, the
    /// first of any that share their values, or the main alone — and its default:
    /// the set's default variant, else the main.
    pub(super) fn trees(&self, main: NodeId) -> (Vec<NodeId>, NodeId) {
        let doc = self.doc;
        let Some(set) = variant::set_of(doc, main) else {
            return (vec![main], main);
        };
        let mut seen = HashSet::new();
        let trees: Vec<NodeId> = variant::variants(doc, set)
            .into_iter()
            .filter(|v| seen.insert(doc.get(*v).map(|n| n.variant().to_vec())))
            .collect();
        let default = mastik_core::kit::default_variant(doc, set)
            .filter(|d| trees.contains(d))
            .unwrap_or(main);
        (trees, default)
    }

    /// Property `p`'s default: its value on the default tree, where it reaches it.
    pub(super) fn prop_default(&self, p: &Property, default: NodeId) -> Option<PropValue> {
        let doc = self.doc;
        let b = p
            .bound
            .iter()
            .find(|b| under(doc, **b, default))
            .or(p.bound.first())?;
        variant::field_value(doc, *b, p.kind)
    }

    /// The main a swap property's slots show, when the property can be a prop:
    /// every slot it is bound to shows that main, as a use setting nothing.
    pub(super) fn swap_default(&self, p: &Property) -> Option<NodeId> {
        let doc = self.doc;
        let mut shown = None;
        for b in &p.bound {
            let m = component::main_of(doc, *b)?;
            if shown.is_some_and(|s| s != m)
                || component::instance_root(doc, *b) != Some(*b)
                || self.why_inline(*b).is_some()
                || !self.differences(*b).is_empty()
            {
                return None;
            }
            shown = Some(m);
        }
        shown
    }

    /// The parameters of the component made from `main`: its set's variant
    /// properties, its boolean and text properties, its swap properties that a
    /// use can set, and the parameters of each nested instance it shows,
    /// forwarded under the slot's name.
    pub(super) fn params(&self, main: NodeId) -> Rc<Vec<Param>> {
        let owner = variant::owner_of_main(self.doc, main).unwrap_or(main);
        if let Some(p) = self.params_memo.borrow().get(&owner) {
            return p.clone();
        }
        let p = Rc::new(self.params_uncached(main));
        self.params_memo.borrow_mut().insert(owner, p.clone());
        p
    }

    pub(super) fn params_uncached(&self, main: NodeId) -> Vec<Param> {
        let doc = self.doc;
        let owner_id = variant::owner_of_main(doc, main).unwrap_or(main);
        let Some(owner) = doc.get(owner_id) else {
            return Vec::new();
        };
        let (trees, default) = self.trees(main);
        // What a component's props object already holds.
        let mut taken: HashSet<String> = ["className", "key", "ref", "children"]
            .map(String::from)
            .into();
        let mut out = Vec::new();
        let default_values = doc.get(default).map(Node::variant).unwrap_or_default();
        for (i, (vp, d)) in owner
            .set()
            .map(|s| s.props.as_slice())
            .unwrap_or_default()
            .iter()
            .zip(default_values)
            .enumerate()
        {
            out.push(Param {
                code: unique(prop_name(&vp.name), &mut taken),
                kind: ParamKind::Choice(i),
                ty: Ty::Union(vp.values.clone()),
                default: Some(PropValue::Text(d.clone())),
            });
        }
        for p in owner.props() {
            let (ty, value) = match p.kind {
                PropKind::Boolean => (Ty::Bool, self.prop_default(p, default)),
                PropKind::Text => (Ty::Text, self.prop_default(p, default)),
                PropKind::Swap => (Ty::Component, self.swap_default(p).map(PropValue::Swap)),
                // No parameter: a use showing another picture is an override,
                // and inlined (`why_inline`).
                PropKind::Nested | PropKind::Image => continue,
            };
            let Some(value) = value else { continue };
            out.push(Param {
                code: unique(prop_name(&p.name), &mut taken),
                kind: ParamKind::Prop(p.id, p.kind),
                ty,
                default: Some(value),
            });
        }
        // The shown slots, by name path, in every tree.
        let Some(showing) = owner.props().iter().find(|p| p.kind == PropKind::Nested) else {
            return out;
        };
        let mut keys: Vec<(NamePath, Vec<NodeId>)> = Vec::new();
        for b in &showing.bound {
            let Some(t) = trees.iter().find(|t| under(doc, *b, **t)) else {
                continue;
            };
            let key = name_path(doc, *t, *b);
            match keys.iter_mut().find(|(k, _)| *k == key) {
                Some((_, slots)) => slots.push(*b),
                None => keys.push((key, vec![*b])),
            }
        }
        let swapped: HashSet<NodeId> = owner
            .props()
            .iter()
            .filter(|p| p.kind == PropKind::Swap)
            .flat_map(|p| p.bound.iter().copied())
            .collect();
        'keys: for (key, slots) in keys {
            // Every slot at the path a use this component can make, of one
            // component, and none of them a swap property's, whose component
            // the use chooses.
            let mut inner_owner = None;
            for s in &slots {
                let Some(m) = component::main_of(doc, *s) else {
                    continue 'keys;
                };
                let o = variant::owner_of_main(doc, m).unwrap_or(m);
                if inner_owner.is_some_and(|i| i != o)
                    || swapped.contains(s)
                    || self.why_inline(*s).is_some()
                {
                    continue 'keys;
                }
                inner_owner = Some(o);
            }
            let (Some(inner_owner), Some(first)) = (inner_owner, slots.first()) else {
                continue;
            };
            let slot_name = doc.get(*first).map(Node::name).unwrap_or_default();
            let inner = component::main_of(doc, *first).map(|m| self.params(m));
            for (j, ip) in inner.iter().flat_map(|p| p.iter()).enumerate() {
                out.push(Param {
                    code: unique(prop_name(&format!("{slot_name} {}", ip.code)), &mut taken),
                    kind: ParamKind::Forward {
                        key: key.clone(),
                        owner: inner_owner,
                        inner: j,
                    },
                    ty: ip.ty.clone(),
                    default: None,
                });
            }
        }
        out
    }

    /// The value parameter `kind` reads on the instance at `root`, or `None`
    /// where it reaches nothing there.
    pub(super) fn read(&self, root: NodeId, kind: &ParamKind) -> Option<PropValue> {
        let doc = self.doc;
        match kind {
            ParamKind::Choice(i) => {
                let main = component::main_of(doc, root)?;
                doc.get(main)?
                    .variant()
                    .get(*i)
                    .map(|v| PropValue::Text(v.clone()))
            }
            ParamKind::Prop(item, k) => {
                let props = variant::instance_properties(doc, root);
                let p = props.iter().find(|p| p.id == *item)?;
                let c = *variant::counterparts(doc, root, p).first()?;
                variant::field_value(doc, c, *k)
            }
            ParamKind::Forward { key, owner, inner } => {
                let copy = self.shown_copy(root, key)?;
                let m = component::main_of(doc, copy)?;
                if variant::owner_of_main(doc, m).unwrap_or(m) != *owner {
                    return None;
                }
                let kind = self.params(m).get(*inner)?.kind.clone();
                self.read(copy, &kind)
            }
        }
    }

    /// The value the instance at `root` draws for parameter `p` when its use
    /// passes nothing: the default, or for a forwarded one, its slot's value in
    /// the tree the instance shows.
    pub(super) fn expected(&self, root: NodeId, p: &Param) -> Option<PropValue> {
        match &p.kind {
            ParamKind::Forward { key, inner, .. } => {
                let tree = component::main_of(self.doc, root)?;
                let slot = at_name_path(self.doc, tree, key)?;
                let m = component::main_of(self.doc, slot)?;
                let kind = self.params(m).get(*inner)?.kind.clone();
                self.read(slot, &kind)
            }
            _ => p.default.clone(),
        }
    }

    /// The fields parameter `kind` reads on the instance at `root`, which its
    /// use sets rather than overriding, or `None` when the instance holds a
    /// value the parameter cannot say: a shown copy swapped to another
    /// component.
    pub(super) fn fields(&self, root: NodeId, kind: &ParamKind) -> Option<Vec<(NodeId, PropKind)>> {
        let doc = self.doc;
        match kind {
            // The instance's own variant is its link, never an override.
            ParamKind::Choice(_) => Some(Vec::new()),
            ParamKind::Prop(item, k) => {
                let props = variant::instance_properties(doc, root);
                let Some(p) = props.iter().find(|p| p.id == *item) else {
                    return Some(Vec::new());
                };
                Some(
                    variant::counterparts(doc, root, p)
                        .into_iter()
                        .map(|c| (c, *k))
                        .collect(),
                )
            }
            ParamKind::Forward { key, owner, inner } => {
                let Some(copy) = self.shown_copy(root, key) else {
                    return Some(Vec::new());
                };
                let m = component::main_of(doc, copy)?;
                if variant::owner_of_main(doc, m).unwrap_or(m) != *owner {
                    return None;
                }
                let kind = self.params(m).get(*inner)?.kind.clone();
                let mut f = self.fields(copy, &kind)?;
                // A shown copy's variant switch is a swap within its set.
                if matches!(kind, ParamKind::Choice(_)) {
                    f.push((copy, PropKind::Swap));
                }
                Some(f)
            }
        }
    }

    /// The copy of the slot at `key` that the instance at `root` shows.
    pub(super) fn shown_copy(&self, root: NodeId, key: &[(String, usize)]) -> Option<NodeId> {
        variant::shown_nested(self.doc, root)
            .into_iter()
            .find(|s| s.path.len() == 1 && s.key == key)
            .map(|s| s.copy)
    }

    /// What the instance at `root` sets apart from what its component draws by
    /// default, by parameter index.
    pub(super) fn differences(&self, root: NodeId) -> Vec<(usize, PropValue)> {
        let Some(main) = component::main_of(self.doc, root) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for (i, p) in self.params(main).iter().enumerate() {
            if let Some(v) = self.read(root, &p.kind)
                && Some(&v) != self.expected(root, p).as_ref()
            {
                out.push((i, v));
            }
        }
        out
    }

    /// `v` as an argument, making the component a swap's value names.
    pub(super) fn arg(&mut self, v: PropValue) -> Arg {
        match v {
            PropValue::Boolean(b) => Arg::Bool(b),
            PropValue::Text(t) => Arg::Text(t),
            PropValue::Swap(m) => Arg::Component(self.component(m).name),
            // Never a parameter's value (`params`); its id, should one arrive.
            PropValue::Image(id) => Arg::Text(id.0),
        }
    }

    /// The instance at `node` as a use of its main's component, placed as `place`
    /// says, with the variant and the properties it sets apart from the defaults.
    pub(super) fn instance(&mut self, node: &Node, place: Place) -> Element {
        let doc = self.doc;
        let main = component::main_of(doc, node.id()).expect("checked by why_inline");
        let sig = self.component(main);
        let kind = self.res.used_kind_of(node).clone();
        let mut el = Element::new(
            "div",
            self.file.classes.mint(node.name(), kind.default_name()),
        );
        let bx = self.box_rect(node);
        let placed = self.place(&mut el, node, &kind, bx, place);
        let mut args = Vec::new();
        match self.file.forwards.get(&node.id()).cloned() {
            // A shown slot passes on the main's own parameters, its value where
            // it differs standing in for one left unset.
            Some(forwarded) => {
                for f in forwarded {
                    let fallback = f.fallback.map(|v| Box::new(self.arg(v)));
                    let var = Arg::Var {
                        name: f.outer,
                        component: f.ty == Ty::Component,
                        fallback,
                    };
                    args.push((f.inner, var));
                }
            }
            None => {
                for (i, v) in self.differences(node.id()) {
                    let arg = self.arg(v);
                    args.push((sig.params[i].code.clone(), arg));
                }
            }
        }
        let slot = self
            .file
            .bound
            .get(&node.id())
            .filter(|b| b.kind == PropKind::Swap)
            .map(|b| b.name.clone());
        el.instance = Some(Instance {
            component: sig.name,
            args,
            slot,
        });
        // `why_inline` let a root's own mode through only where the main sets none.
        let main_modes = doc.get(main).map(Node::modes).unwrap_or_default();
        let own = node
            .modes()
            .iter()
            .copied()
            .filter(|m| !main_modes.contains(m));
        // Set last: making a component argument walks other trees.
        self.placed = Some(placed);
        match self.tokens.modes_attr(own) {
            Some(mode) => {
                let mode = mode.to_string();
                // A use of a main with width queries marks its own pin
                // `data-pin` too: it beats the queries, as a pin on the instance
                // does on the canvas (`Tokens::query_blocks`), where a mode
                // inherited from around does not.
                let pin = doc
                    .get(main)
                    .is_some_and(|m| !m.queries().is_empty())
                    .then(|| mode.clone());
                let mut around = self.with_mode(el, mode);
                if let Some(pin) = pin {
                    around.attrs.push(("data-pin", pin));
                }
                around
            }
            None => el,
        }
    }

    /// `used` inside an element that draws no box and sets `mode`: a component
    /// use writes no attributes of its own.
    pub(super) fn with_mode(&mut self, used: Element, mode: String) -> Element {
        let mut around = self.around(used, "mode");
        around.attrs.push(("data-mode", mode));
        around
    }

    /// `used` inside an element of class `name` that draws no box.
    pub(super) fn around(&mut self, used: Element, name: &str) -> Element {
        let mut around = Element::new("div", self.file.classes.mint(name, name));
        around.set("display", "contents");
        around.children.push(Child::Element(Box::new(used)));
        around
    }

    /// The component written from `main`, or from the set it is a variant of,
    /// made the first time it is asked for.
    pub(super) fn component(&mut self, main: NodeId) -> Signature {
        let doc = self.doc;
        let owner_id = variant::owner_of_main(doc, main).unwrap_or(main);
        let comps = self.components.as_mut().expect("components are on");
        if let Some(sig) = comps.by_owner.get(&owner_id) {
            return sig.clone();
        }
        let owner = doc.get(owner_id).expect("a main in the document");
        let name = unique_file(component_name(owner.name()), "Component", &mut comps.names);
        // A kit's components go in a folder named for the kit.
        let dir = match owner.origin() {
            None => "components".to_string(),
            Some(o) => {
                if !comps.kit_dirs.contains_key(&o.kit) {
                    let named = o.name.clone().or_else(|| {
                        let kits = doc.variables().kits();
                        kits.get(&o.kit).and_then(|k| k.name.clone())
                    });
                    let mut taken = comps
                        .kit_dirs
                        .values()
                        .map(|d| d.to_ascii_lowercase())
                        .collect();
                    let folder = unique_file(
                        component_name(named.as_deref().unwrap_or("Kit")),
                        "Kit",
                        &mut taken,
                    );
                    comps.kit_dirs.insert(o.kit.clone(), folder);
                }
                format!("components/{}", comps.kit_dirs[&o.kit])
            }
        };
        let params = self.params(main);
        let sig = Signature {
            name: name.clone(),
            params: params.clone(),
        };
        let comps = self.components.as_mut().expect("components are on");
        comps.by_owner.insert(owner_id, sig.clone());

        // The defaults as arguments, which makes the components they name first,
        // so they are written before this one.
        let mut props = Vec::new();
        for p in params.iter() {
            let default = p.default.clone().map(|v| self.arg(v));
            props.push((p.code.clone(), p.ty.clone(), default));
        }

        let (trees, default) = self.trees(main);
        let mut bound = HashMap::new();
        let mut forwards: HashMap<NodeId, Vec<_>> = HashMap::new();
        for p in params.iter() {
            match &p.kind {
                ParamKind::Prop(item, kind) => {
                    let Some(prop) = owner.props().iter().find(|q| q.id == *item) else {
                        continue;
                    };
                    for b in &prop.bound {
                        let styled = match doc.get(*b).map(Node::kind) {
                            Some(NodeKind::Text { content, spans, .. }) => {
                                content.contains('\n') || !spans.is_empty()
                            }
                            _ => false,
                        };
                        bound.insert(
                            *b,
                            BoundProp {
                                name: p.code.clone(),
                                kind: *kind,
                                styled,
                            },
                        );
                    }
                }
                ParamKind::Forward { key, inner, .. } => {
                    for t in &trees {
                        let Some(slot) = at_name_path(doc, *t, key) else {
                            continue;
                        };
                        let Some(m) = component::main_of(doc, slot) else {
                            continue;
                        };
                        let Some(ip) = self.params(m).get(*inner).cloned() else {
                            continue;
                        };
                        let fallback = self
                            .differences(slot)
                            .into_iter()
                            .find(|(i, _)| i == inner)
                            .map(|(_, v)| v);
                        forwards.entry(slot).or_default().push(Forwarded {
                            inner: ip.code,
                            outer: p.code.clone(),
                            ty: p.ty.clone(),
                            fallback,
                        });
                    }
                }
                ParamKind::Choice(_) => {}
            }
        }

        // A set's interaction state: its place, rest's value, the ties, the
        // element, and the prop forcing a state, which loses its default.
        let marked = owner.set().and_then(|vs| {
            let at = vs.interaction()?;
            let rest = variant::rest_value(doc, owner_id, at)?;
            let p = params
                .iter()
                .position(|p| matches!(p.kind, ParamKind::Choice(i) if i == at))?;
            let element = variant::root_element(doc, owner_id);
            Some((at, rest, vs.props[at].states.clone(), element, p))
        });
        let mut live = None;
        if let Some((_, rest, ties, element, p)) = &marked {
            // Every root holds the set's one element, and one address: the
            // default's, else the first another root holds. Roots linking apart
            // are reported, since a component's `<a>` has one.
            let hrefs: Vec<&str> = [&default]
                .into_iter()
                .chain(trees.iter().filter(|t| **t != default))
                .filter_map(|t| doc.get(*t))
                .map(|n| n.href())
                .filter(|h| !h.is_empty())
                .collect();
            let href = hrefs.first().copied().unwrap_or_default().to_string();
            if *element == RootElement::Link && hrefs.iter().any(|h| *h != href) {
                self.report.approximate(format!(
                    "{name}: its variants link to different addresses, written with “{href}”"
                ));
            }
            props[*p].2 = None;
            let mut taken: HashSet<String> = props.iter().map(|(c, _, _)| c.clone()).collect();
            taken.extend(["className", "key", "ref", "children"].map(String::from));
            let disabled = unique("disabled".into(), &mut taken);
            let spread = unique("rest".into(), &mut taken);
            props.push((disabled.clone(), Ty::Bool, Some(Arg::Bool(false))));
            live = Some(Live {
                prop: params[*p].code.clone(),
                rest: rest.clone(),
                spread,
                disabled,
                disabled_value: ties
                    .iter()
                    .find(|(_, s)| **s == Interaction::Disabled)
                    .map(|(v, _)| v.clone()),
                element: *element,
                href,
            });
        }

        // One file's classes across every variant's tree.
        // A component is its own file: nothing around its use, and no main yet.
        let outer = std::mem::replace(
            &mut self.file,
            FileCtx {
                classes: Classes::reserving(self.text_names.values()),
                bound,
                forwards,
                ..FileCtx::default()
            },
        );
        // The property this component's root sets once switched, which gates
        // the wait of every variant that waits for the switch.
        let switched_by = format!("--m-switched-{}", super::dom::slug(&name));
        let mut waits = false;
        // How a *Change state* switches between the set's variants.
        let switch = owner
            .set()
            .and_then(|_| motion::state_transition(doc, owner_id));
        let switch_ms = switch.map_or(0, |(t, _)| motion::transition_timing(&t).0);
        let mut bodies = Vec::new();
        // The default's tree is walked first, so its classes take the plain
        // names, and moved last, where it is the fallback.
        for t in [&default]
            .into_iter()
            .chain(trees.iter().filter(|t| **t != default))
        {
            let Some(node) = doc.get(*t) else { continue };
            // Each variant's tree is drawn alone, so each may hold the main. A
            // marked set's button or link root is written by `as_element`, but
            // what it is still bars what may sit inside it; any other element
            // is written here, as an unmarked root's is.
            self.file.main_written = false;
            self.file.shown = Some(*t);
            // The default shows on load and an interaction state at once, as
            // the player switches them, with no transition to wait for.
            let after = mastik_core::keying::timeline_of(doc, *t).start
                != mastik_core::motion::Start::WithTransition;
            let state = marked.as_ref().is_some_and(|(at, _, ties, ..)| {
                node.variant()
                    .get(*at)
                    .is_some_and(|v| ties.contains_key(v))
            });
            self.file.switch = match *t != default && after && !state && switch_ms > 0 {
                true => {
                    waits = true;
                    Some((switch_ms, switched_by.clone()))
                }
                false => None,
            };
            let element = match &marked {
                Some(_) => variant::root_element(doc, owner_id)
                    .element()
                    .or_else(|| self.element_of(node)),
                None => self.element_of(node),
            };
            self.file.inside.extend(element);
            let mut root = self.css_element(node, Place::Root);
            if let Some(placed) = self.placed.take() {
                self.animate(&mut root, node, placed, false);
            }
            self.file.inside.clear();
            if let Some(e) = element.filter(|e| marked.is_none() || !e.interactive()) {
                self.write_element(&mut root, node, e);
            }
            root.takes_class = true;
            let when = match *t == default {
                true => Vec::new(),
                false => params
                    .iter()
                    .filter_map(|p| match p.kind {
                        ParamKind::Choice(i) => {
                            let value = node.variant().get(i)?.clone();
                            Some(match &marked {
                                // Unset, the browser decides: read as rest.
                                Some((at, rest, ties, ..)) if *at == i => {
                                    let plain: Vec<String> = owner
                                        .set()
                                        .map(|vs| vs.props[i].values.clone())
                                        .unwrap_or_default()
                                        .into_iter()
                                        .filter(|v| v != rest && !ties.contains_key(v))
                                        .collect();
                                    (super::dom::state_prop(&p.code, rest, &plain), value)
                                }
                                _ => (p.code.clone(), value),
                            })
                        }
                        _ => None,
                    })
                    .collect(),
            };
            bodies.push(super::states::Body {
                when,
                values: node.variant().to_vec(),
                tree: root,
            });
        }
        bodies.rotate_left(1);
        // Every tree's layers keyed as the default's counterparts.
        if let Some((last, others)) = bodies.split_last_mut() {
            for b in others {
                super::merge::pair(&last.tree, &mut b.tree);
            }
        }
        let mut bodies = match &marked {
            Some((at, rest, ties, _, p)) => {
                let m = super::states::Marked {
                    component: &name,
                    prop: &params[*p].code,
                    at: *at,
                    rest,
                    ties,
                };
                super::states::write(bodies, &m, &mut self.file.classes, &mut self.report)
            }
            None => {
                let whens: Vec<When> = bodies.iter().map(|b| b.when.clone()).collect();
                let bodies = bodies.into_iter().map(|b| (b.when, b.tree)).collect();
                let merged = super::merge::merge(bodies);
                let joined: Vec<When> = whens
                    .into_iter()
                    .filter(|w| !merged.apart.iter().any(|(a, _)| a == w))
                    .collect();
                let mut bodies = merged.bodies;
                if let Some((_, one)) = bodies.last_mut() {
                    motion::split_roots(one, &joined, &mut self.file.classes);
                }
                bodies
            }
        };
        // A switch between merged variants is a CSS transition; one to a tree
        // of its own jumps.
        if let Some((timing, mixed)) = switch {
            let (ms, ease) = motion::transition_timing(&timing);
            if let Some((_, one)) = bodies.last_mut() {
                motion::write_transitions(one, ms, &ease);
            }
            for (when, _) in &bodies[..bodies.len().saturating_sub(1)] {
                let values: Vec<&str> = when.iter().map(|(_, v)| v.as_str()).collect();
                self.report.motion(format!(
                    "{name} · {}: it keeps a tree of its own, so a switch to it jumps",
                    values.join(", ")
                ));
            }
            if mixed {
                self.report.motion(format!(
                    "{name}: its Change state actions switch with different timing; written \
                     with the first's, {ms} ms"
                ));
            }
        }
        if let Some(mut live) = live {
            // Interactive content cannot nest: a root holding a button, a link
            // or a marked Plain root, which takes focus, is written as Plain.
            let comps = self.components.as_ref().expect("components are on");
            let mut nested = None;
            for (_, root) in &bodies {
                root.each(&mut |e| {
                    if let Some(i) = &e.instance
                        && nested.is_none()
                    {
                        if comps.interactive.contains(&i.component) {
                            nested = Some((i.component.clone(), "is interactive"));
                        } else if comps.focusable.contains(&i.component) {
                            nested = Some((i.component.clone(), "takes focus"));
                        }
                    }
                });
            }
            if let Some((inner, why)) = nested.filter(|_| live.element != RootElement::Plain) {
                self.report.approximate(format!(
                    "{name}: it holds a {inner}, which {why}, so it is written as Plain"
                ));
                live.element = RootElement::Plain;
            }
            let comps = self.components.as_mut().expect("components are on");
            match live.element {
                RootElement::Plain => comps.focusable.insert(name.clone()),
                _ => comps.interactive.insert(name.clone()),
            };
            for (_, root) in &mut bodies {
                as_element(root, &live);
            }
        } else if doc
            .get(default)
            .and_then(Node::element)
            .is_some_and(HtmlElement::interactive)
        {
            let comps = self.components.as_mut().expect("components are on");
            comps.interactive.insert(name.clone());
        }
        if waits {
            let choices: Vec<String> = params
                .iter()
                .filter(|p| matches!(p.kind, ParamKind::Choice(_)))
                .map(|p| p.code.clone())
                .collect();
            for (_, root) in &mut bodies {
                root.switched = Some((switched_by.clone(), choices.clone()));
            }
        }
        self.file = outer;

        // Pushed once finished, so after the components it uses.
        let comps = self.components.as_mut().expect("components are on");
        comps.list.push(Component {
            name,
            dir,
            bodies,
            props,
        });
        sig
    }
}

/// The layers from below `top` down to `id`, each as its name and which sibling
/// of that name it is: how the model matches a shown slot across a set's
/// variants and an instance's copies (`variant::ShownNested::key`).
fn name_path(doc: &Document, top: NodeId, id: NodeId) -> Vec<(String, usize)> {
    let mut steps = Vec::new();
    for n in doc.self_and_ancestors(id).filter_map(|a| doc.get(a)) {
        if n.id() == top {
            steps.reverse();
            return steps;
        }
        steps.push(name_step(doc, n));
    }
    Vec::new()
}

/// The layer below `top` at `path`, [`name_path`]'s inverse.
fn at_name_path(doc: &Document, top: NodeId, path: &[(String, usize)]) -> Option<NodeId> {
    let mut at = top;
    for (name, k) in path {
        at = doc
            .get(at)?
            .children()
            .iter()
            .copied()
            .filter(|c| doc.get(*c).is_some_and(|c| c.name() == name))
            .nth(*k)?;
    }
    Some(at)
}

/// The variables `n` reads that decide what CSS is written for it — its
/// visibility, content, stroke widths and effects — and, when it is `pictured`,
/// every one it reads, which the picture bakes.
fn deciding_vars(n: &Node, pictured: bool) -> Vec<Option<VarId>> {
    let paint = n.paint();
    let mut out: Vec<Option<VarId>> = vec![n.visible_var(), n.text_vars()[0]];
    out.extend(paint.strokes.iter().map(|s| s.width_var));
    out.extend(n.effects().iter().flat_map(|e| e.vars));
    if pictured {
        out.push(n.opacity_var());
        out.extend(&n.text_vars()[1..]);
        out.extend(n.item().limit_vars);
        out.extend(n.size_vars());
        out.extend(n.corner_vars());
        out.extend(n.spacing_vars());
        for b in paint
            .fills
            .iter()
            .map(|f| &f.brush)
            .chain(paint.strokes.iter().map(|s| &s.brush))
        {
            if let BrushSource::Bound { var, .. } = b {
                out.push(Some(*var));
            }
        }
    }
    out
}

/// `"Show icon"` → `showIcon`; a reserved word gets `Prop` after it.
fn prop_name(name: &str) -> String {
    let mut out = String::new();
    for (i, w) in words(name).iter().enumerate() {
        let mut c = w.chars();
        let Some(f) = c.next() else { continue };
        if i == 0 {
            out.push(f.to_ascii_lowercase());
            out.push_str(c.as_str());
        } else {
            out.push(f.to_ascii_uppercase());
            out.push_str(c.as_str());
        }
    }
    if out.is_empty() {
        out.push_str("prop");
    } else if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'p');
    }
    const RESERVED: &[&str] = &[
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "debugger",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "function",
        "if",
        "import",
        "in",
        "instanceof",
        "new",
        "null",
        "return",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "typeof",
        "var",
        "void",
        "while",
        "with",
        "yield",
        "let",
        "static",
        "await",
        // Reserved in strict code, which every ES module is.
        "implements",
        "interface",
        "package",
        "private",
        "protected",
        "public",
        "arguments",
        "eval",
        "style",
        "is",
        "slot",
        // The CSS module every React component imports its classes as.
        "styles",
    ];
    if RESERVED.contains(&out.as_str()) {
        out.push_str("Prop");
    }
    out
}

/// Whether the layers of one property each hold the same value of its field,
/// as one prop or one default can say.
fn agree(doc: &Document, fields: impl IntoIterator<Item = (NodeId, PropKind)>) -> bool {
    let mut values = fields
        .into_iter()
        .map(|(id, k)| variant::field_value(doc, id, k));
    let Some(first) = values.next() else {
        return true;
    };
    values.all(|v| v == first)
}
