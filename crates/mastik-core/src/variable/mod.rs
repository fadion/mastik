//! Variables and modes (§5.3f, §15 D1037, D1038, D1039).
//!
//! A **variable** is a named value of one type with **one value per mode** of
//! its [`Collection`]. Each collection has its own mode list, its default the
//! first. A frame may set one mode per collection for itself and everything
//! under it ([`crate::Node::modes`]); each collection inherits on its own, and
//! anything below no frame that sets one of a collection's modes reads that
//! collection's default.
//!
//! A cell is a value or an **alias** — another variable of the same type, named
//! per mode, in any collection — never a fifth type. The target reads its own
//! collection's mode in force. A variable's **scope** ([`Scope`]) is the fields
//! it may bind. A field bound to a variable holds
//! [`BrushSource::Bound`]; the value it draws is found **at read**, against the mode
//! in force at the node, and is in no node (invariant 4, §12 property 4).
//!
//! The table is the third piece of document state that is not a node, after the
//! guides and the images, and it is changed the way they are: by operations that
//! name a variable or a mode rather than a node ([`crate::Operation`]'s
//! `*Variable*` and `*Mode*` arms). Its rules are a post-condition of every
//! transaction ([`check()`]), as the component rules are, because a binding breaks
//! when its *target* goes.

use crate::id::NodeId;
use peniko::Color;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::collections::BTreeMap;

mod check;
mod edits;
mod modes;
mod paste;
mod remove;
mod slots;

pub use check::*;
pub use edits::*;
pub use modes::*;
pub use paste::*;
pub use remove::*;
pub use slots::*;

macro_rules! wire_id {
    ($name:ident, $what:literal) => {
        /// A [`NodeId`] under a newtype, minted from the session's one
        /// [`crate::IdSource`] as a guide's is — so it can never collide with a
        /// node's, and `reserve_existing_ids` covers it without a second counter.
        #[derive(Clone, Copy, PartialEq, Eq, Hash, Ord, PartialOrd)]
        pub struct $name(pub NodeId);

        impl std::fmt::Debug for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, concat!($what, " {:?}"), self.0)
            }
        }

        /// Written as the node id's wire form, `"<actor-hex>:<seq>"`.
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(&self.0.to_wire())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let s = String::deserialize(d)?;
                NodeId::from_wire(&s)
                    .map($name)
                    .ok_or_else(|| serde::de::Error::custom(format!("bad id {s:?}")))
            }
        }
    };
}

wire_id!(VarId, "variable");
wire_id!(ModeId, "mode");
wire_id!(CollectionId, "collection");

impl CollectionId {
    /// The id of the collection a document's variables open in when its file
    /// names none — every document saved before collections. Never minted: actor
    /// 0 is no session's.
    pub const FIRST: CollectionId = CollectionId(NodeId { actor: 0, seq: 1 });

    pub fn is_first(&self) -> bool {
        *self == Self::FIRST
    }
}

impl crate::IdSource {
    /// A fresh [`VarId`].
    pub fn mint_var(&mut self) -> VarId {
        VarId(self.mint())
    }
    /// A fresh [`ModeId`].
    pub fn mint_mode(&mut self) -> ModeId {
        ModeId(self.mint())
    }
    /// A fresh [`CollectionId`].
    pub fn mint_collection(&mut self) -> CollectionId {
        CollectionId(self.mint())
    }
}

/// One of the document's modes — a column of its collection's table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mode {
    pub id: ModeId,
    pub name: String,
}

/// The name the first collection takes when its file names none.
pub const FIRST_COLLECTION_NAME: &str = "Variables";

/// A named set of variables with modes of its own, the first its default.
///
/// **A variable's collection is the one owning its cells' modes**
/// ([`Variables::collection_of`]), so a variable records none and moving one is
/// rewriting its cells. A frame sets at most one mode per collection, and each
/// collection's mode is inherited on its own ([`crate::Document::modes_at`]).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: CollectionId,
    pub name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<Mode>,
    /// Each mode's minimum width in px when the collection is **picked by
    /// width**, `None` when it is not ([`Breakpoints`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub breakpoints: Option<Breakpoints>,
}

/// A by-width collection's minimum width per mode, keyed by mode id so adding,
/// removing or moving a mode leaves the other widths where they are. The first
/// mode's is 0 and the widths ascend in mode order ([`check()`]), so the default is
/// always the narrowest.
pub type Breakpoints = BTreeMap<ModeId, f64>;

impl Collection {
    /// The collection every document starts with: [`CollectionId::FIRST`],
    /// named [`FIRST_COLLECTION_NAME`], no modes.
    pub fn first() -> Collection {
        Collection {
            id: CollectionId::FIRST,
            name: FIRST_COLLECTION_NAME.into(),
            modes: Vec::new(),
            breakpoints: None,
        }
    }

    pub fn default_mode(&self) -> Option<ModeId> {
        self.modes.first().map(|m| m.id)
    }

    pub fn has(&self, mode: ModeId) -> bool {
        self.modes.iter().any(|m| m.id == mode)
    }

    /// Whether a top-level frame picks this collection's mode from its width.
    pub fn by_width(&self) -> bool {
        self.breakpoints.is_some()
    }

    /// `mode`'s minimum width, in a collection picked by width.
    pub fn min_width(&self, mode: ModeId) -> Option<f64> {
        self.breakpoints.as_ref()?.get(&mode).copied()
    }

    /// The mode a frame `width` wide picks: the one with the largest minimum it
    /// reaches, else the first. `None` when the collection is not picked by
    /// width or has no modes.
    pub fn mode_for_width(&self, width: f64) -> Option<ModeId> {
        let b = self.breakpoints.as_ref()?;
        self.modes
            .iter()
            .rev()
            .find(|m| b.get(&m.id).is_some_and(|min| width >= *min))
            .or(self.modes.first())
            .map(|m| m.id)
    }
}

/// A family of fields a variable may bind — its **scope** is a set of these.
///
/// Grouped as the inspector's cards group them, each binding one kind
/// ([`Field::kind`]). Visibility is the boolean's one field, so a boolean has
/// no scope to narrow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Field {
    /// A width or a height.
    Size,
    /// A min or max width or height.
    Limits,
    /// A gap or a padding.
    Spacing,
    Corner,
    StrokeWidth,
    Opacity,
    /// An effect's X, Y, blur or spread.
    Effect,
    /// A text's size, line height, letter or paragraph spacing.
    Type,
    Weight,
    Fill,
    Stroke,
    Content,
    Family,
    /// A flex container's direction: a string naming one, *Row* or *Column*.
    FlexDirection,
    /// A flex container's wrap: *Wrap*, *No wrap*.
    FlexWrap,
    Visible,
}

impl Field {
    pub const ALL: [Field; 16] = [
        Field::Size,
        Field::Limits,
        Field::Spacing,
        Field::Corner,
        Field::StrokeWidth,
        Field::Opacity,
        Field::Effect,
        Field::Type,
        Field::Weight,
        Field::Fill,
        Field::Stroke,
        Field::Content,
        Field::Family,
        Field::FlexDirection,
        Field::FlexWrap,
        Field::Visible,
    ];

    /// The kind of variable this field binds.
    pub fn kind(self) -> VarKind {
        match self {
            Field::Fill | Field::Stroke => VarKind::Color,
            Field::Content | Field::Family | Field::FlexDirection | Field::FlexWrap => {
                VarKind::String
            }
            Field::Visible => VarKind::Boolean,
            _ => VarKind::Number,
        }
    }

    /// Every field binding `kind`, in [`Field::ALL`]'s order.
    pub fn of_kind(kind: VarKind) -> impl Iterator<Item = Field> {
        Field::ALL.into_iter().filter(move |f| f.kind() == kind)
    }

    /// Whether the field holds a length in px — what makes a number scoped to
    /// these alone a DTCG `dimension`. A text's type numbers are px or `%`;
    /// counted as lengths, as the field shows px by default.
    pub fn is_length(self) -> bool {
        matches!(
            self,
            Field::Size
                | Field::Limits
                | Field::Spacing
                | Field::Corner
                | Field::StrokeWidth
                | Field::Effect
                | Field::Type
        )
    }

    /// The name a scope is saved and exported under.
    pub fn wire(self) -> &'static str {
        match self {
            Field::Size => "size",
            Field::Limits => "limits",
            Field::Spacing => "spacing",
            Field::Corner => "corner",
            Field::StrokeWidth => "strokeWidth",
            Field::Opacity => "opacity",
            Field::Effect => "effect",
            Field::Type => "type",
            Field::Weight => "weight",
            Field::Fill => "fill",
            Field::Stroke => "stroke",
            Field::Content => "content",
            Field::Family => "family",
            Field::FlexDirection => "flexDirection",
            Field::FlexWrap => "flexWrap",
            Field::Visible => "visible",
        }
    }

    /// Whether only a variable scoped to it binds it — not one with no scope,
    /// which binds every other field of its kind. A flex direction or wrap
    /// takes only its own words, so an unscoped string (a label's *Continue*)
    /// never lands on one.
    pub fn needs_scope(self) -> bool {
        matches!(self, Field::FlexDirection | Field::FlexWrap)
    }

    /// The words a string bound to it may hold, when it takes only its own (a
    /// direction's, a wrap's); empty for any other field.
    pub fn words(self) -> Vec<&'static str> {
        use crate::container::{FlexDirection, FlexWrap};
        match self {
            Field::FlexDirection => FlexDirection::ALL.map(FlexDirection::word).to_vec(),
            Field::FlexWrap => FlexWrap::ALL.map(FlexWrap::word).to_vec(),
            _ => Vec::new(),
        }
    }

    /// Whether `s` is one of [`Self::words`] (or its CSS keyword), for a field
    /// that takes only its own.
    pub fn takes(self, s: &str) -> bool {
        use crate::container::{FlexDirection, FlexWrap};
        match self {
            Field::FlexDirection => FlexDirection::from_word(s).is_some(),
            Field::FlexWrap => FlexWrap::from_word(s).is_some(),
            _ => true,
        }
    }

    pub fn from_wire(s: &str) -> Option<Field> {
        Field::ALL.into_iter().find(|f| f.wire() == s)
    }

    fn bit(self) -> u16 {
        1 << Field::ALL.iter().position(|f| *f == self).expect("listed")
    }
}

/// The fields a variable may bind, when not every field of its kind
/// ([`Variable::scope`]). Saved as a list of [`Field::wire`] names in
/// [`Field::ALL`]'s order; an unknown name is dropped on load.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Scope(u16);

impl Scope {
    pub fn of(fields: impl IntoIterator<Item = Field>) -> Scope {
        Scope(fields.into_iter().fold(0, |b, f| b | f.bit()))
    }
    pub fn contains(self, f: Field) -> bool {
        self.0 & f.bit() != 0
    }
    pub fn with(self, f: Field, on: bool) -> Scope {
        Scope(if on {
            self.0 | f.bit()
        } else {
            self.0 & !f.bit()
        })
    }
    pub fn fields(self) -> impl Iterator<Item = Field> {
        Field::ALL.into_iter().filter(move |f| self.contains(*f))
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
}

impl Serialize for Scope {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.fields().map(Field::wire))
    }
}

impl<'de> Deserialize<'de> for Scope {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let names = Vec::<String>::deserialize(d)?;
        Ok(Scope::of(names.iter().filter_map(|n| Field::from_wire(n))))
    }
}

/// What a variable holds. Build step 1's two, step 2's boolean, bound to a
/// layer's visibility (D1038 (d), §15 D1059), and step 6's string, bound to a
/// text's content and its family (§15 D1069).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum VarKind {
    Color,
    Number,
    Boolean,
    String,
}

impl VarKind {
    /// The kind as a sentence names it: *colour*, *number*, *boolean*, *string*.
    pub fn word(self) -> &'static str {
        match self {
            VarKind::Color => "colour",
            VarKind::Number => "number",
            VarKind::Boolean => "boolean",
            VarKind::String => "string",
        }
    }
}

/// One variable's value in one mode.
///
/// Not `Copy` since the string kind (§15 D1069): a cell is cloned where it was
/// copied.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Cell {
    Color(Color),
    Number(f64),
    Boolean(bool),
    String(String),
    /// Another variable of the same kind, read in the same mode (§5.3f).
    Alias(VarId),
    /// The opposite of another boolean variable, read as an alias is: an
    /// off/on pair needs one variable, not two kept in step.
    Not(VarId),
}

impl Cell {
    /// The kind of value this cell holds, `None` for an alias or an opposite —
    /// whose kind is its target's.
    pub fn kind(&self) -> Option<VarKind> {
        match self {
            Cell::Color(_) => Some(VarKind::Color),
            Cell::Number(_) => Some(VarKind::Number),
            Cell::Boolean(_) => Some(VarKind::Boolean),
            Cell::String(_) => Some(VarKind::String),
            Cell::Alias(_) | Cell::Not(_) => None,
        }
    }

    /// The variable an alias or an opposite reads.
    pub fn target(&self) -> Option<VarId> {
        match self {
            Cell::Alias(t) | Cell::Not(t) => Some(*t),
            _ => None,
        }
    }

    /// This cell reading `to` in place of its target; a value is kept.
    pub fn retarget(&self, to: VarId) -> Cell {
        match self {
            Cell::Alias(_) => Cell::Alias(to),
            Cell::Not(_) => Cell::Not(to),
            c => c.clone(),
        }
    }

    fn is_finite(&self) -> bool {
        match self {
            Cell::Color(c) => c.components.iter().all(|x| x.is_finite()),
            Cell::Number(n) => n.is_finite(),
            Cell::Boolean(_) | Cell::String(_) | Cell::Alias(_) | Cell::Not(_) => true,
        }
    }
}

/// A resolved value: what a cell comes to once its aliases are followed.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Color(Color),
    Number(f64),
    Boolean(bool),
    String(String),
}

impl Value {
    /// The kind of variable this is a value of.
    pub fn kind(&self) -> VarKind {
        match self {
            Value::Color(_) => VarKind::Color,
            Value::Number(_) => VarKind::Number,
            Value::Boolean(_) => VarKind::Boolean,
            Value::String(_) => VarKind::String,
        }
    }

    /// The string, `None` for any other kind.
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

impl From<Value> for Cell {
    /// The cell holding `v` itself — what an alias becomes when its target goes.
    fn from(v: Value) -> Cell {
        match v {
            Value::Color(c) => Cell::Color(c),
            Value::Number(n) => Cell::Number(n),
            Value::Boolean(b) => Cell::Boolean(b),
            Value::String(s) => Cell::String(s),
        }
    }
}

/// A variable: a name, a kind and one cell per mode.
///
/// **The name is a path** — `brand/500` — and the slashes are the browser's
/// groups (D1038 G); there is no group object. Names are unique within each of
/// the document's collections, and within each kit ([`check()`]), which is what
/// lets a paste from another document rebind by name.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Variable {
    pub id: VarId,
    pub name: String,
    pub kind: VarKind,
    /// One cell per mode, keyed by mode — **every** mode of one collection of the
    /// document for one of its own, which makes it that collection's, every mode
    /// of its kit for a kit's ([`KitModes`]); [`check()`] holds this, so a read
    /// never meets a missing column. Ordered by id for byte-stable saves
    /// (invariant 9), not by the modes' order.
    pub cells: BTreeMap<ModeId, Cell>,
    /// The fields it may bind, `None` for every field of its kind — including
    /// any that becomes bindable later. A boolean has none ([`check()`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<Scope>,
    /// Which kit it came from, for a variable a vendored main reads (§15 D1064)
    /// — `None` for the document's own. A kit's variable is **read-only** here, as
    /// a vendored main is: written by an update and by nothing the user does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<VarOrigin>,
    /// The kit variable this one of the document's own was **forked from** by
    /// *Make local* (§15 D1066) — `None` for every other. A mark, never a link:
    /// nothing updates a fork; a second *Make local* of the same kit binds to it
    /// rather than forking the kit's variable twice.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked: Option<VarOrigin>,
    /// What the variable is for, in the user's words; empty is none.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
}

impl Variable {
    /// The kit this variable came from, `None` for the document's own.
    pub fn kit(&self) -> Option<&str> {
        self.origin.as_ref().map(|o| o.kit.as_str())
    }

    /// Whether it may bind `field`: of the field's kind, and in its scope.
    pub fn binds(&self, field: Field) -> bool {
        self.kind == field.kind()
            && match self.scope {
                None => !field.needs_scope(),
                Some(s) => s.contains(field),
            }
    }
}

/// Where a kit's variable came from (§15 D1064): the kit's `meta.id`, the
/// variable in that kit's published state, and the version it was published at
/// — `crate::kit::Origin` for a variable. Its own id is minted here, as a vendored
/// node's is (§15 D1010), and [`Self::key`] is what an update and a second
/// insert match on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VarOrigin {
    pub kit: String,
    pub var: VarId,
    pub version: u32,
}

impl VarOrigin {
    /// Which kit, which variable there — the version left out, as
    /// `crate::kit::Origin::key` leaves it.
    pub fn key(&self) -> (&str, VarId) {
        (&self.kit, self.var)
    }
}

/// One kit's modes, as a document holding its variables keeps them (§15 D1064,
/// D1038 (b)): the kit's own lists, one per collection of the kit, and **the
/// per-kit mapping** from the document's modes onto them.
///
/// A kit's modes are not modes of the document, no frame of the document's own
/// sets one, and they appear nowhere but as the columns its variables are read
/// in. **Each kit collection maps from one document collection** — the one of
/// its name, else the first ([`Variables::kit_onto`]). Which column a layer
/// reads is the mapping's ([`Variables::kit_mode_at`]): the entry set by hand,
/// else the kit mode **of the same name** as that collection's mode in force,
/// else the kit collection's **first** mode.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KitModes {
    /// The kit's name when its variables arrived — the browser's group header,
    /// as `crate::kit::Origin::name` names a lost kit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The kit's modes, collection by collection, each in its order — a
    /// collection's first its fallback.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub modes: Vec<KitMode>,
    /// The mapping's hand-set entries, a mode of the document to a mode of the
    /// kit. A document mode with no entry maps by name, then to the first.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub map: BTreeMap<ModeId, ModeId>,
}

impl KitModes {
    pub fn mode(&self, id: ModeId) -> Option<&KitMode> {
        self.modes.iter().find(|m| m.id == id)
    }
    /// The modes of kit collection `collection`, in order.
    pub fn modes_in<'a>(&'a self, collection: &'a str) -> impl Iterator<Item = &'a KitMode> + 'a {
        self.modes
            .iter()
            .filter(move |m| m.collection == collection)
    }
    /// The kit's collections by name, in order — `""` for a kit's only one.
    pub fn collections(&self) -> Vec<&str> {
        let mut out: Vec<&str> = Vec::new();
        for m in &self.modes {
            if !out.contains(&m.collection.as_str()) {
                out.push(&m.collection);
            }
        }
        out
    }
}

/// One of a kit's modes, held here under an id of this document's (`id`) and
/// remembering the kit's own (`from`), which an update matches on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct KitMode {
    pub id: ModeId,
    pub name: String,
    pub from: ModeId,
    /// The name of the kit's collection it is a mode of — empty for a kit with
    /// one collection, so a kit published before collections reads as it did.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub collection: String,
}

/// The document's variables and its collections.
#[derive(Clone, Debug, PartialEq)]
pub struct Variables {
    /// Never empty ([`check()`]): a document starts with [`Collection::first`].
    pub(crate) collections: Vec<Collection>,
    pub(crate) vars: BTreeMap<VarId, Variable>,
    /// The modes of each kit whose variables this document holds, by kit id
    /// (§15 D1064).
    pub(crate) kits: BTreeMap<String, KitModes>,
    /// A frame read as if it were this wide, for the mode it picks by width —
    /// only in a preview's table ([`Self::with_width`]), never saved.
    pub(crate) previewed_width: Option<(NodeId, f64)>,
    /// A played copy's variable values ([`Self::set_played`]), which beat every
    /// mode. Empty outside a player; never saved and never written by an
    /// operation.
    pub(crate) played: BTreeMap<VarId, Value>,
}

impl Default for Variables {
    fn default() -> Self {
        Variables {
            collections: vec![Collection::first()],
            vars: BTreeMap::new(),
            kits: BTreeMap::new(),
            previewed_width: None,
            played: BTreeMap::new(),
        }
    }
}

impl Variables {
    /// The document's collections, in order.
    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }
    pub fn collection(&self, id: CollectionId) -> Option<&Collection> {
        self.collections.iter().find(|c| c.id == id)
    }
    pub fn collection_index(&self, id: CollectionId) -> Option<usize> {
        self.collections.iter().position(|c| c.id == id)
    }
    /// The first collection — where a document with one keeps everything.
    pub fn first_collection(&self) -> &Collection {
        &self.collections[0]
    }
    /// Whether the document holds more than one collection — when the browser,
    /// the frame's mode rows and the tooltips name them.
    pub fn has_collections(&self) -> bool {
        self.collections.len() > 1
    }
    /// The collection picked by width, if one is — at most one is ([`check()`]).
    pub fn by_width(&self) -> Option<&Collection> {
        self.collections.iter().find(|c| c.by_width())
    }
    /// The document's collection holding `mode` — `None` for a kit's mode.
    pub fn collection_of_mode(&self, mode: ModeId) -> Option<&Collection> {
        self.collections.iter().find(|c| c.has(mode))
    }
    /// The document's collection a variable of its own is in: the one owning
    /// its cells' modes. `None` for a kit's variable, or none at all.
    pub fn collection_of(&self, var: VarId) -> Option<&Collection> {
        let m = self.vars.get(&var)?.cells.keys().next()?;
        self.collection_of_mode(*m)
    }
    /// The document's own variables in collection `c`, in id order.
    pub fn of_collection(&self, c: CollectionId) -> impl Iterator<Item = &Variable> {
        let modes: Vec<ModeId> = self
            .collection(c)
            .map(|c| c.modes.iter().map(|m| m.id).collect())
            .unwrap_or_default();
        self.local()
            .filter(move |v| v.cells.keys().next().is_some_and(|m| modes.contains(m)))
    }
    /// Every one of the document's modes, collection by collection — never a
    /// kit's.
    pub fn modes(&self) -> impl Iterator<Item = &Mode> {
        self.collections.iter().flat_map(|c| c.modes.iter())
    }
    /// The first collection's default mode — what a document with one
    /// collection reads everywhere no frame sets one — or `None` when it has no
    /// modes.
    pub fn default_mode(&self) -> Option<ModeId> {
        self.collections.first().and_then(Collection::default_mode)
    }
    /// One of the **document's** modes — never a kit's.
    pub fn mode(&self, id: ModeId) -> Option<&Mode> {
        self.modes().find(|m| m.id == id)
    }
    /// Where `id` sits in its collection's list — index 0 is its default.
    pub fn mode_index(&self, id: ModeId) -> Option<usize> {
        self.collection_of_mode(id)?
            .modes
            .iter()
            .position(|m| m.id == id)
    }
    /// The default of the collection `mode` is a mode of, or `None` for a
    /// kit's mode.
    pub fn default_of(&self, mode: ModeId) -> Option<ModeId> {
        self.collection_of_mode(mode)?.default_mode()
    }
    /// The kits whose variables this document holds, and their modes.
    pub fn kits(&self) -> &BTreeMap<String, KitModes> {
        &self.kits
    }
    /// The kit `mode` is a mode of, with the mode — `None` for one of the
    /// document's own, or none at all.
    pub fn kit_mode_of(&self, mode: ModeId) -> Option<(&str, &KitMode)> {
        self.kits
            .iter()
            .find_map(|(k, km)| km.mode(mode).map(|m| (k.as_str(), m)))
    }
    /// Whether `mode` is a mode of the document or of a kit it holds.
    pub fn has_mode(&self, mode: ModeId) -> bool {
        self.mode(mode).is_some() || self.kit_mode_of(mode).is_some()
    }
    pub fn get(&self, id: VarId) -> Option<&Variable> {
        self.vars.get(&id)
    }
    /// Every variable, the kits' among them, in id order.
    pub fn iter(&self) -> impl Iterator<Item = &Variable> {
        self.vars.values()
    }
    /// The document's own variables, in id order — no kit's.
    pub fn local(&self) -> impl Iterator<Item = &Variable> {
        self.vars.values().filter(|v| v.origin.is_none())
    }
    /// The variables of `kit`, in id order.
    pub fn of_kit<'a>(&'a self, kit: &'a str) -> impl Iterator<Item = &'a Variable> + 'a {
        self.vars.values().filter(move |v| v.kit() == Some(kit))
    }
    /// The variable whose origin is `key`, a kit's variable held here.
    pub fn by_origin(&self, key: (&str, VarId)) -> Option<&Variable> {
        self.vars
            .values()
            .find(|v| v.origin.as_ref().is_some_and(|o| o.key() == key))
    }
    /// Whether the table holds nothing a file need write: no variable, no kit,
    /// and the one collection every document starts with, without modes.
    pub fn is_empty(&self) -> bool {
        self.vars.is_empty() && self.kits.is_empty() && self.collections == [Collection::first()]
    }
    /// The document's own variable named `name`, the first collection's first
    /// — a kit's are named in their kit, and a paste rebinds to one of those by
    /// its origin instead.
    pub fn by_name(&self, name: &str) -> Option<&Variable> {
        self.collections
            .iter()
            .find_map(|c| self.by_name_in(c.id, name))
    }
    /// Every variable named `name`, the kits' among them: what a name typed in
    /// an expression may mean. More than one is a name that reads two ways.
    pub fn ids_named(&self, name: &str) -> Vec<VarId> {
        self.iter()
            .filter(|v| v.name == name)
            .map(|v| v.id)
            .collect()
    }
    /// `id`'s name as an expression shows it: `None` when the variable is gone
    /// or another shares its name, so the field keeps the id that reads back.
    pub fn expr_name(&self, id: VarId) -> Option<String> {
        let name = &self.get(id)?.name;
        (self.iter().filter(|v| &v.name == name).count() == 1).then(|| name.clone())
    }
    /// The document's own variable named `name` in collection `c`.
    pub fn by_name_in(&self, c: CollectionId, name: &str) -> Option<&Variable> {
        self.of_collection(c).find(|v| v.name == name)
    }

    /// The modes a variable's cells are keyed by: its collection's for one of
    /// the document's own, its kit's for a kit's.
    pub fn columns(&self, v: &Variable) -> Vec<ModeId> {
        let first = v.cells.keys().next().copied();
        match v.kit() {
            None => first
                .and_then(|m| self.collection_of_mode(m))
                .map(|c| c.modes.iter().map(|m| m.id).collect()),
            // A first cell that is none of its kit's names the kit's first
            // collection, so the check finds the stray and the missing cells.
            Some(kit) => self.kits.get(kit).map(|k| {
                let c = first
                    .and_then(|m| k.mode(m))
                    .or(k.modes.first())
                    .map_or("", |m| m.collection.as_str());
                k.modes_in(c).map(|m| m.id).collect()
            }),
        }
        .unwrap_or_else(|| v.cells.keys().copied().collect())
    }

    /// The kit collection a kit's variable is in, by name — `""` for a kit's
    /// only one. `None` for one of the document's own.
    pub fn kit_collection_of<'a>(&'a self, v: &Variable) -> Option<&'a str> {
        let k = self.kits.get(v.kit()?)?;
        Some(k.mode(*v.cells.keys().next()?)?.collection.as_str())
    }

    /// The document collection kit collection `collection` maps from: the one
    /// of its name, else the first.
    pub fn kit_onto(&self, collection: &str) -> Option<&Collection> {
        self.collections
            .iter()
            .find(|c| !collection.is_empty() && c.name == collection)
            .or(self.collections.first())
    }

    /// The column of `kit`'s first collection read when `mode` is in force
    /// (§15 D1064, D1038 (b)): [`Self::kit_mode_at`] with that one mode set,
    /// `None` every collection's default. `None` only for a kit this table does
    /// not hold.
    pub fn kit_mode(&self, kit: &str, mode: Option<ModeId>) -> Option<ModeId> {
        let first = self.kits.get(kit)?.modes.first()?.collection.clone();
        self.kit_mode_at(kit, &first, mode.as_slice())
    }

    /// The column of `kit`'s collection `collection` read under `set`, the
    /// modes in force nearest first ([`crate::Document::modes_at`]). The first
    /// of them that speaks for it wins: one of its own (a kit main's frame set
    /// to it), or a mode of the document collection it maps from — through the
    /// mapping's hand-set entry, else its mode of that name, else its first — or
    /// another kit's mode it has one of the same name as (that kit's variable
    /// having aliased this kit's). With none, that collection's default maps
    /// the same way.
    pub fn kit_mode_at(&self, kit: &str, collection: &str, set: &[ModeId]) -> Option<ModeId> {
        let k = self.kits.get(kit)?;
        let own = || k.modes_in(collection);
        let onto = self.kit_onto(collection);
        let mapped = |m: ModeId| {
            if let Some(to) = k.map.get(&m)
                && own().any(|x| x.id == *to)
            {
                return Some(*to);
            }
            let name = self.mode(m).map(|dm| dm.name.as_str())?;
            Some(own().find(|x| x.name == name).or_else(|| own().next())?.id)
        };
        for &m in set {
            if own().any(|x| x.id == m) {
                return Some(m);
            }
            if onto.is_some_and(|c| c.has(m)) {
                return mapped(m);
            }
            if let Some((_, other)) = self.kit_mode_of(m)
                && let Some(named) = own().find(|x| x.name == other.name)
            {
                return Some(named.id);
            }
        }
        match onto.and_then(Collection::default_mode) {
            Some(d) => mapped(d),
            None => own().next().map(|x| x.id),
        }
    }

    /// The column `v` reads under `set` — the mode of its collection in force,
    /// else that collection's default, for one of the document's own; the mapped
    /// column for a kit's.
    fn column_at(&self, v: &Variable, set: &[ModeId]) -> Option<ModeId> {
        match v.kit() {
            None => {
                let c = self.collection_of_mode(*v.cells.keys().next()?)?;
                set.iter()
                    .copied()
                    .find(|m| c.has(*m))
                    .or_else(|| c.default_mode())
            }
            Some(kit) => self.kit_mode_at(kit, self.kit_collection_of(v)?, set),
        }
    }

    /// `var`'s value in `mode`, its aliases followed: [`Self::resolve_at`] with
    /// that one mode in force, every other collection reading its default.
    ///
    /// `None` only for a table [`check()`] refuses — a variable or a mode that is
    /// not there, a missing cell, or an alias loop — so every caller holding a
    /// committed document can treat it as unreachable.
    pub fn resolve(&self, var: VarId, mode: ModeId) -> Option<Value> {
        self.resolve_at(var, &[mode])
    }

    /// [`Self::resolve`] with `None` for every collection's default — what a
    /// kit's variable reads in a document with no modes of its own.
    pub fn resolve_opt(&self, var: VarId, mode: Option<ModeId>) -> Option<Value> {
        self.resolve_at(var, mode.as_slice())
    }

    /// `var`'s value under `set`, the modes in force nearest first, its aliases
    /// followed — **each step reading its own collection's column**: an alias to
    /// another collection's variable reads the mode in force for that one. The
    /// walk is bounded by the variable count: a loop is refused at the commit,
    /// and a read that met one anyway must end.
    ///
    /// **A kit's variable reads the mode its walk was started in**: a walk from
    /// one of the document's own reads kits through the document's modes alone;
    /// a walk from a kit's reads every kit step in the one mode that chose its
    /// first column — that kit's own, or the document's it maps from — so a kit
    /// mode set on a frame reaches another kit only along an alias, by name.
    pub fn resolve_at(&self, var: VarId, set: &[ModeId]) -> Option<Value> {
        let from_local = self.vars.get(&var)?.kit().is_none();
        let mut kit_set: Option<Vec<ModeId>> = None;
        let mut at = var;
        // Whether an odd number of opposites has been passed on the way.
        let mut not = false;
        let out = |v: Value, not: bool| match v {
            Value::Boolean(b) if not => Some(Value::Boolean(!b)),
            v => Some(v),
        };
        for _ in 0..=self.vars.len() {
            let v = self.vars.get(&at)?;
            // A play value beats every mode, at each step of an alias too.
            if let Some(played) = self.played.get(&at) {
                return out(played.clone(), not);
            }
            let col = match v.kit() {
                None => self.column_at(v, set)?,
                Some(kit) => {
                    let kc = self.kit_collection_of(v)?;
                    let ks = kit_set.get_or_insert_with(|| match from_local {
                        true => set
                            .iter()
                            .copied()
                            .filter(|m| self.mode(*m).is_some())
                            .collect(),
                        false => {
                            let own = |m: ModeId| {
                                self.kits
                                    .get(kit)
                                    .is_some_and(|k| k.modes_in(kc).any(|x| x.id == m))
                            };
                            let onto = self.kit_onto(kc);
                            set.iter()
                                .copied()
                                .find(|m| own(*m) || onto.is_some_and(|c| c.has(*m)))
                                .into_iter()
                                .collect()
                        }
                    });
                    self.kit_mode_at(kit, kc, ks)?
                }
            };
            match v.cells.get(&col)? {
                Cell::Color(c) => return Some(Value::Color(*c)),
                Cell::Number(n) => return Some(Value::Number(*n)),
                Cell::Boolean(b) => return out(Value::Boolean(*b), not),
                Cell::String(s) => return Some(Value::String(s.clone())),
                Cell::Alias(next) => at = *next,
                Cell::Not(next) => {
                    not = !not;
                    at = *next;
                }
            }
        }
        None
    }

    /// Every value `var` can take — each of its cells' values, and through each
    /// alias every value its target can take — each once. What a bound family
    /// asks the font service to load (§15 D1069): a frame set to another mode
    /// draws another family, and it must be there before it is switched to.
    pub fn every_value(&self, var: VarId) -> Vec<Value> {
        let mut out: Vec<Value> = Vec::new();
        let mut seen = vec![var];
        let mut stack = vec![var];
        while let Some(at) = stack.pop() {
            let Some(v) = self.vars.get(&at) else {
                continue;
            };
            if let Some(played) = self.played.get(&at).filter(|p| !out.contains(p)) {
                out.push(played.clone());
            }
            for cell in v.cells.values() {
                let value = match cell {
                    Cell::Color(c) => Value::Color(*c),
                    Cell::Number(n) => Value::Number(*n),
                    Cell::Boolean(b) => Value::Boolean(*b),
                    Cell::String(s) => Value::String(s.clone()),
                    Cell::Alias(next) => {
                        if !seen.contains(next) {
                            seen.push(*next);
                            stack.push(*next);
                        }
                        continue;
                    }
                    // An opposite can take either value; which, its target says.
                    Cell::Not(_) => {
                        for b in [true, false] {
                            if !out.contains(&Value::Boolean(b)) {
                                out.push(Value::Boolean(b));
                            }
                        }
                        continue;
                    }
                };
                if !out.contains(&value) {
                    out.push(value);
                }
            }
        }
        out
    }

    /// This table with `var`'s cell in `mode` set to `cell` — what a previewed
    /// `SetVariableCell` resolves against (§15 D1056), the document's own table
    /// left as committed. `None` when the variable or the mode is not here. A
    /// loop the cell would close resolves to nothing, as [`Self::resolve`]'s walk
    /// is bounded; the commit refuses it.
    pub fn with_cell(&self, var: VarId, mode: ModeId, cell: Cell) -> Option<Variables> {
        if !self.has_mode(mode) {
            return None;
        }
        let mut t = self.clone();
        t.vars.get_mut(&var)?.cells.insert(mode, cell);
        Some(t)
    }

    /// This table with `frame` read as `width` wide wherever it picks a mode by
    /// width — what a resize preview resolves its contents against, so the
    /// mode changes under the drag as the edge crosses a breakpoint.
    pub fn with_width(&self, frame: NodeId, width: f64) -> Variables {
        Variables {
            previewed_width: Some((frame, width)),
            ..self.clone()
        }
    }

    /// The play values a player has set ([`Self::set_played`]).
    pub fn played(&self) -> &BTreeMap<VarId, Value> {
        &self.played
    }

    /// Set the play values: each beats every mode wherever its variable is read,
    /// a kit's variable and an alias's step included. A player's copy only — the
    /// table is never saved, and no operation writes or undoes it. A value for a
    /// variable not here, or of another kind, is left out.
    pub fn set_played(&mut self, values: BTreeMap<VarId, Value>) {
        // A number that is not finite fits nothing.
        let fits = |var: &VarId, value: &Value| {
            !matches!(value, Value::Number(n) if !n.is_finite())
                && self.kind_of(*var) == Some(value.kind())
        };
        let kept = values.into_iter().filter(|(k, v)| fits(k, v)).collect();
        self.played = kept;
    }

    /// The kind `var` resolves to.
    pub fn kind_of(&self, var: VarId) -> Option<VarKind> {
        self.vars.get(&var).map(|v| v.kind)
    }

    /// Whether `var`'s cell in `mode` aliasing `target` would make a loop — the
    /// browser's dimmed rows (D1038 G). True when `target` is `var` or reaches it
    /// under some choice of modes with `mode` among them.
    ///
    /// **Exact across collections**: a step into a collection no step has read
    /// yet tries each of its modes, and a later step into it reads the one
    /// chosen, since a layer reads one mode per collection. Reading every column
    /// of every other collection instead would refuse chains no layer can walk.
    pub fn would_loop(&self, var: VarId, mode: ModeId, target: VarId) -> bool {
        let mut set = vec![mode];
        self.reaches(target, var, &mut set, 0)
    }

    fn reaches(&self, at: VarId, goal: VarId, set: &mut Vec<ModeId>, depth: usize) -> bool {
        if at == goal || depth > self.vars.len() {
            return true;
        }
        let Some(v) = self.vars.get(&at) else {
            return false;
        };
        let columns = self.columns(v);
        let next = |m: &ModeId| v.cells.get(m).and_then(Cell::target);
        // A kit's variable is a collection of its own here: whichever document
        // mode is in force maps it onto one of its columns.
        if let Some(m) = columns.iter().find(|m| set.contains(m)) {
            return next(m).is_some_and(|n| self.reaches(n, goal, set, depth + 1));
        }
        columns.iter().any(|m| {
            let Some(n) = next(m) else { return false };
            set.push(*m);
            let hit = self.reaches(n, goal, set, depth + 1);
            set.pop();
            hit
        })
    }

    /// Every id in the table, for `reserve_existing_ids`.
    pub(crate) fn ids(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.collections
            .iter()
            .filter(|c| !c.id.is_first())
            .map(|c| c.id.0)
            .chain(self.modes().map(|m| m.id.0))
            .chain(self.vars.keys().map(|v| v.0))
            .chain(
                self.kits
                    .values()
                    .flat_map(|k| k.modes.iter().map(|m| m.id.0)),
            )
    }
}

/// The modes `owner` holds, in its order.
pub fn owner_modes(t: &Variables, owner: ModeOwner<'_>) -> Vec<ModeId> {
    match owner {
        ModeOwner::Collection(c) => t
            .collection(c)
            .map(|c| c.modes.iter().map(|m| m.id).collect())
            .unwrap_or_default(),
        ModeOwner::Kit(kit, collection) => t
            .kits
            .get(kit)
            .map(|k| k.modes_in(collection).map(|m| m.id).collect())
            .unwrap_or_default(),
    }
}

/// A collection play can switch: one with two modes or more.
#[derive(Clone, Debug, PartialEq)]
pub struct Switchable<'a> {
    pub owner: ModeOwner<'a>,
    /// The collection's name; for a kit's only collection, which has none, the
    /// kit's.
    pub name: String,
    /// Its modes in order, by id and name.
    pub modes: Vec<(ModeId, &'a str)>,
}

impl Variables {
    /// The collections *Set mode*, a flow's starting modes and the player's
    /// state card offer: the document's in order, then each kit's, kit by kit.
    pub fn switchable(&self) -> Vec<Switchable<'_>> {
        let own = self.collections.iter().map(|c| Switchable {
            owner: ModeOwner::Collection(c.id),
            name: c.name.clone(),
            modes: c.modes.iter().map(|m| (m.id, m.name.as_str())).collect(),
        });
        let kits = self.kits.iter().flat_map(|(kit, km)| {
            km.collections().into_iter().map(move |c| Switchable {
                owner: ModeOwner::Kit(kit, c),
                name: match c.is_empty() {
                    true => km.name.clone().unwrap_or_else(|| kit.clone()),
                    false => c.to_owned(),
                },
                modes: km.modes_in(c).map(|m| (m.id, m.name.as_str())).collect(),
            })
        });
        own.chain(kits).filter(|s| s.modes.len() > 1).collect()
    }
}

impl ModeOwner<'_> {
    /// The kit it belongs to, `None` for one of the document's collections.
    pub fn kit(&self) -> Option<&str> {
        match self {
            ModeOwner::Collection(_) => None,
            ModeOwner::Kit(k, _) => Some(k),
        }
    }
}

/// What owns a mode: one of the document's collections, or a kit's collection
/// by kit id and collection name.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeOwner<'a> {
    Collection(CollectionId),
    Kit(&'a str, &'a str),
}

impl Variables {
    /// What owns `mode`, `None` for a mode the table does not hold.
    pub fn owner_of(&self, mode: ModeId) -> Option<ModeOwner<'_>> {
        if let Some(c) = self.collection_of_mode(mode) {
            return Some(ModeOwner::Collection(c.id));
        }
        self.kit_mode_of(mode)
            .map(|(k, m)| ModeOwner::Kit(k, m.collection.as_str()))
    }
}

/// Whether modes `a` and `b` are of one collection — of the document's or a
/// kit's — so a frame can set only one of them.
pub fn same_collection(t: &Variables, a: ModeId, b: ModeId) -> bool {
    a == b || t.owner_of(a).is_some_and(|o| t.owner_of(b) == Some(o))
}

/// `set` — a frame's modes — with its mode of `owner` replaced by `mode`, or
/// taken out for `None`; in id order, as [`crate::Node::modes`] keeps them.
/// What one pick in a frame's mode row writes, with every other collection's
/// mode kept.
pub fn with_mode(
    t: &Variables,
    set: &[ModeId],
    owner: ModeOwner<'_>,
    mode: Option<ModeId>,
) -> Vec<ModeId> {
    let mut out: Vec<ModeId> = set
        .iter()
        .copied()
        .filter(|m| t.owner_of(*m) != Some(owner))
        .chain(mode)
        .collect();
    out.sort();
    out
}

/// What a fill or a stroke paints with: a brush of its own, or a **colour
/// variable** times the fill's `%` (§5.3f, §15 D1039) — D1037's
/// `Literal(T) | Bound(VarId)` for the one bindable field build step 1 has whose
/// binding carries something beside the variable.
///
/// **The `%` rides in the binding.** A colour variable carries its own alpha and
/// the fill's `%` *"stays a separate field, not bindable, and what draws is the
/// variable's colour times that `%`"* (D1038). A literal solid's `%` is its
/// colour's alpha — there is no separate field to stay — so a bound one keeps its
/// `%` here, written from the literal's alpha when it binds (`paint::alpha_of`'s
/// door) and back into the colour when it detaches.
///
/// **No `Deref`, on purpose**: a reader has to say which it wants. Drawing asks
/// [`crate::Document::resolve_brush`], against the mode in force at the node; an
/// editor asks [`BrushSource::literal`] or [`BrushSource::var`]. A reader that
/// took the literal and drew it would draw a bound fill as nothing, in silence —
/// the failure D1037 names, and the type is what makes the compiler list them.
///
/// Saved as the brush itself when literal, so a file with no bindings is the
/// bytes it was, and as `{"var": "<id>", "alpha": …}` when bound, `alpha` left out
/// at 1.
///
/// ⚠️ **Unboxed, and `large_enum_variant` allowed for it**: the literal is the
/// arm nearly every fill takes, and a box would put a heap allocation on each of
/// them to shrink the rare bound one — the opposite of the trade the lint is
/// written for.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug, PartialEq)]
pub enum BrushSource {
    Literal(crate::Brush),
    Bound { var: VarId, alpha: f32 },
}

impl BrushSource {
    /// The brush of its own, `None` when bound.
    pub fn literal(&self) -> Option<&crate::Brush> {
        match self {
            BrushSource::Literal(b) => Some(b),
            BrushSource::Bound { .. } => None,
        }
    }
    /// [`Self::literal`], to edit in place — the crop mode's picture, a relink.
    pub fn literal_mut(&mut self) -> Option<&mut crate::Brush> {
        match self {
            BrushSource::Literal(b) => Some(b),
            BrushSource::Bound { .. } => None,
        }
    }
    /// The variable this paint is bound to.
    pub fn var(&self) -> Option<VarId> {
        match self {
            BrushSource::Literal(_) => None,
            BrushSource::Bound { var, .. } => Some(*var),
        }
    }
    pub fn is_bound(&self) -> bool {
        matches!(self, BrushSource::Bound { .. })
    }
    /// The brush **of a paint already resolved** — one
    /// [`crate::Document::resolved_paint`] returned, whose brushes are all
    /// literal. A bound one answers transparent, which is what a reader that
    /// skipped the resolve draws: in silence, D1037's failure, so call this only
    /// below a resolve.
    pub fn drawn(&self) -> &crate::Brush {
        static NONE: crate::Brush = crate::Brush::Solid(Color::TRANSPARENT);
        self.literal().unwrap_or(&NONE)
    }
    /// A literal mesh made drawable ([`crate::mesh::MeshGradient::repaired`]),
    /// for the loader; every other brush is left as it is.
    pub fn repair_mesh(&mut self) {
        if let Some(crate::Brush::Mesh(m)) = self.literal_mut() {
            *m = m.repaired();
        }
    }
    /// A literal gradient made drawable ([`crate::Brush::repaired_gradient`]),
    /// for the loader; every other brush is left as it is.
    pub fn repair_gradient(&mut self) {
        if let Some(b) = self.literal_mut() {
            *b = b.repaired_gradient();
        }
    }
    /// Whether every backend draws it alike ([`crate::Brush::is_drawable`]); a
    /// bound brush is its variable's, checked at its own door.
    pub fn is_drawable(&self) -> bool {
        match self {
            BrushSource::Literal(b) => b.is_drawable(),
            BrushSource::Bound { .. } => true,
        }
    }
    /// Whether every number in it is finite (invariant 8, §15 D451).
    pub fn is_finite(&self) -> bool {
        match self {
            BrushSource::Literal(b) => b.is_finite(),
            BrushSource::Bound { alpha, .. } => alpha.is_finite(),
        }
    }
}

impl From<crate::Brush> for BrushSource {
    fn from(b: crate::Brush) -> Self {
        BrushSource::Literal(b)
    }
}

impl From<Color> for BrushSource {
    fn from(c: Color) -> Self {
        BrushSource::Literal(crate::Brush::Solid(c))
    }
}

fn alpha_is_one(a: &f32) -> bool {
    *a == 1.0
}

fn one() -> f32 {
    1.0
}

/// `BrushSource::Bound`'s saved form.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BoundRepr {
    var: VarId,
    #[serde(default = "one", skip_serializing_if = "alpha_is_one")]
    alpha: f32,
}

impl Serialize for BrushSource {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            BrushSource::Literal(b) => b.serialize(s),
            BrushSource::Bound { var, alpha } => BoundRepr {
                var: *var,
                alpha: *alpha,
            }
            .serialize(s),
        }
    }
}

impl<'de> Deserialize<'de> for BrushSource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // `Bound` first: `{"var": …}` is no brush. Untagged, a malformed brush's own
        // error is lost; the verbs read it again alone to give it (`brush_miss`).
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum Repr {
            Bound(BoundRepr),
            Literal(Box<crate::Brush>),
        }
        Ok(match Repr::deserialize(d)? {
            Repr::Bound(b) => BrushSource::Bound {
                var: b.var,
                alpha: b.alpha,
            },
            Repr::Literal(b) => BrushSource::Literal(*b),
        })
    }
}

/// The mode width query `q` picks at `width`: of its modes `t` still holds, the
/// one whose minimum is the largest `width` reaches, the later mode of a tie,
/// as the later of two `@container` blocks wins in the export; the narrowest
/// when `width` reaches none. `None` when `t` holds none of them.
pub fn query_mode(t: &Variables, q: &Breakpoints, width: f64) -> Option<ModeId> {
    let order = |m: &ModeId| {
        t.owner_of(*m)
            .and_then(|o| owner_modes(t, o).iter().position(|x| x == m))
            .unwrap_or(usize::MAX)
    };
    let mut held: Vec<(ModeId, f64, usize)> = q
        .iter()
        .filter(|(m, _)| t.has_mode(**m))
        .map(|(m, w)| (*m, *w, order(m)))
        .collect();
    let rank = |a: &(ModeId, f64, usize), b: &(ModeId, f64, usize)| {
        a.1.total_cmp(&b.1).then(a.2.cmp(&b.2))
    };
    held.sort_by(rank);
    let first = held.first().map(|(m, _, _)| *m);
    held.iter()
        .filter(|(_, w, _)| width >= *w)
        .max_by(|a, b| rank(a, b))
        .map(|(m, _, _)| *m)
        .or(first)
}

/// The variables `n` binds in fields of family `f`.
pub fn bound_in(n: &crate::Node, f: Field) -> impl Iterator<Item = VarId> + '_ {
    crate::binding::bindings(n)
        .filter(move |(p, _)| p.family() == f)
        .map(|(_, v)| v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seq: u64) -> NodeId {
        NodeId { actor: 7, seq }
    }

    fn table() -> (Variables, ModeId, ModeId, VarId, VarId) {
        let (light, dark) = (ModeId(id(1)), ModeId(id(2)));
        let (brand, accent) = (VarId(id(3)), VarId(id(4)));
        let mut t = Variables {
            collections: vec![Collection {
                id: CollectionId::FIRST,
                name: FIRST_COLLECTION_NAME.into(),
                modes: vec![
                    Mode {
                        id: light,
                        name: "Light".into(),
                    },
                    Mode {
                        id: dark,
                        name: "Dark".into(),
                    },
                ],
                breakpoints: None,
            }],
            vars: BTreeMap::new(),
            kits: Default::default(),
            previewed_width: None,
            played: Default::default(),
        };
        t.vars.insert(
            brand,
            Variable {
                id: brand,
                name: "brand/500".into(),
                kind: VarKind::Color,
                cells: [
                    (light, Cell::Color(Color::WHITE)),
                    (dark, Cell::Color(Color::BLACK)),
                ]
                .into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        );
        t.vars.insert(
            accent,
            Variable {
                id: accent,
                name: "accent".into(),
                kind: VarKind::Color,
                cells: [
                    (light, Cell::Alias(brand)),
                    (dark, Cell::Color(Color::WHITE)),
                ]
                .into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        );
        (t, light, dark, brand, accent)
    }

    /// An alias reads its target **in the same mode**, and only in the modes it
    /// aliases in.
    #[test]
    fn an_alias_resolves_in_its_own_mode() {
        let (t, light, dark, _, accent) = table();
        assert_eq!(t.resolve(accent, light), Some(Value::Color(Color::WHITE)));
        assert_eq!(t.resolve(accent, dark), Some(Value::Color(Color::WHITE)));
        check_table(&t).unwrap();
    }

    /// A loop is refused, and a read that meets one anyway ends.
    #[test]
    fn an_alias_loop_is_refused_and_a_read_of_one_ends() {
        let (mut t, light, _, brand, accent) = table();
        t.vars
            .get_mut(&brand)
            .unwrap()
            .cells
            .insert(light, Cell::Alias(accent));
        assert!(t.would_loop(brand, light, accent));
        assert_eq!(t.resolve(brand, light), None);
        assert!(matches!(check_table(&t), Err(VarRule::AliasLoop(_))));
    }

    #[test]
    fn a_missing_column_and_a_wrong_kind_are_refused() {
        let (mut t, _, dark, brand, _) = table();
        t.vars.get_mut(&brand).unwrap().cells.remove(&dark);
        assert_eq!(check_table(&t), Err(VarRule::MissingCell(brand, dark)));
        t.vars
            .get_mut(&brand)
            .unwrap()
            .cells
            .insert(dark, Cell::Number(4.0));
        assert_eq!(check_table(&t), Err(VarRule::WrongKind(brand)));
    }

    /// A cell in a mode the variable has no column for is refused.
    ///
    /// flip: `check_table`'s `StrayCell` arm removed → the table is accepted.
    #[test]
    fn a_stray_cell_is_refused() {
        let (mut t, ..) = table();
        let gone = ModeId(id(9));
        let brand = VarId(id(3));
        t.vars
            .get_mut(&brand)
            .unwrap()
            .cells
            .insert(gone, Cell::Color(Color::WHITE));
        assert_eq!(check_table(&t), Err(VarRule::StrayCell(brand, gone)));
    }

    /// A table a hand-edited file can carry and no operation writes: two
    /// collections of one name, a kit mapping onto a mode it lacks, and a
    /// scoped boolean are each refused.
    /// flip: any of `DuplicateCollectionName`, `BadKitModes` or `BooleanScope`
    /// removed from `check_table` → its table is accepted.
    #[test]
    fn what_only_a_file_can_carry_is_refused() {
        let (t, light, ..) = table();
        let mut twin = t.clone();
        twin.collections.push(Collection {
            id: CollectionId(id(7)),
            name: FIRST_COLLECTION_NAME.into(),
            modes: vec![Mode {
                id: ModeId(id(8)),
                name: "Compact".into(),
            }],
            breakpoints: None,
        });
        assert_eq!(
            check_table(&twin),
            Err(VarRule::DuplicateCollectionName(
                FIRST_COLLECTION_NAME.into()
            ))
        );
        let kit = "5eed0000000000000000000000000011".to_string();
        let mut mapped = t.clone();
        mapped.kits.insert(
            kit.clone(),
            KitModes {
                name: None,
                modes: Vec::new(),
                map: [(light, ModeId(id(9)))].into(),
            },
        );
        assert_eq!(check_table(&mapped), Err(VarRule::BadKitModes(kit)));
        let mut scoped = t.clone();
        let flag = VarId(id(10));
        scoped.vars.insert(
            flag,
            Variable {
                id: flag,
                name: "flag".into(),
                kind: VarKind::Boolean,
                cells: [
                    (light, Cell::Boolean(true)),
                    (ModeId(id(2)), Cell::Boolean(false)),
                ]
                .into(),
                scope: Some(Scope::default()),
                origin: None,
                forked: None,
                description: String::new(),
            },
        );
        assert_eq!(check_table(&scoped), Err(VarRule::BooleanScope(flag)));
    }

    /// **Names are unique within the document's own and within each kit's**,
    /// never across them (§15 D1064): two of the document's own named alike are
    /// refused, a kit's `accent` beside the document's is not, and two of one
    /// kit's named alike are.
    ///
    /// flips: `DuplicateName` disabled → fails *"two of the document's own"*;
    /// the key's kit dropped → fails *"a kit's namesake is its own"*.
    #[test]
    fn names_are_unique_per_namespace() {
        let (mut t, light, dark, _, accent) = table();
        let mut twin = t.vars[&accent].clone();
        twin.id = VarId(id(5));
        twin.cells = [
            (light, Cell::Color(Color::WHITE)),
            (dark, Cell::Color(Color::WHITE)),
        ]
        .into();
        t.vars.insert(twin.id, twin.clone());
        assert_eq!(
            check_table(&t),
            Err(VarRule::DuplicateName("accent".into())),
            "two of the document's own"
        );
        let kit = "5eed0000000000000000000000000011".to_string();
        let day = ModeId(id(6));
        t.kits.insert(
            kit.clone(),
            KitModes {
                name: None,
                modes: vec![KitMode {
                    id: day,
                    name: "Day".into(),
                    from: day,
                    collection: String::new(),
                }],
                map: Default::default(),
            },
        );
        let of_kit = |v: &mut Variable, var: u64| {
            v.id = VarId(id(var));
            v.cells = [(day, Cell::Color(Color::WHITE))].into();
            v.origin = Some(VarOrigin {
                kit: kit.clone(),
                var: v.id,
                version: 1,
            });
        };
        let mut kits = twin.clone();
        of_kit(&mut kits, 5);
        t.vars.insert(kits.id, kits.clone());
        assert_eq!(check_table(&t), Ok(()), "a kit's namesake is its own");
        let mut second = kits;
        of_kit(&mut second, 8);
        t.vars.insert(second.id, second);
        assert_eq!(
            check_table(&t),
            Err(VarRule::DuplicateName("accent".into())),
            "two of one kit's"
        );
    }

    /// A literal saves as the brush alone — a file with no bindings is the bytes
    /// it was — and a binding as `{"var": …}`, its `%` left out at 1; all read back.
    #[test]
    fn a_brush_source_saves_as_its_brush_or_as_a_var() {
        let lit: BrushSource = Color::WHITE.into();
        let as_brush = serde_json::to_string(&crate::Brush::Solid(Color::WHITE)).unwrap();
        assert_eq!(serde_json::to_string(&lit).unwrap(), as_brush);
        assert_eq!(serde_json::from_str::<BrushSource>(&as_brush).unwrap(), lit);
        for (alpha, want) in [
            (1.0, r#"{"var":"7:3"}"#),
            (0.5, r#"{"var":"7:3","alpha":0.5}"#),
        ] {
            let bound = BrushSource::Bound {
                var: VarId(id(3)),
                alpha,
            };
            let s = serde_json::to_string(&bound).unwrap();
            assert_eq!(s, want);
            assert_eq!(serde_json::from_str::<BrushSource>(&s).unwrap(), bound);
        }
    }

    /// A bound font size draws within the fields' range, and `NaN` at its floor.
    /// flip: `set_text_slot_number`'s size arm without the ceiling → fails at
    /// "the ceiling".
    #[test]
    fn a_bound_font_size_draws_within_the_fields_range() {
        use crate::typography::{MAX_FONT_SIZE, MIN_FONT_SIZE, ParagraphStyle, TextStyle};
        let drawn = |x: f64| {
            let (mut s, mut p) = (TextStyle::default(), ParagraphStyle::default());
            set_text_slot_number(TEXT_SIZE, &mut s, &mut p, x);
            s.font_size
        };
        assert_eq!(drawn(24.0), 24.0, "control: a size in range");
        assert_eq!(drawn(1e9), MAX_FONT_SIZE, "the ceiling");
        assert_eq!(drawn(0.5), MIN_FONT_SIZE, "the floor");
        assert_eq!(drawn(f64::NAN), MIN_FONT_SIZE, "NaN");
    }
}
