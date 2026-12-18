//! Tier 1: the command bar's line sugar, a handful of textual rewrites that
//! produce Luau. The bar shows the Luau it produced, so a terse line teaches the
//! language rather than standing beside it. A script gets none of this.

use crate::lex::{self, Lexeme, Lx};

/// A bar line rewritten into Luau.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// The Luau that runs.
    pub luau: String,
    pub kind: LineKind,
    /// Whether a compound assignment became a per-layer adjust (rule 3), which
    /// the bar's footer says as "each by itself".
    pub each_by_itself: bool,
}

/// Whether a line only reads or may change something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    /// No assignment and no verb call: the bar can show its value as it is typed.
    Read,
    /// An assignment, a verb call or a method that writes.
    Write,
}

/// The compound assignment operators rule 3 rewrites.
const COMPOUND: &[&str] = &["+=", "-=", "*=", "/=", "//=", "%=", "^="];

/// The methods of a collection that change something.
pub(crate) const WRITING_METHODS: &[&str] = &["adjust", "select"];

/// Rewrite one bar line into Luau: rule 1 (a verb and bare words is a call), else
/// rule 2 (a leading `.` is `sel.`), rule 3 (a compound assignment adjusts each
/// layer by itself) and a size's `50%` as `percent(50)`. Anything else is verbatim.
pub fn desugar(line: &str) -> Line {
    let (luau, each_by_itself) = match verb_call(line) {
        Some(call) => call,
        None => {
            let elided = elide(line);
            let (adjusted, each) = compound(&elided);
            (percent(&adjusted), each)
        }
    };
    let kind = classify(&luau);
    Line {
        luau,
        kind,
        each_by_itself,
    }
}

/// Rule 1: `align left` as `align("left")` when the first word names a verb and
/// whitespace or the end follows it, and no bracket opens after the space.
/// Numbers, `true`, `false`, `nil` and quoted strings stay themselves; every
/// other word becomes a string. A `--` comment ends the arguments and is kept;
/// a `;` ends them too, and what follows is desugared as a line of its own.
/// The flag is that line's `each_by_itself`.
fn verb_call(line: &str) -> Option<(String, bool)> {
    let text = line.trim();
    let end = text
        .find(|c: char| !lex::ident_char(c))
        .unwrap_or(text.len());
    let name = &text[..end];
    if name.is_empty()
        || !text.starts_with(lex::ident_start)
        || mastik_core::verbs::find(name).is_none()
    {
        return None;
    }
    let rest = &text[end..];
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace) || rest.starts_with(';')) {
        return None;
    }
    let rest = rest.trim_start();
    // `group = 3` is an assignment and `align == x` a comparison, not arguments;
    // `duplicate { dx = 7 }` and `align ("left")` are Luau's own call forms.
    if rest.starts_with(['=', '{', '(', '[']) || COMPOUND.iter().any(|op| rest.starts_with(op)) {
        return None;
    }
    // A comment ends the arguments and is kept after the call, as rules 2 and 3
    // keep one: `align left -- nudge` is `align("left") -- nudge`.
    let all = words(rest);
    let at = |w: &str| w.as_ptr() as usize - rest.as_ptr() as usize;
    let mut kept = Vec::new();
    let mut tail = None;
    let mut next = None;
    for &w in &all {
        if w.starts_with("--") {
            tail = Some(&rest[at(w)..]);
            break;
        }
        if !w.starts_with(['"', '\''])
            && let Some(semi) = w.find(';')
        {
            if semi > 0 {
                kept.push(&w[..semi]);
            }
            next = Some(&rest[at(w) + semi + 1..]);
            break;
        }
        kept.push(w);
    }
    let args: Vec<String> = kept
        .iter()
        .map(|&w| {
            if w.starts_with(['"', '\''])
                || lex::is_number(w)
                || matches!(w, "true" | "false" | "nil")
            {
                w.to_owned()
            } else {
                quoted(w)
            }
        })
        .collect();
    let call = format!("{name}({})", args.join(", "));
    if let Some(next) = next.map(str::trim).filter(|n| !n.is_empty()) {
        let after = desugar(next);
        return Some((format!("{call}; {}", after.luau), after.each_by_itself));
    }
    Some(match tail {
        Some(tail) => (format!("{call} {tail}"), false),
        None => (call, false),
    })
}

/// `text` split at whitespace, a quoted string kept whole with its quotes.
fn words(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        if matches!(b[i], b'"' | b'\'') {
            let quote = b[i];
            i += 1;
            while i < b.len() && b[i] != quote {
                i += if b[i] == b'\\' { 2 } else { 1 };
            }
            i = (i + 1).min(b.len());
        } else {
            while i < b.len() && !b[i].is_ascii_whitespace() {
                i += 1;
            }
        }
        out.push(&text[start..i]);
    }
    out
}

/// `s` as a double-quoted Luau string literal, every control character and
/// every [`invisible`] one escaped, so the literal reads as the text it holds.
pub fn quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || invisible(c) => {
                out.push_str(&format!("\\u{{{:x}}}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Whether `c` is drawn as nothing yet changes what is read: a zero-width
/// character, a direction control or the byte-order mark.
pub fn invisible(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{061c}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{feff}'
    )
}

/// Whether the `.` at lexeme `i` is in prefix position: after the line's start,
/// an operator or an opening bracket or comma, or a keyword that a value follows.
/// A number or string counts too, as Luau cannot index a literal: the `.` starts
/// a new statement, or follows an interpolation's opening `{`. A string that is a
/// call's argument (`f "s"`) does not, as the call's result can be indexed.
fn prefix_at(lexemes: &[Lexeme], i: usize, src: &str) -> bool {
    let Some(prev) = i.checked_sub(1).map(|p| &lexemes[p]) else {
        return true;
    };
    let text = &src[prev.range.clone()];
    match prev.kind {
        Lx::Punct => !matches!(text, ")" | "]" | "}" | "." | "..." | ":"),
        Lx::Keyword => !matches!(text, "end" | "true" | "false" | "nil"),
        Lx::Number => true,
        Lx::String => {
            opens_interpolation(text)
                || !i
                    .checked_sub(2)
                    .is_some_and(|b| ends_expression(&lexemes[b], src))
        }
        Lx::Ident | Lx::Comment => false,
    }
}

/// Whether a string lexeme's text is an interpolated string's section that opens a `{…}`.
fn opens_interpolation(text: &str) -> bool {
    text.len() > 1 && text.starts_with(['`', '}']) && text.ends_with('{')
}

/// Whether `l` ends a complete expression, so that a name right after it starts a
/// new statement: a name, a number, a closed string, a closing bracket or a constant.
fn ends_expression(l: &Lexeme, src: &str) -> bool {
    let t = &src[l.range.clone()];
    match l.kind {
        Lx::Ident | Lx::Number => true,
        Lx::String => !opens_interpolation(t),
        Lx::Punct => matches!(t, ")" | "]" | "}"),
        Lx::Keyword => matches!(t, "true" | "false" | "nil"),
        Lx::Comment => false,
    }
}

/// Whether `l` can only start a statement when it follows a complete expression.
fn starts_statement(l: &Lexeme, src: &str) -> bool {
    match l.kind {
        Lx::Ident => true,
        Lx::Keyword => matches!(
            &src[l.range.clone()],
            "local"
                | "if"
                | "for"
                | "while"
                | "repeat"
                | "return"
                | "function"
                | "break"
                | "continue"
        ),
        _ => false,
    }
}

/// Rule 2: a `.name` in prefix position as `sel.name`.
fn elide(line: &str) -> String {
    let lexemes = lex::lex(line);
    let mut out = String::with_capacity(line.len() + 8);
    let mut copied = 0;
    for (i, l) in lexemes.iter().enumerate() {
        let dot = l.kind == Lx::Punct && &line[l.range.clone()] == ".";
        let named = lexemes
            .get(i + 1)
            .is_some_and(|n| n.kind == Lx::Ident && n.range.start == l.range.end);
        if dot && named && prefix_at(&lexemes, i, line) {
            out.push_str(&line[copied..l.range.start]);
            out.push_str("sel");
            copied = l.range.start;
        }
    }
    out.push_str(&line[copied..]);
    out
}

/// What a bar line names, for the bar to draw as pills: the byte of each `.`
/// that rule 2 reads as the subject, and the range of each free name, a word not
/// reached through `.` or `:` (outside strings and comments), which may be a
/// leap label.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub subject: Vec<usize>,
    pub names: Vec<std::ops::Range<usize>>,
}

/// The [`Marks`] of `line`.
pub fn marks(line: &str) -> Marks {
    let lexemes = lex::lex(line);
    let mut out = Marks::default();
    for (i, l) in lexemes.iter().enumerate() {
        let prev = i.checked_sub(1).map(|p| &lexemes[p]);
        let text = &line[l.range.clone()];
        match l.kind {
            Lx::Punct if text == "." => {
                let named = lexemes
                    .get(i + 1)
                    .is_some_and(|n| n.kind == Lx::Ident && n.range.start == l.range.end);
                if named && prefix_at(&lexemes, i, line) {
                    out.subject.push(l.range.start);
                }
            }
            Lx::Ident => {
                let reached = prev.is_some_and(|p| {
                    p.kind == Lx::Punct && matches!(&line[p.range.clone()], "." | ":")
                });
                if !reached {
                    out.names.push(l.range.clone());
                }
            }
            _ => {}
        }
    }
    out
}

/// Whether `l` ends the statement before it at bracket depth 0: a `;`, a comment,
/// or a keyword a statement follows (`do`, `then`, `else`, `repeat`, `end`).
fn opens_statement(l: &Lexeme, src: &str) -> bool {
    let t = &src[l.range.clone()];
    match l.kind {
        Lx::Comment => true,
        Lx::Punct => t == ";",
        Lx::Keyword => matches!(t, "do" | "then" | "else" | "repeat" | "end"),
        _ => false,
    }
}

/// Whether `l` ends the expression before it at bracket depth 0: a `;`, a
/// comment, or a keyword that closes a block (`end`, `else`, `elseif`, `until`).
fn closes_expression(l: &Lexeme, src: &str) -> bool {
    let t = &src[l.range.clone()];
    match l.kind {
        Lx::Comment => true,
        Lx::Punct => t == ";",
        Lx::Keyword => matches!(t, "end" | "else" | "elseif" | "until"),
        _ => false,
    }
}

/// Rule 3: `<expr>.<prop> op= <rhs>` as an adjust of each layer by itself —
/// `+=` and `-=` by an amount, the others by a function of the layer's own value.
/// Each statement is rewritten by itself: the subject starts after the statement
/// boundary before it and the amount ends at the one after. Answers the line and
/// whether anything was rewritten.
fn compound(line: &str) -> (String, bool) {
    let lexemes = lex::lex(line);
    let mut depths = Vec::with_capacity(lexemes.len());
    let mut depth = 0i32;
    for l in &lexemes {
        if l.kind == Lx::Punct && matches!(&line[l.range.clone()], ")" | "]" | "}") {
            depth -= 1;
        }
        depths.push(depth);
        if l.kind == Lx::Punct && matches!(&line[l.range.clone()], "(" | "[" | "{") {
            depth += 1;
        }
    }
    let mut out = String::with_capacity(line.len() + 16);
    let mut copied = 0;
    let mut rewrote = false;
    let mut i = 0;
    while i < lexemes.len() {
        let l = &lexemes[i];
        let op = &line[l.range.clone()];
        if l.kind != Lx::Punct || depths[i] != 0 || !COMPOUND.contains(&op) || i < 3 {
            i += 1;
            continue;
        }
        let (prop, dot) = (&lexemes[i - 1], &lexemes[i - 2]);
        if prop.kind != Lx::Ident || dot.kind != Lx::Punct || &line[dot.range.clone()] != "." {
            i += 1;
            continue;
        }
        let start = (0..i - 2)
            .rev()
            .find(|&j| depths[j] == 0 && opens_statement(&lexemes[j], line))
            .map_or(0, |j| lexemes[j].range.end)
            .max(copied);
        let end_at = (i + 1..lexemes.len())
            .find(|&j| {
                depths[j] == 0
                    && (closes_expression(&lexemes[j], line)
                        || (j > i + 1
                            && starts_statement(&lexemes[j], line)
                            && ends_expression(&lexemes[j - 1], line)))
            })
            .unwrap_or(lexemes.len());
        let end = match end_at {
            n if n == i + 1 => l.range.end,
            n => lexemes[n - 1].range.end,
        };
        let subject = line[start..dot.range.start].trim();
        let rhs = line[l.range.end..end].trim();
        if subject.is_empty() || rhs.is_empty() {
            i += 1;
            continue;
        }
        let by = match op {
            "+=" => rhs.to_owned(),
            "-=" if lex::is_number(rhs) && !rhs.starts_with('-') => format!("-{rhs}"),
            "-=" => format!("-({rhs})"),
            _ => {
                // The layer's value is bound by a name the amount does not use.
                let names: Vec<&str> = lex::lex(rhs)
                    .iter()
                    .filter(|l| l.kind == Lx::Ident)
                    .map(|l| &rhs[l.range.clone()])
                    .collect();
                let mut v = String::from("v");
                while names.contains(&v.as_str()) {
                    v.push('_');
                }
                let bare = &op[..op.len() - 1];
                format!("function({v}) return {v} {bare} ({rhs}) end")
            }
        };
        let lead = &line[start..dot.range.start];
        let lead_ws = &lead[..lead.len() - lead.trim_start().len()];
        out.push_str(&line[copied..start]);
        out.push_str(lead_ws);
        out.push_str(&format!(
            "{subject}:adjust({}, {by})",
            quoted(&line[prop.range.clone()])
        ));
        copied = end;
        rewrote = true;
        i = end_at;
    }
    out.push_str(&line[copied..]);
    (out, rewrote)
}

/// A size's `50%` as `percent(50)`: a number with `%` right after it and nothing
/// to take the remainder of, which Luau's `%` would otherwise need.
fn percent(line: &str) -> String {
    let lexemes = lex::lex(line);
    let mut out = String::with_capacity(line.len() + 16);
    let mut copied = 0;
    for (i, l) in lexemes.iter().enumerate() {
        if l.kind != Lx::Number {
            continue;
        }
        let Some(sign) = lexemes.get(i + 1) else {
            continue;
        };
        let is_percent = sign.kind == Lx::Punct
            && &line[sign.range.clone()] == "%"
            && sign.range.start == l.range.end;
        let ends = lexemes.get(i + 2).is_none_or(|n| {
            n.kind == Lx::Comment
                || (n.kind == Lx::Punct
                    && matches!(&line[n.range.clone()], ")" | "," | "}" | "]" | ";"))
                || (n.kind == Lx::Keyword
                    && matches!(&line[n.range.clone()], "end" | "else" | "elseif" | "until"))
        });
        if is_percent && ends {
            out.push_str(&line[copied..l.range.start]);
            out.push_str(&format!("percent({})", &line[l.range.clone()]));
            copied = sign.range.end;
        }
    }
    out.push_str(&line[copied..]);
    out
}

/// Whether `luau` only reads: no assignment, no verb call, no writing method.
pub(crate) fn classify(luau: &str) -> LineKind {
    let lexemes = lex::lex(luau);
    let text = |l: &Lexeme| &luau[l.range.clone()];
    for (i, l) in lexemes.iter().enumerate() {
        let after = |d: usize| lexemes.get(i + d).map(text);
        let before = i.checked_sub(1).map(|p| text(&lexemes[p]));
        match l.kind {
            Lx::Punct if matches!(text(l), "=" | "..=") || COMPOUND.contains(&text(l)) => {
                return LineKind::Write;
            }
            Lx::Punct if text(l) == ":" => {
                if after(1).is_some_and(|m| WRITING_METHODS.contains(&m)) {
                    return LineKind::Write;
                }
            }
            Lx::Ident
                if mastik_core::verbs::find(text(l)).is_some()
                    && !matches!(before, Some("." | ":"))
                    && after(1)
                        .is_some_and(|n| n == "(" || n == "{" || n.starts_with(['"', '\''])) =>
            {
                return LineKind::Write;
            }
            _ => {}
        }
    }
    LineKind::Read
}
