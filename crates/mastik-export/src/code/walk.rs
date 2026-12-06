//! The DOM core: layers to elements and declarations, each in the first of the
//! three tiers that draws it exactly — CSS, inline SVG, PNG.
//!
//! **Every element establishes its layer's local space**: its top-left is the
//! layer's box origin, so a child's numbers are the model's numbers. Every element
//! is positioned (`relative` in a flow, `absolute` out of one) so siblings paint in
//! tree order, as the model's z-order does.

use super::Report;
use super::css::{self, px};
use super::dom::{Arg, Child, Classes, Element, Instance, Live, TextClass, When, slug};
use super::image;
use super::motion;
use super::tokens::{self, Tokens};
use crate::svg::fmt;
use mastik_core::container::{
    self, AlignContent, AlignItems, Dimension, Display, FlexDirection, FlexWrap, GridAutoFlow,
    JustifyContent, LengthPct,
};
use mastik_core::effect::{EFFECT_BLUR, EFFECT_X, EFFECT_Y};
use mastik_core::element::HtmlElement;
use mastik_core::kurbo::{Affine, Point, Rect, Size};
use mastik_core::peniko::ImageQuality;
use mastik_core::style::{StyleId, StyleValue};
use mastik_core::variable::{ModeId, VarId};
use mastik_core::variant::{self, Interaction, PropKind, PropValue, Property, RootElement};
use mastik_core::{
    Brush, BrushSource, Document, EffectKind, Fill, ItemId, Node, NodeId, NodeKind, Resolved,
    Stroke, StrokeAlign, StrokeSides, TextSizing, TextStyle,
};
use mastik_core::{component, reset};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// The page the walk builds, and what it saw on the way.
pub(crate) struct Page {
    pub root: Element,
    /// The other pages, each a frame picking its mode by width that was
    /// exported beside other layers, filling the window: its file name (a
    /// slug for HTML, a component name for React and Vue) and its root.
    pub others: Vec<(String, Element)>,
    pub report: Report,
    /// Pictures the page links to, by path under the export's folder.
    pub assets: Vec<(String, Vec<u8>)>,
    /// `tokens.css`, when the page reads a variable.
    pub tokens: Option<String>,
    /// `text-styles.css`, when a text on the page or in a component wears a
    /// text style.
    pub text_styles: Option<String>,
    /// The components the page uses, at any depth, each after those it uses.
    pub components: Vec<Component>,
}

/// A main, or a component set, written as a component.
pub(crate) struct Component {
    /// Its name as code reads it, unique in the export.
    pub name: String,
    /// The folder its file is in, from the export's top: empty for the page,
    /// `components`, or a kit's folder under it.
    pub dir: String,
    /// Each variant's tree with the variant values it is drawn for, the default
    /// variant's last and drawn for any others. A main outside a set, and a set
    /// whose trees merge (`merge::merge`), has one tree, drawn always.
    pub bodies: Vec<(When, Element)>,
    /// Its props: each one's name in code, its type and its default, which a
    /// forwarded prop has none of — the slot it reaches supplies its own.
    pub props: Vec<(String, Ty, Option<Arg>)>,
}

impl Component {
    /// The page as a component of one tree and no properties, named `App`.
    pub fn page(root: Element) -> Self {
        Self::page_named("App", root)
    }

    /// Another page, named `name`: one of [`Page::others`].
    pub fn page_named(name: &str, root: Element) -> Self {
        Component {
            name: name.into(),
            dir: String::new(),
            bodies: vec![(Vec::new(), root)],
            props: Vec::new(),
        }
    }
}

/// A prop's type.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Ty {
    Bool,
    Text,
    /// A variant property's values.
    Union(Vec<String>),
    /// A component, which a slot draws.
    Component,
}

/// One parameter of the component made from an owner.
#[derive(Clone)]
struct Param {
    /// Its name in code, unique in the component.
    code: String,
    kind: ParamKind,
    ty: Ty,
    /// Its value on the default tree; `None` for a forwarded one.
    default: Option<PropValue>,
}

/// A layer's place below a tree's root: each layer down to it as its name and
/// which sibling of that name it is.
type NamePath = Vec<(String, usize)>;

/// One parameter a shown slot's use passes on.
#[derive(Clone)]
struct Forwarded {
    /// The slot's component's parameter.
    inner: String,
    /// The main's own, which it takes.
    outer: String,
    ty: Ty,
    /// The slot's value where it differs from what its component draws unset,
    /// which stands in when `outer` is left unset.
    fallback: Option<PropValue>,
}

/// What a parameter reads on an instance.
#[derive(Clone)]
enum ParamKind {
    /// The set's variant property at this index: the variant the instance shows.
    Choice(usize),
    /// A boolean, text or swap property, by item.
    Prop(ItemId, PropKind),
    /// Parameter `inner` of the component made from `owner`, read on the shown
    /// nested instance at `key`, its name path from the instance's root.
    Forward {
        key: NamePath,
        owner: NodeId,
        inner: usize,
    },
}

/// What [`Walk::bound`] knows of a property while its main is written.
#[derive(Clone)]
struct BoundProp {
    name: String,
    kind: PropKind,
    /// Whether the main's text under it has runs or paragraphs one value cannot keep.
    styled: bool,
}

/// How a layer sits in its parent's element.
#[derive(Clone, Copy)]
enum Place {
    /// An item of its parent's flex or grid layout.
    Flow { grid: bool },
    /// Positioned in its parent element's space by `local`, its parent's
    /// transform to it (with `outer` folded in for an export's origins). `boxed`
    /// when the parent has edges for insets to measure from.
    Free { local: Affine, boxed: bool },
    /// Inside a pinned plain group or boolean, whose box `of` (in the group's
    /// space) its contents scale with: placed and sized by its share of `of` in
    /// percentages, as `container::place_in_stretch` lays it.
    Share { local: Affine, of: Rect },
    /// A component's root: sized as its main is, placed by whoever uses it.
    Root,
}

/// How a layer's element was drawn and placed, which its keyed transform is
/// split from.
#[derive(Clone, Copy)]
enum Placed {
    /// A box turned by `linear` about `center`, its top-left at `top_left`,
    /// both in the layer's space. `baked` when it holds a picture of the layer,
    /// whose opacity and colours are drawn into it.
    Box {
        linear: Affine,
        center: Point,
        top_left: Point,
        baked: bool,
    },
    /// A picture placed by `to_parent` from its own pixels, which `to_layer`
    /// maps into the layer's space.
    Picture { to_parent: Affine, to_layer: Affine },
}

impl Placed {
    fn baked(self) -> bool {
        match self {
            Placed::Box { baked, .. } => baked,
            Placed::Picture { .. } => true,
        }
    }

    /// The same box, holding a picture of the layer.
    fn holding(self) -> Placed {
        match self {
            Placed::Box {
                linear,
                center,
                top_left,
                ..
            } => Placed::Box {
                linear,
                center,
                top_left,
                baked: true,
            },
            p => p,
        }
    }
}

/// The report's line for a scroll-driven timeline written under the
/// reduced-motion wrap; `Target::export_with` swaps it for [`SCROLL_HELD`]
/// when the wrap is off, since the walk never sees the options.
pub(crate) const SCROLL_HELD_WRAPPED: &str =
    "Browsers without scroll-driven animations, and reduced motion, show the design";

/// The report's line for scroll-driven motion reduced motion keeps.
pub(crate) const SCROLL_HELD: &str = "Browsers without scroll-driven animations show the design";

/// `origins` as a page. With `components`, an instance of a main is written as a
/// use of a component made from the main, where it can be; without, every
/// instance is written out as its layers.
pub(crate) fn page(doc: &Document, res: &Resolved, origins: &[NodeId], components: bool) -> Page {
    // A kit's mains live in the vault, which is never resolved: a component
    // written from one is drawn from a copy of the document with the vault's
    // tops at the root, which leaves the page's own layers where they are.
    let (placed, placed_res);
    let (doc, res) = match doc.vault().filter(|_| components) {
        Some(vault) => {
            let tops = doc.get(vault).map(|v| v.children().to_vec());
            placed = mastik_core::kit::as_placed(doc, &tops.unwrap_or_default());
            placed_res = Resolved::rebuild(&placed);
            (&placed, &placed_res)
        }
        None => (doc, res),
    };
    // Every text style's class is named up front, in id order, so no layer's
    // class takes the name whichever is met first.
    let mut names = Classes::default();
    let text_names: HashMap<StyleId, String> = doc
        .styles()
        .iter()
        .filter(|s| matches!(s.value, StyleValue::Text(_)))
        .map(|s| (s.id, names.mint(&format!("text {}", s.name), "text style")))
        .collect();
    let mut walk = Walk {
        classes: Classes::reserving(text_names.values()),
        text_names,
        // The page's name, and the component types React and Vue import.
        components: components.then(|| Components {
            names: ["app", "component", "componenttype"]
                .map(String::from)
                .into(),
            ..Default::default()
        }),
        ..Walk::bare(doc, res)
    };
    // A frame that picks its mode by width is the window: written alone, it
    // fills it, and the media blocks read the window's width as the canvas
    // reads the frame's. Beside other layers each such frame is a page of its
    // own; the first page holds the other layers, else the first such frame.
    let picks: Vec<NodeId> = origins
        .iter()
        .copied()
        .filter(|id| doc.width_pick(*id).is_some())
        .collect();
    let (main, own): (Vec<NodeId>, &[NodeId]) = match picks.as_slice() {
        [] => (origins.to_vec(), &[]),
        [first, rest @ ..] => {
            let others: Vec<NodeId> = origins
                .iter()
                .copied()
                .filter(|id| !picks.contains(id))
                .collect();
            match others.is_empty() {
                true => (vec![*first], rest),
                false => (others, picks.as_slice()),
            }
        }
    };
    let root = walk.page_root(&main);
    // A page's file is named by its frame, apart from the first page's and,
    // for React and Vue, every component's.
    let mut html_names: HashSet<String> = ["index".to_string()].into();
    let mut others = Vec::new();
    for id in own {
        let name = doc.get(*id).map(Node::name).unwrap_or_default();
        let file = match &mut walk.components {
            Some(c) => unique_file(component_name(name), "Page", &mut c.names),
            None => {
                let base = slug(name);
                let base = if base.is_empty() { "page".into() } else { base };
                unique_file(base, "-page", &mut html_names)
            }
        };
        others.push((file, walk.page_root(&[*id])));
    }
    if !components && holds_marked_set(doc, origins) {
        walk.report.state(
            "Interaction states are written by the React and Vue exports; \
             plain HTML draws each layer as it is",
        );
    }
    if !components {
        for line in motion::unswitched(doc, origins) {
            walk.report.motion(line);
        }
    }
    // Each screen's timeline leads the motion it reports.
    use mastik_core::motion::{Drive, ViewRange};
    let played: Vec<String> = walk
        .timelines
        .iter()
        .filter(|(_, n, _)| *n > 0)
        .filter_map(|(screen, n, clocks)| {
            let s = doc.get(*screen)?;
            let tracks = match *n {
                1 => "1 track".to_string(),
                n => format!("{n} tracks"),
            };
            let clocks = match *clocks {
                0 => String::new(),
                1 => ", 1 instance clock".to_string(),
                c => format!(", {c} instance clocks"),
            };
            let what = format!("{tracks}{clocks}, written as {n} @keyframes");
            let drive = s.timeline().map(|t| t.drive).unwrap_or_default();
            let played = match (drive, s.component()) {
                (Drive::Time, true) => "played on each use's clock".to_string(),
                (Drive::Time, false) => "played on load".to_string(),
                (Drive::Scroll { frame, from, to }, main) => {
                    let by = match frame.and_then(|f| doc.get(f)) {
                        Some(f) if !main => format!("with {}'s scroll", f.name()),
                        _ if main => "with each use's nearest scroll".to_string(),
                        _ => "with the page's scroll".to_string(),
                    };
                    format!("played {by} from {} to {} px", fmt(from), fmt(to))
                }
                (Drive::View(r), _) => match r {
                    ViewRange::Enter => "played as each use enters view",
                    ViewRange::Cover => "played while each use crosses the view",
                    ViewRange::Exit => "played as each use leaves view",
                    ViewRange::Contain => "played while each use is fully in view",
                }
                .to_string(),
            };
            Some(match s.component() {
                true => format!("main {}: {what}, {played}", label(s)),
                false => format!("{} {}: {what}, {played}", kind_word(s), label(s)),
            })
        })
        .collect();
    walk.report.lead_motion(played);
    // Reduced motion holds a timeline, never a scroll effect.
    match (walk.scroll_driven, walk.scroll_timeline) {
        (_, true) => walk.report.motion(SCROLL_HELD_WRAPPED.to_string()),
        (true, false) => walk.report.motion(SCROLL_HELD.to_string()),
        _ => {}
    }
    for name in walk.tokens.unfollowed(doc) {
        walk.report.approximate(format!(
            "variable “{name}”: it aliases another collection's variables by mode, \
             so a frame setting that collection's mode reads the page's value"
        ));
    }
    let tokens = walk.tokens.css(doc);
    let text_styles = (!walk.text_classes.is_empty()).then(|| {
        let mut css = String::new();
        for (_, t) in &walk.text_classes {
            t.css(&mut css);
        }
        css
    });
    let components = walk.components.map(|c| c.list).unwrap_or_default();
    Page {
        root,
        others,
        report: walk.report,
        assets: walk.assets,
        tokens,
        text_styles,
        components,
    }
}

struct Walk<'a> {
    doc: &'a Document,
    res: &'a Resolved,
    /// The classes of the file being written: the page's, or a component's.
    classes: Classes,
    /// Every text style's class name, by style.
    text_names: HashMap<StyleId, String>,
    /// The text styles worn so far, in the order first met.
    text_classes: Vec<(StyleId, Rc<TextClass>)>,
    /// The elements written around the layer being walked, outermost first.
    inside: Vec<HtmlElement>,
    /// Whether the file being written already holds its one `main`.
    main_written: bool,
    report: Report,
    assets: Vec<(String, Vec<u8>)>,
    tokens: Tokens,
    components: Option<Components>,
    /// The properties of the main being written as a component, by bound layer.
    bound: HashMap<NodeId, BoundProp>,
    /// The shown slots of the main being written, each with what its use
    /// passes on.
    forwards: HashMap<NodeId, Vec<Forwarded>>,
    /// [`Self::params`] by owner, and [`Self::why_inline`] by root: both read
    /// only the document and are asked again at every level of a nesting.
    params_memo: RefCell<HashMap<NodeId, Rc<Vec<Param>>>>,
    inline_memo: RefCell<HashMap<NodeId, Option<String>>>,
    /// The page being written's frame filling the window, if it is one.
    window: Option<NodeId>,
    /// How the element just built was placed, taken by [`Self::node`] as soon
    /// as the build returns: set last, after the children, so it is the
    /// element's own.
    placed: Option<Placed>,
    /// Each screen whose timeline is written, with how many tracks it plays and
    /// how many instance clocks it sets.
    timelines: Vec<(NodeId, usize, usize)>,
    /// Whether a timeline or a scroll effect was written to follow a scroll or
    /// a view, which the report's last motion line notes.
    scroll_driven: bool,
    /// Whether a timeline was, which reduced motion holds where it keeps a
    /// scroll effect.
    scroll_timeline: bool,
    /// The main whose tree is being written as a component: its tracks play
    /// on its own timeline, on the clock its use sets.
    shown: Option<NodeId>,
    /// How long the shown main's timeline waits for the transition a switch
    /// to it plays, and the custom property that gates it (`Motion::switch`).
    switch: Option<(u32, String)>,
    /// Set by a child instance root that sets its own clock and is animated
    /// by an instance's timeline around it: the clock of that timeline, which
    /// the element being built passes down, and the set of properties the root
    /// reads it in (`motion::passed_set`).
    parent_clock: Option<(mastik_core::motion::Clock, usize)>,
    /// The strokes whose keyed trim a picture wrote as a dash pattern its
    /// element's `--m-trim-*` reach, by layer and stroke.
    trims_written: Vec<(NodeId, mastik_core::ItemId)>,
}

/// The components made so far.
#[derive(Default)]
struct Components {
    /// By owner: the set for a variant, else the main.
    by_owner: HashMap<NodeId, Signature>,
    /// In the order finished, so a component comes after those it uses.
    list: Vec<Component>,
    /// Component names taken, lowercase ([`unique_file`]).
    names: HashSet<String>,
    /// Each kit's folder under `components`, by kit id.
    kit_dirs: HashMap<String, String>,
    /// The components whose root is a button or a link, by name.
    interactive: HashSet<String>,
    /// The components whose root is a marked Plain root, a `div` taking focus,
    /// which a button or a link may not hold either, by name.
    focusable: HashSet<String>,
}

/// What a use of a component needs to know of it.
#[derive(Clone)]
struct Signature {
    name: String,
    params: Rc<Vec<Param>>,
}

/// Why code export cannot give layer `id` an element of its own to animate: it
/// is a mask, or an ancestor is written as one picture, by the same test the
/// walk tiers with. `None` when it can, a picture of its own included. Reads
/// well after "Not keyable: ".
pub(crate) fn motion_blocker(doc: &Document, res: &Resolved, id: NodeId) -> Option<String> {
    let node = doc.get(id)?;
    if node.mask() {
        return Some("it is a mask, which its parent's picture draws".into());
    }
    let walk = Walk::bare(doc, res);
    let mut at = node.parent();
    while let Some(a) = at.and_then(|a| doc.get(a)) {
        if doc.is_page(a.id()) || matches!(a.kind(), NodeKind::Root) {
            break;
        }
        if let Some(why) = walk.css_blocker(a) {
            return Some(format!(
                "it is drawn inside {} {}, which code export writes as one picture ({why})",
                kind_word(a),
                label(a)
            ));
        }
        at = a.parent();
    }
    None
}

/// What a layer's name reads as in the report: its name in quotes, or its kind.
pub(super) fn label(node: &Node) -> String {
    if node.name().is_empty() {
        node.kind().default_name().to_lowercase()
    } else {
        format!("“{}”", node.name())
    }
}

impl<'a> Walk<'a> {
    /// A walk of plain HTML with nothing written yet.
    fn bare(doc: &'a Document, res: &'a Resolved) -> Self {
        Walk {
            doc,
            res,
            classes: Classes::default(),
            text_names: HashMap::new(),
            text_classes: Vec::new(),
            inside: Vec::new(),
            main_written: false,
            report: Report::default(),
            assets: Vec::new(),
            tokens: Tokens::new(doc),
            components: None,
            bound: HashMap::new(),
            forwards: HashMap::new(),
            params_memo: RefCell::default(),
            inline_memo: RefCell::default(),
            window: None,
            placed: None,
            timelines: Vec::new(),
            scroll_driven: false,
            scroll_timeline: false,
            shown: None,
            switch: None,
            parent_clock: None,
            trims_written: Vec::new(),
        }
    }
}

impl Walk<'_> {
    /// One page's root holding `origins`, each placed where it is drawn,
    /// measured from their extent. A lone frame picking its mode by width fills
    /// the window instead: the root `width: 100%` with `min-height` its height,
    /// the frame `left: 0; width: 100%`.
    fn page_root(&mut self, origins: &[NodeId]) -> Element {
        let (doc, res) = (self.doc, self.res);
        // Each page is a document of its own, holding its own main.
        self.main_written = false;
        let view = crate::extent(res, &crate::drawn_origins(doc, origins))
            .unwrap_or(Rect::new(0.0, 0.0, 100.0, 100.0));
        let mut root = Element::new("div", self.classes.mint("page", "page"));
        root.set("position", "relative");
        root.set("width", px(view.width()));
        root.set("height", px(view.height()));
        // What blends mixes with the page's own layers and never the document
        // behind it, as on the canvas and in every other export.
        if origins.iter().any(|id| res.blends_within(*id)) {
            root.set("isolation", "isolate");
        }
        let offset = Affine::translate(-view.origin().to_vec2());
        let window = match origins {
            [id] => doc.width_pick(*id).is_some().then_some(*id),
            _ => None,
        };
        self.window = window;
        if window.is_some() {
            root.set("width", "100%");
            root.set("min-height", px(view.height()));
            root.style.retain(|(p, _)| *p != "height");
        }
        for id in origins {
            let Some(node) = doc.get(*id) else { continue };
            // An origin's parent is not in the export: it is placed where it is drawn.
            let parent = node
                .parent()
                .and_then(|p| res.world_transform(p))
                .unwrap_or(Affine::IDENTITY);
            let local = offset * parent * res.used_local_of(node);
            let Some(mut el) = self.node(
                *id,
                Place::Free {
                    local,
                    boxed: false,
                },
            ) else {
                continue;
            };
            if window == Some(*id) {
                el.set("left", "0px");
                el.set("width", "100%");
            }
            // The modes its ancestors set, which the export does not hold. The
            // collection picked by width answers to the window, so a layer that is
            // not the window names its mode there even when it is the default.
            let t = doc.variables();
            let by_width = t.by_width().filter(|_| window != Some(*id));
            let mut inherited: Vec<_> = node
                .parent()
                .map(|p| doc.modes_at(p))
                .unwrap_or_default()
                .into_iter()
                .filter(|m| t.mode(*m).is_some() && t.default_of(*m) != Some(*m))
                .collect();
            if let Some(c) = by_width
                && !inherited.iter().any(|m| c.has(*m))
                && let Some(m) = doc.mode_at(*id, c.id)
            {
                inherited.push(m);
            }
            // Each collection inherits on its own: the layer's modes replace
            // only theirs, and its `data-mode` names the rest too.
            let own = node.modes();
            inherited.retain(|m| {
                !own.iter()
                    .any(|o| mastik_core::variable::same_collection(t, *o, *m))
            });
            if let Some(mode) = self.tokens.modes_attr(inherited) {
                match el.attrs.iter_mut().find(|(k, _)| *k == "data-mode") {
                    Some((_, words)) => {
                        words.push(' ');
                        words.push_str(&mode);
                    }
                    None if el.instance.is_some() => el = self.with_mode(el, mode),
                    None => el.attrs.push(("data-mode", mode)),
                }
            }
            root.children.push(Child::Element(Box::new(el)));
        }
        root
    }

    /// The element for `id` placed by `place`, or `None` for a layer that draws
    /// nothing here (hidden, or a mask, which its parent's picture carries).
    ///
    /// A layer a boolean property shows is written hidden or not, and shown by it.
    fn node(&mut self, id: NodeId, place: Place) -> Option<Element> {
        let doc = self.doc;
        let node = doc.get(id)?;
        let shown_by = self
            .bound
            .get(&id)
            .filter(|b| b.kind == PropKind::Boolean)
            .map(|b| b.name.clone());
        // A visibility bound to a variable that varies is a token, so the layer
        // is written whatever it shows here, and shown or hidden by the mode.
        let shown_var = node
            .visible_var()
            .filter(|v| shown_by.is_none() && tokens::varies(doc, *v));
        // A layer a visibility track shows is written hidden at its design time.
        let keyed_hidden = !doc.shown(id) && self.plays_visibility(node);
        // A slice is an export region, never part of the page's code.
        if node.mask()
            || matches!(node.kind(), NodeKind::Slice { .. })
            || (shown_by.is_none() && shown_var.is_none() && !doc.shown(id) && !keyed_hidden)
        {
            return None;
        }
        if keyed_hidden && let Some(why) = self.hidden_unwritable(node, place) {
            self.report.motion(format!(
                "{} {}: its visibility track is left out, since it is hidden at its design \
                 time {why}",
                kind_word(node),
                label(node)
            ));
            return None;
        }
        let mut used = None;
        if self.components.is_some()
            && node.link().is_some()
            && component::instance_root(doc, id) == Some(id)
        {
            match self.why_inline(id) {
                None => used = Some(self.instance(node, place)),
                Some(why) => self
                    .report
                    .inline(format!("instance {}: {why}", label(node))),
            }
        }
        // A use's element is its component root's, written in its own file.
        let element = match &used {
            None => self.element_of(node),
            Some(_) => None,
        };
        // A use keeps the elements its component wrote, so one inside a button,
        // or an interactive or focusable one inside a link, is invalid HTML
        // that only a report can flag.
        if let Some(i) = used.as_ref().and_then(|u| u.instance.as_ref()) {
            let comps = self.components.as_ref().expect("components are on");
            let in_link = self.inside.iter().any(|a| a.interactive());
            let why = if self.inside.contains(&HtmlElement::Button) {
                Some(" sits inside a button, which holds only text and pictures")
            } else if in_link && comps.interactive.contains(&i.component) {
                Some(", which is interactive, sits inside a button or a link")
            } else if in_link && comps.focusable.contains(&i.component) {
                Some(", which takes focus, sits inside a button or a link")
            } else {
                None
            };
            if let Some(why) = why {
                self.report.approximate(format!(
                    "instance {}: its {}{why}, so the HTML is invalid",
                    label(node),
                    i.component
                ));
            }
        }
        if let Some(e) = element {
            self.inside.push(e);
        }
        let used_here = used.is_some();
        let built = match used {
            Some(el) => Some(el),
            None => match self.css_blocker(node) {
                None => Some(self.css_element(node, place)),
                Some(why) => self.picture(node, place, &why),
            },
        };
        if element.is_some() {
            self.inside.pop();
        }
        let placed = self.placed.take();
        let mut el = built?;
        if let Some(e) = element {
            self.write_element(&mut el, node, e);
        }
        if let Some(var) = shown_var {
            // A use's own display is its component root's, which a `display`
            // in its doubled-class rule would override.
            if el.instance.is_some() {
                el = self.around(el, "shown");
            }
            let own = el
                .style
                .iter()
                .find(|(p, _)| *p == "display")
                .map_or_else(|| "block".to_string(), |(_, v)| v.clone());
            el.set("display", self.tokens.shown(var, &own));
        }
        el.shown_by = shown_by;
        el.key = Some(name_step(doc, node));
        el.lineage = Some((node.lineage(), node.lineage_recorded()));
        el.note = (!node.note().is_empty()).then(|| node.note().to_string());
        if let Some(p) = placed {
            self.animate(&mut el, node, p, used_here);
        }
        self.scroll_child(&mut el, node);
        Some(el)
    }

    /// Writes what `node` plays on its screen's timeline onto its element `el`,
    /// drawn as `placed`: the transform split for its offsets, every absolute
    /// field through its custom property, and one animation per track. A
    /// `used` instance is a component's use: its main's tracks on its
    /// root are the component's, and a use wrapped in an element of its own
    /// sets only the clock.
    fn animate(&mut self, el: &mut Element, node: &Node, placed: Placed, used: bool) {
        use mastik_core::motion::Property;
        let doc = self.doc;
        let scope = motion::scope(doc, node, self.shown);
        let who = format!("{} {}", kind_word(node), label(node));
        if let Some(why) = &scope.left_out {
            self.report.motion(format!("{who}: {why}"));
        }
        // An instance root sets the clock its inside plays its main's timeline on.
        let root = component::instance_root(doc, node.id()) == Some(node.id());
        let sets_clock = root
            && motion::instance_clock(doc, node.id(), self.shown, used).is_some_and(|decls| {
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
        let names_view = match (root, self.shown) {
            (true, _) if !used => component::main_of(doc, node.id()),
            (_, Some(shown)) if shown == node.id() => Some(shown),
            _ => None,
        };
        if let Some(main) = names_view.filter(|m| in_view(*m)) {
            let name = motion::view_timeline_name(doc, main);
            el.set("view-timeline", format!("{name} block"));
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
                    "{who}: its use sits in an element setting its mode, so its own keys \
                     are left out"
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
        // A root setting its own clock reads the one around it otherwise: a
        // screen's as written, an instance's through what its parent passes down.
        let reads = match (scope.main, sets_clock) {
            // A root playing its own main's timeline reads the clock it sets itself.
            (Some(_), _) if scope.screen == Some(node.id()) => motion::Reads::Instance,
            (Some(_), true) => {
                let set = motion::passed_set(doc, node.id());
                self.parent_clock = Some((timeline.clock(), set));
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
            switch: match scope.main.is_some() && scope.main == self.shown {
                true => self.switch.clone(),
                false => None,
            },
            beside: None,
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
                    follows: own_follows,
                    layout: false,
                }
            }
            None => parent,
        }));
    }

    /// Writes a scrolling frame as a scroll container on its axis, with no
    /// scrollbar, which the canvas never draws; and, when a timeline follows
    /// it, the scroll timeline that timeline names.
    fn scroll_container(&mut self, el: &mut Element, node: &Node) {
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
    fn scroll_child(&mut self, el: &mut Element, node: &Node) {
        self.scroll_effect(el, node);
        self.pin(el, node);
    }

    /// A *Fixed* or *Sticky* child of a scrolling frame undoes the scroll on
    /// the frame's own scroll timeline: `translate` from 0 to a reach past the
    /// furthest the frame scrolls, over that many px of scroll from 0 (fixed)
    /// or from where the child is placed (sticky), so it moves exactly as far
    /// as the content does, added to a scroll effect's move. Reported where it
    /// cannot be written.
    fn pin(&mut self, el: &mut Element, node: &Node) {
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
        let start = match pin {
            Pin::Fixed => 0.0,
            _ => self
                .res
                .used_local(doc, node.id())
                .map_or(0.0, |t| along(t.translation()).max(0.0)),
        };
        let shift = |v: f64| match across {
            true => format!("{} 0", px(v)),
            false => format!("0 {}", px(v)),
        };
        let held = motion::Motion {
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
            follows: motion::Follows::Scroll {
                timeline: format!(
                    "scroll(nearest {})",
                    if across { "inline" } else { "block" }
                ),
                range: format!("{}px {}px", fmt(start), fmt(start + reach)),
                scope: None,
            },
            layout: true,
        };
        match el.motion.as_mut() {
            Some(m) => m.beside = Some(Box::new(held)),
            None => el.motion = Some(Box::new(held)),
        }
    }

    /// A layer's scroll effect, played on its frame's scroll over its range.
    fn scroll_effect(&mut self, el: &mut Element, node: &Node) {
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
    fn follows(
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
    fn both_ways(&mut self, frame: NodeId) {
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
    fn anims_of(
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
                Property::Visible => self.visibility_within(node).0,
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
    fn offset_path(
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
        let design = mastik_core::motion::eval::sample(track, f64::from(timeline.design_ms))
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
    fn value_through(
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
            el.set("--m-trim-start", fmt(trim.start));
            el.set("--m-trim-end", fmt(trim.end));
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
                let (_, folded, apart) = self.visibility_within(node);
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
    /// around it.
    fn visibility_within(
        &self,
        node: &Node,
    ) -> (
        Option<mastik_core::motion::Track>,
        Vec<NodeId>,
        Option<NodeId>,
    ) {
        use mastik_core::motion::Property as P;
        let doc = self.doc;
        let scope = motion::scope(doc, node, self.shown);
        let Some(own) = scope.tracks.iter().find(|t| t.property == P::Visible) else {
            return (None, Vec::new(), None);
        };
        let late = mastik_core::list::stagger_of(doc, node.id());
        let mut folded: Vec<&mastik_core::motion::Track> = vec![&own.value];
        let mut nodes = Vec::new();
        let mut apart = None;
        let mut at = node.parent().and_then(|p| doc.get(p));
        while let Some(n) = at {
            if n.tracks().iter().any(|t| t.property == P::Visible) {
                let theirs = motion::scope(doc, n, self.shown);
                // The instance root whose clock `node` plays on keys that clock
                // on its main's side, the stagger already on it; what the root
                // takes from the timeline around it plays apart.
                let clock_root = scope.screen == Some(n.id());
                let beside = clock_root && theirs.screen != Some(n.id());
                let same = clock_root
                    || (theirs.screen == scope.screen
                        && theirs.main == scope.main
                        && mastik_core::list::stagger_of(doc, n.id()) == late);
                let tracks = if beside { &theirs.own } else { &theirs.tracks };
                if beside && theirs.tracks.iter().any(|t| t.property == P::Visible) {
                    apart.get_or_insert(n.id());
                }
                match tracks.iter().find(|t| t.property == P::Visible) {
                    Some(t) if same => {
                        folded.push(&t.value);
                        nodes.push(n.id());
                    }
                    _ => {
                        apart.get_or_insert(n.id());
                    }
                }
            }
            at = n.parent().and_then(|p| doc.get(p));
        }
        (Some(motion::all_shown(&folded)), nodes, apart)
    }

    /// Whether a timeline plays a visibility track on `node`.
    fn plays_visibility(&self, node: &Node) -> bool {
        let scope = motion::scope(self.doc, node, self.shown);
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
    fn hidden_unwritable(&self, node: &Node, place: Place) -> Option<&'static str> {
        let id = node.id();
        if matches!(place, Place::Flow { .. }) {
            return Some("in a layout's flow, where CSS would keep its room");
        }
        let used = self.components.is_some()
            && node.link().is_some()
            && component::instance_root(self.doc, id) == Some(id)
            && self.why_inline(id).is_none();
        if used {
            return Some("as a component's use, which keeps the component's own visibility");
        }
        self.css_blocker(node)
            .is_some()
            .then_some("and drawn as a picture, which draws nothing while hidden")
    }

    /// Adds `tracks` and `clocks` to what `screen`'s report line counts.
    fn count(&mut self, screen: NodeId, tracks: usize, clocks: usize) {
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
    fn counted(&self, id: NodeId) -> NodeId {
        if let Some(main) = self.shown {
            return main;
        }
        let mut at = Some(id);
        while let Some(x) = at {
            if mastik_core::query::is_page_frame(self.doc, x) {
                return x;
            }
            at = self.doc.get(x).and_then(|n| n.parent());
        }
        id
    }

    /// The custom property each of `node`'s keyed absolute fields but opacity is
    /// written through ([`motion::value_props`]), over the tracks of both owners;
    /// none outside a timeline that plays.
    fn value_vars(&self, node: &Node) -> Vec<(mastik_core::motion::Property, &'static str)> {
        let scope = motion::scope(self.doc, node, self.shown);
        match scope.screen {
            Some(_) => {
                let all: Vec<_> = scope.tracks.iter().chain(&scope.own).copied().collect();
                motion::value_props(node, &all)
            }
            None => Vec::new(),
        }
    }

    /// Why the instance at `root` cannot be a use of its main's component, or
    /// `None` when it can: when every value it differs from its main in is a
    /// property's, up the chain of copies to the main, apart from its root's
    /// size, which its use sets, and its root's mode, which an element around the
    /// use sets.
    fn why_inline(&self, root: NodeId) -> Option<String> {
        if let Some(why) = self.inline_memo.borrow().get(&root) {
            return why.clone();
        }
        let why = self.why_inline_uncached(root);
        self.inline_memo.borrow_mut().insert(root, why.clone());
        why
    }

    fn why_inline_uncached(&self, root: NodeId) -> Option<String> {
        let doc = self.doc;
        let main = component::main_of(doc, root)?;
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
                    Some(f) => props.extend(f),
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

    /// Whether the instance root `at` keys only what its main's root keys, apart
    /// from its own tracks on the timeline around it.
    fn plays_mains_tracks(&self, at: NodeId) -> bool {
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
    fn unwritable(&self, main: NodeId) -> Option<String> {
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
        }
        None
    }

    /// Whether the layer at `id`, or one under it written as it is, is a picture
    /// holding a layer a property is `bound` to — but for a boolean on the
    /// picture itself, which shows the picture's element.
    fn pictures_bound(&self, id: NodeId, bound: &HashMap<NodeId, Vec<PropKind>>) -> bool {
        let doc = self.doc;
        let Some(n) = doc.get(id) else {
            return false;
        };
        // A use is its own component's to write.
        if n.link().is_some()
            && component::instance_root(doc, id) == Some(id)
            && self.why_inline(id).is_none()
        {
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
    fn varies_by_mode(&self, main: NodeId) -> bool {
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
    fn picture_follows_width(&self, id: NodeId) -> bool {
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
    fn trees(&self, main: NodeId) -> (Vec<NodeId>, NodeId) {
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
    fn prop_default(&self, p: &Property, default: NodeId) -> Option<PropValue> {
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
    fn swap_default(&self, p: &Property) -> Option<NodeId> {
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
    fn params(&self, main: NodeId) -> Rc<Vec<Param>> {
        let owner = variant::owner_of_main(self.doc, main).unwrap_or(main);
        if let Some(p) = self.params_memo.borrow().get(&owner) {
            return p.clone();
        }
        let p = Rc::new(self.params_uncached(main));
        self.params_memo.borrow_mut().insert(owner, p.clone());
        p
    }

    fn params_uncached(&self, main: NodeId) -> Vec<Param> {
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
    fn read(&self, root: NodeId, kind: &ParamKind) -> Option<PropValue> {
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
    fn expected(&self, root: NodeId, p: &Param) -> Option<PropValue> {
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
    fn fields(&self, root: NodeId, kind: &ParamKind) -> Option<Vec<(NodeId, PropKind)>> {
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
    fn shown_copy(&self, root: NodeId, key: &[(String, usize)]) -> Option<NodeId> {
        variant::shown_nested(self.doc, root)
            .into_iter()
            .find(|s| s.path.len() == 1 && s.key == key)
            .map(|s| s.copy)
    }

    /// What the instance at `root` sets apart from what its component draws by
    /// default, by parameter index.
    fn differences(&self, root: NodeId) -> Vec<(usize, PropValue)> {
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
    fn arg(&mut self, v: PropValue) -> Arg {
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
    fn instance(&mut self, node: &Node, place: Place) -> Element {
        let doc = self.doc;
        let main = component::main_of(doc, node.id()).expect("checked by why_inline");
        let sig = self.component(main);
        let kind = self.res.used_kind_of(node).clone();
        let mut el = Element::new("div", self.classes.mint(node.name(), kind.default_name()));
        let bx = self.box_rect(node);
        let placed = self.place(&mut el, node, &kind, bx, place);
        let mut args = Vec::new();
        match self.forwards.get(&node.id()).cloned() {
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
    fn with_mode(&mut self, used: Element, mode: String) -> Element {
        let mut around = self.around(used, "mode");
        around.attrs.push(("data-mode", mode));
        around
    }

    /// `used` inside an element of class `name` that draws no box.
    fn around(&mut self, used: Element, name: &str) -> Element {
        let mut around = Element::new("div", self.classes.mint(name, name));
        around.set("display", "contents");
        around.children.push(Child::Element(Box::new(used)));
        around
    }

    /// The component written from `main`, or from the set it is a variant of,
    /// made the first time it is asked for.
    fn component(&mut self, main: NodeId) -> Signature {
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
        let classes = std::mem::replace(
            &mut self.classes,
            Classes::reserving(self.text_names.values()),
        );
        // A component is its own file: nothing around its use, and no main yet.
        let outer_inside = std::mem::take(&mut self.inside);
        let outer_main = std::mem::replace(&mut self.main_written, false);
        let outer_bound = std::mem::replace(&mut self.bound, bound);
        let outer_forwards = std::mem::replace(&mut self.forwards, forwards);
        let outer_shown = self.shown;
        let outer_switch = self.switch.take();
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
            self.main_written = false;
            self.shown = Some(*t);
            // The default shows on load and an interaction state at once, as
            // the player switches them, with no transition to wait for.
            let after = mastik_core::keying::timeline_of(doc, *t).start
                == mastik_core::motion::Start::AfterTransition;
            let state = marked.as_ref().is_some_and(|(at, _, ties, ..)| {
                node.variant()
                    .get(*at)
                    .is_some_and(|v| ties.contains_key(v))
            });
            self.switch = match *t != default && after && !state && switch_ms > 0 {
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
            self.inside.extend(element);
            let mut root = self.css_element(node, Place::Root);
            if let Some(placed) = self.placed.take() {
                self.animate(&mut root, node, placed, false);
            }
            self.inside.clear();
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
        self.bound = outer_bound;
        self.forwards = outer_forwards;
        self.shown = outer_shown;
        self.switch = outer_switch;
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
                super::states::write(bodies, &m, &mut self.classes, &mut self.report)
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
                    motion::split_roots(one, &joined, &mut self.classes);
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
        self.classes = classes;
        self.inside = outer_inside;
        self.main_written = outer_main;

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

    /// Why `node` cannot be a CSS element, or `None` when it can. Only the
    /// layer's own features count: its children choose their own tier.
    fn css_blocker(&self, node: &Node) -> Option<String> {
        let doc = self.doc;
        let id = node.id();
        let kind = self.res.used_kind_of(node);
        if mastik_core::live_brush::hides_strokes(doc, id) {
            return Some("a live brush".into());
        }
        match kind {
            NodeKind::Artboard { .. } | NodeKind::Group | NodeKind::Rect { .. } => {}
            // CSS has no arc: a wedge or a ring goes out as the outline.
            NodeKind::Ellipse { arc, .. } if !arc.is_whole() => {
                return Some("an arc, which CSS cannot draw".into());
            }
            NodeKind::Ellipse { .. } => {}
            NodeKind::Text { on_path, .. } => {
                if on_path.is_some() {
                    return Some("type on a path".into());
                }
            }
            NodeKind::Polygon { .. } => return Some("a polygon".into()),
            NodeKind::Star { .. } => return Some("a star".into()),
            NodeKind::Line { .. } => return Some("a line".into()),
            NodeKind::Spiral { .. } => return Some("a spiral".into()),
            NodeKind::Arc { .. } => return Some("an arc, which CSS cannot draw".into()),
            NodeKind::Path { .. } => return Some("a vector path".into()),
            NodeKind::Boolean { .. } => return Some("a boolean".into()),
            NodeKind::Root => return Some("the document".into()),
            // `node` never visits one.
            NodeKind::Slice { .. } => return Some("a slice".into()),
        }
        if node
            .children()
            .iter()
            .any(|c| doc.get(*c).is_some_and(Node::mask) && doc.shown(*c))
        {
            return Some("a mask".into());
        }
        // As drawn, so a gradient layout stretched is judged in its drawn form.
        let paint = mastik_core::paint_box::node_paint(doc, self.res, id)
            .unwrap_or_else(|| doc.resolved_paint(id, node.paint()));
        let fills: Vec<&Fill> = paint
            .fills
            .iter()
            .filter(|f| f.visible)
            .map(|f| &f.value)
            .collect();
        let strokes: Vec<&Stroke> = paint
            .strokes
            .iter()
            .filter(|s| s.visible && s.width > 0.0)
            .map(|s| &s.value)
            .collect();
        let size = self.box_rect(node).map(|r| r.size()).unwrap_or_default();
        if let NodeKind::Text { .. } = kind {
            match fills.as_slice() {
                [] => {}
                [f] if matches!(f.brush.drawn(), Brush::Solid(_)) => {}
                _ => return Some("text painted with more than one solid colour".into()),
            }
            if !strokes.is_empty() {
                return Some("stroked text".into());
            }
        } else if !matches!(kind, NodeKind::Group) {
            // `image-rendering` is the element's, so its pictures must agree on it.
            let mut nearest = fills.iter().filter_map(|f| match f.brush.drawn() {
                Brush::Image(img) => Some(img.sampler.quality == ImageQuality::Low),
                _ => None,
            });
            if let Some(first) = nearest.next()
                && nearest.any(|n| n != first)
            {
                return Some("pictures sampled two ways".into());
            }
            for f in &fills {
                match f.brush.drawn() {
                    Brush::Image(img) => {
                        if let Err(why) = image::layer(doc, img, size) {
                            return Some(why);
                        }
                    }
                    // CSS has no offset rows and no gap a tile can keep, and the
                    // SVG fallback carries the `<pattern>` exactly.
                    Brush::Pattern(_) => return Some("a pattern fill".into()),
                    b => {
                        if css::background_layer(b, size).is_none() {
                            return Some("a gradient CSS cannot draw".into());
                        }
                    }
                }
            }
            match strokes.as_slice() {
                [] => {}
                [s] => {
                    if let Some(why) = self.stroke_blocker(node, kind, s) {
                        return Some(why);
                    }
                }
                _ => return Some("more than one stroke".into()),
            }
        }
        let effects = doc.resolved_effects(id, node.effects());
        let visible: Vec<_> = effects.iter().filter(|e| e.visible).collect();
        // CSS's `blur()` and `backdrop-filter` take one radius.
        if visible.iter().any(|e| e.kind.is_progressive()) {
            return Some("a progressive blur".into());
        }
        if visible
            .iter()
            .any(|e| matches!(e.kind, EffectKind::BackgroundBlur { .. }))
        {
            // `backdrop-filter` shows through the element's box, where the canvas
            // shows through the outline.
            if matches!(kind, NodeKind::Group | NodeKind::Text { .. }) {
                return Some("a background blur on a group or on type".into());
            }
            // An element's `filter` applies over its filtered backdrop too, where
            // the canvas leaves the backdrop out of the layer's own effects.
            if visible
                .iter()
                .any(|e| !matches!(e.kind, EffectKind::BackgroundBlur { .. }))
            {
                return Some("a background blur with another effect".into());
            }
        }
        let mut shadows = 0;
        for e in visible {
            match &e.kind {
                EffectKind::LayerBlur { .. } | EffectKind::BackgroundBlur { .. } => {}
                // `drop-shadow()` has no blend mode of its own.
                EffectKind::DropShadow(s) if s.blends() => {
                    return Some("a shadow with a blend mode".into());
                }
                EffectKind::DropShadow(s) if s.spread == 0.0 => shadows += 1,
                EffectKind::DropShadow(_) => return Some("a shadow with spread".into()),
                EffectKind::InnerShadow(_) => return Some("an inner shadow".into()),
                // `backdrop-filter` neither bends at the edge nor lights a rim.
                EffectKind::Glass(_) => return Some("a glass".into()),
                // CSS `filter` has no unsharp mask, nor a noise. One that draws
                // nothing (`effects::any_ink`'s reading) blocks nothing.
                EffectKind::Sharpen { amount, radius } if *amount > 0.0 && *radius > 0.0 => {
                    return Some("a sharpen".into());
                }
                EffectKind::Noise(n) if n.has_ink() => return Some("noise".into()),
                EffectKind::Texture(t) if t.has_ink() => return Some("a texture".into()),
                EffectKind::Filters(f) if !f.is_neutral() => {
                    return Some("colour filters".into());
                }
                EffectKind::Sharpen { .. }
                | EffectKind::Noise(_)
                | EffectKind::Texture(_)
                | EffectKind::Filters(_) => {}
            }
        }
        // CSS chains `drop-shadow()`s, each casting the last one's shadow too.
        if shadows > 1 {
            return Some("more than one drop shadow".into());
        }
        None
    }

    /// Why one stroke has no CSS form here, or `None`. All four sides are an
    /// `outline` offset to the alignment ([`Self::paint`]); per-side widths are
    /// `border`s, which only an inside stroke on a childless rect matches — a
    /// border moves the padding box absolutely positioned children are measured
    /// from.
    fn stroke_blocker(&self, node: &Node, kind: &NodeKind, s: &Stroke) -> Option<String> {
        if !matches!(s.brush.drawn(), Brush::Solid(_)) {
            return Some("a gradient or image stroke".into());
        }
        if !s.dashes.is_empty() {
            return Some("a dashed stroke".into());
        }
        // CSS outlines a whole box; a trim, or one a timeline plays, is SVG's.
        let trim_keyed = node.tracks().iter().any(|t| {
            matches!(
                t.property,
                mastik_core::motion::Property::TrimStart(_)
                    | mastik_core::motion::Property::TrimEnd(_)
            )
        });
        if !s.trim.is_full() || trim_keyed {
            return Some("a trimmed stroke".into());
        }
        if s.drawn_profile(kind).is_some() {
            return Some("a stroke with a width profile".into());
        }
        // An outline offsets an ellipse's radii, which is its parallel curve
        // only for a circle.
        if let NodeKind::Ellipse { size, .. } = kind
            && size.width != size.height
        {
            return Some("a stroked ellipse that is not a circle".into());
        }
        let (square, any_square) = match kind {
            NodeKind::Rect { corner_radii, .. } | NodeKind::Artboard { corner_radii, .. } => (
                mastik_core::geometry::is_square_cornered(corner_radii),
                [
                    corner_radii.top_left,
                    corner_radii.top_right,
                    corner_radii.bottom_right,
                    corner_radii.bottom_left,
                ]
                .iter()
                .any(|r| *r <= 0.0),
            ),
            _ => (false, false),
        };
        let sides = mastik_core::geometry::effective_sides(kind, s);
        if !sides.is_all() {
            // Through a rounded corner CSS tapers one width into the other where
            // the canvas splits the arc between the sides.
            if s.align != StrokeAlign::Inside || !node.children().is_empty() || !square {
                return Some("a per-side stroke CSS borders cannot draw".into());
            }
            return None;
        }
        // An outline's corners are mitred where the radius is zero; the model
        // joins them as asked.
        let mitred =
            s.join == mastik_core::kurbo::Join::Miter && s.miter_limit >= std::f64::consts::SQRT_2;
        if any_square && s.align != StrokeAlign::Inside && !mitred {
            return Some("a stroke with rounded or bevelled corners".into());
        }
        None
    }

    /// `node`'s box in its own space, or `None` for a group without a layout,
    /// which has none.
    fn box_rect(&self, node: &Node) -> Option<Rect> {
        let kind = self.res.used_kind_of(node);
        match kind {
            NodeKind::Group => self
                .res
                .used_frame(node.id())
                .filter(|_| node.display().is_some())
                .map(|s| Rect::from_origin_size((0.0, 0.0), s)),
            _ => mastik_core::geometry::local_bounds(kind, self.res.text_layout(node.id())),
        }
    }

    /// The box a plain group or a boolean placed at `place` scales its contents
    /// with: its drawn contents' box when its insets place it in a box, or when it
    /// sits in such a group itself. `None` for any other layer, and for one whose
    /// insets are inert.
    fn shared_box(&self, node: &Node, place: Place) -> Option<Rect> {
        let pinned = match place {
            Place::Free { boxed, .. } => boxed && node.insets().is_authored(),
            Place::Share { .. } => true,
            _ => false,
        };
        (pinned && container::placed_by_contents(self.res.used_kind_of(node), node.display()))
            .then(|| self.res.contents_box(self.doc, node.id()))
            .flatten()
    }

    /// Tier 1: `node` as an element with declarations, children recursed.
    fn css_element(&mut self, node: &Node, place: Place) -> Element {
        let doc = self.doc;
        let id = node.id();
        let kind = self.res.used_kind_of(node).clone();
        let mut el = Element::new("div", self.classes.mint(node.name(), kind.default_name()));
        let shared = self.shared_box(node, place);
        let bx = self.box_rect(node).or(shared);
        let placed = self.place(&mut el, node, &kind, bx, place);
        if let Some(mode) = self.tokens.modes_attr(node.modes().iter().copied()) {
            el.attrs.push(("data-mode", mode));
        }
        // A frame whose contents pick modes by its width: a container, named
        // after the component whose widths these are.
        if !node.queries().is_empty() {
            let scope = match node.component() {
                true => node.name().to_string(),
                false => mastik_core::component::main_of(doc, id)
                    .and_then(|m| doc.get(m))
                    .map_or_else(|| node.name().to_string(), |m| m.name().to_string()),
            };
            if let Some(words) = self
                .tokens
                .query_attr(doc.variables(), &scope, node.queries())
            {
                el.attrs.push(("data-query", words));
            }
        }
        if let Some(var) = node.opacity_var() {
            el.set("opacity", self.tokens.opacity(var));
        } else {
            let opacity = doc.drawn_opacity(id);
            if opacity < 1.0 {
                el.set("opacity", fmt(f64::from(opacity.max(0.0))));
            }
        }
        if let Some((prop, value)) = crate::svg::blend_decl(doc, node) {
            el.set(prop, value);
        }
        self.effects(&mut el, node);

        let mut over_children = None;
        let mut under_children = None;
        match &kind {
            NodeKind::Rect {
                corner_radii,
                size,
                corner_smoothing,
            } => {
                self.border_radius(&mut el, node, *size, *corner_radii, *corner_smoothing);
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
            }
            NodeKind::Ellipse { size, .. } => {
                el.set("border-radius", "50%");
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
            }
            NodeKind::Artboard {
                size,
                corner_radii,
                corner_smoothing,
            } => {
                if node.clip() {
                    // `clip`, not `hidden`: a hidden box is a scroll container, and a
                    // use's `view()` or `scroll(nearest)` would follow it, not the
                    // frame that scrolls.
                    el.set("overflow", "clip");
                    // A clip is an isolation group on the canvas and in SVG, and
                    // `overflow` makes no stacking context.
                    if crate::svg::holds_blend(doc, node) {
                        el.set("isolation", "isolate");
                    }
                }
                self.scroll_container(&mut el, node);
                self.border_radius(&mut el, node, *size, *corner_radii, *corner_smoothing);
                over_children = self.paint(&mut el, node, *size);
                under_children = self.video_fill(&el, node, *size);
            }
            NodeKind::Text { .. } => {
                self.text(&mut el, node, matches!(place, Place::Share { .. }));
                if let Some(b) = self.bound.get(&id).filter(|b| b.kind == PropKind::Text) {
                    // One value in the first paragraph's style, which is what the
                    // canvas does with a value that is not the main's.
                    if b.styled {
                        self.report.approximate(format!(
                            "text {}: its property is written in one style, which the \
                             main's own text has more than",
                            label(node)
                        ));
                    }
                    el.children.truncate(1);
                    if let NodeKind::Text {
                        content,
                        style,
                        spans,
                        ..
                    } = &kind
                    {
                        let first = spans.runs(style, content.len()).into_iter().next();
                        let s = first.map_or_else(|| (**style).clone(), |(_, s)| s);
                        let value =
                            self.run(Child::Prop(b.name.clone()), &s, style, node, &el.class);
                        if let Some(Child::Element(p)) = el.children.first_mut() {
                            // The value is cased as it arrives, by CSS's rules.
                            if let Some(t) = text_transform(s.case) {
                                p.set("text-transform", t);
                                self.report.approximate(format!(
                                    "text {}: its property is cased by CSS's `text-transform`, \
                                     which cases some letters differently",
                                    label(node)
                                ));
                            }
                            p.children = vec![value];
                        }
                    }
                }
            }
            _ => {}
        }

        if let Some(display) = doc.resolved_display(id)
            && container::is_container(&kind)
        {
            self.display(&mut el, &display, node.spacing_vars());
        } else if matches!(kind, NodeKind::Group) {
            self.report.position(format!(
                "group {}: no layout, so its children are absolutely positioned",
                label(node)
            ));
        }

        let lays_out = node.display().is_some() && container::is_container(&kind);
        let grid = matches!(node.display(), Some(Display::Grid(_)));
        let boxed = matches!(kind, NodeKind::Artboard { .. }) || lays_out;
        if let Some(e) = under_children {
            // The `<video>` is placed against its layer's box.
            if !el.style.iter().any(|(p, _)| *p == "position") {
                el.set("position", "relative");
            }
            el.children.push(Child::Element(Box::new(e)));
        }
        let outer_clock = self.parent_clock.take();
        for child in node.children() {
            let Some(c) = doc.get(*child) else { continue };
            let in_flow = lays_out && !c.insets().is_authored();
            let place = if in_flow {
                Place::Flow { grid }
            } else if let Some(of) = shared {
                Place::Share {
                    local: self.res.used_local_of(c),
                    of,
                }
            } else {
                // Where layout put it: a picture is placed by this alone, and an
                // inset-pinned layer's stored transform is stale.
                Place::Free {
                    local: self.res.used_local_of(c),
                    boxed,
                }
            };
            if let Some(e) = self.node(*child, place) {
                el.children.push(Child::Element(Box::new(e)));
            }
        }
        // A child root that sets its own clock reads the instance clock around
        // it from here, where `--m-*` are still the outer instance's; in the
        // other set from this element's own, if it reads one.
        if let Some((clock, set)) = std::mem::replace(&mut self.parent_clock, outer_clock) {
            for (p, v) in motion::parent_clock(&clock, set) {
                el.set(p, v);
            }
        }
        if let Some(e) = over_children {
            el.children.push(Child::Element(Box::new(e)));
        }
        // A chart reads as one picture named by its layer; its parts, hidden
        // with the subtrees under them, would read as a heap of numbers.
        if node.chart().is_some() {
            el.attrs.push(("role", "img".into()));
            el.attrs.push(("aria-label", node.name().to_string()));
            for c in &mut el.children {
                if let Child::Element(e) = c {
                    e.attrs.push(("aria-hidden", "true".into()));
                }
            }
        }
        self.placed = Some(placed);
        el
    }

    /// Position and size `el` as `place` says. The box's slot is its top-left
    /// before its own transform, which turns it about its centre, CSS's default
    /// `transform-origin` — a group without a layout has no box, so it turns about
    /// its own origin. Answers how the box was placed, which a keyed layer's
    /// transform is split from.
    fn place(
        &mut self,
        el: &mut Element,
        node: &Node,
        kind: &NodeKind,
        bx: Option<Rect>,
        place: Place,
    ) -> Placed {
        let item = node.item();
        let bx_or_point = bx.unwrap_or(Rect::ZERO);
        match place {
            Place::Flow { grid } => {
                el.set("position", "relative");
                self.sizes(el, node, kind, bx, (false, false), true);
                if !grid {
                    if item.grow != 0.0 {
                        el.set("flex-grow", fmt(item.grow));
                    }
                    if item.shrink != 1.0 {
                        el.set("flex-shrink", fmt(item.shrink));
                    }
                    if item.basis != Dimension::Auto {
                        el.set("flex-basis", dimension(item.basis));
                    }
                } else if let Some(area) = item.grid_area {
                    // The area sets all four lines; the item's own are not drawn.
                    // A name the grid lacks is laid `auto` (`container::area_lines`),
                    // where a browser would read it as a named line past the grid,
                    // so it is written only where the template has the area. One
                    // the canvas lays but the template leaves out is reported.
                    let areas = node
                        .parent()
                        .and_then(|p| self.doc.get(p))
                        .and_then(|p| match p.display() {
                            Some(Display::Grid(g)) => Some(g.areas.clone()),
                            _ => None,
                        })
                        .unwrap_or_default();
                    if writable_areas(&areas).iter().any(|a| a.name == area) {
                        el.set("grid-area", area.to_string());
                    } else if areas.iter().any(|a| a.name == area) {
                        self.report.approximate(format!(
                            "{} {}: its grid area “{area}” is one CSS cannot write \
                             beside the grid's others, so it is placed automatically",
                            kind_word(node),
                            label(node)
                        ));
                    }
                    if let Some(j) = item.justify_self {
                        el.set("justify-self", align_items(j));
                    }
                } else {
                    if item.grid_column != Default::default() {
                        el.set(
                            "grid-column",
                            format!(
                                "{} / {}",
                                container::placement_css(item.grid_column.start),
                                container::placement_css(item.grid_column.end)
                            ),
                        );
                    }
                    if item.grid_row != Default::default() {
                        el.set(
                            "grid-row",
                            format!(
                                "{} / {}",
                                container::placement_css(item.grid_row.start),
                                container::placement_css(item.grid_row.end)
                            ),
                        );
                    }
                    if let Some(j) = item.justify_self {
                        el.set("justify-self", align_items(j));
                    }
                }
                if let Some(a) = item.align_self {
                    el.set("align-self", align_items(a));
                }
                // A shape is a replaced element to the layout: it never shrinks or
                // is squeezed below its own size, which an empty `div` would be.
                if replaced(node, kind)
                    && let Some(b) = bx
                {
                    // Not on a ratio's derived side, which the ratio sizes, down
                    // as well as up, from whatever the layout gives the other, nor
                    // on a percentage, which follows its parent down.
                    let derived = |side| {
                        item.aspect_ratio.is_some_and(|r| {
                            r.side == side && r.is_valid() && container::holds_ratio(kind)
                        })
                    };
                    let pct = |d: Dimension| matches!(d, Dimension::Percent(_));
                    if item.min_width == Dimension::Auto
                        && !derived(container::RatioSide::Width)
                        && !pct(item.width)
                    {
                        let w = self.axis_size(node, 0, b.width());
                        el.set("min-width", w);
                    }
                    if item.min_height == Dimension::Auto
                        && !derived(container::RatioSide::Height)
                        && !pct(item.height)
                    {
                        let h = self.axis_size(node, 1, b.height());
                        el.set("min-height", h);
                    }
                }
                if let Some(m) = css::matrix(css::linear(node.transform())) {
                    el.set("transform", m);
                }
            }
            Place::Free { local, boxed } => {
                el.set("position", "absolute");
                let slot = container::slot_of(local, bx_or_point);
                let insets = node.insets();
                let insets_apply = boxed
                    && insets.is_authored()
                    && (container::takes_insets(kind)
                        || container::placed_by_contents(kind, node.display()));
                let mut stretched = (false, false);
                if insets_apply {
                    let m = insets.margin_auto;
                    let (x, x_mid) = margined_axis(
                        el,
                        ("left", "right"),
                        (insets.left, insets.right),
                        (m.left, m.right),
                        slot.x,
                    );
                    let (y, y_mid) = margined_axis(
                        el,
                        ("top", "bottom"),
                        (insets.top, insets.bottom),
                        (m.top, m.bottom),
                        slot.y,
                    );
                    if x_mid || y_mid {
                        let half = |mid: bool| if mid { "-50%" } else { "0" };
                        el.set("translate", format!("{} {}", half(x_mid), half(y_mid)));
                    }
                    stretched = stretched_axes((x, y), insets, kind);
                } else {
                    el.set("left", px(slot.x));
                    el.set("top", px(slot.y));
                }
                self.sizes(el, node, kind, bx, stretched, false);
                if bx.is_none() {
                    el.set("transform-origin", "0 0");
                }
                if let Some(m) = css::matrix(css::linear(local)) {
                    el.set("transform", m);
                }
            }
            Place::Share { local, of } => {
                el.set("position", "absolute");
                // The unturned box's share, turned about its centre as CSS turns
                // by default: the canvas stretches a turned layer's own box and
                // turns that. Text keeps its type size there too. An axis the
                // kind does not stretch on (`share_axes`) keeps the layer's own
                // length at its share's start; an axis the group is flat on
                // keeps its offset in px, as `container::share_of` does.
                match bx {
                    Some(b) => {
                        let at = container::slot_of(local, b);
                        let on = share_axes(kind, b);
                        let axis =
                            |start: f64, len: f64, lo: f64, extent: f64, on: bool| match extent
                                > FLAT_EXTENT
                            {
                                true => (
                                    format!("{}%", fmt((start - lo) / extent * 100.0)),
                                    on.then(|| format!("{}%", fmt(len / extent * 100.0))),
                                ),
                                false => (px(start - lo), None),
                            };
                        let (left, width) = axis(at.x, b.width(), of.x0, of.width(), on.0);
                        let (top, height) = axis(at.y, b.height(), of.y0, of.height(), on.1);
                        let on = (width.is_some(), height.is_some());
                        self.sizes(el, node, kind, bx, on, false);
                        el.set("left", left);
                        el.set("top", top);
                        if let Some(w) = width {
                            el.set("width", w);
                        }
                        if let Some(h) = height {
                            el.set("height", h);
                        }
                        if let Some(m) = css::matrix(css::linear(local)) {
                            el.set("transform", m);
                        }
                    }
                    // With no box to share: at its drawn place from the group's
                    // box, which a resize leaves where it is.
                    None => {
                        self.report.approximate(format!(
                            "{} {}: in a group its insets scale, written at its drawn size",
                            kind_word(node),
                            label(node)
                        ));
                        let slot = container::slot_of(local, bx_or_point);
                        el.set("left", px(slot.x - of.x0));
                        el.set("top", px(slot.y - of.y0));
                        self.sizes(el, node, kind, bx, (false, false), false);
                        if bx.is_none() {
                            el.set("transform-origin", "0 0");
                        }
                        if let Some(m) = css::matrix(css::linear(local)) {
                            el.set("transform", m);
                        }
                    }
                }
            }
            Place::Root => {
                el.set("position", "relative");
                self.sizes(el, node, kind, bx, (false, false), false);
                if bx.is_none() {
                    el.set("transform-origin", "0 0");
                }
            }
        }
        // Every arm turns the box about its centre, or about its origin when
        // it has none (`transform-origin: 0 0`).
        let linear = match place {
            Place::Flow { .. } => css::linear(node.transform()),
            Place::Free { local, .. } | Place::Share { local, .. } => css::linear(local),
            Place::Root => Affine::IDENTITY,
        };
        let (center, top_left) =
            bx.map_or((Point::ZERO, Point::ZERO), |b| (b.center(), b.origin()));
        Placed::Box {
            linear,
            center,
            top_left,
            baked: false,
        }
    }

    /// A box's own size on `axis` (0 width, 1 height): its bound variable's, else
    /// `used` px.
    fn axis_size(&mut self, node: &Node, axis: usize, used: f64) -> String {
        match node.size_vars()[axis] {
            Some(v) => self.tokens.px_floored(v),
            None => px(used),
        }
    }

    /// Width and height as specified: a shape's or a frame's own size, a group's
    /// `LayoutItem` sizes (`auto` hugging, as the model reads it), a text box's
    /// sizing mode. An axis `stretched` between two insets is left to them.
    /// `in_flow` is a layout's item, the only place a frame's typed size is read.
    fn sizes(
        &mut self,
        el: &mut Element,
        node: &Node,
        kind: &NodeKind,
        bx: Option<Rect>,
        stretched: (bool, bool),
        in_flow: bool,
    ) {
        let item = node.item();
        // A bound size stands for the kind's own size, the axis's px.
        let [bound_w, bound_h] = node.size_vars();
        let (w, h): (Option<String>, Option<String>) = match kind {
            NodeKind::Group => {
                if node.display().is_none() {
                    // A pinned one has its contents' box (`Walk::shared_box`).
                    match bx {
                        Some(b) => (Some(px(b.width())), Some(px(b.height()))),
                        None => (Some("0".into()), Some("0".into())),
                    }
                } else {
                    (Some(hug(item.width)), Some(hug(item.height)))
                }
            }
            NodeKind::Artboard { size, .. } if node.display().is_some() => (
                Some(match (item.width, bound_w) {
                    (Dimension::Auto, Some(v)) => self.tokens.px_floored(v),
                    (d, _) => own_or(d, size.width),
                }),
                Some(match (item.height, bound_h) {
                    (Dimension::Auto, Some(v)) => self.tokens.px_floored(v),
                    (d, _) => own_or(d, size.height),
                }),
            ),
            // A frame without a layout: in a layout's flow, a typed size as the
            // layout reads it (a chart's plot is 100% of its grid cell), else
            // its own box, which is all the canvas reads of a free one.
            NodeKind::Artboard { .. } => {
                let s = bx.map(|b| b.size()).unwrap_or_default();
                let typed = |d: Dimension| {
                    (in_flow && matches!(d, Dimension::Px(_) | Dimension::Percent(_)))
                        .then(|| dimension(d))
                };
                (
                    Some(typed(item.width).unwrap_or_else(|| self.axis_size(node, 0, s.width))),
                    Some(typed(item.height).unwrap_or_else(|| self.axis_size(node, 1, s.height))),
                )
            }
            NodeKind::Text { sizing, .. } => match sizing {
                TextSizing::Auto => (None, None),
                TextSizing::AutoHeight(w) => (Some(px(*w)), None),
                TextSizing::Fixed(s) => (Some(px(s.width)), Some(px(s.height))),
            },
            _ => {
                let s = bx.map(|b| b.size()).unwrap_or_default();
                (
                    Some(self.axis_size(node, 0, s.width)),
                    Some(self.axis_size(node, 1, s.height)),
                )
            }
        };
        // A ratio's derived side is left to `aspect-ratio`, as the canvas lays it,
        // unless two insets stretch that side, which the canvas draws by them.
        let ratio = item.aspect_ratio.filter(|r| {
            let derived_stretched = match r.side {
                container::RatioSide::Width => stretched.0,
                container::RatioSide::Height => stretched.1,
            };
            r.is_valid() && container::holds_ratio(kind) && !derived_stretched
        });
        let derived = |side| ratio.is_some_and(|r| r.side == side);
        if let Some(w) = w.filter(|_| !stretched.0 && !derived(container::RatioSide::Width)) {
            el.set("width", w);
        }
        if let Some(h) = h.filter(|_| !stretched.1 && !derived(container::RatioSide::Height)) {
            el.set("height", h);
        }
        if let Some(r) = ratio {
            el.set("aspect-ratio", r.css());
        }
        // `k` is `LayoutItem::limit`'s place; a bound limit is its variable in px.
        for (k, prop) in [
            (0, "min-width"),
            (2, "min-height"),
            (1, "max-width"),
            (3, "max-height"),
        ] {
            match (item.limit_vars[k], item.limit(k)) {
                (Some(var), _) => el.set(prop, self.tokens.px_floored(var)),
                (None, Dimension::Auto) => {}
                (None, d) => el.set(prop, dimension(d)),
            }
        }
    }

    /// A frame's or rect's corners as `border-radius`, smoothing reported as
    /// approximated.
    fn border_radius(
        &mut self,
        el: &mut Element,
        node: &Node,
        size: Size,
        corner_radii: mastik_core::kurbo::RoundedRectRadii,
        corner_smoothing: f64,
    ) {
        let bound = node.corner_vars();
        let r = [
            corner_radii.top_left,
            corner_radii.top_right,
            corner_radii.bottom_right,
            corner_radii.bottom_left,
        ];
        // A bound corner may read 0 in this mode and not in another, so it
        // is rounded wherever `border-radius` is written, and noted alike.
        let rounded = r.iter().any(|r| *r > 0.0) || bound.iter().any(Option::is_some);
        if corner_smoothing > 0.0 && rounded {
            self.report.approximate(format!(
                "{} {}: CSS has no corner smoothing, so its corners are circular",
                kind_word(node),
                label(node)
            ));
        }
        let half = size.width.min(size.height).max(0.0) * 0.5;
        // Clamped per corner as the outline is, so CSS's own proportional
        // scaling never has an overlap to resolve — against the bound size
        // when there is one, since it changes with the mode.
        let sized = node.size_vars().iter().any(Option::is_some);
        let half_css = if sized {
            let w = self.axis_size(node, 0, size.width);
            let h = self.axis_size(node, 1, size.height);
            format!("calc(min({w}, {h}) / 2)")
        } else {
            px(half)
        };
        if rounded {
            // A bound corner needs no floor: CSS clamps a negative radius to 0
            // as the model floors it. Nor a cap, when no value it takes in any
            // mode passes half of a box no variable sizes.
            let all: Vec<String> = r
                .iter()
                .zip(bound)
                .map(|(r, var)| match var {
                    Some(v) if !sized && tokens::at_most(self.doc, v, half) => self.tokens.px(v),
                    Some(v) => format!("min({}, {half_css})", self.tokens.px(v)),
                    None if sized && *r > 0.0 => format!("min({}, {half_css})", px(*r)),
                    None => px(r.clamp(0.0, half)),
                })
                .collect();
            el.set(
                "border-radius",
                if all.iter().all(|x| *x == all[0]) {
                    all[0].clone()
                } else {
                    all.join(" ")
                },
            );
        }
    }

    /// Fills as `background` layers (CSS lists the top one first) and the one
    /// stroke as an `outline` or `border`s. [`Self::css_blocker`] has already
    /// checked that each has a form. Answers the element drawing a frame's
    /// stroke over its children, which goes after them.
    fn paint(&mut self, el: &mut Element, node: &Node, size: Size) -> Option<Element> {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        // The resolved list for the tier's checks, the stored one for bindings;
        // resolving keeps every item in place.
        let stored = node.paint();
        let mut pixelated = false;
        let mut pictured = false;
        // A keyed colour or width is written through its custom property, its
        // design value set beside it.
        use mastik_core::motion::Property as Animated;
        let keyed = self.value_vars(node);
        let var_of = |p: Animated| keyed.iter().find(|(q, _)| *q == p).map(|(_, n)| *n);
        let mut designs = Vec::new();
        let mut stop_designs = Vec::new();
        let mut through = |p: Animated, value: String| match var_of(p) {
            Some(name) => {
                designs.push((name, value.clone()));
                format!("var({name}, {value})")
            }
            None => value,
        };
        // Each layer with whether it is a lone colour, which only a stack needs
        // written as a one-colour gradient.
        let layers: Vec<(String, bool)> = paint
            .fills
            .iter()
            .zip(&stored.fills)
            .filter(|(f, _)| f.visible)
            .rev()
            .filter_map(|(f, s)| match &s.brush {
                BrushSource::Bound { var, alpha } => Some((
                    through(Animated::Fill(s.id), self.tokens.color(*var, *alpha)),
                    true,
                )),
                BrushSource::Literal(Brush::Image(img)) => {
                    let layer = image::layer(self.doc, img, size).ok()?;
                    if !self.assets.iter().any(|(p, _)| *p == layer.path)
                        && let Some(bytes) = image::file(self.doc, &img.image)
                    {
                        self.assets.push((layer.path.clone(), bytes));
                    }
                    pixelated |= layer.pixelated;
                    pictured = true;
                    Some((layer.css, false))
                }
                BrushSource::Literal(_) => match f.brush.drawn() {
                    Brush::Solid(c) => {
                        Some((through(Animated::Fill(s.id), css::color(*c, 1.0)), true))
                    }
                    drawn => {
                        if let Brush::Mesh(_) = drawn {
                            self.report.approximate(format!(
                                "{} {}: {}",
                                kind_word(node),
                                label(node),
                                crate::mesh::AS_PICTURE
                            ));
                            pictured = true;
                        }
                        // A gradient's keyed stop colours go through their
                        // properties; under its own opacity a stop's value
                        // would not be the colour drawn, so none is.
                        match drawn {
                            Brush::Gradient(g) if g.opacity >= 1.0 => {
                                let stop = |i: usize| {
                                    var_of(Animated::StopColor {
                                        fill: s.id,
                                        stop: u16::try_from(i).ok()?,
                                    })
                                };
                                for (i, st) in g.gradient.stops.iter().enumerate() {
                                    if let Some(name) = stop(i) {
                                        let c = st
                                            .color
                                            .to_alpha_color::<mastik_core::peniko::color::Srgb>();
                                        stop_designs.push((name, css::color(c, 1.0)));
                                    }
                                }
                                css::gradient_through(g, size, &stop).map(|l| (l, false))
                            }
                            _ => css::background_layer(drawn, size).map(|l| (l, false)),
                        }
                    }
                },
            })
            .collect();
        for (name, colour) in designs.into_iter().chain(stop_designs) {
            el.set(name, colour);
        }
        if let [(only, _)] = layers.as_slice() {
            el.set("background", only.clone());
        } else if !layers.is_empty() {
            let stack: Vec<String> = layers
                .into_iter()
                .map(|(l, solid)| match solid {
                    true => format!("linear-gradient({l}, {l})"),
                    false => l,
                })
                .collect();
            el.set("background", stack.join(", "));
        }
        if pixelated {
            el.set("image-rendering", "pixelated");
        }
        let kind = self.res.used_kind_of(node);
        let (s, raw) = paint
            .strokes
            .iter()
            .zip(&stored.strokes)
            .find(|(s, _)| s.visible && s.width > 0.0)?;
        let c = match raw.brush {
            BrushSource::Bound { var, alpha } => self.tokens.color(var, alpha),
            BrushSource::Literal(_) => {
                let Brush::Solid(c) = s.brush.drawn() else {
                    return None;
                };
                let c = css::color(*c, 1.0);
                match var_of(Animated::StrokeColor(raw.id)) {
                    Some(name) => {
                        el.set(name, c.clone());
                        format!("var({name}, {c})")
                    }
                    None => c,
                }
            }
        };
        // A keyed width is written through its property unless a variable binds it.
        let keyed_width = var_of(Animated::StrokeWidth(raw.id)).filter(|_| raw.width_var.is_none());
        let sides = mastik_core::geometry::effective_sides(kind, s);
        if sides.is_all() {
            let bound = match (raw.width_var, keyed_width) {
                (Some(var), _) => Some(self.tokens.px_floored(var)),
                (None, Some(name)) => {
                    el.set(name, px(s.width));
                    Some(format!("var({name}, {})", px(s.width)))
                }
                (None, None) => None,
            };
            // A stroke drawn over the children reads the frame's animated values.
            let inherited: Vec<&'static str> = keyed
                .iter()
                .map(|(_, n)| *n)
                .filter(|n| n.starts_with("--m-stroke") && el.style.iter().any(|(p, _)| p == n))
                .collect();
            // `k` times the stroke's width.
            let times = |k: f64| match &bound {
                Some(w) if k == 1.0 => w.clone(),
                Some(w) => format!("calc({w} * {})", fmt(k)),
                None => px(s.width * k),
            };
            let offset = match s.align {
                StrokeAlign::Inside => -1.0,
                StrokeAlign::Center => -0.5,
                StrokeAlign::Outside => 0.0,
            };
            // The canvas strokes a frame over its children, which paint over the
            // frame's own outline: the part inside the box goes on a last child,
            // the part outside stays on a clipping frame, which would clip it. A
            // video fill's `<video>` is such a child, on a rect or an ellipse too.
            let bare = node.children().is_empty() && !self.plays_video(node, size);
            let (own, over) = match (bare, node.clip(), s.align) {
                (true, ..) => (Some((1.0, offset)), None),
                (false, true, StrokeAlign::Outside) => (Some((1.0, 0.0)), None),
                (false, true, StrokeAlign::Center) => (Some((0.5, 0.0)), Some((0.5, -0.5))),
                (false, ..) => (None, Some((1.0, offset))),
            };
            let outline = |el: &mut Element, (width, offset): (f64, f64)| {
                el.set("outline", format!("{} solid {c}", times(width)));
                if offset != 0.0 {
                    el.set("outline-offset", times(offset));
                }
            };
            if let Some(own) = own {
                outline(el, own);
            }
            over.map(|over| {
                let class = self.classes.mint(&format!("{} stroke", el.class), "stroke");
                let mut e = Element::new("div", class);
                for (p, v) in [
                    ("position", "absolute"),
                    ("left", "0"),
                    ("top", "0"),
                    ("width", "100%"),
                    ("height", "100%"),
                    ("pointer-events", "none"),
                    // The frame's corners, which the outline follows.
                    ("border-radius", "inherit"),
                ] {
                    e.set(p, v);
                }
                for name in &inherited {
                    e.set(name, "inherit");
                }
                outline(&mut e, over);
                // No layer's name path: a merged set matches it as its own.
                e.key = Some((String::new(), usize::MAX));
                e
            })
        } else {
            el.set("box-sizing", "border-box");
            // A picture or a mesh is framed on the whole box, not inside the
            // borders.
            if pictured {
                el.set("background-origin", "border-box");
            }
            let [t, r, b, l] = side_widths(sides, s.width);
            // A bound width is every drawn side's, but for custom widths, which
            // carry their own numbers.
            let even = !matches!(sides, StrokeSides::Custom { .. });
            let bound = raw.width_var.filter(|_| even);
            let keyed_width = keyed_width.filter(|_| even);
            if let Some(name) = keyed_width {
                el.set(name, px(s.width));
            }
            for (w, prop) in [
                (t, "border-top"),
                (r, "border-right"),
                (b, "border-bottom"),
                (l, "border-left"),
            ] {
                if w > 0.0 {
                    let width = match (bound, keyed_width) {
                        (Some(var), _) => self.tokens.px_floored(var),
                        (None, Some(name)) => format!("var({name}, {})", px(w)),
                        (None, None) => px(w),
                    };
                    el.set(prop, format!("{width} solid {c}"));
                }
            }
            None
        }
    }

    /// Whether [`Self::video_fill`] lays a `<video>` in `node`: its top visible
    /// fill is a video that plays as one.
    fn plays_video(&self, node: &Node, size: Size) -> bool {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        let top = (paint.fills.iter().zip(&node.paint().fills))
            .filter(|(f, _)| f.visible)
            .map(|(_, s)| s)
            .next_back();
        match top.map(|s| &s.brush) {
            Some(BrushSource::Literal(Brush::Image(img))) => {
                matches!(image::video(self.doc, img, size), Some(Ok(_)))
            }
            _ => false,
        }
    }

    /// A `<video>` playing `node`'s top fill when that is a video, laid under
    /// its children: the `background` [`Self::paint`] wrote keeps the poster,
    /// shown until the video plays. A video under another fill, tiled or turned
    /// stays its poster, reported.
    fn video_fill(&mut self, el: &Element, node: &Node, size: Size) -> Option<Element> {
        let paint = mastik_core::paint_box::node_paint(self.doc, self.res, node.id())
            .unwrap_or_else(|| self.doc.resolved_paint(node.id(), node.paint()));
        let stored = node.paint();
        let shown: Vec<_> = paint
            .fills
            .iter()
            .zip(&stored.fills)
            .filter(|(f, _)| f.visible)
            .map(|(_, s)| s)
            .collect();
        let mut out = None;
        for (i, s) in shown.iter().enumerate() {
            let BrushSource::Literal(Brush::Image(img)) = &s.brush else {
                continue;
            };
            let made = match image::video(self.doc, img, size) {
                None => continue,
                Some(_) if i + 1 < shown.len() => Err("a video under another fill".to_string()),
                Some(made) => made,
            };
            match made {
                Ok(v) => out = Some(self.video_element(el, img, v)),
                Err(why) => self.report.approximate(format!(
                    "{} {}: {why}, written as its poster",
                    kind_word(node),
                    label(node)
                )),
            }
        }
        out
    }

    /// The `<video>` for `v`, its file among the assets, inside a clipping box
    /// when it is cropped or the layer has per-side borders. Muted, looped and
    /// inline, as the canvas plays it, and autoplaying, which browsers allow a
    /// muted video.
    fn video_element(
        &mut self,
        el: &Element,
        img: &mastik_core::ImageBrush,
        v: image::Video,
    ) -> Element {
        if !self.assets.iter().any(|(p, _)| *p == v.src)
            && let Some(bytes) = self.doc.image(&img.image.id).and_then(|e| e.bytes())
        {
            self.assets.push((v.src.clone(), bytes.to_vec()));
        }
        let class = self.classes.mint(&format!("{} video", el.class), "video");
        let mut video = Element::new("video", class);
        video.attrs = vec![
            ("src", v.src),
            ("poster", v.poster),
            ("autoplay", String::new()),
            ("muted", String::new()),
            ("loop", String::new()),
            ("playsinline", String::new()),
            ("aria-hidden", "true".into()),
        ];
        // No layer's name path: a merged set matches it as its own, apart from
        // the stroke drawn over the children.
        video.key = Some((String::new(), usize::MAX - 1));
        let whole = |e: &mut Element| {
            for (p, val) in [
                ("position", "absolute"),
                ("left", "0"),
                ("top", "0"),
                ("width", "100%"),
                ("height", "100%"),
                ("pointer-events", "none"),
                ("border-radius", "inherit"),
            ] {
                e.set(p, val);
            }
        };
        // Per-side borders, which an absolute child sits inside: the poster is
        // framed on the border box, so the video is too, clipped to the padding
        // box so the borders still draw over it, as the canvas strokes the fill.
        let border = |prop: &str| {
            el.style
                .iter()
                .find(|(p, _)| *p == prop)
                .and_then(|(_, v)| v.split(" solid ").next())
                .map(str::to_string)
        };
        let [t, r, b, l] =
            ["border-top", "border-right", "border-bottom", "border-left"].map(border);
        let bordered = [&t, &r, &b, &l].iter().any(|w| w.is_some());
        // `calc()` takes no unitless 0.
        let less = |at: String, w: &Option<String>| match w {
            Some(w) if at == "0" => format!("calc(0px - {w})"),
            Some(w) => format!("calc({at} - {w})"),
            None => at,
        };
        let more = |at: &str, a: &Option<String>, b: &Option<String>| {
            let grow: Vec<&str> = [a, b].into_iter().flatten().map(String::as_str).collect();
            match grow.is_empty() {
                true => at.to_string(),
                false => format!("calc({at} + {})", grow.join(" + ")),
            }
        };
        let (fit, rect) = match v.place {
            image::VideoPlace::Cover | image::VideoPlace::Contain => {
                let fit = match v.place {
                    image::VideoPlace::Cover => "cover",
                    _ => "contain",
                };
                if !bordered {
                    whole(&mut video);
                    video.set("object-fit", fit);
                    return video;
                }
                let rect = [
                    less("0".into(), &l),
                    less("0".into(), &t),
                    more("100%", &l, &r),
                    more("100%", &t, &b),
                ];
                (fit, rect)
            }
            image::VideoPlace::Exact(at) => {
                let rect = [
                    less(px(at.x0), &l),
                    less(px(at.y0), &t),
                    px(at.width()),
                    px(at.height()),
                ];
                ("fill", rect)
            }
        };
        let class = self.classes.mint(&format!("{} video box", el.class), "box");
        let mut clip = Element::new("div", class);
        whole(&mut clip);
        clip.set("overflow", "hidden");
        clip.key = video.key.clone();
        let [left, top, width, height] = rect;
        video.set("position", "absolute");
        for (p, val) in [
            ("left", left),
            ("top", top),
            ("width", width),
            ("height", height),
        ] {
            video.set(p, val);
        }
        video.set("object-fit", fit);
        clip.children.push(Child::Element(Box::new(video)));
        clip
    }

    /// The effect stack as `filter`: blurs first, the one drop shadow after, as
    /// the model casts shadows from the blurred layer.
    /// A keyed number or colour reads its custom property, the design value set
    /// beside it; a blur's radius is halved into CSS's deviation in `calc()`.
    fn effects(&mut self, el: &mut Element, node: &Node) {
        use mastik_core::motion::Property as Animated;
        let effects = self.doc.resolved_effects(node.id(), node.effects());
        // Resolved for the numbers, stored for the bindings, item for item.
        let both: Vec<_> = effects
            .iter()
            .zip(node.effects())
            .filter(|(e, _)| e.visible)
            .map(|(e, s)| (e.kind.clone(), s.vars, s.id))
            .collect();
        let keyed = self.value_vars(node);
        let mut designs: Vec<(&'static str, String)> = Vec::new();
        let mut through = |p: Animated, value: String| match keyed.iter().find(|(q, _)| *q == p) {
            Some((_, name)) => {
                designs.push((name, value.clone()));
                format!("var({name}, {value})")
            }
            None => value,
        };
        let half = fmt(mastik_core::effect::BLUR_DEVIATION);
        // A radius as CSS's blur takes it: its deviation, or the keyed radius
        // `written` through its property, halved.
        let deviation = |written: String, radius: f64| match written.starts_with("var(") {
            true => format!("calc({written} * {half})"),
            false => px(mastik_core::effect::deviation(radius)),
        };
        let mut parts = Vec::new();
        for (kind, vars, id) in &both {
            if let EffectKind::LayerBlur { radius, .. } = kind {
                let blur = match vars[EFFECT_BLUR] {
                    Some(v) => format!("calc({} * 0.5)", self.tokens.px_floored(v)),
                    None => deviation(through(Animated::Blur(*id), px(*radius)), *radius),
                };
                parts.push(format!("blur({blur})"));
            }
        }
        for (kind, vars, id) in &both {
            if let EffectKind::DropShadow(s) = kind {
                let x = match vars[EFFECT_X] {
                    Some(v) => self.tokens.px(v),
                    None => through(Animated::ShadowX(*id), px(s.offset.x)),
                };
                let y = match vars[EFFECT_Y] {
                    Some(v) => self.tokens.px(v),
                    None => through(Animated::ShadowY(*id), px(s.offset.y)),
                };
                let blur = match vars[EFFECT_BLUR] {
                    Some(v) => format!("calc({} * 0.5)", self.tokens.px_floored(v)),
                    None => deviation(through(Animated::ShadowBlur(*id), px(s.blur)), s.blur),
                };
                let colour = through(Animated::ShadowColor(*id), css::color(s.color, 1.0));
                parts.push(format!("drop-shadow({x} {y} {blur} {colour})"));
            }
        }
        if !parts.is_empty() {
            el.set("filter", parts.join(" "));
        }
        let mut backdrop: Vec<String> = Vec::new();
        for (kind, vars, id) in &both {
            if let EffectKind::BackgroundBlur { radius, .. } = kind {
                backdrop.push(match vars[EFFECT_BLUR] {
                    Some(v) => format!("blur(calc({} * 0.5))", self.tokens.px_floored(v)),
                    None => format!(
                        "blur({})",
                        deviation(through(Animated::Blur(*id), px(*radius)), *radius)
                    ),
                });
            }
        }
        if !backdrop.is_empty() {
            el.set("backdrop-filter", backdrop.join(" "));
        }
        for (name, value) in designs {
            el.set(name, value);
        }
    }

    /// A container's own layout declarations; `bound` its gap and padding
    /// bindings, in `Display::spacing`'s order.
    fn display(&mut self, el: &mut Element, display: &Display, bound: [Option<VarId>; 6]) {
        let pad = display.padding();
        let (column_gap, row_gap) = display.gaps();
        match display {
            Display::Flex(f) => {
                el.set("display", "flex");
                // A direction or wrap bound to a string that holds only their
                // words is its token, written bare (`tokens::keywords`).
                let direction = f
                    .direction_var
                    .filter(|v| self.tokens.keywords(self.doc, *v));
                let wrap = f.wrap_var.filter(|v| self.tokens.keywords(self.doc, *v));
                // Scoped wider, the string's words are not CSS's: drawn as now.
                let loose = [(f.direction_var, direction), (f.wrap_var, wrap)]
                    .into_iter()
                    .any(|(b, k)| k.is_none() && b.is_some_and(|v| tokens::varies(self.doc, v)));
                if loose {
                    self.report.approximate(
                        "a flex direction or wrap is bound to a string scoped wider than \
                         them, and written for one mode"
                            .to_string(),
                    );
                }
                match direction {
                    Some(v) => el.set("flex-direction", self.tokens.var(v)),
                    None if f.direction != FlexDirection::Row => {
                        el.set("flex-direction", f.direction.css())
                    }
                    None => {}
                }
                match wrap {
                    Some(v) => el.set("flex-wrap", self.tokens.var(v)),
                    None if f.wrap != FlexWrap::NoWrap => el.set("flex-wrap", f.wrap.css()),
                    None => {}
                }
                el.set("justify-content", justify(f.justify_content));
                el.set("align-items", align_items(f.align_items));
                if f.wrap != FlexWrap::NoWrap || wrap.is_some() {
                    el.set("align-content", align_content(f.align_content));
                }
            }
            Display::Grid(g) => {
                el.set("display", "grid");
                el.set("grid-template-columns", container::tracks_css(&g.columns));
                el.set("grid-template-rows", container::tracks_css(&g.rows));
                if !g.areas.is_empty() {
                    el.set(
                        "grid-template-areas",
                        container::areas_css(
                            &writable_areas(&g.areas),
                            container::track_count(&g.columns),
                            container::track_count(&g.rows),
                        ),
                    );
                }
                if g.auto_flow != GridAutoFlow::Row {
                    el.set("grid-auto-flow", "column");
                }
                el.set("justify-content", align_content(g.justify_content));
                if let Some(j) = g.justify_items {
                    el.set("justify-items", align_items(j));
                }
                if let Some(a) = g.align_items {
                    el.set("align-items", align_items(a));
                }
                el.set("align-content", align_content(g.align_content));
            }
        }
        let mut length = |v: f64, var: Option<VarId>| match var {
            Some(var) => Some(self.tokens.px(var)),
            None => (v != 0.0).then(|| px(v)),
        };
        if let Some(g) = length(column_gap, bound[0]) {
            el.set("column-gap", g);
        }
        if let Some(g) = length(row_gap, bound[1]) {
            el.set("row-gap", g);
        }
        let sides: Vec<Option<String>> = (0..4).map(|i| length(pad[i], bound[2 + i])).collect();
        if sides.iter().any(Option::is_some) {
            el.set(
                "padding",
                sides
                    .into_iter()
                    .map(|s| s.unwrap_or_else(|| "0".into()))
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
    }

    /// A text node: the face on the element, a `p` per paragraph, its runs as
    /// [`Self::run`] writes them, and the content already cased as the canvas
    /// cases it. `shared` is text a pinned group scales, whose box is a wrap
    /// width whatever its sizing (`container::resized`).
    fn text(&mut self, el: &mut Element, node: &Node, shared: bool) {
        let kind = self.res.used_kind_of(node);
        let NodeKind::Text {
            content,
            style,
            spans,
            block,
            sizing,
            ..
        } = kind
        else {
            return;
        };
        let paint = self.doc.resolved_paint(node.id(), node.paint());
        let ink = paint
            .fills
            .iter()
            .zip(&node.paint().fills)
            .find(|(f, _)| f.visible)
            .map(|(f, stored)| (f.brush.drawn().clone(), &stored.brush, stored.id));
        let colour = match ink {
            Some((_, BrushSource::Bound { var, alpha }, id)) => {
                Some((self.tokens.color(*var, *alpha), id))
            }
            Some((Brush::Solid(c), _, id)) => Some((css::color(c, 1.0), id)),
            _ => None,
        };
        match colour {
            // A keyed colour is written through its custom property.
            Some((c, id)) => match self
                .value_vars(node)
                .into_iter()
                .find(|(p, _)| *p == mastik_core::motion::Property::Fill(id))
            {
                Some((_, name)) => {
                    el.set(name, c.clone());
                    el.set("color", format!("var({name}, {c})"));
                }
                None => el.set("color", c),
            },
            // Text with no ink is black, as on the canvas.
            None => el.set("color", "#000000"),
        }
        for (p, v) in face(style, None) {
            el.set(p, v);
        }
        let vars = node.text_vars();
        let content_var = vars[mastik_core::variable::TEXT_CONTENT];
        if let Some(var) = vars[mastik_core::variable::TEXT_FAMILY] {
            el.set(
                "font-family",
                format!("{}, sans-serif", self.tokens.var(var)),
            );
        }
        // A bound type number in the unit its literal holds, a % as hundredths of
        // an em, within the ranges the model keeps it to (`variable::TextVars`).
        let em = |l: Option<mastik_core::Length>| matches!(l, Some(mastik_core::Length::Em(_)));
        if let Some(var) = vars[mastik_core::variable::TEXT_SIZE] {
            el.set("font-size", format!("max(1px, {})", self.tokens.px(var)));
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_WEIGHT] {
            el.set(
                "font-weight",
                format!("clamp(1, round({}), 1000)", self.tokens.var(var)),
            );
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_LINE_HEIGHT] {
            let v = match em(style.line_height) {
                true => format!("max(0, calc({} / 100))", self.tokens.var(var)),
                false => self.tokens.px_floored(var),
            };
            el.set("line-height", v);
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_LETTER_SPACING] {
            let v = match em(Some(style.letter_spacing)) {
                true => format!("calc({} * 0.01em)", self.tokens.var(var)),
                false => self.tokens.px(var),
            };
            el.set("letter-spacing", v);
        }
        // A content that varies by mode is each mode's text, shown by a hidden
        // token of that mode; a property's value replaces it anyway.
        let prop = self
            .bound
            .get(&node.id())
            .is_some_and(|b| b.kind == PropKind::Text);
        let by_mode = content_var
            .filter(|v| !prop && tokens::varies(self.doc, *v))
            .and_then(|v| Some((v, tokens::strings_by_mode(self.doc, v)?)));
        if let Some(var) = content_var
            && tokens::varies(self.doc, var)
            && by_mode.is_none()
        {
            self.report.approximate(format!(
                "text {}: its content is bound to a variable and written for one mode",
                label(node)
            ));
        }
        // CSS's `normal` reads a different metrics table per browser and platform,
        // so an automatic line height is written as the height the canvas laid.
        let runs = spans.runs(style, content.len());
        if style.line_height.is_none()
            && let Some(layout) = self.res.text_layout(node.id())
        {
            el.set("line-height", px(layout.line_height));
            if runs.iter().any(|(_, s)| {
                s.line_height.is_none()
                    && (s.font_size != style.font_size || s.font_family != style.font_family)
            }) {
                self.report.approximate(format!(
                    "text {}: an automatic line height under a run of another size or font",
                    label(node)
                ));
            }
        }
        el.text_class = self.text_class(node, el);
        // On each paragraph, not here: the indentation between `p`s would be kept.
        let white_space = if matches!(sizing, TextSizing::Auto) && !shared {
            "pre"
        } else {
            "pre-wrap"
        };
        if block.vertical_align != mastik_core::VerticalAlign::Top {
            el.set("display", "flex");
            el.set("flex-direction", "column");
            el.set(
                "justify-content",
                match block.vertical_align {
                    mastik_core::VerticalAlign::Middle => "center",
                    _ => "flex-end",
                },
            );
        }
        // CSS's `text-overflow` never fires on text that wraps, and the canvas's
        // cut is its own.
        if block.overflow != mastik_core::TextOverflow::Visible {
            el.set("overflow", "hidden");
            if block.overflow == mastik_core::TextOverflow::Ellipsis
                && self.res.text_layout(node.id()).is_some_and(|l| l.truncated)
            {
                self.report.approximate(format!(
                    "text {}: an ellipsis where the text overflows",
                    label(node)
                ));
            }
        }
        if block.max_lines > 0 || block.trim != mastik_core::BoxTrim::None {
            self.report
                .approximate(format!("text {}: a line limit or box trim", label(node)));
        }
        // The canvas's shaper infers the base direction, which the page does not.
        if content.chars().any(right_to_left) {
            self.report
                .approximate(format!("text {}: right-to-left text", label(node)));
        }
        let versions: Vec<(String, Option<String>)> = match by_mode {
            Some((var, values)) => values
                .into_iter()
                .map(|(text, modes)| {
                    let t = self.doc.variables();
                    let show = self.tokens.shown_in(t, var, modes, "contents");
                    (text, show)
                })
                .collect(),
            None => vec![(content.to_string(), None)],
        };
        for (content, show) in versions {
            let paras = self.paragraphs(el, node, &content, white_space, kind);
            match show {
                Some(display) => {
                    let mut wrap = Element::new(
                        "span",
                        self.classes.mint(&format!("{} mode", el.class), "mode"),
                    );
                    wrap.set("display", display);
                    wrap.children = paras;
                    el.children.push(Child::Element(Box::new(wrap)));
                }
                None => el.children.extend(paras),
            }
        }
    }

    /// The element `node` is written as, or `None` for Automatic. One HTML
    /// refuses where the layer now sits — a later move can put a link in a
    /// button the menu never would — is written as Automatic, and reported.
    fn element_of(&mut self, node: &Node) -> Option<HtmlElement> {
        use HtmlElement as H;
        let offered = mastik_core::element::offered(node.kind())?;
        let e = node.element().filter(|e| offered.contains(e))?;
        let around = |f: &dyn Fn(HtmlElement) -> bool| self.inside.iter().any(|a| f(*a));
        let why = if around(&|a| a == H::Button) {
            Some("inside a button, which holds only text and pictures".to_string())
        } else if e.interactive() && around(&|a| a.interactive()) {
            Some("a button or a link cannot sit inside another".into())
        } else if e == H::Main && self.main_written {
            Some("a page has one main".into())
        } else if e == H::Main && around(&|a| a.bars_main()) {
            Some("the main sits only inside plain boxes".into())
        } else if matches!(e, H::Header | H::Footer)
            && around(&|a| matches!(a, H::Header | H::Footer))
        {
            Some("a header or footer cannot sit inside another".into())
        } else {
            None
        };
        if let Some(why) = why {
            self.report.element(format!(
                "{}: written as Automatic, not <{}>: {why}",
                label(node),
                e.tag()
            ));
            return None;
        }
        if e == H::Main {
            self.main_written = true;
        }
        Some(e)
    }

    /// Write `el`, drawn for `node`, as `e`: its tag, the attributes and the
    /// resets that make it draw as the `div` it replaces, and phrasing content
    /// inside a button or a heading. A layer drawn as a picture keeps its tag.
    fn write_element(&mut self, el: &mut Element, node: &Node, e: HtmlElement) {
        use HtmlElement as H;
        if el.markup.is_some() || el.tag == "img" {
            self.report.element(format!(
                "{}: drawn as a picture, so not written as <{}>",
                label(node),
                e.tag()
            ));
            // A picture holds no layers, so the page's main is still to come.
            if e == H::Main {
                self.main_written = false;
            }
            return;
        }
        el.tag = e.tag();
        match e {
            H::Button => {
                el.attrs.insert(0, ("type", "button".into()));
                // A text style's class sets the face, which `font` would undo.
                let reset: Vec<_> = BUTTON_RESET
                    .iter()
                    .filter(|(p, _)| el.text_class.is_none() || *p != "font")
                    .copied()
                    .collect();
                reset_first(el, &reset);
                phrasing(el);
            }
            H::Link => {
                if !node.href().is_empty() {
                    el.attrs.push(("href", node.href().to_string()));
                }
                reset_first(el, LINK_RESET);
            }
            H::List => {
                reset_first(
                    el,
                    &[("list-style", "none"), ("margin", "0"), ("padding", "0")],
                );
                self.items(el);
            }
            e if e.heading() => {
                reset_first(el, &[("margin", "0")]);
                phrasing(el);
            }
            _ => {}
        }
    }

    /// A list's children as its items: one written as a plain box becomes the
    /// `li`; any other (an element of its own, a picture, a use) is wrapped in
    /// one that draws no box of its own.
    fn items(&mut self, list: &mut Element) {
        for c in &mut list.children {
            let Child::Element(e) = c else { continue };
            if e.tag == "div" && e.markup.is_none() && e.instance.is_none() {
                e.tag = "li";
                continue;
            }
            let mut li = Element::new(
                "li",
                self.classes.mint(&format!("{} item", e.class), "item"),
            );
            li.set("display", "contents");
            li.children.push(Child::Element(e.clone()));
            *c = Child::Element(Box::new(li));
        }
    }

    /// The class of the text style `node` wears, made the first time one is
    /// met: the style's face, an automatic line height as the px `el` (its first
    /// user) was laid at. A user laid at another height keeps its own.
    fn text_class(&mut self, node: &Node, el: &Element) -> Option<Rc<TextClass>> {
        let id = node.styles().text?;
        if let Some((_, t)) = self.text_classes.iter().find(|(s, _)| *s == id) {
            return Some(t.clone());
        }
        let StyleValue::Text(ts) = &self.doc.styles().get(id)?.value else {
            return None;
        };
        // A colour a hand-written file left in the style is no part of it.
        let mut style = face(&mastik_core::style::type_part(ts), None);
        if ts.line_height.is_none()
            && let Some((_, laid)) = el.style.iter().find(|(p, _)| *p == "line-height")
            && let Some(slot) = style.iter_mut().find(|(p, _)| *p == "line-height")
        {
            slot.1 = laid.clone();
        }
        let class = Rc::new(TextClass {
            class: self.text_names.get(&id)?.clone(),
            style,
        });
        self.text_classes.push((id, class.clone()));
        Some(class)
    }

    /// `content`'s paragraphs as text `node` (drawn as `kind`) writes them under
    /// `el`: a `p` each holding its runs, the content cased as the canvas cases it.
    fn paragraphs(
        &mut self,
        el: &Element,
        node: &Node,
        content: &str,
        white_space: &str,
        kind: &NodeKind,
    ) -> Vec<Child> {
        let NodeKind::Text {
            style,
            spans,
            para_spans,
            paragraph,
            ..
        } = kind
        else {
            return Vec::new();
        };
        let runs = spans.runs(style, content.len());
        // Length-preserving, so the runs' ranges index it as they do `content`.
        let cased = mastik_core::text::cased_text(content, &runs);
        let shown = cased.as_deref().unwrap_or(content);
        let vars = node.text_vars();
        let mut out = Vec::new();
        let mut start = 0;
        let mut first = true;
        for para in content.split('\n') {
            let end = start + para.len();
            let p_style = para_spans.resolve(paragraph, start);
            let mut p = Element::new("p", String::new());
            let mut decl: Vec<(&'static str, String)> = Vec::new();
            decl.push(("margin", "0".into()));
            let wraps = p_style.wrap == mastik_core::WrapMode::Wrap;
            decl.push((
                "white-space",
                if wraps { white_space } else { "pre" }.into(),
            ));
            // A paragraph with no spacing of its own draws the bound default —
            // asked of the spans, since one of its own may equal this mode's value.
            let own = para_spans.as_slice().iter().any(|s| {
                (s.start..s.end).contains(&start)
                    && matches!(s.attr, mastik_core::ParaAttr::Spacing(_))
            });
            let bound = vars[mastik_core::variable::TEXT_PARAGRAPH_SPACING].filter(|_| !own);
            if !first && let Some(var) = bound {
                let v = match paragraph.spacing {
                    mastik_core::Length::Em(_) => {
                        format!("calc({} * 0.01em)", self.tokens.var(var))
                    }
                    mastik_core::Length::Px(_) => self.tokens.px(var),
                };
                decl.push(("margin-top", v));
            } else if !first && !p_style.spacing.is_zero() {
                decl.push(("margin-top", px(p_style.spacing.resolve(style.font_size))));
            }
            decl.push((
                "text-align",
                text_align(p_style.align, p_style.direction).into(),
            ));
            // The model only translates the last line, as `text-align-last` does.
            if p_style.align == mastik_core::TextAlign::Justify {
                match p_style.justify_last {
                    mastik_core::JustifyLast::Start => {}
                    mastik_core::JustifyLast::Center => {
                        decl.push(("text-align-last", "center".into()))
                    }
                    mastik_core::JustifyLast::End => decl.push(("text-align-last", "right".into())),
                }
            }
            match p_style.word_break {
                mastik_core::WordBreak::Normal => {}
                mastik_core::WordBreak::BreakAll => decl.push(("word-break", "break-all".into())),
                mastik_core::WordBreak::KeepAll => decl.push(("word-break", "keep-all".into())),
            }
            match p_style.overflow_wrap {
                mastik_core::OverflowWrap::Normal => {}
                mastik_core::OverflowWrap::Anywhere => {
                    decl.push(("overflow-wrap", "anywhere".into()))
                }
                mastik_core::OverflowWrap::BreakWord => {
                    decl.push(("overflow-wrap", "break-word".into()))
                }
            }
            if p_style.optical_margins {
                self.report
                    .approximate(format!("text {}: optical margin alignment", label(node)));
            }
            if !p_style.indent.is_zero() {
                if p_style.hanging {
                    self.report
                        .approximate(format!("text {}: a hanging indent", label(node)));
                }
                decl.push(("text-indent", px(p_style.indent.resolve(style.font_size))));
            }
            if !p_style.indent_start.is_zero() {
                decl.push((
                    "padding-inline-start",
                    px(p_style.indent_start.resolve(style.font_size)),
                ));
            }
            if !p_style.indent_end.is_zero() {
                decl.push((
                    "padding-inline-end",
                    px(p_style.indent_end.resolve(style.font_size)),
                ));
            }
            if p_style.marker.is_some() || p_style.level > 0 {
                self.report
                    .approximate(format!("text {}: list markers", label(node)));
            }
            p.style = decl;
            p.class = self.classes.mint(&format!("{} p", el.class), "p");
            for (range, s) in &runs {
                let lo = range.start.max(start);
                let hi = range.end.min(end);
                if lo >= hi {
                    continue;
                }
                let text = Child::Text(shown[lo..hi].to_string());
                let run = self.run(text, s, style, node, &el.class);
                p.children.push(run);
            }
            // An empty paragraph still takes a line.
            if p.children.is_empty() {
                p.children.push(Child::Break);
            }
            out.push(Child::Element(Box::new(p)));
            start = end + 1;
            first = false;
        }
        out
    }

    /// One run's `content` in its own inline box where it needs one: for a face
    /// differing from the node's `base`, a baseline shift (moving the ink, not the
    /// line, as the model does), or a decoration. A decoration is drawn by the box
    /// carrying it and cannot be taken off below it, so it is never the node's:
    /// both on one run nest, the underline outside.
    fn run(
        &mut self,
        content: Child,
        s: &TextStyle,
        base: &TextStyle,
        node: &Node,
        class: &str,
    ) -> Child {
        let mut own = face(s, Some(base));
        let shift = s.baseline_shift.resolve(s.font_size);
        if shift != 0.0 {
            own.push(("position", "relative".into()));
            own.push(("top", px(-shift)));
        }
        let under = s
            .underline
            .as_ref()
            .map(|d| self.decoration(node, "underline", d, s));
        let strike = s
            .strikethrough
            .as_ref()
            .map(|d| self.decoration(node, "line-through", d, s));
        let span = |walk: &mut Self, style: Vec<(&'static str, String)>, child: Child| {
            let mut e = Element::new("span", walk.classes.mint(&format!("{class} span"), "span"));
            e.style = style;
            e.children.push(child);
            Child::Element(Box::new(e))
        };
        match (under, strike) {
            (Some(mut u), Some(t)) => {
                let inner = span(self, t, content);
                own.append(&mut u);
                span(self, own, inner)
            }
            (None, None) if own.is_empty() => content,
            (u, t) => {
                own.extend(u.or(t).unwrap_or_default());
                span(self, own, content)
            }
        }
    }

    /// An underline or a strikethrough (`line`) as the declarations of the box
    /// drawing it. The font decides an absent thickness or offset on both sides;
    /// a style CSS draws its own way, or a strikethrough's offset, is reported.
    fn decoration(
        &mut self,
        node: &Node,
        line: &'static str,
        d: &mastik_core::Decoration,
        s: &TextStyle,
    ) -> Vec<(&'static str, String)> {
        let what = if line == "underline" {
            "underline"
        } else {
            "strikethrough"
        };
        let mut out = vec![("text-decoration-line", line.to_string())];
        let style = match d.style {
            mastik_core::LineStyle::Solid => None,
            mastik_core::LineStyle::Dashed => Some("dashed"),
            mastik_core::LineStyle::Dotted => Some("dotted"),
            mastik_core::LineStyle::Wavy => Some("wavy"),
        };
        if let Some(style) = style {
            out.push(("text-decoration-style", style.into()));
            self.report.approximate(format!(
                "text {}: a dashed, dotted or wavy {what}",
                label(node)
            ));
        }
        if let Some(c) = d.color {
            out.push(("text-decoration-color", css::color(c, 1.0)));
        }
        let thickness = d
            .thickness
            .map_or("from-font".into(), |t| px(t.resolve(s.font_size)));
        out.push(("text-decoration-thickness", thickness));
        if line == "underline" {
            match d.offset {
                // The model's offset is up from the baseline, CSS's down.
                Some(o) => out.push(("text-underline-offset", px(-o.resolve(s.font_size)))),
                None => out.push(("text-underline-position", "from-font".into())),
            }
            if !d.skip_ink {
                out.push(("text-decoration-skip-ink", "none".into()));
            }
        } else if d.offset.is_some() {
            self.report.approximate(format!(
                "text {}: a strikethrough moved off the font's position",
                label(node)
            ));
        }
        out
    }

    /// Tiers 2 and 3: the subtree as inline SVG, or as a PNG when the SVG writer
    /// would approximate it. `why` names what CSS could not draw.
    fn picture(&mut self, node: &Node, place: Place, why: &str) -> Option<Element> {
        let id = node.id();
        let ink = self.res.ink_bounds(id)?;
        let world = self.res.world_transform(id)?;
        let class = self.classes.mint(node.name(), node.kind().default_name());
        // Pictures are linked, so every layer drawing one shares its file.
        let mut linked = HashMap::new();
        let mut files = Vec::new();
        let mut under = vec![id];
        let mut drawn = Vec::new();
        // A video links its poster, which stands still where the canvas plays.
        let mut stilled = false;
        while let Some(at) = under.pop() {
            let Some(n) = self.doc.get(at) else { continue };
            drawn.push(at);
            let paint = self.doc.resolved_paint(at, n.paint());
            let brushes = paint.fills.iter().map(|f| f.brush.drawn());
            for b in brushes.chain(paint.strokes.iter().map(|s| s.brush.drawn())) {
                let Brush::Image(img) = b else { continue };
                let Some(entry) = self.doc.image(&img.image.id) else {
                    continue;
                };
                let key = crate::svg::link_key(&img.image, entry);
                if !linked.contains_key(&key)
                    && let Some((path, bytes)) = image::payload(self.doc, &img.image)
                {
                    stilled |= entry.format.is_video();
                    files.push((path.clone(), bytes));
                    linked.insert(key, path);
                }
            }
            under.extend(n.children());
        }
        // The layers drawn into the picture are never walked, so their keys go.
        for at in drawn.iter().filter(|d| **d != id) {
            let Some(n) = self.doc.get(*at) else { continue };
            if motion::scope(self.doc, n, self.shown).screen.is_some() {
                self.report.motion(format!(
                    "{} {}: inside {} {}, drawn as a picture, so its keys are left out",
                    kind_word(n),
                    label(n),
                    kind_word(node),
                    label(node)
                ));
            }
        }
        // A trim a timeline plays is written as a dash pattern the keyframes reach.
        let trims: Vec<(usize, mastik_core::ItemId)> = node
            .tracks()
            .iter()
            .filter_map(|t| match t.property {
                mastik_core::motion::Property::TrimStart(item)
                | mastik_core::motion::Property::TrimEnd(item) => Some(item),
                _ => None,
            })
            .filter(|item| motion::trim_blocker(self.res, node, *item).is_none())
            .filter_map(|item| {
                let at = node.paint().strokes.iter().position(|s| s.id == item)?;
                Some((at, item))
            })
            .collect();
        // In its own space, so the same picture in two variants writes the same
        // markup, and a variant tree pairs it with its counterpart.
        let svg = crate::svg::svg_at_zero(
            self.doc,
            self.res,
            &[id],
            linked,
            mastik_core::ExportText::Live,
            trims.iter().map(|(at, _)| (id, *at)).collect(),
        );
        if svg.approximated.is_empty() {
            self.trims_written
                .extend(trims.iter().map(|(_, item)| (id, *item)));
        }
        let mut pic = if svg.approximated.is_empty() {
            self.report.position(format!(
                "{} {}: {why}, written as inline SVG",
                kind_word(node),
                label(node)
            ));
            if stilled {
                self.report.approximate(format!(
                    "{} {}: {}",
                    kind_word(node),
                    label(node),
                    crate::svg::STILLED
                ));
            }
            for (path, bytes) in files {
                if !self.assets.iter().any(|(p, _)| *p == path) {
                    self.assets.push((path, bytes));
                }
            }
            let mut e = Element::new("svg", class.clone());
            e.markup = Some(content_ids(&svg.svg, &drawn).replacen(
                "<svg ",
                &format!("<svg class=\"{class}\" "),
                1,
            ));
            e
        } else {
            for what in &svg.approximated {
                self.report.approximate(format!(
                    "{} {}: {what}, so it is a PNG",
                    kind_word(node),
                    label(node)
                ));
            }
            let opts = crate::png::RasterOpts {
                scale: 2.0,
                ..Default::default()
            };
            let raster = crate::png::raster_of(self.doc, self.res, &[id], &opts)?;
            let bytes = crate::png::encode_rgba8(&raster.rgba, raster.width, raster.height);
            // The same picture shares one file, so its uses pair across variants;
            // another takes a free name, since a class is unique only in its file.
            let path = match self.assets.iter().find(|(_, b)| *b == bytes) {
                Some((p, _)) => p.clone(),
                None => {
                    let mut path = format!("assets/{class}.png");
                    let mut n = 1;
                    while self.assets.iter().any(|(p, _)| *p == path) {
                        n += 1;
                        path = format!("assets/{class}-{n}.png");
                    }
                    self.assets.push((path.clone(), bytes));
                    path
                }
            };
            let mut e = Element::new("img", class.clone());
            e.attrs.push(("src", path));
            e.attrs.push(("alt", node.name().to_string()));
            e
        };
        if self.picture_follows_width(id) {
            self.report.approximate(format!(
                "{} {}: drawn as a picture in the frame's width mode, which a wider \
                 or narrower window does not change",
                kind_word(node),
                label(node)
            ));
        }
        // On the element, not only inside it: an `<svg>` or an `<img>` is drawn
        // alone, so a mode written within blends with nothing of the page.
        if let Some((prop, value)) = crate::svg::blend_decl(self.doc, node) {
            pic.set(prop, value);
        }
        pic.set("position", "absolute");
        pic.set("left", "0");
        pic.set("top", "0");
        pic.set("width", px(ink.width()));
        pic.set("height", px(ink.height()));
        pic.set("transform-origin", "0 0");
        let at_ink = Affine::translate(ink.origin().to_vec2());
        // A path or a line stretched between its insets, or a picture in a group
        // its insets scale: a box the insets or the share place, and the picture
        // filling it as the canvas stretches the points — the geometry box as
        // the view, scaled unevenly, the stroke not scaled. An axis it does not
        // stretch on keeps the ink as its view, at its size, so a flat rule (no
        // height to scale) still draws. Its offset into the box is a whole
        // number, the view starting that far out: Chrome snaps a replaced
        // element's box to the pixel, and a fractional `top` moved the stroke by
        // up to half a pixel. A PNG has no view, so it is placed in the box by
        // percentages of it.
        let markup = pic.markup.is_some();
        if (markup || matches!(place, Place::Share { .. }))
            && let Some(Stretching {
                mut holder,
                placed,
                view: g,
                stretched: on,
                into_own,
            }) = self.stretching_holder(node, ink, world, place, markup)
        {
            if on.0 || on.1 {
                self.report_stretch_distortion(node, &drawn, pic.markup.as_deref());
            }
            if let Some(m) = pic.markup.take() {
                let span = |on: bool, g0: f64, g1: f64, len: f64| match on {
                    true => (g0, g1, "0".to_string(), "100%".to_string()),
                    false => {
                        let out = g0.ceil();
                        (g0 - out, len, px(-out), px(len - (g0 - out)))
                    }
                };
                let (x0, x1, left, width) = span(on.0, g.x0, g.x1, ink.width());
                let (y0, y1, top, height) = span(on.1, g.y0, g.y1, ink.height());
                let m = match into_own {
                    Some(t) => wrapped_markup(&m, t),
                    None => m,
                };
                pic.markup = Some(stretched_markup(&m, Rect::new(x0, y0, x1, y1)));
                pic.set("left", left);
                pic.set("top", top);
                pic.set("width", width);
                pic.set("height", height);
                pic.set("overflow", "visible");
            } else {
                let span = |on: bool, g0: f64, g1: f64, len: f64| {
                    let extent = g1 - g0;
                    match on && extent > FLAT_EXTENT {
                        true => (
                            format!("{}%", fmt(-g0 / extent * 100.0)),
                            format!("{}%", fmt(len / extent * 100.0)),
                        ),
                        false => (px(-g0), px(len)),
                    }
                };
                let (left, width) = span(on.0, g.x0, g.x1, ink.width());
                let (top, height) = span(on.1, g.y0, g.y1, ink.height());
                pic.set("left", left);
                pic.set("top", top);
                pic.set("width", width);
                pic.set("height", height);
            }
            holder.children.push(Child::Element(Box::new(pic)));
            self.placed = Some(placed.holding());
            return Some(holder);
        }
        match place {
            // A component's root is only ever a CSS element (`Walk::why_inline`).
            Place::Free { .. } | Place::Share { .. } | Place::Root => {
                let local = match place {
                    Place::Free { local, .. } => local,
                    // From the share's box, where the group's element starts.
                    Place::Share { local, of } => Affine::translate(-of.origin().to_vec2()) * local,
                    _ => Affine::IDENTITY,
                };
                // The picture is in world space; `local` maps this layer into the
                // parent element, `world` into the world.
                let to_parent = local * world.inverse() * at_ink;
                set_transform(&mut pic, to_parent);
                self.placed = Some(Placed::Picture {
                    to_parent,
                    to_layer: world.inverse() * at_ink,
                });
                Some(pic)
            }
            Place::Flow { .. } => {
                // A box in the flow holding the picture, so the layout around it
                // is kept.
                let kind = self.res.used_kind_of(node).clone();
                let bx = self.box_rect(node);
                let mut holder =
                    Element::new("div", self.classes.mint(&format!("{class} box"), "box"));
                let placed = self.place(&mut holder, node, &kind, bx, place);
                let origin = bx.map(|b| b.origin().to_vec2()).unwrap_or_default();
                let to_box = Affine::translate(-origin) * world.inverse() * at_ink;
                set_transform(&mut pic, to_box);
                holder.children.push(Child::Element(Box::new(pic)));
                self.placed = Some(placed.holding());
                Some(holder)
            }
        }
    }

    /// For a picture of a path or a line that its insets stretch, or of any
    /// layer in a pinned group, the box that holds it ([`Stretching`]). `None`
    /// for anything else, and for one drawn turned, skewed or scaled that
    /// stretches one way only, or that is a PNG (`markup` false), which keeps
    /// its size, reported.
    fn stretching_holder(
        &mut self,
        node: &Node,
        ink: Rect,
        world: Affine,
        place: Place,
        markup: bool,
    ) -> Option<Stretching> {
        let kind = self.res.used_kind_of(node).clone();
        let insets = node.insets();
        let shared = self.shared_box(node, place);
        let stretched = match place {
            // A picture in a group its insets scale takes its share on the axes
            // its kind stretches on, and is placed by it on the others.
            Place::Share { .. } => {
                let bx = self.box_rect(node).or(shared)?;
                share_axes(&kind, bx)
            }
            Place::Free { .. } if !markup => return None,
            Place::Free { boxed: true, .. }
                if insets.is_authored()
                    && (matches!(kind, NodeKind::Path { .. } | NodeKind::Line { .. })
                        || shared.is_some()) =>
            {
                let both = (
                    insets.left.is_some() && insets.right.is_some(),
                    insets.top.is_some() && insets.bottom.is_some(),
                );
                stretched_axes(both, insets, &kind)
            }
            _ => return None,
        };
        let share = matches!(place, Place::Share { .. });
        if !(share || stretched.0 || stretched.1) {
            return None;
        }
        let bx = self.box_rect(node).or(shared)?;
        if css::is_translation(world) {
            let view = bx + (world.translation() - ink.origin().to_vec2());
            let class = self.classes.mint(&format!("{} box", node.name()), "box");
            let mut holder = Element::new("div", class);
            let placed = self.place(&mut holder, node, &kind, Some(bx), place);
            return Some(Stretching {
                holder,
                placed,
                view,
                stretched,
                into_own: None,
            });
        }
        // Drawn turned, skewed or scaled: the picture is taken back into the
        // layer's own axes, where its box is `bx`, and the holder's CSS and its
        // ancestors' turn it again. Only for markup that stretches both ways,
        // since an axis kept at its size keeps the world ink as its view.
        if !markup || stretched != (true, true) || world.determinant().abs() < 1e-12 {
            let why = match share {
                true => "in a group its insets scale",
                false => "stretched between its insets",
            };
            self.report.approximate(format!(
                "{} {}: {why} while turned or scaled, written at its drawn size",
                kind_word(node),
                label(node)
            ));
            return None;
        }
        let into_own = world.inverse() * Affine::translate(ink.origin().to_vec2());
        let class = self.classes.mint(&format!("{} box", node.name()), "box");
        let mut holder = Element::new("div", class);
        let placed = self.place(&mut holder, node, &kind, Some(bx), place);
        Some(Stretching {
            holder,
            placed,
            view: bx,
            stretched,
            into_own: Some(into_own),
        })
    }

    /// Reports what a stretched picture of `node` (its layers `drawn`, its
    /// `markup` if inline SVG) scales with it that the canvas keeps in units:
    /// type, effects, image fills, rounded corners and arcs, and a PNG's
    /// strokes. Inline SVG's strokes are kept by `stretched_markup`; anything
    /// else scales as the canvas scales it.
    fn report_stretch_distortion(&mut self, node: &Node, drawn: &[NodeId], markup: Option<&str>) {
        let mut what = Vec::new();
        let has = |tag: &str| markup.is_some_and(|m| m.contains(tag));
        if markup.is_none() {
            what.push("strokes");
        }
        if has("<text") {
            what.push("type");
        }
        if has("<filter") || markup.is_none() {
            what.push("effects");
        }
        if has("<pattern") {
            what.push("image and pattern fills");
        }
        let kinds = || {
            drawn
                .iter()
                .filter_map(|id| self.doc.get(*id))
                .map(|n| self.res.used_kind_of(n))
        };
        if kinds().any(rounded) {
            what.push("rounded corners");
        }
        // An arc stretched on its own is never asked: it stretches on no axis.
        if kinds().any(|k| matches!(k, NodeKind::Arc { .. })) {
            what.push("arcs");
        }
        let Some(last) = what.pop() else {
            return;
        };
        let list = match what.is_empty() {
            true => last.to_string(),
            false => format!("{} and {last}", what.join(", ")),
        };
        self.report.approximate(format!(
            "{} {}: stretched as one picture, which scales its {list} with it",
            kind_word(node),
            label(node),
        ));
    }
}

/// Whether `kind` has a rounded corner, which a stretched picture scales
/// unevenly and the canvas keeps at its radius.
fn rounded(kind: &NodeKind) -> bool {
    match kind {
        NodeKind::Rect { corner_radii, .. } | NodeKind::Artboard { corner_radii, .. } => [
            corner_radii.top_left,
            corner_radii.top_right,
            corner_radii.bottom_right,
            corner_radii.bottom_left,
        ]
        .iter()
        .any(|r| *r > 0.0),
        NodeKind::Path { corner_radii, .. } => corner_radii.iter().any(|r| *r > 0.0),
        NodeKind::Polygon { corner_radius, .. } | NodeKind::Star { corner_radius, .. } => {
            *corner_radius > 0.0
        }
        _ => false,
    }
}

/// Whether anything under `origins` is a variant, or an instance of one, of a
/// set with an interaction state.
fn holds_marked_set(doc: &Document, origins: &[NodeId]) -> bool {
    let marked = |id: NodeId| {
        component::main_of(doc, id)
            .or(Some(id))
            .and_then(|m| variant::set_of(doc, m).or(Some(m)))
            .and_then(|s| doc.get(s)?.set()?.interaction())
            .is_some()
    };
    mastik_core::build::subtree_nodes(doc, origins)
        .into_iter()
        .any(marked)
}

/// `svg` with each def id that names a layer (`grad-<node>-…`, `fx-<node>`)
/// renamed for the picture's content: the layer's place (in `drawn`, then any
/// other layer an id names, as a baked live brush's copies, in the order they
/// appear) and a hash of the markup so renamed. The same picture drawn by
/// another layer writes the same ids, so the two pair; a different one gets ids
/// of its own, since inline SVGs on one page share one id space.
fn content_ids(svg: &str, drawn: &[NodeId]) -> String {
    let mut tokens: Vec<String> = (drawn.iter())
        .map(|n| n.to_wire().replace(':', "_"))
        .collect();
    for token in id_tokens(svg) {
        if !tokens.contains(&token) {
            tokens.push(token);
        }
    }
    // An id names its layer as `-<token>` followed by `-`, `"` or `)`.
    let rename = |text: &str, from: &dyn Fn(usize) -> String, to: &dyn Fn(usize) -> String| {
        let mut out = text.to_string();
        for i in 0..tokens.len() {
            for end in ['-', '"', ')'] {
                out = out.replace(&format!("-{}{end}", from(i)), &format!("-{}{end}", to(i)));
            }
        }
        out
    };
    let wire = |i: usize| tokens[i].clone();
    let place = |i: usize| format!("p{i}");
    let canonical = rename(svg, &wire, &place);
    // FNV-1a, spelled out so an export's ids never change with the toolchain.
    let h = canonical.bytes().fold(0x811c_9dc5_u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    });
    rename(&canonical, &place, &|i| format!("{h:08x}_{i}"))
}

/// Every layer token (a node's wire form, `<actor hex>_<seq>`) the `id="…"`
/// attributes of `svg` name, in the order they first appear.
fn id_tokens(svg: &str) -> Vec<String> {
    let layer = |s: &str| {
        s.split_once('_').is_some_and(|(a, q)| {
            !a.is_empty()
                && !q.is_empty()
                && a.bytes().all(|b| b.is_ascii_hexdigit())
                && q.bytes().all(|b| b.is_ascii_digit())
        })
    };
    let mut out: Vec<String> = Vec::new();
    let values = (svg.split("id=\"").skip(1)).filter_map(|s| s.split('"').next());
    for value in values {
        for part in value.split('-').skip(1) {
            if layer(part) && !out.iter().any(|t| t == part) {
                out.push(part.to_string());
            }
        }
    }
    out
}

/// A marked set's root written as its element: a `<button type="button">`
/// whose rule resets what the browser draws on one, an `<a>`, or a `div` taking
/// focus; and with the props driving its states. A root drawn as a picture
/// stays one.
fn as_element(root: &mut Element, live: &Live) {
    if root.markup.is_some() {
        return;
    }
    match live.element {
        RootElement::Button => {
            root.tag = "button";
            root.attrs.insert(0, ("type", "button".into()));
            reset_first(root, BUTTON_RESET);
            phrasing(root);
        }
        RootElement::Link => {
            root.tag = "a";
            if !live.href.is_empty() {
                root.attrs.insert(0, ("href", live.href.clone()));
            }
            reset_first(root, LINK_RESET);
        }
        RootElement::Plain => {
            root.attrs.insert(0, ("tabindex", "0".into()));
        }
    }
    root.live = Some(live.clone());
}

/// What a `button` sets that a `div` does not, undone.
const BUTTON_RESET: &[(&str, &str)] = &[
    ("margin", "0"),
    ("padding", "0"),
    ("border", "0"),
    ("background", "none"),
    ("font", "inherit"),
    ("color", "inherit"),
    ("text-align", "inherit"),
];

/// What an `a` sets that a `div` does not, undone.
const LINK_RESET: &[(&str, &str)] = &[("color", "inherit"), ("text-decoration", "none")];

/// `reset` ahead of all `el`'s own declarations and its alternatives', each
/// only where the rule does not state the property: a reset placed after a
/// longhand (`font` after `font-size`) would win.
fn reset_first(el: &mut Element, reset: &[(&'static str, &str)]) {
    let styles = std::iter::once(&mut el.style).chain(el.alts.iter_mut().map(|a| &mut a.style));
    for style in styles {
        let mut at = 0;
        for (p, v) in reset {
            if !style.iter().any(|(q, _)| q == p) {
                style.insert(at, (*p, (*v).to_string()));
                at += 1;
            }
        }
    }
}

/// Every element under `el` written as phrasing content, which a button or a
/// heading only takes: a box becomes a `span` drawn as the block it was.
fn phrasing(el: &mut Element) {
    for c in &mut el.children {
        let Child::Element(e) = c else { continue };
        if e.markup.is_none()
            && e.instance.is_none()
            && !matches!(e.tag, "span" | "img" | "video" | "a")
        {
            e.tag = "span";
            let styles =
                std::iter::once(&mut e.style).chain(e.alts.iter_mut().map(|a| &mut a.style));
            for style in styles {
                if !style.iter().any(|(p, _)| *p == "display") {
                    style.push(("display", "block".into()));
                }
            }
        }
        phrasing(e);
    }
}

/// `left`/`top` for a translation, else a `transform`.
fn set_transform(el: &mut Element, t: Affine) {
    if css::is_translation(t) {
        let [.., e, f] = t.as_coeffs();
        el.set("left", px(e));
        el.set("top", px(f));
    } else if let Some(m) = css::matrix(t) {
        el.set("transform", m);
    }
}

/// Which of the axes `both` says carry two insets stretch the layer, as
/// `container::place` lays it: one the kind stretches on (`inset_stretch`) and
/// with no auto margin, which centres at the layer's own size instead.
fn stretched_axes(both: (bool, bool), insets: &container::Insets, kind: &NodeKind) -> (bool, bool) {
    let can = container::inset_stretch(kind);
    let m = insets.margin_auto;
    (
        both.0 && can.0 && !(m.left || m.right),
        both.1 && can.1 && !(m.top || m.bottom),
    )
}

/// The grid areas `grid-template-areas` can write: each one the operation would
/// take (`GridArea::is_valid`), but for a later one of a name already kept or
/// sharing a cell with one, which only a file carries and which would make the
/// template one a browser refuses or redraws (`container::areas_are_valid`).
fn writable_areas(areas: &[container::GridArea]) -> Vec<container::GridArea> {
    let mut out: Vec<container::GridArea> = Vec::new();
    for a in areas.iter().filter(|a| a.is_valid()) {
        if out.iter().all(|k| k.name != a.name && !k.overlaps(a)) {
            out.push(*a);
        }
    }
    out
}

/// The extent below which an axis is flat: nothing on it scales, as
/// `container::inset_stretch` and `container::place_in_stretch` read it.
const FLAT_EXTENT: f64 = 1e-6;

/// Which axes a layer of `kind` with the box `bx` stretches on in a group its
/// insets scale, as `container::place_in_stretch` lays it: the axes its kind
/// stretches on (a flat line only along its length, an arc on neither), and
/// never one its box is flat on.
fn share_axes(kind: &NodeKind, bx: Rect) -> (bool, bool) {
    let can = container::inset_stretch(kind);
    (
        can.0 && bx.width() > FLAT_EXTENT,
        can.1 && bx.height() > FLAT_EXTENT,
    )
}

/// The box a stretched picture is drawn in ([`Walk::stretching_holder`]).
struct Stretching {
    /// The element the layer's insets or share place.
    holder: Element,
    /// How the holder was placed.
    placed: Placed,
    /// The picture's `viewBox`: its geometry box in its markup's space, or in
    /// the layer's own space when `into_own` is set.
    view: Rect,
    /// The axes the picture stretches on.
    stretched: (bool, bool),
    /// For a picture drawn turned, skewed or scaled, the transform that takes
    /// its world-axes markup into the layer's own axes.
    into_own: Option<Affine>,
}

/// An inline `<svg>` from the SVG writer with its contents, definitions too,
/// drawn through `t`: a `<g>` just inside the root.
fn wrapped_markup(svg: &str, t: Affine) -> String {
    let open = svg
        .find("<svg")
        .and_then(|s| svg[s..].find('>').map(|e| s + e));
    let (Some(open), Some(close)) = (open, svg.rfind("</svg>")) else {
        return svg.to_string();
    };
    let m = css::matrix(t).unwrap_or_default();
    format!(
        "{}<g transform=\"{m}\">{}</g>{}",
        &svg[..=open],
        &svg[open + 1..close],
        &svg[close..]
    )
}

/// An inline `<svg>` from the SVG writer made to stretch: `view` as its view box,
/// drawn unevenly into whatever box CSS gives it (`preserveAspectRatio="none"`),
/// every shape's stroke kept at its width (`vector-effect`), which is the
/// canvas's rule for a stretched shape. What else the stretch scales is
/// reported (`Walk::report_stretch_distortion`).
fn stretched_markup(svg: &str, view: Rect) -> String {
    let open_end = svg.find('>').unwrap_or(svg.len());
    let (open, rest) = svg.split_at(open_end);
    let open = match (
        open.find("viewBox=\""),
        open.find("viewBox=\"")
            .and_then(|s| open[s + 9..].find('"').map(|e| s + 9 + e)),
    ) {
        (Some(s), Some(e)) => format!(
            "{}viewBox=\"{} {} {} {}\" preserveAspectRatio=\"none\"{}",
            &open[..s],
            fmt(view.min_x()),
            fmt(view.min_y()),
            fmt(view.width()),
            fmt(view.height()),
            &open[e + 1..]
        ),
        _ => open.to_string(),
    };
    let mut rest = rest.to_string();
    for tag in ["<path ", "<line ", "<rect ", "<ellipse "] {
        rest = rest.replace(tag, &format!("{tag}vector-effect=\"non-scaling-stroke\" "));
    }
    open + &rest
}

/// One axis of insets. Answers whether both are set, which stretches the layer.
fn axis(
    el: &mut Element,
    start: &'static str,
    end: &'static str,
    a: Option<LengthPct>,
    b: Option<LengthPct>,
    slot: f64,
) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => {
            el.set(start, length_pct(a));
            el.set(end, length_pct(b));
            true
        }
        (Some(a), None) => {
            el.set(start, length_pct(a));
            false
        }
        (None, Some(b)) => {
            el.set(end, length_pct(b));
            false
        }
        (None, None) => {
            el.set(start, px(slot));
            false
        }
    }
}

/// [`axis`], with auto margins between its two insets placed as core places
/// them (`container::Insets`): pushing the box against one inset, or centring it
/// between the two even when it overflows them, where CSS's own auto margins
/// would leave an overflowing box at its start. A push is the far inset alone; a
/// centre is the midpoint, the box drawn back by half its size through
/// `translate`. Answers whether both insets are set, and whether it centres.
fn margined_axis(
    el: &mut Element,
    (start, end): (&'static str, &'static str),
    (a, b): (Option<LengthPct>, Option<LengthPct>),
    auto: (bool, bool),
    slot: f64,
) -> (bool, bool) {
    match (a, b, auto) {
        (Some(a), Some(b), (true, true)) => {
            let mid = match (a, b) {
                (LengthPct::Percent(a), LengthPct::Percent(b)) => {
                    format!("{}%", fmt((a + 100.0 - b) / 2.0))
                }
                _ => format!("calc(({} + 100% - {}) / 2)", length_pct(a), length_pct(b)),
            };
            el.set(start, mid);
            (true, true)
        }
        (Some(_), Some(b), (true, false)) => {
            el.set(end, length_pct(b));
            (true, false)
        }
        (Some(a), Some(_), (false, true)) => {
            el.set(start, length_pct(a));
            (true, false)
        }
        _ => (axis(el, start, end, a, b, slot), false),
    }
}

fn length_pct(l: LengthPct) -> String {
    match l {
        LengthPct::Px(v) => px(v),
        LengthPct::Percent(v) => format!("{}%", fmt(v)),
    }
}

fn dimension(d: Dimension) -> String {
    match d {
        Dimension::Auto => "auto".into(),
        Dimension::Px(v) => px(v),
        Dimension::Percent(v) => format!("{}%", fmt(v)),
        Dimension::FitContent => "fit-content".into(),
    }
}

/// A group's size: `auto` is the model's hug, which on a block is `fit-content`.
fn hug(d: Dimension) -> String {
    match d {
        Dimension::Auto => "fit-content".into(),
        d => dimension(d),
    }
}

/// A frame's size: its own unless its `LayoutItem` asks otherwise.
fn own_or(d: Dimension, own: f64) -> String {
    match d {
        Dimension::Auto => px(own),
        d => dimension(d),
    }
}

/// Whether the layout treats `node` as a replaced element — anything but text and
/// a container with a layout of its own.
fn replaced(node: &Node, kind: &NodeKind) -> bool {
    match kind {
        NodeKind::Text { .. } => false,
        k => !(container::is_container(k) && node.display().is_some()),
    }
}

fn side_widths(sides: StrokeSides, width: f64) -> [f64; 4] {
    sides.widths(width).map(|w| w.unwrap_or(0.0))
}

fn justify(j: JustifyContent) -> &'static str {
    match j {
        JustifyContent::Start => "flex-start",
        JustifyContent::End => "flex-end",
        JustifyContent::Center => "center",
        JustifyContent::SpaceBetween => "space-between",
        JustifyContent::SpaceAround => "space-around",
        JustifyContent::SpaceEvenly => "space-evenly",
    }
}

fn align_items(a: AlignItems) -> &'static str {
    match a {
        AlignItems::Stretch => "stretch",
        AlignItems::Start => "flex-start",
        AlignItems::End => "flex-end",
        AlignItems::Center => "center",
        AlignItems::Baseline => "baseline",
    }
}

fn align_content(a: AlignContent) -> &'static str {
    match a {
        AlignContent::Stretch => "stretch",
        AlignContent::Start => "flex-start",
        AlignContent::End => "flex-end",
        AlignContent::Center => "center",
        AlignContent::SpaceBetween => "space-between",
        AlignContent::SpaceAround => "space-around",
        AlignContent::SpaceEvenly => "space-evenly",
    }
}

/// `a` under `direction`, as the model resolves it: an explicit direction only
/// picks the side `Start` and `End` mean, the base direction staying the
/// content's.
fn text_align(a: mastik_core::TextAlign, direction: mastik_core::TextDirection) -> &'static str {
    use mastik_core::TextAlign as A;
    use mastik_core::TextDirection as D;
    match (a, direction) {
        (A::Start, D::Auto) => "start",
        (A::End, D::Auto) => "end",
        (A::Start, D::Ltr) | (A::End, D::Rtl) | (A::Left, _) => "left",
        (A::End, D::Ltr) | (A::Start, D::Rtl) | (A::Right, _) => "right",
        (A::Center, _) => "center",
        (A::Justify, _) => "justify",
    }
}

/// CSS's nearest case transform for `case`, `None` for none.
fn text_transform(case: mastik_core::TextCase) -> Option<&'static str> {
    match case {
        mastik_core::TextCase::Original => None,
        mastik_core::TextCase::Upper => Some("uppercase"),
        mastik_core::TextCase::Lower => Some("lowercase"),
        mastik_core::TextCase::Title => Some("capitalize"),
    }
}

/// Whether `c` belongs to a right-to-left script.
fn right_to_left(c: char) -> bool {
    matches!(
        c as u32,
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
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
        None => {
            let mut at = n.parent();
            while let Some(f) = at {
                if scrolls(f) {
                    return Some((f, false));
                }
                at = doc.get(f).and_then(|n| n.parent());
            }
            None
        }
    }
}

/// What a layer is, for the report.
pub(super) fn kind_word(node: &Node) -> &'static str {
    match node.kind() {
        NodeKind::Text { .. } => "text",
        NodeKind::Artboard { .. } => "frame",
        NodeKind::Group => "group",
        _ => "layer",
    }
}

/// The layers from below `top` down to `id`, each as its name and which sibling
/// of that name it is: how the model matches a shown slot across a set's
/// variants and an instance's copies (`variant::ShownNested::key`).
fn name_path(doc: &Document, top: NodeId, id: NodeId) -> Vec<(String, usize)> {
    let mut steps = Vec::new();
    let mut at = Some(id);
    while let Some(n) = at.and_then(|a| doc.get(a)) {
        if n.id() == top {
            steps.reverse();
            return steps;
        }
        steps.push(name_step(doc, n));
        at = n.parent();
    }
    Vec::new()
}

/// `n`'s step in a name path: its name and which sibling of that name it is.
fn name_step(doc: &Document, n: &Node) -> (String, usize) {
    let k = n
        .parent()
        .and_then(|p| doc.get(p))
        .map(|p| {
            p.children()
                .iter()
                .take_while(|c| **c != n.id())
                .filter(|c| doc.get(**c).is_some_and(|c| c.name() == n.name()))
                .count()
        })
        .unwrap_or(0);
    (n.name().to_string(), k)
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

/// Whether `id` is `ancestor` or below it.
fn under(doc: &Document, id: NodeId, ancestor: NodeId) -> bool {
    let mut at = Some(id);
    while let Some(a) = at {
        if a == ancestor {
            return true;
        }
        at = doc.get(a).and_then(Node::parent);
    }
    false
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

/// The runs of ASCII letters and digits in `name`.
fn words(name: &str) -> Vec<String> {
    name.split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

/// `"primary button / hover"` → `PrimaryButtonHover`.
fn component_name(name: &str) -> String {
    let mut out: String = words(name)
        .iter()
        .map(|w| {
            let mut c = w.chars();
            c.next()
                .map(|f| f.to_ascii_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        })
        .collect();
    if out.is_empty() {
        out.push_str("Component");
    } else if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, 'C');
    }
    // A swap prop's binding ends in `Slot` (`jsx::slot_binding`), so no
    // component name does.
    if out.ends_with("Slot") {
        out.push_str("Component");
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

/// `base` as a file or folder name too: off the Windows device names (`Con` +
/// `suffix`), and unique in `taken` ignoring case, as NTFS and APFS compare.
/// `taken` holds lowercase names.
fn unique_file(mut base: String, suffix: &str, taken: &mut HashSet<String>) -> String {
    const DEVICES: &[&str] = &[
        "CON", "PRN", "AUX", "NUL", "COM0", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7",
        "COM8", "COM9", "LPT0", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8",
        "LPT9",
    ];
    if DEVICES.contains(&base.to_ascii_uppercase().as_str()) {
        base.push_str(suffix);
    }
    let mut candidate = base.clone();
    let mut n = 1;
    while taken.contains(&candidate.to_ascii_lowercase()) {
        n += 1;
        candidate = format!("{base}{n}");
    }
    taken.insert(candidate.to_ascii_lowercase());
    candidate
}

/// `base`, or `base2`, `base3`… for the first not in `taken`, which it joins.
fn unique(base: String, taken: &mut HashSet<String>) -> String {
    let mut candidate = base.clone();
    let mut n = 1;
    while taken.contains(&candidate) {
        n += 1;
        candidate = format!("{base}{n}");
    }
    taken.insert(candidate.clone());
    candidate
}

/// A face as declarations: all of it, or with `base` only what differs from it.
/// Case, decorations and baseline shift are a run's own ([`Walk::run`]).
fn face(s: &TextStyle, base: Option<&TextStyle>) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let differs = |f: &dyn Fn(&TextStyle) -> String| base.is_none_or(|b| f(b) != f(s));
    let family = |t: &TextStyle| format!("\"{}\", sans-serif", t.font_family.replace('"', ""));
    if differs(&family) {
        out.push(("font-family", family(s)));
    }
    let size = |t: &TextStyle| px(t.font_size);
    if differs(&size) {
        out.push(("font-size", size(s)));
    }
    let weight = |t: &TextStyle| t.weight.to_string();
    if differs(&weight) {
        out.push(("font-weight", weight(s)));
    }
    let style = |t: &TextStyle| {
        if t.italic {
            "italic".into()
        } else {
            "normal".into()
        }
    };
    if differs(&style) {
        out.push(("font-style", style(s)));
    }
    let line = |t: &TextStyle| match t.line_height {
        None => "normal".to_string(),
        Some(mastik_core::Length::Px(v)) => px(v),
        Some(mastik_core::Length::Em(m)) => fmt(m),
    };
    if differs(&line) {
        out.push(("line-height", line(s)));
    }
    let tracking = |t: &TextStyle| px(t.letter_spacing.resolve(t.font_size));
    if differs(&tracking) && (base.is_some() || !s.letter_spacing.is_zero()) {
        out.push(("letter-spacing", tracking(s)));
    }
    let words = |t: &TextStyle| px(t.word_spacing.resolve(t.font_size));
    if differs(&words) && (base.is_some() || !s.word_spacing.is_zero()) {
        out.push(("word-spacing", words(s)));
    }
    let ink = |t: &TextStyle| t.color.map(|c| css::color(c, 1.0)).unwrap_or_default();
    if s.color.is_some() && differs(&ink) {
        out.push(("color", ink(s)));
    }
    let features = |t: &TextStyle| {
        t.features
            .iter()
            .map(|f| format!("\"{}\" {}", f.tag.as_str(), f.value))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !s.features.is_empty() && differs(&features) {
        out.push(("font-feature-settings", features(s)));
    }
    let axes = |t: &TextStyle| {
        t.variations
            .iter()
            .map(|a| format!("\"{}\" {}", a.tag.as_str(), fmt(a.value)))
            .collect::<Vec<_>>()
            .join(", ")
    };
    if !s.variations.is_empty() && differs(&axes) {
        out.push(("font-variation-settings", axes(s)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A button's resets all come ahead of the root's own declarations, so a
    /// longhand the root sets is never undone by a reset after it.
    ///
    /// flip: `as_element` inserting each reset at its place in the reset list →
    /// fails at "font ahead of font-size".
    #[test]
    fn a_buttons_resets_come_first() {
        let mut root = Element::new("div", "root".into());
        root.set("font-size", "14px");
        root.set("border", "1px solid red");
        let live = Live {
            prop: "state".into(),
            rest: "Default".into(),
            disabled: "disabled".into(),
            disabled_value: None,
            element: RootElement::Button,
            href: String::new(),
            spread: "rest".into(),
        };
        as_element(&mut root, &live);
        let at = |p: &str| root.style.iter().position(|(q, _)| *q == p).unwrap();
        assert!(
            at("font") < at("font-size"),
            "font ahead of font-size: {:?}",
            root.style
        );
        assert_eq!(root.style.iter().filter(|(p, _)| *p == "border").count(), 1);
        assert_eq!(root.style.last().map(|(p, _)| *p), Some("border"));
    }

    /// A picture's def ids follow its content: the same picture drawn by two
    /// layers writes the same ids, a different one other ids.
    ///
    /// flip: `content_ids` leaving the hash out of the ids → fails at "ids of
    /// its own".
    #[test]
    fn a_pictures_ids_follow_its_content() {
        let svg = |node: &str, fill: &str| {
            format!(
                "<svg><defs><linearGradient id=\"grad-{node}-fill0\">{fill}</linearGradient>\
                 </defs><rect fill=\"url(#grad-{node}-fill0)\"/><g filter=\"url(#fx-{node})\"/></svg>"
            )
        };
        let (a, b) = (
            NodeId::from_wire("1:5").unwrap(),
            NodeId::from_wire("1:9").unwrap(),
        );
        let one = content_ids(&svg("1_5", "red"), &[a]);
        let same = content_ids(&svg("1_9", "red"), &[b]);
        let other = content_ids(&svg("1_9", "blue"), &[b]);
        assert_eq!(one, same, "the same picture, the same ids");
        assert!(!one.contains("1_5"), "{one}");
        let id = |s: &str| {
            s.split("id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string()
        };
        assert_ne!(id(&one), id(&other), "ids of its own: {one} / {other}");
        assert!(
            one.contains(&format!("url(#{})", id(&one))),
            "refs follow: {one}"
        );
    }

    /// Ids naming a layer outside `drawn`, as a baked live brush's copies,
    /// which every picture mints alike, follow the content too: two different
    /// pictures keep ids of their own.
    ///
    /// flip: `content_ids` renaming only the layers of `drawn` → fails at
    /// "the copy's ids renamed".
    #[test]
    fn a_baked_copys_ids_follow_its_content() {
        let svg = |fill: &str| {
            format!(
                "<svg><defs><linearGradient id=\"grad-b45eed_2-fill-0\">{fill}</linearGradient>\
                 </defs><rect fill=\"url(#grad-b45eed_2-fill-0)\"/></svg>"
            )
        };
        let (a, b) = (
            NodeId::from_wire("1:5").unwrap(),
            NodeId::from_wire("1:9").unwrap(),
        );
        let one = content_ids(&svg("red"), &[a]);
        let two = content_ids(&svg("blue"), &[b]);
        assert!(!one.contains("b45eed_2"), "the copy's ids renamed: {one}");
        let id = |s: &str| {
            s.split("id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap()
                .to_string()
        };
        assert_ne!(id(&one), id(&two), "ids of its own: {one} / {two}");
        assert!(
            one.contains(&format!("url(#{})", id(&one))),
            "refs follow: {one}"
        );
    }
}
