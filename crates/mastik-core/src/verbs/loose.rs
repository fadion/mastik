//! The short forms an agent may write and `get_tree` answers in, and their
//! expansion into the model's own serde shapes.
//!
//! A colour under `Solid`, `color`, `Color` or an overlay's `backdrop`, or a
//! gradient stop's `color`, may be `"#rgb"`, `"#rgba"`, `"#rrggbb"` or
//! `"#rrggbbaa"`. A fill or stroke may be
//! a bare colour; its `brush` may be one, or be written `color` with an `opacity`
//! folded in; and it leaves out what a new one has (shown, 1px wide, mitre join,
//! butt cap, no dashes). A text kind's `style` leaves out what
//! [`TextStyle::default`](crate::TextStyle) has, and its `sizing` is `Auto` unless
//! given; a star's points and inner ratio are 5 and 0.382 unless given. A layout
//! grid leaves out what a new grid on its axis has. A noise effect leaves out
//! what a new noise has, takes its `size` as one number for both axes and its
//! `colors` as hex, and a one-colour noise as `color` alone. A gradient leaves out
//! its extend and colour spaces (pad, sRGB, premultiplied, shorter hue) and takes
//! its points as `[x, y]`. A mesh brush may be `{"mesh": {"rows", "cols",
//! "colours"}}`, an even grid with straight edges coloured row by row. An inset is
//! a number of px, `"12px"` or `"50%"`.
//!
//! What `get_node` and CSS write is taken too: a length as `"22px"`, `"1.2em"`,
//! `"120%"` or `"auto"`; a sizing as `{"type": "AutoHeight", "width": w}`; a fill as
//! `{"paint": {"type": "Solid", "color", "alpha"}}`; an effect flat, its kind
//! `DropShadow` or `drop_shadow`, its `opacity` folded into its colour, shown
//! unless it says not, its blend by its label (`"Color burn"`); a rectangle's
//! corners left out (square) or as one number;
//! padding as one, two, three or four numbers and `gap` for both gaps; a path as
//! SVG path data, a `geometry` as path data alone; a line's end as `[x, y]`; a
//! bound corner by its name. An opacity or alpha outside 0–1, or a sizing without
//! a dimension its type has, is refused ([`loosen_strict`]), never read as a value.
//!
//! [`tighten`] writes the short forms only where [`loosen`] gives back the same
//! value, so a tree read and written back is the tree it was, with one exception:
//! an sRGB colour is written as hex rounded to the nearest byte, a change no eye
//! sees, where its floats cost four times the text.

use crate::words::{nearest_hex, nearest_hex_of};
use serde_json::{Map, Value};

/// The keys whose value is one colour in the model's own shape.
const COLOUR_KEYS: [&str; 4] = ["Solid", "color", "Color", "backdrop"];

/// What a stroke has unless it says otherwise, as its serde shape spells it.
fn stroke_defaults() -> [(&'static str, Value); 6] {
    [
        ("visible", Value::Bool(true)),
        ("width", Value::from(1.0)),
        ("join", Value::from("Miter")),
        ("cap", Value::from("Butt")),
        ("dashes", Value::Array(Vec::new())),
        ("dash_offset", Value::from(0.0)),
    ]
}

/// What a new gradient has unless it says otherwise, as its serde shape spells it:
/// the ramp's extend and colour-space fields, which peniko's serde requires.
fn gradient_defaults() -> [(&'static str, Value); 4] {
    [
        ("extend", Value::from("Pad")),
        ("interpolation_cs", Value::from("Srgb")),
        ("interpolation_alpha_space", Value::from("Premultiplied")),
        ("hue_direction", Value::from("Shorter")),
    ]
}

/// A gradient in its short form: the fields a new one has left out, its points
/// as `[x, y]` and each stop's sRGB colour as hex.
fn tighten_gradient(map: &mut Map<String, Value>) {
    for (k, d) in gradient_defaults() {
        if map.get(k) == Some(&d) {
            map.remove(k);
        }
    }
    if let Some(Value::Object(kind)) = map.get_mut("kind") {
        for position in kind.values_mut().filter_map(Value::as_object_mut) {
            for (k, point) in position.iter_mut() {
                if matches!(
                    k.as_str(),
                    "start" | "end" | "center" | "start_center" | "end_center"
                ) && let Some(Value::Number(x)) = point.get("x")
                    && let Some(Value::Number(y)) = point.get("y")
                {
                    *point = serde_json::json!([x, y]);
                }
            }
        }
    }
    if let Some(Value::Array(stops)) = map.get_mut("stops") {
        for stop in stops {
            let Some(colour) = stop.get_mut("color") else {
                continue;
            };
            let plain = colour.get("cs").and_then(Value::as_str) == Some("Srgb")
                && colour
                    .get("flags")
                    .and_then(Value::as_object)
                    .is_some_and(|f| f.values().all(|v| v.as_u64() == Some(0)));
            if plain
                && let Some(Value::Array(components)) = colour.get("components")
                && let Some(hex) = nearest_hex(components)
            {
                *colour = Value::String(hex);
            }
        }
    }
}

/// A colour written `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
pub(crate) fn hex_colour(s: &str) -> Option<peniko::Color> {
    let ([r, g, b], a) = crate::words::parse_hex(s.strip_prefix('#')?)?;
    Some(peniko::Color::from_rgba8(r, g, b, a.unwrap_or(255)))
}

/// `o`, an opacity or alpha written as `key`, when it is from 0 to 1; else why not,
/// noted in `errs`.
fn unit(key: &str, o: &Value, errs: &mut Vec<String>) -> Option<f32> {
    match o.as_f64() {
        Some(f) if (0.0..=1.0).contains(&f) => Some(f as f32),
        Some(f) => {
            errs.push(match f > 1.0 && f <= 100.0 {
                true => format!(
                    "`{key}` is from 0 to 1, not {f}; write {} for {f}%",
                    f / 100.0
                ),
                false => format!("`{key}` is from 0 to 1, not {f}"),
            });
            None
        }
        None => {
            errs.push(format!("`{key}` is a number from 0 to 1"));
            None
        }
    }
}

/// The keys whose value is a [`Length`](crate::Length), as fields and as
/// character and paragraph attributes.
const LENGTH_KEYS: [&str; 18] = [
    "line_height",
    "letter_spacing",
    "word_spacing",
    "baseline_shift",
    "thickness",
    "offset",
    "spacing",
    "indent",
    "indent_start",
    "indent_end",
    "LineHeight",
    "LetterSpacing",
    "WordSpacing",
    "BaselineShift",
    "Spacing",
    "Indent",
    "IndentStart",
    "IndentEnd",
];

/// A length written as CSS writes it: `"22px"`, `"1.2em"`, `"120%"` (as `get_node`
/// writes a line height; a hundredth of an em), or `"auto"` for no line height of
/// its own.
fn css_length(s: &str) -> Option<Value> {
    let s = s.trim();
    if s == "auto" {
        return Some(Value::Null);
    }
    let (n, unit, per) = match (
        s.strip_suffix("px"),
        s.strip_suffix("em"),
        s.strip_suffix('%'),
    ) {
        (Some(n), _, _) => (n, "Px", 1.0),
        (_, Some(n), _) => (n, "Em", 1.0),
        (_, _, Some(n)) => (n, "Em", 100.0),
        _ => return None,
    };
    let n: f64 = n.trim().parse().ok().filter(|n: &f64| n.is_finite())?;
    Some(serde_json::json!({ unit: n / per }))
}

/// A bound field written by name where the model takes a place's number: every
/// corner as `{"corner": "all"}` (the model's `Radius`), and spacing as
/// `{"spacing": "gaps" | "padding" | "all" | "row_gap" | "padding_top" …}`, the
/// model's bit set of `SpacingVars` places.
fn loosen_field(v: &mut Value) {
    let Some((key, Value::String(word))) = v.as_object().and_then(|m| m.iter().next()) else {
        return;
    };
    let word = word.to_lowercase().replace('-', "_");
    match key.to_lowercase().as_str() {
        "corner" if word == "all" => *v = Value::from("Radius"),
        "spacing" => {
            let bits: u8 = match word.as_str() {
                "column_gap" => 1,
                "row_gap" => 2,
                "gap" | "gaps" => 3,
                "padding_top" | "top" => 4,
                "padding_right" | "right" => 8,
                "padding_bottom" | "bottom" => 16,
                "padding_left" | "left" => 32,
                "padding" => 60,
                "all" => 63,
                _ => return,
            };
            *v = serde_json::json!({ "Spacing": bits });
        }
        _ => {}
    }
}

/// An inset written as CSS writes it, a number of px, `"12px"` or `"50%"`, as
/// the model's `{"Px": 12}` or `{"Percent": 50}`.
fn loosen_inset(v: &mut Value) {
    let (unit, n) = match &*v {
        Value::Number(n) => ("Px", n.as_f64()),
        Value::String(s) => match (s.trim().strip_suffix("px"), s.trim().strip_suffix('%')) {
            (Some(n), _) => ("Px", n.trim().parse().ok()),
            (_, Some(n)) => ("Percent", n.trim().parse().ok()),
            _ => return,
        },
        _ => return,
    };
    if let Some(n) = n.filter(|n: &f64| n.is_finite()) {
        *v = serde_json::json!({ unit: n });
    }
}

/// The four corners a radius written as one number, or left out of a rectangle,
/// stands for.
fn corners(r: f64) -> Value {
    serde_json::json!({ "top_left": r, "top_right": r, "bottom_right": r, "bottom_left": r })
}

/// A corner of [`BoundField::Corner`](crate::build::BoundField) by its name.
fn corner_index(name: &str) -> Option<usize> {
    ["top_left", "top_right", "bottom_right", "bottom_left"]
        .iter()
        .position(|c| *c == name)
}

/// `CamelCase` as `snake_case`, how an effect's `type` is spelled.
pub(crate) fn snake(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

/// A text's sizing as `get_node` writes it, `{"type": "AutoHeight", "width": w}`,
/// in the model's shape; one missing a dimension its type has is noted in `errs`.
fn loosen_sizing(v: &mut Value, errs: &mut Vec<String>) {
    let Value::Object(map) = v else {
        return;
    };
    let Some(kind) = map.get("type").and_then(Value::as_str) else {
        return;
    };
    let needs: &[&str] = match kind {
        "AutoHeight" => &["width"],
        "Fixed" => &["width", "height"],
        _ => &[],
    };
    if let Some(k) = needs.iter().find(|k| !map.contains_key(**k)) {
        errs.push(format!("a `{kind}` sizing needs its `{k}`"));
        return;
    }
    let n = |k: &str| map.get(k).cloned().unwrap_or(Value::from(0.0));
    *v = match kind {
        "Auto" => Value::from("Auto"),
        "AutoHeight" => serde_json::json!({ "AutoHeight": n("width") }),
        "Fixed" => serde_json::json!({ "Fixed": [n("width"), n("height")] }),
        _ => return,
    };
}

/// A colour written as hex or in the model's own shape.
fn any_colour(v: &Value) -> Option<peniko::Color> {
    match v {
        Value::String(s) => hex_colour(s),
        _ => serde_json::from_value(v.clone()).ok(),
    }
}

/// An effect written flat, as `get_node` does (`{"kind": "DropShadow", "blur": …,
/// "opacity": …}`), or as its kind alone, or without `visible`: in the model's
/// shape, the opacity folded into the colour's alpha. An opacity that cannot be
/// folded stays, for the read to refuse; one outside 0–1 is noted in `errs`.
fn loosen_effect(item: &mut Value, errs: &mut Vec<String>) {
    let Value::Object(map) = item else {
        return;
    };
    map.remove("id");
    map.remove("index");
    let flat_kind = match map.get("kind") {
        Some(Value::String(s)) => Some(snake(s)),
        None => map.get("type").and_then(Value::as_str).map(snake),
        _ => None,
    };
    if let Some(kind) = flat_kind {
        // A noise written as its kind alone, as a tree read writes it, has an
        // `opacity` of its own (a multicolour noise's), not one to fold.
        let own_opacity = kind == "noise" && !map.contains_key("kind");
        let visible = map.remove("visible").unwrap_or(Value::Bool(true));
        map.remove("kind");
        let mut inner = std::mem::take(map);
        inner.insert("type".into(), Value::String(kind));
        if !own_opacity
            && let Some(o) = inner.get("opacity")
            && let Some(o) = unit("opacity", o, errs)
            && let Some(c) = inner.get("color").and_then(any_colour)
        {
            let c = c.multiply_alpha(o);
            inner.insert("color".into(), serde_json::to_value(c).unwrap_or_default());
            inner.remove("opacity");
        }
        blend_by_label(&mut inner);
        loosen_noise(&mut inner);
        blur_radius(&mut inner);
        loosen_ramp(&mut inner);
        shadow_offset(&mut inner);
        map.insert("kind".into(), Value::Object(inner));
        map.insert("visible".into(), visible);
    } else if let Some(Value::Object(kind)) = map.get_mut("kind") {
        if let Some(Value::String(t)) = kind.get("type") {
            let t = snake(t);
            kind.insert("type".into(), Value::String(t));
        }
        blend_by_label(kind);
        loosen_noise(kind);
        blur_radius(kind);
        loosen_ramp(kind);
        shadow_offset(kind);
        map.entry("visible").or_insert(Value::Bool(true));
    }
}

/// A shadow written as CSS writes one: its offset as `x` and `y` beside its other
/// numbers, or as `[x, y]`, an axis left out at 0, and a `blur` or `spread` left
/// out at 0, as `box-shadow` reads it.
fn shadow_offset(kind: &mut Map<String, Value>) {
    if !matches!(
        kind.get("type").and_then(Value::as_str),
        Some("drop_shadow" | "inner_shadow")
    ) {
        return;
    }
    for n in ["blur", "spread"] {
        kind.entry(n).or_insert(Value::from(0.0));
    }
    if let Some(Value::Array(xy)) = kind.get("offset")
        && let [Some(x), Some(y)] = [xy.first(), xy.get(1)].map(|v| v.and_then(Value::as_f64))
    {
        kind.insert("offset".into(), serde_json::json!({ "x": x, "y": y }));
    }
    if kind.contains_key("offset") {
        return;
    }
    let (x, y) = (
        kind.get("x").and_then(Value::as_f64),
        kind.get("y").and_then(Value::as_f64),
    );
    if x.is_some() || y.is_some() {
        kind.remove("x");
        kind.remove("y");
        let offset = serde_json::json!({ "x": x.unwrap_or(0.0), "y": y.unwrap_or(0.0) });
        kind.insert("offset".into(), offset);
    }
}

/// A progressive blur's ramp written short: `angle` in degrees for the ends
/// (`BlurRamp::framed`, 90 running down), an end given as `[x, y]`, and `ease` as
/// `linear`, `smooth` or the popover's words.
fn loosen_ramp(kind: &mut Map<String, Value>) {
    if !matches!(
        kind.get("type").and_then(Value::as_str),
        Some("layer_blur" | "background_blur")
    ) {
        return;
    }
    let Some(Value::Object(ramp)) = kind.get_mut("ramp") else {
        return;
    };
    // Any other word is left as written, for the read to refuse.
    if let Some(Value::String(e)) = ramp.get("ease") {
        let word = match e.to_ascii_lowercase().replace([' ', '_', '-'], "").as_str() {
            "linear" => Some("linear"),
            "smooth" | "easeinandout" => Some("smooth"),
            _ => None,
        };
        if let Some(word) = word {
            ramp.insert("ease".into(), Value::String(word.into()));
        }
    }
    for end in ["from", "to"] {
        if let Some(Value::Array(xy)) = ramp.get(end)
            && let [Some(x), Some(y)] = [xy.first(), xy.get(1)].map(|v| v.and_then(Value::as_f64))
        {
            ramp.insert(end.into(), serde_json::json!({ "x": x, "y": y }));
        }
    }
    if let Some(angle) = ramp.remove("angle").as_ref().and_then(Value::as_f64)
        && !ramp.contains_key("from")
        && !ramp.contains_key("to")
    {
        let framed = crate::effect::BlurRamp::framed(angle, 0.0, crate::effect::RampEase::Smooth);
        let point = |p: crate::kurbo::Point| serde_json::json!({ "x": p.x, "y": p.y });
        ramp.insert("from".into(), point(framed.from));
        ramp.insert("to".into(), point(framed.to));
    }
}

/// A progressive blur's ramp written with its `angle` where that says where the
/// ends are ([`loosen_ramp`]).
fn tighten_ramp(item: &mut Value) {
    let Some(Value::Object(kind)) = item.get_mut("kind") else {
        return;
    };
    let Some(ramp) = kind
        .get("ramp")
        .and_then(|r| serde_json::from_value::<crate::effect::BlurRamp>(r.clone()).ok())
    else {
        return;
    };
    if let Some(Value::Object(out)) = kind.get_mut("ramp")
        && ramp.is_framed()
    {
        out.remove("from");
        out.remove("to");
        let angle = (ramp.angle() * 1e4).round() / 1e4;
        out.insert("angle".into(), serde_json::json!(angle));
    }
}

/// A layer or background blur's `radius` written `blur`, as a shadow names its
/// own: the word an agent carries over from the shadow beside it.
fn blur_radius(kind: &mut Map<String, Value>) {
    if matches!(
        kind.get("type").and_then(Value::as_str),
        Some("layer_blur" | "background_blur")
    ) && !kind.contains_key("radius")
        && let Some(r) = kind.remove("blur")
    {
        kind.insert("radius".into(), r);
    }
}

/// A noise or texture effect's short forms: `size` as one number for both axes,
/// and a noise's `colors` as hex and a one-colour noise as `color` alone, which
/// fades to that colour clear. Anything else is the model's own shape.
fn loosen_noise(kind: &mut Map<String, Value>) {
    if !matches!(
        kind.get("type").and_then(Value::as_str),
        Some("noise" | "texture")
    ) {
        return;
    }
    if let Some(Value::Number(n)) = kind.get("size") {
        let n = n.clone();
        kind.insert("size".into(), Value::Array(vec![Value::Number(n); 2]));
    }
    if !kind.contains_key("colors")
        && let Some(c) = kind.get("color").and_then(any_colour)
    {
        kind.remove("color");
        kind.insert(
            "colors".into(),
            serde_json::to_value([c, c.with_alpha(0.0)]).unwrap_or_default(),
        );
    }
    if let Some(Value::Array(colors)) = kind.get_mut("colors") {
        for c in colors.iter_mut() {
            if let Value::String(s) = c
                && let Some(colour) = hex_colour(s)
            {
                *c = serde_json::to_value(colour).unwrap_or_default();
            }
        }
    }
}

/// A noise or texture effect written in [`loosen_noise`]'s short forms where
/// they read back the same.
fn tighten_noise(item: &mut Value) {
    let Some(Value::Object(kind)) = item.get_mut("kind") else {
        return;
    };
    if !matches!(
        kind.get("type").and_then(Value::as_str),
        Some("noise" | "texture")
    ) {
        return;
    }
    if let Some(Value::Array(size)) = kind.get("size")
        && let [a, b] = size.as_slice()
        && a == b
    {
        let a = a.clone();
        kind.insert("size".into(), a);
    }
    let colors = kind
        .get("colors")
        .and_then(|v| serde_json::from_value::<[peniko::Color; 2]>(v.clone()).ok());
    let Some([from, to]) = colors else {
        return;
    };
    let one = to == from.with_alpha(0.0);
    match (nearest_hex_of(from), nearest_hex_of(to)) {
        (Some(f), _) if one => {
            kind.remove("colors");
            kind.insert("color".into(), Value::String(f));
        }
        (Some(f), Some(t)) => {
            kind.insert("colors".into(), serde_json::json!([f, t]));
        }
        _ => {}
    }
}

/// An effect's `blend` written by the label `get_node` writes ("Color burn"), as
/// the model's variant: inside the internally tagged effect, `settle` cannot
/// reach the word to put it right.
fn blend_by_label(effect: &mut Map<String, Value>) {
    if let Some(Value::String(s)) = effect.get("blend")
        && let Some(mode) = crate::node::BlendMode::ALL
            .into_iter()
            .find(|m| m.label() == s.as_str())
    {
        effect.insert(
            "blend".into(),
            serde_json::to_value(mode).unwrap_or_default(),
        );
    }
}

/// A path's geometry as SVG path data, under `svg` or `path`.
fn loosen_path(map: &mut Map<String, Value>) {
    let data = match (map.get("path"), map.get("svg")) {
        (Some(Value::String(s)), _) | (None, Some(Value::String(s))) => s.clone(),
        _ => return,
    };
    if let Ok(path) = kurbo::BezPath::from_svg(&data) {
        map.remove("svg");
        map.insert(
            "path".into(),
            serde_json::to_value(path).unwrap_or_default(),
        );
    }
}

/// Expand the short forms in `v`, the value of a parameter or field called `key`,
/// into the model's shapes. What is not a short form is left as it is.
pub(crate) fn loosen(key: &str, v: &mut Value) {
    loosen_in(key, v, &mut Vec::new());
}

/// [`loosen`], refused with the first short form written wrong: an opacity
/// outside 0–1, a sizing without a dimension its type has.
pub(crate) fn loosen_strict(key: &str, v: &mut Value) -> Result<(), String> {
    let mut errs = Vec::new();
    loosen_in(key, v, &mut errs);
    match errs.into_iter().next() {
        None => Ok(()),
        Some(why) => Err(why),
    }
}

/// [`loosen`], noting in `errs` what it could not expand because it was wrong.
fn loosen_in(key: &str, v: &mut Value, errs: &mut Vec<String>) {
    if is_chart_description(key, v) {
        return;
    }
    if let Value::String(s) = v
        && LENGTH_KEYS.contains(&key)
        && let Some(length) = css_length(s)
    {
        *v = length;
    }
    // A bare number, as a type panel writes one: px for spacing, a multiple of the
    // font size for a line height, as CSS reads a unitless one. Only these keys:
    // `offset` is also a gradient stop's.
    if let Value::Number(n) = v {
        let unit = match key {
            "letter_spacing" | "word_spacing" | "LetterSpacing" | "WordSpacing" => Some("Px"),
            "line_height" | "LineHeight" => Some("Em"),
            _ => None,
        };
        if let Some(unit) = unit {
            *v = serde_json::json!({ unit: n.clone() });
        }
    }
    match (key, &mut *v) {
        ("sizing", _) => loosen_sizing(v, errs),
        ("field", Value::Object(map)) if map.len() == 1 => loosen_field(v),
        ("padding", Value::Number(n)) => {
            let n = n.clone();
            *v = Value::Array(vec![Value::Number(n); 4]);
        }
        ("padding", Value::Array(sides)) if matches!(sides.len(), 2 | 3) => {
            // CSS's shorthand: [vertical, horizontal] or [top, horizontal, bottom].
            let [top, right, bottom] = match sides.as_slice() {
                [a, b] => [a.clone(), b.clone(), a.clone()],
                [a, b, c] => [a.clone(), b.clone(), c.clone()],
                _ => unreachable!(),
            };
            *v = Value::Array(vec![top, right.clone(), bottom, right]);
        }
        ("corner_radii", Value::Number(n)) => *v = corners(n.as_f64().unwrap_or(0.0)),
        ("Path", Value::String(s)) => *v = serde_json::json!({ "path": s.clone() }),
        // A geometry given as path data alone is a path's outline.
        ("geometry", Value::String(s)) => *v = serde_json::json!({ "Path": { "path": s.clone() } }),
        // And as a path's own fields, `{"path": …}` without the variant around them.
        ("geometry", Value::Object(map))
            if map.len() == 1 && (map.contains_key("path") || map.contains_key("svg")) =>
        {
            *v = serde_json::json!({ "Path": v.clone() });
        }
        _ => {}
    }
    if let Value::Object(map) = v {
        match key {
            "Rect" => {
                map.entry("corner_radii").or_insert_with(|| corners(0.0));
            }
            "Star" => {
                map.entry("points").or_insert(Value::from(5));
                map.entry("inner_ratio").or_insert(Value::from(0.382));
            }
            "Path" => {
                loosen_path(map);
                // A path patch carries its per-anchor radii; none is no rounding.
                map.entry("corner_radii")
                    .or_insert_with(|| Value::Array(Vec::new()));
            }
            "style" => complete_style(map),
            // A text style's value (`add_style`'s `{"text": {…}}`); a layer's
            // `Text` kind holds a `content`.
            "text" if !map.contains_key("content") => complete_style(map),
            "Flex" | "Grid" => {
                if let Some(gap) = map.remove("gap") {
                    map.entry("row_gap").or_insert_with(|| gap.clone());
                    map.entry("column_gap").or_insert(gap);
                }
                // The short names agents carry over from other tools' auto layout;
                // a grid's are ambiguous between items and content.
                for (short, field) in [("align", "align_items"), ("justify", "justify_content")] {
                    if key == "Flex"
                        && !map.contains_key(field)
                        && let Some(v) = map.remove(short)
                    {
                        map.insert(field.into(), v);
                    }
                }
                // Wrapping as a switch, as other tools' auto layout writes it.
                if key == "Flex"
                    && let Some(Value::Bool(on)) = map.get("wrap")
                {
                    let word = if *on { "Wrap" } else { "NoWrap" };
                    map.insert("wrap".into(), Value::String(word.into()));
                }
            }
            // A layout item's sizes as CSS writes them: a number of px, `"12px"`, `"50%"`.
            "item" => {
                for size in [
                    "width",
                    "height",
                    "min_width",
                    "min_height",
                    "max_width",
                    "max_height",
                    "basis",
                ] {
                    if let Some(size) = map.get_mut(size) {
                        loosen_inset(size);
                    }
                }
            }
            "insets" => {
                for side in ["top", "right", "bottom", "left"] {
                    if let Some(inset) = map.get_mut(side) {
                        loosen_inset(inset);
                    }
                }
            }
            "Gradient" => {
                for (k, d) in gradient_defaults() {
                    map.entry(k).or_insert(d);
                }
            }
            "Mesh" => loosen_mesh(map, errs),
            _ => {}
        }
        // A mesh brush under its lower-case name, as the short form writes it.
        if map.len() == 1
            && let Some(mesh) = map.remove("mesh")
        {
            map.insert("Mesh".into(), mesh);
            if let Some(Value::Object(inner)) = map.get_mut("Mesh") {
                loosen_mesh(inner, errs);
            }
        }
        // A tree layer's `corner_radius`, the name `set` takes, is its kind's corners,
        // the kind in any case and a frame by the alias `settle` takes too.
        let cornered = map
            .get("kind")
            .and_then(Value::as_object)
            .and_then(|k| {
                k.iter().find(|(v, _)| {
                    matches!(v.to_lowercase().as_str(), "rect" | "artboard" | "frame")
                })
            })
            .and_then(|(v, inner)| {
                (inner.is_object() && inner.get("corner_radii").is_none()).then(|| v.clone())
            });
        if let Some(variant) = cornered
            && let Some(r) = map.remove("corner_radius")
            && let Some(Value::Object(inner)) = map
                .get_mut("kind")
                .and_then(|k| k.get_mut(variant.as_str()))
        {
            inner.insert("corner_radii".into(), r);
        }
        if let Some(Value::String(name)) = map.get("corner")
            && let Some(k) = corner_index(name)
        {
            map.insert("corner".into(), Value::from(k));
        }
    }
    match v {
        Value::String(s) if COLOUR_KEYS.contains(&key) => {
            if let Some(c) = hex_colour(s) {
                *v = serde_json::to_value(c).unwrap_or_default();
            }
        }
        Value::Array(items) => {
            for item in items.iter_mut() {
                match key {
                    "fills" => loosen_paint(item, false, errs),
                    "strokes" => loosen_paint(item, true, errs),
                    "effects" => loosen_effect(item, errs),
                    "grids" => loosen_grid(item),
                    _ => {}
                }
                loosen_in("", item, errs);
            }
        }
        Value::Object(map) => {
            // A gradient stop's colour is the dynamic kind, not a plain one.
            if map.contains_key("offset")
                && let Some(c) = map
                    .get("color")
                    .and_then(Value::as_str)
                    .and_then(hex_colour)
            {
                let c = peniko::color::DynamicColor::from_alpha_color(c);
                map.insert("color".into(), serde_json::to_value(c).unwrap_or_default());
            }
            for (k, child) in map.iter_mut() {
                loosen_in(k, child, errs);
            }
            if key == "Text" {
                loosen_text_style(map);
                map.entry("sizing").or_insert_with(|| Value::from("Auto"));
            }
        }
        _ => {}
    }
}

/// A fill or stroke written short: a bare colour, a colour as its `brush`, or
/// without the fields a new one has. An opacity outside 0–1 is noted in `errs`.
fn loosen_paint(item: &mut Value, stroke: bool, errs: &mut Vec<String>) {
    if let Value::String(s) = item {
        let brush = std::mem::take(s);
        *item = serde_json::json!({ "brush": brush });
    }
    let Value::Object(map) = item else {
        return;
    };
    // A picture's read written bare, its `id` the picture's: under `paint`, as
    // `get_node` nests it, before the fill's own `id` is dropped below.
    if !map.contains_key("brush")
        && !map.contains_key("paint")
        && map.get("type").and_then(Value::as_str) == Some("Image")
    {
        let paint = std::mem::take(map);
        map.insert("paint".into(), Value::Object(paint));
    }
    // As `get_node` writes one: `{"id", "index", "paint": {"type": "Solid", …}}`.
    map.remove("id");
    map.remove("index");
    // As CSS and other tools write one: the colour under `color`, an `opacity`
    // folded into its alpha.
    if !map.contains_key("brush")
        && let Some(c) = map.remove("color")
    {
        map.insert("brush".into(), c);
    }
    // A bare colour under `paint`, the name `get_node` reads one under.
    if !map.contains_key("brush")
        && let Some(Value::String(_)) = map.get("paint")
        && let Some(c) = map.remove("paint")
    {
        map.insert("brush".into(), c);
    }
    // Bound to a variable by its id, as `bind_variable` names one: the brush
    // the snapshot's `bindings` stand for.
    if !map.contains_key("brush")
        && let Some(var) = map.remove("variable").or_else(|| map.remove("var"))
    {
        map.insert("brush".into(), serde_json::json!({ "var": var }));
    }
    if let Some(Value::String(s)) = map.get("brush")
        && let Some(c) = hex_colour(s)
        && let Some(o) = map.get("opacity")
        && let Some(o) = unit("opacity", o, errs)
        && let Some(c) = nearest_hex_of(c.multiply_alpha(o))
    {
        map.remove("opacity");
        map.insert("brush".into(), Value::String(c));
    }
    if let Some(Value::Object(paint)) = map.get("paint")
        && paint.get("type").and_then(Value::as_str) == Some("Solid")
        && let Some(c) = paint
            .get("color")
            .and_then(Value::as_str)
            .and_then(hex_colour)
        && let Some(alpha) = match paint.get("alpha") {
            Some(a) => unit("alpha", a, errs),
            None => Some(1.0),
        }
    {
        let c = c.multiply_alpha(alpha);
        map.remove("paint");
        let mut solid = Map::new();
        solid.insert("Solid".into(), serde_json::to_value(c).unwrap_or_default());
        map.insert("brush".into(), Value::Object(solid));
    }
    // A picture as `get_node` reads it: its id, fit, alpha, turn, tile scale and
    // crop written back as an image brush. What that form cannot carry is
    // refused, never dropped: an adjustment it read.
    let paint = match map.get("paint") {
        Some(Value::Object(p)) if p.get("type").and_then(Value::as_str) == Some("Image") => {
            Some(p.clone())
        }
        _ => None,
    };
    if let Some(p) = paint
        && let Some(id) = p.get("id").cloned()
    {
        map.remove("paint");
        // The read leaves an empty adjustment out, so any other key holds one.
        const READ: [&str; 8] = [
            "type",
            "id",
            "fit",
            "alpha",
            "pixel_size",
            "orient",
            "tile_scale",
            "crop",
        ];
        if let Some(k) = p.keys().find(|k| !READ.contains(&k.as_str())) {
            errs.push(format!(
                "an image read written back carries its id, `fit`, `alpha`, `orient`, \
                 `tile_scale` and `crop` only, not `{k}`: write the fill as \
                 `{{\"brush\": {{\"Image\": …}}}}`, as the error's example does"
            ));
        }
        let fit = match p.get("fit").map(|f| f.as_str().map(str::to_lowercase)) {
            None => "Fill".to_owned(),
            Some(Some(w)) if ["fill", "fit", "crop", "tile"].contains(&w.as_str()) => {
                let mut w = w;
                w[..1].make_ascii_uppercase();
                w
            }
            Some(w) => {
                errs.push(format!(
                    "an image read's `fit` is `fill`, `fit`, `crop` or `tile`, not {}",
                    w.map_or_else(|| "that".to_owned(), |w| format!("`{w}`"))
                ));
                "Fill".to_owned()
            }
        };
        let alpha = match p.get("alpha") {
            Some(a) => Value::from(unit("alpha", a, errs).unwrap_or(1.0)),
            None => Value::from(1.0),
        };
        let mut image = serde_json::json!({ "id": id, "fit": fit });
        for k in ["orient", "tile_scale"] {
            if let Some(v) = p.get(k) {
                image[k] = v.clone();
            }
        }
        // The read's `[x0, y0, x1, y1]`, as the model's rectangle.
        match p.get("crop") {
            None => {}
            Some(Value::Array(r)) if r.len() == 4 && r.iter().all(Value::is_number) => {
                image["crop"] =
                    serde_json::json!({ "x0": r[0], "y0": r[1], "x1": r[2], "y1": r[3] });
            }
            Some(_) => errs.push("an image read's `crop` is `[x0, y0, x1, y1]`".into()),
        }
        map.insert(
            "brush".into(),
            serde_json::json!({ "Image": {
                "image": image,
                "sampler": { "alpha": alpha, "quality": "Medium", "x_extend": "Pad", "y_extend": "Pad" },
            } }),
        );
    }
    if let Some(Value::String(s)) = map.get("brush") {
        let mut solid = Map::new();
        solid.insert("Solid".into(), Value::String(s.clone()));
        map.insert("brush".into(), Value::Object(solid));
    }
    // A pattern short: `{"pattern": {"source", "gap": [x, y], "layout":
    // "offset_rows", "offset", "scale", "origin": [x, y], "opacity"}}`, the
    // layout by its word with its offset beside it.
    if !map.contains_key("brush")
        && let Some(Value::Object(mut p)) = map.remove("pattern")
    {
        let offset = p.remove("offset");
        if let Some(Value::String(layout)) = p.get("layout") {
            let v = match snake(layout).as_str() {
                "offset_rows" => serde_json::json!({
                    "offset_rows": { "offset": offset.clone().unwrap_or(Value::from(0.5)) }
                }),
                other => {
                    if offset.is_some() {
                        errs.push(
                            "a pattern's `offset` needs `\"layout\": \"offset_rows\"`".into(),
                        );
                    }
                    Value::String(other.to_owned())
                }
            };
            p.insert("layout".into(), v);
        } else if offset.is_some() {
            errs.push("a pattern's `offset` needs `\"layout\": \"offset_rows\"`".into());
        }
        map.insert("brush".into(), serde_json::json!({ "Pattern": p }));
    }
    // A width per side, as CSS's `border-width` takes one: the stroke's `sides`,
    // a side left out none, its own width the widest.
    if stroke
        && !map.contains_key("sides")
        && let Some(Value::Object(per)) = map.get("width")
    {
        const SIDES: [&str; 4] = ["top", "right", "bottom", "left"];
        if per.keys().all(|k| SIDES.contains(&k.as_str())) {
            let widths: Map<String, Value> = SIDES
                .iter()
                .map(|s| {
                    (
                        (*s).to_owned(),
                        per.get(*s).cloned().unwrap_or(Value::from(0.0)),
                    )
                })
                .collect();
            let widest = widths
                .values()
                .filter_map(Value::as_f64)
                .fold(0.0, f64::max);
            map.insert("sides".into(), serde_json::json!({ "Custom": widths }));
            map.insert("width".into(), Value::from(widest));
        }
    }
    if stroke {
        for (k, d) in stroke_defaults() {
            map.entry(k).or_insert(d);
        }
    } else {
        map.entry("visible").or_insert(Value::Bool(true));
    }
}

/// A mesh written short, `{"rows", "cols", "colours": […]}`: an even grid whose
/// points take the colours (hex or the model's shape) row by row. A list of the
/// wrong length or an unreadable colour is noted in `errs`.
fn loosen_mesh(map: &mut Map<String, Value>, errs: &mut Vec<String>) {
    if map.contains_key("points") || !map.contains_key("colours") {
        return;
    }
    let count = |k: &str| map.get(k).and_then(Value::as_u64).map(|n| n as usize);
    let (Some(rows), Some(cols)) = (count("rows"), count("cols")) else {
        errs.push("a mesh's `rows` and `cols` are whole numbers".into());
        return;
    };
    if !crate::mesh::LINES.contains(&rows) || !crate::mesh::LINES.contains(&cols) {
        errs.push(format!(
            "a mesh has {} to {} lines each way",
            crate::mesh::LINES.start(),
            crate::mesh::LINES.end()
        ));
        return;
    }
    let colours: Option<Vec<peniko::Color>> = match map.get("colours") {
        Some(Value::Array(list)) => list.iter().map(any_colour).collect(),
        _ => None,
    };
    let Some(colours) = colours.filter(|c| c.len() == rows * cols) else {
        errs.push(format!(
            "a {rows} × {cols} mesh's `colours` are {} colours, row by row",
            rows * cols
        ));
        return;
    };
    let mesh = crate::mesh::MeshGradient::grid(rows, cols, |u, v| {
        let (c, r) = (
            (u * (cols - 1) as f64).round() as usize,
            (v * (rows - 1) as f64).round() as usize,
        );
        colours[r * cols + c]
    });
    map.remove("colours");
    if let Ok(Value::Array(points)) = serde_json::to_value(&mesh.points) {
        map.insert("points".into(), Value::Array(points));
    }
}

/// A mesh in its short form when it is an even grid with straight edges, as
/// [`loosen_mesh`] reads back.
fn tighten_mesh(map: &mut Map<String, Value>) {
    let Ok(mesh) = serde_json::from_value::<crate::mesh::MeshGradient>(Value::Object(map.clone()))
    else {
        return;
    };
    let even =
        crate::mesh::MeshGradient::grid(mesh.rows, mesh.cols, |_, _| peniko::Color::TRANSPARENT);
    let same_shape = mesh.points.len() == even.points.len()
        && mesh
            .points
            .iter()
            .zip(&even.points)
            .all(|(p, q)| p.at == q.at && p.handles == q.handles);
    let hexes: Option<Vec<Value>> = mesh
        .points
        .iter()
        .map(|p| nearest_hex_of(p.colour).map(Value::String))
        .collect();
    if let (true, Some(hexes)) = (same_shape, hexes) {
        map.remove("points");
        map.insert("colours".into(), Value::Array(hexes));
    }
}

/// A text kind's `style`, given or not, completed from the default style.
fn loosen_text_style(text: &mut Map<String, Value>) {
    let style = text
        .entry("style")
        .or_insert_with(|| Value::Object(Map::new()));
    if let Value::Object(style) = style {
        complete_style(style);
    }
}

/// The axis a layout grid's `axis` names, in any case and either number; the
/// columns when it has none. `None` for any other word, which is left for serde
/// to refuse rather than read as either axis.
fn grid_axis(map: &Map<String, Value>) -> Option<crate::container::grid::GridAxis> {
    use crate::container::grid::GridAxis;
    let Some(axis) = map.get("axis") else {
        return Some(GridAxis::Columns);
    };
    match axis.as_str().map(str::to_lowercase).as_deref() {
        Some("rows" | "row") => Some(GridAxis::Rows),
        Some("columns" | "column") => Some(GridAxis::Columns),
        _ => None,
    }
}

/// A new grid on `axis`, in the shape [`tighten`] writes, colour as hex.
fn grid_default(axis: crate::container::grid::GridAxis) -> Map<String, Value> {
    let mut v =
        serde_json::to_value(crate::container::grid::LayoutGrid::new(axis)).unwrap_or_default();
    tighten("", &mut v);
    match v {
        Value::Object(map) => map,
        _ => Map::new(),
    }
}

/// A layout grid given in part, completed with what a new grid on its axis has.
fn loosen_grid(item: &mut Value) {
    let Value::Object(map) = item else {
        return;
    };
    let axis = grid_axis(map);
    for (k, d) in grid_default(axis.unwrap_or_default()) {
        match k.as_str() {
            "axis" => {
                if axis.is_some() {
                    map.insert(k, d);
                }
            }
            _ => {
                map.entry(k).or_insert(d);
            }
        }
    }
}

/// A layout grid with the fields a new one on its axis has left out.
fn tighten_grid(item: &mut Value) {
    let Value::Object(map) = item else {
        return;
    };
    let Some(axis) = grid_axis(map) else {
        return;
    };
    for (k, d) in grid_default(axis) {
        if k != "axis" && map.get(&k) == Some(&d) {
            map.remove(&k);
        }
    }
}

/// A text style given in part, completed with the default style's fields that
/// every style must have.
fn complete_style(style: &mut Map<String, Value>) {
    let Value::Object(default) =
        serde_json::to_value(crate::typography::TextStyle::default()).unwrap_or_default()
    else {
        return;
    };
    for k in ["font_family", "font_size", "weight", "italic"] {
        if let Some(d) = default.get(k) {
            style.entry(k).or_insert_with(|| d.clone());
        }
    }
}

/// Whether `v`, under `key`, is a tree layer's chart description (it holds a
/// `table`, which a chart style's options do not): written and read in the
/// model's own form, since its fields share names with a layer's (`padding`)
/// that the short forms would read as a layer's.
fn is_chart_description(key: &str, v: &Value) -> bool {
    key == "chart" && v.get("table").is_some()
}

/// Write `v`, the value of a field called `key`, in the short forms wherever
/// [`loosen`] reads them back to the same value.
pub(crate) fn tighten(key: &str, v: &mut Value) {
    if is_chart_description(key, v) {
        return;
    }
    match v {
        Value::Array(items) => {
            for item in items.iter_mut() {
                tighten("", item);
                match key {
                    "fills" => tighten_paint(item, false),
                    "strokes" => tighten_paint(item, true),
                    "grids" => tighten_grid(item),
                    "effects" => {
                        tighten_noise(item);
                        tighten_ramp(item);
                    }
                    _ => {}
                }
            }
        }
        Value::Object(map) => {
            for (k, child) in map.iter_mut() {
                tighten(k, child);
            }
            if LENGTH_KEYS.contains(&key)
                && map.len() == 1
                && let Some((unit, Value::Number(n))) = map.iter().next()
                && let (Some(n), Some(suffix)) = (
                    n.as_f64(),
                    match unit.as_str() {
                        "Px" => Some("px"),
                        "Em" => Some("em"),
                        _ => None,
                    },
                )
            {
                *v = Value::String(format!("{n}{suffix}"));
                return;
            }
            if key == "corner_radii"
                && map.len() == 4
                && let Some(r) = map.get("top_left").and_then(Value::as_f64)
                && ["top_right", "bottom_right", "bottom_left"]
                    .iter()
                    .all(|k| map.get(*k).and_then(Value::as_f64) == Some(r))
            {
                *v = Value::from(r);
                return;
            }
            // A line's or an arc's end as `[x, y]`, which serde reads as the point.
            if key == "end"
                && map.len() == 2
                && let (Some(x), Some(y)) = (
                    map.get("x").and_then(Value::as_f64),
                    map.get("y").and_then(Value::as_f64),
                )
            {
                *v = serde_json::json!([x, y]);
                return;
            }
            if key == "Path"
                && let Some(path) = map.get("path")
                && let Ok(bez) = serde_json::from_value::<kurbo::BezPath>(path.clone())
                && kurbo::BezPath::from_svg(&bez.to_svg()).is_ok_and(|back| back == bez)
            {
                map.insert("path".into(), Value::String(bez.to_svg()));
            }
            if COLOUR_KEYS.contains(&key)
                && map.len() == 1
                && let Some(Value::Array(components)) = map.get("components")
                && let Some(hex) = nearest_hex(components)
            {
                *v = Value::String(hex);
                return;
            }
            if key == "Gradient" {
                tighten_gradient(map);
            }
            if key == "Mesh" {
                tighten_mesh(map);
            }
            if key == "insets" {
                for side in ["top", "right", "bottom", "left"] {
                    if let Some(inset) = map.get_mut(side)
                        && let Some(n) = inset
                            .get("Px")
                            .filter(|_| inset.as_object().is_some_and(|o| o.len() == 1))
                    {
                        *inset = n.clone();
                    }
                }
            }
            if key == "Text"
                && let Some(Value::Object(style)) = map.get_mut("style")
                && style.get("italic") == Some(&Value::Bool(false))
            {
                style.remove("italic");
            }
        }
        _ => {}
    }
}

/// A fill or stroke in its short form: the brush as a bare colour, the fields a
/// new one has left out, and a shown solid fill as the colour alone.
fn tighten_paint(item: &mut Value, stroke: bool) {
    let Value::Object(map) = item else {
        return;
    };
    if let Some(Value::Object(brush)) = map.get("brush")
        && brush.len() == 1
        && let Some(Value::String(hex)) = brush.get("Solid")
    {
        let hex = hex.clone();
        map.insert("brush".into(), Value::String(hex));
    }
    if stroke {
        for (k, d) in stroke_defaults() {
            if map.get(k) == Some(&d) {
                map.remove(k);
            }
        }
    } else if map.get("visible") == Some(&Value::Bool(true)) {
        map.remove("visible");
    }
    if !stroke
        && map.len() == 1
        && let Some(Value::String(hex)) = map.get("brush")
    {
        *item = Value::String(hex.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pattern fill written short reads as the model's pattern: gap and origin
    /// as pairs, the layout by its word with its offset beside it.
    ///
    /// flip: `loosen_paint` leaving the layout's word as written → fails at
    /// "reads as a fill".
    #[test]
    fn a_pattern_fill_written_short_reads_back() {
        let source = crate::NodeId::NOWHERE;
        let mut v = serde_json::json!([{ "pattern": {
            "source": serde_json::to_value(source).unwrap(),
            "gap": [12, 8],
            "layout": "offset_rows",
            "offset": 0.25,
            "origin": [3, 4],
        } }]);
        loosen("fills", &mut v);
        let fills: Vec<crate::Fill> = serde_json::from_value(v).expect("reads as a fill");
        let Some(crate::Brush::Pattern(p)) = fills[0].brush.literal() else {
            panic!("a pattern: {fills:?}");
        };
        assert_eq!(p.gap, kurbo::Vec2::new(12.0, 8.0));
        assert_eq!(p.origin, kurbo::Point::new(3.0, 4.0));
        assert_eq!(
            p.layout,
            crate::pattern::PatternLayout::OffsetRows { offset: 0.25 }
        );
    }

    /// A stray key inside a pattern is refused, though the untagged brush
    /// buffers it out of `serde_ignored`'s sight.
    /// flip: `unseen_field` without its `Pattern` arm → fails at "refused".
    #[test]
    fn a_stray_key_in_a_pattern_is_refused() {
        let source = serde_json::to_value(crate::NodeId::NOWHERE).unwrap();
        let v = serde_json::json!([{ "brush": { "Pattern": { "source": source, "spacing": 4 } },
                                      "visible": true }]);
        let err = crate::verbs::read_model::<Vec<crate::Fill>>(&v).expect_err("refused");
        assert!(err.contains("spacing"), "{err}");
    }

    /// An sRGB colour between two bytes is written as the nearest hex, and one
    /// outside 0–1 keeps its floats.
    ///
    /// flip: `nearest_hex` refusing a colour that does not read back exactly →
    /// fails at "the nearest byte".
    #[test]
    fn an_srgb_colour_is_written_as_its_nearest_hex() {
        let between =
            serde_json::json!({ "components": [0.101_960_78_f64, 0.461_176_34_f64, 1.0, 1.0] });
        let mut v = between;
        tighten("Solid", &mut v);
        assert_eq!(v, serde_json::json!("#1a76ff"), "the nearest byte");
        let wide = serde_json::json!({ "components": [1.2, 0.5, 0.0, 1.0] });
        let mut v = wide.clone();
        tighten("Solid", &mut v);
        assert_eq!(v, wide, "past sRGB stays as it is");
    }

    /// A noise is written in its short forms, one `color` and one `size` for a
    /// default one and hex `colors` for two, and each reads back as it was, the
    /// effect whole or its kind alone.
    ///
    /// flip: `tighten_noise`'s one-colour test reading `to == from` → fails at
    /// the default's `color`; `loosen_effect` folding a lone noise kind's
    /// `opacity` → fails at "the kind written alone".
    #[test]
    fn a_noise_is_written_short_and_reads_back() {
        let two = crate::Noise {
            size: [2.0, 3.0],
            colors: [
                peniko::Color::from_rgba8(255, 0, 0, 255),
                peniko::Color::from_rgba8(0, 0, 255, 128),
            ],
            ..crate::Noise::default()
        };
        for (noise, short) in [
            (
                crate::Noise::default(),
                serde_json::json!({ "type": "noise", "size": 1.0, "seed": 1, "opacity": 0.3,
                                    "color": "#00000066" }),
            ),
            (
                two,
                serde_json::json!({ "type": "noise", "size": [2.0, 3.0], "seed": 1,
                                    "opacity": 0.3, "colors": ["#ff0000", "#0000ff80"] }),
            ),
        ] {
            let effect = crate::Effect::new(crate::EffectKind::Noise(noise));
            let mut v = serde_json::json!([serde_json::to_value(&effect).unwrap()]);
            tighten("effects", &mut v);
            let kind = &v[0]["kind"];
            for (k, want) in short.as_object().unwrap() {
                assert_eq!(&kind[k], want, "{k} in {kind}");
            }
            let mut alone = serde_json::json!([kind.clone()]);
            loosen("effects", &mut v);
            let back: Vec<crate::Effect> = serde_json::from_value(v).expect("reads back");
            assert_eq!(back[0].kind, effect.kind);
            loosen("effects", &mut alone);
            let back: Vec<crate::Effect> = serde_json::from_value(alone).expect("reads back");
            assert_eq!(back[0].kind, effect.kind, "the kind written alone");
        }
    }

    /// A texture's square grain is written as one `size` and reads back, and a
    /// bare `{"type": "texture"}` reads as the default.
    ///
    /// flip: `loosen_noise` checking for `"noise"` alone → fails at "reads back".
    #[test]
    fn a_texture_is_written_short_and_reads_back() {
        let effect = crate::Effect::new(crate::EffectKind::Texture(crate::Texture::default()));
        let mut v = serde_json::json!([serde_json::to_value(&effect).unwrap()]);
        tighten("effects", &mut v);
        assert_eq!(v[0]["kind"]["size"], serde_json::json!(2.0), "{v}");
        loosen("effects", &mut v);
        let back: Vec<crate::Effect> = serde_json::from_value(v).expect("reads back");
        assert_eq!(back[0].kind, effect.kind);
        let mut bare = serde_json::json!([{ "type": "texture" }]);
        loosen("effects", &mut bare);
        let back: Vec<crate::Effect> = serde_json::from_value(bare).expect("a bare kind reads");
        assert_eq!(back[0].kind, effect.kind);
    }

    /// A progressive blur written as the MCP shows it, `angle`, `end` and `ease`,
    /// reads as the framed ramp, and a framed ramp is written back that way; ends
    /// the angle cannot place stay as points.
    ///
    /// flip: `tighten_ramp` leaving the ends → fails at the written shape.
    #[test]
    fn a_progressive_blur_reads_and_writes_its_angle() {
        let mut short = serde_json::json!([{
            "type": "background_blur",
            "radius": 24,
            "ramp": { "end": 0, "angle": 90, "ease": "Ease in and out" },
        }]);
        loosen("effects", &mut short);
        let read: Vec<crate::Effect> = serde_json::from_value(short).expect("reads");
        let want = crate::EffectKind::BackgroundBlur {
            radius: 24.0,
            ramp: Some(crate::effect::BlurRamp::down(0.0)),
        };
        assert_eq!(read[0].kind, want);
        let mut v = serde_json::json!([serde_json::to_value(&read[0]).unwrap()]);
        tighten("effects", &mut v);
        assert_eq!(
            v[0]["kind"]["ramp"],
            serde_json::json!({ "end": 0.0, "angle": 90.0, "ease": "smooth" })
        );
        let mut odd = read[0].clone();
        if let Some((_, Some(r))) = odd.kind.blur_mut() {
            r.to = crate::kurbo::Point::new(0.9, 0.4);
        }
        let mut v = serde_json::json!([serde_json::to_value(&odd).unwrap()]);
        tighten("effects", &mut v);
        assert!(v[0]["kind"]["ramp"].get("angle").is_none(), "{v}");
        loosen("effects", &mut v);
        let back: Vec<crate::Effect> = serde_json::from_value(v).expect("reads back");
        assert_eq!(back[0].kind, odd.kind);
    }

    /// An ease word that names neither ease is refused, never read as Smooth.
    ///
    /// flip: `loosen_ramp` writing `smooth` for any other word → fails at "refused".
    #[test]
    fn a_misspelt_ease_is_refused() {
        let mut v = serde_json::json!([{
            "type": "layer_blur",
            "radius": 8,
            "ramp": { "end": 0, "angle": 90, "ease": "bounce" },
        }]);
        loosen("effects", &mut v);
        assert!(
            serde_json::from_value::<Vec<crate::Effect>>(v).is_err(),
            "refused"
        );
    }
}
