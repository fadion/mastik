//! The language's built-in names, one table: completion, the check, hover,
//! the highlighter and the `.d.luau` definitions all read it, and
//! `run::resolve` binds each of them.

/// One built-in name.
pub(crate) struct Name {
    pub(crate) name: &'static str,
    /// What completion and hover say of it.
    pub(crate) doc: &'static str,
    /// Its Luau type, for hover and the definitions; `None` where it has none
    /// worth showing.
    pub(crate) ty: Option<&'static str>,
    /// Whether it holds layers, so the check reads a property on it against
    /// the page's layers.
    pub(crate) holds_layers: bool,
}

const fn name(
    name: &'static str,
    doc: &'static str,
    ty: Option<&'static str>,
    holds_layers: bool,
) -> Name {
    Name {
        name,
        doc,
        ty,
        holds_layers,
    }
}

pub(crate) const NAMES: &[Name] = &[
    name(
        "sel",
        "The selection, always a collection",
        Some("Layers"),
        true,
    ),
    name(
        "selection",
        "The selection, always a collection",
        Some("Layers"),
        true,
    ),
    name(
        "parent",
        "The selection's shared parent",
        Some("Layers?"),
        true,
    ),
    name(
        "prev",
        "The sibling below the one selected layer",
        Some("Layers?"),
        true,
    ),
    name(
        "next",
        "The sibling above the one selected layer",
        Some("Layers?"),
        true,
    ),
    name(
        "children",
        "The layers inside the selection",
        Some("Layers"),
        true,
    ),
    name(
        "param",
        "The script's inputs, by name",
        Some("{ [string]: any }"),
        false,
    ),
    name(
        "tables",
        "The document's tables by name: `tables.People[3].Name`, `:add`, `:set`, `:remove`",
        Some("{ [string]: any }"),
        false,
    ),
    name(
        "play",
        "In a script a playing prototype runs: `play.vars.Count` reads and writes a play value, `play.row.Name` the row it fired in, `play.go(\"Frame\")` shows a frame",
        Some(crate::defs::PLAY_TYPE),
        false,
    ),
    name("percent", "`percent(50)` is the size `50%`", None, false),
    name(
        "random",
        "`random(seed)`: a generator drawing the same numbers for the same seed",
        Some("(seed: number | string) -> Random"),
        false,
    ),
    name("print", "Show values in the output", None, false),
];

/// The built-in name `word`, if it is one.
pub(crate) fn find(word: &str) -> Option<&'static Name> {
    NAMES.iter().find(|n| n.name == word)
}

/// Every name a script has besides the write tools and the page's layers, each
/// with what hover says of it, then the permitted standard library: what an
/// agent asks for before guessing names one refusal at a time.
pub fn script_names() -> Vec<(&'static str, &'static str)> {
    NAMES
        .iter()
        .map(|n| (n.name, n.doc))
        .chain(
            crate::run::STDLIB
                .iter()
                .map(|s| (*s, "Luau's own, sandboxed")),
        )
        .collect()
}
