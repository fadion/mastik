//! A JSON Schema checker for the published schemas a foreign file is held to:
//! Sketch's file format (draft-07) and Figma's REST API (OpenAPI 3.1). It knows
//! the keywords those two use and nothing more; a keyword it does not know is
//! ignored, so a new schema needs its keywords checked against `check`'s arms.
//!
//! `oneOf` is read as `anyOf`: both schemas use it to pick a layer or a node by
//! its tag (`_class`, `type`), where at most one branch can match anyway.
//! `mastik-export`'s tests include this file by path.

use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeSet, HashMap};
use std::sync::Mutex;

/// What a check holds a value to, beyond what the schema says.
#[derive(Clone, Copy, Debug)]
pub struct Rules {
    /// Hold `required`. Off for a hand-written fixture, which names only what
    /// its test reads.
    pub required: bool,
    /// Refuse a key no schema level names, even where the schema leaves objects
    /// open: a misspelt or invented key is what a fixture gets wrong.
    pub closed: bool,
}

pub struct Schema {
    doc: Value,
    patterns: Mutex<HashMap<String, Regex>>,
}

impl Schema {
    pub fn parse(text: &str) -> Self {
        Self {
            doc: serde_json::from_str(text).expect("the schema is JSON"),
            patterns: Mutex::default(),
        }
    }

    /// Every way `value` breaks the schema at the JSON pointer `at` (`""` for the
    /// root), each as `<path in value>: <what>`.
    pub fn check(&self, at: &str, value: &Value, rules: Rules) -> Vec<String> {
        let schema = self
            .doc
            .pointer(at)
            .unwrap_or_else(|| panic!("no schema at {at:?}"));
        let mut errs = Vec::new();
        self.walk(schema, value, "", rules, true, &mut errs);
        errs
    }

    fn resolve<'a>(&'a self, s: &'a Value) -> &'a Value {
        let mut s = s;
        while let Some(r) = s.get("$ref").and_then(Value::as_str) {
            let pointer = r
                .strip_prefix('#')
                .unwrap_or_else(|| panic!("only local refs are read: {r}"));
            s = self
                .doc
                .pointer(pointer)
                .unwrap_or_else(|| panic!("unresolved ref {r}"));
        }
        s
    }

    /// `s` and every `allOf` level under it, refs followed.
    fn levels<'a>(&'a self, s: &'a Value, out: &mut Vec<&'a Value>) {
        let s = self.resolve(s);
        out.push(s);
        for b in s
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.levels(b, out);
        }
    }

    /// `closed_here` is false for an `allOf` branch: its parent checks the
    /// object's keys against every branch's properties at once.
    fn walk(
        &self,
        s: &Value,
        v: &Value,
        path: &str,
        rules: Rules,
        closed_here: bool,
        errs: &mut Vec<String>,
    ) {
        let s = self.resolve(s);
        if let Some(b) = s.as_bool() {
            if !b {
                errs.push(format!("{path}: nothing is allowed here"));
            }
            return;
        }
        if let Some(t) = s.get("type")
            && !type_ok(t, v)
        {
            errs.push(format!("{path}: {} is not of type {t}", kind(v)));
            return;
        }
        if let Some(c) = s.get("const")
            && !same(c, v)
        {
            errs.push(format!("{path}: {v} is not {c}"));
        }
        if let Some(e) = s.get("enum").and_then(Value::as_array)
            && !e.iter().any(|c| same(c, v))
        {
            errs.push(format!(
                "{path}: {v} is not one of {}",
                Value::from(e.clone())
            ));
        }
        if let Some(n) = v.as_f64() {
            if let Some(m) = s.get("minimum").and_then(Value::as_f64)
                && n < m
            {
                errs.push(format!("{path}: {n} is below {m}"));
            }
            if let Some(m) = s.get("maximum").and_then(Value::as_f64)
                && n > m
            {
                errs.push(format!("{path}: {n} is above {m}"));
            }
            if let Some(m) = s.get("exclusiveMinimum").and_then(Value::as_f64)
                && n <= m
            {
                errs.push(format!("{path}: {n} is not above {m}"));
            }
        }
        if let (Some(p), Some(text)) = (s.get("pattern").and_then(Value::as_str), v.as_str())
            && !self.matches(p, text)
        {
            errs.push(format!("{path}: {text:?} does not match {p}"));
        }
        if let Some(a) = v.as_array() {
            if let Some(m) = s.get("minItems").and_then(Value::as_u64)
                && (a.len() as u64) < m
            {
                errs.push(format!("{path}: {} items, fewer than {m}", a.len()));
            }
            if let Some(m) = s.get("maxItems").and_then(Value::as_u64)
                && (a.len() as u64) > m
            {
                errs.push(format!("{path}: {} items, more than {m}", a.len()));
            }
            if let Some(item) = s.get("items") {
                for (i, x) in a.iter().enumerate() {
                    self.walk(item, x, &format!("{path}/{i}"), rules, true, errs);
                }
            }
        }
        for b in s
            .get("allOf")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            self.walk(b, v, path, rules, false, errs);
        }
        for key in ["oneOf", "anyOf"] {
            if let Some(branches) = s.get(key).and_then(Value::as_array) {
                self.any_of(branches, v, path, rules, errs);
            }
        }
        if let Some(o) = v.as_object() {
            self.object(s, o, path, rules, closed_here, errs);
        }
    }

    fn object(
        &self,
        s: &Value,
        o: &Map<String, Value>,
        path: &str,
        rules: Rules,
        closed_here: bool,
        errs: &mut Vec<String>,
    ) {
        if let Some(props) = s.get("properties").and_then(Value::as_object) {
            for (k, ps) in props {
                if let Some(x) = o.get(k) {
                    self.walk(ps, x, &format!("{path}/{k}"), rules, true, errs);
                }
            }
        }
        if let Some(names) = s.get("propertyNames") {
            for k in o.keys() {
                let mut e = Vec::new();
                self.walk(names, &Value::String(k.clone()), path, rules, true, &mut e);
                if !e.is_empty() {
                    errs.push(format!("{path}: key {k:?} is not a name the schema allows"));
                }
            }
        }
        let patterns = s.get("patternProperties").and_then(Value::as_object);
        for (p, ps) in patterns.into_iter().flatten() {
            for (k, x) in o {
                if self.matches(p, k) {
                    self.walk(ps, x, &format!("{path}/{k}"), rules, true, errs);
                }
            }
        }
        if rules.required {
            for k in s
                .get("required")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let k = k.as_str().unwrap_or_default();
                if !o.contains_key(k) {
                    errs.push(format!("{path}: misses required {k:?}"));
                }
            }
        }
        if !closed_here {
            return;
        }
        let mut levels = Vec::new();
        self.levels(s, &mut levels);
        let known: BTreeSet<&str> = levels
            .iter()
            .filter_map(|l| l.get("properties").and_then(Value::as_object))
            .flat_map(|p| p.keys().map(String::as_str))
            .collect();
        let extra = levels.iter().find_map(|l| l.get("additionalProperties"));
        // A level that picks among branches leaves the keys to its branches.
        let picks = levels
            .iter()
            .any(|l| l.get("oneOf").is_some() || l.get("anyOf").is_some());
        let patterned = |k: &str| {
            levels
                .iter()
                .filter_map(|l| l.get("patternProperties").and_then(Value::as_object))
                .any(|ps| ps.keys().any(|p| self.matches(p, k)))
        };
        for (k, x) in o {
            if known.contains(k.as_str()) || patterned(k) {
                continue;
            }
            match extra {
                Some(Value::Bool(false)) => errs.push(format!("{path}: unknown key {k:?}")),
                Some(Value::Bool(true)) => {}
                Some(es) => self.walk(es, x, &format!("{path}/{k}"), rules, true, errs),
                None if rules.closed && !picks => {
                    errs.push(format!("{path}: unknown key {k:?}"));
                }
                None => {}
            }
        }
    }

    /// A value must pass one branch. A branch its tags pick (a `const` or
    /// one-value `enum` property it carries) is the only kind it may pass, so a
    /// loose branch with no tag cannot wave through a value tagged for another;
    /// when it fails the one it picks, that branch says why.
    fn any_of(
        &self,
        branches: &[Value],
        v: &Value,
        path: &str,
        rules: Rules,
        errs: &mut Vec<String>,
    ) {
        let picked: Vec<&Value> = branches.iter().filter(|b| self.tags_match(b, v)).collect();
        let eligible: Vec<&Value> = if picked.is_empty() {
            branches.iter().collect()
        } else {
            picked.clone()
        };
        let mut tagged = Vec::new();
        for b in eligible {
            let mut e = Vec::new();
            self.walk(b, v, path, rules, true, &mut e);
            if e.is_empty() {
                return;
            }
            if !picked.is_empty() {
                tagged.push(e);
            }
        }
        match tagged.len() {
            1 => errs.append(&mut tagged.remove(0)),
            n => {
                let tag = |k: &str| v.get(k).map(|t| format!(" {k}={t}")).unwrap_or_default();
                errs.push(format!(
                    "{path}: passes none of {} branches ({n} by tag){}{}",
                    branches.len(),
                    tag("_class"),
                    tag("type"),
                ));
            }
        }
    }

    fn tags_match(&self, b: &Value, v: &Value) -> bool {
        let Some(o) = v.as_object() else {
            return true;
        };
        let mut levels = Vec::new();
        self.levels(b, &mut levels);
        let mut any = false;
        for l in levels {
            for (k, ps) in l
                .get("properties")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let ps = self.resolve(ps);
                let tag = ps.get("const").or_else(|| {
                    ps.get("enum")
                        .and_then(Value::as_array)
                        .filter(|e| e.len() == 1)
                        .map(|e| &e[0])
                });
                if let (Some(tag), Some(x)) = (tag, o.get(k)) {
                    if !same(tag, x) {
                        return false;
                    }
                    any = true;
                }
            }
        }
        any
    }

    fn matches(&self, pattern: &str, text: &str) -> bool {
        let mut cache = self.patterns.lock().expect("no check panicked holding it");
        let re = cache.entry(pattern.to_owned()).or_insert_with(|| {
            Regex::new(&literal_braces(pattern))
                .unwrap_or_else(|e| panic!("pattern {pattern}: {e}"))
        });
        re.is_match(text)
    }
}

/// A schema pattern is ECMA-262, where a `{` that does not open a repetition
/// (`{2}`, `{2,}`, `{2,4}`) is a literal; the `regex` crate refuses one bare.
fn literal_braces(pattern: &str) -> String {
    let repeat = Regex::new(r"^\{\d+(,\d*)?\}").expect("a valid pattern");
    let mut out = String::with_capacity(pattern.len());
    let mut escaped = false;
    for (i, c) in pattern.char_indices() {
        if c == '{' && !escaped && !repeat.is_match(&pattern[i..]) {
            out.push('\\');
        }
        escaped = c == '\\' && !escaped;
        out.push(c);
    }
    out
}

fn type_ok(t: &Value, v: &Value) -> bool {
    match t {
        Value::Array(ts) => ts.iter().any(|t| type_ok(t, v)),
        Value::String(t) => match t.as_str() {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "null" => v.is_null(),
            "number" => v.is_number(),
            "integer" => v.as_f64().is_some_and(|n| n.fract() == 0.0),
            other => panic!("unknown type {other}"),
        },
        _ => panic!("type is a string or a list"),
    }
}

/// Equal as JSON Schema compares: `1` and `1.0` are the same number.
fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

fn kind(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// The checker itself: each keyword it claims refuses what it should.
#[cfg(test)]
mod tests {
    use super::{Rules, Schema};
    use serde_json::json;

    const STRICT: Rules = Rules {
        required: true,
        closed: false,
    };
    const LOOSE: Rules = Rules {
        required: false,
        closed: true,
    };

    fn schema() -> Schema {
        Schema::parse(
            &json!({
                "definitions": {
                    "Rect": { "type": "object", "additionalProperties": false,
                        "required": ["_class", "w"],
                        "properties": {
                            "_class": { "const": "rect" },
                            "w": { "type": "number", "minimum": 0 },
                            "id": { "type": "string", "pattern": "^[0-9A-F]{4}$" },
                        } },
                    "Oval": { "allOf": [
                        { "type": "object", "properties": { "type": { "enum": ["OVAL"] } } },
                        { "properties": { "n": { "type": "integer" },
                            "tags": { "type": "array", "items": { "type": "string" }, "maxItems": 2 } } },
                    ] },
                    "Layer": { "oneOf": [
                        { "$ref": "#/definitions/Rect" }, { "$ref": "#/definitions/Oval" },
                    ] },
                },
            })
            .to_string(),
        )
    }

    #[test]
    fn each_keyword_refuses_what_it_should() {
        let s = schema();
        let at = "/definitions/Layer";
        let ok = json!({ "_class": "rect", "w": 3.0, "id": "00AF" });
        assert!(s.check(at, &ok, STRICT).is_empty());
        for (bad, says) in [
            (json!({ "_class": "rect", "w": -1 }), "below"),
            (json!({ "_class": "rect", "w": "3" }), "not of type"),
            (json!({ "_class": "rect" }), "misses required"),
            (json!({ "_class": "rect", "w": 1, "h": 2 }), "unknown key"),
            (
                json!({ "_class": "rect", "w": 1, "id": "00af" }),
                "does not match",
            ),
        ] {
            let errs = s.check(at, &bad, STRICT);
            assert!(errs.iter().any(|e| e.contains(says)), "{bad}: {errs:?}");
        }
    }

    /// An `allOf` node's keys are known across its branches; `closed` refuses
    /// any other, and the tag-picked branch explains a failure.
    #[test]
    fn closed_rules_know_keys_across_all_of() {
        let s = schema();
        let at = "/definitions/Layer";
        assert!(
            s.check(at, &json!({ "type": "OVAL", "n": 2, "tags": ["a"] }), LOOSE)
                .is_empty()
        );
        for (bad, says) in [
            (json!({ "type": "OVAL", "nn": 2 }), "unknown key \"nn\""),
            (json!({ "type": "OVAL", "n": 2.5 }), "not of type"),
            (
                json!({ "type": "OVAL", "tags": ["a", "b", "c"] }),
                "more than 2",
            ),
            (json!({ "type": "OVAL", "tags": [1] }), "/tags/0"),
        ] {
            let errs = s.check(at, &bad, LOOSE);
            assert!(errs.iter().any(|e| e.contains(says)), "{bad}: {errs:?}");
        }
        // Keys named by pattern, each name held to `propertyNames`.
        let map = Schema::parse(
            &json!({ "type": "object", "additionalProperties": false,
                "propertyNames": { "pattern": "^[A-F]+$" },
                "patternProperties": { "^.*$": { "type": "number", "exclusiveMinimum": 0 } } })
            .to_string(),
        );
        assert!(map.check("", &json!({ "AB": 1 }), STRICT).is_empty());
        for (bad, says) in [
            (json!({ "ab": 1 }), "not a name"),
            (json!({ "AB": "1" }), "not of type"),
            (json!({ "AB": 0 }), "not above 0"),
        ] {
            let errs = map.check("", &bad, STRICT);
            assert!(errs.iter().any(|e| e.contains(says)), "{bad}: {errs:?}");
        }
        // A `{` that opens no repetition is a literal, as in Sketch's points.
        let point = Schema::parse(r#"{ "type": "string", "pattern": "^{-?\\d+, -?\\d+}$" }"#);
        assert!(point.check("", &json!("{1, -2}"), STRICT).is_empty());
        assert!(!point.check("", &json!("1, -2"), STRICT).is_empty());
        // Without `closed`, an open object takes any key.
        let open = Rules {
            required: false,
            closed: false,
        };
        assert!(
            s.check(at, &json!({ "type": "OVAL", "nn": 2 }), open)
                .is_empty()
        );
    }
}
