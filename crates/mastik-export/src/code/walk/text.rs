//! The walk's text: a text layer's paragraphs and runs, and the classes of the
//! text styles it wears.

use super::*;

impl Walk<'_> {
    /// A text node: the face on the element, a `p` per paragraph, its runs as
    /// [`Self::run`] writes them, and the content already cased as the canvas
    /// cases it. `shared` is text a pinned group scales, whose box is a wrap
    /// width whatever its sizing (`container::resized`). `in_flow` text wraps
    /// by its stored sizing, as the layout keeps each mode's meaning.
    pub(super) fn text(&mut self, el: &mut Element, node: &Node, shared: bool, in_flow: bool) {
        let kind = self.res.used_kind_of(node);
        let NodeKind::Text {
            content,
            style,
            spans,
            block,
            sizing,
            ..
        } = kind
        else {
            return;
        };
        let paint = self.doc.resolved_paint(node.id(), node.paint());
        let ink = paint
            .fills
            .iter()
            .zip(&node.paint().fills)
            .find(|(f, _)| f.visible)
            .map(|(f, stored)| (f.brush.drawn().clone(), &stored.brush, stored.id));
        let colour = match ink {
            Some((_, BrushSource::Bound { var, alpha }, id)) => {
                Some((self.tokens.color(*var, *alpha), id))
            }
            Some((Brush::Solid(c), _, id)) => Some((css::color(c, 1.0), id)),
            _ => None,
        };
        match colour {
            // A keyed colour is written through its custom property.
            Some((c, id)) => match self
                .value_vars(node)
                .into_iter()
                .find(|(p, _)| *p == mastik_core::motion::Property::Fill(id))
            {
                Some((_, name)) => {
                    el.set(name, c.clone());
                    el.set("color", format!("var({name}, {c})"));
                }
                None => el.set("color", c),
            },
            // Text with no ink is black, as on the canvas.
            None => el.set("color", "#000000"),
        }
        for (p, v) in face(style, None) {
            el.set(p, v);
        }
        let vars = node.text_vars();
        let content_var = vars[mastik_core::variable::TEXT_CONTENT];
        if let Some(var) = vars[mastik_core::variable::TEXT_FAMILY] {
            el.set(
                "font-family",
                format!("{}, sans-serif", self.tokens.var(var)),
            );
        }
        // A bound type number in the unit its literal holds, a % as hundredths of
        // an em, within the ranges the model keeps it to (`variable::TextVars`).
        let em = |l: Option<mastik_core::Length>| matches!(l, Some(mastik_core::Length::Em(_)));
        if let Some(var) = vars[mastik_core::variable::TEXT_SIZE] {
            el.set("font-size", format!("max(1px, {})", self.tokens.px(var)));
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_WEIGHT] {
            el.set(
                "font-weight",
                format!("clamp(1, round({}), 1000)", self.tokens.var(var)),
            );
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_LINE_HEIGHT] {
            let v = match em(style.line_height) {
                true => format!("max(0, calc({} / 100))", self.tokens.var(var)),
                false => self.tokens.px_floored(var),
            };
            el.set("line-height", v);
        }
        if let Some(var) = vars[mastik_core::variable::TEXT_LETTER_SPACING] {
            let v = match em(Some(style.letter_spacing)) {
                true => format!("calc({} * 0.01em)", self.tokens.var(var)),
                false => self.tokens.px(var),
            };
            el.set("letter-spacing", v);
        }
        // A content that varies by mode is each mode's text, shown by a hidden
        // token of that mode; a property's value replaces it anyway.
        let prop = self
            .file
            .bound
            .get(&node.id())
            .is_some_and(|b| b.kind == PropKind::Text);
        let by_mode = content_var
            .filter(|v| !prop && tokens::varies(self.doc, *v))
            .and_then(|v| Some((v, tokens::strings_by_mode(self.doc, v)?)));
        if let Some(var) = content_var
            && tokens::varies(self.doc, var)
            && by_mode.is_none()
        {
            self.report.approximate(format!(
                "text {}: its content is bound to a variable and written for one mode",
                label(node)
            ));
        }
        // CSS's `normal` reads a different metrics table per browser and platform,
        // so an automatic line height is written as the height the canvas laid.
        let runs = spans.runs(style, content.len());
        if style.line_height.is_none()
            && let Some(layout) = self.res.text_layout(node.id())
        {
            el.set("line-height", px(layout.line_height));
            if runs.iter().any(|(_, s)| {
                s.line_height.is_none()
                    && (s.font_size != style.font_size || s.font_family != style.font_family)
            }) {
                self.report.approximate(format!(
                    "text {}: an automatic line height under a run of another size or font",
                    label(node)
                ));
            }
        }
        el.text_class = self.text_class(node, el);
        // On each paragraph, not here: the indentation between `p`s would be kept.
        let wraps_by = match (in_flow, node.kind()) {
            (true, NodeKind::Text { sizing, .. }) => sizing,
            _ => sizing,
        };
        let white_space = if matches!(wraps_by, TextSizing::Auto) && !shared {
            "pre"
        } else {
            "pre-wrap"
        };
        if block.vertical_align != mastik_core::VerticalAlign::Top {
            el.set("display", "flex");
            el.set("flex-direction", "column");
            el.set(
                "justify-content",
                match block.vertical_align {
                    mastik_core::VerticalAlign::Middle => "center",
                    _ => "flex-end",
                },
            );
        }
        // CSS's `text-overflow` never fires on text that wraps, and the canvas's
        // cut is its own.
        if block.overflow != mastik_core::TextOverflow::Visible {
            el.set("overflow", "hidden");
            if block.overflow == mastik_core::TextOverflow::Ellipsis
                && self.res.text_layout(node.id()).is_some_and(|l| l.truncated)
            {
                self.report.approximate(format!(
                    "text {}: an ellipsis where the text overflows",
                    label(node)
                ));
            }
        }
        if block.max_lines > 0 || block.trim != mastik_core::BoxTrim::None {
            self.report
                .approximate(format!("text {}: a line limit or box trim", label(node)));
        }
        // The canvas's shaper infers the base direction, which the page does not.
        if content.chars().any(right_to_left) {
            self.report
                .approximate(format!("text {}: right-to-left text", label(node)));
        }
        let versions: Vec<(String, Option<String>)> = match by_mode {
            Some((var, values)) => values
                .into_iter()
                .map(|(text, modes)| {
                    let t = self.doc.variables();
                    let show = self.tokens.shown_in(t, var, modes, "contents");
                    (text, show)
                })
                .collect(),
            None => vec![(content.to_string(), None)],
        };
        for (content, show) in versions {
            let paras = self.paragraphs(el, node, &content, white_space, kind);
            match show {
                Some(display) => {
                    let mut wrap = Element::new(
                        "span",
                        self.file
                            .classes
                            .mint(&format!("{} mode", el.class), "mode"),
                    );
                    wrap.set("display", display);
                    wrap.children = paras;
                    el.children.push(Child::Element(Box::new(wrap)));
                }
                None => el.children.extend(paras),
            }
        }
    }

    /// The class of the text style `node` wears, made the first time one is
    /// met: the style's face, an automatic line height as the px `el` (its first
    /// user) was laid at. A user laid at another height keeps its own.
    pub(super) fn text_class(&mut self, node: &Node, el: &Element) -> Option<Rc<TextClass>> {
        let id = node.styles().text?;
        if let Some((_, t)) = self.text_classes.iter().find(|(s, _)| *s == id) {
            return Some(t.clone());
        }
        let StyleValue::Text(ts) = &self.doc.styles().get(id)?.value else {
            return None;
        };
        // A colour a hand-written file left in the style is no part of it.
        let mut style = face(&mastik_core::style::type_part(ts), None);
        if ts.line_height.is_none()
            && let Some((_, laid)) = el.style.iter().find(|(p, _)| *p == "line-height")
            && let Some(slot) = style.iter_mut().find(|(p, _)| *p == "line-height")
        {
            slot.1 = laid.clone();
        }
        let class = Rc::new(TextClass {
            class: self.text_names.get(&id)?.clone(),
            style,
        });
        self.text_classes.push((id, class.clone()));
        Some(class)
    }

    /// `content`'s paragraphs as text `node` (drawn as `kind`) writes them under
    /// `el`: a `p` each holding its runs, the content cased as the canvas cases it.
    pub(super) fn paragraphs(
        &mut self,
        el: &Element,
        node: &Node,
        content: &str,
        white_space: &str,
        kind: &NodeKind,
    ) -> Vec<Child> {
        let NodeKind::Text {
            style,
            spans,
            para_spans,
            paragraph,
            ..
        } = kind
        else {
            return Vec::new();
        };
        let runs = spans.runs(style, content.len());
        // Length-preserving, so the runs' ranges index it as they do `content`.
        let cased = mastik_core::text::cased_text(content, &runs);
        let shown = cased.as_deref().unwrap_or(content);
        let vars = node.text_vars();
        let mut out = Vec::new();
        let mut start = 0;
        let mut first = true;
        for para in content.split('\n') {
            let end = start + para.len();
            let p_style = para_spans.resolve(paragraph, start);
            let mut p = Element::new("p", String::new());
            let mut decl: Vec<(&'static str, String)> = Vec::new();
            decl.push(("margin", "0".into()));
            let wraps = p_style.wrap == mastik_core::WrapMode::Wrap;
            decl.push((
                "white-space",
                if wraps { white_space } else { "pre" }.into(),
            ));
            // A paragraph with no spacing of its own draws the bound default —
            // asked of the spans, since one of its own may equal this mode's value.
            let own = para_spans.as_slice().iter().any(|s| {
                (s.start..s.end).contains(&start)
                    && matches!(s.attr, mastik_core::ParaAttr::Spacing(_))
            });
            let bound = vars[mastik_core::variable::TEXT_PARAGRAPH_SPACING].filter(|_| !own);
            if !first && let Some(var) = bound {
                let v = match paragraph.spacing {
                    mastik_core::Length::Em(_) => {
                        format!("calc({} * 0.01em)", self.tokens.var(var))
                    }
                    mastik_core::Length::Px(_) => self.tokens.px(var),
                };
                decl.push(("margin-top", v));
            } else if !first && !p_style.spacing.is_zero() {
                decl.push(("margin-top", px(p_style.spacing.resolve(style.font_size))));
            }
            decl.push((
                "text-align",
                text_align(p_style.align, p_style.direction).into(),
            ));
            // The model only translates the last line, as `text-align-last` does.
            if p_style.align == mastik_core::TextAlign::Justify {
                match p_style.justify_last {
                    mastik_core::JustifyLast::Start => {}
                    mastik_core::JustifyLast::Center => {
                        decl.push(("text-align-last", "center".into()))
                    }
                    mastik_core::JustifyLast::End => decl.push(("text-align-last", "right".into())),
                }
            }
            match p_style.word_break {
                mastik_core::WordBreak::Normal => {}
                mastik_core::WordBreak::BreakAll => decl.push(("word-break", "break-all".into())),
                mastik_core::WordBreak::KeepAll => decl.push(("word-break", "keep-all".into())),
            }
            match p_style.overflow_wrap {
                mastik_core::OverflowWrap::Normal => {}
                mastik_core::OverflowWrap::Anywhere => {
                    decl.push(("overflow-wrap", "anywhere".into()))
                }
                mastik_core::OverflowWrap::BreakWord => {
                    decl.push(("overflow-wrap", "break-word".into()))
                }
            }
            if p_style.optical_margins {
                self.report
                    .approximate(format!("text {}: optical margin alignment", label(node)));
            }
            if !p_style.indent.is_zero() {
                if p_style.hanging {
                    self.report
                        .approximate(format!("text {}: a hanging indent", label(node)));
                }
                decl.push(("text-indent", px(p_style.indent.resolve(style.font_size))));
            }
            if !p_style.indent_start.is_zero() {
                decl.push((
                    "padding-inline-start",
                    px(p_style.indent_start.resolve(style.font_size)),
                ));
            }
            if !p_style.indent_end.is_zero() {
                decl.push((
                    "padding-inline-end",
                    px(p_style.indent_end.resolve(style.font_size)),
                ));
            }
            if p_style.marker.is_some() || p_style.level > 0 {
                self.report
                    .approximate(format!("text {}: list markers", label(node)));
            }
            p.style = decl;
            p.class = self.file.classes.mint(&format!("{} p", el.class), "p");
            for (range, s) in &runs {
                let lo = range.start.max(start);
                let hi = range.end.min(end);
                if lo >= hi {
                    continue;
                }
                let text = Child::Text(shown[lo..hi].to_string());
                let run = self.run(text, s, style, node, &el.class);
                p.children.push(run);
            }
            // An empty paragraph still takes a line.
            if p.children.is_empty() {
                p.children.push(Child::Break);
            }
            out.push(Child::Element(Box::new(p)));
            start = end + 1;
            first = false;
        }
        out
    }

    /// One run's `content` in its own inline box where it needs one: for a face
    /// differing from the node's `base`, a baseline shift (moving the ink, not the
    /// line, as the model does), or a decoration. A decoration is drawn by the box
    /// carrying it and cannot be taken off below it, so it is never the node's:
    /// both on one run nest, the underline outside.
    pub(super) fn run(
        &mut self,
        content: Child,
        s: &TextStyle,
        base: &TextStyle,
        node: &Node,
        class: &str,
    ) -> Child {
        let mut own = face(s, Some(base));
        // A letter spacing bound in em follows the mode at the run's own size,
        // as the node's does: a px literal would hold the exported mode's.
        if let Some(var) = node.text_vars()[mastik_core::variable::TEXT_LETTER_SPACING]
            && matches!(base.letter_spacing, mastik_core::Length::Em(_))
            && s.letter_spacing == base.letter_spacing
            && let Some(at) = own.iter().position(|(k, _)| *k == "letter-spacing")
        {
            own[at].1 = format!("calc({} * 0.01em)", self.tokens.var(var));
        }
        let shift = s.baseline_shift.resolve(s.font_size);
        if shift != 0.0 {
            own.push(("position", "relative".into()));
            own.push(("top", px(-shift)));
        }
        let under = s
            .underline
            .as_ref()
            .map(|d| self.decoration(node, "underline", d, s));
        let strike = s
            .strikethrough
            .as_ref()
            .map(|d| self.decoration(node, "line-through", d, s));
        let span = |walk: &mut Self, style: Vec<(&'static str, String)>, child: Child| {
            let mut e = Element::new(
                "span",
                walk.file.classes.mint(&format!("{class} span"), "span"),
            );
            e.style = style;
            e.children.push(child);
            Child::Element(Box::new(e))
        };
        match (under, strike) {
            (Some(mut u), Some(t)) => {
                let inner = span(self, t, content);
                own.append(&mut u);
                span(self, own, inner)
            }
            (None, None) if own.is_empty() => content,
            (u, t) => {
                own.extend(u.or(t).unwrap_or_default());
                span(self, own, content)
            }
        }
    }

    /// An underline or a strikethrough (`line`) as the declarations of the box
    /// drawing it. The font decides an absent thickness or offset on both sides;
    /// a style CSS draws its own way, or a strikethrough's offset, is reported.
    pub(super) fn decoration(
        &mut self,
        node: &Node,
        line: &'static str,
        d: &mastik_core::Decoration,
        s: &TextStyle,
    ) -> Vec<(&'static str, String)> {
        let what = if line == "underline" {
            "underline"
        } else {
            "strikethrough"
        };
        let mut out = vec![("text-decoration-line", line.to_string())];
        let style = match d.style {
            mastik_core::LineStyle::Solid => None,
            mastik_core::LineStyle::Dashed => Some("dashed"),
            mastik_core::LineStyle::Dotted => Some("dotted"),
            mastik_core::LineStyle::Wavy => Some("wavy"),
        };
        if let Some(style) = style {
            out.push(("text-decoration-style", style.into()));
            self.report.approximate(format!(
                "text {}: a dashed, dotted or wavy {what}",
                label(node)
            ));
        }
        if let Some(c) = d.color {
            out.push(("text-decoration-color", css::color(c, 1.0)));
        }
        let thickness = d
            .thickness
            .map_or("from-font".into(), |t| px(t.resolve(s.font_size)));
        out.push(("text-decoration-thickness", thickness));
        if line == "underline" {
            match d.offset {
                // The model's offset is up from the baseline, CSS's down.
                Some(o) => out.push(("text-underline-offset", px(-o.resolve(s.font_size)))),
                None => out.push(("text-underline-position", "from-font".into())),
            }
            if !d.skip_ink {
                out.push(("text-decoration-skip-ink", "none".into()));
            }
        } else if d.offset.is_some() {
            self.report.approximate(format!(
                "text {}: a strikethrough moved off the font's position",
                label(node)
            ));
        }
        out
    }
}

/// `a` under `direction`, as the model resolves it: an explicit direction only
/// picks the side `Start` and `End` mean, the base direction staying the
/// content's.
fn text_align(a: mastik_core::TextAlign, direction: mastik_core::TextDirection) -> &'static str {
    use mastik_core::TextAlign as A;
    use mastik_core::TextDirection as D;
    match (a, direction) {
        (A::Start, D::Auto) => "start",
        (A::End, D::Auto) => "end",
        (A::Start, D::Ltr) | (A::End, D::Rtl) | (A::Left, _) => "left",
        (A::End, D::Ltr) | (A::Start, D::Rtl) | (A::Right, _) => "right",
        (A::Center, _) => "center",
        (A::Justify, _) => "justify",
    }
}

/// Whether `c` belongs to a right-to-left script.
fn right_to_left(c: char) -> bool {
    matches!(
        c as u32,
        0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF
    )
}
