//! The MCP's pictures of the document: `export_svg` and `export_png`, and the
//! bounds they draw within.

use super::args::{index, is_page, node, page_of, region, region_page};
use super::{Answer, within_budget};
use crate::session::EditorSession;
use serde_json::{Value, json};

/// The default longest side of `export_png`.
pub(super) const PNG_MAX: u64 = 1600;

/// [`PNG_MAX`] for an assistant chat, whose pictures are read again on every
/// later step of its turn: about half the image tokens, still enough to judge
/// a page by.
pub(super) const CHAT_PNG_MAX: u64 = 1000;

/// The most `export_png`'s `max` is taken at, and the longest side an
/// attached layer is drawn at for the assistant: a raster held in the person's
/// window, where an unbounded one could exhaust its memory and lose every tab.
pub(crate) const PNG_CEILING: u64 = 4096;

/// The viewport `export_png` draws `view` through, refused when it would pass
/// `max` pixels: the renderer floors its scale, so a huge box would otherwise
/// draw a raster of gigabytes on the person's UI thread.
pub(super) fn png_viewport(
    what: &str,
    view: mastik_core::kurbo::Rect,
    scale: f64,
    max: f64,
) -> Result<mastik_render::Viewport, String> {
    let vp = mastik_export::png::viewport_at(view, scale);
    let side = f64::from(vp.pixel_size.0.max(vp.pixel_size.1));
    if !view.width().is_finite() || !view.height().is_finite() || side > max.ceil() + 1.0 {
        return Err(format!(
            "{what} is too large to draw within `max` pixels; export a smaller part"
        ));
    }
    Ok(vp)
}

/// `export_svg`: a layer, or a page, as SVG, saying so where what it drew moves.
pub(super) fn export_svg(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let json = |v: Value| Ok(Answer::Json(v));
    let id = node(args, "id")?;
    let svg = match id {
        Some(id) if !is_page(s, id) => mastik_export::svg::svg_of(&s.doc, &s.resolved, &[id]),
        _ => {
            let page = page_of(s, id)?;
            mastik_export::svg::svg(&s.doc, &s.resolved, page, None)
        }
    };
    within_budget(
        &svg,
        "The SVG",
        "export one layer with `id`, or look with `export_png`",
    )?;
    // The read is a still; where what it drew moves, it says how to get the motion.
    let subjects = match id {
        Some(id) if !is_page(s, id) => vec![id],
        _ => {
            let page = page_of(s, id)?;
            s.doc
                .get(page)
                .map(|p| p.children().to_vec())
                .unwrap_or_default()
        }
    };
    let mut answer = json!({ "svg": svg });
    if subjects
        .iter()
        .any(|&n| mastik_export::svg::animates(&s.doc, &s.resolved, n))
    {
        answer["motion"] = json!(
            "This SVG is still, though its layers move: an SVG export setting with \
             `motion: \"Animated\"` (`set_exports`, then `run_exports`) plays their timelines"
        );
    }
    json(answer)
}

/// `export_png` without `since`: a region of a page, a layer, or a page, at
/// most `max` pixels on its longest side.
pub(super) fn export_png(s: &EditorSession, args: &Value) -> Result<Answer, String> {
    let id = node(args, "id")?;
    let max = index(args, "max").unwrap_or(PNG_MAX);
    if max > PNG_CEILING {
        return Err(format!(
            "`max` is at most {PNG_CEILING}; export a part with `id` to see it closer"
        ));
    }
    let max = max.max(16) as f64;
    if let Some(region) = region(args)? {
        let page = region_page(s, id)?;
        let scale = (max / region.width().max(region.height())).min(2.0);
        let vp = png_viewport("`region`", region, scale, max)?;
        return Ok(Answer::Image(mastik_export::png::png(
            &s.doc,
            &s.resolved,
            &vp,
            page,
        )));
    }
    let png = match id {
        Some(id) if !is_page(s, id) => {
            // The box `raster_of` frames: the ink, effects and unclipped
            // children included, so `max` bounds what is drawn.
            let r = mastik_export::extent(&s.resolved, &[id])
                .ok_or_else(|| format!("`{}` has no bounds", id.to_wire()))?;
            let scale = (max / r.width().max(r.height()).max(1.0)).min(2.0);
            png_viewport("The layer", r, scale, max)?;
            let opts = mastik_export::png::RasterOpts {
                scale,
                ..Default::default()
            };
            let r = mastik_export::png::raster_of(&s.doc, &s.resolved, &[id], &opts)
                .ok_or("nothing to draw")?;
            mastik_export::png::encode_rgba8(&r.rgba, r.width, r.height)
        }
        _ => {
            let page = page_of(s, id)?;
            let view = mastik_export::extent(&s.resolved, &[page])
                .unwrap_or_else(|| mastik_core::kurbo::Rect::new(0.0, 0.0, 512.0, 512.0));
            let scale = (max / view.width().max(view.height()).max(1.0)).min(1.0);
            let vp = png_viewport("The page", view, scale, max)?;
            mastik_export::png::png(&s.doc, &s.resolved, &vp, page)
        }
    };
    Ok(Answer::Image(png))
}
