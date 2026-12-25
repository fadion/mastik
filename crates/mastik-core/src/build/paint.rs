//! Text styling edits and bulk paint and property edits over a selection: the
//! colour and gradient census, recolouring, the shared-paint reads the panels
//! show, and the writes that set fills, strokes, effects, opacity, blend and radius.

use crate::document::Document;
use crate::id::{IdSource, NodeId};
use crate::image::Brush;
use crate::item::{Keyed, same_values};
use crate::node::{Fill, Node, NodeKind, Stroke};
use crate::op::{Operation, Transaction};
use kurbo::RoundedRectRadii;
use peniko::Color;

use super::{bind_opacity_ops, outermost, writable_nodes};

// --- text styling -----------------------------------------------------------

/// A text layer's styling as an edit of it reads it: the character and paragraph
/// defaults, the runs over each, and the slots bound to variables.
pub struct TextStyling<'a> {
    pub id: NodeId,
    pub style: &'a crate::typography::TextStyle,
    pub spans: &'a crate::typography::CharSpans,
    pub paragraph: &'a crate::typography::ParagraphStyle,
    pub para_spans: &'a crate::typography::ParaSpans,
    pub vars: crate::variable::TextVars,
}

impl<'a> TextStyling<'a> {
    /// `node`'s styling, and its text; `None` for a layer that is not text.
    pub fn of(node: &'a Node) -> Option<(Self, &'a str)> {
        let NodeKind::Text {
            content,
            style,
            spans,
            para_spans,
            paragraph,
            ..
        } = node.kind()
        else {
            return None;
        };
        let styling = Self {
            id: node.id(),
            style,
            spans,
            paragraph,
            para_spans,
            vars: node.text_vars(),
        };
        Some((styling, content))
    }
}

/// Character attributes written as the layer's defaults, each one's runs over
/// `range` dropped, so the attribute holds there. Both ops always come back, with
/// whether they change anything beside them: setting the default alone would leave
/// a run overriding it.
pub fn char_defaults(
    t: &TextStyling<'_>,
    range: std::ops::Range<usize>,
    attrs: Vec<crate::typography::CharAttr>,
) -> (Transaction, bool) {
    let mut style = t.style.clone();
    let mut spans = t.spans.clone();
    let (mut kept, _) = crate::variable::span_defaults(t.vars, &style, t.paragraph);
    for attr in attrs {
        let kind = attr.kind();
        style.set(attr.clone());
        kept.set(attr);
        spans.clear(range.clone(), kind, &kept);
    }
    let changes = style != *t.style || spans != *t.spans;
    let tx = Transaction(vec![
        Operation::SetTextStyle {
            id: t.id,
            style,
            spans: None,
        },
        Operation::SetTextSpans { id: t.id, spans },
    ]);
    (tx, changes)
}

/// Character attribute `kind` rewritten over `range` piece by piece, each piece's
/// own value passed through `convert` with the font size it is drawn at
/// ([`crate::typography::CharSpans::runs_sized`]): the default at the layer's
/// size, and a run wherever a piece then differs from it. A unit switch over runs
/// of several sizes changes the unit, not what is drawn. Pieces are also cut at
/// `cuts`, and `convert` is handed each piece's bytes (the default an empty
/// range at 0). Ops as [`char_defaults`].
pub fn char_converted(
    t: &TextStyling<'_>,
    range: std::ops::Range<usize>,
    kind: crate::typography::CharAttrKind,
    cuts: &[usize],
    convert: impl Fn(
        &crate::typography::CharAttr,
        f64,
        &std::ops::Range<usize>,
    ) -> crate::typography::CharAttr,
) -> (Transaction, bool) {
    let pieces = t.spans.runs_sized(t.style, kind, range.clone(), cuts);
    let mut style = t.style.clone();
    let mut spans = t.spans.clone();
    let (mut kept, _) = crate::variable::span_defaults(t.vars, &style, t.paragraph);
    let default = convert(&style.get(kind), style.font_size, &(0..0));
    style.set(default.clone());
    kept.set(default.clone());
    spans.clear(range, kind, &kept);
    for (at, old, size) in pieces {
        let next = convert(&old, size, &at);
        if next != default {
            spans.set(at, next, &kept);
        }
    }
    let changes = style != *t.style || spans != *t.spans;
    let tx = Transaction(vec![
        Operation::SetTextStyle {
            id: t.id,
            style,
            spans: None,
        },
        Operation::SetTextSpans { id: t.id, spans },
    ]);
    (tx, changes)
}

/// [`char_defaults`]' paragraph twin, down to the order of the two ops: the style
/// op re-states the run list, then the runs op installs the one computed here.
pub fn para_defaults(
    t: &TextStyling<'_>,
    range: std::ops::Range<usize>,
    attrs: Vec<crate::typography::ParaAttr>,
) -> (Transaction, bool) {
    para_defaults_and_runs(t, range, attrs, Vec::new())
}

/// [`para_defaults`], then each of `runs` set over its own paragraphs, in one
/// transaction: a write whose companion attribute only some paragraphs take
/// (a list marker's gutter, where the start indent is zero).
pub fn para_defaults_and_runs(
    t: &TextStyling<'_>,
    range: std::ops::Range<usize>,
    attrs: Vec<crate::typography::ParaAttr>,
    runs: Vec<(std::ops::Range<usize>, crate::typography::ParaAttr)>,
) -> (Transaction, bool) {
    let mut paragraph = t.paragraph.clone();
    let mut spans = t.para_spans.clone();
    let (_, mut kept) = crate::variable::span_defaults(t.vars, t.style, &paragraph);
    for attr in attrs {
        let kind = attr.kind();
        paragraph.set(attr);
        kept.set(attr);
        spans.clear(range.clone(), kind, &kept);
    }
    for (at, attr) in runs {
        spans.set(at, attr, &kept);
    }
    let changes = paragraph != *t.paragraph || spans != *t.para_spans;
    let tx = Transaction(vec![
        Operation::SetParagraphStyle {
            id: t.id,
            paragraph,
            spans: None,
        },
        Operation::SetParagraphSpans { id: t.id, spans },
    ]);
    (tx, changes)
}

/// Character attributes as runs over `range` of the text, the defaults kept, as
/// the text editor styles a selection.
pub fn char_runs(
    t: &TextStyling<'_>,
    range: std::ops::Range<usize>,
    attrs: Vec<crate::typography::CharAttr>,
) -> Transaction {
    let mut spans = t.spans.clone();
    let (kept, _) = crate::variable::span_defaults(t.vars, t.style, t.paragraph);
    for attr in attrs {
        spans.set(range.clone(), attr, &kept);
    }
    Transaction(vec![Operation::SetTextSpans { id: t.id, spans }])
}

/// Paragraph attributes as runs over the paragraphs `range` of `content` reaches
/// (`text::paragraph_bounds`), the defaults kept.
pub fn para_runs(
    t: &TextStyling<'_>,
    content: &str,
    range: std::ops::Range<usize>,
    attrs: Vec<crate::typography::ParaAttr>,
) -> Transaction {
    let mut spans = t.para_spans.clone();
    let (_, kept) = crate::variable::span_defaults(t.vars, t.style, t.paragraph);
    let range = crate::text::paragraph_bounds(content, range);
    for attr in attrs {
        spans.set(range.clone(), attr, &kept);
    }
    Transaction(vec![Operation::SetParagraphSpans { id: t.id, spans }])
}

// --- bulk property edits over a selection ---------------------------------

/// One colour found inside a selection, the places that use it, and the layers
/// they belong to.
#[derive(Clone, Debug, PartialEq)]
pub struct ColorUse {
    pub color: Color,
    /// Every fill, stroke and text colour carrying this exact colour; a layer
    /// whose fill and stroke match counts twice, so use `nodes` beside a select
    /// button.
    pub uses: usize,
    /// The distinct layers carrying it, in document order.
    pub nodes: Vec<NodeId>,
}

/// The distinct solid colours inside the subtrees rooted at `ids`, most-used
/// first.
///
/// Pass the root for the whole document. Solids only: a gradient has no single
/// swatch for [`recolor`]. Hidden paints count, or the old colour would reappear
/// when the fill is switched back on; so do a text's style and run colours,
/// which it draws in over its fills.
pub fn colors_in(doc: &Document, ids: &[NodeId]) -> Vec<ColorUse> {
    census(doc, ids, |brush| match brush {
        Brush::Solid(c) => Some(c.to_rgba8().to_u8_array()),
        _ => None,
    })
    .into_iter()
    .map(|([r, g, b, a], uses, nodes, _)| ColorUse {
        color: Color::from_rgba8(r, g, b, a),
        uses,
        nodes,
    })
    .collect()
}

/// One place a paint sits: a node, which of its two lists, and where in it.
///
/// Small, `Copy` and `Eq` so a UI slot can carry it, and a location survives an
/// edit that a value key (the old brush) does not.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PaintAt {
    pub node: NodeId,
    pub target: PaintTarget,
    pub index: usize,
}

/// One gradient found inside a selection, and where it is used. [`ColorUse`]'s
/// twin, and the fields mean the same things.
#[derive(Clone, Debug, PartialEq)]
pub struct GradientUse {
    /// The gradient itself, exactly as the artwork holds it.
    pub brush: Brush,
    pub uses: usize,
    pub nodes: Vec<NodeId>,
    /// The first place found, in document order; the edit reaches all uses
    /// ([`repaint`]).
    pub at: PaintAt,
}

/// The distinct **gradients** inside the subtrees rooted at `ids`, most-used first.
///
/// [`colors_in`]'s twin, over the paints it leaves out. Keyed by the whole `Brush`,
/// since two ramps of the same colours at different angles are two gradients.
pub fn gradients_in(doc: &Document, ids: &[NodeId]) -> Vec<GradientUse> {
    census(doc, ids, |brush| match brush {
        Brush::Gradient(_) => Some(brush.clone()),
        _ => None,
    })
    .into_iter()
    .map(|(brush, uses, nodes, at)| GradientUse {
        brush,
        uses,
        nodes,
        at,
    })
    .collect()
}

/// The walk both public censuses share: every paint in the subtrees, grouped by
/// what `key` makes of its brush (`None` skips it), most-used first.
fn census<K: PartialEq>(
    doc: &Document,
    ids: &[NodeId],
    key: impl Fn(&Brush) -> Option<K>,
) -> Vec<(K, usize, Vec<NodeId>, PaintAt)> {
    let mut counts: Vec<(K, usize, Vec<NodeId>, PaintAt)> = Vec::new();
    let mut bump = |brush: &Brush, at: PaintAt| {
        let Some(k) = key(brush) else { return };
        match counts.iter_mut().find(|(other, _, _, _)| *other == k) {
            Some((_, n, nodes, _)) => {
                *n += 1;
                // Pre-order makes checking the tail enough to stay distinct.
                if nodes.last() != Some(&at.node) {
                    nodes.push(at.node);
                }
            }
            None => counts.push((k, 1, vec![at.node], at)),
        }
    };
    // Literal paints only: a bound paint's colour is its variable's.
    for id in writable_nodes(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        for (i, f) in node.paint().fills.iter().enumerate() {
            let Some(brush) = f.brush.literal() else {
                continue;
            };
            bump(
                brush,
                PaintAt {
                    node: id,
                    target: PaintTarget::Fill,
                    index: i,
                },
            );
        }
        for (i, s) in node.paint().strokes.iter().enumerate() {
            let Some(brush) = s.brush.literal() else {
                continue;
            };
            bump(
                brush,
                PaintAt {
                    node: id,
                    target: PaintTarget::Stroke,
                    index: i,
                },
            );
        }
        // A text draws in its style's colour, and a run in its own, over its
        // fills: solids, so no gradient census reads the place given here.
        for c in text_colours(node) {
            bump(
                &Brush::Solid(c),
                PaintAt {
                    node: id,
                    target: PaintTarget::Fill,
                    index: 0,
                },
            );
        }
    }
    // Stable, so equally-used paints do not shuffle between frames.
    counts.sort_by_key(|(_, n, _, _)| std::cmp::Reverse(*n));
    counts
}

/// The colours a text draws in of its own: its style's, then each run's.
/// None for any other layer.
fn text_colours(node: &Node) -> impl Iterator<Item = Color> + '_ {
    let (style, spans) = match node.kind() {
        NodeKind::Text { style, spans, .. } => (style.color, spans.as_slice()),
        _ => (None, &[][..]),
    };
    style
        .into_iter()
        .chain(spans.iter().filter_map(|s| match s.attr {
            crate::typography::CharAttr::Color(c) => c,
            _ => None,
        }))
}

/// The brush at a location, as the committed document holds it.
///
/// `None` when the place has gone (layer deleted, list shrank), which tells a UI
/// slot to close. As held: a bound paint answers its binding; a caller that draws
/// it asks [`Document::resolve_brush`].
pub fn paint_at(doc: &Document, at: PaintAt) -> Option<crate::BrushSource> {
    let node = doc.get(at.node)?;
    match at.target {
        PaintTarget::Fill => node.paint().fills.get(at.index).map(|f| f.brush.clone()),
        PaintTarget::Stroke => node.paint().strokes.get(at.index).map(|s| s.brush.clone()),
    }
}

/// Replace every use of the brush `from` with `to` inside the subtrees rooted at
/// `ids` — every fill and every stroke, frames included, in one transaction.
///
/// [`recolor`]'s twin for the paints a colour cannot name. Not a generalisation:
/// `recolor` matches RGBA bytes, this whole brushes, and folding them would make a
/// row disagree with its own edit.
pub fn repaint(doc: &Document, ids: &[NodeId], from: &Brush, to: &Brush) -> Transaction {
    let mut ops = Vec::new();
    for id in writable_nodes(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let swap = |b: &crate::BrushSource| {
            if b.literal() == Some(from) {
                to.clone().into()
            } else {
                b.clone()
            }
        };
        let fills: Vec<Keyed<Fill>> = node
            .paint()
            .fills
            .iter()
            .map(|f| {
                f.map(|f| Fill {
                    brush: swap(&f.brush),
                    visible: f.visible,
                })
            })
            .collect();
        if fills != node.paint().fills {
            ops.push(Operation::SetFills { id, fills });
        }
        let strokes: Vec<Keyed<Stroke>> = node
            .paint()
            .strokes
            .iter()
            .map(|s| {
                s.map(|s| Stroke {
                    brush: swap(&s.brush),
                    ..s.clone()
                })
            })
            .collect();
        if strokes != node.paint().strokes {
            ops.push(Operation::SetStrokes { id, strokes });
        }
    }
    Transaction(ops)
}

/// Whether `brush` is exactly this solid colour of its own; a bound paint never is.
fn is_solid(brush: &crate::BrushSource, key: [u8; 4]) -> bool {
    matches!(brush.literal(), Some(Brush::Solid(c)) if c.to_rgba8().to_u8_array() == key)
}

/// Replace every use of `from` with `to` inside the subtrees rooted at `ids`.
///
/// The Group Colors edit, matched on the RGBA bytes [`colors_in`] counts by so the
/// panel and this cannot disagree.
pub fn recolor(doc: &Document, ids: &[NodeId], from: Color, to: Color) -> Transaction {
    let key = from.to_rgba8().to_u8_array();
    // A picker opened and closed unmoved arrives as a same-colour recolour, which
    // would be an invisible undo step.
    if to.to_rgba8().to_u8_array() == key {
        return Transaction(Vec::new());
    }
    let mut ops = Vec::new();
    for id in writable_nodes(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let paint = node.paint();

        if paint.fills.iter().any(|f| is_solid(&f.brush, key)) {
            let fills = paint
                .fills
                .iter()
                .map(|f| {
                    f.map(|f| Fill {
                        brush: if is_solid(&f.brush, key) {
                            to.into()
                        } else {
                            f.brush.clone()
                        },
                        visible: f.visible,
                    })
                })
                .collect();
            ops.push(Operation::SetFills { id, fills });
        }

        if paint.strokes.iter().any(|s| is_solid(&s.brush, key)) {
            let strokes = paint
                .strokes
                .iter()
                .map(|s| {
                    let mut next = s.clone();
                    if is_solid(&s.brush, key) {
                        next.brush = to.into();
                    }
                    next
                })
                .collect();
            ops.push(Operation::SetStrokes { id, strokes });
        }

        // A text's style colour and its runs' own, which it draws in.
        if let NodeKind::Text { style, spans, .. } = node.kind()
            && text_colours(node).any(|c| c.to_rgba8().to_u8_array() == key)
        {
            use crate::typography::{CharAttr, Span, Spans};
            let swap = |c: Color| match c.to_rgba8().to_u8_array() == key {
                true => to,
                false => c,
            };
            let mut style = (**style).clone();
            style.color = style.color.map(swap);
            let parts: Vec<_> = spans
                .as_slice()
                .iter()
                .map(|s| match s.attr {
                    CharAttr::Color(Some(c)) => Span {
                        attr: CharAttr::Color(Some(swap(c))),
                        ..s.clone()
                    },
                    _ => s.clone(),
                })
                .collect();
            let spans = Spans::from_parts(parts, &style);
            ops.push(Operation::SetTextStyle {
                id,
                style,
                spans: Some(spans),
            });
        }
    }
    Transaction(ops)
}

/// Which of a node's two paint lists a bulk edit is aimed at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PaintTarget {
    Fill,
    Stroke,
}

/// The texts among [`paint_targets`] of `ids` whose style sets a colour: a
/// text draws in that colour over its fills, so new fills there clear it.
pub fn coloured_texts(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    paint_targets(doc, ids)
        .into_iter()
        .filter(|id| {
            doc.get(*id).is_some_and(
                |n| matches!(n.kind(), NodeKind::Text { style, .. } if style.color.is_some()),
            )
        })
        .collect()
}

/// The ops clearing the style colour of each of [`coloured_texts`] of `ids`,
/// so the fills a write gives them are what they draw: the same clearing the
/// MCP's `set` and a play script make beside a fill write.
pub fn clear_text_colours(doc: &Document, ids: &[NodeId]) -> Vec<Operation> {
    coloured_texts(doc, ids)
        .into_iter()
        .filter_map(|id| match doc.get(id)?.kind() {
            NodeKind::Text { style, .. } => Some(Operation::SetTextStyle {
                id,
                style: crate::TextStyle {
                    color: None,
                    ..style.as_ref().clone()
                },
                spans: None,
            }),
            _ => None,
        })
        .collect()
}

/// The nodes a bulk paint edit over `ids` actually writes to.
///
/// A group is organisation, so an edit passes through it; a frame has paint of its
/// own, so the walk stops there. Hence a walk apart from [`subtree_nodes`](super::subtree_nodes). Every
/// layer named is walked, not the outermost alone: a frame stops the walk, so a
/// layer named beside the frame holding it would otherwise be dropped unsaid. An
/// icon's own frame is passed through to its art ([`hands_paint_on`]).
pub fn paint_targets(doc: &Document, ids: &[NodeId]) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut stack: Vec<NodeId> = ids.iter().rev().copied().collect();
    while let Some(id) = stack.pop() {
        if !seen.insert(id) {
            continue;
        }
        let Some(node) = doc.get(id) else { continue };
        match node.kind() {
            _ if hands_paint_on(doc, id) => {
                stack.extend(node.children().iter().rev().copied());
            }
            k if k.takes_paint() => out.push(id),
            _ => {}
        }
    }
    out
}

/// Whether a paint edit over `id` is one over what it holds: a group, the page, and
/// an icon's frame with no paint of its own, whose colour is its art's.
pub fn hands_paint_on(doc: &Document, id: NodeId) -> bool {
    doc.get(id).is_some_and(|n| {
        matches!(n.kind(), NodeKind::Group | NodeKind::Root)
            || (crate::query::is_icon_frame(doc, id)
                && n.paint().fills.is_empty()
                && n.paint().strokes.is_empty())
    })
}

/// What a paint panel has to show over a scope.
///
/// Two states: the targets agree on a whole list (possibly empty), or anything
/// else, including one unpainted target among painted ones, is one stand-in row.
#[derive(Clone, Debug, PartialEq)]
pub enum PaintShown<T> {
    /// These rows, true of every target. Empty means no target has any paint.
    List(Vec<T>),
    /// One stand-in row: "No stroke" would be false of half the selection. What it
    /// says is decided per property ([`shared_over_fills`], [`shared_over_strokes`]).
    Mixed,
}

impl<T> PaintShown<T> {
    /// The rows to draw; none for [`PaintShown::Mixed`], which has no list.
    pub fn list(&self) -> &[T] {
        match self {
            Self::List(v) => v,
            Self::Mixed => &[],
        }
    }

    pub fn is_mixed(&self) -> bool {
        matches!(self, Self::Mixed)
    }

    /// Whether the panel has nothing at all to show — its empty state.
    pub fn unpainted(&self) -> bool {
        matches!(self, Self::List(v) if v.is_empty())
    }
}

/// Fold one list per target into the panel's answer.
///
/// Agreement is by value, not by item: equal fills added separately carry
/// different item ids. The list returned is the first target's, the anchor a
/// multi-selection write retargets from (`item::retarget`), never to be written
/// verbatim onto the others.
fn paint_shown<T: PartialEq>(lists: impl Iterator<Item = Vec<Keyed<T>>>) -> PaintShown<Keyed<T>> {
    let mut first: Option<Vec<Keyed<T>>> = None;
    for list in lists {
        match &first {
            None => first = Some(list),
            Some(f) if !same_values(f, &list) => return PaintShown::Mixed,
            Some(_) => {}
        }
    }
    PaintShown::List(first.unwrap_or_default())
}

/// The fill list every paint target in scope shares — or a disagreement.
pub fn shared_fills(doc: &Document, ids: &[NodeId]) -> PaintShown<Keyed<Fill>> {
    paint_shown(
        paint_targets(doc, ids)
            .into_iter()
            .filter_map(|id| doc.get(id))
            .map(|n| n.paint().fills.clone()),
    )
}

/// [`shared_fills`] as drawn: a text whose style sets a colour ([`coloured_texts`])
/// draws in it over its fills, so its list is that colour alone.
pub fn drawn_fills(doc: &Document, ids: &[NodeId]) -> PaintShown<Keyed<Fill>> {
    paint_shown(
        paint_targets(doc, ids)
            .into_iter()
            .filter_map(|id| doc.get(id))
            .map(|n| match n.kind() {
                NodeKind::Text { style, .. } => match style.color {
                    Some(c) => crate::item::keyed_by_position([Fill {
                        brush: Brush::Solid(c).into(),
                        visible: true,
                    }]),
                    None => n.paint().fills.clone(),
                },
                _ => n.paint().fills.clone(),
            }),
    )
}

/// The stroke list every paint target in scope shares — or a disagreement.
/// [`shared_fills`]' twin, over the same targets.
pub fn shared_strokes(doc: &Document, ids: &[NodeId]) -> PaintShown<Keyed<Stroke>> {
    paint_shown(
        paint_targets(doc, ids)
            .into_iter()
            .filter_map(|id| doc.get(id))
            .map(|n| n.paint().strokes.clone()),
    )
}

/// The one value every fill of every paint target in scope agrees on, or `None`
/// when they differ or there are none.
///
/// The mixed row stands for every fill, so it may state only what they all state.
/// A target with no fill disagrees with every value (absence is a value), or a row
/// would state a 4pt stroke half the selection has not got.
pub fn shared_over_fills<T: PartialEq>(
    doc: &Document,
    ids: &[NodeId],
    of: impl Fn(&Fill) -> T,
) -> Option<T> {
    let mut shared: Option<T> = None;
    let mut bare = false;
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let fills = &node.paint().fills;
        bare |= fills.is_empty();
        for fill in fills {
            let v = of(fill);
            match &shared {
                None => shared = Some(v),
                Some(s) if *s == v => {}
                Some(_) => return None,
            }
        }
    }
    if bare && shared.is_some() {
        return None;
    }
    shared
}

/// The one value every stroke of every paint target in scope agrees on, or
/// `None` when they differ or there are none. [`shared_over_fills`]'s twin.
pub fn shared_over_strokes<T: PartialEq>(
    doc: &Document,
    ids: &[NodeId],
    of: impl Fn(&Stroke) -> T,
) -> Option<T> {
    let mut shared: Option<T> = None;
    let mut bare = false;
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        bare |= node.paint().strokes.is_empty();
        for stroke in &node.paint().strokes {
            let v = of(stroke);
            match &shared {
                None => shared = Some(v),
                Some(s) if *s == v => {}
                Some(_) => return None,
            }
        }
    }
    if bare && shared.is_some() {
        return None;
    }
    shared
}

/// Change every fill of every paint target in scope, in place.
///
/// The non-destructive half of the bulk paint API: each target keeps its own list.
/// [`set_fills_all`] is the other half, for "make them all this".
pub fn edit_fills_all(doc: &Document, ids: &[NodeId], edit: impl Fn(&mut Fill)) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let mut fills = node.paint().fills.clone();
        for fill in &mut fills {
            edit(fill);
        }
        if fills != node.paint().fills {
            ops.push(Operation::SetFills { id, fills });
        }
    }
    Transaction(ops)
}

/// What an edit of a paint **as it is drawn** leaves it: `edit` is handed the
/// brush the user sees (a bound paint's resolved solid) and its answer is written
/// back.
///
/// A bound paint keeps its binding when only its `%` moved (the variable carries
/// its own alpha; the fill's `%` is a separate multiplier). Any other answer
/// detaches to a colour of the user's own.
pub fn edited_brush(
    doc: &Document,
    id: NodeId,
    src: &crate::BrushSource,
    edit: impl Fn(&Brush) -> Brush,
) -> crate::BrushSource {
    use crate::BrushSource;
    match src {
        BrushSource::Literal(b) => edit(b).into(),
        BrushSource::Bound { var, alpha } => {
            let Some(crate::Value::Color(c)) = doc.resolve_var(id, *var) else {
                return src.clone();
            };
            let drawn = Brush::Solid(c.multiply_alpha(*alpha));
            let next = edit(&drawn);
            if next == drawn {
                return src.clone();
            }
            let rgb = |c: Color| {
                let [r, g, b, _] = c.to_rgba8().to_u8_array();
                [r, g, b]
            };
            // The multiplier only fades: a `%` above the variable's own alpha is a
            // colour the binding cannot draw, so it detaches.
            match next {
                Brush::Solid(n)
                    if rgb(n) == rgb(c)
                        && c.components[3] > 0.0
                        && n.components[3] <= c.components[3] =>
                {
                    BrushSource::Bound {
                        var: *var,
                        alpha: (n.components[3] / c.components[3]).clamp(0.0, 1.0),
                    }
                }
                other => other.into(),
            }
        }
    }
}

/// Every fill's (or stroke's) brush of every paint target in scope, edited as
/// drawn by [`edited_brush`]: [`edit_fills_all`] with the node in hand, which the
/// binding needs.
pub fn edit_brushes_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    edit: impl Fn(&Brush) -> Brush,
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        match target {
            PaintTarget::Fill => {
                let fills: Vec<Keyed<Fill>> = node
                    .paint()
                    .fills
                    .iter()
                    .map(|f| {
                        f.map(|f| Fill {
                            brush: edited_brush(doc, id, &f.brush, &edit),
                            ..f.clone()
                        })
                    })
                    .collect();
                if fills != node.paint().fills {
                    ops.push(Operation::SetFills { id, fills });
                }
            }
            PaintTarget::Stroke => {
                let strokes: Vec<Keyed<Stroke>> = node
                    .paint()
                    .strokes
                    .iter()
                    .map(|s| {
                        s.map(|s| Stroke {
                            brush: edited_brush(doc, id, &s.brush, &edit),
                            ..s.clone()
                        })
                    })
                    .collect();
                if strokes != node.paint().strokes {
                    ops.push(Operation::SetStrokes { id, strokes });
                }
            }
        }
    }
    Transaction(ops)
}

/// Every paint target's top fill (or stroke), the last visible one, rebrushed with
/// what `top` makes of it as drawn, or a new one put on top where none is visible:
/// the eyedropper's write. `top` gets `None` for a layer with nothing visible.
/// Through [`edited_brush`], so a bound paint keeps its binding.
pub fn set_top_paint_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    top: impl Fn(Option<&Brush>) -> Brush,
    src: &mut IdSource,
) -> Transaction {
    retop_all(
        doc,
        ids,
        target,
        |id, b| match b {
            Some(b) => edited_brush(doc, id, b, |drawn| top(Some(drawn))),
            None => top(None).into(),
        },
        src,
    )
}

/// [`set_top_paint_all`] binding the top paint to colour variable `var` instead,
/// keeping its `%` as [`bind_brush_at_all`] does: the eyedropper's pick that
/// snapped to a bound colour.
pub fn bind_top_paint_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    var: crate::VarId,
    src: &mut IdSource,
) -> Transaction {
    retop_all(
        doc,
        ids,
        target,
        |_, b| {
            let alpha = match b {
                Some(crate::BrushSource::Literal(Brush::Solid(c))) => c.components[3],
                Some(crate::BrushSource::Bound { alpha, .. }) => *alpha,
                _ => 1.0,
            };
            crate::BrushSource::Bound { var, alpha }
        },
        src,
    )
}

/// The walk [`set_top_paint_all`] and [`bind_top_paint_all`] share: each paint
/// target's last visible fill (or stroke) becomes what `rebrush` makes of it, or
/// a new one goes on top where none is visible (`rebrush` gets `None`).
fn retop_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    rebrush: impl Fn(NodeId, Option<&crate::BrushSource>) -> crate::BrushSource,
    src: &mut IdSource,
) -> Transaction {
    fn retop<T: Clone + PartialEq>(
        own: &[Keyed<T>],
        visible: impl Fn(&T) -> bool,
        brush: impl Fn(&mut T) -> &mut crate::BrushSource,
        rebrush: impl Fn(Option<&crate::BrushSource>) -> crate::BrushSource,
        fresh_item: impl Fn(crate::BrushSource) -> T,
    ) -> Vec<T> {
        let mut values: Vec<T> = own.iter().map(|k| k.value.clone()).collect();
        match values.iter_mut().rev().find(|v| visible(v)) {
            Some(v) => {
                let next = rebrush(Some(&*brush(v)));
                *brush(v) = next;
            }
            None => values.push(fresh_item(rebrush(None))),
        }
        values
    }
    let mut ops = Vec::new();
    let mut fresh = crate::item::PastTheEnd::default();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let rebrush = |b: Option<&crate::BrushSource>| rebrush(id, b);
        match target {
            PaintTarget::Fill => {
                let own = &node.paint().fills;
                let values = retop(
                    own,
                    |f: &Fill| f.visible,
                    |f| &mut f.brush,
                    rebrush,
                    |brush| Fill {
                        brush,
                        visible: true,
                    },
                );
                if own.len() != values.len() || own.iter().zip(&values).any(|(o, v)| o.value != *v)
                {
                    ops.push(Operation::SetFills {
                        id,
                        fills: crate::item::rekey_by_position(own, values, &mut fresh, src),
                    });
                }
            }
            PaintTarget::Stroke => {
                let own = &node.paint().strokes;
                let values = retop(
                    own,
                    |s: &Stroke| s.visible,
                    |s| &mut s.brush,
                    rebrush,
                    |brush| Stroke {
                        brush,
                        ..Stroke::default()
                    },
                );
                if own.len() != values.len() || own.iter().zip(&values).any(|(o, v)| o.value != *v)
                {
                    ops.push(Operation::SetStrokes {
                        id,
                        strokes: crate::item::rekey_by_position(own, values, &mut fresh, src),
                    });
                }
            }
        }
    }
    if target == PaintTarget::Fill {
        ops.extend(clear_text_colours(doc, ids));
    }
    Transaction(ops)
}

/// Item `index` of every target's fill (or stroke) list, given what `brush_of`
/// makes of it, handed the node so a binding can resolve there. The binding verbs'
/// one write: bind, detach, and a literal typed over a chip (which replaces the
/// binding rather than going through [`edited_brush`]).
pub fn set_brush_at_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    index: usize,
    brush_of: impl Fn(NodeId, &crate::BrushSource) -> crate::BrushSource,
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        match target {
            PaintTarget::Fill => {
                let mut fills = node.paint().fills.clone();
                let Some(f) = fills.get_mut(index) else {
                    continue;
                };
                f.brush = brush_of(id, &f.brush);
                if fills != node.paint().fills {
                    ops.push(Operation::SetFills { id, fills });
                }
            }
            PaintTarget::Stroke => {
                let mut strokes = node.paint().strokes.clone();
                let Some(s) = strokes.get_mut(index) else {
                    continue;
                };
                s.brush = brush_of(id, &s.brush);
                if strokes != node.paint().strokes {
                    ops.push(Operation::SetStrokes { id, strokes });
                }
            }
        }
    }
    Transaction(ops)
}

/// Bind item `index` of every target's list to colour variable `var`, **keeping
/// its own `%`** — a literal solid's alpha, a bound paint's binding alpha, else full.
pub fn bind_brush_at_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    index: usize,
    var: crate::VarId,
) -> Transaction {
    set_brush_at_all(doc, ids, target, index, |_, b| {
        let alpha = match b {
            crate::BrushSource::Literal(Brush::Solid(c)) => c.components[3],
            crate::BrushSource::Bound { alpha, .. } => *alpha,
            crate::BrushSource::Literal(_) => 1.0,
        };
        crate::BrushSource::Bound { var, alpha }
    })
}

/// Detach item `index` of every target's list: each bound paint becomes the
/// solid it draws there.
pub fn detach_brush_at_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    index: usize,
) -> Transaction {
    set_brush_at_all(doc, ids, target, index, |id, b| {
        doc.resolve_brush(id, b).into_owned().into()
    })
}

/// [`edit_brushes_all`] for the one item at `index` of each target's list — a row
/// of the shared list, written in place so every target keeps its own item ids.
pub fn edit_brush_at_all(
    doc: &Document,
    ids: &[NodeId],
    target: PaintTarget,
    index: usize,
    edit: impl Fn(&Brush) -> Brush,
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        match target {
            PaintTarget::Fill => {
                let mut fills = node.paint().fills.clone();
                let Some(f) = fills.get_mut(index) else {
                    continue;
                };
                f.brush = edited_brush(doc, id, &f.brush, &edit);
                if fills != node.paint().fills {
                    ops.push(Operation::SetFills { id, fills });
                }
            }
            PaintTarget::Stroke => {
                let mut strokes = node.paint().strokes.clone();
                let Some(s) = strokes.get_mut(index) else {
                    continue;
                };
                s.brush = edited_brush(doc, id, &s.brush, &edit);
                if strokes != node.paint().strokes {
                    ops.push(Operation::SetStrokes { id, strokes });
                }
            }
        }
    }
    Transaction(ops)
}

/// Change every stroke of every paint target in scope, in place.
/// [`edit_fills_all`]'s twin, over the same targets.
pub fn edit_strokes_all(doc: &Document, ids: &[NodeId], edit: impl Fn(&mut Stroke)) -> Transaction {
    edit_strokes_at_all(doc, ids, |_, s| edit(s))
}

/// [`edit_strokes_all`] with the layer each stroke is on, for an edit that reads
/// the layer (e.g. one resolving a bound width in the layer's mode).
pub fn edit_strokes_at_all(
    doc: &Document,
    ids: &[NodeId],
    edit: impl Fn(NodeId, &mut Stroke),
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let mut strokes = node.paint().strokes.clone();
        for stroke in &mut strokes {
            edit(id, stroke);
        }
        if strokes != node.paint().strokes {
            ops.push(Operation::SetStrokes { id, strokes });
        }
    }
    Transaction(ops)
}

/// Give every paint target in scope exactly this fill list.
///
/// Values in, each target's own ids kept by position (`item::rekey_by_position`):
/// a replacement is not an edit, so there is no anchor to say which item became
/// which; an edit of a shared list goes through [`retarget_fills_all`]. A fill past
/// a target's end takes one id for the whole write, shared by every target.
pub fn set_fills_all(
    doc: &Document,
    ids: &[NodeId],
    fills: &[Fill],
    src: &mut IdSource,
) -> Transaction {
    let mut ops = Vec::new();
    let mut fresh = crate::item::PastTheEnd::default();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let own = &node.paint().fills;
        if own.len() != fills.len() || own.iter().zip(fills).any(|(o, f)| o.value != *f) {
            ops.push(Operation::SetFills {
                id,
                fills: crate::item::rekey_by_position(own, fills.iter().cloned(), &mut fresh, src),
            });
        }
    }
    Transaction(ops)
}

/// Give every paint target in scope exactly this stroke list — [`set_fills_all`]'s
/// twin, over the same targets, frames included.
pub fn set_strokes_all(
    doc: &Document,
    ids: &[NodeId],
    strokes: &[Stroke],
    src: &mut IdSource,
) -> Transaction {
    let mut ops = Vec::new();
    let mut fresh = crate::item::PastTheEnd::default();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let own = &node.paint().strokes;
        if own.len() != strokes.len() || own.iter().zip(strokes).any(|(o, s)| o.value != *s) {
            ops.push(Operation::SetStrokes {
                id,
                strokes: crate::item::rekey_by_position(
                    own,
                    strokes.iter().cloned(),
                    &mut fresh,
                    src,
                ),
            });
        }
    }
    Transaction(ops)
}

/// Change fill `index` of every paint target in scope, in place — one row of a
/// list the targets share. A target with no fill there is left alone.
pub fn edit_fill_at_all(
    doc: &Document,
    ids: &[NodeId],
    index: usize,
    edit: impl Fn(&mut Fill),
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let mut fills = node.paint().fills.clone();
        let Some(fill) = fills.get_mut(index) else {
            continue;
        };
        edit(fill);
        if fills != node.paint().fills {
            ops.push(Operation::SetFills { id, fills });
        }
    }
    Transaction(ops)
}

/// [`edit_fill_at_all`]'s twin over strokes.
pub fn edit_stroke_at_all(
    doc: &Document,
    ids: &[NodeId],
    index: usize,
    edit: impl Fn(&mut Stroke),
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let mut strokes = node.paint().strokes.clone();
        let Some(stroke) = strokes.get_mut(index) else {
            continue;
        };
        edit(stroke);
        if strokes != node.paint().strokes {
            ops.push(Operation::SetStrokes { id, strokes });
        }
    }
    Transaction(ops)
}

/// An **edit** of the fill list every paint target in scope shares, written onto
/// each target with its own ids (`item::retarget`).
///
/// `anchor` is the list the panel showed ([`shared_fills`]' answer) and `edited` is
/// that list after the change. Writing `edited` verbatim would give every target
/// the anchor's ids, cutting an instance's fill from its counterpart in the main;
/// an added row gets one id on every target.
pub fn retarget_fills_all(
    doc: &Document,
    ids: &[NodeId],
    anchor: &[Keyed<Fill>],
    edited: &[Keyed<Fill>],
    src: &mut IdSource,
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let own = &node.paint().fills;
        let fills = crate::item::retarget(anchor, own, edited, src);
        if fills != *own {
            ops.push(Operation::SetFills { id, fills });
        }
    }
    Transaction(ops)
}

/// [`retarget_fills_all`]'s twin over strokes.
pub fn retarget_strokes_all(
    doc: &Document,
    ids: &[NodeId],
    anchor: &[Keyed<Stroke>],
    edited: &[Keyed<Stroke>],
    src: &mut IdSource,
) -> Transaction {
    let mut ops = Vec::new();
    for id in paint_targets(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        let own = &node.paint().strokes;
        let strokes = crate::item::retarget(anchor, own, edited, src);
        if strokes != *own {
            ops.push(Operation::SetStrokes { id, strokes });
        }
    }
    Transaction(ops)
}

/// One layer's appearance, lifted off it so another layer can be given the same
/// one: the payload behind *Copy properties* / *Paste properties*
/// (`docs/context-menus.md` §3, `docs/shortcuts.md` §7).
///
/// Position, size, rotation, name, pivot, lock and geometry are excluded ("make
/// this look like that"). A text node's per-run colours are too: character spans
/// override the node's paint, so pasting onto them changes nothing visible.
#[derive(Clone, Debug, PartialEq)]
pub struct Properties {
    /// The layer's own fill list, a frame's included, whole.
    pub fills: Vec<Fill>,
    pub strokes: Vec<Stroke>,
    /// The opacity the layer draws, a bound one resolved: the detach a paste falls
    /// back to.
    pub opacity: f32,
    /// The variable it is bound to, landed by the paste's rule as a paint's is.
    pub opacity_var: Option<crate::VarId>,
    /// The blend mode, landing on the outermost targets as opacity does; `None` when
    /// it was the copied layer's default, which lands as each target's own, so a
    /// leaf's Normal leaves a group passing through and a group's Normal isolates.
    pub blend: Option<crate::BlendMode>,
    /// What a bound paint needs to land in another document: the name and kind of
    /// every variable bound, and each paint as it drew at the copy. The clipboard
    /// outlives a document switch, so a paste cannot ask the copying document.
    pub carried: Vec<crate::variable::CarriedVar>,
    pub drawn_fills: Vec<Brush>,
    pub drawn_strokes: Vec<Brush>,
    /// Each stroke's width as it drew at the copy: the detach a paste falls back to.
    pub drawn_widths: Vec<f64>,
    /// The effect stack, whole. It lands on the outermost targets, as opacity does:
    /// a shadow on a group and on each child would draw twice.
    pub effects: Vec<crate::Effect>,
    /// Each effect's numbers as they drew at the copy, in [`crate::EffectVars`]'
    /// places, `None` where unbound: the detach a paste falls back to.
    pub drawn_effect_numbers: Vec<[Option<f64>; 4]>,
}

/// A layer's appearance, or `None` for a kind that has none to give.
///
/// A group is refused, and an unpainted icon frame with it ([`hands_paint_on`]): an
/// empty list would arrive at the paste as an instruction to clear whatever it
/// landed on.
pub fn properties_of(doc: &Document, id: NodeId) -> Option<Properties> {
    let node = doc.get(id)?;
    if !node.kind().takes_paint() || hands_paint_on(doc, id) {
        return None;
    }
    let fills = crate::item::values(&node.paint().fills);
    let strokes = crate::item::values(&node.paint().strokes);
    let effects = crate::item::values(node.effects());
    let t = doc.variables();
    let mut carried: Vec<crate::variable::CarriedVar> = Vec::new();
    for v in fills
        .iter()
        .map(|f| &f.brush)
        .chain(strokes.iter().map(|s| &s.brush))
        .filter_map(crate::BrushSource::var)
        .chain(strokes.iter().filter_map(|s| s.width_var))
        .chain(effects.iter().flat_map(|e| e.vars.into_iter().flatten()))
        .chain(node.opacity_var())
    {
        if let Some(var) = t.get(v)
            && !carried.iter().any(|c| c.id == v)
        {
            carried.push(crate::variable::CarriedVar {
                id: v,
                name: var.name.clone(),
                kind: var.kind,
                origin: var.origin.clone(),
                collection: t.collection_of(v).map(|c| c.name.clone()),
            });
        }
    }
    Some(Properties {
        drawn_fills: fills
            .iter()
            .map(|f| doc.resolve_brush(id, &f.brush).into_owned())
            .collect(),
        drawn_strokes: strokes
            .iter()
            .map(|s| doc.resolve_brush(id, &s.brush).into_owned())
            .collect(),
        drawn_widths: strokes
            .iter()
            .map(|s| match s.width_var {
                Some(v) => doc.stroke_width_drawn_in(t, id, v),
                None => s.width,
            })
            .collect(),
        drawn_effect_numbers: effects
            .iter()
            .map(|e| {
                let mut drawn = [None; 4];
                for (slot, var) in e.vars.iter().enumerate() {
                    drawn[slot] = var.map(|v| doc.effect_number_drawn_in(t, id, v, slot));
                }
                drawn
            })
            .collect(),
        fills,
        strokes,
        effects,
        opacity: doc.drawn_opacity(id),
        opacity_var: node.opacity_var(),
        blend: Some(node.blend()).filter(|b| *b != crate::BlendMode::default_for(node.kind())),
        carried,
    })
}

/// Give every target in scope the appearance in `props`.
///
/// [`set_fills_all`] and [`set_strokes_all`] (through groups), then
/// [`set_effects_all`], [`set_opacity_all`] and [`set_blend_all`] (outermost
/// members alone), composed;
/// each drops targets that already agree, so pasting a layer's own properties is empty.
/// A text's style colour is cleared ([`clear_text_colours`]), or it would draw over
/// the pasted fills.
///
/// A bound paint is kept where this document has the variable, else rebound to
/// this document's variable of the same name and kind ([`crate::variable::rebind`]),
/// else detached to what it drew at the copy.
pub fn paste_properties(
    doc: &Document,
    ids: &[NodeId],
    props: &Properties,
    src: &mut IdSource,
) -> Transaction {
    let t = doc.variables();
    use crate::variable::Field;
    let landed = |b: &crate::BrushSource, drawn: Option<&Brush>, f: Field| -> crate::BrushSource {
        match b {
            crate::BrushSource::Bound { var, alpha } => {
                match crate::variable::rebind(t, &props.carried, *var, f) {
                    Some(var) => crate::BrushSource::Bound { var, alpha: *alpha },
                    None => drawn
                        .cloned()
                        .unwrap_or(Brush::Solid(peniko::Color::TRANSPARENT))
                        .into(),
                }
            }
            literal => literal.clone(),
        }
    };
    let fills: Vec<Fill> = props
        .fills
        .iter()
        .enumerate()
        .map(|(i, f)| Fill {
            brush: landed(&f.brush, props.drawn_fills.get(i), Field::Fill),
            ..f.clone()
        })
        .collect();
    let strokes: Vec<Stroke> = props
        .strokes
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let (width, width_var) = match s.width_var {
                Some(v) => {
                    match crate::variable::rebind(t, &props.carried, v, Field::StrokeWidth) {
                        Some(v) => (s.width, Some(v)),
                        None => (props.drawn_widths.get(i).copied().unwrap_or(s.width), None),
                    }
                }
                None => (s.width, None),
            };
            Stroke {
                brush: landed(&s.brush, props.drawn_strokes.get(i), Field::Stroke),
                width,
                width_var,
                ..s.clone()
            }
        })
        .collect();
    let effects: Vec<crate::Effect> = props
        .effects
        .iter()
        .enumerate()
        .map(|(i, e)| {
            let mut e = e.clone();
            for slot in 0..e.vars.len() {
                let Some(v) = e.vars[slot] else { continue };
                e.vars[slot] = crate::variable::rebind(t, &props.carried, v, Field::Effect);
                if e.vars[slot].is_none() {
                    let drawn = props.drawn_effect_numbers.get(i).and_then(|d| d[slot]);
                    e.set_number(slot, drawn.unwrap_or(0.0));
                }
            }
            e
        })
        .collect();
    let mut ops = set_fills_all(doc, ids, &fills, src).0;
    ops.extend(clear_text_colours(doc, ids));
    ops.extend(set_strokes_all(doc, ids, &strokes, src).0);
    ops.extend(set_effects_all(doc, ids, &effects, src).0);
    match props
        .opacity_var
        .and_then(|v| crate::variable::rebind(t, &props.carried, v, Field::Opacity))
    {
        Some(var) => {
            for id in outermost(doc, ids) {
                ops.extend(bind_opacity_ops(doc, id, var));
            }
        }
        None => ops.extend(set_opacity_all(doc, ids, props.opacity).0),
    }
    match props.blend {
        Some(blend) => ops.extend(set_blend_all(doc, ids, blend).0),
        None => {
            for id in outermost(doc, ids) {
                let Some(node) = doc.get(id) else { continue };
                let blend = crate::BlendMode::default_for(node.kind());
                if node.blend() != blend {
                    ops.push(Operation::SetBlend { id, blend });
                }
            }
        }
    }
    Transaction(ops)
}

/// Give every **outermost** member of `ids` exactly this effect stack, keeping
/// each layer's own item ids by position. Outermost for [`set_opacity_all`]'s
/// reason: effects composite down the tree.
pub fn set_effects_all(
    doc: &Document,
    ids: &[NodeId],
    effects: &[crate::Effect],
    src: &mut IdSource,
) -> Transaction {
    let mut ops = Vec::new();
    let mut fresh = crate::item::PastTheEnd::default();
    for id in outermost(doc, ids) {
        let Some(node) = doc.get(id) else { continue };
        if matches!(node.kind(), NodeKind::Root) {
            continue;
        }
        let own = node.effects();
        if own.len() != effects.len() || own.iter().zip(effects).any(|(o, e)| o.value != *e) {
            ops.push(Operation::SetEffects {
                id,
                effects: crate::item::rekey_by_position(
                    own,
                    effects.iter().cloned(),
                    &mut fresh,
                    src,
                ),
            });
        }
    }
    Transaction(ops)
}

/// Set the opacity of every **outermost** member of `ids`.
///
/// Outermost, not the whole subtree: opacity composes down the tree, so 50% on a
/// group and on each child would land at 25%.
pub fn set_opacity_all(doc: &Document, ids: &[NodeId], opacity: f32) -> Transaction {
    Transaction(
        outermost(doc, ids)
            .into_iter()
            // Against what each draws: a bound layer holds 0.
            .filter(|id| doc.get(*id).is_some() && doc.drawn_opacity(*id) != opacity)
            .map(|id| Operation::SetOpacity { id, opacity })
            .collect(),
    )
}

/// Set the blend mode of every **outermost** member of `ids`, for opacity's
/// reason: Multiply on a group and on each child would multiply twice.
///
/// Pass through lands as Normal on a layer that is not a frame or group — the
/// same picture — so it doubles as `Shift`+`3`'s "each layer's default".
pub fn set_blend_all(doc: &Document, ids: &[NodeId], blend: crate::BlendMode) -> Transaction {
    Transaction(
        outermost(doc, ids)
            .into_iter()
            .filter_map(|id| {
                let node = doc.get(id)?;
                let blend = blend.landing_on(node.kind());
                (node.blend() != blend).then_some(Operation::SetBlend { id, blend })
            })
            .collect(),
    )
}

/// The one blend mode every outermost member of `ids` shares, or `None` when
/// they differ — the panel's *Mixed* — or there are none.
pub fn shared_blend(doc: &Document, ids: &[NodeId]) -> Option<crate::BlendMode> {
    let mut modes = outermost(doc, ids)
        .into_iter()
        .filter_map(|id| doc.get(id).map(|n| n.blend()));
    let first = modes.next()?;
    modes.all(|m| m == first).then_some(first)
}

/// How near two opacities have to be for a readout to call them one value.
///
/// The panel reads it. The field formats as `{v:.0}%`, so anything this side of a
/// part in a million is the same number on screen.
pub const OPACITY_AGREEMENT: f32 = 1e-6;

/// [`OPACITY_AGREEMENT`]'s twin for a corner radius. Tighter because a radius is a
/// length in document units: 1e-9 is below anything a drag or parser can author.
pub const RADIUS_AGREEMENT: f64 = 1e-9;

/// The corner radii of `id` when the multi-selection radius field writes it: a
/// frame, rect, polygon or star. A path is left out — its radius is per anchor,
/// and one value for all would round corners the user never chose.
fn multi_radii(doc: &Document, id: NodeId) -> Option<RoundedRectRadii> {
    doc.get(id)?.kind().corner_radii()
}

/// Set the same radius on all four corners of every frame and rect, and on every
/// vertex of every polygon and star, in the subtrees.
///
/// Subtree rather than outermost, unlike opacity: a radius does not compose.
pub fn set_corner_radius_all(doc: &Document, ids: &[NodeId], radius: f64) -> Transaction {
    Transaction(
        writable_nodes(doc, ids)
            .into_iter()
            // So an unedited field that loses focus pushes no undo step.
            .filter(|id| {
                multi_radii(doc, *id)
                    .is_some_and(|r| crate::geometry::uniform_radius(&r) != Some(radius))
            })
            .map(|id| Operation::SetGeometry {
                id,
                geometry: crate::op::GeometryPatch::CornerRadius(radius),
            })
            .collect(),
    )
}

/// The one uniform corner radius every shape in scope shares ([`multi_radii`]),
/// or `None` when they differ or none has a corner radius.
pub fn shared_corner_radius(doc: &Document, ids: &[NodeId]) -> Option<f64> {
    let mut shared: Option<f64> = None;
    for id in writable_nodes(doc, ids) {
        let Some(corner_radii) = multi_radii(doc, id) else {
            continue;
        };
        let r = crate::geometry::uniform_radius(&corner_radii)?;
        match shared {
            None => shared = Some(r),
            Some(s) if (s - r).abs() < RADIUS_AGREEMENT => {}
            Some(_) => return None,
        }
    }
    shared
}

/// Whether any node in scope has a corner radius the multi-selection field
/// writes ([`multi_radii`]), i.e. whether that control has anything to act on.
pub fn any_cornered_in(doc: &Document, ids: &[NodeId]) -> bool {
    writable_nodes(doc, ids)
        .into_iter()
        .any(|id| multi_radii(doc, id).is_some())
}

/// Whether any node in scope draws fills and strokes of its own, so a Fill or
/// Stroke panel has something to write to (empty groups have none).
pub fn any_paint_in(doc: &Document, ids: &[NodeId]) -> bool {
    !paint_targets(doc, ids).is_empty()
}
