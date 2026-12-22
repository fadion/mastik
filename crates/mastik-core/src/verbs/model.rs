//! How an argument is checked and read as its model type: the short forms
//! loosened, the slips an agent makes put right, and a refusal that names the
//! path and the form to write.

use super::*;

/// Parameter `p`'s value `v` with its short forms expanded, as it is read; a tree's
/// `like`s left out, since only the verb can see the layers they name. A design
/// tokens file is read as written: its `$value`s are its own grammar.
pub(super) fn loosened<'v>(p: &Param, v: &'v Value) -> std::borrow::Cow<'v, Value> {
    match p.kind {
        ParamKind::Model("DtcgFile") => std::borrow::Cow::Borrowed(v),
        ParamKind::Model(model) => {
            let mut v = v.clone();
            // Some clients send a parameter with no schema type as JSON text.
            // Parsed first, so a tree's `like`s sent as text are found below.
            if let Value::String(s) = &v
                && model != "PropValue"
                && let Ok(parsed) = serde_json::from_str::<Value>(s.trim())
                && (parsed.is_object() || parsed.is_array() || parsed.is_string())
            {
                v = parsed;
            }
            if model == "Tree" {
                fn unlike(v: &mut Value) {
                    if let Value::Object(map) = v {
                        map.remove("like");
                        if let Some(Value::Array(children)) = map.get_mut("children") {
                            children.iter_mut().for_each(unlike);
                        }
                    }
                }
                unlike(&mut v);
            }
            if as_written(model) {
                return std::borrow::Cow::Owned(v);
            }
            // A short form written wrong is left as written, for the check to
            // refuse with its reason.
            let written = v.clone();
            if loosen_model(model, model_key(model, p.name), &mut v).is_err() {
                return std::borrow::Cow::Owned(written);
            }
            // What `settle` puts right reaches the verb, not only the check.
            if let Ok(settled) = settled_model(model, &v) {
                v = settled;
            }
            std::borrow::Cow::Owned(v)
        }
        _ => std::borrow::Cow::Borrowed(v),
    }
}

/// `value` checked against the parameters of the tool called `name`: an object
/// holding every required one, no other, each of its kind. MCP's own tools, which
/// are not verbs, are checked by it too.
pub fn check_args<'a>(
    name: &'static str,
    params: &[Param],
    value: &'a Value,
) -> Result<&'a Map<String, Value>, VerbError> {
    let map = match value {
        Value::Object(map) => map,
        Value::Null if params.iter().all(|p| !p.required) => {
            static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
            EMPTY.get_or_init(Map::new)
        }
        _ => return Err(VerbError::NotAnObject(name)),
    };
    if let Some(extra) = map.keys().find(|k| !params.iter().any(|p| p.name == *k)) {
        let takes: Vec<String> = params.iter().map(|p| format!("`{}`", p.name)).collect();
        return Err(VerbError::Unexpected {
            verb: name,
            param: extra.clone(),
            takes: match takes.as_slice() {
                [] => "nothing".into(),
                _ => takes.join(", "),
            },
        });
    }
    for p in params {
        match map.get(p.name) {
            None | Some(Value::Null) if p.required => {
                return Err(VerbError::Missing {
                    verb: name,
                    param: p.name,
                });
            }
            None | Some(Value::Null) => {}
            Some(v) => check_kind(p.kind, &loosened(p, v)).map_err(|why| VerbError::Invalid {
                verb: name,
                param: p.name,
                why,
            })?,
        }
    }
    Ok(map)
}

/// A node id from its wire form.
pub(super) fn wire(v: &Value) -> Result<NodeId, String> {
    let s = v.as_str().ok_or("expected a node id")?;
    NodeId::from_wire(s).ok_or_else(|| format!("`{s}` is not a node id"))
}

/// Whether `v` is of `kind`, or why not.
fn check_kind(kind: ParamKind, v: &Value) -> Result<(), String> {
    match kind {
        ParamKind::Node => wire(v).map(|_| ()),
        ParamKind::Nodes => match v {
            Value::Array(list) if !list.is_empty() => {
                list.iter().try_for_each(|v| wire(v).map(|_| ()))
            }
            _ => Err("expected a non-empty list of node ids".into()),
        },
        ParamKind::Number => match v.as_f64() {
            Some(n) if n.is_finite() => Ok(()),
            _ => Err("expected a number".into()),
        },
        ParamKind::Index => v
            .as_u64()
            .map(|_| ())
            .ok_or_else(|| "expected a whole number".into()),
        ParamKind::Bool => v
            .as_bool()
            .map(|_| ())
            .ok_or_else(|| "expected true or false".into()),
        ParamKind::Text => v
            .as_str()
            .map(|_| ())
            .ok_or_else(|| "expected a string".into()),
        ParamKind::Choice(words) => match v.as_str() {
            Some(s) if words.contains(&s) => Ok(()),
            _ => Err(format!("expected one of {}", words.join(", "))),
        },
        ParamKind::Model(model) => check_model(model, v),
        ParamKind::Id(what) => wire(v)
            .map(|_| ())
            .map_err(|_| format!("expected a {what}'s id")),
    }
}

/// Whether `v`, in its own shape or the short forms, reads as the model type
/// `model` names (a [`ParamKind::Model`]'s name), or why not.
pub fn check_model(model: &str, v: &Value) -> Result<(), String> {
    settled_model(model, v).map(|_| ())
}

/// [`loose::loosen_strict`] for a value of the model type `model`, as the field
/// `key`. A chart's own `text` and `padding` are not a text style or a frame's
/// padding, the layer short forms of those names: only what is inside them loosens.
/// A chart style's value loosens as chart options, and every chart value takes
/// its colours as `"#rrggbb"`.
pub(super) fn loosen_model(model: &str, key: &str, v: &mut Value) -> Result<(), String> {
    match model {
        "ChartOptions" => *v = chart_hex(&dark_as_theme(v)),
        "ChartHighlight" | "[ChartReference]" => *v = chart_hex(v),
        "StyleValue" => {
            if let Some(map) = v.as_object_mut()
                && let Some(mut chart) = map.remove("chart")
            {
                loosen_model("ChartOptions", "options", &mut chart)?;
                map.insert("chart".into(), chart);
                return Ok(());
            }
        }
        // No short form reaches a track's property, and a path's `{"Path": …}`
        // would read as a path layer's kind.
        "TrackProperty" => return Ok(()),
        _ => {}
    }
    let own: Vec<(&str, Value)> = match (model, v.as_object_mut()) {
        ("ChartOptions", Some(map)) => ["text", "padding"]
            .into_iter()
            .filter_map(|k| map.remove(k).map(|v| (k, v)))
            .collect(),
        _ => Vec::new(),
    };
    loose::loosen_strict(key, v)?;
    for (k, mut field) in own {
        if let Value::Object(inner) = &mut field {
            for (name, value) in inner.iter_mut() {
                loose::loosen_strict(name, value)?;
            }
        }
        if let Some(map) = v.as_object_mut() {
            map.insert(k.to_owned(), field);
        }
    }
    Ok(())
}

/// `v` in the model's own shape: its short forms expanded and the slips
/// [`settle`] puts right put right, or why it does not read as the model.
fn settled_model(model: &str, v: &Value) -> Result<Value, String> {
    let mut loose = v.clone();
    if !as_written(model) {
        loosen_model(model, model_key(model, ""), &mut loose)?;
    }
    let v = &loose;
    macro_rules! reads {
        ($t:ty) => {
            settle::<$t>(model, v.clone())
        };
    }
    let checked = |r: Result<(), String>| r.map(|()| v.clone());
    match model {
        "Affine" => reads!(Affine),
        "BlockStyle" => reads!(BlockStyle),
        "CharSpans" => reads!(CharSpans),
        "Display" => reads!(Display),
        "GeometryPatch" => reads!(GeometryPatch),
        "Insets" => reads!(Insets),
        "LayoutItem" => reads!(LayoutItem),
        "NodeKind" => reads!(NodeKind),
        "ParagraphStyle" => reads!(ParagraphStyle),
        "Pivot" => reads!(Pivot),
        "TextStyle" => reads!(TextStyle),
        "[CharAttr]" => reads!(Vec<CharAttr>),
        "[ParaAttr]" => reads!(Vec<ParaAttr>),
        "Cell" => reads!(Cell),
        "StyleValue" => reads!(StyleInput),
        "BoundField" => reads!(build::BoundField),
        "Color" => reads!(peniko::Color),
        "[Hex]" => reads!(Vec<String>),
        "Scope" => reads!(Vec<String>),
        "Tree" => reads!(Tree),
        "[Effect]" => reads!(Vec<Effect>),
        "[ExportSpec]" => reads!(Vec<ExportSpec>),
        "[Fill]" => reads!(Vec<Fill>),
        "[Stroke]" => reads!(Vec<Stroke>),
        "[LayoutGrid]" => reads!(Vec<crate::container::grid::LayoutGrid>),
        "[Guide]" => reads!(Vec<GuideIn>),
        "Quad" => reads!([[f64; 2]; 4]),
        "RepeatLine" => reads!(crate::repeat::Line),
        "RepeatGrid" => reads!(crate::repeat::Grid),
        "ChartTable" => reads!(crate::chart::Table),
        // One name alone, as the schema's `string` beside `array` invites.
        "[Name]" => match v {
            Value::String(s) => Ok(Value::Array(vec![Value::String(s.clone())])),
            _ => reads!(Vec<String>),
        },
        // Checked with stand-in ids for snap points that leave them out; the verb
        // fills in its own.
        "LayerPlay" => {
            let mut p = v.clone();
            let mut n = 0;
            play_in(&mut p, &mut || {
                n += 1;
                crate::item::ItemId::positional(n)
            });
            points_in(&mut p)?;
            settle::<crate::prototype::LayerPlay>(model, p).map(|_| v.clone())
        }
        "PlayExport" => reads!(crate::prototype::PlayExport),
        // Patches over the owner's own, their nulls kept: the verb merges them.
        "Timeline" => motion::timeline_patch(v),
        "InstanceClock" => motion::clock_patch(v),
        "[Key]" => motion::keys_in(v),
        "TrackProperty" => motion::property_in(v),
        // A transition in part completed from a new page's, which is what the
        // verb reads too.
        "PagePlay" => {
            let mut p = v.clone();
            if let Some(t) = p.get_mut("transition") {
                let base = serde_json::to_value(crate::prototype::Transition::default())
                    .unwrap_or_default();
                *t = transition_in(Some(t.take()), &base);
            }
            settle::<crate::prototype::PagePlay>(model, p)
        }
        // Checked with stand-in ids, a new page's transition and a stand-in
        // instance for a *Change to* where the list leaves them out; the verb
        // fills in its own (`keyed_arg`), or refuses a *Change to* on a layer
        // with no instance of its own.
        "[Reaction]" | "[Flow]" => {
            let mut p = v.clone();
            let mut n = 0;
            let mut mint = || {
                n += 1;
                crate::item::ItemId::positional(n)
            };
            let read = match model {
                "[Flow]" => {
                    ids_in(&mut p, &mut mint);
                    keyed_items_in::<crate::prototype::Flow>(model, &mut p, "")
                        .and_then(|()| settle::<Vec<Keyed<crate::prototype::Flow>>>(model, p))
                }
                _ => {
                    let base = serde_json::to_value(crate::prototype::Transition::default())
                        .unwrap_or_default();
                    reactions_in(&mut p, &base, Some("0:1"), &mut mint)
                        .and_then(|()| settle::<Vec<Keyed<crate::prototype::Reaction>>>(model, p))
                }
            };
            read.map(|_| v.clone())
        }
        // Patches, whose nulls reset what they name (`patched`): read without
        // them, kept with them.
        "ChartMapping" => {
            checked(read_model::<crate::chart::Mapping>(&without_nulls(v)).map(|_| ()))
        }
        "ChartOptions" => {
            settle::<crate::chart::Options>(model, without_nulls(v)).map(|mut settled| {
                nulls_back(&mut settled, v);
                settled
            })
        }
        // Whole values, each replacing the chart's own.
        "ChartHighlight" => reads!(crate::chart::Highlight),
        "[ChartReference]" => reads!(Vec<crate::chart::Reference>),
        "TableRows" => checked(read_model::<Vec<Vec<tables::CellIn>>>(v).map(|_| ())),
        "[ColumnName]" => checked(read_model::<Vec<String>>(v).map(|_| ())),
        "[TableCell]" => checked(read_model::<Vec<tables::CellEdit>>(v).map(|_| ())),
        "[TableRow]" => checked(
            read_model::<Vec<std::collections::BTreeMap<String, tables::CellIn>>>(v).map(|_| ()),
        ),
        "[RowNumber]" => checked(read_model::<Vec<usize>>(v).map(|_| ())),
        "[Ms]" => checked(read_model::<Vec<u32>>(v).map(|_| ())),
        "TableColumns" => checked(read_model::<tables::ColumnEdits>(v).map(|_| ())),
        "ListRows" => checked(read_model::<crate::list::Rows>(v).map(|_| ())),
        "ListFill" => {
            checked(read_model::<std::collections::BTreeMap<String, String>>(v).map(|_| ()))
        }
        "ListFilter" => checked(read_model::<tables::FilterIn>(v).map(|_| ())),
        "ListSort" => checked(read_model::<Vec<tables::SortIn>>(v).map(|_| ())),
        other => checked(check_other(other, v)),
    }
}

/// Whether a model is read as written, no short form loosened: a design tokens
/// file's `$value`s are its own grammar, and a table's cells and column names are
/// the person's words, which a short form keyed by a field's name would rewrite.
pub(super) fn as_written(model: &str) -> bool {
    matches!(
        model,
        "DtcgFile"
            | "TableRows"
            | "[ColumnName]"
            | "[TableCell]"
            | "[TableRow]"
            | "[RowNumber]"
            | "[Ms]"
            | "TableColumns"
            | "ListRows"
            | "ListFill"
            | "ListFilter"
            | "ListSort"
    )
}

/// Whether `v` is the model `model` names that no serde type reads, or why not.
fn check_other(model: &str, v: &Value) -> Result<(), String> {
    match model {
        // A list of node ids that may be empty, where `Nodes` may not.
        "[Node]" => match v {
            Value::Array(list) => list.iter().try_for_each(|v| wire(v).map(|_| ())),
            _ => Err("expected a list of node ids".into()),
        },
        "PropValue" => match v {
            Value::Bool(_) | Value::String(_) => Ok(()),
            _ => Err("expected true, false or a string".into()),
        },
        // MCP's own tools: their handlers read the rest.
        "ChartColours"
            if v.as_object().is_some_and(|m| {
                m.values()
                    .all(|c| c.is_string() || c.is_null() || c.is_object())
            }) =>
        {
            Ok(())
        }
        "ChartSeries"
            if v.as_object()
                .is_some_and(|m| m.values().all(Value::is_object)) =>
        {
            Ok(())
        }
        "ChartSeries" => Err("expected an object of series styles by series name".into()),
        "ChartColours" => Err(
            "expected an object of colours by series or mark name, null for the palette's".into(),
        ),
        "KitModeMap" if v.is_object() => Ok(()),
        "KitModeMap" => Err("expected an object of mode ids".into()),
        "DtcgFile" if v.is_object() || v.is_string() => Ok(()),
        "DtcgFile" => Err("expected the tokens file, as text or as an object".into()),
        "Steps" if v.as_array().is_some_and(|s| s.iter().all(Value::is_object)) => Ok(()),
        "Steps" => Err("expected a list of steps, each an object".into()),
        "Version" if v.is_u64() || v.is_string() => Ok(()),
        "Version" => Err("expected a version's `at` or its name".into()),
        "Region"
            if v.as_array()
                .is_some_and(|r| r.len() == 4 && r.iter().all(Value::is_number)) =>
        {
            Ok(())
        }
        "Region" => Err("expected [x, y, w, h]".into()),
        "RowRange"
            if v.as_object().is_some_and(|m| {
                ["from", "count"]
                    .iter()
                    .all(|k| m.get(*k).and_then(Value::as_u64).is_some_and(|n| n >= 1))
            }) =>
        {
            Ok(())
        }
        "RowRange" => Err("expected {from, count}, each a whole number from 1".into()),
        "Props" | "Args" if v.is_object() => Ok(()),
        "Props" | "Args" => Err("expected an object".into()),
        _ => Err(format!("no model type is called `{model}`")),
    }
}

/// `v` read as a `T`, refused naming where it went wrong: the path of the value
/// serde refused, or of a field `T` has no place for, which serde alone would
/// drop without a word (`Flex { gap }` laid out with no gap).
pub(crate) fn read_model<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, String> {
    attempt(v).map_err(|miss| miss.said(v))
}

/// Where and why a value did not read as its model type.
struct Miss {
    steps: Vec<Option<Step>>,
    /// A field the type has no place for, rather than a value serde refused.
    unknown_field: bool,
    why: String,
}

impl Miss {
    /// The refusal as [`read_model`] words it, its path written against `v`.
    fn said(&self, v: &Value) -> String {
        let path = json_path(v, self.steps.clone());
        match (path.is_empty(), self.unknown_field) {
            (_, true) => format!("at `{path}`: no such field"),
            (true, false) => self.why.clone(),
            (false, false) => format!("at `{path}`: {}", self.why),
        }
    }
}

/// `v` read as a `T`, or where and why not.
fn attempt<T: serde::de::DeserializeOwned>(v: &Value) -> Result<T, Miss> {
    let mut unknown = Vec::new();
    let mut note = |path: serde_ignored::Path<'_>| unknown.push(ignored_steps(&path));
    let de = serde_ignored::Deserializer::new(v, &mut note);
    let t = serde_path_to_error::deserialize(de).map_err(|e| {
        let steps = e.path().iter().map(|s| {
            use serde_path_to_error::Segment;
            match s {
                Segment::Seq { index } => Some(Step::Index(*index)),
                Segment::Map { key } => Some(Step::Key(key.clone())),
                Segment::Enum { variant } => Some(Step::Key(variant.clone())),
                Segment::Unknown => None,
            }
        });
        let miss = Miss {
            steps: steps.collect(),
            unknown_field: false,
            why: e.into_inner().to_string(),
        };
        brush_miss(v, &miss).unwrap_or(miss)
    })?;
    match unknown.into_iter().next().or_else(|| unseen_field(v)) {
        None => Ok(t),
        Some(steps) => Err(Miss {
            steps,
            unknown_field: true,
            why: String::new(),
        }),
    }
}

/// A paint's `brush` refused as the untagged `BrushSource` refuses it, which names
/// neither the field nor the variant, read again as a brush alone for serde's own
/// path and reason: `None` where the miss is not that or the brush reads.
fn brush_miss(v: &Value, miss: &Miss) -> Option<Miss> {
    if !matches!(miss.steps.last(), Some(Some(Step::Key(k))) if k == "brush")
        || !miss.why.contains("untagged enum")
    {
        return None;
    }
    let mut at = v;
    for step in &miss.steps {
        at = match (step, at) {
            (Some(Step::Key(k)), Value::Object(map)) => map.get(k)?,
            (Some(Step::Index(i)), Value::Array(list)) => list.get(*i)?,
            _ => return None,
        };
    }
    if at.get("var").is_some() {
        return None;
    }
    let inner = attempt::<crate::Brush>(at).err()?;
    Some(Miss {
        steps: [miss.steps.clone(), inner.steps].concat(),
        ..inner
    })
}

/// A noise effect's kind's fields, its tag first: `mastik_core::Noise`'s, which
/// serde reads through a wire type that hides them.
const NOISE_KIND_FIELDS: &[&str] = &[
    "type", "size", "density", "seed", "blend", "colors", "multi", "opacity",
];

/// A texture effect's kind's fields, its tag first, for [`NOISE_KIND_FIELDS`]'
/// reason.
const TEXTURE_KIND_FIELDS: &[&str] = &["type", "size", "amount", "seed", "detail"];

/// A glass effect's kind's fields, its tag first, for [`NOISE_KIND_FIELDS`]'
/// reason.
const GLASS_KIND_FIELDS: &[&str] = &[
    "type",
    "blur",
    "frost",
    "bend",
    "depth",
    "dispersion",
    "rim",
];

/// The path of a field `serde_ignored` cannot see: one inside a gradient brush,
/// whose `#[serde(flatten)]` drops what it does not read; inside an untagged
/// grid track (`minmax` or `repeat`); inside an effect's internally tagged
/// kind, its shadow's colour, a blur's ramp and a glass's rim included; or inside
/// a solid brush's colour or a pattern or a mesh, which the untagged
/// `BrushSource` buffers. `None` when there is none.
fn unseen_field(v: &Value) -> Option<Vec<Option<Step>>> {
    /// A colour's fields as a `DynamicColor` writes them, which a hex is
    /// loosened into: a plain colour's components among them.
    fn colour_fields() -> Option<Vec<&'static str>> {
        struct_fields::<peniko::color::DynamicColor>().map(<[_]>::to_vec)
    }
    /// An effect kind's fields by its `type`, the tag among them; `None` for a
    /// map that is no effect kind.
    fn effect_fields(map: &serde_json::Map<String, Value>) -> Option<Vec<&'static str>> {
        let fields = match map.get("type")?.as_str()? {
            "drop_shadow" | "inner_shadow" => struct_fields::<crate::effect::Shadow>()?.to_vec(),
            "layer_blur" | "background_blur" => vec!["radius", "ramp"],
            "sharpen" => vec!["amount", "radius"],
            "noise" => NOISE_KIND_FIELDS[1..].to_vec(),
            "texture" => TEXTURE_KIND_FIELDS[1..].to_vec(),
            "glass" => GLASS_KIND_FIELDS[1..].to_vec(),
            "filters" => struct_fields::<crate::effect::Filters>()?.to_vec(),
            _ => return None,
        };
        Some([vec!["type"], fields].concat())
    }
    /// The key a shadow's colour is walked under, one no agent writes.
    const COLOUR: &str = "\0colour";
    /// The keys a mesh's points and one point are walked under.
    const MESH_POINTS: &str = "\0mesh points";
    const MESH_POINT: &str = "\0mesh point";
    /// The keys a blur's ramp and a glass's rim are walked under.
    const RAMP: &str = "\0ramp";
    const RIM: &str = "\0rim";
    fn walk(v: &Value, key: &str, at: &mut Vec<Option<Step>>) -> Option<Vec<Option<Step>>> {
        match v {
            Value::Object(map) => {
                let effect = if key == "kind" {
                    effect_fields(map)
                } else {
                    None
                };
                let allowed: Option<Vec<&str>> = match key {
                    _ if effect.is_some() => effect.clone(),
                    "Solid" | COLOUR => colour_fields(),
                    "Gradient" => struct_fields::<peniko::Gradient>().map(|f| {
                        let mut f = f.to_vec();
                        f.extend(["transform", "opacity"]);
                        f
                    }),
                    "Pattern" => struct_fields::<crate::pattern::PatternPaint>().map(<[_]>::to_vec),
                    "Mesh" => struct_fields::<crate::mesh::MeshGradient>().map(<[_]>::to_vec),
                    MESH_POINT => struct_fields::<crate::mesh::MeshPoint>().map(<[_]>::to_vec),
                    RAMP => struct_fields::<crate::effect::BlurRamp>().map(<[_]>::to_vec),
                    RIM => struct_fields::<crate::effect::Rim>().map(<[_]>::to_vec),
                    "track" if map.contains_key("repeat") => Some(vec!["repeat", "tracks"]),
                    "track" if map.contains_key("min") || map.contains_key("max") => {
                        Some(vec!["min", "max"])
                    }
                    _ => None,
                };
                if let Some(allowed) = allowed
                    && let Some(extra) = map.keys().find(|k| !allowed.contains(&k.as_str()))
                {
                    let mut path = at.clone();
                    path.push(Some(Step::Key(extra.clone())));
                    return Some(path);
                }
                for (k, child) in map {
                    at.push(Some(Step::Key(k.clone())));
                    let child_key = match k.as_str() {
                        "color" if effect.is_some() || key == RIM => COLOUR,
                        "ramp" if effect.is_some() => RAMP,
                        "rim" if effect.is_some() => RIM,
                        "points" if key == "Mesh" => MESH_POINTS,
                        "colour" if key == MESH_POINT => COLOUR,
                        k => k,
                    };
                    let found = walk(child, child_key, at);
                    at.pop();
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            Value::Array(items) => {
                let item_key = match key {
                    "columns" | "rows" | "tracks" => "track",
                    // A noise's two colours, walked as a shadow's one.
                    "colors" => COLOUR,
                    MESH_POINTS => MESH_POINT,
                    _ => "",
                };
                for (i, item) in items.iter().enumerate() {
                    at.push(Some(Step::Index(i)));
                    let found = walk(item, item_key, at);
                    at.pop();
                    if found.is_some() {
                        return found;
                    }
                }
                None
            }
            _ => None,
        }
    }
    walk(v, "", &mut Vec::new())
}

/// `v` as a `T` reads it once the slips an agent makes are put right: an enum
/// word in another case or in kebab-case (`center`, `space-between`), a field in
/// camelCase or kebab-case (`fontSize`). Refused with the form to write when a
/// slip is not one of those.
pub(super) fn settle<T: serde::de::DeserializeOwned>(
    model: &str,
    mut v: Value,
) -> Result<Value, String> {
    // Each repair fixes one place, so a value has at most a handful.
    for _ in 0..64 {
        match attempt::<T>(&v) {
            Ok(_) => return Ok(v),
            Err(miss) => {
                if !repair(&mut v, &miss) {
                    return Err(explain(model, &v, &miss));
                }
            }
        }
    }
    read_model::<T>(&v).map(|_| v)
}

/// A word reduced to what tells variants and fields apart: no case, no `-`, `_`
/// or spaces, no quotes a client wrapped it in.
pub(super) fn plain(word: &str) -> String {
    word.chars()
        .filter(|c| !matches!(c, '-' | '_' | ' ' | '"'))
        .flat_map(char::to_lowercase)
        .collect()
}

/// The words of the model's own variants an agent writes by another name.
pub(super) fn alias(plain: &str) -> &str {
    match plain {
        "frame" => "artboard",
        // Hug contents, as Figma and CSS's `fit-content` name a size that follows them.
        "hug" | "hugcontents" | "fit" => "fitcontent",
        other => other,
    }
}

/// `v`'s value at `steps`, an unnamed step taken as an object's one key.
fn walk_mut<'v>(mut at: &'v mut Value, steps: &[Option<Step>]) -> Option<&'v mut Value> {
    for step in steps {
        at = match (step, at) {
            (Some(Step::Key(k)), Value::Object(map)) => map.get_mut(k)?,
            (Some(Step::Index(i)), Value::Array(list)) => list.get_mut(*i)?,
            (None, Value::Object(map)) if map.len() == 1 => map.values_mut().next()?,
            _ => return None,
        };
    }
    Some(at)
}

/// Put right the slip `miss` names in `v`; whether anything changed.
fn repair(v: &mut Value, miss: &Miss) -> bool {
    if miss.unknown_field {
        let Some((Some(Step::Key(key)), above)) = miss.steps.split_last() else {
            return false;
        };
        let snake = loose::snake(&key.replace(['-', ' '], "_")).replace("__", "_");
        let Some(Value::Object(map)) = walk_mut(v, above) else {
            return false;
        };
        // The written field wins over one the short forms filled in by default.
        if snake == *key {
            return false;
        }
        let Some(value) = map.remove(key) else {
            return false;
        };
        map.insert(snake, value);
        return true;
    }
    let Some(rest) = miss.why.strip_prefix("unknown variant `") else {
        return false;
    };
    // serde writes the refused word and then the ones it takes, each in backticks.
    let mut words = rest.split('`').step_by(2);
    let Some(bad) = words.next() else {
        return false;
    };
    // The word as written first, and its alias only when no variant is that word:
    // an alias is not told which enum it repairs (`fit` is an image fit's own).
    let words: Vec<&str> = words.collect();
    let one = |wanted: &str| {
        let mut hits = words.iter().filter(|w| plain(w) == wanted);
        match (hits.next(), hits.next()) {
            (Some(good), None) => Some(*good),
            _ => None,
        }
    };
    let written = plain(bad);
    let Some(good) = one(&written).or_else(|| one(alias(&written))) else {
        return false;
    };
    match walk_mut(v, &miss.steps) {
        Some(at @ Value::String(_)) if at.as_str() == Some(bad) => {
            *at = Value::from(good);
            true
        }
        Some(Value::Object(map)) if map.contains_key(bad) => {
            let inner = map.remove(bad).unwrap_or(Value::Null);
            map.insert(good.to_owned(), inner);
            true
        }
        _ => false,
    }
}

/// The refusal for a slip [`repair`] cannot put right, with the form to write:
/// the variant's own form when one was written without its fields, the fields
/// there are when one is unknown, else the model's example.
fn explain(model: &str, v: &Value, miss: &Miss) -> String {
    let said = miss.said(v);
    let compact = |e: &Value| serde_json::to_string(e).unwrap_or_default();
    let named = match miss.steps.last() {
        Some(Some(Step::Key(k))) => Some(k.clone()),
        _ => walk_ref(v, &miss.steps)
            .and_then(Value::as_str)
            .map(str::to_owned),
    };
    // A flex or grid frame places its children itself, so a transform alone is
    // dropped there: the way out of the flow is the CSS one, insets.
    const OUT_OF_FLOW: &str = "inside a flex or grid frame a child leaves the flow, as CSS \
         `position: absolute` does, by its `insets`, as `{\"top\": 12, \"right\": \"5%\"}` \
         (`set_insets` on a layer already there)";
    if model == "TrackProperty"
        && let Some(form) = named.as_deref().and_then(motion::property_form)
    {
        return format!("{said}; write it as {form}");
    }
    if model == "Tree" && matches!(named.as_deref(), Some("at" | "x" | "y" | "position")) {
        return format!(
            "{said}; a tree places a child by `transform`, as [1, 0, 0, 1, x, y], \
             and the root by `insert_subtree`'s `x` and `y`; {OUT_OF_FLOW}"
        );
    }
    if model == "LayoutItem" && matches!(named.as_deref(), Some("position" | "absolute")) {
        return format!("{said}; a layout item has no position: {OUT_OF_FLOW}");
    }
    if miss.unknown_field
        && named.as_deref() == Some("sizing")
        && matches!(model, "TextStyle" | "BlockStyle" | "ParagraphStyle")
    {
        return format!(
            "{said}; a text's sizing is its geometry, as `set`'s {{\"geometry\": {{\"TextSizing\": \"Auto\"}}}}"
        );
    }
    // A stroke's sides are one word or a width per side, never a list of sides.
    if named.as_deref() == Some("sides") && !miss.unknown_field {
        return format!(
            "{said}; `sides` is one of `All`, `Top`, `Right`, `Bottom`, `Left`, or a width per side, as \
             {{\"Custom\": {{\"top\": 0, \"right\": 0, \"bottom\": 1, \"left\": 0}}}}"
        );
    }
    // `fill` has no one meaning, so it is refused; the refusal names what does it.
    let word = miss
        .why
        .strip_prefix("unknown variant `")
        .and_then(|w| w.split('`').next())
        .map(str::to_lowercase);
    if matches!(named.as_deref(), Some("width" | "height"))
        && matches!(word.as_deref(), Some("fill" | "stretch" | "fill_container"))
    {
        return format!(
            "{said}; a layer fills its parent across the flow by {{\"Percent\": 100}} (a frame's \
             `Auto` is its stored size, which a stretch never changes) and along it by `grow`: 1"
        );
    }
    if model == "Tree"
        && (miss.why.starts_with("unknown field `corner_radius`")
            || miss.why.starts_with("unknown field `corner_radii`"))
    {
        return format!(
            "{said}; a tree's corners are part of its `kind`, as \
             `{{\"Artboard\": {{\"size\": {{\"width\": 320, \"height\": 200}}, \"corner_radii\": 20}}}}`"
        );
    }
    if miss.unknown_field {
        let above = &miss.steps[..miss.steps.len().saturating_sub(1)];
        // The nearest field holding a model of its own answers for the place.
        let from = (0..above.len()).rev().find_map(|i| {
            let key = step_key(v, &miss.steps, i)?;
            field_model(model, key).map(|m| (m, i + 1))
        });
        let (model, from) = from.unwrap_or((model, 0));
        let below = &above[from..];
        let whole = model_fields(model, below, walk_ref(v, &above[..from]));
        // The model's example shows some fields filled in, in the short forms
        // (`gap` for `row_gap` and `column_gap`); the type's own list adds the rest.
        // Not inside a noise's or a glass's kind: the example's kinds are others,
        // whose fields they lack.
        let own_kind = model == "[Effect]" && below.len() == 2 && whole.is_some();
        let mut fields = example(model)
            .filter(|_| !own_kind)
            .and_then(|e| walk_ref(&e, below).cloned())
            .and_then(|e| match e {
                Value::Object(map) => Some(map.keys().cloned().collect::<Vec<_>>()),
                _ => None,
            })
            .unwrap_or_default();
        for f in whole.unwrap_or_default() {
            if !fields.iter().any(|k| k == f) {
                fields.push((*f).to_owned());
            }
        }
        return match (fields.is_empty(), whole.is_some()) {
            (true, _) => said,
            (false, true) => format!("{said}; the fields there are `{}`", fields.join("`, `")),
            (false, false) => format!("{said}; fields there include `{}`", fields.join("`, `")),
        };
    }
    let without_fields = [
        "unit variant",
        "expected struct variant",
        "expected newtype variant",
    ]
    .iter()
    .any(|w| miss.why.contains(w));
    if without_fields && let Some(form) = named.as_deref().and_then(|n| kind_example(&plain(n))) {
        return format!("{said}; write it with its fields, as `{}`", compact(&form));
    }
    // A word written as a key with a value (`{"visible": true}`) is the word alone.
    if miss.why.contains("expected unit")
        && let Some(word) = named.as_deref()
    {
        return format!("{said}; `{word}` takes no value: write it as the word \"{word}\"");
    }
    // A prototype struct or variant missing a field lists them all, as no example
    // shows every action.
    if miss.why.contains("missing field")
        && matches!(model, "[Reaction]" | "[Flow]" | "LayerPlay" | "PagePlay")
        && let Some(fields) = play_fields(&miss.steps)
    {
        return format!("{said}; the fields there are `{}`", fields.join("`, `"));
    }
    // A kind missing a field is shown that kind, not the model's example of another.
    // Kinds alone, named as the model spells a variant: a style's `text` is no kind.
    if miss.why.contains("missing field")
        && let Some(n) = named
            .as_deref()
            .filter(|n| n.starts_with(char::is_uppercase))
        && let Some(form) = kind_example(&plain(n))
    {
        return format!("{said}; for example `{}`", compact(&form));
    }
    // The example of the nearest field holding a model of its own: a fill written
    // wrong inside a tree is shown fills, not the whole tree.
    let nearest = (0..miss.steps.len())
        .rev()
        .find_map(|i| field_model(model, step_key(v, &miss.steps, i)?))
        .unwrap_or(model);
    // A style's chart holds the look alone, which `ChartOptions`'s example is not.
    let example = match (model, nearest) {
        ("StyleValue", "ChartOptions") => Some(chart_look_example()),
        _ => example(nearest),
    };
    match example {
        Some(e) if miss.why.contains("single key") => {
            format!("{said}: one key naming the variant, as `{}`", compact(&e))
        }
        Some(e) if miss.why.contains("unknown variant") || miss.why.contains("missing field") => {
            format!("{said}; for example `{}`", compact(&e))
        }
        _ => said,
    }
}

/// Every field serde reads at `below` inside a value of `model`, whose value
/// is `at`: the whole list, where an example shows only some. `None` where the
/// place is not a struct of the model's own.
fn model_fields(
    model: &str,
    below: &[Option<Step>],
    at: Option<&Value>,
) -> Option<&'static [&'static str]> {
    use crate::container::{Flex, Grid};
    match (model, below) {
        ("[Stroke]", [Some(Step::Index(_))]) => struct_fields::<Stroke>(),
        ("[Fill]", [Some(Step::Index(_))]) => struct_fields::<Fill>(),
        ("[Effect]", [Some(Step::Index(_))]) => struct_fields::<Effect>(),
        ("[Effect]", [Some(Step::Index(i)), Some(Step::Key(k))]) if k == "kind" => {
            let kind = at?.get(*i)?.get("kind")?;
            match kind.get("type")?.as_str()? {
                "noise" => Some(NOISE_KIND_FIELDS),
                "texture" => Some(TEXTURE_KIND_FIELDS),
                "glass" => Some(GLASS_KIND_FIELDS),
                _ => None,
            }
        }
        ("ParagraphStyle", []) => struct_fields::<ParagraphStyle>(),
        ("TextStyle", []) => struct_fields::<TextStyle>(),
        ("BlockStyle", []) => struct_fields::<BlockStyle>(),
        ("LayoutItem", []) => struct_fields::<crate::container::LayoutItem>(),
        ("Insets", []) => struct_fields::<Insets>(),
        ("StyleRefs", []) => struct_fields::<crate::style::StyleRefs>(),
        ("ChartOptions", []) => struct_fields::<crate::chart::Options>(),
        ("Timeline", []) => struct_fields::<crate::motion::Timeline>(),
        ("InstanceClock", []) => struct_fields::<crate::motion::InstanceClock>(),
        ("[ExportSpec]", [Some(Step::Index(_))]) => struct_fields::<ExportSpec>(),
        ("Display", [_]) => match at.and_then(Value::as_object).map(|m| m.keys().next()) {
            Some(Some(k)) if k == "Flex" => struct_fields::<Flex>(),
            Some(Some(k)) if k == "Grid" => struct_fields::<Grid>(),
            _ => None,
        },
        // A trigger or action is settled alone, its variant the value's one key.
        ("[Reaction]", []) => match at.and_then(Value::as_object) {
            Some(map) if map.len() == 1 => {
                let kind = map.keys().next()?.clone();
                play_fields(&[Some(Step::Key(kind))])
            }
            _ => None,
        },
        ("[Reaction]" | "[Flow]" | "LayerPlay" | "PagePlay", _) => play_fields(below),
        _ => None,
    }
}

/// Every field serde reads at the place `below` names inside a prototype model,
/// by the last key on the way there: a struct the prototype holds under that
/// key, or a trigger's or action's variant.
fn play_fields(below: &[Option<Step>]) -> Option<&'static [&'static str]> {
    use crate::prototype as p;
    let key = below.iter().rev().find_map(|s| match s {
        Some(Step::Key(k)) => Some(k.as_str()),
        _ => None,
    })?;
    match key {
        "settings" => struct_fields::<p::OverlaySettings>(),
        "transition" => struct_fields::<p::Transition>(),
        "follow" => struct_fields::<p::Follow>(),
        "scroll_effect" => struct_fields::<p::ScrollEffect>(),
        "input" => struct_fields::<p::Input>(),
        "cells" => struct_fields::<p::CellWrite>(),
        "branches" => struct_fields::<p::Branch>(),
        k => variant_fields::<p::Action>(k)
            .or_else(|| variant_fields::<p::Trigger>(k))
            .or_else(|| variant_fields::<p::VarChange>(k))
            .or_else(|| variant_fields::<p::WhichRow>(k)),
    }
}

/// The field names a derived `Deserialize` reads `T` by, which serde hands to
/// `deserialize_struct`; `None` for a type read any other way.
pub(super) fn struct_fields<T: serde::de::DeserializeOwned>() -> Option<&'static [&'static str]> {
    use serde::de::{Deserializer, Visitor};
    use std::cell::Cell;

    /// A deserializer that only notes the fields it is asked for, then stops.
    struct Capture(Cell<Option<&'static [&'static str]>>);
    #[derive(Debug)]
    struct Stop;
    impl std::fmt::Display for Stop {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("stop")
        }
    }
    impl std::error::Error for Stop {}
    impl serde::de::Error for Stop {
        fn custom<M: std::fmt::Display>(_: M) -> Self {
            Stop
        }
    }
    impl<'de> Deserializer<'de> for &Capture {
        type Error = Stop;
        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
            Err(Stop)
        }
        fn deserialize_struct<V: Visitor<'de>>(
            self,
            _: &'static str,
            fields: &'static [&'static str],
            _: V,
        ) -> Result<V::Value, Stop> {
            self.0.set(Some(fields));
            Err(Stop)
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map enum identifier ignored_any
        }
    }
    let capture = Capture(Cell::new(None));
    let _ = T::deserialize(&capture);
    capture.0.get()
}

/// The field names the enum `T`'s struct variant `variant` is read by, as
/// [`struct_fields`] reads a struct's; `None` for a variant of another shape or
/// no such variant.
pub fn variant_fields<T: serde::de::DeserializeOwned>(
    variant: &str,
) -> Option<&'static [&'static str]> {
    enum_capture::<T>(variant).1
}

/// The variant names the enum `T` is read by; `None` for a type that is no
/// enum.
fn enum_variants<T: serde::de::DeserializeOwned>() -> Option<&'static [&'static str]> {
    enum_capture::<T>("").0
}

/// The enum `T`'s variant names, and the fields of its struct variant `variant`,
/// as a derived `Deserialize` hands them to its deserializer.
fn enum_capture<T: serde::de::DeserializeOwned>(
    variant: &str,
) -> (
    Option<&'static [&'static str]>,
    Option<&'static [&'static str]>,
) {
    use serde::de::{
        DeserializeSeed, Deserializer, EnumAccess, IntoDeserializer, VariantAccess, Visitor,
    };
    use std::cell::Cell;

    #[derive(Debug)]
    struct Stop;
    impl std::fmt::Display for Stop {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("stop")
        }
    }
    impl std::error::Error for Stop {}
    impl serde::de::Error for Stop {
        fn custom<M: std::fmt::Display>(_: M) -> Self {
            Stop
        }
    }
    /// Notes the enum's variants, hands it `variant` by name, then notes that
    /// variant's fields and stops.
    struct Capture<'a> {
        variant: &'a str,
        variants: Cell<Option<&'static [&'static str]>>,
        fields: Cell<Option<&'static [&'static str]>>,
    }
    impl<'de> Deserializer<'de> for &Capture<'_> {
        type Error = Stop;
        fn deserialize_any<V: Visitor<'de>>(self, _: V) -> Result<V::Value, Stop> {
            Err(Stop)
        }
        fn deserialize_enum<V: Visitor<'de>>(
            self,
            _: &'static str,
            variants: &'static [&'static str],
            visitor: V,
        ) -> Result<V::Value, Stop> {
            self.variants.set(Some(variants));
            visitor.visit_enum(self)
        }
        serde::forward_to_deserialize_any! {
            bool i8 i16 i32 i64 i128 u8 u16 u32 u64 u128 f32 f64 char str string
            bytes byte_buf option unit unit_struct newtype_struct seq tuple
            tuple_struct map struct identifier ignored_any
        }
    }
    impl<'de> EnumAccess<'de> for &Capture<'_> {
        type Error = Stop;
        type Variant = Self;
        fn variant_seed<S: DeserializeSeed<'de>>(self, seed: S) -> Result<(S::Value, Self), Stop> {
            let name: serde::de::value::StrDeserializer<'_, Stop> =
                self.variant.into_deserializer();
            Ok((seed.deserialize(name)?, self))
        }
    }
    impl<'de> VariantAccess<'de> for &Capture<'_> {
        type Error = Stop;
        fn unit_variant(self) -> Result<(), Stop> {
            Err(Stop)
        }
        fn newtype_variant_seed<S: DeserializeSeed<'de>>(self, _: S) -> Result<S::Value, Stop> {
            Err(Stop)
        }
        fn tuple_variant<V: Visitor<'de>>(self, _: usize, _: V) -> Result<V::Value, Stop> {
            Err(Stop)
        }
        fn struct_variant<V: Visitor<'de>>(
            self,
            fields: &'static [&'static str],
            _: V,
        ) -> Result<V::Value, Stop> {
            self.fields.set(Some(fields));
            Err(Stop)
        }
    }
    let capture = Capture {
        variant,
        variants: Cell::new(None),
        fields: Cell::new(None),
    };
    let _ = T::deserialize(&capture);
    (capture.variants.get(), capture.fields.get())
}

/// The shape of the model `name` a schema names, for `describe_tools`: a
/// struct's `fields`, or an enum's `variants`, each with its fields or `null` for
/// a word or a single value; with the model's example where it has one. A tree's
/// field models answer by the field's name too (`Item`), and an action's or
/// trigger's own name (`EditRow`) answers its fields. Any other model a
/// parameter takes answers its example alone; `None` for a name that is none.
pub fn model_shape(name: &str) -> Option<Value> {
    use crate::prototype as p;
    use serde_json::json;
    fn variants<T: serde::de::DeserializeOwned>() -> Option<Value> {
        let names = enum_variants::<T>()?;
        let map: serde_json::Map<String, Value> = names
            .iter()
            .map(|v| ((*v).to_owned(), json!(variant_fields::<T>(v))))
            .collect();
        Some(json!({ "variants": map }))
    }
    fn fields<T: serde::de::DeserializeOwned>() -> Option<Value> {
        Some(json!({ "fields": struct_fields::<T>()? }))
    }
    let bare = name.trim_start_matches('[').trim_end_matches(']');
    let mut shape = match bare {
        // A track's key, not the key trigger: only its list's name reaches it.
        "Key" if name == "[Key]" => fields::<crate::motion::Key>(),
        "TrackProperty" => variants::<crate::motion::Property>(),
        "Timeline" => fields::<crate::motion::Timeline>(),
        "InstanceClock" => fields::<crate::motion::InstanceClock>(),
        "Ease" => variants::<crate::motion::Ease>(),
        "Drive" => variants::<crate::motion::Drive>(),
        "ExportSpec" => fields::<ExportSpec>(),
        "NodeKind" => variants::<NodeKind>(),
        // Named by `insert_subtree`'s and `set`'s own descriptions.
        "Tree" => fields::<super::subtree::Tree>(),
        // The models a tree's fields hold, also by the field's own name.
        "LayoutItem" | "Item" => fields::<crate::container::LayoutItem>(),
        "StyleRefs" | "Styles" => fields::<crate::style::StyleRefs>(),
        "Insets" => fields::<Insets>(),
        "Fill" => fields::<Fill>(),
        "Stroke" => fields::<Stroke>(),
        "Effect" => fields::<Effect>(),
        "Brush" => variants::<crate::Brush>(),
        // Its fields are peniko's, flattened, so the example shows them.
        "Gradient" => Some(json!({ "variant_of": "Brush" })),
        "Display" => Some(json!({ "variants": {
            "Flex": struct_fields::<crate::container::Flex>()?,
            "Grid": struct_fields::<crate::container::Grid>()?,
        } })),
        "Reaction" => fields::<p::Reaction>(),
        "Trigger" => variants::<p::Trigger>(),
        "Action" => variants::<p::Action>(),
        "VarChange" => variants::<p::VarChange>(),
        "WhichRow" => variants::<p::WhichRow>(),
        "CellWrite" => fields::<p::CellWrite>(),
        "Branch" => fields::<p::Branch>(),
        // Its kinds beside its fields, the words agents guess at.
        "Transition" => Some(json!({
            "fields": struct_fields::<p::Transition>()?,
            "kinds": enum_variants::<p::TransitionKind>()?,
        })),
        "OverlaySettings" => fields::<p::OverlaySettings>(),
        "Flow" => fields::<p::Flow>(),
        "LayerPlay" => fields::<p::LayerPlay>(),
        "Follow" => fields::<p::Follow>(),
        "ScrollEffect" => fields::<p::ScrollEffect>(),
        "Input" => fields::<p::Input>(),
        "PagePlay" => fields::<p::PagePlay>(),
        "PlayExport" => fields::<p::PlayExport>(),
        "TransitionKind" => variants::<p::TransitionKind>(),
        "Direction" => variants::<p::Direction>(),
        "Timing" => variants::<p::Timing>(),
        "Easing" => variants::<p::Easing>(),
        "OverlayPosition" => variants::<p::OverlayPosition>(),
        "Side" => variants::<p::Side>(),
        "ScrollAxis" => variants::<p::ScrollAxis>(),
        "Snap" => variants::<p::Snap>(),
        "SnapAlign" => variants::<p::SnapAlign>(),
        "Pin" => variants::<p::Pin>(),
        "FollowRange" => variants::<p::FollowRange>(),
        "Release" => variants::<p::Release>(),
        "DragPoint" => fields::<p::DragPoint>(),
        // A reaction's expression, which no schema names as a model but every
        // `to`, `when` and cell holds.
        "Expression" => Some(json!({
            "values": [
                "a number", "\"quoted text\"", "true", "false", "{Variable}", "{Table.rows}",
                "{Table.3.Column}", "{Table.first.Column} (first, last, opened)",
                "{Table.Column.sum} (sum, min, max, avg)", "{row.Column} in a row's action",
            ],
            "operators": ["or", "and", "not", "==", "!=", "<", "<=", ">", ">=", "+", "-", "*", "/", "%", "( )"],
            "functions": ["fixed(x, 2): a number as text at that many decimals, 0 to 10"],
            "note": "no other functions; `+` joins text, a number written whole or with at most three decimals, so a price is `\"$\" + fixed(x, 2)`",
        })),
        // The models the list and binding tools' schemas name.
        "ListRows" => variants::<crate::list::Rows>(),
        "ListFilter" => Some(json!({
            "fields": struct_fields::<super::tables::FilterIn>()?,
            "test_fields": struct_fields::<super::tables::TestIn>()?,
            "ops": super::tables::test_words(),
        })),
        "ListSort" => Some(json!({ "fields": struct_fields::<super::tables::SortIn>()? })),
        // Column names, so only the example shows it.
        "ListFill" => Some(json!({})),
        "BoundField" => variants::<crate::build::BoundField>(),
        // An action's or trigger's own name answers its fields.
        v => {
            let of = |names: Option<&[&str]>| names.is_some_and(|n| n.contains(&v));
            let (of, fields) = if of(enum_variants::<p::Action>()) {
                ("Action", variant_fields::<p::Action>(v))
            } else if of(enum_variants::<p::Trigger>()) {
                ("Trigger", variant_fields::<p::Trigger>(v))
            } else {
                // Every model a parameter takes is named in its schema, so its
                // example at least answers.
                return example(name).map(|e| json!({ "example": e }));
            };
            let mut shape = json!({ "variant_of": of, "fields": fields });
            if v == "RunScript" {
                shape["note"] = json!(
                    "only a person's act starts a script: not After, VariableChanges, \
                     FrameOpens or TableChanges"
                );
            }
            // Agents keying motion ask for `Key` too, so a track's key answers beside it.
            if v == "Key" {
                shape["note"] = json!("the key-press trigger; a motion track's key is `[Key]`");
                shape["track_key"] = json!({
                    "fields": struct_fields::<crate::motion::Key>(),
                    "example": example("[Key]"),
                });
            }
            return Some(shape);
        }
    }?;
    let model = match bare {
        "Reaction" | "Flow" | "ExportSpec" | "Fill" | "Stroke" | "Effect" => format!("[{bare}]"),
        "Item" => "LayoutItem".to_owned(),
        "Key" if name == "[Key]" => name.to_owned(),
        _ => bare.to_owned(),
    };
    if let Some(e) = example(&model) {
        shape["example"] = e;
    }
    Some(shape)
}

/// The model a field of that name holds, wherever it sits inside `model`.
fn field_model(model: &str, key: &str) -> Option<&'static str> {
    Some(match key {
        // Elsewhere a layer's `chart` is the whole chart, not its options.
        "chart" if model == "StyleValue" => "ChartOptions",
        "fills" => "[Fill]",
        "strokes" => "[Stroke]",
        "effects" => "[Effect]",
        "display" => "Display",
        "item" => "LayoutItem",
        "style" | "text_style" => "TextStyle",
        "paragraph" => "ParagraphStyle",
        "block" => "BlockStyle",
        "insets" => "Insets",
        "styles" => "StyleRefs",
        _ => return None,
    })
}

/// The key `steps[i]` goes through in `v`: a field's name, or for an enum's
/// variant, which serde leaves unnamed, the one key of the object there.
fn step_key<'v>(v: &'v Value, steps: &'v [Option<Step>], i: usize) -> Option<&'v str> {
    match steps.get(i)? {
        Some(Step::Key(k)) => Some(k),
        Some(Step::Index(_)) => None,
        None => match walk_ref(v, &steps[..i])? {
            Value::Object(map) if map.len() == 1 => map.keys().next().map(String::as_str),
            _ => None,
        },
    }
}

/// `v`'s value at `steps`, as [`walk_mut`] finds it.
fn walk_ref<'v>(mut at: &'v Value, steps: &[Option<Step>]) -> Option<&'v Value> {
    for step in steps {
        at = match (step, at) {
            (Some(Step::Key(k)), Value::Object(map)) => map.get(k)?,
            (Some(Step::Index(i)), Value::Array(list)) => list.get(*i)?,
            (None, Value::Object(map)) if map.len() == 1 => map.values().next()?,
            _ => return None,
        };
    }
    Some(at)
}

/// A layer kind written with its fields, by the kind's name reduced by
/// [`plain`]: what an agent that wrote `"Ellipse"` alone is shown.
fn kind_example(plain: &str) -> Option<Value> {
    use serde_json::json;
    let size = json!({ "width": 120, "height": 80 });
    Some(match alias(plain) {
        "artboard" => json!({ "Artboard": { "size": size } }),
        "rect" => json!({ "Rect": { "size": size, "corner_radii": 8 } }),
        "ellipse" => json!({ "Ellipse": { "size": size } }),
        "polygon" => json!({ "Polygon": { "size": size, "sides": 6 } }),
        "star" => json!({ "Star": { "size": size, "points": 5 } }),
        "line" => json!({ "Line": { "end": [120, 0] } }),
        "arc" => json!({ "Arc": { "end": [120, 0], "sweep": 90 } }),
        "spiral" => json!({ "Spiral": { "size": size, "turns": 3 } }),
        "path" => json!({ "Path": { "path": "M0,0 L120,0 L60,80 Z" } }),
        "text" => json!({ "Text": { "content": "Hello", "style": { "font_size": 16 } } }),
        _ => return None,
    })
}

/// One step down a JSON value: a member by its key or an item by its place.
#[derive(Clone)]
enum Step {
    Key(String),
    Index(usize),
}

/// The steps of a path `serde_ignored` reports, `None` where it cannot name one
/// (an enum's variant).
fn ignored_steps(path: &serde_ignored::Path<'_>) -> Vec<Option<Step>> {
    use serde_ignored::Path;
    let (parent, step) = match path {
        Path::Root => return Vec::new(),
        Path::Seq { parent, index } => (*parent, Some(Step::Index(*index))),
        Path::Map { parent, key } => (*parent, Some(Step::Key(key.clone()))),
        Path::Some { parent } | Path::NewtypeStruct { parent } => return ignored_steps(parent),
        Path::NewtypeVariant { parent } => (*parent, None),
    };
    let mut steps = ignored_steps(parent);
    steps.push(step);
    steps
}

/// `steps` written against `v` as `children[1].kind.Text`, an unnamed step taken
/// as the one key of an externally tagged enum, which is how the value spells it.
fn json_path(v: &Value, steps: Vec<Option<Step>>) -> String {
    let mut out = String::new();
    let mut at = Some(v);
    for step in steps {
        let step = match step {
            Some(s) => s,
            None => match at.and_then(Value::as_object) {
                Some(map) if map.len() == 1 => {
                    Step::Key(map.keys().next().cloned().unwrap_or_default())
                }
                _ => continue,
            },
        };
        match &step {
            Step::Key(k) => {
                if !out.is_empty() {
                    out.push('.');
                }
                out.push_str(k);
                at = at.and_then(|v| v.get(k));
            }
            Step::Index(i) => {
                out.push_str(&format!("[{i}]"));
                at = at.and_then(|v| v.get(*i));
            }
        }
    }
    out
}

/// `v` with every null member of an object left out.
fn without_nulls(v: &Value) -> Value {
    match v {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(_, v)| !v.is_null())
                .map(|(k, v)| (k.clone(), without_nulls(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// The field name the short forms read a model's value under: its own kind's for
/// a colour or paint list, whatever its parameter is called, else the parameter's.
pub(super) fn model_key<'a>(model: &str, param: &'a str) -> &'a str {
    match model {
        "Color" => "color",
        "TextStyle" => "style",
        "[Fill]" => "fills",
        "[Stroke]" => "strokes",
        "[Effect]" => "effects",
        "[LayoutGrid]" => "grids",
        "Insets" => "insets",
        "LayoutItem" => "item",
        "BoundField" => "field",
        _ => param,
    }
}
