//! Styles: one element's presentation properties through inline `style`, the
//! document's `<style>` sheets and the attribute, and the inherited [`Style`] they
//! resolve to.

use super::*;

/// One element's presentation property, read as CSS states it ([`declared`]), then from
/// the attribute.
pub(super) fn property<'a>(
    el: roxmltree::Node<'a, '_>,
    name: &str,
    css: &Css<'a>,
) -> Option<&'a str> {
    declared(el, name, css).or_else(|| el.attribute(name))
}

/// One element's property as an inline `style="…"` states it, else a `<style>` rule
/// ([`Css`]): CSS's own order, and what makes an Illustrator export's `class="cls-1"`
/// decide.
pub(super) fn declared<'a>(
    el: roxmltree::Node<'a, '_>,
    name: &str,
    css: &Css<'a>,
) -> Option<&'a str> {
    // No `?` on the `style` attribute: it would return `None` for the whole property
    // instead of falling through to the sheet and the attribute.
    let inline = el
        .attribute("style")
        .and_then(|style| ranked_declaration(style, name));
    let sheet = css.ranked_declaration(el, name);
    // An `!important` rule in a sheet beats an inline declaration that is not.
    match (inline, sheet) {
        (Some((_, false)), Some((s, true))) => Some(s),
        (Some((v, _)), _) => Some(v),
        (None, sheet) => sheet.map(|(s, _)| s),
    }
}

/// One `name: value` out of a `;`-separated declaration block, borrowed from the
/// document, and whether it is `!important`.
fn ranked_declaration<'a>(block: &'a str, name: &str) -> Option<(&'a str, bool)> {
    // The last of a repeated declaration wins, but an `!important` one before it does.
    let mut last = None;
    for decl in block.rsplit(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        if uncommented(k) != name {
            continue;
        }
        let v = uncommented(v);
        if let Some((head, word)) = v.rsplit_once('!')
            && uncommented(word).eq_ignore_ascii_case("important")
        {
            return Some((uncommented(head), true));
        }
        last = last.or(Some((v, false)));
    }
    last
}

/// `s` without the whitespace and `/* … */` comments round it; a comment inside
/// it is left, since a value is a slice of the document.
fn uncommented(mut s: &str) -> &str {
    loop {
        let t = s.trim();
        let t = match t
            .strip_prefix("/*")
            .and_then(|r| r.find("*/").map(|i| &r[i + 2..]))
        {
            Some(rest) => rest,
            None => match t
                .strip_suffix("*/")
                .and_then(|r| r.rfind("/*").map(|i| &r[..i]))
            {
                Some(rest) => rest,
                None => return t,
            },
        };
        s = t;
    }
}

/// The document's `<style>` rules: a small cascade engine over compounds of type,
/// class, id and `*`, joined by descendant and child combinators.
///
/// Selectors needing more than an ancestor walk (`+`, `~`, `:pseudo`, `[attr]`) or
/// malformed ones are counted and ignored rather than half-matched: repairing
/// `.a > > .b` into `.a > .b` would apply a wider rule than was written.
#[derive(Default)]
pub(super) struct Css<'a> {
    /// In document order, which is the tiebreak when specificity ties.
    pub(super) rules: Vec<(Sel<'a>, u32, &'a str)>,
    /// Whether any selector was too complex to read, so the import can say so.
    pub(super) complex: bool,
}

/// The simple selectors that must all match one element — `rect.a#b`, or `*`.
/// `tag: None` is the universal selector, which adds no specificity.
#[derive(Default)]
struct Compound<'a> {
    tag: Option<&'a str>,
    classes: Vec<&'a str>,
    id: Option<&'a str>,
}

impl Compound<'_> {
    fn matches(&self, el: roxmltree::Node<'_, '_>) -> bool {
        if let Some(t) = self.tag
            && t != el.tag_name().name()
        {
            return false;
        }
        if let Some(i) = self.id
            && el.attribute("id") != Some(i)
        {
            return false;
        }
        if self.classes.is_empty() {
            return true;
        }
        let have: Vec<&str> = el
            .attribute("class")
            .map(|c| c.split_whitespace().collect())
            .unwrap_or_default();
        self.classes.iter().all(|c| have.contains(c))
    }

    /// `(ids, classes, types)`, CSS's three-part specificity for this compound.
    fn specificity(&self) -> (u32, u32, u32) {
        (
            u32::from(self.id.is_some()),
            self.classes.len() as u32,
            u32::from(self.tag.is_some()),
        )
    }
}

/// How a compound is joined to the one on its right.
enum Combinator {
    /// `.a .b` — any ancestor.
    Descendant,
    /// `.a > .b` — the immediate parent.
    Child,
}

/// A selector: the compound the element itself must match, and the chain of
/// ancestors to its left, running right to left (`chain[0]` is next to the subject).
pub(super) struct Sel<'a> {
    subject: Compound<'a>,
    chain: Vec<(Combinator, Compound<'a>)>,
}

impl Sel<'_> {
    fn matches(&self, el: roxmltree::Node<'_, '_>) -> bool {
        self.subject.matches(el) && match_chain(&self.chain, el)
    }

    /// Specificity as one number on a 100/10/1 scale; more than nine classes would carry.
    fn specificity(&self) -> u32 {
        let (mut i, mut c, mut t) = self.subject.specificity();
        for (_, comp) in &self.chain {
            let (ci, cc, ct) = comp.specificity();
            i += ci;
            c += cc;
            t += ct;
        }
        i * 100 + c * 10 + t
    }
}

/// Whether `el`'s ancestors satisfy `chain`. A descendant combinator must backtrack
/// (`.a > .b .c` fails on the nearest `.b` while a `.b` further up has `.a` as its
/// parent), but recursion is exponential on a tiny file. So this is subsequence
/// matching as a table, `O(chain × depth)`: `g(i, j)` is "can `chain[i..]` be
/// satisfied using ancestors from the `j`-th up".
fn match_chain(chain: &[(Combinator, Compound<'_>)], el: roxmltree::Node<'_, '_>) -> bool {
    if chain.is_empty() {
        return true;
    }
    // Nearest ancestor first, so `path[0]` is the parent.
    let mut path: Vec<roxmltree::Node<'_, '_>> = Vec::new();
    let mut cur = el.parent_element();
    while let Some(p) = cur {
        path.push(p);
        cur = p.parent_element();
    }
    let n = path.len();
    // `row[j]` is `g(i + 1, j)`, seeded true: an empty remainder is always satisfied.
    let mut row = vec![true; n + 1];
    for (comb, comp) in chain.iter().rev() {
        let mut next = vec![false; n + 1];
        match comb {
            Combinator::Child => {
                for j in 0..n {
                    next[j] = comp.matches(path[j]) && row[j + 1];
                }
            }
            // Any ancestor at or above `j`, accumulated from the top down.
            Combinator::Descendant => {
                let mut acc = false;
                for j in (0..n).rev() {
                    acc = acc || (comp.matches(path[j]) && row[j + 1]);
                    next[j] = acc;
                }
            }
        }
        row = next;
    }
    row[0]
}

impl<'a> Css<'a> {
    /// The winning declaration for `name` on `el`, and whether it is
    /// `!important`, which outranks any specificity; `None` if no rule matches.
    ///
    /// The ancestor walk in `Sel::matches` is deliberately last, so most rules fail
    /// the cheap tests first.
    fn ranked_declaration(
        &self,
        el: roxmltree::Node<'_, '_>,
        name: &str,
    ) -> Option<(&'a str, bool)> {
        let mut best: Option<((bool, u32), &'a str)> = None;
        for (sel, spec, block) in &self.rules {
            // `>=`: a later rule of equal rank wins.
            if let Some((v, important)) = ranked_declaration(block, name)
                && best.is_none_or(|(rank, _)| (important, *spec) >= rank)
                && sel.matches(el)
            {
                best = Some(((important, *spec), v));
            }
        }
        best.map(|((important, _), v)| (v, important))
    }
}

/// One compound selector — `rect`, `.a`, `#b`, `*`, or any of those run together —
/// or `None` if it holds anything this reader does not do.
///
/// An empty compound is `None`, not `*`: `.a > > .b` tokenizes to one.
fn parse_compound(s: &str) -> Option<Compound<'_>> {
    if s.is_empty() {
        return None;
    }
    let name_ok = |s: &str| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
    };
    let mut out = Compound::default();
    // The leading run, before any `.` or `#`, is the element name.
    let head_len = s.find(['.', '#']).unwrap_or(s.len());
    let (head, mut rest) = s.split_at(head_len);
    match head {
        "" => {}
        "*" => {}
        t if name_ok(t) => out.tag = Some(t),
        _ => return None,
    }
    while !rest.is_empty() {
        let (kind, tail) = rest.split_at(1);
        let len = tail.find(['.', '#']).unwrap_or(tail.len());
        let (name, next) = tail.split_at(len);
        if !name_ok(name) {
            return None;
        }
        match kind {
            "." => out.classes.push(name),
            "#" if out.id.is_none() => out.id = Some(name),
            // Two ids on one compound match nothing; reporting beats pretending.
            _ => return None,
        }
        rest = next;
    }
    Some(out)
}

/// A whole selector: compounds joined by whitespace or `>`. `+`, `~`, `:pseudo` and
/// `[attr]` come back `None` so the import reports them.
pub(super) fn parse_selector(sel: &str) -> Option<Sel<'_>> {
    if sel.contains(['+', '~', '[', ']', ':', '(', ')', ',']) {
        return None;
    }
    // Whitespace is a descendant combinator unless a `>` is adjacent, so the
    // combinator is decided when the next compound starts.
    let mut parts: Vec<(Combinator, &str)> = Vec::new();
    let mut pending = Combinator::Descendant;
    let mut first: Option<&str> = None;
    for token in sel.split_whitespace().flat_map(|w| {
        // `a>b` has no spaces, so `>` splits within a word too; the empties a
        // leading or trailing `>` produces are refused by `parse_compound`.
        w.split_inclusive('>')
    }) {
        let (text, is_child) = match token.strip_suffix('>') {
            Some(t) => (t, true),
            None => (token, false),
        };
        if !text.is_empty() {
            if first.is_none() {
                first = Some(text);
            } else {
                parts.push((pending, text));
            }
            pending = Combinator::Descendant;
        } else if !is_child && first.is_none() {
            return None;
        }
        if is_child {
            // A leading `>`, or two in a row, is not a selector.
            first?;
            if matches!(pending, Combinator::Child) {
                return None;
            }
            pending = Combinator::Child;
        }
    }
    // A trailing `>` leaves a combinator with no compound after it.
    if matches!(pending, Combinator::Child) {
        return None;
    }
    let subject_text = *parts.last().map(|(_, t)| t).unwrap_or(&first?);
    let subject = parse_compound(subject_text)?;
    // `chain` runs right to left: the compound left of the subject first.
    let mut chain = Vec::new();
    let lefts = first.into_iter().chain(parts.iter().map(|(_, t)| *t));
    let combs = parts.iter().map(|(c, _)| c);
    let texts: Vec<&str> = lefts.collect();
    for (i, comb) in combs.enumerate().rev() {
        let comb = match comb {
            Combinator::Child => Combinator::Child,
            Combinator::Descendant => Combinator::Descendant,
        };
        chain.push((comb, parse_compound(texts[i])?));
    }
    Some(Sel { subject, chain })
}

/// Split a stylesheet into rules, reporting whether anything was too complex to read.
pub(super) fn parse_css(text: &str) -> (Vec<(Sel<'_>, u32, &str)>, bool) {
    let mut rules = Vec::new();
    let mut complex = false;
    for (sels, block) in top_level_rules(text, &mut complex) {
        // Dropped and reported: values are slices of the document, so stripping comments
        // would need a copy.
        if sels.contains("/*") || block.contains("/*") || block.contains("*/") {
            complex = true;
            continue;
        }
        for sel in sels.split(',') {
            let sel = sel.trim();
            if sel.is_empty() {
                continue;
            }
            // The sheet's length is bounded; the rules already read still apply.
            if rules.len() >= MAX_CSS_RULES {
                complex = true;
                break;
            }
            match parse_selector(sel) {
                Some(s) => {
                    let spec = s.specificity();
                    rules.push((s, spec, block));
                }
                None => complex = true,
            }
        }
    }
    (rules, complex)
}

/// The sheet's plain rules as (selectors, declarations), at-rules left out
/// whole: a rule inside `@media` or `@supports` applies only under its
/// condition, which an import with no viewport does not meet, so reading it
/// as a plain rule would let a dark-mode variant win. A left-out at-rule sets
/// `complex`, except those that style nothing (`@font-face`, `@charset`,
/// `@namespace`).
fn top_level_rules<'a>(text: &'a str, complex: &mut bool) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let (mut start, mut i) = (0, 0);
    let styles_nothing = |prelude: &str| {
        let name = prelude.trim_start()[1..]
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        matches!(name.as_str(), "font-face" | "charset" | "namespace")
    };
    while i < bytes.len() {
        match bytes[i] {
            // A statement at-rule (`@import …;`) ends at its semicolon.
            b';' if text[start..i].trim_start().starts_with('@') => {
                if !styles_nothing(&text[start..i]) {
                    *complex = true;
                }
                start = i + 1;
            }
            b'{' => {
                let prelude = &text[start..i];
                if prelude.trim_start().starts_with('@') {
                    if !styles_nothing(prelude) {
                        *complex = true;
                    }
                    let mut depth = 0usize;
                    while i < bytes.len() {
                        match bytes[i] {
                            b'{' => depth += 1,
                            b'}' => {
                                depth -= 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                            _ => {}
                        }
                        i += 1;
                    }
                } else {
                    let end = text[i + 1..].find('}').map_or(text.len(), |e| i + 1 + e);
                    out.push((prelude, &text[i + 1..end]));
                    i = end;
                }
                start = i + 1;
            }
            // A stray close brace ends nothing open.
            b'}' => start = i + 1,
            _ => {}
        }
        i += 1;
    }
    out
}

/// Every `<style>` element's full text content, keyed by [`roxmltree::Node::id`].
///
/// Owned and built by the caller, because the rules borrow it: a sheet interrupted by
/// an XML comment is two text nodes with no single `&str` to point at.
pub(super) fn style_sheets(
    doc: &roxmltree::Document<'_>,
) -> rustc_hash::FxHashMap<roxmltree::NodeId, String> {
    doc.descendants()
        .filter(roxmltree::Node::is_element)
        .filter(|el| el.tag_name().name() == "style")
        .map(|el| {
            (
                el.id(),
                el.children()
                    .filter(roxmltree::Node::is_text)
                    .filter_map(|c| c.text())
                    .collect(),
            )
        })
        .collect()
}

/// A `stroke-dasharray` list read with `len`. A value that does not read, a
/// negative one or a zero total makes the whole list `none`, a solid stroke.
fn dash_lengths(v: &str, len: impl Fn(&str) -> Option<f64>) -> Vec<f64> {
    let dashes: Option<Vec<f64>> = v
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .map(|s| len(s).filter(|n| *n >= 0.0))
        .collect();
    dashes
        .filter(|d| d.iter().sum::<f64>() > 0.0)
        .unwrap_or_default()
}

/// `el`'s font size where its parent's is `parent`, which its own `em` and `%` are of.
fn font_size(el: roxmltree::Node<'_, '_>, css: &Css<'_>, parent: f64) -> f64 {
    property(el, "font-size", css)
        .and_then(|v| match v.trim().strip_suffix('%') {
            Some(p) => parse_len(p).map(|p| p / 100.0 * parent),
            None => length(v, parent, None, Axis::Other),
        })
        .filter(|v| *v > 0.0 && v.is_finite())
        .unwrap_or(parent)
}

/// `el`'s font size read down the document tree, for a property read where no resolved
/// [`Style`] is at hand.
pub(super) fn font_size_of(el: roxmltree::Node<'_, '_>, css: &Css<'_>) -> f64 {
    let chain: Vec<_> = el.ancestors().filter(|n| n.is_element()).collect();
    let initial = Style::initial().font_size;
    chain
        .into_iter()
        .rev()
        .fold(initial, |parent, n| font_size(n, css, parent))
}

/// One element's resolved style: the inherited properties, overridden by whatever
/// this element states.
pub(super) fn resolve(
    el: roxmltree::Node<'_, '_>,
    inherited: &Style,
    gradients: &Gradients<'_, '_>,
) -> Style {
    let prop = |name: &str| property(el, name, &gradients.css);
    let mut s = inherited.clone();
    // First: the lengths below read `em` against it.
    s.font_size = font_size(el, &gradients.css, inherited.font_size);
    let (em, viewport) = (s.font_size, gradients.viewport.get());
    let len = move |v: &str| length(v, em, viewport, Axis::Other);
    if let Some(v) = prop("color").and_then(parse_paint_color) {
        s.current = v;
        if s.fill_current {
            s.fill = Some(Paint::Solid(v));
        }
        if s.stroke_current {
            s.stroke = Some(Paint::Solid(v));
        }
    }
    // `None` means unpainted, so a value peniko refuses (`var(--brand)`) must leave the
    // inherited paint standing, as CSS drops an invalid declaration. A dead `url(#…)`
    // is unpainted too, or an unresolvable image reference comes back opaque black.
    let unpainted = |v: &str| {
        let v = v.trim();
        matches!(v, "none" | "transparent") || v.starts_with("url(")
    };
    if let Some(v) = prop("fill") {
        match parse_paint(v, s.current, gradients) {
            Some(p) => (s.fill, s.fill_current) = (Some(p), is_current_color(v)),
            None if unpainted(v) => (s.fill, s.fill_current) = (None, false),
            None => gradients.unreadable_paint.set(true),
        }
    }
    if let Some(v) = prop("stroke") {
        match parse_paint(v, s.current, gradients) {
            Some(p) => (s.stroke, s.stroke_current) = (Some(p), is_current_color(v)),
            None if unpainted(v) => (s.stroke, s.stroke_current) = (None, false),
            None => gradients.unreadable_paint.set(true),
        }
    }
    if let Some(v) = prop("stroke-width").and_then(len) {
        s.stroke_width = v.max(0.0);
    }
    // `inherit` keeps what the parent gave `s`; any other unknown word is the
    // initial value.
    if let Some(v) = prop("stroke-linecap").filter(|v| v.trim() != "inherit") {
        s.stroke_cap = match v {
            "round" => kurbo::Cap::Round,
            "square" => kurbo::Cap::Square,
            _ => kurbo::Cap::Butt,
        };
    }
    if let Some(v) = prop("stroke-linejoin").filter(|v| v.trim() != "inherit") {
        s.stroke_join = match v {
            "round" => kurbo::Join::Round,
            "bevel" => kurbo::Join::Bevel,
            _ => kurbo::Join::Miter,
        };
    }
    if let Some(v) = prop("stroke-dasharray") {
        s.dashes = if v.trim() == "none" {
            Vec::new()
        } else {
            dash_lengths(v, len)
        };
    }
    if let Some(v) = prop("stroke-dashoffset").and_then(len) {
        s.dash_offset = v;
    }
    if let Some(v) = prop("stroke-miterlimit").and_then(parse_len) {
        s.miter_limit = v.max(1.0);
    }
    if let Some(v) = prop("fill-rule").filter(|v| v.trim() != "inherit") {
        s.fill_rule = if v.trim() == "evenodd" {
            FillRule::EvenOdd
        } else {
            FillRule::NonZero
        };
    }
    if let Some(v) = prop("fill-opacity").and_then(parse_opacity) {
        s.fill_opacity = v.clamp(0.0, 1.0) as f32;
    }
    if let Some(v) = prop("stroke-opacity").and_then(parse_opacity) {
        s.stroke_opacity = v.clamp(0.0, 1.0) as f32;
    }
    if let Some(v) = prop("font-family") {
        s.font_family = Some(v.to_string());
    }
    if let Some(w) = prop("font-weight").and_then(|v| match v.trim() {
        "normal" => Some(400),
        "bold" => Some(700),
        // `bolder`/`lighter` are relative and rare in drawing-tool files.
        n => n.parse::<u16>().ok(),
    }) {
        s.weight = w;
    }
    if let Some(v) = prop("font-style") {
        s.italic = matches!(v.trim(), "italic" | "oblique");
    }
    if let Some(v) = prop("text-anchor") {
        s.anchor = match v.trim() {
            "middle" => Anchor::Middle,
            "end" => Anchor::End,
            _ => Anchor::Start,
        };
    }
    let em = s.font_size;
    let spacing = |v: &str| match v.trim() {
        "normal" => Some(0.0),
        v => match v.strip_suffix("em") {
            Some(n) => parse_len(n).map(|n| n * em).filter(|n| n.is_finite()),
            None => parse_len(v),
        },
    };
    if let Some(v) = prop("letter-spacing").and_then(spacing) {
        s.letter_spacing = v;
    }
    if let Some(v) = prop("word-spacing").and_then(spacing) {
        s.word_spacing = v;
    }
    if let Some(v) = prop("text-decoration").or_else(|| prop("text-decoration-line")) {
        let lines: Vec<&str> = v.split_whitespace().collect();
        if lines.contains(&"none") {
            (s.underline, s.strikethrough) = (false, false);
        }
        s.underline |= lines.contains(&"underline");
        s.strikethrough |= lines.contains(&"line-through");
    }
    match prop("visibility").map(str::trim) {
        Some("hidden" | "collapse") => s.hidden = true,
        Some("visible") => s.hidden = false,
        _ => {}
    }
    s
}
