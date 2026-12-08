//! Grid values as CSS text: track lists, placements and template areas written
//! and read as a browser's inspector shows them.

use super::*;

// --- grid values as CSS text (§15 D920) -------------------------------------
//
// The Container card's track list has an editable CSS line under it, for pasting
// a template from a browser's inspector, and the Item card's lines are typed as
// CSS writes them. The text is CSS's own, so what is pasted in is what a browser
// would read; the parser is small because the property set is (§5.3c): lengths,
// percentages, `fr`, the three keywords, `minmax()` and `repeat(n, …)`. It does
// not validate — [`Grid::is_valid`] is the one judge, at the operation — so a
// parse that succeeds can still be refused.

/// A number as CSS writes it: no trailing zeros, no trailing point, at most four
/// decimals (the 1/64 grid needs six, and nothing typed needs more than four).
pub(super) fn css_number(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

fn breadth_css(b: TrackBreadth) -> String {
    match b {
        TrackBreadth::Px(v) => format!("{}px", css_number(v)),
        TrackBreadth::Percent(v) => format!("{}%", css_number(v)),
        TrackBreadth::Fr(v) => format!("{}fr", css_number(v)),
        TrackBreadth::Auto => "auto".into(),
        TrackBreadth::MinContent => "min-content".into(),
        TrackBreadth::MaxContent => "max-content".into(),
    }
}

/// One track size as CSS text — `100px`, `minmax(100px, 2fr)`.
pub fn track_size_css(s: TrackSize) -> String {
    match s {
        TrackSize::Breadth(b) => breadth_css(b),
        TrackSize::MinMax { min, max } => {
            format!("minmax({}, {})", breadth_css(min), breadth_css(max))
        }
    }
}

/// A track list as CSS writes `grid-template-columns` — `200px 1fr repeat(3,
/// auto)`, and `none` for an empty one.
pub fn tracks_css(tracks: &[Track]) -> String {
    if tracks.is_empty() {
        return "none".into();
    }
    tracks
        .iter()
        .map(|t| match t {
            Track::Size(s) => track_size_css(*s),
            Track::Repeat { repeat, tracks } => format!(
                "repeat({}, {})",
                match repeat {
                    RepeatCount::Count(n) => n.to_string(),
                    RepeatCount::Auto(a) => a.css().into(),
                },
                tracks
                    .iter()
                    .map(|s| track_size_css(*s))
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A track list from CSS text, the inverse of [`tracks_css`]: whitespace-
/// separated sizes, `minmax(min, max)` and `repeat(n, sizes…)`, keywords in any
/// case, and a unitless `0` for `0px` as CSS allows. `none` or nothing is the
/// empty list. The error names what could not be read.
pub fn parse_tracks(text: &str) -> Result<Vec<Track>, String> {
    let mut p = CssText::new(text);
    if p.rest().eq_ignore_ascii_case("none") || p.rest().is_empty() {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    while !p.done() {
        if p.eat_word("repeat(") {
            let repeat = if p.eat_word("auto-fill") {
                RepeatCount::Auto(AutoRepeat::Fill)
            } else if p.eat_word("auto-fit") {
                RepeatCount::Auto(AutoRepeat::Fit)
            } else {
                let count = p.integer()?;
                RepeatCount::Count(
                    u16::try_from(count).map_err(|_| format!("repeat count {count}"))?,
                )
            };
            p.expect(',')?;
            let mut tracks = Vec::new();
            while !p.eat(')') {
                if p.done() {
                    return Err("repeat( is not closed".into());
                }
                tracks.push(p.size()?);
            }
            out.push(Track::Repeat { repeat, tracks });
        } else {
            out.push(Track::Size(p.size()?));
        }
    }
    Ok(out)
}

/// One end of `grid-column`/`grid-row` as CSS text — `auto`, `2`, `-1`, `span 2`.
pub fn placement_css(p: GridPlacement) -> String {
    match p {
        GridPlacement::Auto => "auto".into(),
        GridPlacement::Line(n) => n.to_string(),
        GridPlacement::Span(n) => format!("span {n}"),
    }
}

/// One end of `grid-column`/`grid-row` from CSS text, the inverse of
/// [`placement_css`]. `None` for anything else — line 0 and `span 0` included,
/// which CSS refuses.
pub fn parse_placement(text: &str) -> Option<GridPlacement> {
    let t = text.trim();
    if t.eq_ignore_ascii_case("auto") {
        return Some(GridPlacement::Auto);
    }
    if let Some(n) = t
        .get(..4)
        .filter(|w| w.eq_ignore_ascii_case("span"))
        .map(|_| t[4..].trim())
    {
        return n
            .parse::<u16>()
            .ok()
            .filter(|n| *n != 0)
            .map(GridPlacement::Span);
    }
    t.parse::<i16>()
        .ok()
        .filter(|n| *n != 0)
        .map(GridPlacement::Line)
}

/// `areas` as CSS writes `grid-template-areas` — one quoted string per row, `.`
/// for a cell no area holds — over at least `columns` × `rows` cells, so the
/// strings cover the explicit grid; `none` for no areas. An area the operation
/// would refuse — which only a file carries — is left out, so its lines can
/// neither underflow nor ask for millions of cells.
pub fn areas_css(areas: &[GridArea], columns: usize, rows: usize) -> String {
    let areas: Vec<GridArea> = areas.iter().copied().filter(GridArea::is_valid).collect();
    if areas.is_empty() {
        return "none".into();
    }
    let extent = |f: fn(&GridArea) -> u16| areas.iter().map(|a| usize::from(f(a)) - 1).max();
    let columns = columns.max(extent(|a| a.columns[1]).unwrap_or(0));
    let rows = rows.max(extent(|a| a.rows[1]).unwrap_or(0));
    (1..=rows)
        .map(|r| {
            let cells: Vec<&str> = (1..=columns)
                .map(|c| {
                    areas
                        .iter()
                        .find(|a| a.holds(c as u16, r as u16))
                        .map_or(".", |a| a.name.as_str())
                })
                .collect();
            format!("\"{}\"", cells.join(" "))
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Areas from CSS `grid-template-areas` text, the inverse of [`areas_css`]:
/// quoted rows of names, any run of dots an empty cell ([`area_cells`]).
/// `none` or nothing is no areas. The error says what CSS would refuse: rows of
/// different lengths, or a name whose cells are not one rectangle.
pub fn parse_areas(text: &str) -> Result<Vec<GridArea>, String> {
    let t = text.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("none") {
        return Ok(Vec::new());
    }
    let mut grid: Vec<Vec<Option<&str>>> = Vec::new();
    let mut rest = t;
    while !rest.is_empty() {
        let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'');
        let Some(q) = q else {
            return Err(format!("expected a quoted row at \"{rest}\""));
        };
        let body = &rest[1..];
        let Some(end) = body.find(q) else {
            return Err("a row's quote is not closed".into());
        };
        let cells = area_cells(&body[..end])?;
        if cells.is_empty() {
            return Err("a row has no cells".into());
        }
        grid.push(cells);
        rest = body[end + 1..].trim_start();
    }
    let width = grid[0].len();
    if grid.iter().any(|r| r.len() != width) {
        return Err("Every row needs the same number of cells".into());
    }
    // Before the cells' lines are counted in `u16`.
    if width > MAX_TEMPLATE_TRACKS || grid.len() > MAX_TEMPLATE_TRACKS {
        return Err(format!(
            "Areas reach at most {MAX_TEMPLATE_TRACKS} tracks a side"
        ));
    }
    let mut areas: Vec<GridArea> = Vec::new();
    for (r, row) in grid.iter().enumerate() {
        for (c, cell) in row.iter().enumerate() {
            let Some(name) = cell else { continue };
            let name = AreaName::new(name);
            if !name.is_valid() {
                return Err(format!("\"{name}\" is not a name CSS reads"));
            }
            let (c, r) = (c as u16 + 1, r as u16 + 1);
            match areas.iter_mut().find(|a| a.name == name) {
                None => areas.push(GridArea {
                    name,
                    columns: [c, c + 1],
                    rows: [r, r + 1],
                }),
                Some(a) => {
                    a.columns = [a.columns[0].min(c), a.columns[1].max(c + 1)];
                    a.rows = [a.rows[0].min(r), a.rows[1].max(r + 1)];
                }
            }
        }
    }
    // Each name's cells must fill its bounding box exactly.
    for a in &areas {
        let filled = (a.rows[0]..a.rows[1]).all(|r| {
            (a.columns[0]..a.columns[1])
                .all(|c| grid[usize::from(r) - 1][usize::from(c) - 1] == Some(a.name.as_str()))
        });
        if !filled {
            return Err(format!(
                "An area must be a rectangle — \"{}\" is not",
                a.name
            ));
        }
    }
    Ok(areas)
}

/// One row of `grid-template-areas` as CSS tokenizes it: a run of name
/// characters is a named cell and a run of dots an empty one, so `a..b` is three
/// cells and needs no spaces. Any other character is an error, as in CSS.
fn area_cells(row: &str) -> Result<Vec<Option<&str>>, String> {
    let is_name = |c: char| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii();
    let mut cells = Vec::new();
    let mut rest = row;
    while let Some(c) = rest.chars().next() {
        if c.is_whitespace() {
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let run = |f: &dyn Fn(char) -> bool| rest.find(|ch: char| !f(ch)).unwrap_or(rest.len());
        let (cell, len) = if c == '.' {
            (None, run(&|ch| ch == '.'))
        } else if is_name(c) {
            let len = run(&is_name);
            (Some(&rest[..len]), len)
        } else {
            return Err(format!("\"{c}\" cannot be part of an area name"));
        };
        cells.push(cell);
        rest = &rest[len..];
    }
    Ok(cells)
}

/// A cursor over CSS text for [`parse_tracks`] — whitespace skipped before every
/// token.
struct CssText<'a> {
    rest: &'a str,
}

impl<'a> CssText<'a> {
    fn new(text: &'a str) -> Self {
        CssText { rest: text.trim() }
    }

    fn rest(&self) -> &'a str {
        self.rest
    }

    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn done(&mut self) -> bool {
        self.skip();
        self.rest.is_empty()
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip();
        match self.rest.strip_prefix(c) {
            Some(r) => {
                self.rest = r;
                true
            }
            None => false,
        }
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(format!("expected '{c}' at \"{}\"", self.rest))
        }
    }

    /// `word`, case-insensitively, if the text starts with it.
    fn eat_word(&mut self, word: &str) -> bool {
        self.skip();
        match self.rest.get(..word.len()) {
            Some(w) if w.eq_ignore_ascii_case(word) => {
                self.rest = &self.rest[word.len()..];
                true
            }
            _ => false,
        }
    }

    fn number(&mut self) -> Result<f64, String> {
        self.skip();
        let end = self
            .rest
            .char_indices()
            .find(|(i, c)| {
                !(c.is_ascii_digit() || *c == '.' || (*i == 0 && (*c == '-' || *c == '+')))
            })
            .map_or(self.rest.len(), |(i, _)| i);
        let (n, r) = self.rest.split_at(end);
        let v = n
            .parse::<f64>()
            .map_err(|_| format!("expected a number at \"{}\"", self.rest))?;
        self.rest = r;
        Ok(v)
    }

    fn integer(&mut self) -> Result<i64, String> {
        let v = self.number()?;
        if v.fract() == 0.0 {
            Ok(v as i64)
        } else {
            Err(format!("repeat count {v} is not whole"))
        }
    }

    fn breadth(&mut self) -> Result<TrackBreadth, String> {
        for (word, b) in [
            ("min-content", TrackBreadth::MinContent),
            ("max-content", TrackBreadth::MaxContent),
            ("auto", TrackBreadth::Auto),
        ] {
            if self.eat_word(word) {
                return Ok(b);
            }
        }
        let v = self.number()?;
        if self.eat_word("px") {
            Ok(TrackBreadth::Px(v))
        } else if self.eat_word("fr") {
            Ok(TrackBreadth::Fr(v))
        } else if self.eat('%') {
            Ok(TrackBreadth::Percent(v))
        } else if v == 0.0 {
            Ok(TrackBreadth::Px(0.0))
        } else {
            Err(format!("{} needs a unit: px, % or fr", css_number(v)))
        }
    }

    fn size(&mut self) -> Result<TrackSize, String> {
        if self.eat_word("minmax(") {
            let min = self.breadth()?;
            self.expect(',')?;
            let max = self.breadth()?;
            self.expect(')')?;
            Ok(TrackSize::MinMax { min, max })
        } else {
            Ok(TrackSize::Breadth(self.breadth()?))
        }
    }
}
