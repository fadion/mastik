//! The verb registry: every document edit a caller outside the canvas can name — an
//! MCP tool, a Command Mode line, a headless script — with typed parameters, in one
//! list. A verb reads the document and answers a [`Transaction`] and the ids it minted;
//! the caller commits it, as every edit is committed.
//!
//! Names are the public ones MCP and Command Mode use, so they are spelled for an
//! agent (`set_fills`, `boolean`), not after the builder behind them. Arguments
//! arrive as a JSON object; nodes as their wire form (`"<actor-hex>:<seq>"`), model
//! values (a fill list, a transform) in their serde form.
//!
//! This file holds the types, the checks every call passes and [`VERBS`], each
//! entry naming the function in its family's module that answers it.

use crate::build::{self, Axis, Edge, ZMove};
// `n` with the noun that counts it: "1 match", "3 matches".
use crate::container::{Display, Insets, LayoutItem};
use crate::document::Document;
use crate::effect::Effect;
use crate::export::ExportSpec;
use crate::id::{IdSource, NodeId};
use crate::image::ImageSink;
use crate::item::{Keyed, PastTheEnd, rekey_by_position};
use crate::node::{
    BlendMode, BlockStyle, BoolOp, CharSpans, Fill, NodeKind, ParagraphStyle, Pivot, Stroke,
    TextSizing, TextStyle,
};
use crate::op::{GeometryPatch, OpError, Operation, Transaction};
use crate::resolve::Resolved;
use crate::style::{StyleId, StyleSlot, StyleValue};
use crate::typography::{CharAttr, Length, ParaAttr};
use crate::variable::{Cell, CollectionId, ModeId, VarId, VarKind};
use crate::words::count_as as plural;
use kurbo::Affine;
use rustc_hash::FxHashSet;
use serde_json::{Map, Value};

mod boolean;
mod chart;
mod component;
mod examples;
mod helpers;
mod layer;
mod layout;
mod loose;
mod media;
mod model;
mod motion;
mod names;
mod page;
mod paint;
mod prototype;
mod read;
mod script;
mod structure;
mod style;
mod subtree;
mod tables;
mod text;
mod variable;

use boolean::*;
use chart::*;
use component::*;
use examples::*;
use helpers::*;
use model::*;
use names::*;
use page::*;
use prototype::*;
use read::*;
use structure::*;
use style::*;
use subtree::*;
use variable::*;

pub use crate::keying::design_breaks;
pub use boolean::brush_value;
pub use chart::{chart_options_patch, chart_value, chart_whole};
pub use examples::{example, more_examples};
pub use model::{check_args, check_model, model_shape, variant_fields};
pub use page::GuideIn;
pub use read::{grids_value, guides_value, play_value, reactions_value, shorten};
pub use script::{ScriptError, run_script, substitute};
pub use style::StyleInput;
pub use subtree::{Tree, TreeBinding, tree, tree_to};
pub use tables::{find_table, moved_onto, readers, readers_words};

/// What a parameter takes, for checking an argument before a verb runs and for
/// describing the verb to a caller (an MCP schema, Command Mode's completion).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParamKind {
    /// One node, by its wire form.
    Node,
    /// One or more nodes, as a list of wire forms.
    Nodes,
    Number,
    /// A whole number, zero or more.
    Index,
    Bool,
    Text,
    /// One of these words.
    Choice(&'static [&'static str]),
    /// A model value in its serde form; the name says which type.
    Model(&'static str),
    /// The id of a thing that is not a layer, in the node wire form; the name says
    /// which: a variable, a mode, a collection, a style.
    Id(&'static str),
}

/// One parameter of a [`Verb`].
#[derive(Clone, Copy, Debug)]
pub struct Param {
    pub name: &'static str,
    pub kind: ParamKind,
    pub required: bool,
    pub doc: &'static str,
}

/// A required parameter.
const fn req(name: &'static str, kind: ParamKind, doc: &'static str) -> Param {
    Param {
        name,
        kind,
        required: true,
        doc,
    }
}

/// An optional parameter.
const fn opt(name: &'static str, kind: ParamKind, doc: &'static str) -> Param {
    Param {
        name,
        kind,
        required: false,
        doc,
    }
}

/// What a verb reads and mints with.
pub struct Ctx<'a> {
    pub doc: &'a Document,
    pub res: &'a Resolved,
    pub ids: &'a mut IdSource,
    /// What hashes and sizes a picture's bytes, which core cannot do; `None`
    /// refuses `add_image`.
    pub images: Option<&'a mut dyn ImageSink>,
    /// What measures contrast against a rendered backdrop, which core cannot do;
    /// `None` refuses `fix_contrast`.
    pub contrast: Option<&'a mut dyn crate::contrast::Probe>,
}

/// What a caller lends a script's verbs that core cannot do itself.
#[derive(Default)]
pub struct Lent<'a> {
    pub images: Option<&'a mut dyn ImageSink>,
    pub contrast: Option<&'a mut dyn crate::contrast::Probe>,
}

/// A verb's answer: the edit to commit, the nodes it creates, in order, the id
/// of what else it made (a picture, a variable, a mode, a style) as a caller
/// names it, and a line on what it did.
#[derive(Debug, Default)]
pub struct Done {
    pub tx: Transaction,
    pub created: Vec<NodeId>,
    pub made: Option<String>,
    /// A line on what the edit did that its caller cannot read off the document:
    /// how many matches a replace wrote, what an import left out.
    pub said: Option<String>,
}

impl Done {
    fn edit(tx: Transaction) -> Self {
        Self {
            tx,
            ..Self::default()
        }
    }

    fn ops(ops: Vec<Operation>) -> Self {
        Self::edit(Transaction(ops))
    }

    fn made(tx: Transaction, created: Vec<NodeId>) -> Self {
        Self {
            tx,
            created,
            ..Self::default()
        }
    }

    /// `self`, with `said` saying what it did.
    fn saying(self, said: String) -> Self {
        Self {
            said: Some(said),
            ..self
        }
    }

    /// `ops`, which make the thing whose id is `made`.
    fn making(ops: Vec<Operation>, made: String) -> Self {
        Self {
            made: Some(made),
            ..Self::ops(ops)
        }
    }

    /// `self`, saying what of their motion the instances its edit cuts loose
    /// could not take, as `detach_instance` says it.
    fn saying_stranded(self, doc: &Document) -> Self {
        let dropped = crate::keying::stranded_dropped(doc, &self.tx);
        let said = crate::component::Detached {
            dropped,
            ..Default::default()
        }
        .said();
        match said {
            Some(s) => self.saying(s),
            None => self,
        }
    }
}

/// Why a verb did not answer an edit.
#[derive(thiserror::Error, Debug)]
pub enum VerbError {
    #[error("no verb is called `{0}`")]
    Unknown(String),
    #[error("`{verb}` needs `{param}`")]
    Missing {
        verb: &'static str,
        param: &'static str,
    },
    #[error("`{verb}` takes no `{param}`; it takes {takes}")]
    Unexpected {
        verb: &'static str,
        param: String,
        /// The parameters it does take, written for the refusal.
        takes: String,
    },
    #[error("`{param}` of `{verb}`: {why}")]
    Invalid {
        verb: &'static str,
        param: &'static str,
        why: String,
    },
    #[error("the arguments of `{0}` must be an object")]
    NotAnObject(&'static str),
    #[error(transparent)]
    Refused(#[from] OpError),
    /// Refused: what was asked cannot be done, so nothing changes.
    #[error("{0}")]
    Nothing(&'static str),
    /// Already so: the document holds what was asked, so the call changes
    /// nothing. Inside a `batch` the step is noted and the rest lands, which a
    /// refusal ([`VerbError::Nothing`]) never allows.
    #[error("{0}")]
    Unchanged(&'static str),
}

/// One verb: its public name, a line on what it does, its parameters, and the
/// function that answers it.
pub struct Verb {
    pub name: &'static str,
    pub doc: &'static str,
    pub params: &'static [Param],
    /// Whether its `node` or `nodes` is only read from, so a list's copy may be
    /// named: a component made from its look, a push of its overrides. Its other
    /// node parameters are asked as every verb's are ([`READ_PARAMS`]).
    reads_only: bool,
    run: fn(&mut Ctx<'_>, &Args<'_>) -> Result<Done, VerbError>,
}

impl std::fmt::Debug for Verb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Verb").field("name", &self.name).finish()
    }
}

/// A verb's arguments, checked against its parameters.
pub struct Args<'a> {
    verb: &'static Verb,
    map: &'a Map<String, Value>,
}

impl<'a> Args<'a> {
    /// `value` checked against `verb`'s parameters: an object holding every required
    /// one, no other, each of its kind.
    fn check(verb: &'static Verb, value: &'a Value) -> Result<Self, VerbError> {
        let map = check_args(verb.name, verb.params, value)?;
        Ok(Self { verb, map })
    }

    fn invalid(&self, param: &'static str, why: impl ToString) -> VerbError {
        VerbError::Invalid {
            verb: self.verb.name,
            param,
            why: why.to_string(),
        }
    }

    fn get(&self, name: &'static str) -> Option<&Value> {
        self.map.get(name).filter(|v| !v.is_null())
    }

    /// Whether `name` was given as `null`, which some parameters read as
    /// "clear it".
    fn nulled(&self, name: &'static str) -> bool {
        self.map.get(name).is_some_and(Value::is_null)
    }

    /// The `Node` parameter `name`.
    pub fn node(&self, name: &'static str) -> Result<NodeId, VerbError> {
        let v = self.get(name).ok_or(VerbError::Missing {
            verb: self.verb.name,
            param: name,
        })?;
        wire(v).map_err(|why| self.invalid(name, why))
    }

    /// The `Node` parameter `name`, refused when it names a page: a page has no
    /// placement, opacity, eye, lock, blend or export a user can see or clear.
    pub fn layer(&self, doc: &Document, name: &'static str) -> Result<NodeId, VerbError> {
        let id = self.node(name)?;
        match doc.is_page(id) {
            true => Err(self.invalid(name, "a page is not a layer")),
            false => Ok(id),
        }
    }

    /// The `Nodes` parameter `name`, refused when any names a page, as [`Self::layer`].
    pub fn layers(&self, doc: &Document, name: &'static str) -> Result<Vec<NodeId>, VerbError> {
        let ids = self.nodes(name)?;
        match ids.iter().any(|id| doc.is_page(*id)) {
            true => Err(self.invalid(name, "a page is not a layer")),
            false => Ok(ids),
        }
    }

    /// The `Nodes` parameter `name`.
    pub fn nodes(&self, name: &'static str) -> Result<Vec<NodeId>, VerbError> {
        let Some(Value::Array(list)) = self.get(name) else {
            return Err(self.invalid(name, "expected a list of node ids"));
        };
        list.iter()
            .map(|v| wire(v).map_err(|why| self.invalid(name, why)))
            .collect()
    }

    /// The `Number` parameter `name`, or `None` when an optional one is absent.
    pub fn number(&self, name: &'static str) -> Option<f64> {
        self.get(name).and_then(Value::as_f64)
    }

    /// The `Index` parameter `name`, or `None` when an optional one is absent.
    pub fn index(&self, name: &'static str) -> Option<usize> {
        self.get(name)
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
    }

    /// The `Bool` parameter `name`, or `None` when an optional one is absent.
    pub fn bool(&self, name: &'static str) -> Option<bool> {
        self.get(name).and_then(Value::as_bool)
    }

    /// The `Text` parameter `name`, or `None` when an optional one is absent.
    pub fn text(&self, name: &'static str) -> Option<&str> {
        self.get(name).and_then(Value::as_str)
    }

    /// The `Choice` parameter `name`, or `None` when an optional one is absent.
    pub fn choice(&self, name: &'static str) -> Option<&str> {
        self.text(name)
    }

    /// The `Model` parameter `name`, deserialized from its short forms (hex
    /// colours, paints without their default fields) as well as its own shape.
    pub fn model<T: serde::de::DeserializeOwned>(
        &self,
        name: &'static str,
    ) -> Result<T, VerbError> {
        let v = self.get(name).ok_or(VerbError::Missing {
            verb: self.verb.name,
            param: name,
        })?;
        let v = match self.verb.params.iter().find(|p| p.name == name) {
            Some(p) => loosened(p, v).into_owned(),
            None => v.clone(),
        };
        serde_json::from_value(v).map_err(|e| self.invalid(name, e))
    }

    /// Parameter `name` with its short forms expanded and its words put right, as
    /// JSON: for a patch the verb merges itself.
    fn loose(&self, name: &'static str) -> Option<Value> {
        let v = self.get(name)?;
        Some(match self.verb.params.iter().find(|p| p.name == name) {
            Some(p) => loosened(p, v).into_owned(),
            None => v.clone(),
        })
    }

    /// The `Id` parameter `name`, as the id type it names.
    pub fn id<T: serde::de::DeserializeOwned>(&self, name: &'static str) -> Result<T, VerbError> {
        self.model(name)
    }

    /// The `Id` parameter `name` when given.
    pub fn id_opt<T: serde::de::DeserializeOwned>(
        &self,
        name: &'static str,
    ) -> Result<Option<T>, VerbError> {
        self.model_opt(name)
    }

    /// The `Model` parameter `name` when given.
    pub fn model_opt<T: serde::de::DeserializeOwned>(
        &self,
        name: &'static str,
    ) -> Result<Option<T>, VerbError> {
        match self.get(name) {
            None => Ok(None),
            Some(_) => self.model(name).map(Some),
        }
    }
}

/// The verb called `name`.
pub fn find(name: &str) -> Option<&'static Verb> {
    VERBS.iter().find(|v| v.name == name)
}

/// Check `args` against the verb called `name` and answer its edit.
pub fn call(ctx: &mut Ctx<'_>, name: &str, args: &Value) -> Result<Done, VerbError> {
    let verb = find(name).ok_or_else(|| VerbError::Unknown(name.to_owned()))?;
    let args = by_names(ctx.doc, verb, args)?;
    let args = Args::check(verb, &args)?;
    refuse_list_copies(ctx.doc, verb, &args)?;
    (verb.run)(ctx, &args)
}

/// The node parameters every verb only reads: a style's source look, a main to
/// place, a brush, a page. A list's copy may be named there.
const READ_PARAMS: &[&str] = &["from", "main", "brush", "page"];

/// Refuse a write that names a layer of a list's copy in any node parameter it
/// writes through (a guide's `owner`, a joined path's `other` among them): the
/// copies are made again from the template whenever the list regenerates, so the
/// edit would land and then be lost without a word, or break the regeneration.
/// [`READ_PARAMS`] are let through, and so are `node` and `nodes` of a verb that
/// [`Verb::reads_only`] them.
fn refuse_list_copies(
    doc: &Document,
    verb: &'static Verb,
    args: &Args<'_>,
) -> Result<(), VerbError> {
    for p in verb.params {
        let read = READ_PARAMS.contains(&p.name)
            || (verb.reads_only && matches!(p.name, "node" | "nodes"));
        if read || args.get(p.name).is_none() {
            continue;
        }
        let ids = match p.kind {
            ParamKind::Node => vec![args.node(p.name)?],
            ParamKind::Nodes => args.nodes(p.name)?,
            _ => continue,
        };
        for id in ids {
            crate::list::refuse_copy(doc, id).map_err(|why| args.invalid(p.name, why))?;
        }
    }
    Ok(())
}

const NODE: ParamKind = ParamKind::Node;
const NODES: ParamKind = ParamKind::Nodes;
const BOOL: ParamKind = ParamKind::Bool;
const TEXT: ParamKind = ParamKind::Text;
const INDEX: ParamKind = ParamKind::Index;

const BOOL_OPS: &[&str] = &["union", "subtract", "intersect", "exclude"];
const EDGES: &[&str] = &["left", "center", "right", "top", "middle", "bottom"];
const AXES: &[&str] = &["horizontal", "vertical"];
const VAR_KINDS: &[&str] = &["color", "number", "boolean", "string"];
const RESETS: &[&str] = &["all", "fields", "children", "order"];
const PUSHES: &[&str] = &["all", "properties", "fields", "layers", "order", "removals"];
const LEVELS: &[&str] = &["aa", "aaa", "apca"];
const PROP_KINDS: &[&str] = &["boolean", "text", "swap", "image"];
/// The mask modes by the word a verb takes, in [`crate::node::MaskMode::ALL`]'s order.
const MASK_MODES: &[&str] = &["shape", "alpha", "luminance"];
/// The HTML elements by the tag a verb takes them as.
const ELEMENTS: &[&str] = &[
    "main", "section", "article", "aside", "header", "footer", "nav", "ul", "button", "a", "h1",
    "h2", "h3", "h4", "h5", "h6",
];
/// The browser states a variant value can be tied to, as `variant::Interaction`
/// writes them.
const STATES: &[&str] = &["hover", "focus-visible", "active", "disabled"];
const STYLE_SLOTS: &[&str] = &["fills", "strokes", "effects", "text", "layout", "chart"];

/// The style slot a [`STYLE_SLOTS`] word names.
fn slot_of(word: &str) -> StyleSlot {
    match word {
        "strokes" => StyleSlot::Strokes,
        "effects" => StyleSlot::Effects,
        "text" => StyleSlot::Text,
        "layout" => StyleSlot::Layout,
        "chart" => StyleSlot::Chart,
        _ => StyleSlot::Fills,
    }
}
const MOVES: &[&str] = &["front", "forward", "backward", "back"];
/// The blend modes by [`BlendMode::label`], as the snapshot names them, in
/// [`BlendMode::ALL`]'s order.
pub const BLENDS: &[&str] = &[
    "Pass through",
    "Normal",
    "Darken",
    "Multiply",
    "Color burn",
    "Lighten",
    "Screen",
    "Color dodge",
    "Overlay",
    "Soft light",
    "Hard light",
    "Difference",
    "Exclusion",
    "Hue",
    "Saturation",
    "Color",
    "Luminosity",
];

/// Every verb, in the order a caller is shown them.
pub static VERBS: &[Verb] = &[
    // --- structure ---------------------------------------------------------
    Verb {
        name: "create_node",
        doc: "Create a layer of `kind` in `parent`, on top unless `index` says where, with no fills",
        params: &[
            req("parent", NODE, "the frame, group or page to create it in"),
            req(
                "kind",
                ParamKind::Model("NodeKind"),
                "what the layer is, with its geometry",
            ),
            opt(
                "index",
                INDEX,
                "its place among the parent's children, 0 the bottom",
            ),
            opt(
                "transform",
                ParamKind::Model("Affine"),
                "its placement in the parent",
            ),
            opt("x", ParamKind::Number, "its box's left in its frame"),
            opt("y", ParamKind::Number, "its box's top in its frame"),
            opt("name", TEXT, "its name"),
        ],
        reads_only: false,
        run: structure::create_node,
    },
    Verb {
        name: "create_text",
        doc: "Create a text layer in `parent`, its box sized to the text; answers it",
        params: &[
            req("parent", NODE, "the frame, group or page to create it in"),
            req(
                "text",
                TEXT,
                "what it says; a line break starts a paragraph",
            ),
            opt(
                "x",
                ParamKind::Number,
                "its box's left edge in its frame; 0 unless given",
            ),
            opt(
                "y",
                ParamKind::Number,
                "its box's top edge in its frame; 0 unless given",
            ),
            opt(
                "width",
                ParamKind::Number,
                "the width a longer line wraps at; none unless given",
            ),
            opt(
                "index",
                INDEX,
                "its place among the parent's children, 0 the bottom",
            ),
            opt("name", TEXT, "its name"),
        ],
        reads_only: false,
        run: structure::create_text,
    },
    Verb {
        name: "delete_node",
        doc: "Delete layers, with their frames' guides; instances of a deleted main are detached",
        params: &[req("nodes", NODES, "the layers to delete")],
        reads_only: false,
        run: structure::delete_node,
    },
    Verb {
        name: "duplicate",
        doc: "Copy layers, each copy one step above its original; answers the copies",
        params: &[
            req("nodes", NODES, "the layers to copy"),
            opt(
                "dx",
                ParamKind::Number,
                "how far right to move the copies, 0 unless given",
            ),
            opt(
                "dy",
                ParamKind::Number,
                "how far down to move the copies, 0 unless given",
            ),
        ],
        reads_only: false,
        run: structure::duplicate,
    },
    Verb {
        name: "insert_subtree",
        doc: "Create a whole tree of layers in `parent` in one edit; answers its layers, root first. Copy a layer's shape from `get_tree`",
        params: &[
            req("parent", NODE, "the frame, group or page to create it in"),
            req(
                "tree",
                ParamKind::Model("Tree"),
                "the root layer, its properties and its `children`, bottom first; a child is placed by `transform` [1, 0, 0, 1, x, y]; a `copy_of` layer takes what it leaves out, `kind` and `children` too, from its main, so write only overrides; a fill binds as {\"brush\": {\"var\": <id>}}, a style as \"styles\": {\"text\": <id>}; a layer's `like` names one whose fills, strokes, effects, opacity and blend it takes where it gives none, a text also a text's style and paragraph",
            ),
            opt(
                "index",
                INDEX,
                "the root's place among the parent's children, 0 the bottom",
            ),
            opt("x", ParamKind::Number, "the root's box's left in its frame"),
            opt("y", ParamKind::Number, "the root's box's top in its frame"),
        ],
        reads_only: false,
        run: structure::insert_subtree,
    },
    Verb {
        name: "import_svg",
        doc: "Read SVG markup into layers, in one new group in `parent`; answers the group",
        params: &[
            req("parent", NODE, "the frame, group or page to place it in"),
            req("svg", TEXT, "the markup, one `<svg>` element"),
            opt(
                "x",
                ParamKind::Number,
                "how far right of its frame's left it goes, 0 unless given",
            ),
            opt(
                "y",
                ParamKind::Number,
                "how far down from its frame's top it goes, 0 unless given",
            ),
            opt("name", TEXT, "the group's name"),
            opt(
                "index",
                INDEX,
                "the group's place among the parent's children, 0 the bottom; on top unless given",
            ),
        ],
        reads_only: false,
        run: structure::import_svg,
    },
    Verb {
        name: "reparent",
        doc: "Move a layer into another parent, keeping where it is drawn; answers `at`, its place there",
        params: &[
            req("node", NODE, "the layer to move"),
            req("parent", NODE, "its new parent"),
            opt(
                "index",
                INDEX,
                "its place there, 0 the bottom; on top unless given",
            ),
        ],
        reads_only: false,
        run: structure::reparent,
    },
    Verb {
        name: "reorder",
        doc: "Move a layer to `index` among its siblings, 0 the bottom",
        params: &[
            req("node", NODE, "the layer to move"),
            req("index", INDEX, "its new place"),
        ],
        reads_only: false,
        run: structure::reorder,
    },
    Verb {
        name: "arrange",
        doc: "Bring layers to the front or forward, or send them backward or to the back",
        params: &[
            req("nodes", NODES, "the layers to restack"),
            req("move", ParamKind::Choice(MOVES), "where they go"),
        ],
        reads_only: false,
        run: structure::arrange,
    },
    Verb {
        name: "group",
        doc: "Group layers; answers the new group",
        params: &[req("nodes", NODES, "the layers to group")],
        reads_only: false,
        run: structure::group,
    },
    Verb {
        name: "frame",
        doc: "Wrap layers in a new frame sized to them, with no fill and no clip; answers the frame",
        params: &[req("nodes", NODES, "the layers to frame; one is enough")],
        reads_only: false,
        run: structure::frame,
    },
    Verb {
        name: "ungroup",
        doc: "Lift a group's, boolean's or bare frame's children into its parent, as drawn",
        params: &[req("nodes", NODES, "the groups to ungroup")],
        reads_only: false,
        run: structure::ungroup,
    },
    Verb {
        name: "boolean",
        doc: "Combine shapes into a live boolean; answers the new layer",
        params: &[
            req("nodes", NODES, "the shapes, bottom first"),
            req("op", ParamKind::Choice(BOOL_OPS), "how they combine"),
        ],
        reads_only: false,
        run: boolean::boolean,
    },
    Verb {
        name: "flatten",
        doc: "Bake layers into one path as drawn; answers the new path",
        params: &[req("nodes", NODES, "the layers to flatten")],
        reads_only: false,
        run: boolean::flatten,
    },
    Verb {
        name: "outline_shape",
        doc: "Turn a shape into the path its outline traces, corners baked in; answers the path",
        params: &[req(
            "node",
            NODE,
            "a rectangle, ellipse, polygon, star, line or path",
        )],
        reads_only: false,
        run: boolean::outline_shape,
    },
    Verb {
        name: "outline_stroke",
        doc: "Turn a layer's visible strokes into filled paths; answers the layer to select",
        params: &[req(
            "node",
            NODE,
            "a shape, path or boolean with a visible stroke",
        )],
        reads_only: false,
        run: boolean::outline_stroke,
    },
    Verb {
        name: "outline_text",
        doc: "Replace a text layer with the path its glyphs trace (a group of one per colour if runs differ). Answers it",
        params: &[req("node", NODE, "the text layer")],
        reads_only: false,
        run: boolean::outline_text,
    },
    Verb {
        name: "divide",
        doc: "Cut overlapping shapes, and any lines across them, into one path per face, in a new group; answers the group",
        params: &[req("nodes", NODES, "the shapes and lines to cut")],
        reads_only: false,
        run: boolean::divide,
    },
    Verb {
        name: "blend_shapes",
        doc: "Put shapes between two, stepping from one to the other, in a new group; answers the group",
        params: &[
            req(
                "nodes",
                NODES,
                "two shapes, the first lowest; a third layer that is a path is followed as `spine` is",
            ),
            opt(
                "steps",
                INDEX,
                "how many shapes go between: 1 to 200, 5 unless given",
            ),
            opt(
                "paint",
                BOOL,
                "whether fills, strokes and opacity move from one to the other; true unless given",
            ),
            opt(
                "reverse",
                BOOL,
                "run the second shape's outline the other way round; false unless given",
            ),
            opt(
                "spine",
                NODE,
                "a path the steps follow, the first shape at its start and the second at its end",
            ),
            opt(
                "turn",
                BOOL,
                "turn each step with the spine's direction; false unless given",
            ),
        ],
        reads_only: false,
        run: boolean::blend_shapes,
    },
    Verb {
        name: "apply_brush",
        doc: "Bend a shape along a path (art) or repeat it along it (scatter), live in place of the path's strokes; with bake, paths in a group in the path's place, answered",
        params: &[
            req("path", NODE, "the path the brush runs along"),
            req("brush", NODE, "the shape bent or repeated; it stays"),
            opt(
                "mode",
                ParamKind::Choice(&["art", "scatter"]),
                "art unless given",
            ),
            opt(
                "width",
                ParamKind::Number,
                "art: height across the path, a share of the brush's, 0.01 to 10; 1 unless given",
            ),
            opt(
                "stretch",
                ParamKind::Choice(&["whole", "middle"]),
                "art: middle keeps the first and last fifth unstretched; whole unless given",
            ),
            opt("flip", BOOL, "art: mirror across the path"),
            opt(
                "spacing",
                ParamKind::Number,
                "scatter: copy to copy, a share of the brush's length, 0.1 to 10; 1.2 unless given",
            ),
            opt(
                "size",
                ParamKind::Number,
                "scatter: a share of the brush's size, 0.01 to 10; 0.8 unless given",
            ),
            opt(
                "size_varies",
                ParamKind::Number,
                "scatter: how far size strays either way, 0 to 1; 0.3 unless given",
            ),
            opt(
                "scatter",
                ParamKind::Number,
                "scatter: how far a copy strays sideways, a share of the brush's length, 0 to 5; 0.2 unless given",
            ),
            opt(
                "turn",
                ParamKind::Choice(&["along", "fixed"]),
                "scatter: along unless given",
            ),
            opt("seed", INDEX, "scatter: the random run; 1 unless given"),
            opt("bake", BOOL, "bake into paths instead"),
            opt("keep_path", BOOL, "bake: keep the path, hidden"),
        ],
        reads_only: false,
        run: boolean::apply_brush,
    },
    Verb {
        name: "bake_brush",
        doc: "Bake each layer's live brush into plain paths in a group in its place, as apply_brush with bake would; answers the groups",
        params: &[req("nodes", NODES, "layers drawn with a live brush")],
        reads_only: false,
        run: boolean::bake_brush,
    },
    Verb {
        name: "set_brush",
        doc: "Link a path to a live brush with the card's options, as get_node reports it, or drop the link when brush is absent; visible false draws the path's strokes instead",
        params: &[
            req("node", NODE, "the path"),
            opt(
                "brush",
                NODE,
                "the shape drawn along it; absent drops the link",
            ),
            opt(
                "mode",
                ParamKind::Choice(&["art", "scatter"]),
                "art unless given",
            ),
            opt(
                "width",
                ParamKind::Number,
                "art: 0.01 to 10; 1 unless given",
            ),
            opt(
                "stretch",
                ParamKind::Choice(&["whole", "middle"]),
                "art: whole unless given",
            ),
            opt("flip", BOOL, "art: mirror across the path"),
            opt(
                "spacing",
                ParamKind::Number,
                "scatter: 0.1 to 10; 1.2 unless given",
            ),
            opt(
                "size",
                ParamKind::Number,
                "scatter: 0.01 to 10; 0.8 unless given",
            ),
            opt(
                "size_varies",
                ParamKind::Number,
                "scatter: 0 to 1; 0.3 unless given",
            ),
            opt(
                "scatter",
                ParamKind::Number,
                "scatter: 0 to 5; 0.2 unless given",
            ),
            opt(
                "turn",
                ParamKind::Choice(&["along", "fixed"]),
                "scatter: along unless given",
            ),
            opt("seed", INDEX, "scatter: 1 unless given"),
            opt(
                "visible",
                BOOL,
                "false draws the path's strokes instead; true unless given",
            ),
        ],
        reads_only: false,
        run: boolean::set_brush,
    },
    Verb {
        name: "remove_brush",
        doc: "Drop each layer's live brush, so its own strokes draw again",
        params: &[req("nodes", NODES, "layers drawn with a live brush")],
        reads_only: false,
        run: boolean::remove_brush,
    },
    Verb {
        name: "warp",
        doc: "Bend layers through an envelope over their box and bake them into paths: a preset bent by `bend`, or the box's corners moved to `corners`; answers the paths that replaced layers",
        params: &[
            req(
                "nodes",
                NODES,
                "the layers; groups are opened, frames and pictures refused",
            ),
            opt(
                "preset",
                ParamKind::Choice(&[
                    "arc", "flag", "bulge", "wave", "rise", "squeeze", "fisheye", "twist",
                ]),
                "the envelope, set by `bend`",
            ),
            opt(
                "bend",
                ParamKind::Number,
                "how far the preset bends, -1 to 1; 0.5 unless given",
            ),
            opt(
                "vertical",
                BOOL,
                "bend along the box's height rather than its width",
            ),
            opt(
                "corners",
                ParamKind::Model("Quad"),
                "where the box's corners go, [[x, y] × 4] in world space, top-left first and clockwise; in place of `preset`",
            ),
        ],
        reads_only: false,
        run: boolean::warp,
    },
    Verb {
        name: "join_paths",
        doc: "Join two paths at their nearest open ends into the first; the second goes",
        params: &[
            req("node", NODE, "the path kept, with its paint and name"),
            req("other", NODE, "the path joined into it"),
        ],
        reads_only: false,
        run: boolean::join_paths,
    },
    Verb {
        name: "repeat",
        doc: "Repeat layers into a new group, round a point (`count`), in a line or in a grid; answers the group, or in an auto layout the layers and copies",
        params: &[
            req("nodes", NODES, "the layers to repeat, sharing a parent"),
            opt("count", INDEX, "a ring of 2 to 360, originals counted"),
            opt(
                "line",
                ParamKind::Model("RepeatLine"),
                "count as a ring's; gap between boxes, 16 unless given",
            ),
            opt(
                "grid",
                ParamKind::Model("RepeatGrid"),
                "gap [across, down] between boxes",
            ),
            opt(
                "angle",
                ParamKind::Number,
                "a ring's step in degrees, clockwise; a full turn split evenly unless given",
            ),
            opt(
                "turn",
                BOOL,
                "whether a ring's copies turn with their step; true unless given",
            ),
            opt(
                "x",
                ParamKind::Number,
                "the ring's centre across, in the frame round the layers; their centre unless \
                 given",
            ),
            opt(
                "y",
                ParamKind::Number,
                "the ring's centre down, in the frame round the layers",
            ),
            opt(
                "linked",
                BOOL,
                "make the one layer a component first, its copies instances",
            ),
        ],
        reads_only: false,
        run: structure::repeat,
    },
    Verb {
        name: "align",
        doc: "Line layers up on one edge or centre of the box round them all",
        params: &[
            req("nodes", NODES, "two or more layers"),
            req("edge", ParamKind::Choice(EDGES), "which edge or centre"),
        ],
        reads_only: false,
        run: structure::align,
    },
    Verb {
        name: "distribute",
        doc: "Space three or more layers evenly between the outer two",
        params: &[
            req("nodes", NODES, "three or more layers"),
            req("axis", ParamKind::Choice(AXES), "across or down"),
        ],
        reads_only: false,
        run: structure::distribute,
    },
    Verb {
        name: "tidy_up",
        doc: "Lay layers out as the grid they roughly sit in, on even gaps",
        params: &[req("nodes", NODES, "two or more layers")],
        reads_only: false,
        run: structure::tidy_up,
    },
    Verb {
        name: "slice",
        doc: "Add a slice fitted to layers' bounds, exporting PNG at 1×, just above the topmost; answers the slice",
        params: &[req("nodes", NODES, "the layers to slice round")],
        reads_only: false,
        run: structure::slice,
    },
    // --- components -----------------------------------------------------------
    Verb {
        name: "make_component",
        doc: "Make a frame or group a main component, or wrap layers in a frame made one; answers the main",
        params: &[
            req("nodes", NODES, "one frame or group, or the layers to wrap"),
            opt(
                "leave_instance",
                BOOL,
                "leave an instance in its place; the main moves beside the page",
            ),
        ],
        reads_only: false,
        run: component::make_component,
    },
    Verb {
        name: "create_instance",
        doc: "Place an instance of a main component, or of a set's default variant, in `parent`; answers it",
        params: &[
            req("main", NODE, "the main component or set"),
            req("parent", NODE, "the frame, group or page to place it in"),
            opt(
                "x",
                ParamKind::Number,
                "its box's left edge in its frame; where the main's is unless given",
            ),
            opt(
                "y",
                ParamKind::Number,
                "its box's top edge in its frame; where the main's is unless given",
            ),
            opt("index", INDEX, "its place, 0 the bottom"),
        ],
        reads_only: false,
        run: component::create_instance,
    },
    Verb {
        name: "detach_instance",
        doc: "Turn the instances layers sit in into ordinary layers that keep their look",
        params: &[req("nodes", NODES, "instances, or layers inside them")],
        reads_only: false,
        run: component::detach_instance,
    },
    Verb {
        name: "swap_instance",
        doc: "Show another main in an instance, its overrides carried by name",
        params: &[
            req("node", NODE, "the instance, or a nested copy inside one"),
            req("main", NODE, "the main to show, of the same kind"),
        ],
        reads_only: false,
        run: component::swap_instance,
    },
    Verb {
        name: "combine_as_variants",
        doc: "Combine main components of one kind into a component set; answers the set",
        params: &[req(
            "nodes",
            NODES,
            "the mains, sharing a parent and in no set",
        )],
        reads_only: false,
        run: component::combine_as_variants,
    },
    Verb {
        name: "switch_variant",
        doc: "Show another variant in an instance by one property's value",
        params: &[
            req("node", NODE, "the instance of a variant"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "its value to show"),
        ],
        reads_only: false,
        run: component::switch_variant,
    },
    Verb {
        name: "define_property",
        doc: "Bind a layer inside a main to a component property, a new one unless `property` names one; answers a new one's id",
        params: &[
            req("node", NODE, "the layer inside a main"),
            req(
                "kind",
                ParamKind::Choice(PROP_KINDS),
                "what it drives: the layer's visibility, text or picture, or a nested instance's main",
            ),
            opt(
                "property",
                TEXT,
                "an existing property of that kind to bind to, by name",
            ),
            opt(
                "name",
                TEXT,
                "a new property's name; named for the layer unless given",
            ),
        ],
        reads_only: false,
        run: component::define_property,
    },
    Verb {
        name: "set_instance_property",
        doc: "Set one of an instance's component properties: a visibility, a text, or the main a slot shows",
        params: &[
            req("node", NODE, "the instance"),
            req("property", TEXT, "the property, by name"),
            req(
                "value",
                ParamKind::Model("PropValue"),
                "true or false, a text, or a main's id, as the property's kind takes",
            ),
        ],
        reads_only: false,
        run: component::set_instance_property,
    },
    Verb {
        name: "reset_overrides",
        doc: "Put instances, or layers inside them, back as their main has them",
        params: &[
            req("nodes", NODES, "instances, or layers inside them"),
            opt(
                "scope",
                ParamKind::Choice(RESETS),
                "everything (`all`, unless given), the fields alone, removed children restored, or the order",
            ),
        ],
        reads_only: false,
        run: component::reset_overrides,
    },
    Verb {
        name: "push_to_main",
        doc: "Write an instance's changes into its main, so every instance of it takes them",
        params: &[
            req("node", NODE, "the instance, or a layer inside it"),
            opt(
                "scope",
                ParamKind::Choice(PUSHES),
                "properties, fields, local layers and order (`all`, unless given), or one of them, or the main's layers this instance removed",
            ),
        ],
        reads_only: true,
        run: component::push_to_main,
    },
    Verb {
        name: "add_variant",
        doc: "Add a variant to a set: a copy of one variant taking the first free combination of values; answers it",
        params: &[req(
            "node",
            NODE,
            "the set, copying its last variant, or the variant to copy",
        )],
        reads_only: false,
        run: component::add_variant,
    },
    Verb {
        name: "set_variant_value",
        doc: "Set one of a variant's values, as the variant card's dropdowns do; a combination another variant holds shows as a clash",
        params: &[
            req("node", NODE, "the variant, a main in a set"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "one of the property's values"),
        ],
        reads_only: false,
        run: component::set_variant_value,
    },
    Verb {
        name: "rename_variant_property",
        doc: "Rename a component set's variant property",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            req("name", TEXT, "its new name"),
        ],
        reads_only: false,
        run: component::rename_variant_property,
    },
    Verb {
        name: "rename_variant_value",
        doc: "Rename a value of a variant property, in the set and in every variant holding it",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "the value, by name"),
            req("name", TEXT, "its new name"),
        ],
        reads_only: false,
        run: component::rename_variant_value,
    },
    Verb {
        name: "add_variant_property",
        doc: "Add a variant property to a component set, every variant taking its one value",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            opt(
                "name",
                TEXT,
                "its name; the first free `Property N` unless given",
            ),
            opt("value", TEXT, "its one value; `Default` unless given"),
        ],
        reads_only: false,
        run: component::add_variant_property,
    },
    Verb {
        name: "add_variant_value",
        doc: "Add a value to a variant property; makes no variant",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            opt(
                "value",
                TEXT,
                "its name; the first free `Value N` unless given",
            ),
        ],
        reads_only: false,
        run: component::add_variant_value,
    },
    Verb {
        name: "delete_variant_property",
        doc: "Delete a variant property from a component set and from every variant",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
        ],
        reads_only: false,
        run: component::delete_variant_property,
    },
    Verb {
        name: "move_variant_value",
        doc: "Move a value of a variant property to another place in its list",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "the value, by name"),
            req("index", INDEX, "its new place, counted from 0"),
        ],
        reads_only: false,
        run: component::move_variant_value,
    },
    Verb {
        name: "delete_variant_value",
        doc: "Delete a value of a variant property, and the variants holding it; their instances detach",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "the value, by name"),
        ],
        reads_only: false,
        run: component::delete_variant_value,
    },
    Verb {
        name: "tie_state",
        doc: "Tie a value of a variant property to a browser state, making it the set's interaction state, or untie it",
        params: &[
            req("node", NODE, "the set, or one of its variants"),
            req("property", TEXT, "the variant property, by name"),
            req("value", TEXT, "the value, by name"),
            opt(
                "state",
                ParamKind::Choice(STATES),
                "the state it stands for; absent unties it",
            ),
        ],
        reads_only: false,
        run: component::tie_state,
    },
    Verb {
        name: "show_nested_properties",
        doc: "Show a nested instance's own properties on every instance of the main holding it, or stop",
        params: &[
            req("node", NODE, "the instance nested inside a main"),
            req("shown", BOOL, "whether its properties show"),
        ],
        reads_only: false,
        run: component::show_nested_properties,
    },
    Verb {
        name: "edit_property",
        doc: "Rename a component property, or change a swap property's filter and preferred mains",
        params: &[
            req("node", NODE, "the main or set owning it, or a variant"),
            req("property", TEXT, "the property, by name"),
            opt("name", TEXT, "its new name"),
            opt(
                "filter",
                TEXT,
                "a swap property's filter: the start of the names of the mains its picker offers; empty offers every main",
            ),
            opt(
                "preferred",
                ParamKind::Model("[Node]"),
                "a swap property's preferred mains, offered first, in order",
            ),
        ],
        reads_only: false,
        run: component::edit_property,
    },
    Verb {
        name: "delete_property",
        doc: "Delete a component property; the layers bound to it keep their values",
        params: &[
            req("node", NODE, "the main or set owning it, or a variant"),
            req("property", TEXT, "the property, by name"),
        ],
        reads_only: false,
        run: component::delete_property,
    },
    Verb {
        name: "duplicate_as_component",
        doc: "Copy a main, or a layer holding mains, as new mains, not instances; answers it",
        params: &[
            req("node", NODE, "a main or a layer with one"),
            opt(
                "dx",
                ParamKind::Number,
                "how far right to move the copy, 0 unless given",
            ),
            opt(
                "dy",
                ParamKind::Number,
                "how far down to move the copy, 0 unless given",
            ),
        ],
        reads_only: true,
        run: component::duplicate_as_component,
    },
    // --- variables and modes ----------------------------------------------------
    Verb {
        name: "add_variable",
        doc: "Add a variable holding one value in every mode; answers its id",
        params: &[
            req("kind", ParamKind::Choice(VAR_KINDS), "what it holds"),
            opt(
                "name",
                TEXT,
                "its name, `/` between groups; the first free `kind N` unless given",
            ),
            opt(
                "value",
                ParamKind::Model("Cell"),
                "what it holds; the kind's default unless given",
            ),
            opt(
                "collection",
                ParamKind::Id("collection"),
                "its collection; the first unless given",
            ),
        ],
        reads_only: false,
        run: variable::add_variable,
    },
    Verb {
        name: "generate_scale",
        doc: "Make `name/50`…`name/950` from a colour variable's default-mode value, even in OKLCH lightness; a name taken by a colour variable is updated, the source never",
        params: &[
            req("variable", ParamKind::Id("variable"), "the colour variable"),
            opt(
                "name",
                TEXT,
                "the group, its name less a numeric step unless given",
            ),
            opt("steps", ParamKind::Index, "3–11; 11 unless given"),
            opt(
                "anchor",
                ParamKind::Index,
                "the step it lands on: its name's, else by lightness",
            ),
            opt(
                "exact",
                ParamKind::Bool,
                "whether that step is the colour itself; true unless given",
            ),
        ],
        reads_only: false,
        run: variable::generate_scale,
    },
    Verb {
        name: "remove_variable",
        doc: "Remove a variable; its users keep the value they drew, and aliases of it resolve",
        params: &[req("variable", ParamKind::Id("variable"), "the variable")],
        reads_only: false,
        run: variable::remove_variable,
    },
    Verb {
        name: "rename_variable",
        doc: "Rename a variable",
        params: &[
            req("variable", ParamKind::Id("variable"), "the variable"),
            req("name", TEXT, "its new name, `/` between groups"),
        ],
        reads_only: false,
        run: variable::rename_variable,
    },
    Verb {
        name: "set_variable_value",
        doc: "Set what a variable holds in one mode: a value, or an alias of another variable",
        params: &[
            req("variable", ParamKind::Id("variable"), "the variable"),
            opt(
                "mode",
                ParamKind::Id("mode"),
                "the mode, of the variable's collection; its only one when it has one",
            ),
            req(
                "value",
                ParamKind::Model("Cell"),
                "the value, `{ \"alias\": <variable id> }`, or a boolean's opposite `{ \"not\": <variable id> }`",
            ),
        ],
        reads_only: false,
        run: variable::set_variable_value,
    },
    Verb {
        name: "add_mode",
        doc: "Add a mode to a collection, a copy of its first; answers its id",
        params: &[
            opt(
                "name",
                TEXT,
                "its name; the first free `Mode N` unless given",
            ),
            opt(
                "collection",
                ParamKind::Id("collection"),
                "the collection; the first unless given",
            ),
        ],
        reads_only: false,
        run: variable::add_mode,
    },
    Verb {
        name: "remove_mode",
        doc: "Remove a mode; frames that picked it inherit their collection's again",
        params: &[req("mode", ParamKind::Id("mode"), "the mode")],
        reads_only: false,
        run: variable::remove_mode,
    },
    Verb {
        name: "rename_mode",
        doc: "Rename a mode",
        params: &[
            req("mode", ParamKind::Id("mode"), "the mode"),
            req("name", TEXT, "its new name, unique in its collection"),
        ],
        reads_only: false,
        run: variable::rename_mode,
    },
    Verb {
        name: "set_frame_mode",
        doc: "Pick which mode of a collection a frame or page shows, or let it inherit",
        params: &[
            req("node", NODE, "the frame or page"),
            opt("mode", ParamKind::Id("mode"), "the mode; absent inherits"),
            opt(
                "collection",
                ParamKind::Id("collection"),
                "the collection; the mode's, else the first",
            ),
        ],
        reads_only: false,
        run: variable::set_frame_mode,
    },
    Verb {
        name: "move_mode",
        doc: "Move a mode to another place in its collection; the first is the default every unset frame reads",
        params: &[
            req("mode", ParamKind::Id("mode"), "the mode"),
            req("index", INDEX, "its new place, counted from 0"),
        ],
        reads_only: false,
        run: variable::move_mode,
    },
    Verb {
        name: "add_collection",
        doc: "Add a variable collection with one mode, last in the list; answers its id",
        params: &[opt(
            "name",
            TEXT,
            "its name; the first free `Collection N` unless given",
        )],
        reads_only: false,
        run: variable::add_collection,
    },
    Verb {
        name: "rename_collection",
        doc: "Rename a variable collection",
        params: &[
            req("collection", ParamKind::Id("collection"), "the collection"),
            req("name", TEXT, "its new name, unique among the collections"),
        ],
        reads_only: false,
        run: variable::rename_collection,
    },
    Verb {
        name: "duplicate_collection",
        doc: "Copy a variable collection after itself, its modes and variables under new ids, aliases within it pointing at the copies; answers the copy's id",
        params: &[
            req("collection", ParamKind::Id("collection"), "the collection"),
            opt(
                "name",
                TEXT,
                "the copy's name; `<name> copy`, numbered if taken, unless given",
            ),
        ],
        reads_only: false,
        run: variable::duplicate_collection,
    },
    Verb {
        name: "delete_collection",
        doc: "Delete a variable collection and its variables; their users keep the values they drew, and frames set to its modes inherit",
        params: &[req(
            "collection",
            ParamKind::Id("collection"),
            "the collection",
        )],
        reads_only: false,
        run: variable::delete_collection,
    },
    Verb {
        name: "set_by_width",
        doc: "Pick a collection's mode by the width of the frame a layer sits in, or stop; one collection at most",
        params: &[
            req("collection", ParamKind::Id("collection"), "the collection"),
            req("on", BOOL, "whether its modes are picked by width"),
        ],
        reads_only: false,
        run: variable::set_by_width,
    },
    Verb {
        name: "set_breakpoint",
        doc: "Set the minimum width a mode of a collection picked by width starts at",
        params: &[
            req(
                "mode",
                ParamKind::Id("mode"),
                "the mode, not its collection's first",
            ),
            req("width", ParamKind::Number, "its minimum width in px"),
        ],
        reads_only: false,
        run: variable::set_breakpoint,
    },
    Verb {
        name: "set_width_query",
        doc: "Let a main's contents pick a collection's mode by the main's own width, or stop",
        params: &[
            req(
                "node",
                NODE,
                "the main component, a frame whose width is set from outside; or a frame that has a width query and is no instance, to stop",
            ),
            req("on", BOOL, "whether it picks by its width"),
            opt(
                "collection",
                ParamKind::Id("collection"),
                "the collection; the first unless given",
            ),
        ],
        reads_only: false,
        run: variable::set_width_query,
    },
    Verb {
        name: "set_scope",
        doc: "Narrow the fields a variable may bind, or let it bind every field of its kind; fields it leaves detach to what they drew",
        params: &[
            req("variable", ParamKind::Id("variable"), "the variable"),
            opt(
                "scope",
                ParamKind::Model("Scope"),
                "the fields, by name, of the variable's kind; absent for every field",
            ),
        ],
        reads_only: false,
        run: variable::set_scope,
    },
    Verb {
        name: "bind_variable",
        doc: "Bind a field of layers to a variable, or detach it to the value it draws",
        params: &[
            req("nodes", NODES, "the layers"),
            req(
                "field",
                ParamKind::Model("BoundField"),
                "the field and its place: `{\"fill\": 0}`, `{\"corner\": \"all\"}`, `{\"spacing\": \"gaps\"}` (or `padding`, `all`)",
            ),
            opt(
                "variable",
                ParamKind::Id("variable"),
                "the variable, of the field's kind; absent detaches",
            ),
        ],
        reads_only: false,
        run: variable::bind_variable,
    },
    // --- styles -----------------------------------------------------------------
    Verb {
        name: "add_style",
        doc: "Add a style from a value or from a layer's look, and apply it to layers; answers its id",
        params: &[
            opt(
                "value",
                ParamKind::Model("StyleValue"),
                "what it holds; or give `from`",
            ),
            opt(
                "from",
                NODE,
                "a layer whose look in `slot` it takes; or give `value`",
            ),
            opt(
                "slot",
                ParamKind::Choice(STYLE_SLOTS),
                "the slot `from` is read in",
            ),
            opt(
                "name",
                TEXT,
                "its name; `<Slot> style`, numbered if taken, unless given",
            ),
            opt("nodes", NODES, "layers to apply it to"),
        ],
        reads_only: false,
        run: style::add_style,
    },
    Verb {
        name: "remove_style",
        doc: "Remove a style; its users keep the look they drew",
        params: &[req("style", ParamKind::Id("style"), "the style")],
        reads_only: false,
        run: style::remove_style,
    },
    Verb {
        name: "rename_style",
        doc: "Rename a style",
        params: &[
            req("style", ParamKind::Id("style"), "the style"),
            req("name", TEXT, "its new name, unique among its slot's"),
        ],
        reads_only: false,
        run: style::rename_style,
    },
    Verb {
        name: "set_style_value",
        doc: "Change what a style holds; every layer applying it follows",
        params: &[
            req("style", ParamKind::Id("style"), "the style"),
            req(
                "value",
                ParamKind::Model("StyleValue"),
                "its new value, of its own slot",
            ),
        ],
        reads_only: false,
        run: style::set_style_value,
    },
    Verb {
        name: "apply_style",
        doc: "Apply a style to layers, or detach them from the style in a slot",
        params: &[
            req("nodes", NODES, "the layers"),
            opt(
                "style",
                ParamKind::Id("style"),
                "the style; absent detaches",
            ),
            opt(
                "slot",
                ParamKind::Choice(STYLE_SLOTS),
                "the slot to detach; the style's when it is given",
            ),
        ],
        reads_only: false,
        run: style::apply_style,
    },
    // --- scripts ----------------------------------------------------------------
    Verb {
        name: "add_script",
        doc: "Store a Luau script in the document, last in its list; answers its id. A stored script never runs by itself",
        params: &[
            req("name", TEXT, "its name in the script list"),
            req("source", TEXT, "its Luau source"),
        ],
        reads_only: false,
        run: script::add_script,
    },
    Verb {
        name: "set_script",
        doc: "Rename a stored script or replace its source",
        params: &[
            req("script", ParamKind::Id("script"), "the script"),
            opt("name", TEXT, "its new name"),
            opt("source", TEXT, "its new Luau source, whole"),
        ],
        reads_only: false,
        run: script::set_script,
    },
    Verb {
        name: "remove_script",
        doc: "Remove a stored script from the document",
        params: &[req("script", ParamKind::Id("script"), "the script")],
        reads_only: false,
        run: script::remove_script,
    },
    // --- pages ----------------------------------------------------------------
    Verb {
        name: "add_page",
        doc: "Add a page; answers it",
        params: &[
            opt(
                "name",
                TEXT,
                "its name; the first free `Page N` unless given",
            ),
            opt(
                "index",
                INDEX,
                "its place in the page order, 0 the first; last unless given",
            ),
        ],
        reads_only: false,
        run: page::add_page,
    },
    Verb {
        name: "duplicate_page",
        doc: "Copy a page below it, with its layers and guides; answers the copy",
        params: &[req("page", NODE, "the page")],
        reads_only: false,
        run: page::duplicate_page,
    },
    Verb {
        name: "delete_page",
        doc: "Delete a page with its layers and guides; instances of a main on it are detached",
        params: &[req("page", NODE, "the page")],
        reads_only: false,
        run: page::delete_page,
    },
    Verb {
        name: "move_page",
        doc: "Move a page to `index` in the page order, 0 the first",
        params: &[
            req("page", NODE, "the page"),
            req("index", INDEX, "its new place"),
        ],
        reads_only: false,
        run: page::move_page,
    },
    Verb {
        name: "set_page_draft",
        doc: "Mark a page as a draft, left out of publishing, export all and present, or not",
        params: &[req("page", NODE, "the page"), req("draft", BOOL, "a draft")],
        reads_only: false,
        run: page::set_page_draft,
    },
    Verb {
        name: "set_canvas_colour",
        doc: "Set the colour behind and around a page's frames, or clear it to the viewer's default",
        params: &[
            req("page", NODE, "the page"),
            opt(
                "colour",
                ParamKind::Model("Color"),
                "the colour, opaque; the viewer's default unless given",
            ),
        ],
        reads_only: false,
        run: page::set_canvas_colour,
    },
    Verb {
        name: "set_flows",
        doc: "Replace a page's prototype flows: each a name, a start frame, starting modes and starting variable values",
        params: &[
            req("page", NODE, "the page"),
            req(
                "flows",
                ParamKind::Model("[Flow]"),
                "every flow; one without an `id` is new. `modes` by id, name or `Collection: Mode`; `values` maps variable to value",
            ),
        ],
        reads_only: false,
        run: page::set_flows,
    },
    Verb {
        name: "set_page_play",
        doc: "Set a page's prototype settings: its device, scaling and the transition a new link takes",
        params: &[
            req("page", NODE, "the page"),
            req("play", ParamKind::Model("PagePlay"), "the settings"),
        ],
        reads_only: false,
        run: page::set_page_play,
    },
    Verb {
        name: "set_play_export",
        doc: "Set the prototype's HTML export settings, as the export card keeps them: the flows that go in, the one it opens on, device frame, player bar, hotspot hints, scaling and a responsive page on a phone",
        params: &[req(
            "settings",
            ParamKind::Model("PlayExport"),
            "every setting; a flow is named by its page and its id as the page's `flows` read",
        )],
        reads_only: false,
        run: page::set_play_export,
    },
    Verb {
        name: "set_guides",
        doc: "Replace the ruler guides of a frame or a page: a listed guide with an `id` keeps it, one without is added, and an unlisted one is removed",
        params: &[
            req(
                "owner",
                NODE,
                "the frame the guides are scoped to, or the page they run across",
            ),
            req(
                "guides",
                ParamKind::Model("[Guide]"),
                "every guide it keeps; an empty list removes them all",
            ),
        ],
        reads_only: false,
        run: page::set_guides,
    },
    // --- placement and geometry -------------------------------------------
    Verb {
        name: "set_transform",
        doc: "Set a layer's placement in its parent",
        params: &[
            req("node", NODE, "the layer"),
            req(
                "transform",
                ParamKind::Model("Affine"),
                "the six coefficients",
            ),
        ],
        reads_only: false,
        run: layer::set_transform,
    },
    Verb {
        name: "set_pivot",
        doc: "Set or clear the point a layer and its tracks turn and scale about (transform origin)",
        params: &[
            req("node", NODE, "the layer"),
            opt(
                "pivot",
                ParamKind::Model("Pivot"),
                "the point; absent clears it",
            ),
        ],
        reads_only: false,
        run: layer::set_pivot,
    },
    Verb {
        name: "set_geometry",
        doc: "Change a layer's kind-specific geometry: a size, a path, a corner radius",
        params: &[
            req("node", NODE, "the layer"),
            req("geometry", ParamKind::Model("GeometryPatch"), "the change"),
        ],
        reads_only: false,
        run: layer::set_geometry,
    },
    Verb {
        name: "set_point",
        doc: "Move one point of a path, aim its handles or round its corner, in the layer's own space as the snapshot's `subpaths` lists them",
        params: &[
            req("node", NODE, "the path"),
            req(
                "point",
                INDEX,
                "which point of the subpath, counted from 0 as `subpaths` lists them",
            ),
            opt("subpath", INDEX, "which subpath; 0 unless given"),
            opt(
                "x",
                ParamKind::Number,
                "where the point goes across; its handles move with it",
            ),
            opt(
                "y",
                ParamKind::Number,
                "where the point goes down; its handles move with it",
            ),
            opt(
                "in_x",
                ParamKind::Number,
                "where the handle arriving at the point ends, across",
            ),
            opt(
                "in_y",
                ParamKind::Number,
                "where the handle arriving at the point ends, down",
            ),
            opt(
                "out_x",
                ParamKind::Number,
                "where the handle leaving the point ends, across; one handle given on a smooth point mirrors the other",
            ),
            opt(
                "out_y",
                ParamKind::Number,
                "where the handle leaving the point ends, down",
            ),
            opt(
                "radius",
                ParamKind::Number,
                "how far the corner at the point is rounded; 0 for sharp",
            ),
        ],
        reads_only: false,
        run: layer::set_point,
    },
    Verb {
        name: "set_size",
        doc: "Make a layer this wide and high, whatever its kind; a text gets a fixed box",
        params: &[
            req("node", NODE, "the layer"),
            req("width", ParamKind::Number, "its width"),
            req("height", ParamKind::Number, "its height"),
        ],
        reads_only: false,
        run: layer::set_size,
    },
    Verb {
        name: "pixel_fit",
        doc: "Put layers' edges and points on whole units, so they render crisp; text and turned layers are left",
        params: &[req(
            "nodes",
            NODES,
            "the layers, groups and frames taken whole",
        )],
        reads_only: false,
        run: layer::pixel_fit,
    },
    // --- layer state --------------------------------------------------------
    Verb {
        name: "set_name",
        doc: "Rename a layer or a page",
        params: &[
            req("node", NODE, "the layer or page"),
            req("name", TEXT, "its new name"),
        ],
        reads_only: false,
        run: layer::set_name,
    },
    Verb {
        name: "set_visible",
        doc: "Show or hide layers",
        params: &[
            req("nodes", NODES, "the layers"),
            req("visible", BOOL, "shown"),
        ],
        reads_only: false,
        run: layer::set_visible,
    },
    Verb {
        name: "set_locked",
        doc: "Lock or unlock layers",
        params: &[
            req("nodes", NODES, "the layers"),
            req("locked", BOOL, "locked"),
        ],
        reads_only: false,
        run: layer::set_locked,
    },
    Verb {
        name: "set_opacity",
        doc: "Set layers' opacity, 0 to 1",
        params: &[
            req("nodes", NODES, "the layers"),
            req("opacity", ParamKind::Number, "0 to 1"),
        ],
        reads_only: false,
        run: layer::set_opacity,
    },
    Verb {
        name: "set_blend",
        doc: "Set how layers blend with what is under them; Pass through is Normal on a layer that is not a frame or group",
        params: &[
            req(
                "nodes",
                NODES,
                "the layers; a member inside another is left to it",
            ),
            req("blend", ParamKind::Choice(BLENDS), "the mode"),
        ],
        reads_only: false,
        run: layer::set_blend,
    },
    Verb {
        name: "set_clip",
        doc: "Clip frames' contents to their boxes, or not",
        params: &[
            req("nodes", NODES, "the frames"),
            req("clip", BOOL, "clipped"),
        ],
        reads_only: false,
        run: layer::set_clip,
    },
    Verb {
        name: "set_mask",
        doc: "Use layers as masks for the layers above each in its parent, or stop",
        params: &[
            req("nodes", NODES, "the layers"),
            req("mask", BOOL, "a mask"),
            opt(
                "mode",
                ParamKind::Choice(MASK_MODES),
                "what of the mask decides what survives: its outline (`shape`), its alpha, or its brightness (`luminance`); kept unless given",
            ),
            opt(
                "inverted",
                BOOL,
                "keep what lies outside the mask instead of inside; kept unless given",
            ),
        ],
        reads_only: false,
        run: layer::set_mask,
    },
    Verb {
        name: "set_element",
        doc: "Set the HTML element a code export writes a frame, group or text as, or Automatic; a variant writes every variant of its set",
        params: &[
            req("node", NODE, "the frame, group or text"),
            opt(
                "element",
                ParamKind::Choice(ELEMENTS),
                "its tag; absent for Automatic",
            ),
        ],
        reads_only: false,
        run: layer::set_element,
    },
    Verb {
        name: "set_link",
        doc: "Set the address a layer written as a link (`a`) goes to; empty clears it",
        params: &[
            req("node", NODE, "the layer, its element `a`"),
            req(
                "href",
                TEXT,
                "an https:// or http:// address, a mailto: or tel: link, a /path or a #id",
            ),
        ],
        reads_only: false,
        run: layer::set_link,
    },
    Verb {
        name: "set_note",
        doc: "Set a layer's annotation, what the drawing cannot say (\"this list scrolls\"); empty clears it",
        params: &[
            req("node", NODE, "the layer"),
            req("text", TEXT, "the annotation, lines and all"),
        ],
        reads_only: false,
        run: layer::set_note,
    },
    Verb {
        name: "set_description",
        doc: "Set the description of a main component or set, a style or a variable; empty clears it",
        params: &[
            opt("node", NODE, "a main component or set"),
            opt("style", ParamKind::Id("style"), "a style"),
            opt("variable", ParamKind::Id("variable"), "a variable"),
            req("text", TEXT, "the description"),
        ],
        reads_only: false,
        run: layer::set_description,
    },
    Verb {
        name: "set_doc_link",
        doc: "Set the documentation address of a main component or set; empty clears it",
        params: &[
            req("node", NODE, "the main component or set"),
            req(
                "url",
                TEXT,
                "an http or https address; a bare host takes https://",
            ),
        ],
        reads_only: false,
        run: layer::set_doc_link,
    },
    Verb {
        name: "convert_container",
        doc: "Turn a group into a frame of its own box, or a frame into a group keeping its look; answers what it became",
        params: &[req("node", NODE, "the group or frame")],
        reads_only: false,
        run: layer::convert_container,
    },
    Verb {
        name: "fit_to_content",
        doc: "Resize a frame without a layout to the box of what is inside it, everything inside staying where it is drawn",
        params: &[req("node", NODE, "the frame")],
        reads_only: false,
        run: layer::fit_to_content,
    },
    Verb {
        name: "replace_font",
        doc: "Replace a font family everywhere the document sets it: layers, runs, text styles, charts and string variables",
        params: &[
            req("from", TEXT, "the family replaced, in any case"),
            req(
                "to",
                TEXT,
                "the family set instead, a name `list_fonts` answers",
            ),
        ],
        reads_only: false,
        run: layer::replace_font,
    },
    // --- text ---------------------------------------------------------------
    Verb {
        name: "set_text",
        doc: "Replace a text layer's characters, dropping its runs of character styling",
        params: &[
            req("node", NODE, "the text layer"),
            req("text", TEXT, "the new text"),
        ],
        reads_only: false,
        run: text::set_text,
    },
    Verb {
        name: "replace_text",
        doc: "Replace what text layers say wherever `find` matches, each replacement styled as its match was; locked layers are left alone",
        params: &[
            req("find", TEXT, "what to look for"),
            req("replace", TEXT, "what takes its place"),
            opt(
                "nodes",
                NODES,
                "only the text in and under these layers; every page but drafts unless given",
            ),
            opt(
                "match_case",
                BOOL,
                "match capitals exactly; false unless given",
            ),
            opt(
                "whole_words",
                BOOL,
                "match only whole words; false unless given",
            ),
            opt(
                "pattern",
                BOOL,
                "`find` is a regular expression, and `[1]` in `replace` inserts its first group; false unless given",
            ),
            opt(
                "keep_case",
                BOOL,
                "give each replacement the capitals of what it replaces; false unless given",
            ),
            opt(
                "inside_instances",
                BOOL,
                "also override text inside instances; false unless given",
            ),
        ],
        reads_only: false,
        run: text::replace_text,
    },
    Verb {
        name: "set_text_style",
        doc: "Set text layers' character style, and optionally one text's runs",
        params: &[
            req("nodes", NODES, "the text layers"),
            req(
                "style",
                ParamKind::Model("TextStyle"),
                "the fields to change; each text keeps the rest of its own",
            ),
            opt(
                "spans",
                ParamKind::Model("CharSpans"),
                "the runs over it, counted in one text's characters",
            ),
        ],
        reads_only: false,
        run: text::set_text_style,
    },
    Verb {
        name: "set_text_spans",
        doc: "Set a text layer's runs of character styling",
        params: &[
            req("node", NODE, "the text layer"),
            req(
                "spans",
                ParamKind::Model("CharSpans"),
                "the runs, counted in its characters",
            ),
        ],
        reads_only: false,
        run: text::set_text_spans,
    },
    Verb {
        name: "set_paragraph_style",
        doc: "Set text layers' paragraph style",
        params: &[
            req("nodes", NODES, "the text layers"),
            req("paragraph", ParamKind::Model("ParagraphStyle"), "the style"),
        ],
        reads_only: false,
        run: text::set_paragraph_style,
    },
    Verb {
        name: "set_block_style",
        doc: "Set text layers' block style: the box, overflow and vertical alignment",
        params: &[
            req("nodes", NODES, "the text layers"),
            req("block", ParamKind::Model("BlockStyle"), "the style"),
        ],
        reads_only: false,
        run: text::set_block_style,
    },
    Verb {
        name: "style_text",
        doc: "Set character attributes on a text layer, over all of it or a range of its characters",
        params: &[
            req("node", NODE, "the text layer"),
            req(
                "attrs",
                ParamKind::Model("[CharAttr]"),
                "the attributes to set",
            ),
            opt(
                "start",
                INDEX,
                "the first character styled, counted from 0; 0 unless given",
            ),
            opt(
                "end",
                INDEX,
                "the character after the last styled; the end unless given",
            ),
        ],
        reads_only: false,
        run: text::style_text,
    },
    Verb {
        name: "style_paragraphs",
        doc: "Set paragraph attributes on a text layer, over all of it or the paragraphs a range of its characters reaches",
        params: &[
            req("node", NODE, "the text layer"),
            req(
                "attrs",
                ParamKind::Model("[ParaAttr]"),
                "the attributes to set",
            ),
            opt(
                "start",
                INDEX,
                "the first character of the range, counted from 0; 0 unless given",
            ),
            opt(
                "end",
                INDEX,
                "the character after the range; the end unless given",
            ),
        ],
        reads_only: false,
        run: text::style_paragraphs,
    },
    // --- paint --------------------------------------------------------------
    Verb {
        name: "set_fills",
        doc: "Replace layers' fills (colours, gradients, images), bottom first, as the Fill card writes a selection: a group's reach its shapes",
        params: &[
            req("nodes", NODES, "the layers"),
            req("fills", ParamKind::Model("[Fill]"), "the fills"),
        ],
        reads_only: false,
        run: paint::set_fills,
    },
    Verb {
        name: "set_strokes",
        doc: "Replace layers' strokes, bottom first, as the Stroke card writes a selection: a group's reach its shapes",
        params: &[
            req("nodes", NODES, "the layers"),
            req("strokes", ParamKind::Model("[Stroke]"), "the strokes"),
        ],
        reads_only: false,
        run: paint::set_strokes,
    },
    Verb {
        name: "set_effects",
        doc: "Replace layers' effects, shadows and blurs in order, on the outermost of them",
        params: &[
            req("nodes", NODES, "the layers"),
            req("effects", ParamKind::Model("[Effect]"), "the effects"),
        ],
        reads_only: false,
        run: paint::set_effects,
    },
    Verb {
        name: "merge_colours",
        doc: "Make near-identical colours one, as Colour review merges a group: every place painted in one of `colours` takes `into`",
        params: &[
            req(
                "colours",
                ParamKind::Model("[Hex]"),
                "the colours to replace, `#rrggbbaa` as `review_colours` writes them",
            ),
            req(
                "into",
                TEXT,
                "the colour they become, `#rrggbbaa`, one the document uses; a variable's colour binds them to it",
            ),
            opt(
                "nodes",
                NODES,
                "only the layers in and under these; every page unless given",
            ),
        ],
        reads_only: false,
        run: paint::merge_colours,
    },
    Verb {
        name: "set_exports",
        doc: "Replace layers' export settings",
        params: &[
            req("nodes", NODES, "the layers"),
            req(
                "exports",
                ParamKind::Model("[ExportSpec]"),
                "the settings; an SVG's `motion: \"Animated\"` plays its timelines",
            ),
        ],
        reads_only: false,
        run: paint::set_exports,
    },
    Verb {
        name: "set_reactions",
        doc: "Replace layers' prototype reactions: a trigger and the actions it runs, in order",
        params: &[
            req("nodes", NODES, "the layers"),
            req(
                "reactions",
                ParamKind::Model("[Reaction]"),
                "every reaction; an item without an `id` is new, and a transition left out is the page's \
                 (smart animate for a `ChangeState`, whose `instance` left out is the layer's own). \
                 An expression names a variable `{Count}`, a table `{Products.rows}`, `{Products.first.Price}` \
                 (`first`, `last`, `opened`, a row number) or `{Products.Price.sum}` (`min`, `max`, `avg`), \
                 and in a row action `{row.Price}`; text is quoted, and `fixed(x, 2)` writes a number's decimals",
            ),
        ],
        reads_only: false,
        run: prototype::set_reactions,
    },
    Verb {
        name: "copy_reactions",
        doc: "Add a layer's reactions after each layer's own, as Paste interactions does: what was the source's own instance or snap point becomes each layer's",
        params: &[
            req("nodes", NODES, "the layers that take them"),
            req("from", NODE, "the layer whose reactions are copied"),
        ],
        reads_only: false,
        run: prototype::copy_reactions,
    },
    Verb {
        name: "set_play",
        doc: "Replace layers' prototype settings: a frame's scroll and snap, a child's pin, an input, how a layer follows a drag, and a scroll effect",
        params: &[
            req("nodes", NODES, "the layers"),
            req("play", ParamKind::Model("LayerPlay"), "the settings"),
        ],
        reads_only: false,
        run: prototype::set_play,
    },
    Verb {
        name: "set_timeline",
        doc: "Set the timeline a top-level frame or main component owns, as `motion.timeline` reads. A setting left out keeps its value, `null` takes a new timeline's; `timeline: null` clears them all",
        params: &[
            req("node", NODE, "the top-level frame or main component"),
            opt(
                "timeline",
                ParamKind::Model("Timeline"),
                "`length_ms`, `design_ms` (the time the stored design shows), `snap` (`Fps60`, `Fps30`, `Off`), `repeat` (`Once`, a count, `Forever`), `direction` (`Normal`, `Reverse`, `Alternate`, `AlternateReverse`), `start` (`AfterTransition`, `WithTransition`, a main's `InView`: once each use scrolls in, on its own clock), `drive` (`\"time\"`, `{\"scroll\": {\"frame\", \"from\", \"to\"}}` in px, a main's `{\"view\": \"enter\"}`)",
            ),
        ],
        reads_only: false,
        run: motion::set_timeline,
    },
    Verb {
        name: "set_track",
        doc: "Write one property's track whole, as `motion.tracks` reads, or remove it with `keys: null`. A track off the design at the design time moves the design to it (an offset is re-zeroed)",
        params: &[
            req("node", NODE, "the layer"),
            req(
                "property",
                ParamKind::Model("TrackProperty"),
                "`X`, `Y` (px offsets), `Rotation` (degrees), `ScaleX`, `ScaleY` (factors, 1 at design time, about the `set_pivot` point), `Opacity` (0–1), `Radius` (linked corners), `Width`, `Height`, `Visible` (1 or 0, held); by item id, or the word alone for a layer's only one: `{\"Fill\": id}`, `{\"StrokeColor\": id}` (solid), `{\"StrokeWidth\": id}`, `{\"ShadowX\"|\"ShadowY\"|\"ShadowBlur\"|\"ShadowSpread\"|\"ShadowColor\": id}`, `{\"Blur\": id}` (an even blur), `{\"TrimStart\"|\"TrimEnd\": id}` (0–1); `{\"StopColor\": {\"fill\": id, \"stop\": n}}`; `{\"Path\": {\"layer\": id, \"turn\": bool}}` (0–1 along its outline; no rotation or scale beside it)",
            ),
            opt(
                "keys",
                ParamKind::Model("[Key]"),
                "`ms`, `value` (a number, or `\"#rrggbb\"`) and `ease` to the next: a curve (`\"EaseOut\"`, the default; `{\"Cubic\": […]}`), `{\"Spring\": {…}}`, `{\"Steps\": {count, jump}}` or `\"Hold\"`; before the first key its value holds",
            ),
            opt(
                "by_parent",
                BOOL,
                "on an instance root: true (the default) keys the timeline around it, false its main's",
            ),
        ],
        reads_only: false,
        run: motion::set_track,
    },
    Verb {
        name: "set_instance_motion",
        doc: "Set how an instance plays its main component's timeline, as `motion.clock` reads. A setting left out keeps its value, `null` follows the timeline's; `clock: null` resets every one",
        params: &[
            req("node", NODE, "the instance"),
            opt(
                "clock",
                ParamKind::Model("InstanceClock"),
                "`start`, `repeat` (also `Hold`) and `direction` as a timeline's, `delay_ms` (negative starts part-way in; under `Hold`, the frame shown), `speed` (0.1 to 10), `ends` (`Design`, `First`, `Last`, `Both`)",
            ),
        ],
        reads_only: false,
        run: motion::set_instance_motion,
    },
    Verb {
        name: "add_image",
        doc: "Add a picture to the document for a fill to show; answers its image id",
        params: &[req(
            "bytes",
            TEXT,
            "the PNG, JPEG, WebP or GIF file, in base64",
        )],
        reads_only: false,
        run: media::add_image,
    },
    Verb {
        name: "replace_image",
        doc: "Show another picture in a layer's fill, keeping how the old one was framed",
        params: &[
            req("node", NODE, "the layer"),
            req("image", TEXT, "the picture, by the id `add_image` answered"),
            opt(
                "index",
                INDEX,
                "the fill, 0 the bottom; its first picture fill unless given",
            ),
        ],
        reads_only: false,
        run: media::replace_image,
    },
    Verb {
        name: "trace_image",
        doc: "Trace a picture layer as shown into filled paths, in a Trace group just above it; answers the group",
        params: &[
            req("node", NODE, "the picture layer"),
            opt(
                "colours",
                INDEX,
                "trace in this many colours, 2 to 16; black and white unless given",
            ),
            opt(
                "threshold",
                ParamKind::Number,
                "in black and white, how dark a pixel turns black, 0 to 1; 0.5 unless given",
            ),
            opt(
                "detail",
                ParamKind::Number,
                "how closely the curves follow the pixels, 0 to 1; 0.6 unless given",
            ),
            opt(
                "corners",
                ParamKind::Number,
                "how readily a turn stays a corner, 0 to 1; 0.5 unless given",
            ),
            opt(
                "speck",
                ParamKind::Number,
                "regions smaller than this many units across merge into their surroundings; 4 unless given",
            ),
            opt(
                "keep",
                BOOL,
                "keep the picture under the trace; true unless given",
            ),
        ],
        reads_only: false,
        run: media::trace_image,
    },
    Verb {
        name: "fix_contrast",
        doc: "Give layers whose contrast fails the nearest colour that passes, or a colour or variable you name",
        params: &[
            req("nodes", NODES, "text layers and small shapes"),
            opt(
                "level",
                ParamKind::Choice(LEVELS),
                "the standard: `aa` unless given, `aaa` or `apca`",
            ),
            opt(
                "colour",
                ParamKind::Model("Color"),
                "the colour the failing paints take; the nearest passing one unless given",
            ),
            opt(
                "variable",
                ParamKind::Id("variable"),
                "a colour variable the failing paints are bound to instead",
            ),
        ],
        reads_only: false,
        run: paint::fix_contrast,
    },
    Verb {
        name: "clean_up",
        doc: "Take away what draws nothing: hidden paint, covered fills, hidden and empty \
              layers, one-layer groups, guides; what would change a pixel is left",
        params: &[
            opt(
                "nodes",
                NODES,
                "the layers to clean, with everything under them; every page but drafts \
                 unless given",
            ),
            opt(
                "hidden_paint",
                ParamKind::Bool,
                "hidden fills, strokes, effects and grids; on unless given",
            ),
            opt(
                "covered_fills",
                ParamKind::Bool,
                "fills under an opaque solid fill; on unless given",
            ),
            opt(
                "hidden_layers",
                ParamKind::Bool,
                "hidden layers; off unless given",
            ),
            opt(
                "empty_layers",
                ParamKind::Bool,
                "empty layers; on unless given",
            ),
            opt(
                "one_layer_groups",
                ParamKind::Bool,
                "groups holding one layer; on unless given",
            ),
            opt(
                "guides",
                ParamKind::Bool,
                "ruler guides in scope; off unless given",
            ),
            opt(
                "skip_locked",
                ParamKind::Bool,
                "leave locked layers alone; on unless given",
            ),
        ],
        reads_only: false,
        run: structure::clean_up,
    },
    Verb {
        name: "fill_content",
        doc: "Fill text layers with realistic names, addresses, companies, text, numbers and \
              dates, and avatar shapes with initials or a pattern",
        params: &[
            req(
                "nodes",
                NODES,
                "the layers to fill, with every text layer under them",
            ),
            opt(
                "locale",
                TEXT,
                "a shipped locale's tag (en-US, en-GB, de, fr, es, it, pt-BR, nl); the \
                 layers' own Language when they agree, else en-US, unless given",
            ),
            opt(
                "kind",
                ParamKind::Choice(&crate::content_fill::KIND_KEYS),
                "one kind for every text layer; each read from its name, then its text, \
                 unless given",
            ),
            opt(
                "records",
                ParamKind::Bool,
                "keep each frame's values together; on unless given",
            ),
            opt(
                "avatars",
                ParamKind::Choice(&["initials", "pattern", "none"]),
                "how shapes named as avatars are drawn; initials unless given",
            ),
            opt(
                "seed",
                INDEX,
                "the draw: one seed always fills the same values; 0 unless given",
            ),
            opt(
                "example_emails",
                ParamKind::Bool,
                "every email at example.com, which reaches no one; off unless given",
            ),
            opt(
                "table",
                TEXT,
                "a table: layers named like its columns take them, a row a record",
            ),
            opt("from_row", INDEX, "the first record's row, from 1"),
            opt("shuffled", ParamKind::Bool, "rows dealt by the seed"),
        ],
        reads_only: false,
        run: media::fill_content,
    },
    // --- layout -------------------------------------------------------------
    Verb {
        name: "set_display",
        doc: "Make frames lay out their children as flex or grid, or stop",
        params: &[
            req("nodes", NODES, "the frames"),
            opt(
                "display",
                ParamKind::Model("Display"),
                "the layout; absent turns it off",
            ),
        ],
        reads_only: false,
        run: layout::set_display,
    },
    Verb {
        name: "set_layout_item",
        doc: "Set how layers size and place themselves in their parents' layouts",
        params: &[
            req("nodes", NODES, "the layers"),
            req(
                "item",
                ParamKind::Model("LayoutItem"),
                "their item properties; a width or height `Auto` keeps the stored size, `FitContent` hugs, {\"Percent\": 100} fills",
            ),
        ],
        reads_only: false,
        run: layout::set_layout_item,
    },
    Verb {
        name: "set_insets",
        doc: "Pin layers to their frames' sides, as CSS insets and auto margins; in a flex or grid frame, out of the flow (absolute)",
        params: &[
            req("nodes", NODES, "the layers"),
            req("insets", ParamKind::Model("Insets"), "the four sides"),
        ],
        reads_only: false,
        run: layout::set_insets,
    },
    Verb {
        name: "set_layout_grids",
        doc: "Replace frames' layout grids, the columns and rows drawn over them to line work up against",
        params: &[
            req("nodes", NODES, "the frames"),
            req(
                "grids",
                ParamKind::Model("[LayoutGrid]"),
                "every grid, each from its `axis` with the rest as a new one has unless given; an empty list removes them",
            ),
        ],
        reads_only: false,
        run: layout::set_layout_grids,
    },
    // --- charts -------------------------------------------------------------
    Verb {
        name: "insert_chart",
        doc: "Make a chart of `kind` in `parent`, on its own table or the kind's sample; answers its frame",
        params: &[
            req("parent", NODE, "the frame, group or page to make it in"),
            req("kind", ParamKind::Choice(CHART_KINDS), "what it draws"),
            opt(
                "table",
                ParamKind::Model("ChartTable"),
                "its data; the kind's sample table unless given",
            ),
            opt(
                "mapping",
                ParamKind::Model("ChartMapping"),
                "which columns it reads, by id; read off the column types unless given",
            ),
            opt(
                "x",
                ParamKind::Number,
                "its left edge in the frame round it; 0 unless given",
            ),
            opt(
                "y",
                ParamKind::Number,
                "its top edge in the frame round it; 0 unless given",
            ),
            opt("width", ParamKind::Number, "its width; 480 unless given"),
            opt("height", ParamKind::Number, "its height; 280 unless given"),
            opt(
                "index",
                INDEX,
                "its place among the parent's children, 0 the bottom",
            ),
            opt("name", TEXT, "its name; Chart unless given"),
        ],
        reads_only: false,
        run: chart::insert_chart,
    },
    Verb {
        name: "set_chart",
        doc: "Change a chart's kind, patch its mapping or options, colour or style its series and marks, or set its highlight or references; its parts follow. A switch to or from a Sankey re-reads the mapping off the table's columns before `mapping` patches it",
        params: &[
            req("node", NODE, "the chart"),
            opt("kind", ParamKind::Choice(CHART_KINDS), "what it draws"),
            opt(
                "mapping",
                ParamKind::Model("ChartMapping"),
                "the roles to change, by column id; a null clears one",
            ),
            opt(
                "options",
                ParamKind::Model("ChartOptions"),
                "the options to change, nested as the chart holds them; a null resets one",
            ),
            opt(
                "colours",
                ParamKind::Model("ChartColours"),
                "by series, slice, group or node name: \"#rrggbb\" or a colour variable",
            ),
            opt(
                "series",
                ParamKind::Model("ChartSeries"),
                "by series name: `dash` Solid|Dashed|Dotted, `point` Circle|Square|Diamond|Triangle (null: the chart's), `visible`",
            ),
            opt(
                "highlight",
                ParamKind::Model("ChartHighlight"),
                "categories or series by name, the rest muted; null clears",
            ),
            opt(
                "references",
                ParamKind::Model("[ChartReference]"),
                "every reference line and band, at most 16",
            ),
        ],
        reads_only: false,
        run: chart::set_chart,
    },
    Verb {
        name: "set_chart_data",
        doc: "Point a chart at a table of the document's (`data`), or give it new cells (`table`), keeping the mapping and series colours of each column whose name survives. On a chart reading a table the cells go into that table unless `write` is `chart`; a table other lists or charts read too needs `write`",
        params: &[
            req("node", NODE, "the chart"),
            opt(
                "table",
                ParamKind::Model("ChartTable"),
                "its new data; column ids are its own",
            ),
            opt(
                "data",
                TEXT,
                "a table of the document's, by id or name, for the chart to read",
            ),
            opt(
                "write",
                ParamKind::Choice(&["table", "chart"]),
                "with `table` on a chart reading a table: `table` writes the cells into it for every reader, `chart` gives this chart its own copy",
            ),
        ],
        reads_only: false,
        run: tables::set_chart_data,
    },
    Verb {
        name: "flatten_chart",
        doc: "Drop charts' descriptions, leaving their parts as ordinary layers where they are",
        params: &[req("nodes", NODES, "the charts")],
        reads_only: false,
        run: chart::flatten_chart,
    },
    Verb {
        name: "add_table",
        doc: "Add a table to the document, as *Data tables*' *New table*: named `Table N` unless given, a taken name numbered past; with no `columns`, `Column 1` and one empty row. Answers its id",
        params: &[
            opt("name", TEXT, "its name"),
            opt(
                "columns",
                ParamKind::Model("[ColumnName]"),
                "its column names, in order",
            ),
            opt(
                "rows",
                ParamKind::Model("TableRows"),
                "its rows, one text cell per column",
            ),
        ],
        reads_only: false,
        run: tables::add_table,
    },
    Verb {
        name: "edit_table",
        doc: "Edit a table's cells, rows and columns in one step; every list and chart reading it follows. Rows count from 1 as the table stands before the call; `set` and `add` name columns as they stand after `columns`. Refused on a linked table",
        params: &[
            req("table", TEXT, "the table, by id or name"),
            opt(
                "set",
                ParamKind::Model("[TableCell]"),
                "cells to write: row, column (name or id), text",
            ),
            opt(
                "add",
                ParamKind::Model("[TableRow]"),
                "rows to add, each by column name; a column left out is empty",
            ),
            opt(
                "at",
                INDEX,
                "the row the added rows start at; the end unless given",
            ),
            opt(
                "delete",
                ParamKind::Model("[RowNumber]"),
                "the rows to delete",
            ),
            opt(
                "columns",
                ParamKind::Model("TableColumns"),
                "columns to add, rename (old to new) and delete, by name",
            ),
        ],
        reads_only: false,
        run: tables::edit_table,
    },
    Verb {
        name: "set_table",
        doc: "Replace a table's columns and rows, keeping its id; a column keeps its id, and the fills reading it, where the old table has one of its name. Refused on a linked table",
        params: &[
            req("table", TEXT, "the table, by id or name"),
            req(
                "columns",
                ParamKind::Model("[ColumnName]"),
                "its column names, in order",
            ),
            req(
                "rows",
                ParamKind::Model("TableRows"),
                "its rows, one text cell per column",
            ),
        ],
        reads_only: false,
        run: tables::set_table,
    },
    Verb {
        name: "rename_table",
        doc: "Rename a table; a name another table has is numbered past it",
        params: &[
            req("table", TEXT, "the table, by id or name"),
            req("name", TEXT, "its new name"),
        ],
        reads_only: false,
        run: tables::rename_table,
    },
    Verb {
        name: "delete_table",
        doc: "Delete a table no list or chart reads; a linked table's file is untouched",
        params: &[req("table", TEXT, "the table, by id or name")],
        reads_only: false,
        run: tables::delete_table,
    },
    Verb {
        name: "unlink_table",
        doc: "Drop a table's linked file, keeping its cells, so it can be edited",
        params: &[req("table", TEXT, "the table, by id or name")],
        reads_only: false,
        run: tables::unlink_table,
    },
    Verb {
        name: "make_list",
        doc: "Make an instance a list over a table, as *Make a list from data*: wrapped in a frame that repeats it once per row, each copy's properties filled from its row",
        params: &[
            req("node", NODE, "the instance"),
            req("table", TEXT, "the table, by id or name"),
            opt(
                "fill",
                ParamKind::Model("ListFill"),
                "property name to column name; the columns named as the properties unless given",
            ),
        ],
        reads_only: false,
        run: tables::make_list,
    },
    Verb {
        name: "set_list",
        doc: "Change a list's card fields; columns are named in the table it then reads",
        params: &[
            req("node", NODE, "the list's frame or its template"),
            opt(
                "table",
                TEXT,
                "the table it reads, by id or name; a fill keeps its column's name",
            ),
            opt(
                "rows",
                ParamKind::Model("ListRows"),
                "\"all\", {\"first\": n}, {\"row\": n} or \"opened\"",
            ),
            opt(
                "fill",
                ParamKind::Model("ListFill"),
                "property name to column name, replacing every fill",
            ),
            opt(
                "filter",
                ParamKind::Model("ListFilter"),
                "column tests, all passing unless `any`; a value may read `{variable}`",
            ),
            opt(
                "sort",
                ParamKind::Model("ListSort"),
                "the columns its rows sort by, at most two",
            ),
            opt(
                "stagger_ms",
                ParamKind::Number,
                "row-to-row motion delay, ms",
            ),
        ],
        reads_only: false,
        run: tables::set_list,
    },
    Verb {
        name: "detach_list",
        doc: "Detach lists: each keeps its rows as plain instances and stops reading its table",
        params: &[req("nodes", NODES, "the lists' frames")],
        reads_only: false,
        run: tables::detach_list,
    },
];
