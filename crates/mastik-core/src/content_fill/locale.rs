//! The tables a fill draws from: one shipped file per locale, read once.

use super::*;

/// The shipped tables, in the order the locale list shows them. The first of a
/// language is the one its bare tag means (`en` is English (US)).
static SOURCES: [&str; 8] = [
    include_str!("../../assets/content/en-US.txt"),
    include_str!("../../assets/content/en-GB.txt"),
    include_str!("../../assets/content/de.txt"),
    include_str!("../../assets/content/fr.txt"),
    include_str!("../../assets/content/es.txt"),
    include_str!("../../assets/content/it.txt"),
    include_str!("../../assets/content/pt-BR.txt"),
    include_str!("../../assets/content/nl.txt"),
];

/// One locale's tables: its formats (`@key value`) and lists (`[section]`), with
/// whatever it leaves out read from the locale it names in `@inherit`.
#[derive(Debug)]
pub struct Locale {
    /// The BCP-47 tag (`en-US`, `de`), matched against a text's Language.
    pub tag: String,
    /// How the locale list names it, in English as the Type panel names languages.
    pub name: String,
    formats: HashMap<String, String>,
    lists: HashMap<String, Vec<String>>,
}

impl Locale {
    /// A format, or `""` when neither this locale nor the one it inherits from
    /// sets it.
    pub(super) fn format(&self, key: &str) -> &str {
        self.formats.get(key).map_or("", String::as_str)
    }

    pub(super) fn list(&self, key: &str) -> &[String] {
        self.lists.get(key).map_or(&[], Vec::as_slice)
    }
}

/// `\uXXXX` in a value is that character, so a no-break space can be written.
fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find("\\u") {
        out.push_str(&rest[..at]);
        let hex = rest.get(at + 2..at + 6).unwrap_or("");
        match u32::from_str_radix(hex, 16).ok().and_then(char::from_u32) {
            Some(c) => {
                out.push(c);
                rest = &rest[at + 6..];
            }
            None => {
                out.push_str("\\u");
                rest = &rest[at + 2..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// One table file read: `#` lines are comments, `@key value` a format,
/// `[name]` starts a list whose entries are the lines under it.
fn parse(source: &str) -> (Locale, Option<String>) {
    let mut formats = HashMap::new();
    let mut lists: HashMap<String, Vec<String>> = HashMap::new();
    let mut section: Option<String> = None;
    for line in source.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix('@') {
            let (key, value) = rest.split_once(' ').unwrap_or((rest, ""));
            formats.insert(key.to_string(), unescape(value.trim()));
        } else if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = Some(name.to_string());
            lists.entry(name.to_string()).or_default();
        } else if let Some(name) = &section {
            lists
                .entry(name.clone())
                .or_default()
                .push(unescape(line.trim()));
        }
    }
    let inherit = formats.remove("inherit");
    let locale = Locale {
        tag: formats.remove("tag").unwrap_or_default(),
        name: formats.remove("name").unwrap_or_default(),
        formats,
        lists,
    };
    (locale, inherit)
}

/// A locale's formats and lists, as another inherits them.
type Tables = (HashMap<String, String>, HashMap<String, Vec<String>>);

static LOCALES: LazyLock<Vec<Locale>> = LazyLock::new(|| {
    let parsed: Vec<(Locale, Option<String>)> = SOURCES.iter().map(|s| parse(s)).collect();
    // What each locale inherits, copied out first: one level, which is all the
    // tables use.
    let inherited: Vec<Option<Tables>> = parsed
        .iter()
        .map(|(_, inherit)| {
            let parent = parsed
                .iter()
                .find(|(p, _)| Some(&p.tag) == inherit.as_ref())?;
            Some((parent.0.formats.clone(), parent.0.lists.clone()))
        })
        .collect();
    parsed
        .into_iter()
        .zip(inherited)
        .map(|((mut locale, _), parent)| {
            if let Some((formats, lists)) = parent {
                for (k, v) in formats {
                    locale.formats.entry(k).or_insert(v);
                }
                for (k, v) in lists {
                    locale.lists.entry(k).or_insert(v);
                }
            }
            locale
        })
        .collect()
});

/// Every shipped locale, in the order the locale list shows them.
pub fn locales() -> &'static [Locale] {
    &LOCALES
}

/// The locale for a BCP-47 tag: the one with that exact tag, else the first of
/// its language (`de-AT` → German, `en` → English (US)).
pub fn locale_for(tag: &str) -> Option<&'static Locale> {
    let tag = tag.trim();
    let primary = |t: &str| {
        t.split(['-', '_'])
            .next()
            .unwrap_or("")
            .to_ascii_lowercase()
    };
    locales()
        .iter()
        .find(|l| l.tag.eq_ignore_ascii_case(tag))
        .or_else(|| locales().iter().find(|l| primary(&l.tag) == primary(tag)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `\uXXXX` writes the character a trimmed line cannot keep at either end,
    /// in a format and in a list entry; a bad escape stays as written.
    /// flip: `unescape` stepping past four hex digits as five → fails at the
    /// percent format.
    #[test]
    fn an_escape_keeps_a_no_break_space_at_either_end() {
        let (l, _) = parse("@tag xx\n@percent {n}\\u00A0%\n[a]\n\\u202Fx\n\\uZZ\n");
        assert_eq!(l.format("percent"), "{n}\u{00A0}%");
        assert_eq!(l.list("a"), ["\u{202F}x", "\\uZZ"]);
    }
}
