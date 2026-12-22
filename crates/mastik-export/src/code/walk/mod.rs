//! The DOM core: layers to elements and declarations, each in the first of the
//! three tiers that draws it exactly — CSS, inline SVG, PNG.
//!
//! **Every element establishes its layer's local space**: its top-left is the
//! layer's box origin, so a child's numbers are the model's numbers. Every element
//! is positioned (`relative` in a flow, `absolute` out of one) so siblings paint in
//! tree order, as the model's z-order does.

mod animate;
mod components;
mod element;
mod picture;
mod text;

use super::Report;
use super::css::{self, px};
use super::dom::{self, Arg, Child, Classes, Element, Instance, Live, TextClass, When, slug};
use super::image;
use super::merge;
use super::motion;
use super::states;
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

/// What [`FileCtx::bound`] knows of a property while its main is written.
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
        file: FileCtx {
            classes: Classes::reserving(text_names.values()),
            ..FileCtx::default()
        },
        text_names,
        // The page's name, the component types React and Vue import, and Vue's
        // built-in components, which its template compiler resolves a tag to
        // before any import.
        components: components.then(|| Components {
            names: [
                "app",
                "component",
                "componenttype",
                "transition",
                "transitiongroup",
                "keepalive",
                "teleport",
                "suspense",
                "basetransition",
            ]
            .map(String::from)
            .into(),
            ..Default::default()
        }),
        any_enters: motion::any_enters(doc),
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
                (Drive::Time, true)
                    if s.timeline()
                        .is_some_and(|t| t.start == mastik_core::motion::Start::InView) =>
                {
                    "played on each use's clock from when it enters view".to_string()
                }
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
    if walk.enters {
        walk.report.motion(
            "Browsers without scroll-triggered animations play what starts on entering the view \
             as the page loads"
                .to_string(),
        );
    }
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
    file: FileCtx,
    /// Every text style's class name, by style.
    text_names: HashMap<StyleId, String>,
    /// The text styles worn so far, in the order first met.
    text_classes: Vec<(StyleId, Rc<TextClass>)>,
    report: Report,
    assets: Vec<(String, Vec<u8>)>,
    tokens: Tokens,
    components: Option<Components>,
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
    /// Whether any timeline or use in the document starts on entering the view,
    /// so one that has none is never searched for them.
    any_enters: bool,
    /// Whether a rule was written that waits for the view.
    enters: bool,
    /// Each main's trigger ([`Self::trigger`]), by main: it reads the whole
    /// document and is asked again at every keyed layer.
    trigger_memo: RefCell<HashMap<NodeId, Option<String>>>,
    /// Set by a child instance root that sets its own clock and is animated
    /// by an instance's timeline around it: the clock of that timeline, which
    /// the element being built passes down, the set of properties the root
    /// reads it in (`motion::passed_set`), and its own `motion::trigger_on`.
    parent_clock: Option<(mastik_core::motion::Clock, usize, Option<String>)>,
    /// The strokes whose keyed trim a picture wrote as a dash pattern its
    /// element's `--m-trim-*` reach, by layer and stroke.
    trims_written: Vec<(NodeId, mastik_core::ItemId)>,
}

/// What belongs to the file being written, the page's or a component's: a
/// component swaps in its own while it is written.
#[derive(Default)]
struct FileCtx {
    /// The classes of the file being written: the page's, or a component's.
    classes: Classes,
    /// The elements written around the layer being walked, outermost first.
    inside: Vec<HtmlElement>,
    /// Whether the file being written already holds its one `main`.
    main_written: bool,
    /// The properties of the main being written as a component, by bound layer.
    bound: HashMap<NodeId, BoundProp>,
    /// The shown slots of the main being written, each with what its use
    /// passes on.
    forwards: HashMap<NodeId, Vec<Forwarded>>,
    /// The main whose tree is being written as a component: its tracks play
    /// on its own timeline, on the clock its use sets.
    shown: Option<NodeId>,
    /// How long the shown main's timeline waits for the transition a switch
    /// to it plays, and the custom property that gates it (`Motion::switch`).
    switch: Option<(u32, String)>,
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
    for a in doc.ancestors(id).filter_map(|a| doc.get(a)) {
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
            file: FileCtx::default(),
            text_names: HashMap::new(),
            text_classes: Vec::new(),
            report: Report::default(),
            assets: Vec::new(),
            tokens: Tokens::new(doc),
            components: None,
            params_memo: RefCell::default(),
            inline_memo: RefCell::default(),
            window: None,
            placed: None,
            timelines: Vec::new(),
            scroll_driven: false,
            scroll_timeline: false,
            any_enters: false,
            enters: false,
            trigger_memo: RefCell::default(),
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
        self.file.main_written = false;
        let view = crate::extent(res, &crate::drawn_origins(doc, origins))
            .unwrap_or(Rect::new(0.0, 0.0, 100.0, 100.0));
        let mut root = Element::new("div", self.file.classes.mint("page", "page"));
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
            .file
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
        if self.use_root(node) {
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
            let in_link = self.file.inside.iter().any(|a| a.interactive());
            let why = if self.file.inside.contains(&HtmlElement::Button) {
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
            self.file.inside.push(e);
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
            self.file.inside.pop();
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

fn length_pct(l: LengthPct) -> String {
    match l {
        LengthPct::Px(v) => px(v),
        LengthPct::Percent(v) => format!("{}%", fmt(v)),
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

/// What a layer is, for the report.
pub(super) fn kind_word(node: &Node) -> &'static str {
    match node.kind() {
        NodeKind::Text { .. } => "text",
        NodeKind::Artboard { .. } => "frame",
        NodeKind::Group => "group",
        _ => "layer",
    }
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

/// Whether `id` is `ancestor` or below it.
fn under(doc: &Document, id: NodeId, ancestor: NodeId) -> bool {
    doc.self_and_ancestors(id).any(|a| a == ancestor)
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

/// `base` as a file or folder name too: off the Windows device names (`Con` +
/// `suffix`), and unique in `taken` ignoring case, as NTFS and APFS compare.
/// `taken` holds lowercase names.
fn unique_file(mut base: String, suffix: &str, taken: &mut HashSet<String>) -> String {
    if crate::plan::is_device_name(&base) {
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
    let family = |t: &TextStyle| format!("\"{}\", sans-serif", dom::css_string(&t.font_family));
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

    /// A family name is written as an escaped CSS string: a backslash or quote
    /// cannot end it, and `</style` cannot form to end a Vue style block.
    /// flip: `face` writing the family unescaped → fails at `Brand\`.
    #[test]
    fn a_family_name_is_escaped_as_a_css_string() {
        let family_of = |name: &str| {
            let s = TextStyle {
                font_family: name.into(),
                ..Default::default()
            };
            face(&s, None)
                .into_iter()
                .find(|(k, _)| *k == "font-family")
                .map(|(_, v)| v)
                .unwrap()
        };
        assert_eq!(family_of("Brand\\"), "\"Brand\\\\\", sans-serif");
        assert_eq!(family_of("A\"B"), "\"A\\\"B\", sans-serif");
        assert!(!family_of("x</style>").contains("</style"));
    }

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
}
