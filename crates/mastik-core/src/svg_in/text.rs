//! `<text>`: a text element's runs and positioned `<tspan>`s as text nodes placed
//! by their baseline, its `<textPath>` rail, and the font family it can have.

use super::*;

impl<'d, 'input> Builder<'_, 'd, 'input> {
    /// A `<text>` element, as one text node per positioned run.
    ///
    /// A positioned `<tspan>` starts a new node (Illustrator: one per line); a bare one
    /// is a style run, becoming character spans that [`Builder::text_node`] shifts for
    /// its trim. Rejoining paragraphs is a decided non-goal. Any new `Style` field must
    /// be compared below or it is lost silently.
    pub(super) fn text(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        inherited: &Style,
    ) -> Vec<NodeId> {
        let mut made = Vec::new();
        let mut pending = String::new();
        let mut at = self.start_of(el, inherited.font_size, (0.0, 0.0));
        // Only the first `<textPath>` is read (a text node holds one rail).
        let rail_el = el.children().find(|c| c.has_tag_name("textPath"));
        if el.children().filter(|c| c.has_tag_name("textPath")).count() > 1 {
            self.skip("text (second textPath on one element)");
        }
        // Illustrator's `<textPath>` carries its own `fill` and `font-*`.
        let resolved = match rail_el {
            Some(tp) => resolve(tp, inherited, &self.gradients),
            None => inherited.clone(),
        };
        // `startOffset` is kept as a percentage only: a length would need the arc
        // length `PathWarp` owns, so it is reported and dropped.
        let rail_offset = rail_el
            .and_then(|tp| tp.attribute("startOffset"))
            .map(str::trim)
            .and_then(|v| match v.strip_suffix('%') {
                // `NaN%` parses; the model refuses it.
                Some(p) => p
                    .trim()
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .map(|n| n / 100.0),
                None => {
                    // `0` is `0%` in every unit there is, so it costs no report.
                    let zero = v.parse::<f64>().is_ok_and(|n| n == 0.0);
                    (!zero).then(|| {
                        self.approximate("textPath (startOffset in user units)");
                        0.0
                    })
                }
            })
            .unwrap_or(0.0);
        let rail = rail_el.and_then(|tp| self.rail_of(tp));
        let body = rail_el.unwrap_or(el);
        let beside_rail = |c: &roxmltree::Node<'_, '_>| {
            (c.is_text() && !c.text().unwrap_or_default().trim().is_empty())
                || c.has_tag_name("tspan")
                || c.has_tag_name("a")
        };
        if rail_el.is_some() && el.children().any(|c| beside_rail(&c)) {
            self.skip("text (outside its textPath)");
        }
        let inherited = &resolved;
        let mut run_style = inherited.clone();
        let outer = self.transform_of(el);
        // A positioned `<tspan>` supplies its run's id, opacity and font.
        let mut run_el = el;
        // The spans the finished node owes, as `(start, end)` into `pending`.
        let mut spans: Vec<(usize, usize, crate::typography::CharAttr)> = Vec::new();

        let mut pieces = Vec::new();
        self.text_pieces(body, inherited, &mut pieces);

        for piece in pieces {
            let (text, child, s) = match piece {
                TextPiece::Break(child, s) => {
                    if let Some(id) = self.text_node(
                        run_el,
                        el,
                        parent,
                        &pending,
                        at,
                        &run_style,
                        outer,
                        &spans,
                        rail.as_ref(),
                        rail_offset,
                    ) {
                        made.push(id);
                    }
                    pending.clear();
                    spans.clear();
                    at = self.start_of(child, s.font_size, at);
                    run_style = s;
                    run_el = child;
                    continue;
                }
                TextPiece::Run(text, child, s) => (text, child, s),
            };
            let start = pending.len();
            push_collapsed(&mut pending, text);
            // The run's own element needs no span; the gradient arm below would
            // double-report a positioned `<tspan fill="url(#g)">` with `text_node`.
            if child == run_el {
                continue;
            }
            let end = pending.len();
            match solid_fill(&s) {
                Some(c) if ink(&s) != ink(&run_style) => {
                    spans.push((start, end, CharAttr::Color(Some(c))));
                }
                // A gradient stated on the `<tspan>` itself, which a `CharAttr` cannot
                // hold; one the run merely inherits is its own paint.
                None if property(child, "fill", &self.gradients.css).is_some() => {
                    self.approximate("text (per-run style)");
                }
                _ => {}
            }
            if s.stroke.is_some() != run_style.stroke.is_some() {
                self.approximate("text (per-run style)");
            }
            // A value equal to the node's own is pushed anyway and dropped by
            // `Spans::normalize`, so `"Foo, Arial"` against `"Arial"` cannot disagree.
            if s.font_size != run_style.font_size {
                spans.push((start, end, CharAttr::Size(s.font_size)));
            }
            if s.weight != run_style.weight {
                spans.push((start, end, CharAttr::Weight(s.weight)));
            }
            if s.italic != run_style.italic {
                spans.push((start, end, CharAttr::Italic(s.italic)));
            }
            spans.extend(
                spacing_and_lines(&s)
                    .into_iter()
                    .zip(spacing_and_lines(&run_style))
                    .filter(|(a, b)| a != b)
                    .map(|(a, _)| (start, end, a)),
            );
            if s.font_family != run_style.font_family
                && let Some(list) = s.font_family.clone()
                && let Some(f) = self.pick_family(&list)
            {
                spans.push((start, end, CharAttr::Family(f)));
            }
        }
        if let Some(id) = self.text_node(
            run_el,
            el,
            parent,
            &pending,
            at,
            &run_style,
            outer,
            &spans,
            rail.as_ref(),
            rail_offset,
        ) {
            made.push(id);
        }
        made
    }

    /// A `<text>`'s content flattened into runs, at whatever depth the file states
    /// them: one piece per text node, with the innermost element it came from and that
    /// element's resolved [`Style`], so `<tspan>x<tspan>y</tspan>z</tspan>` is three
    /// pieces and `z` reads the outer tspan's style.
    fn text_pieces(
        &self,
        node: roxmltree::Node<'d, 'input>,
        inherited: &Style,
        out: &mut Vec<TextPiece<'d, 'input>>,
    ) {
        for child in node.children() {
            if child.is_text() {
                out.push(TextPiece::Run(
                    child.text().unwrap_or_default(),
                    node,
                    inherited.clone(),
                ));
                continue;
            }
            // An `<a>` in text is a bare run: its href is not held.
            if !(child.has_tag_name("tspan") || child.has_tag_name("a")) {
                continue;
            }
            let s = resolve(child, inherited, &self.gradients);
            if child.has_attribute("x") || child.has_attribute("y") {
                out.push(TextPiece::Break(child, s.clone()));
            }
            self.text_pieces(child, &s, out);
        }
    }

    /// Where a run positioned by `el` (a `<text>`, or a `<tspan>` with `x` or
    /// `y`) starts: the first of its `x`/`y` lists, else `from`'s, moved by the
    /// first of its `dx`/`dy`, an `em` read against `font_size`. Per-glyph
    /// entries past the first are approximated away.
    fn start_of(
        &mut self,
        el: roxmltree::Node<'_, '_>,
        font_size: f64,
        from: (f64, f64),
    ) -> (f64, f64) {
        let mut lossy = false;
        let mut axis = |abs: &str, rel: &str, from: f64| {
            let list = |name: &str| -> Vec<f64> {
                el.attribute(name).map_or_else(Vec::new, |v| {
                    v.split(|c: char| c.is_whitespace() || c == ',')
                        .filter(|s| !s.is_empty())
                        .filter_map(|s| match s.strip_suffix("em") {
                            Some(n) => n.trim().parse::<f64>().ok().map(|n| n * font_size),
                            None => parse_len(s),
                        })
                        .filter(|f| f.is_finite())
                        .collect()
                })
            };
            let (a, d) = (list(abs), list(rel));
            lossy |= a.len() > 1 || d.len() > 1;
            // Two finite numbers may sum past the range; the shift is then dropped.
            let start = a.first().copied().unwrap_or(from);
            Some(start + d.first().copied().unwrap_or(0.0))
                .filter(|v| v.is_finite())
                .unwrap_or(start)
        };
        let at = (axis("x", "dx", from.0), axis("y", "dy", from.1));
        if lossy {
            self.approximate("text (per-glyph positions)");
        }
        at
    }

    /// The curve a `<textPath>` names, the inverse of `svg::collect_defs`. The target's
    /// own `transform` is ignored, per SVG (unlike `<use>`), but reported. `None`, with
    /// a report, for a missing `href`, an absent target or no usable `d`.
    fn rail_of(&mut self, tp: roxmltree::Node<'d, 'input>) -> Option<BezPath> {
        let Some(href) = tp
            .attribute("href")
            .or_else(|| tp.attribute(("http://www.w3.org/1999/xlink", "href")))
        else {
            self.skip("textPath (no href)");
            return None;
        };
        let Some(target) = href
            .trim()
            .strip_prefix('#')
            .and_then(|id| self.gradients.ids.get(id))
            .copied()
        else {
            self.skip("textPath (href resolves to nothing)");
            return None;
        };
        let Some(path) = target
            .attribute("d")
            .and_then(|d| BezPath::from_svg(d).ok())
            // Finiteness too, as in the `"path"` arm: `apply` refuses an infinite one.
            .filter(|p: &BezPath| !p.is_empty() && crate::node::path_is_finite(p))
        else {
            self.skip("textPath (target has no usable path)");
            return None;
        };
        if target.has_attribute("transform") {
            self.approximate("textPath (transform on the referenced path)");
        }
        Some(path)
    }

    /// The first family in a CSS `font-family` list that this machine actually has,
    /// reporting a substitution when it has none of them.
    ///
    /// A `font-family` is a preference order, so the head is not taken regardless.
    /// `None` means nothing was available and the substitution is already reported.
    fn pick_family(&mut self, list: &str) -> Option<String> {
        let found = css_families(list)
            .into_iter()
            .find(|f| crate::text::is_family_available(f));
        if found.is_none() {
            self.approximate("text (font substituted)");
        }
        found
    }

    /// One text node holding `content`, with its first baseline at `at`.
    ///
    /// SVG places text by baseline and this model by box, so the text is laid out
    /// headlessly to get the shaped ascent; `text-anchor` is folded into the placement.
    /// `runs` are span ranges against the untrimmed `content`, which this trim shifts;
    /// its front trim is structurally zero ([`push_collapsed`] emits no leading space).
    // `clippy::duplicated_attributes` is silent on an item inside an `impl`, so a
    // repeat of the attribute below is caught by `tests/all/duplicated_attributes.rs`.
    #[allow(clippy::too_many_arguments)]
    fn text_node(
        &mut self,
        el: roxmltree::Node<'d, 'input>,
        text_el: roxmltree::Node<'d, 'input>,
        parent: NodeId,
        content: &str,
        at: (f64, f64),
        style: &Style,
        outer: Affine,
        runs: &[(usize, usize, CharAttr)],
        rail: Option<&BezPath>,
        rail_offset: f64,
    ) -> Option<NodeId> {
        // The same [`XML_SPACE`] set [`push_collapsed`] collapses; `lead` re-bases every
        // span's byte range.
        let lead = content.len() - content.trim_start_matches(XML_SPACE).len();
        let content = content.trim_matches(XML_SPACE);
        if content.is_empty() {
            return None;
        }
        let railed = rail.map_or(0, |r| std::mem::size_of_val(r.elements()));
        if !self.carry(content.len() + railed) {
            return None;
        }
        // Through the setters, not a struct literal: spans go through the same size and
        // weight clamp, so a raw default could never equal an out-of-range span.
        let mut ts = crate::typography::TextStyle::default()
            .with(CharAttr::Size(style.font_size))
            .with(CharAttr::Weight(style.weight))
            .with(CharAttr::Italic(style.italic));
        for attr in spacing_and_lines(style) {
            ts.set(attr);
        }
        if let Some(list) = &style.font_family
            && let Some(f) = self.pick_family(list)
        {
            ts.set(CharAttr::Family(f));
        }
        // Through the setter so `fill-opacity` is quantized to 1/255
        // (`typography::canonical_color`); an `f32` 0.5 alpha could never coalesce.
        if let Some(c) = solid_fill(style) {
            ts.set(crate::typography::CharAttr::Color(Some(c)));
        } else if style.fill.is_some() {
            // `TextStyle::color` is a colour, so a gradient falls back to the default
            // ink; reported here, the only place that sees a whole node's fill.
            self.approximate("text (gradient fill)");
        }

        let mut spans = crate::typography::CharSpans::default();
        for (start, end, attr) in runs {
            let start = start.saturating_sub(lead).min(content.len());
            let end = end.saturating_sub(lead).min(content.len());
            if start < end {
                spans.set(start..end, attr.clone(), &ts);
            }
        }
        // A span covering every byte is a default: hoist it onto the node style, else
        // this app's own output (font on a lone `<tspan>`) would carry a full-coverage
        // span over a node saying otherwise.
        let whole: Vec<CharAttr> = spans
            .as_slice()
            .iter()
            .filter(|s| s.start == 0 && s.end == content.len())
            .map(|s| s.attr.clone())
            .collect();
        for attr in whole {
            let kind = attr.kind();
            ts.set(attr);
            spans.clear(0..content.len(), kind, &ts);
        }
        let para_spans = crate::typography::ParaSpans::default();
        let mut paragraph = crate::typography::ParagraphStyle::default();
        // On a rail the anchor becomes `align`: railed text has no `x` to shift from.
        if rail.is_some() {
            paragraph.align = match style.anchor {
                Anchor::Middle => crate::typography::TextAlign::Center,
                Anchor::End => crate::typography::TextAlign::End,
                Anchor::Start => crate::typography::TextAlign::Start,
            };
        }
        let block = crate::node::BlockStyle::default();
        let sizing = crate::node::TextSizing::Auto;
        let layout = crate::text::layout(crate::node::TextRef {
            content,
            style: &ts,
            spans: &spans,
            para_spans: &para_spans,
            paragraph: &paragraph,
            block: &block,
            sizing: &sizing,
            on_path: rail,
            // Our writer writes a flip as a reversed rail; only SVG 2's `side="right"`
            // would say otherwise.
            on_path_flip: false,
            on_path_offset: rail_offset,
        });
        // The first glyph's `y` is the baseline below the layout origin.
        let ascent = layout
            .runs
            .first()
            .and_then(|r| r.glyphs.first())
            // 0.8 of the size is the fallback when the text shapes to no glyphs.
            .map_or(ts.font_size * 0.8, |g| f64::from(g.y));
        let shift = match style.anchor {
            Anchor::Middle => layout.size.width * 0.5,
            Anchor::End => layout.size.width,
            Anchor::Start => 0.0,
        };

        // A rail places the node itself; the baseline shift would lift it off the curve.
        let local = match rail {
            Some(_) => Affine::IDENTITY,
            None => Affine::translate((at.0 - shift - layout.origin.x, at.1 - ascent)),
        };
        let transform = self.compose(outer, local);
        let id = self.ids.mint();
        self.push(Operation::CreateNode {
            id,
            parent,
            index: self.index_in(parent),
            kind: NodeKind::Text {
                content: content.to_string(),
                style: Box::new(ts),
                spans,
                para_spans,
                paragraph,
                block,
                sizing,
                on_path: rail.cloned().map(Box::new),
                on_path_flip: false,
                on_path_offset: rail_offset,
            },
            // The `<text>`'s transform (`outer`), not `el`'s: `el` may be a `<tspan>`.
            transform: Some(transform),
            name: element_name(el),
        });
        self.shapes += 1;
        self.chrome(el, id, style.current, style.hidden, Some(text_el));
        Some(id)
    }
}

/// `style`'s spacing and decoration lines, as the character attributes a text
/// node or span holds them in, always in this order.
fn spacing_and_lines(style: &Style) -> [CharAttr; 4] {
    use crate::typography::{Decoration, Length};
    let line = |on: bool| on.then(Decoration::default);
    [
        CharAttr::LetterSpacing(Length::Px(style.letter_spacing)),
        CharAttr::WordSpacing(Length::Px(style.word_spacing)),
        CharAttr::Underline(line(style.underline)),
        CharAttr::Strikethrough(line(style.strikethrough)),
    ]
}

/// The family names of a CSS `font-family` list, in order: a quoted name read
/// as a CSS string (a `\` escapes the character after it, and a comma inside it
/// is part of the name), a bare one with its runs of space folded to one.
fn css_families(list: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = list.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else { break };
        let name = match first {
            '"' | '\'' => {
                chars.next();
                let mut s = String::new();
                while let Some(c) = chars.next() {
                    match c {
                        '\\' => s.extend(chars.next()),
                        c if c == first => break,
                        c => s.push(c),
                    }
                }
                while chars.next_if(|c| *c != ',').is_some() {}
                s
            }
            _ => {
                let mut s = String::new();
                while let Some(c) = chars.next_if(|c| *c != ',') {
                    s.push(c);
                }
                s.split_whitespace().collect::<Vec<_>>().join(" ")
            }
        };
        chars.next(); // the comma
        if !name.is_empty() {
            out.push(name);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    /// A quoted family is read as a CSS string, escapes and a comma included; a
    /// bare one has its spaces folded.
    /// flip: `css_families` keeping the `\` of an escape → fails at "escaped".
    #[test]
    fn a_family_list_reads_as_css_does() {
        assert_eq!(
            super::css_families(r#"'Bob\'s Hand', "A\\B", Source  Sans 3 , "x,y", serif"#),
            ["Bob's Hand", "A\\B", "Source Sans 3", "x,y", "serif"],
            "escaped"
        );
    }
}
