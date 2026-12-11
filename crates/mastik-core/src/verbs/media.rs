//! The media verbs: pictures added, replaced and traced, and layers filled with
//! realistic content.

use super::*;

/// Answers `add_image`.
pub(super) fn add_image(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use base64::Engine as _;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(a.text("bytes").unwrap_or_default())
        .map_err(|e| a.invalid("bytes", e))?;
    let format = crate::foreign::sniff(&bytes)
        .ok_or_else(|| a.invalid("bytes", "not a PNG, JPEG, WebP or GIF file"))?;
    let sink = ctx
        .images
        .as_mut()
        .ok_or(VerbError::Nothing("this caller cannot read pictures"))?;
    let (id, entry) = sink
        .place(bytes, format)
        .ok_or_else(|| a.invalid("bytes", "the picture does not decode"))?;
    // A picture already in the table is the same bytes: one entry, two users.
    let ops = if ctx.doc.has_image(&id) {
        Vec::new()
    } else {
        vec![Operation::AddImage {
            id: id.clone(),
            entry,
        }]
    };
    Ok(Done::making(ops, id.0))
}

/// Answers `replace_image`.
pub(super) fn replace_image(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    let id = a.node("node")?;
    let image = crate::image::ImageId(a.text("image").unwrap_or_default().to_owned());
    if !ctx.doc.has_image(&image) {
        return Err(a.invalid("image", "the document holds no such picture; add it first"));
    }
    let fills = &node(ctx, id)?.paint().fills;
    let index = a.index("index").unwrap_or_else(|| {
        fills
            .iter()
            .position(|f| matches!(f.brush.literal(), Some(crate::Brush::Image(_))))
            .unwrap_or(0)
    });
    build::replace_image_fill(ctx.doc, id, index, &image, None)
        .map(Done::edit)
        .ok_or_else(|| a.invalid("index", "the layer has no fill there"))
}

/// Answers `trace_image`.
pub(super) fn trace_image(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::trace::{Mode, Settings};
    let id = a.layer(ctx.doc, "node")?;
    if node(ctx, id)?.paint().image_fill().is_none() {
        return Err(a.invalid("node", "not a picture: only a layer showing one traces"));
    }
    if let Some(why) = crate::trace::refusal(ctx.doc, id) {
        return Err(VerbError::Nothing(why));
    }
    let unit = |name: &'static str, default: f64| match a.number(name) {
        Some(n) if !(0.0..=1.0).contains(&n) => Err(a.invalid(name, "expected 0 to 1")),
        n => Ok(n.unwrap_or(default)),
    };
    let defaults = Settings::default();
    let mode = match a.index("colours") {
        Some(n) if !(2..=crate::trace::MAX_COLOURS).contains(&n) => {
            return Err(a.invalid("colours", "expected 2 to 16"));
        }
        Some(count) => Mode::Colours { count },
        None => Mode::BlackAndWhite {
            threshold: unit("threshold", 0.5)?,
        },
    };
    let speck = a.number("speck").unwrap_or(defaults.speck);
    if speck < 0.0 {
        return Err(a.invalid("speck", "expected 0 or more"));
    }
    let shot = ctx
        .images
        .as_mut()
        .and_then(|sink| sink.shoot(ctx.doc, ctx.res, id))
        .ok_or(VerbError::Nothing(
            "this caller cannot render the picture to trace it",
        ))?;
    // `speck` is in units; the trace counts it in the raster's pixels.
    let settings = Settings {
        mode,
        detail: unit("detail", defaults.detail)?,
        corners: unit("corners", defaults.corners)?,
        speck: speck * shot.scale,
    };
    let traced = crate::trace::trace(&crate::trace::label(shot.bitmap(), &settings), &settings);
    let keep = a.bool("keep").unwrap_or(true);
    let (tx, group) = crate::trace::place(
        ctx.doc, ctx.res, ctx.ids, id, &traced, shot.frame, shot.scale, keep,
    )
    .map_err(VerbError::Nothing)?;
    Ok(Done::made(tx, vec![group]).saying(format!(
        "Traced into {}",
        plural(traced.paths(), "path", "paths")
    )))
}

/// Answers `fill_content`.
pub(super) fn fill_content(ctx: &mut Ctx<'_>, a: &Args<'_>) -> Result<Done, VerbError> {
    use crate::content_fill::{self as fill, AvatarStyle, Kind, Options, TableContent};
    let nodes = a.nodes("nodes")?;
    let locale = match a.text("locale") {
        Some(tag) => fill::locale_for(tag)
            .ok_or_else(|| a.invalid("locale", "not one of the shipped locales"))?,
        None => fill::agreed_locale(ctx.doc, &nodes)
            .or_else(|| fill::locales().first())
            .ok_or(VerbError::Nothing("no locale is shipped"))?,
    };
    // `kind` names one text kind for every text layer; a shape's kind would be
    // dropped there and each text read by its name instead.
    let content = a.choice("kind").and_then(Kind::from_key);
    if content.is_some_and(|k| !k.is_text()) {
        return Err(a.invalid("kind", "a shape's kind, not a text's"));
    }
    let opts = Options {
        locale: locale.tag.clone(),
        content,
        records: a.bool("records").unwrap_or(true),
        avatars: match a.choice("avatars") {
            Some("pattern") => Some(AvatarStyle::Pattern),
            Some("none") => None,
            _ => Some(AvatarStyle::Initials),
        },
        seed: a.index("seed").unwrap_or(0) as u64,
        example_emails: a.bool("example_emails").unwrap_or(false),
        table: match a.text("table") {
            Some(t) => Some(TableContent::ByColumnName(
                find_table(ctx.doc, t)
                    .map_err(|why| a.invalid("table", why))?
                    .id,
            )),
            None => None,
        },
        from_row: a.index("from_row").unwrap_or(1).saturating_sub(1),
        shuffled: a.bool("shuffled").unwrap_or(false),
        ..Options::default()
    };
    let plan = fill::plan(ctx.doc, ctx.res, &nodes, &opts);
    Ok(Done::edit(plan.transaction(
        ctx.doc,
        ctx.res,
        ctx.images.as_deref_mut(),
    )))
}
