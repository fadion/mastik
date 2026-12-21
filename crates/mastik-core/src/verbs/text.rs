//! The text verbs: what a text layer says, find and replace, and its character,
//! paragraph and block styling.

use super::*;

/// The text layers the `nodes` argument names; any other layer is refused.
fn texts(ctx: &Ctx<'_>, a: &Args<'_>) -> Result<Vec<NodeId>, VerbError> {
    let ids = existing_layers(ctx, a)?;
    match ids.iter().find(|id| {
        !matches!(
            ctx.doc.get(**id).map(|n| n.kind()),
            Some(NodeKind::Text { .. })
        )
    }) {
        Some(id) => Err(a.invalid("nodes", format!("`{}` is not a text layer", id.to_wire()))),
        None => Ok(ids),
    }
}

/// The text layer the `node` argument names, its styling and its text as drawn.
fn text_of<'d>(
    ctx: &Ctx<'d>,
    a: &Args<'_>,
) -> Result<(build::TextStyling<'d>, std::borrow::Cow<'d, str>), VerbError> {
    let id = a.node("node")?;
    let (t, stored) = build::TextStyling::of(node(ctx, id)?)
        .ok_or_else(|| a.invalid("node", "not a text layer"))?;
    let content = drawn_content(ctx.doc, id, stored);
    Ok((t, content))
}

/// Text layer `id`'s characters as drawn: a bound content's literal is empty,
/// and a range written against the drawn string is what the commit's settle
/// detaches it to (`build::keep_text_bindings`), as the editor's styling does.
fn drawn_content<'d>(doc: &'d Document, id: NodeId, stored: &'d str) -> std::borrow::Cow<'d, str> {
    if !content_bound(doc, id) {
        return std::borrow::Cow::Borrowed(stored);
    }
    match doc.resolved_kind(id).as_deref() {
        Some(NodeKind::Text { content, .. }) => std::borrow::Cow::Owned(content.clone()),
        _ => std::borrow::Cow::Borrowed(stored),
    }
}

/// Whether text layer `id`'s content is bound to a variable.
fn content_bound(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| n.text_vars()[crate::variable::TEXT_CONTENT].is_some())
}

/// The byte range of `content` the `start` and `end` arguments name in characters,
/// and whether it is all of it.
fn char_range(a: &Args<'_>, content: &str) -> Result<(std::ops::Range<usize>, bool), VerbError> {
    let chars = content.chars().count();
    let (start, end) = (
        a.index("start").unwrap_or(0),
        a.index("end").unwrap_or(chars),
    );
    if start > end || end > chars {
        let why = format!("the text has {chars} characters");
        return Err(a.invalid(if end > chars { "end" } else { "start" }, why));
    }
    let byte = |n: usize| {
        content
            .char_indices()
            .nth(n)
            .map_or(content.len(), |(b, _)| b)
    };
    Ok((byte(start)..byte(end), start == 0 && end == chars))
}

/// `spans`, written in characters as the snapshot reads runs, as the byte ranges
/// of `content` the model keeps; one past the text is refused.
fn spans_in_bytes(
    a: &Args<'_>,
    name: &'static str,
    content: &str,
    spans: CharSpans,
    style: &TextStyle,
) -> Result<CharSpans, VerbError> {
    let chars = content.chars().count();
    let byte = |n: usize| {
        content
            .char_indices()
            .nth(n)
            .map_or(content.len(), |(b, _)| b)
    };
    let mut out = Vec::new();
    for s in spans.as_slice() {
        if s.start > s.end || s.end > chars {
            let why = format!("a run ends past the text, which has {chars} characters");
            return Err(a.invalid(name, why));
        }
        out.push(crate::typography::Span {
            start: byte(s.start),
            end: byte(s.end),
            attr: s.attr.clone(),
        });
    }
    Ok(CharSpans::from_parts(out, style))
}

/// Answers `set_text`.
pub(super) fn set_text(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    if !matches!(node(ctx, id)?.kind(), NodeKind::Text { .. }) {
        return Err(a.invalid("node", format!("`{}` is not a text layer", id.to_wire())));
    }
    Ok(Done::ops(vec![Operation::SetText {
        id,
        content: a.text("text").unwrap_or_default().to_owned(),
        spans: Default::default(),
        para_spans: Default::default(),
    }]))
}

/// Answers `replace_text`.
pub(super) fn replace_text(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::find::{self, Query, Scope};
    let flag = |name| a.bool(name).unwrap_or(false);
    let query = Query::new(
        a.text("find").unwrap_or_default(),
        a.text("replace").unwrap_or_default(),
        flag("match_case"),
        flag("whole_words"),
        flag("pattern"),
        flag("keep_case"),
    )
    .map_err(|why| a.invalid("find", why))?;
    // No page is in view here, so no draft is searched unless named.
    let scope = match a.get("nodes") {
        Some(_) => Scope::Under(a.nodes("nodes")?),
        None => Scope::Under(ctx.doc.gathered_pages().collect()),
    };
    let hits = find::find(ctx.doc, &scope, &query);
    let done = find::replace(ctx.doc, &hits, &query, flag("inside_instances"));
    if done.matches == 0 {
        return Err(VerbError::Nothing(match hits.is_empty() {
            true => "nothing matches",
            false => "every match is locked, inside an instance or filled by a list's table",
        }));
    }
    let alone = match hits.len() - done.matches {
        0 => String::new(),
        n => format!("; {n} locked, in an instance or filled by a list left alone"),
    };
    Ok(Done::edit(done.tx).saying(format!(
        "Replaced {} in {}{alone}",
        plural(done.matches, "match", "matches"),
        plural(done.layers, "layer", "layers"),
    )))
}

/// Answers `set_text_style`.
pub(super) fn set_text_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let ids = texts(ctx, a)?;
    let mut patch = a.get("style").cloned().unwrap_or_default();
    loose::loosen("", &mut patch);
    let Value::Object(patch) = patch else {
        return Err(a.invalid("style", "expected an object"));
    };
    let spans = a.model_opt::<CharSpans>("spans")?;
    if spans.is_some() && ids.len() > 1 {
        return Err(a.invalid("spans", "runs are counted in one text's characters"));
    }
    let mut ops = Vec::new();
    for id in ids {
        let Some(NodeKind::Text { style, content, .. }) = ctx.doc.get(id).map(|n| n.kind()) else {
            continue;
        };
        let mut whole = serde_json::to_value(style.as_ref()).unwrap_or_default();
        if let Value::Object(map) = &mut whole {
            map.extend(patch.clone());
        }
        let style = settle::<TextStyle>("TextStyle", whole)
            .and_then(|v| read_model::<TextStyle>(&v))
            .map_err(|why| a.invalid("style", why))?;
        let spans = match &spans {
            Some(s) => {
                let content = drawn_content(ctx.doc, id, content);
                Some(spans_in_bytes(a, "spans", &content, s.clone(), &style)?)
            }
            None => None,
        };
        // Runs on a bound content go as their own `SetTextSpans`, which the
        // commit's settle detaches to the drawn string; inside the style's op they
        // would be clamped to the empty literal.
        match spans {
            Some(spans) if content_bound(ctx.doc, id) => {
                ops.push(Operation::SetTextStyle {
                    id,
                    style,
                    spans: None,
                });
                ops.push(Operation::SetTextSpans { id, spans });
            }
            spans => ops.push(Operation::SetTextStyle { id, style, spans }),
        }
    }
    Ok(Done::ops(ops))
}

/// Answers `set_text_spans`.
pub(super) fn set_text_spans(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let (t, content) = text_of(ctx, a)?;
    let spans = spans_in_bytes(a, "spans", &content, a.model("spans")?, t.style)?;
    Ok(Done::ops(vec![Operation::SetTextSpans {
        id: a.node("node")?,
        spans,
    }]))
}

/// Answers `set_paragraph_style`.
pub(super) fn set_paragraph_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let paragraph = a.model::<ParagraphStyle>("paragraph")?;
    Ok(Done::ops(
        texts(ctx, a)?
            .into_iter()
            .map(|id| Operation::SetParagraphStyle {
                id,
                paragraph: paragraph.clone(),
                spans: None,
            })
            .collect(),
    ))
}

/// Answers `set_block_style`.
pub(super) fn set_block_style(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let block = a.model::<BlockStyle>("block")?;
    Ok(Done::ops(
        texts(ctx, a)?
            .into_iter()
            .map(|id| Operation::SetBlockStyle { id, block })
            .collect(),
    ))
}

/// Answers `style_text`.
pub(super) fn style_text(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let attrs = a.model::<Vec<CharAttr>>("attrs")?;
    let (t, content) = text_of(ctx, a)?;
    let (range, whole) = char_range(a, &content)?;
    Ok(Done::edit(if whole {
        build::char_defaults(&t, range, attrs).0
    } else {
        build::char_runs(&t, range, attrs)
    }))
}

/// Answers `style_paragraphs`.
pub(super) fn style_paragraphs(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let attrs = a.model::<Vec<ParaAttr>>("attrs")?;
    let (t, content) = text_of(ctx, a)?;
    let (range, whole) = char_range(a, &content)?;
    Ok(Done::edit(if whole {
        build::para_defaults(&t, range, attrs).0
    } else {
        build::para_runs(&t, &content, range, attrs)
    }))
}
