//! The walk's motion: what a layer plays, its scroll effects and its screen's timeline.

use super::*;

impl Walk<'_> {
    /// Writes what `node` plays on its screen's timeline onto its element `el`,
    /// drawn as `placed`: the transform split for its offsets, every absolute
    /// field through its custom property, and one animation per track. A
    /// `used` instance is a component's use: its main's tracks on its
    /// root are the component's, and a use wrapped in an element of its own
    /// sets only the clock.
    pub(super) fn animate(&mut self, el: &mut Element, node: &Node, placed: Placed, used: bool) {
        use mastik_core::motion::Property;
        let doc = self.doc;
        let scope = motion::scope(doc, node, self.file.shown);
        let who = format!("{} {}", kind_word(node), label(node));
        if let Some(why) = &scope.left_out {
            self.report.motion(format!("{who}: {why}"));
        }
        // An instance root sets the clock its inside plays its main's timeline on.
        let root = component::instance_root(doc, node.id()) == Some(node.id());
        let trigger = component::main_of(doc, node.id())
            .filter(|_| root)
            .and_then(|m| {
                let own = self.trigger(m)?;
                let set = used.then(|| motion::set_trigger_name(doc, m)).flatten();
                Some(set.unwrap_or(own))
            });
        let trigger = trigger.as_deref();
        let sets_clock =
            root && motion::instance_clock(doc, node.id(), self.file.shown, used, trigger)
                .is_some_and(|decls| {
                    for (p, v) in decls {
                        el.set(p, v);
                    }
                    true
                });
        if sets_clock {
            let screen = self.counted(node.id());
            self.count(screen, 0, 1);
        }
        // A use of a main following the scroll names the scroller above it,
        // on its axis, which every layer inside reads.
        if root && let Some(scroller) = motion::use_scroller(doc, node.id()) {
            let timeline = match scroller {
                Some(f) => motion::scroll_timeline_name(doc, f),
                None => Some("scroll(root block)".into()),
            };
            if let Some(t) = timeline {
                el.set("--m-scroll", t);
            }
        }
        // An in-view main's root names the view timeline the layers inside it
        // read: a use written inline, or the main written as its component.
        let in_view = |main: NodeId| {
            doc.get(main)
                .and_then(Node::timeline)
                .is_some_and(|t| matches!(t.drive, mastik_core::motion::Drive::View(_)))
        };
        let names_view = match (root, self.file.shown) {
            (true, _) if !used => component::main_of(doc, node.id()),
            (_, Some(shown)) if shown == node.id() => Some(shown),
            _ => None,
        };
        if let Some(main) = names_view.filter(|m| in_view(*m)) {
            let name = motion::view_timeline_name(doc, main);
            el.set("view-timeline", format!("{name} block"));
        }
        // And the trigger its layers start on, in scope for them alone, so two
        // uses each start on their own; a component's file names its set's beside.
        if let Some(main) = names_view
            && let Some(own) = self.trigger(main)
        {
            let from = px(mastik_core::motion::SHOWS_PX);
            let set = (self.file.shown == Some(main))
                .then(|| motion::set_trigger_name(doc, main))
                .flatten();
            let names: Vec<String> = [Some(own), set].into_iter().flatten().collect();
            let each = names
                .iter()
                .map(|name| format!("{name} view(block) entry {from} exit 100%"));
            el.set("timeline-trigger", each.collect::<Vec<_>>().join(", "));
            el.set("trigger-scope", names.join(", "));
        }
        let Some(screen) = scope.screen else { return };
        if used && (scope.screen == Some(node.id()) || el.instance.is_none()) {
            // The use's placement wins over its root's own rule, so it carries
            // the offsets the component's root animates.
            let keyed = |p: Property| scope.tracks.iter().any(|t| t.property == p);
            if scope.screen == Some(node.id()) && el.instance.is_some() {
                motion::write_transform(el, None, keyed, |_| false);
            }
            if el.instance.is_none() && scope.screen != Some(node.id()) {
                self.report.motion(format!(
                    "{who}: its use sits in an element of its own (for its mode or its \
                     visibility), so its own keys are left out"
                ));
            }
            return;
        }
        let timeline_of = |owner: NodeId| {
            doc.get(owner)
                .and_then(Node::timeline)
                .copied()
                .filter(|t| t.check().is_ok())
                .unwrap_or_default()
        };
        let timeline = timeline_of(scope.main.unwrap_or(screen));
        // What a main's timeline starts on where its use sets no start.
        let own_start = |this: &Self, main: NodeId| {
            let t = timeline_of(main);
            let name = this.trigger(main).filter(|_| t.drive.is_time())?;
            let waits = t.start == mastik_core::motion::Start::InView;
            Some(motion::trigger_on(&name, waits))
        };
        let start = scope.main.and_then(|m| own_start(self, m));
        // A root setting its own clock reads the one around it otherwise: a
        // screen's as written, an instance's through what its parent passes down.
        let reads = match (scope.main, sets_clock) {
            // A root playing its own main's timeline reads the clock it sets itself.
            (Some(_), _) if scope.screen == Some(node.id()) => motion::Reads::Instance,
            (Some(_), true) => {
                let set = motion::passed_set(doc, node.id());
                self.parent_clock = Some((timeline.clock(), set, start.clone()));
                motion::Reads::Parent(set)
            }
            (Some(_), false) => motion::Reads::Instance,
            (None, true) => motion::Reads::Fixed,
            (None, false) => motion::Reads::Screen,
        };
        // Keyed by both owners: the timeline around it animates `--p-*`, its
        // main's `--m-*`, which compose as `Pose::combine` does.
        let both = !scope.own.is_empty() && !used;
        let (anims, kept) = self.anims_of(el, node, &scope.tracks, &timeline, placed, both);
        let (own_anims, own_kept) = match (both, scope.own_main) {
            (true, Some(main)) => {
                self.anims_of(el, node, &scope.own, &timeline_of(main), placed, false)
            }
            _ => (Vec::new(), Vec::new()),
        };
        if used && !scope.own.is_empty() {
            self.report.motion(format!(
                "{who}: its use and its component's root are one element, so the timeline \
                 around it is written and its main's keys on the root are left out"
            ));
        }
        // An opacity both key multiplies: the design rides on the one around.
        if kept.contains(&Property::Opacity) && own_kept.contains(&Property::Opacity) {
            let design = el
                .style
                .iter()
                .find(|(p, _)| *p == "--p-op")
                .map_or_else(|| "1".to_string(), |(_, v)| v.clone());
            el.set("--m-op", "1");
            el.set(
                "opacity",
                format!("calc(var(--p-op, {design}) * var(--m-op, 1))"),
            );
        }
        if anims.is_empty() && own_anims.is_empty() {
            return;
        }
        let around = |p: Property| both && kept.contains(&p);
        let has = |p: Property| own_kept.contains(&p) || (!both && kept.contains(&p));
        let any = |p: Property| has(p) || around(p);
        let turns = any(Property::Rotation) || any(Property::ScaleX) || any(Property::ScaleY);
        if turns || any(Property::X) || any(Property::Y) {
            let split = turns.then(|| {
                let pivot = mastik_core::geometry::pivot_point(
                    node.pivot(),
                    mastik_core::query::local_box(doc, self.res, node.id()).unwrap_or(Rect::ZERO),
                );
                match placed {
                    Placed::Box {
                        linear,
                        center,
                        top_left,
                        ..
                    } => motion::split_box(linear, center, top_left, pivot),
                    Placed::Picture {
                        to_parent,
                        to_layer,
                    } => {
                        // `translate` and the split carry the whole placement.
                        el.set("left", "0");
                        el.set("top", "0");
                        motion::split_picture(to_parent, to_layer, pivot)
                    }
                }
            });
            motion::write_transform(el, split, has, around);
        }
        // A static turn sits about CSS's default origin, the centre of the box
        // as it animates; a keyed size turns it about the design box's centre,
        // as the player does, so the box grows from its own top-left.
        if !turns
            && (any(Property::Width) || any(Property::Height))
            && let Placed::Box {
                linear,
                center,
                top_left,
                ..
            } = placed
            && css::matrix(linear).is_some()
        {
            let at = center - top_left;
            el.set("transform-origin", format!("{} {}", px(at.x), px(at.y)));
        }
        // What each owner's progress follows; a named frame gone or not
        // scrolling holds the design, as the player holds it.
        let follows = self.follows(node, &timeline, scope.main);
        let own_follows = match scope.own_main.filter(|_| both) {
            Some(main) => self.follows(node, &timeline_of(main), Some(main)),
            None => Some(motion::Follows::Time),
        };
        let (Some(follows), Some(own_follows)) = (follows, own_follows) else {
            return;
        };
        // A main's timeline that follows the scroll or the view is its own
        // line in the report, since the screen's clock never plays it.
        let counted = match scope.main {
            Some(main) if timeline.drive != mastik_core::motion::Drive::Time => main,
            _ => self.counted(screen),
        };
        self.count(counted, anims.len() + own_anims.len(), 0);
        let enters = start.and_then(|s| motion::enters_value(reads, &s));
        let own_enters = scope
            .own_main
            .filter(|_| both)
            .and_then(|m| own_start(self, m))
            .and_then(|s| motion::enters_value(motion::Reads::Instance, &s));
        self.enters |= enters.is_some() || own_enters.is_some();
        let parent = motion::Motion {
            length_ms: timeline.length_ms,
            clock: timeline.clock(),
            anims,
            reads,
            // A list row waits its stagger for the tracks it takes from around
            // it; only the shown variant's own timeline waits for the switch.
            wait_ms: match root && scope.screen != Some(node.id()) {
                true => motion::stagger_ms(doc, node.id(), false) as u32,
                false => 0,
            },
            switch: match scope.main.is_some() && scope.main == self.file.shown {
                true => self.file.switch.clone(),
                false => None,
            },
            beside: None,
            enters,
            follows,
            layout: false,
        };
        el.motion = Some(Box::new(match scope.own_main.filter(|_| both) {
            // Its main's timeline, on the clock it sets itself, with the one
            // around it beside.
            Some(main) => {
                let own = timeline_of(main);
                motion::Motion {
                    length_ms: own.length_ms,
                    clock: own.clock(),
                    anims: own_anims,
                    reads: motion::Reads::Instance,
                    wait_ms: 0,
                    switch: None,
                    beside: (!parent.anims.is_empty()).then(|| Box::new(parent)),
                    enters: own_enters,
                    follows: own_follows,
                    layout: false,
                }
            }
            None => parent,
        }));
    }

    /// The trigger `main`'s root names (`motion::trigger_name`), worked out once.
    fn trigger(&self, main: NodeId) -> Option<String> {
        if !self.any_enters {
            return None;
        }
        let known = self.trigger_memo.borrow().get(&main).cloned();
        known.unwrap_or_else(|| {
            let name = motion::trigger_name(self.doc, main);
            self.trigger_memo.borrow_mut().insert(main, name.clone());
            name
        })
    }

    /// Writes a scrolling frame as a scroll container on its axis, with no
    /// scrollbar, which the canvas never draws; and, when a timeline follows
    /// it, the scroll timeline that timeline names.
    pub(super) fn scroll_container(&mut self, el: &mut Element, node: &Node) {
        use mastik_core::prototype::ScrollAxis;
        let (overflow, axis) = match node.play().scroll {
            ScrollAxis::None => return,
            ScrollAxis::Vertical => ("hidden auto", "block"),
            ScrollAxis::Horizontal => ("auto hidden", "inline"),
            ScrollAxis::Both => ("auto", "block"),
        };
        el.set("overflow", overflow);
        el.set("scrollbar-width", "none");
        let id = node.id();
        let doc = self.doc;
        let followed = doc.node_ids().any(|x| {
            doc.get(x).and_then(Node::timeline).is_some_and(|t| {
                matches!(t.drive, mastik_core::motion::Drive::Scroll { frame: Some(f), .. } if f == id)
            }) || effect_frame(doc, x) == Some((id, true))
                || motion::use_scroller(doc, x) == Some(Some(id))
        });
        if followed && let Some(name) = motion::scroll_timeline_name(doc, id) {
            el.set("scroll-timeline", format!("{name} {axis}"));
        }
    }

    /// What a child of a scrolling frame does besides scroll: its scroll
    /// effect, played on the frame's scroll timeline over its range, then its
    /// pin.
    pub(super) fn scroll_child(&mut self, el: &mut Element, node: &Node) {
        self.scroll_effect(el, node);
        self.pin(el, node);
    }

    /// A *Fixed* or *Sticky* child of a scrolling frame undoes the scroll on
    /// the frame's own scroll timeline: `translate` from 0 to a reach past the
    /// furthest the frame scrolls, over that many px of scroll from 0 (fixed)
    /// or from where the child is placed (sticky), so it moves exactly as far
    /// as the content does, added to a scroll effect's move. Reported where it
    /// cannot be written.
    pub(super) fn pin(&mut self, el: &mut Element, node: &Node) {
        use mastik_core::prototype::{Pin, ScrollAxis};
        let doc = self.doc;
        let Some(p) = node.parent().and_then(|p| doc.get(p)) else {
            return;
        };
        let (pin, axis) = (node.play().pin, p.play().scroll);
        if pin == Pin::Scrolls || axis == ScrollAxis::None {
            return;
        }
        let word = match pin {
            Pin::Fixed => "Fixed",
            _ => "Sticky",
        };
        let who = format!("{} {}", kind_word(node), label(node));
        let unwritten = |why: &str| {
            format!(
                "{who}: pinned in {0} as {word}; {why}, so it is written as scrolling and moves \
                 with {0}'s content",
                p.name()
            )
        };
        if axis == ScrollAxis::Both {
            self.report
                .motion(unwritten(&format!("{} scrolls both ways", p.name())));
            return;
        }
        if el.style.iter().any(|(q, _)| *q == "translate")
            || el.motion.as_ref().is_some_and(|m| m.beside.is_some())
        {
            self.report
                .motion(unwritten("its timeline or scroll effect already moves it"));
            return;
        }
        let across = axis == ScrollAxis::Horizontal;
        let along = |v: mastik_core::kurbo::Vec2| if across { v.x } else { v.y };
        let start = match pin {
            Pin::Fixed => 0.0,
            _ => self
                .res
                .used_local(doc, node.id())
                .map_or(0.0, |t| along(t.translation()).max(0.0)),
        };
        let held = self.counter_scroll(p, across, start);
        match el.motion.as_mut() {
            Some(m) => m.beside = Some(Box::new(held)),
            None => el.motion = Some(Box::new(held)),
        }
    }

    /// What the scrolling frame `frame` draws as its own rather than as content
    /// — `what`, its stroke over the children or its video fill under them —
    /// undoes the scroll as a *Fixed* pin does, so it stays on the frame's box.
    /// The over child is an absolute child of the scroll container, which would
    /// otherwise scroll away with the content. A frame scrolling both ways is
    /// reported: one scroll timeline follows one axis.
    pub(super) fn hold_still(&mut self, el: &mut Element, frame: &Node, what: &str) {
        use mastik_core::prototype::ScrollAxis;
        let across = match frame.play().scroll {
            ScrollAxis::None => return,
            ScrollAxis::Vertical => false,
            ScrollAxis::Horizontal => true,
            ScrollAxis::Both => {
                self.report.motion(format!(
                    "{} {}: scrolls both ways, so its {what} moves with its content",
                    kind_word(frame),
                    label(frame)
                ));
                return;
            }
        };
        el.motion = Some(Box::new(self.counter_scroll(frame, across, 0.0)));
    }

    /// A `translate` on `p`'s scroll timeline (`across` for the inline axis)
    /// that moves one px per px of scroll from `start`, undoing the scroll.
    fn counter_scroll(&self, p: &Node, across: bool, start: f64) -> motion::Motion {
        let doc = self.doc;
        // How far the frame's content reaches, a bound on its scroll: the pin
        // moves one px per px of scroll, so any bound past the furthest is exact.
        let size = p.kind().box_size().unwrap_or_default();
        let reach = p
            .children()
            .iter()
            .filter_map(|c| {
                let b = mastik_core::query::local_box(doc, self.res, *c)?;
                let placed = self.res.used_local(doc, *c)?;
                let r = placed.transform_rect_bbox(b);
                Some(if across { r.x1 } else { r.y1 })
            })
            .fold(if across { size.width } else { size.height }, f64::max)
            .ceil()
            .max(1.0);
        let shift = |v: f64| match across {
            true => format!("{} 0", px(v)),
            false => format!("0 {}", px(v)),
        };
        motion::Motion {
            length_ms: 1000,
            clock: mastik_core::motion::Timeline::default().clock(),
            anims: vec![motion::Anim {
                suffix: "pin",
                property: "translate",
                frames: format!(
                    "  0% {{ translate: {}; }}\n  100% {{ translate: {}; }}\n",
                    shift(0.0),
                    shift(reach)
                ),
            }],
            reads: motion::Reads::Fixed,
            wait_ms: 0,
            switch: None,
            beside: None,
            enters: None,
            follows: motion::Follows::Scroll {
                timeline: format!(
                    "scroll(nearest {})",
                    if across { "inline" } else { "block" }
                ),
                range: format!("{}px {}px", fmt(start), fmt(start + reach)),
                scope: None,
            },
            layout: true,
        }
    }

    /// A layer's scroll effect, played on its frame's scroll over its range.
    pub(super) fn scroll_effect(&mut self, el: &mut Element, node: &Node) {
        use mastik_core::prototype::{ScrollAxis, ScrollProp};
        let doc = self.doc;
        let who = format!("{} {}", kind_word(node), label(node));
        let Some(e) = node.play().scroll_effect.as_ref() else {
            return;
        };
        if e.props.is_empty() {
            return;
        }
        let Some((frame, named)) = effect_frame(doc, node.id()).filter(|_| e.is_usable()) else {
            self.report.motion(format!(
                "{who}: its scroll effect follows no frame that scrolls, so it is left out"
            ));
            return;
        };
        let has = |p: ScrollProp| e.props.iter().any(|x| x.prop == p);
        let transforms = [
            ScrollProp::MoveX,
            ScrollProp::MoveY,
            ScrollProp::Scale,
            ScrollProp::Rotation,
        ]
        .into_iter()
        .any(has);
        // The effect turns and scales about the box's centre, outside the
        // placement, which CSS's `translate`, `rotate` and `scale` do only when
        // nothing else sets them or moves the origin.
        let taken = el
            .style
            .iter()
            .any(|(p, _)| matches!(*p, "translate" | "rotate" | "scale" | "transform-origin"));
        let beside_taken = el.motion.as_ref().is_some_and(|m| m.beside.is_some());
        if (transforms && taken) || beside_taken {
            self.report.motion(format!(
                "{who}: its scroll effect is left out: the layer's timeline already moves it"
            ));
            return;
        }
        let axis = match doc.get(frame).map(|f| f.play().scroll) {
            Some(ScrollAxis::Horizontal) => "inline",
            _ => "block",
        };
        self.both_ways(frame);
        self.scroll_driven = true;
        let (timeline, scope) = match named {
            true => {
                let Some(name) = motion::scroll_timeline_name(doc, frame) else {
                    return;
                };
                (name.clone(), Some(name))
            }
            false => (format!("scroll(nearest {axis})"), None),
        };
        // A range run backwards plays its ends the other way round.
        let (from, to, flip) = match e.from <= e.to {
            true => (e.from, e.to, false),
            false => (e.to, e.from, true),
        };
        let value = |p: ScrollProp, end: bool| {
            e.props
                .iter()
                .find(|x| x.prop == p)
                .map_or(p.rest(), |x| match end != flip {
                    true => x.end,
                    false => x.start,
                })
        };
        let frame_at = |end: bool| {
            let mut decls = Vec::new();
            if has(ScrollProp::Opacity) {
                decls.push(format!(
                    "opacity: {}",
                    fmt(value(ScrollProp::Opacity, end).clamp(0.0, 1.0))
                ));
            }
            if has(ScrollProp::MoveX) || has(ScrollProp::MoveY) {
                decls.push(format!(
                    "translate: {} {}",
                    px(value(ScrollProp::MoveX, end)),
                    px(value(ScrollProp::MoveY, end))
                ));
            }
            if has(ScrollProp::Rotation) {
                decls.push(format!(
                    "rotate: {}deg",
                    fmt(value(ScrollProp::Rotation, end))
                ));
            }
            if has(ScrollProp::Scale) {
                decls.push(format!("scale: {}", fmt(value(ScrollProp::Scale, end))));
            }
            decls.join("; ")
        };
        let effect = motion::Motion {
            length_ms: 1000,
            clock: mastik_core::motion::Timeline::default().clock(),
            anims: vec![motion::Anim {
                suffix: "scroll",
                property: "opacity",
                frames: format!(
                    "  0% {{ {}; }}\n  100% {{ {}; }}\n",
                    frame_at(false),
                    frame_at(true)
                ),
            }],
            reads: motion::Reads::Fixed,
            wait_ms: 0,
            switch: None,
            beside: None,
            enters: None,
            follows: motion::Follows::Scroll {
                timeline,
                range: format!("{}px {}px", fmt(from), fmt(to)),
                scope,
            },
            // The player plays a scroll effect under reduced motion too.
            layout: true,
        };
        match el.motion.as_mut() {
            Some(m) => m.beside = Some(Box::new(effect)),
            None => el.motion = Some(Box::new(effect)),
        }
    }

    /// What `node`'s tracks on `timeline` follow (`main`: the main owning it,
    /// if a main does), `None` when they hold the design, with the report
    /// saying why. A list row under a scroll keeps no stagger.
    pub(super) fn follows(
        &mut self,
        node: &Node,
        timeline: &mastik_core::motion::Timeline,
        main: Option<NodeId>,
    ) -> Option<motion::Follows> {
        use mastik_core::motion::Drive;
        let doc = self.doc;
        let who = format!("{} {}", kind_word(node), label(node));
        let named = |f: NodeId| {
            let n = doc.get(f)?;
            let axis = match n.play().scroll {
                mastik_core::prototype::ScrollAxis::None => return None,
                mastik_core::prototype::ScrollAxis::Horizontal => "inline",
                _ => "block",
            };
            Some((motion::scroll_timeline_name(doc, f)?, axis))
        };
        if let Drive::Scroll {
            frame: Some(f),
            from,
            to,
        } = timeline.drive
            && main.is_some()
        {
            self.report.motion(format!(
                "{who}: its component's timeline follows {}, a frame inside the component; \
                 it is written to follow each use's nearest scroller",
                doc.get(f).map_or_else(|| "a frame".into(), label)
            ));
            let nearest = Drive::Scroll {
                frame: None,
                from,
                to,
            };
            return motion::Follows::of(doc, nearest, main, named);
        }
        let follows = motion::Follows::of(doc, timeline.drive, main, named);
        match (&follows, timeline.drive) {
            (None, Drive::Scroll { frame: Some(f), .. }) => {
                self.report.motion(format!(
                    "{who}: its timeline follows {}, which no longer scrolls, so it holds the design",
                    doc.get(f).map_or_else(|| "a frame that is gone".into(), label)
                ));
            }
            (None, _) => {
                self.report.motion(format!(
                    "{who}: its timeline plays in view, which only a component's uses can, so it \
                     holds the design"
                ));
            }
            (Some(motion::Follows::Scroll { .. }), _)
                if mastik_core::list::stagger_of(doc, node.id()) > 0.0 =>
            {
                self.report.motion(format!(
                    "{who}: Stagger left out: the rows follow the scroll"
                ));
            }
            _ => {}
        }
        if matches!(follows, Some(motion::Follows::Scroll { .. })) {
            self.scroll_driven = true;
            self.scroll_timeline = true;
        }
        if let Drive::Scroll { frame: Some(f), .. } = timeline.drive
            && main.is_none()
        {
            self.both_ways(f);
        }
        follows
    }

    /// Reports a frame that scrolls both ways when something follows its
    /// scroll, which a scroll timeline reads down only.
    pub(super) fn both_ways(&mut self, frame: NodeId) {
        if let Some(f) = self.doc.get(frame)
            && f.play().scroll == mastik_core::prototype::ScrollAxis::Both
        {
            self.report.motion(format!(
                "{} scrolls sideways and down; what follows its scroll follows it down",
                f.name()
            ));
        }
    }

    /// One owner's `tracks` on `node`'s element `el`, drawn as `placed`, as
    /// animations over `timeline`, each through its custom property, `--p-*`
    /// when `around` (the timeline around a root keyed by both owners), with
    /// the design values the static rule draws; and the properties kept. What
    /// cannot be written is reported.
    pub(super) fn anims_of(
        &mut self,
        el: &mut Element,
        node: &Node,
        tracks: &[&mastik_core::Keyed<mastik_core::motion::Track>],
        timeline: &mastik_core::motion::Timeline,
        placed: Placed,
        around: bool,
    ) -> (Vec<motion::Anim>, Vec<mastik_core::motion::Property>) {
        use mastik_core::motion::Property;
        let doc = self.doc;
        let baked = placed.baked();
        let who = format!("{} {}", kind_word(node), label(node));
        let values = self.value_vars(node);
        let mut anims = Vec::new();
        let mut kept: Vec<Property> = Vec::new();
        for t in tracks {
            let word = motion::property_word(t.property);
            let custom = match t.property {
                Property::Fill(item) => {
                    let Some((_, name)) = values.iter().find(|(p, _)| *p == t.property) else {
                        let why = match node.paint().fills.iter().any(|f| f.id == item) {
                            true => {
                                "is past the eight fill colours code export writes per layer, \
                                     so it is left out"
                            }
                            false => "names a fill that is gone, so it is skipped",
                        };
                        self.report.motion(format!("{who}: its {word} track {why}"));
                        continue;
                    };
                    // `paint` and `text` set the colour's design value where they
                    // wrote the fill through it; a fill drawn otherwise has none.
                    if baked || !el.style.iter().any(|(p, _)| p == name) {
                        self.report.motion(format!(
                            "{who}: its {word} track is left out, since that fill is not \
                             drawn as a plain colour here"
                        ));
                        continue;
                    }
                    *name
                }
                Property::StopColor { fill, .. } => {
                    let why = match values.iter().find(|(p, _)| *p == t.property) {
                        _ if !node.paint().fills.iter().any(|f| f.id == fill) => {
                            Some("names a fill that is gone, so it is skipped")
                        }
                        None => Some(
                            "is past the eight stop colours code export writes per layer, so it \
                             is left out",
                        ),
                        Some((_, name)) if !baked && el.style.iter().any(|(p, _)| p == name) => {
                            None
                        }
                        Some(_) => Some(
                            "is left out, since that stop is not drawn as a CSS gradient's \
                             colour here",
                        ),
                    };
                    if let Some(why) = why {
                        self.report.motion(format!("{who}: its {word} track {why}"));
                        continue;
                    }
                    values
                        .iter()
                        .find(|(p, _)| *p == t.property)
                        .map(|(_, n)| *n)
                        .expect("named above")
                }
                Property::Opacity => {
                    // A use's opacity is its component root's, drawn there.
                    let design = match el.instance.is_some() {
                        true => fmt(f64::from(doc.drawn_opacity(node.id()).max(0.0))),
                        false => el
                            .style
                            .iter()
                            .find(|(p, _)| *p == "opacity")
                            .map_or_else(|| "1".to_string(), |(_, v)| v.clone()),
                    };
                    // A picture draws its opacity in; at 1 the track's values
                    // are the element's own.
                    if baked && doc.drawn_opacity(node.id()) < 1.0 {
                        self.report.motion(format!(
                            "{who}: drawn as a picture with its opacity in it, so its \
                             opacity track is left out"
                        ));
                        continue;
                    }
                    let name = match around {
                        true => "--p-op",
                        false => "--m-op",
                    };
                    el.set(name, design.clone());
                    el.set("opacity", format!("var({name}, {design})"));
                    name
                }
                Property::Path { layer: path, turn } => {
                    match self.offset_path(el, node, t, (path, turn), timeline, placed) {
                        Ok(()) => "--m-path",
                        Err(why) => {
                            self.report.motion(format!("{who}: its {word} track {why}"));
                            continue;
                        }
                    }
                }
                p if p.combines() => {
                    let name = match around {
                        true => motion::parent_property(p),
                        false => motion::custom_property(p),
                    };
                    name.expect("a property both owners may key has both custom properties")
                }
                p => match self.value_through(el, node, p, &values, baked) {
                    Ok(name) => name,
                    Err(why) => {
                        self.report.motion(format!("{who}: its {word} track {why}"));
                        continue;
                    }
                },
            };
            let mut notes = Vec::new();
            // A visibility track is hidden too wherever an ancestor's hides it.
            let within = match t.property {
                Property::Visible => self.visibility_within(node, timeline.length_ms).0,
                _ => None,
            };
            let track = within.as_ref().unwrap_or(&t.value);
            let frames = motion::keyframes(track, custom, timeline.length_ms, &mut notes);
            for n in notes {
                self.report.motion(format!("{who}, {word}: {n}"));
            }
            kept.push(t.property);
            anims.push(motion::Anim {
                suffix: motion::suffix(custom),
                property: custom,
                frames,
            });
        }
        (anims, kept)
    }

    /// Writes `el`'s offset path for `track`, which travels the outline of
    /// layer `path`, turning with it when `turn`: the route in px from the
    /// element's own top-left, where CSS measures `path()`, shifted so its point
    /// at the design distance is the anchor, which is the layer's pivot as
    /// drawn. The design is then where it stands, and every other distance moves
    /// it by the route between, as `Pose::follow` does. `Err` ends the report's
    /// sentence on why not.
    pub(super) fn offset_path(
        &mut self,
        el: &mut Element,
        node: &Node,
        track: &mastik_core::motion::Track,
        (path, turn): (NodeId, bool),
        timeline: &mastik_core::motion::Timeline,
        placed: Placed,
    ) -> Result<(), String> {
        let Placed::Box {
            linear,
            center,
            top_left,
            ..
        } = placed
        else {
            return Err("is left out, since the layer is drawn as a picture here".into());
        };
        let route = mastik_core::keying::route(self.doc, self.res, node.id(), path)
            .ok_or("names a path that is gone or has no outline, so it is skipped")?;
        // Read as the canvas reads it (`keying::along`): a key past the timeline's
        // end never plays, and `keyframes` leaves it out too.
        let played = mastik_core::motion::Track {
            keys: (track.keys.iter())
                .filter(|k| k.ms <= timeline.length_ms)
                .cloned()
                .collect(),
            ..track.clone()
        };
        if played.keys.is_empty() {
            return Err("has no key within the timeline, so it is skipped".into());
        }
        let design = mastik_core::motion::eval::sample(&played, f64::from(timeline.design_ms))
            .number()
            .unwrap_or(0.0)
            .clamp(0.0, 1.0);
        let pivot = mastik_core::geometry::pivot_point(
            node.pivot(),
            mastik_core::query::local_box(self.doc, self.res, node.id()).unwrap_or(Rect::ZERO),
        );
        let anchor = (center - top_left) + (linear * (pivot - center).to_point()).to_vec2();
        let (at, angle) = route.at(design);
        let to_box = Affine::translate(anchor - at.to_vec2());
        el.set(
            "offset-path",
            format!(
                "path(\"{}\")",
                motion::css_path(&(to_box * route.path.clone()))
            ),
        );
        el.set(
            "offset-anchor",
            format!("{} {}", px(anchor.x), px(anchor.y)),
        );
        let back = fmt(-angle.to_degrees());
        el.set(
            "offset-rotate",
            match (turn, back.as_str()) {
                (false, _) => "0deg".to_string(),
                (true, "0") => "auto".to_string(),
                (true, b) => format!("auto {b}deg"),
            },
        );
        let at = motion::percent(design);
        el.set("--m-path", at.clone());
        el.set("offset-distance", format!("var(--m-path, {at})"));
        Ok(())
    }

    /// The custom property `property`'s track on `node` animates, once `el`
    /// draws the field through it beside its design value: corners, size and
    /// visibility are written through it here, the paint's and effects' fields
    /// by `paint` and `effects`. `Err` ends the report's sentence on why not.
    pub(super) fn value_through(
        &mut self,
        el: &mut Element,
        node: &Node,
        property: mastik_core::motion::Property,
        values: &[(mastik_core::motion::Property, &'static str)],
        baked: bool,
    ) -> Result<&'static str, String> {
        use mastik_core::motion::Property as P;
        let doc = self.doc;
        let stroke = matches!(
            property,
            P::StrokeColor(_) | P::StrokeWidth(_) | P::TrimStart(_) | P::TrimEnd(_)
        );
        let (field, drawn) = match property {
            _ if stroke => (
                "a stroke",
                "that stroke is not drawn as a plain CSS outline or border here",
            ),
            P::Blur(_) => ("a blur", "that blur is not drawn as an even CSS blur here"),
            _ => (
                "a shadow",
                "that shadow is not drawn as a CSS drop-shadow() here",
            ),
        };
        if let Some(item) = property.item() {
            let there = match stroke {
                true => node.paint().strokes.iter().any(|s| s.id == item),
                false => node.effects().iter().any(|e| e.id == item),
            };
            if !there {
                return Err(format!("names {field} that is gone, so it is skipped"));
            }
        }
        if matches!(property, P::ShadowSpread(_)) {
            return Err("is left out, since CSS's drop-shadow() has no spread".into());
        }
        if let P::TrimStart(item) | P::TrimEnd(item) = property {
            let name = values.iter().find(|(p, _)| *p == property).map(|(_, n)| *n);
            let Some(name) = name.filter(|_| self.trims_written.contains(&(node.id(), item)))
            else {
                let why = motion::trim_blocker(self.res, node, item)
                    .unwrap_or("a trim plays only on a layer written as inline SVG");
                return Err(format!("is left out, since {why}"));
            };
            // Inherited by the picture's stroke, which reads both in its dash
            // pattern. Both ends' designs are set whichever is keyed: once any
            // layer animates one, it is registered, and a registered property
            // never falls back to the dash's design.
            let trim = node
                .paint()
                .strokes
                .iter()
                .find(|s| s.id == item)
                .map_or(mastik_core::Trim::FULL, |s| s.trim);
            el.set(motion::TRIM_START, fmt(trim.start));
            el.set(motion::TRIM_END, fmt(trim.end));
            return Ok(name);
        }
        if baked && property != P::Visible {
            return Err("is left out, since the layer is drawn as a picture here".into());
        }
        let left_out = |why: &str| Err(format!("is left out, since {why}"));
        let Some(name) = values.iter().find(|(p, _)| *p == property).map(|(_, n)| *n) else {
            // Every name taken by the blurs before it: the walk drew it, but
            // there is no property left to animate it through.
            use mastik_core::effect::EffectKind;
            let named = values
                .iter()
                .filter(|(p, _)| matches!(p, P::Blur(_)))
                .count();
            let even = property.item().is_some_and(|item| {
                node.effects().iter().any(|e| {
                    e.id == item
                        && e.visible
                        && matches!(
                            e.kind,
                            EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. }
                        )
                        && !e.kind.is_progressive()
                })
            });
            if even && named == super::motion::BLUR_PROPS.len() {
                return left_out("code export animates at most four blurs on one layer");
            }
            return left_out(drawn);
        };
        let plain = |v: &str| {
            v == "0"
                || v.strip_suffix("px")
                    .is_some_and(|n| n.parse::<f64>().is_ok())
        };
        let style = |el: &Element, p: &str| {
            el.style
                .iter()
                .find(|(q, _)| *q == p)
                .map(|(_, v)| v.clone())
        };
        match property {
            P::Radius => {
                let design = match style(el, "border-radius") {
                    _ if !matches!(
                        node.kind(),
                        NodeKind::Rect { .. } | NodeKind::Artboard { .. }
                    ) =>
                    {
                        return left_out("it has no corners here");
                    }
                    None => "0".to_string(),
                    Some(v) if plain(&v) => v,
                    Some(_) => return left_out("its corners are not written as one radius here"),
                };
                el.set(name, design.clone());
                el.set("border-radius", format!("var({name}, {design})"));
            }
            P::Width | P::Height => {
                let (prop, min) = match property {
                    P::Width => ("width", "min-width"),
                    _ => ("height", "min-height"),
                };
                let Some(design) = style(el, prop).filter(|v| plain(v)) else {
                    return Err(format!(
                        "is left out, since its {prop} is not written in pixels here"
                    ));
                };
                let through = format!("var({name}, {design})");
                // A shape in a layout keeps its own size as its least.
                if style(el, min).as_deref() == Some(design.as_str()) {
                    el.set(min, through.clone());
                }
                el.set(name, design);
                el.set(prop, through);
            }
            P::Visible => {
                // Only the ancestors folded in are read, which no length changes.
                let (_, folded, apart) = self.visibility_within(node, u32::MAX);
                let shown = doc.shown(node.id()) && folded.iter().all(|n| doc.shown(*n));
                let design = match shown {
                    true => "visible",
                    false => "hidden",
                };
                el.set(name, design);
                el.set("visibility", format!("var({name}, {design})"));
                if let Some(n) = apart.and_then(|a| doc.get(a)) {
                    self.report.motion(format!(
                        "{} {}: shown by its visibility track, it shows in CSS while {} {} \
                         around it is hidden, which plays on another clock",
                        kind_word(node),
                        label(node),
                        kind_word(n),
                        label(n)
                    ));
                }
            }
            _ => {}
        }
        match el.style.iter().any(|(p, _)| *p == name) {
            true => Ok(name),
            false => left_out(drawn),
        }
    }

    /// `node`'s visibility track folded with every ancestor's that plays on the
    /// same timeline at the same delay, shown only where all of them show, since
    /// CSS draws a visible element inside a hidden one. Also the ancestors folded
    /// in, and the nearest one keying visibility on another clock, which cannot
    /// be. `None` for the track when `node`'s own does not play on the timeline
    /// around it, `length_ms` long.
    pub(super) fn visibility_within(
        &self,
        node: &Node,
        length_ms: u32,
    ) -> (
        Option<mastik_core::motion::Track>,
        Vec<NodeId>,
        Option<NodeId>,
    ) {
        use mastik_core::motion::Property as P;
        let doc = self.doc;
        let scope = motion::scope(doc, node, self.file.shown);
        let Some(own) = scope.tracks.iter().find(|t| t.property == P::Visible) else {
            return (None, Vec::new(), None);
        };
        let (folded, nodes, apart) =
            motion::visibility_fold(doc, node, self.file.shown, &own.value, false, |_| true);
        let designs: Vec<bool> = (std::iter::once(node.id()).chain(nodes.iter().copied()))
            .map(|id| doc.shown(id))
            .collect();
        (
            Some(motion::all_shown(&folded, &designs, length_ms)),
            nodes,
            apart,
        )
    }

    /// Whether a timeline plays a visibility track on `node`.
    pub(super) fn plays_visibility(&self, node: &Node) -> bool {
        let scope = motion::scope(self.doc, node, self.file.shown);
        scope.screen.is_some()
            && scope
                .tracks
                .iter()
                .chain(&scope.own)
                .any(|t| t.property == mastik_core::motion::Property::Visible)
    }

    /// Why a layer hidden at its design time cannot be written hidden for its
    /// visibility track to show, or `None`: a layout's flow would make room for
    /// it, a picture of a hidden layer draws nothing, and a component's use is
    /// drawn by the component, which is not hidden.
    pub(super) fn hidden_unwritable(&self, node: &Node, place: Place) -> Option<&'static str> {
        if matches!(place, Place::Flow { .. }) {
            return Some("in a layout's flow, where CSS would keep its room");
        }
        if self.is_use(node) {
            return Some("as a component's use, which keeps the component's own visibility");
        }
        self.css_blocker(node)
            .is_some()
            .then_some("and drawn as a picture, which draws nothing while hidden")
    }

    /// Adds `tracks` and `clocks` to what `screen`'s report line counts.
    pub(super) fn count(&mut self, screen: NodeId, tracks: usize, clocks: usize) {
        match self.timelines.iter_mut().find(|(s, ..)| *s == screen) {
            Some((_, n, c)) => {
                *n += tracks;
                *c += clocks;
            }
            None => self.timelines.push((screen, tracks, clocks)),
        }
    }

    /// What the report counts a track or clock at `id` toward: the main being
    /// written as a component, else the top-level frame holding `id`, or `id`
    /// itself outside any.
    pub(super) fn counted(&self, id: NodeId) -> NodeId {
        if let Some(main) = self.file.shown {
            return main;
        }
        self.doc
            .self_and_ancestors(id)
            .find(|x| mastik_core::query::is_top_frame(self.doc, *x))
            .unwrap_or(id)
    }

    /// The custom property each of `node`'s keyed absolute fields but opacity is
    /// written through ([`motion::value_props`]), over the tracks of both owners;
    /// none outside a timeline that plays.
    pub(super) fn value_vars(
        &self,
        node: &Node,
    ) -> Vec<(mastik_core::motion::Property, &'static str)> {
        let scope = motion::scope(self.doc, node, self.file.shown);
        match scope.screen {
            Some(_) => {
                let all: Vec<_> = scope.tracks.iter().chain(&scope.own).copied().collect();
                motion::value_props(node, &all)
            }
            None => Vec::new(),
        }
    }
}

/// The frame `id`'s scroll effect follows, as the player finds it: the frame
/// it names, through `resolve_target` (`true`: written as a named scroll
/// timeline), else the nearest scrolling frame above it (`false`: CSS's
/// `scroll(nearest)`). `None` with no effect, or when that frame is gone or
/// does not scroll.
fn effect_frame(doc: &Document, id: NodeId) -> Option<(NodeId, bool)> {
    use mastik_core::prototype::ScrollAxis;
    let n = doc.get(id)?;
    let e = n.play().scroll_effect.as_ref()?;
    let scrolls = |f: NodeId| {
        doc.get(f)
            .is_some_and(|f| f.play().scroll != ScrollAxis::None)
    };
    match e.frame {
        Some(f) => {
            let f = mastik_core::prototype::resolve_target(doc, id, f);
            scrolls(f).then_some((f, true))
        }
        None => doc.ancestors(id).find(|f| scrolls(*f)).map(|f| (f, false)),
    }
}
