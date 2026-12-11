//! `mastik export` — one page or some of its layers in one format, or the
//! document's own export settings run headlessly (`--all`).

use super::{chosen_layers, chosen_page, load_document, size_flag};
use crate::infra::fs::same_file;
use crate::{Command, export, mcp, ui};
use mastik_core::{ExportScale, ExportText};

/// `mastik export <file> [format] …`: one file of one format.
#[derive(Debug, PartialEq)]
pub(crate) struct OneOff {
    file: String,
    format: ExportFormat,
    out: Option<String>,
    /// How big the raster comes out — `--scale 2`, `--width 512`, `--height 512`.
    ///
    /// Not an `Option`: the parser refuses all three for the formats that cannot
    /// use one, so `Times(1.0)` here means "unscaled", never "unasked".
    scale: ExportScale,
    /// `--page`: a page's number from 1, or its exact name.
    page: Option<String>,
    /// `--outlines`: an SVG's or a PDF's text as glyph outlines.
    text: ExportText,
    /// `--sizes 16,32,48`: an icon file's sizes, empty for its format's set.
    sizes: Vec<u32>,
    /// `--layer`, each a layer's id or exact name; empty for the whole page.
    layers: Vec<String>,
    /// `--quality`: a JPEG's, 1 to 100; the export row's default without one.
    quality: Option<u8>,
    /// `--animated`: an SVG that plays the timelines its layers are keyed on.
    motion: mastik_core::SvgMotion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExportFormat {
    Svg,
    Pdf,
    /// `--pdf --frames`: one PDF, a page per visible top-level frame.
    PdfFrames,
    Png,
    Jpeg,
    /// Lossless, as the export row's WebP is.
    Webp,
    /// A Windows icon of the page, one PNG entry per `--sizes` size.
    Ico,
    /// A macOS icon of the page, as `Ico` is.
    Icns,
    Json,
    /// Code export's plain HTML/CSS, zipped.
    Html,
    /// Code export's React components, zipped.
    React,
    /// Code export's Vue components, zipped.
    Vue,
    /// The whole document as a `.penpot` file.
    Penpot,
    /// The whole document as a `.sketch` file.
    Sketch,
    /// The prototype as one HTML file, the pages its export settings' flows
    /// reach (`mastik_export::prototype`).
    Prototype,
    /// Every flow's frames with their connectors and interactions in words, as
    /// one PDF for review (`mastik_export::flow_map`).
    FlowMap,
}

impl ExportFormat {
    fn extension(self) -> &'static str {
        match self {
            ExportFormat::Svg => "svg",
            ExportFormat::Pdf | ExportFormat::PdfFrames | ExportFormat::FlowMap => "pdf",
            ExportFormat::Png => "png",
            ExportFormat::Jpeg => "jpg",
            ExportFormat::Webp => "webp",
            ExportFormat::Ico => "ico",
            ExportFormat::Icns => "icns",
            ExportFormat::Json => "json",
            ExportFormat::Html | ExportFormat::React | ExportFormat::Vue => "zip",
            ExportFormat::Penpot => "penpot",
            ExportFormat::Sketch => "sketch",
            ExportFormat::Prototype => "html",
        }
    }

    /// Whether the format writes every page, so `--page` has nothing to choose.
    fn whole_document(self) -> bool {
        matches!(
            self,
            ExportFormat::Json
                | ExportFormat::Penpot
                | ExportFormat::Sketch
                | ExportFormat::Prototype
                | ExportFormat::FlowMap
        )
    }

    /// Whether the format is pixels, so a size flag applies.
    fn raster(self) -> bool {
        matches!(
            self,
            ExportFormat::Png | ExportFormat::Jpeg | ExportFormat::Webp
        )
    }

    /// The flag that asks for the format, for refusals to name.
    fn flag(self) -> &'static str {
        match self {
            ExportFormat::Svg => "--svg",
            ExportFormat::Pdf => "--pdf",
            ExportFormat::PdfFrames => "--pdf --frames",
            ExportFormat::Png => "--png",
            ExportFormat::Jpeg => "--jpeg",
            ExportFormat::Webp => "--webp",
            ExportFormat::Ico => "--ico",
            ExportFormat::Icns => "--icns",
            ExportFormat::Json => "--json",
            ExportFormat::Html => "--html",
            ExportFormat::React => "--react",
            ExportFormat::Vue => "--vue",
            ExportFormat::Penpot => "--penpot",
            ExportFormat::Sketch => "--sketch",
            ExportFormat::Prototype => "--prototype",
            ExportFormat::FlowMap => "--flow-map",
        }
    }
}

/// What `mastik export` takes, for its refusals and `help export`.
pub(crate) const EXPORT_USAGE: &str = "usage: mastik export <file.mastik> [--svg|--pdf|--html|--react|--vue] [--outlines] [--animated] \
         [--page <name|n>] [--layer <name|id>]... [-o <out>]\n       \
         mastik export <file.mastik> --png|--jpeg|--webp [--scale <n>|--width <px>|--height <px>] \
         [--quality <1-100>] [--page <name|n>] [--layer <name|id>]... [-o <out>]\n       \
         mastik export <file.mastik> --json|--penpot|--sketch|--prototype|--flow-map [-o <out>]\n       \
         mastik export <file.mastik> --ico|--icns [--sizes 16,32,48] [--page <name|n>] \
         [--layer <name|id>] [-o <out>]\n       \
         mastik export <file.mastik> --pdf --frames [--outlines] [--page <name|n>] [-o <out>]\n       \
         mastik export <file.mastik> --all [--scale-override <2x|512w|512h>] [--folders] \
         [--page <name|n>] [-o <dir>]";

pub(crate) fn parse_export(args: &[String]) -> Result<Command, String> {
    const USAGE: &str = EXPORT_USAGE;
    let mut file = None;
    let mut format = None;
    let mut out = None;
    let mut page = None;
    let mut all = false;
    let mut folders = false;
    let mut outlines = false;
    let mut animated = false;
    let mut frames = false;
    let mut scale: Option<(&str, ExportScale)> = None;
    let mut over = None;
    let mut sizes: Option<Vec<u32>> = None;
    let mut layers = Vec::new();
    let mut quality = None;
    let mut i = 0;
    while i < args.len() {
        let had = format;
        match args[i].as_str() {
            "--svg" => format = Some(ExportFormat::Svg),
            "--pdf" => format = Some(ExportFormat::Pdf),
            "--png" => format = Some(ExportFormat::Png),
            "--jpeg" | "--jpg" => format = Some(ExportFormat::Jpeg),
            "--webp" => format = Some(ExportFormat::Webp),
            "--layer" => {
                i += 1;
                let value = args.get(i).filter(|v| !v.starts_with('-'));
                layers.push(
                    value
                        .ok_or_else(|| format!("--layer wants a layer's name or id\n{USAGE}"))?
                        .clone(),
                );
            }
            "--quality" => {
                i += 1;
                quality = Some(
                    args.get(i)
                        .and_then(|v| v.parse::<u8>().ok())
                        .filter(|q| (1..=100).contains(q))
                        .ok_or_else(|| format!("--quality wants a number, 1 to 100\n{USAGE}"))?,
                );
            }
            "--ico" => format = Some(ExportFormat::Ico),
            "--icns" => format = Some(ExportFormat::Icns),
            "--sizes" => {
                i += 1;
                let text = args.get(i).ok_or_else(|| USAGE.to_string())?;
                let parsed: Option<Vec<u32>> =
                    text.split(',').map(|s| s.trim().parse().ok()).collect();
                sizes = Some(parsed.filter(|v| !v.is_empty()).ok_or_else(|| {
                    format!("--sizes wants pixel sizes such as 16,32,48, not {text:?}\n{USAGE}")
                })?);
            }
            "--json" => format = Some(ExportFormat::Json),
            "--html" => format = Some(ExportFormat::Html),
            "--react" => format = Some(ExportFormat::React),
            "--vue" => format = Some(ExportFormat::Vue),
            "--penpot" => format = Some(ExportFormat::Penpot),
            "--sketch" => format = Some(ExportFormat::Sketch),
            "--prototype" => format = Some(ExportFormat::Prototype),
            "--flow-map" => format = Some(ExportFormat::FlowMap),
            "--all" => all = true,
            "--folders" => folders = true,
            "--outlines" => outlines = true,
            "--animated" => animated = true,
            "--frames" => frames = true,
            // One value each and mutually exclusive: three ways of answering one
            // question. The typed flag is carried so the refusals can name it.
            flag @ ("--scale" | "--width" | "--height") => {
                i += 1;
                let text = args.get(i).ok_or_else(|| USAGE.to_string())?;
                let asked = size_flag(flag, text, USAGE)?;
                if let Some((had, _)) = scale {
                    return Err(format!(
                        "{had} and {flag} are two answers to one question — pick one\n{USAGE}"
                    ));
                }
                scale = Some((flag, asked));
            }
            "--scale-override" => {
                i += 1;
                let text = args.get(i).ok_or_else(|| USAGE.to_string())?;
                // The export row's own vocabulary, so a script types what the row shows.
                over = Some(ExportScale::from_label(text).ok_or_else(|| {
                    format!("--scale-override wants 2x, 512w or 512h, not {text:?}\n{USAGE}")
                })?);
            }
            "--page" => {
                i += 1;
                let name = args.get(i).ok_or_else(|| USAGE.to_string())?;
                page = Some(name.clone());
            }
            "-o" | "--out" => {
                i += 1;
                let name = args.get(i).ok_or_else(|| USAGE.to_string())?;
                // A flag is not a filename: taking the next token unconditionally
                // would make `-o --png` write SVG bytes into a file called `--png`,
                // since the `other if other.starts_with('-')` arm never sees it.
                if name.starts_with('-') {
                    return Err(format!(
                        "-o wants a filename, not the option {name}\n{USAGE}"
                    ));
                }
                out = Some(name.clone());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other}\n{USAGE}"));
            }
            // A second document is refused, not overwritten: a build step whose glob
            // matched twice would otherwise export the wrong document unnoticed.
            other if file.is_some() => {
                return Err(format!(
                    "export takes one document; got {} and {other}\n{USAGE}",
                    file.as_deref().unwrap_or_default()
                ));
            }
            other => file = Some(other.to_string()),
        }
        // A second format is refused, not overwritten: it would write one
        // format's bytes under a name `-o` gave for the other.
        if let (Some(had), Some(now)) = (had, format)
            && had != now
        {
            return Err(format!(
                "{} and {} are two formats — pick one\n{USAGE}",
                had.flag(),
                now.flag()
            ));
        }
        i += 1;
    }
    if frames && (all || format != Some(ExportFormat::Pdf)) {
        return Err(format!("--frames applies only to a one-off --pdf\n{USAGE}"));
    }
    if frames {
        format = Some(ExportFormat::PdfFrames);
    }
    // Checked against what the file can hold, so a typo is refused, not dropped.
    let icon = match format {
        Some(ExportFormat::Ico) => Some(mastik_core::ExportFormat::Ico),
        Some(ExportFormat::Icns) => Some(mastik_core::ExportFormat::Icns),
        _ => None,
    };
    let sizes = match (sizes, icon) {
        (None, _) => Vec::new(),
        (Some(_), None) => {
            return Err(format!("--sizes applies only to --ico and --icns\n{USAGE}"));
        }
        (Some(sizes), Some(f)) => {
            let held = f.icon_sizes();
            if let Some(bad) = sizes.iter().find(|s| !held.contains(s)) {
                let list: Vec<String> = held.iter().map(u32::to_string).collect();
                return Err(format!(
                    "--{} holds {}, not {bad}\n{USAGE}",
                    f.extension(),
                    list.join(", ")
                ));
            }
            sizes
        }
    };
    if all {
        // A different command, not a fourth format: `--all` writes many files at
        // the document's formats, so `-o` is a folder and `--png` has nowhere to apply.
        if format.is_some() {
            return Err(format!(
                "--all runs the document's own export settings, so it takes no format\n{USAGE}"
            ));
        }
        // The size flags are refused too, and the message points at
        // `--scale-override`, which overrules a size the file already carries.
        if let Some((had, _)) = scale {
            return Err(format!(
                "--all takes its sizes from the document; use --scale-override to force them all\n\
                 ({had} sets the size of a one-off export)\n{USAGE}"
            ));
        }
        if outlines {
            return Err(format!(
                "--all takes each file's text setting from the document\n{USAGE}"
            ));
        }
        if animated {
            return Err(format!(
                "--all takes each file's motion setting from the document\n{USAGE}"
            ));
        }
        if !layers.is_empty() || quality.is_some() {
            return Err(format!(
                "--all runs every layer's own settings, so it takes no --layer or --quality\n{USAGE}"
            ));
        }
        return Ok(Command::ExportAll {
            file: file.ok_or_else(|| USAGE.to_string())?,
            out,
            folders,
            scale_override: over,
            page,
        });
    }
    if folders {
        return Err(format!("--folders applies only to --all\n{USAGE}"));
    }
    if over.is_some() {
        return Err(format!(
            "--scale-override applies only to --all; a one-off export takes --scale\n{USAGE}"
        ));
    }
    // SVG is the default: the semantic format, needing no viewport arguments.
    let format = format.unwrap_or(ExportFormat::Svg);
    // Refused rather than ignored, as everywhere in this parser. The message names
    // the rule, since the commonest way to hit it is typing no format at all.
    if let Some((had, _)) = scale
        && !format.raster()
    {
        return Err(format!(
            "{had} is a raster size, so it applies only to --png, --jpeg and --webp\n{USAGE}"
        ));
    }
    if quality.is_some() && format != ExportFormat::Jpeg {
        return Err(format!("--quality applies only to --jpeg\n{USAGE}"));
    }
    if page.is_some() && format.whole_document() {
        let what = match format {
            ExportFormat::Prototype => "writes the pages its flows reach",
            ExportFormat::FlowMap => "draws the flows, wherever their frames are",
            _ => "writes every page",
        };
        return Err(format!(
            "{} {what}, so it takes no --page\n{USAGE}",
            format.flag()
        ));
    }
    // A document format writes every layer, and a frames PDF a page per frame.
    if !layers.is_empty() && (format.whole_document() || format == ExportFormat::PdfFrames) {
        return Err(format!(
            "{} writes whole pages, so it takes no --layer\n{USAGE}",
            format.flag()
        ));
    }
    // An icon file is one layer drawn at several sizes.
    if layers.len() > 1 && icon.is_some() {
        return Err(format!(
            "{} draws one layer; got {}\n{USAGE}",
            format.flag(),
            layers.len()
        ));
    }
    if outlines
        && !matches!(
            format,
            ExportFormat::Svg | ExportFormat::Pdf | ExportFormat::PdfFrames
        )
    {
        return Err(format!(
            "--outlines applies only to --svg and --pdf\n{USAGE}"
        ));
    }
    if animated && format != ExportFormat::Svg {
        return Err(format!("--animated applies only to --svg\n{USAGE}"));
    }
    Ok(Command::Export(OneOff {
        file: file.ok_or_else(|| USAGE.to_string())?,
        format,
        out,
        scale: scale.map_or(ExportScale::Times(1.0), |(_, s)| s),
        page,
        text: match outlines {
            true => ExportText::Outlines,
            false => ExportText::Live,
        },
        sizes,
        layers,
        quality,
        motion: match animated {
            true => mastik_core::SvgMotion::Animated,
            false => mastik_core::SvgMotion::Still,
        },
    }))
}

/// What to say when the raster limit took a scale down, or `None` when it did not.
///
/// `viewport_at` caps the multiplier silently, which a build script would not
/// notice (8× on a poster coming back 3.4×); like `plan`, this reports it.
///
/// Returns the sentence rather than printing it, so the decision is assertable
/// without capturing stderr. The size is named in the spec's own vocabulary
/// (`2x`, `512w`), not the multiplier it became.
///
/// `>=` rather than `==` is deliberate and currently indistinguishable: `px`
/// takes `ceil` of the same positive product, so `got` never exceeds `asked`.
/// The `>=` form survives a change to `px`'s clamp, and no test can tell the two apart.
///
/// `limit` is the side the format holds: `png::MAX_RASTER_SIDE`, or WebP's less.
fn clamp_note(
    view: mastik_core::kurbo::Rect,
    scale: ExportScale,
    got: (u32, u32),
    limit: u32,
) -> Option<String> {
    let w = view.width().max(1.0);
    let h = view.height().max(1.0);
    let f = scale.factor(w, h);
    let (asked_w, asked_h) = ((w * f).ceil(), (h * f).ceil());
    if f64::from(got.0) >= asked_w && f64::from(got.1) >= asked_h {
        return None;
    }
    Some(format!(
        "{} wants {asked_w:.0} × {asked_h:.0} px, past the {} px side or {} megapixel limit \
         — wrote {} × {} ({:.3}×)",
        scale.label(),
        limit,
        mastik_export::png::MAX_RASTER_PIXELS / 1_000_000,
        got.0,
        got.1,
        f64::from(got.0) / w,
    ))
}

/// Headless export (§7). Loads the document, resolves it, and writes one of the
/// export formats of one page, or of the layers `--layer` names — no window, no
/// GPU, no font service (text uses the bundled fallback, which keeps the output
/// deterministic in CI), except `--prototype`, which embeds the installed faces
/// the document names.
///
/// `scale` reaches only the raster arms, and the output path is not decorated with
/// it: `plan`'s `@2x` marker disambiguates a set of files, not this command's one
/// output.
///
/// `Width`/`Height` are resolved here, against the same box the render frames,
/// since `--width 512` is a different multiplier on every document.
pub(crate) fn run_export(e: &OneOff) -> Result<(), String> {
    use mastik_core::Resolved;

    let (file, format, scale, text) = (e.file.as_str(), e.format, e.scale, e.text);
    let mut doc = load_document(file)?;
    let res = Resolved::settled(&mut doc);
    let layers = chosen_layers(&doc, &e.layers, e.page.as_deref())?;
    // The layers' page when they are asked for, so `--page` is only a scope.
    let page = match layers.first().and_then(|l| doc.page_of(*l)) {
        Some(page) => page,
        None => chosen_page(&doc, e.page.as_deref())?,
    };
    // What the file draws: the layers, else the whole page.
    let origins = match layers.is_empty() {
        true => vec![page],
        false => layers.clone(),
    };
    let subject = match layers.len() {
        0 => "the page",
        1 => "the layer",
        _ => "the layers",
    };
    // A drawing draws what the app's exports draw, frames' fills left out as
    // asked (`plan::for_export`); a document format carries the fill as data.
    let draws = matches!(
        format,
        ExportFormat::Svg
            | ExportFormat::Pdf
            | ExportFormat::PdfFrames
            | ExportFormat::Png
            | ExportFormat::Jpeg
            | ExportFormat::Webp
            | ExportFormat::Ico
            | ExportFormat::Icns
    );
    let stripped = draws
        .then(|| mastik_export::plan::for_export(&doc, &origins))
        .flatten();
    let (doc, res) = stripped.unwrap_or((doc, res));

    let out_path = e
        .out
        .as_deref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| std::path::Path::new(file).with_extension(format.extension()));
    // `-o` naming the document itself would replace it with the export.
    if same_file(&out_path, std::path::Path::new(file)) {
        return Err(format!(
            "refusing to write the export over {file}, the document it is made from"
        ));
    }
    let replaced = out_path.exists();

    let data = match format {
        ExportFormat::Svg => {
            let export = mastik_export::svg::svg_moving(&doc, &res, &origins, text, e.motion);
            if !export.held.is_empty() {
                eprintln!("held still: {}", export.held.join(", "));
            }
            export.svg.into_bytes()
        }
        ExportFormat::Pdf => {
            let export = mastik_export::pdf::pdf_of(&doc, &res, &origins, text)
                .ok_or_else(|| format!("cannot convert {file} to PDF"))?;
            if !export.approximated.is_empty() {
                eprintln!("drawn differently: {}", export.approximated.join(", "));
            }
            export.pdf
        }
        ExportFormat::PdfFrames => {
            let pages: Vec<(String, Vec<mastik_core::NodeId>)> = doc
                .get(page)
                .map(|r| r.children().to_vec())
                .unwrap_or_default()
                .into_iter()
                .filter_map(|id| {
                    let n = doc.get(id)?;
                    (doc.shown(id) && matches!(n.kind(), mastik_core::NodeKind::Artboard { .. }))
                        .then(|| (n.name().to_string(), vec![id]))
                })
                .collect();
            if pages.is_empty() {
                return Err(format!("{file}: the page has no visible frames"));
            }
            let export = mastik_export::pdf::pdf_pages(&doc, &res, &pages, text)
                .ok_or_else(|| format!("cannot convert {file} to PDF"))?;
            if !export.approximated.is_empty() {
                eprintln!("drawn differently: {}", export.approximated.join(", "));
            }
            export.pdf
        }
        ExportFormat::Html | ExportFormat::React | ExportFormat::Vue => {
            use mastik_export::code::Target;
            // The layers asked for, else the page's top-level layers, laid out as
            // on the canvas.
            let origins = match layers.is_empty() {
                true => doc
                    .get(page)
                    .map(|r| r.children().to_vec())
                    .unwrap_or_default(),
                false => layers.clone(),
            };
            let target = match format {
                ExportFormat::React => Target::React,
                ExportFormat::Vue => Target::Vue,
                _ => Target::Html,
            };
            let export = target.export(&doc, &res, &origins);
            if !export.approximated.is_empty()
                || !export.positioned.is_empty()
                || !export.inlined.is_empty()
            {
                eprintln!(
                    "{} drawn differently, {} with fixed positions or as pictures, \
                     {} instances written out as layers — see report.txt",
                    export.approximated.len(),
                    export.positioned.len(),
                    export.inlined.len()
                );
            }
            export
                .zip()
                .map_err(|e| format!("cannot write the zip: {e}"))?
        }
        ExportFormat::Json => {
            let snap = mastik_export::snapshot(&doc, &res);
            serde_json::to_vec_pretty(&snap)
                .map_err(|e| format!("cannot serialize snapshot: {e}"))?
        }
        ExportFormat::Penpot | ExportFormat::Sketch => {
            let name = std::path::Path::new(file)
                .file_stem()
                .map_or_else(|| "Mastik".into(), |s| s.to_string_lossy().into_owned());
            let (bytes, approximated) = match format {
                ExportFormat::Sketch => mastik_export::sketch::export(&doc, &res, &name)
                    .map(|e| (e.bytes, e.approximated)),
                _ => mastik_export::penpot::export(&doc, &res, &name)
                    .map(|e| (e.bytes, e.approximated)),
            }
            .map_err(|e| format!("cannot write the zip: {e}"))?;
            if !approximated.is_empty() {
                eprintln!("drawn differently: {}", approximated.join(", "));
            }
            bytes
        }
        ExportFormat::Png | ExportFormat::Jpeg | ExportFormat::Webp => {
            use mastik_core::ExportFormat as Spec;
            let spec_format = match format {
                ExportFormat::Jpeg => Spec::Jpeg,
                ExportFormat::Webp => Spec::Webp,
                _ => Spec::Png,
            };
            let mut spec = mastik_core::ExportSpec::new(spec_format, scale);
            if let Some(q) = e.quality {
                spec.quality = q;
            }
            let view = mastik_export::extent(&res, &origins)
                .ok_or_else(|| format!("{file}: {subject} has nothing to draw"))?;
            let (w, h) = (view.width().max(1.0), view.height().max(1.0));
            let opts = mastik_export::png::RasterOpts {
                scale: mastik_export::plan::format_capped(scale.factor(w, h), w, h, spec_format),
                // What `plan::background_color` makes of a transparent JPEG row.
                background: (format == ExportFormat::Jpeg)
                    .then_some(mastik_core::peniko::Color::WHITE),
                ..Default::default()
            };
            let r = mastik_export::png::raster_of(&doc, &res, &origins, &opts)
                .ok_or_else(|| format!("{file}: {subject} has nothing to draw"))?;
            let limit = match format {
                ExportFormat::Webp => mastik_export::webp::MAX_SIDE,
                _ => mastik_export::png::MAX_RASTER_SIDE,
            };
            if let Some(note) = clamp_note(view, scale, (r.width, r.height), limit) {
                eprintln!("{note}");
            }
            mastik_export::plan::encode(&r, &spec)
        }
        ExportFormat::Ico | ExportFormat::Icns => {
            // The layer's or the page's whole drawing, centred in a square at each size.
            let format = match format {
                ExportFormat::Ico => mastik_core::ExportFormat::Ico,
                _ => mastik_core::ExportFormat::Icns,
            };
            let spec = mastik_core::ExportSpec {
                sizes: e.sizes.clone(),
                ..mastik_core::ExportSpec::new(format, ExportScale::Times(1.0))
            };
            let entries = mastik_export::icon::entries(&doc, &res, origins[0], &spec)
                .ok_or_else(|| format!("{file}: {subject} has nothing to draw"))?;
            mastik_export::icon::encode(format, &entries).unwrap_or_default()
        }
        ExportFormat::Prototype => prototype_html(&doc, file)?.into_bytes(),
        ExportFormat::FlowMap => {
            let export = mastik_export::flow_map::flow_map(&doc, &res).ok_or_else(|| {
                match mastik_export::flow_map::plans(&doc).is_empty() {
                    true => format!("{file}: no page has a flow to map"),
                    false => format!("cannot convert {file} to a flow map"),
                }
            })?;
            if !export.approximated.is_empty() {
                eprintln!("drawn differently: {}", export.approximated.join(", "));
            }
            export.pdf
        }
    };

    std::fs::write(&out_path, data)
        .map_err(|e| format!("cannot write {}: {e}", out_path.display()))?;
    // A door that writes with no dialog owes its count of what it replaced.
    let note = if replaced { " (replaced)" } else { "" };
    println!("wrote {}{note}", out_path.display());
    Ok(())
}

/// `--prototype`: the HTML player of `doc`'s chosen flows. The installed faces of
/// the families the document names are registered first, so the file carries the
/// fonts the canvas would draw with.
fn prototype_html(doc: &mastik_core::Document, file: &str) -> Result<String, String> {
    let (wasm, glue) = export::prototype::player_build(doc)?;
    mcp::system_fonts::SystemFonts::load().register_for(doc);
    let player = mastik_export::prototype::Player {
        wasm: &wasm,
        glue: &glue,
    };
    let parts =
        mastik_export::prototype::Parts::of(doc, player).map_err(|e| format!("{file}: {e}"))?;
    Ok(parts.html())
}

/// Headless run of the document's own export settings (§7).
///
/// Exits 1 when no layer has export settings, or when every file was skipped:
/// a build step that succeeds without producing its output goes unnoticed.
///
/// The whole plan is rendered before anything is written, so a failure part way
/// through leaves files that all came from one state of the document.
pub(crate) fn run_export_all(
    file: &str,
    out: Option<&str>,
    folders: bool,
    scale_override: Option<ExportScale>,
    page: Option<&str>,
) -> Result<(), String> {
    let report = export_all(file, out, folders, scale_override, page)?;
    println!("{report}");
    Ok(())
}

/// [`run_export_all`]'s work, answering the line it prints.
fn export_all(
    file: &str,
    out: Option<&str>,
    folders: bool,
    scale_override: Option<ExportScale>,
    page: Option<&str>,
) -> Result<String, String> {
    use mastik_core::Resolved;

    let mut doc = load_document(file)?;
    let res = Resolved::settled(&mut doc);

    // Every layer carrying settings, in document order — the same set and the same
    // order the panel's *Export all* collects (drafts left out), so the two produce
    // the same files. `--page` names the one page instead.
    let mut subjects = Vec::new();
    let mut stack: Vec<mastik_core::NodeId> = match page {
        Some(_) => vec![chosen_page(&doc, page)?],
        None => doc.gathered_pages().collect(),
    };
    while let Some(id) = stack.pop() {
        let Some(node) = doc.get(id) else { continue };
        if mastik_core::build::exported_in_bulk(&doc, id) {
            subjects.push(id);
        }
        stack.extend(node.children().iter().copied());
    }
    // `all_in_document_order`, matching the panel exactly — see `exportable_layers`.
    let subjects = mastik_core::build::all_in_document_order(&doc, &subjects);
    if subjects.is_empty() {
        return Err(format!("{file}: no layer has export settings"));
    }

    let dir = out
        .map(std::path::PathBuf::from)
        .or_else(|| std::path::Path::new(file).parent().map(Into::into))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let plan = mastik_export::plan(
        &doc,
        &res,
        &subjects,
        mastik_export::PlanOptions {
            folders_from_names: folders,
            scale_override,
            unset: None,
            rows_unfilled: false,
        },
    );

    // The pictures beside a linked table, for every row a file reads, as the
    // app's export worker reads them.
    let doc = export::run::with_row_pictures(doc, &plan);
    let mut written = Vec::new();
    let mut skipped = 0usize;
    // A cell naming a missing picture counts once however many files read it.
    let mut missing = Vec::new();
    let mut overflowing: Vec<(mastik_core::NodeId, usize)> = Vec::new();
    for f in &plan {
        let (data, filled) = mastik_export::plan::render_noted(&doc, &res, f);
        for cell in filled.missing_pictures {
            if !missing.contains(&cell) {
                missing.push(cell);
            }
        }
        for row in filled.overflowing {
            if !overflowing.contains(&(f.node, row)) {
                overflowing.push((f.node, row));
            }
        }
        match data {
            Some(data) => written.push((dir.join(&f.path), data)),
            None => {
                eprintln!("skipped {} — that layer has no size", f.path);
                skipped += 1;
            }
        }
    }
    // Every file skipped is a failure: `subjects.is_empty()` above counts layers,
    // not files produced. The raster arm is the reachable one — `png::raster_of`
    // opens with `extent(res, origins)?`, so an ink-less layer skips every raster
    // spec, while the SVG arm always returns `Some`.
    if written.is_empty() {
        return Err(format!(
            "{file}: every export was skipped — no layer with export settings has a size \
             ({skipped} skipped)"
        ));
    }
    // A door that writes with no dialog owes a count of what it replaced (§15 D636),
    // and this one is the worse case: with no `-o`, `dir` is the folder holding the
    // `.mastik`, where a hand-authored `logo.svg` may sit. The count is taken before
    // the write, since afterwards every path exists. Same sentence as
    // `write_export`'s, a separate implementation of the same walk.
    let replaced = write_planned(&written)?;
    let report = export_all_report(written.len(), replaced, skipped, &dir);
    let refused = export::run::refused_count(&doc, &missing);
    let report = match missing.len() - refused {
        0 => report,
        n => format!("{report} ({} not found)", ui::count(n, "picture")),
    };
    let report = match refused {
        0 => report,
        n => format!("{report} ({} not read)", ui::count(n, "picture")),
    };
    Ok(match overflowing.len() {
        0 => report,
        1 => format!("{report} (1 row overflows its box)"),
        n => format!("{report} ({n} rows overflow their box)"),
    })
}

/// Write a rendered plan to disk, answering how many of those paths already held
/// a file.
///
/// The count is taken before the write, since afterwards every path exists; it has
/// the same shape as `panels::export::write_export`'s folder arm. Separate from
/// `run_export_all` so the count is assertable rather than only printed.
pub(super) fn write_planned(files: &[(std::path::PathBuf, Vec<u8>)]) -> Result<usize, String> {
    let mut replaced = 0usize;
    for (path, data) in files {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        if path.exists() {
            replaced += 1;
        }
        std::fs::write(path, data).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(replaced)
}

/// What `--all` says when it is done.
///
/// The folder comes first and the parenthetical counts follow, since a terminal
/// line is not truncated. `(n replaced)` is owed by any door that writes without
/// a dialog.
pub(super) fn export_all_report(
    written: usize,
    replaced: usize,
    skipped: usize,
    dir: &std::path::Path,
) -> String {
    let mut out = format!(
        "wrote {} file{} to {}",
        written,
        if written == 1 { "" } else { "s" },
        dir.display(),
    );
    if replaced > 0 {
        out.push_str(&format!(" ({replaced} replaced)"));
    }
    if skipped > 0 {
        out.push_str(&format!(" ({skipped} skipped)"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app, parse};

    /// `--frames` turns `--pdf` into a page per frame, takes `--outlines`, and is
    /// refused anywhere else.
    #[test]
    fn frames_applies_only_to_a_one_off_pdf() {
        let export = |s: &[&str]| {
            let mut v = vec!["export".to_string(), "a.mastik".to_string()];
            v.extend(s.iter().map(|a| a.to_string()));
            parse(&v)
        };
        assert!(matches!(
            export(&["--pdf", "--frames", "--outlines"]),
            Ok(Command::Export(OneOff {
                format: ExportFormat::PdfFrames,
                text: ExportText::Outlines,
                ..
            }))
        ));
        for refused in [
            &["--frames"][..],
            &["--svg", "--frames"],
            &["--all", "--frames"],
            &["--pdf", "--frames", "--scale", "2"],
        ] {
            assert!(export(refused).is_err(), "{refused:?}");
        }
    }

    fn export(args: &[&str]) -> Result<Command, String> {
        let mut v = vec!["export".to_string()];
        v.extend(args.iter().map(|s| s.to_string()));
        parse(&v)
    }

    /// A one-off export of `file`'s page in `format` to `out`, as typed with no
    /// other flag.
    fn one_off(file: &str, format: ExportFormat, out: Option<&str>) -> OneOff {
        OneOff {
            file: file.into(),
            format,
            out: out.map(Into::into),
            scale: ExportScale::Times(1.0),
            page: None,
            text: ExportText::Live,
            sizes: Vec::new(),
            layers: Vec::new(),
            quality: None,
            motion: mastik_core::SvgMotion::Still,
        }
    }

    #[test]
    fn export_defaults_to_svg() {
        assert_eq!(
            export(&["a.mastik"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Svg,
                out: None,
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
    }

    #[test]
    fn export_accepts_a_format_and_an_output_path() {
        assert_eq!(
            export(&["a.mastik", "--png", "-o", "out.png"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Png,
                out: Some("out.png".into()),
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
        assert_eq!(
            export(&["--json", "a.mastik"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Json,
                out: None,
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
        assert_eq!(
            export(&["a.mastik", "--html"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Html,
                out: None,
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
        for (flag, format) in [
            ("--react", ExportFormat::React),
            ("--vue", ExportFormat::Vue),
            ("--penpot", ExportFormat::Penpot),
            ("--sketch", ExportFormat::Sketch),
            ("--prototype", ExportFormat::Prototype),
            ("--flow-map", ExportFormat::FlowMap),
        ] {
            assert_eq!(
                export(&["a.mastik", flag]).unwrap(),
                Command::Export(OneOff {
                    file: "a.mastik".into(),
                    format,
                    out: None,
                    scale: ExportScale::Times(1.0),
                    page: None,
                    text: ExportText::Live,
                    sizes: Vec::new(),
                    layers: Vec::new(),
                    quality: None,
                    motion: mastik_core::SvgMotion::Still,
                })
            );
        }
    }

    /// `--ico` and `--icns` take `--sizes`, checked against what each file holds;
    /// `--sizes` on any other format, a raster size on an icon and a bad list are
    /// refused.
    #[test]
    fn an_icon_export_takes_sizes_its_file_can_hold() {
        assert!(matches!(
            export(&["a.mastik", "--ico", "--sizes", "16, 32,256"]),
            Ok(Command::Export(OneOff { format: ExportFormat::Ico, ref sizes, .. })) if sizes == &[16, 32, 256]
        ));
        assert!(matches!(
            export(&["a.mastik", "--icns"]),
            Ok(Command::Export(OneOff { format: ExportFormat::Icns, ref sizes, .. })) if sizes.is_empty()
        ));
        for refused in [
            &["a.mastik", "--icns", "--sizes", "48"][..],
            &["a.mastik", "--ico", "--sizes", "512"],
            &["a.mastik", "--ico", "--sizes", "16,x"],
            &["a.mastik", "--png", "--sizes", "16"],
            &["a.mastik", "--ico", "--scale", "2"],
            &["a.mastik", "--ico", "--outlines"],
        ] {
            assert!(export(refused).is_err(), "{refused:?}");
        }
    }

    /// A format that writes every page refuses `--page`, naming itself; the
    /// prototype and the flow map say what they write instead.
    /// flip: the refusal naming `extension()` → fails at `--prototype`.
    #[test]
    fn a_whole_document_format_takes_no_page() {
        for (flag, what) in [
            ("--json", "writes every page"),
            ("--penpot", "writes every page"),
            ("--sketch", "writes every page"),
            ("--prototype", "writes the pages its flows reach"),
            ("--flow-map", "draws the flows"),
        ] {
            let err = export(&["a.mastik", flag, "--page", "2"]).unwrap_err();
            assert!(err.starts_with(&format!("{flag} {what}")), "{err}");
        }
    }

    /// `--outlines` outlines an SVG's or a PDF's text and is refused anywhere it
    /// would do nothing.
    #[test]
    fn outlines_apply_to_the_vector_formats_only() {
        assert_eq!(
            export(&["a.mastik", "--pdf", "--outlines"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Pdf,
                out: None,
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Outlines,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
        assert!(
            export(&["a.mastik", "--outlines"]).is_ok(),
            "SVG is the default"
        );
        for refused in [
            &["a.mastik", "--png", "--outlines"][..],
            &["a.mastik", "--all", "--outlines"],
        ] {
            assert!(export(refused).is_err(), "{refused:?}");
        }
    }

    /// `--animated` asks an SVG to play its timelines and is refused anywhere else.
    #[test]
    fn animated_applies_to_svg_only() {
        assert_eq!(
            export(&["a.mastik", "--animated"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Svg,
                out: None,
                scale: ExportScale::Times(1.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Animated,
            })
        );
        for refused in [
            &["a.mastik", "--png", "--animated"][..],
            &["a.mastik", "--pdf", "--animated"],
            &["a.mastik", "--all", "--animated"],
        ] {
            assert!(export(refused).is_err(), "{refused:?}");
        }
    }

    /// `--scale` is a raster argument and is refused wherever it cannot apply
    /// rather than ignored, so a build script cannot think it asked for 2× and get 1×.
    #[test]
    fn scale_is_a_raster_argument_and_is_refused_everywhere_else() {
        assert_eq!(
            export(&["a.mastik", "--png", "--scale", "2"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Png,
                out: None,
                scale: ExportScale::Times(2.0),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );
        // Fractional, because Figma's ladder starts at 0.5×.
        assert_eq!(
            export(&["a.mastik", "--png", "--scale", "0.5"]).unwrap(),
            Command::Export(OneOff {
                file: "a.mastik".into(),
                format: ExportFormat::Png,
                out: None,
                scale: ExportScale::Times(0.5),
                page: None,
                text: ExportText::Live,
                sizes: Vec::new(),
                layers: Vec::new(),
                quality: None,
                motion: mastik_core::SvgMotion::Still,
            })
        );

        // The ways it cannot apply; with no format typed the SVG default is inherited.
        for args in [
            vec!["a.mastik", "--svg", "--scale", "2"],
            vec!["a.mastik", "--json", "--scale", "2"],
            vec!["a.mastik", "--scale", "2"],
            vec!["a.mastik", "--svg", "--width", "512"],
            vec!["a.mastik", "--height", "512"],
        ] {
            let err = export(&args).unwrap_err();
            assert!(
                err.contains("applies only to --png, --jpeg and --webp"),
                "{args:?}: {err}"
            );
        }
        for raster in ["--jpeg", "--webp"] {
            assert!(
                export(&["a.mastik", raster, "--width", "512"]).is_ok(),
                "{raster} takes a size"
            );
        }
        // On `--all` the message names the flag that would have worked.
        let err = export(&["a.mastik", "--all", "--scale", "2"]).unwrap_err();
        assert!(err.contains("--scale-override"), "{err}");

        // A number that cannot be a size is a parse error, not a silent 1×.
        for bad in ["0", "-2", "abc", "", "nan"] {
            assert!(
                export(&["a.mastik", "--png", "--scale", bad]).is_err(),
                "--scale {bad:?} was accepted"
            );
        }
        for flag in ["--scale", "--width", "--height"] {
            assert!(
                export(&["a.mastik", "--png", flag]).is_err(),
                "{flag} with nothing after it"
            );
            assert!(
                export(&["a.mastik", "--png", flag, "0"]).is_err(),
                "{flag} 0 was accepted"
            );
        }
    }

    /// `--width` and `--height` pin an axis; any two of the three size flags
    /// together are refused rather than resolved by a precedence rule.
    #[test]
    fn width_and_height_are_the_other_two_ways_to_ask_and_only_one_may_be_asked() {
        let png = |args: &[&str], want: ExportScale| {
            assert_eq!(
                export(args).unwrap(),
                Command::Export(OneOff {
                    file: "a.mastik".into(),
                    format: ExportFormat::Png,
                    out: None,
                    scale: want,
                    page: None,
                    text: ExportText::Live,
                    sizes: Vec::new(),
                    layers: Vec::new(),
                    quality: None,
                    motion: mastik_core::SvgMotion::Still,
                }),
                "{args:?}"
            );
        };
        png(
            &["a.mastik", "--png", "--width", "512"],
            ExportScale::Width(512),
        );
        png(
            &["a.mastik", "--png", "--height", "1024"],
            ExportScale::Height(1024),
        );

        // Every pair in both orders, so a rule firing one way round fails.
        for pair in [
            ["--scale", "--width"],
            ["--width", "--scale"],
            ["--scale", "--height"],
            ["--height", "--scale"],
            ["--width", "--height"],
            ["--height", "--width"],
        ] {
            let err = export(&["a.mastik", "--png", pair[0], "2", pair[1], "2"]).unwrap_err();
            assert!(
                err.contains("two answers to one question"),
                "{pair:?}: {err}"
            );
            // The message names both flags.
            assert!(err.contains(pair[0]) && err.contains(pair[1]), "{err}");
        }

        // The same flag twice is refused too.
        assert!(
            export(&["a.mastik", "--png", "--scale", "2", "--scale", "3"]).is_err(),
            "--scale twice"
        );
        // So are two formats, which would write one's bytes under the other's
        // name. flip: `parse_export` without its two-formats check → fails here.
        let err = export(&["a.mastik", "--png", "-o", "a.png", "--svg"]).unwrap_err();
        assert!(err.contains("--png and --svg"), "{err}");
        assert!(
            export(&["a.mastik", "--png", "--png"]).is_ok(),
            "one format twice"
        );
        assert!(
            export(&["a.mastik", "--pdf", "--frames"]).is_ok(),
            "--frames is no second format"
        );
    }

    /// `--scale-override` belongs to `--all` and takes the export row's own
    /// vocabulary (`ExportScale::from_label`), so one flag covers all three sizes.
    #[test]
    fn scale_override_belongs_to_all_and_speaks_the_rows_vocabulary() {
        let all = |args: &[&str], want: Option<ExportScale>| {
            assert_eq!(
                export(args).unwrap(),
                Command::ExportAll {
                    file: "a.mastik".into(),
                    out: None,
                    folders: false,
                    scale_override: want,
                    page: None,
                },
                "{args:?}"
            );
        };
        all(&["a.mastik", "--all"], None);
        all(
            &["a.mastik", "--all", "--scale-override", "1x"],
            Some(ExportScale::Times(1.0)),
        );
        all(
            &["a.mastik", "--all", "--scale-override", "2"],
            Some(ExportScale::Times(2.0)),
        );
        all(
            &["a.mastik", "--all", "--scale-override", "512w"],
            Some(ExportScale::Width(512)),
        );

        // Not on a one-off, where `--scale` is the flag.
        let err = export(&["a.mastik", "--png", "--scale-override", "2x"]).unwrap_err();
        assert!(err.contains("applies only to --all"), "{err}");

        for bad in ["", "2px", "abc", "0x", "-1"] {
            assert!(
                export(&["a.mastik", "--all", "--scale-override", bad]).is_err(),
                "--scale-override {bad:?} was accepted"
            );
        }
    }

    #[test]
    fn export_rejects_missing_input_and_bad_flags() {
        assert!(export(&[]).is_err(), "no input file");
        assert!(export(&["a.mastik", "--gif"]).is_err(), "unknown format");
        assert!(export(&["a.mastik", "-o"]).is_err(), "-o without a value");

        // flip: the unconditional `args.get(i)` in the `-o` arm → the first fails;
        // `other => file = Some(…)` without the `file.is_some()` guard → the second
        // fails. The `-o --png` case is about a silent SVG: the format flag is lost.
        assert!(
            export(&["a.mastik", "-o", "--png"]).is_err(),
            "-o swallowed the format flag"
        );
        assert!(
            export(&["a.mastik", "b.mastik"]).is_err(),
            "a second document overwrote the first"
        );
        // The second name is refused wherever it sits.
        assert!(
            export(&["a.mastik", "--png", "b.mastik", "-o", "out.png"]).is_err(),
            "a second document after the flags"
        );
    }

    /// The headless path end to end: no window, no GPU, no font service.
    #[test]
    fn export_writes_each_format_without_a_display() {
        use mastik_core::kurbo::Size;
        use mastik_core::{Document, Fill, IdSource, NodeKind, Operation, Transaction};

        let mut ids = IdSource::new(0xE7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let ab = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: ab,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(32.0, 24.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: ab,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgba8(
                        10, 20, 30, 255,
                    ))
                    .into(),
                    visible: true,
                }]),
            },
        ]))
        .unwrap();

        let dir = std::env::temp_dir().join(format!("mastik-export-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("doc.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let src = src.to_string_lossy().into_owned();

        for (format, ext) in [
            (ExportFormat::Svg, "svg"),
            (ExportFormat::Pdf, "pdf"),
            (ExportFormat::PdfFrames, "frames.pdf"),
            (ExportFormat::Png, "png"),
            (ExportFormat::Jpeg, "jpg"),
            (ExportFormat::Webp, "webp"),
            (ExportFormat::Ico, "ico"),
            (ExportFormat::Icns, "icns"),
            (ExportFormat::Json, "json"),
            (ExportFormat::Html, "zip"),
            (ExportFormat::React, "zip"),
            (ExportFormat::Vue, "zip"),
        ] {
            let out = dir.join(format!("out.{ext}"));
            run_export(&one_off(&src, format, Some(&out.to_string_lossy())))
                .expect("export succeeds");
            let written = std::fs::read(&out).expect("output exists");
            assert!(!written.is_empty(), "{ext} export was empty");
        }

        // PNG really is a PNG, not an empty stub.
        let png = std::fs::read(dir.join("out.png")).unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n", "PNG signature");
        // And the zip a zip.
        let zip = std::fs::read(dir.join("out.zip")).unwrap();
        assert_eq!(&zip[..4], b"PK\x03\x04", "zip signature");
        // A JPEG a JPEG, and a WebP the page's pixels exactly, being lossless.
        let jpg = std::fs::read(dir.join("out.jpg")).unwrap();
        assert_eq!(&jpg[..3], b"\xff\xd8\xff", "JPEG signature");
        let webp = image::load_from_memory(&std::fs::read(dir.join("out.webp")).unwrap())
            .unwrap()
            .to_rgba8();
        let png = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!(webp.dimensions(), png.dimensions());
        assert!(webp == png, "the WebP draws what the PNG does");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An empty page is refused alike by every raster format, a PNG included.
    /// flip: a PNG page arm framing an empty page on a fallback square → fails
    /// at the PNG.
    #[test]
    fn every_raster_format_refuses_an_empty_page() {
        let mut ids = mastik_core::IdSource::new(0xE8);
        let doc = mastik_core::Document::new(ids.mint());
        let dir = std::env::temp_dir().join(format!(
            "mastik-export-empty-{}",
            crate::library::ids::mint()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("empty.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let src = src.to_string_lossy().into_owned();
        for (format, ext) in [
            (ExportFormat::Png, "png"),
            (ExportFormat::Jpeg, "jpg"),
            (ExportFormat::Webp, "webp"),
        ] {
            let out = dir.join(format!("out.{ext}"));
            let said = run_export(&one_off(&src, format, Some(&out.to_string_lossy())));
            assert!(
                said.as_ref().is_err_and(|e| e.contains("nothing to draw")),
                "{ext}: {said:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--layer` repeats, `--quality` is JPEG's, and a layer is refused where the
    /// format writes whole pages; an icon takes one.
    #[test]
    fn export_takes_layers_and_a_quality() {
        assert!(matches!(
            export(&["a.mastik", "--png", "--layer", "Logo", "--layer", "5a:2"]),
            Ok(Command::Export(OneOff { ref layers, .. })) if layers == &["Logo", "5a:2"]
        ));
        assert!(matches!(
            export(&["a.mastik", "--jpeg", "--quality", "70"]),
            Ok(Command::Export(OneOff {
                format: ExportFormat::Jpeg,
                quality: Some(70),
                ..
            }))
        ));
        assert!(export(&["a.mastik", "--ico", "--layer", "Logo"]).is_ok());
        for refused in [
            &["a.mastik", "--layer"][..],
            &["a.mastik", "--layer", "--png"],
            &["a.mastik", "--png", "--quality", "70"],
            &["a.mastik", "--jpeg", "--quality", "0"],
            &["a.mastik", "--jpeg", "--quality", "101"],
            &["a.mastik", "--json", "--layer", "Logo"],
            &["a.mastik", "--sketch", "--layer", "Logo"],
            &["a.mastik", "--pdf", "--frames", "--layer", "Logo"],
            &["a.mastik", "--ico", "--layer", "A", "--layer", "B"],
            &["a.mastik", "--all", "--layer", "Logo"],
        ] {
            assert!(export(refused).is_err(), "{refused:?}");
        }
    }

    /// A page holding Card (a 40 × 20 frame) and two 10 × 10 rects named Dot, one
    /// inside Card and one beside it, on two pages: Card's on the first.
    fn layered(dir: &std::path::Path) -> (String, [mastik_core::NodeId; 4]) {
        use mastik_core::kurbo::{Affine, Size};
        use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};
        let mut ids = IdSource::new(0x1A7);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (card, inner, outer, other) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
        let page2 = ids.mint();
        let rect = |id, parent, at: (f64, f64), name: &str| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate(at)),
            name: Some(name.into()),
        };
        let black = |id| Operation::SetFills {
            id,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::BLACK).into(),
                visible: true,
            }]),
        };
        let page = doc.first_page();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: card,
                parent: page,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(40.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Card".into()),
            },
            rect(inner, card, (5.0, 5.0), "Dot"),
            black(inner),
            rect(outer, page, (100.0, 0.0), "Dot"),
            black(outer),
            Operation::AddPage {
                id: page2,
                index: 1,
                name: "Two".into(),
                ground: None,
                draft: false,
                modes: Vec::new(),
                flows: Vec::new(),
                play: Default::default(),
            },
            rect(other, page2, (0.0, 0.0), "Other"),
            black(other),
        ]))
        .unwrap();
        let file = dir.join("layered.mastik");
        std::fs::write(&file, mastik_core::io::save(&doc).unwrap()).unwrap();
        (
            file.to_string_lossy().into_owned(),
            [card, inner, outer, other],
        )
    }

    /// `--layer` finds a layer by id or by a name only it has, scoped by `--page`;
    /// a shared name, a page's id, a missing name and layers on two pages are
    /// refused; a layer inside another asked for is drawn once, with it.
    #[test]
    fn layers_are_chosen_by_id_or_a_name_of_their_own() {
        let dir = std::env::temp_dir().join(format!("mastik-layers-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, [card, inner, outer, other]) = layered(&dir);
        let doc = mastik_core::io::load(&std::fs::read(&file).unwrap()).unwrap();
        let pick = |asked: &[&str], page: Option<&str>| {
            let asked: Vec<String> = asked.iter().map(|a| a.to_string()).collect();
            chosen_layers(&doc, &asked, page)
        };
        assert_eq!(pick(&["Card"], None), Ok(vec![card]));
        assert_eq!(pick(&[&outer.to_wire()], None), Ok(vec![outer]));
        assert_eq!(pick(&["Other"], Some("Two")), Ok(vec![other]));
        assert_eq!(
            pick(&["Card", &inner.to_wire()], None),
            Ok(vec![card]),
            "the dot inside Card is drawn with it"
        );
        let shared = pick(&["Dot"], None).unwrap_err();
        assert!(shared.starts_with("2 layers are named \"Dot\""), "{shared}");
        assert!(shared.contains(&inner.to_wire()) && shared.contains(&outer.to_wire()));
        assert!(pick(&["Other"], Some("1")).is_err(), "Other is on page Two");
        assert!(pick(&["Nothing"], None).is_err());
        assert!(pick(&[&doc.first_page().to_wire()], None).is_err());
        assert!(pick(&["Card", "Other"], None).is_err(), "two pages");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// An export of one layer is framed on that layer alone, whatever else the
    /// page holds, in every raster format.
    ///
    /// flip: `run_export` drawing the page whatever `--layer` asks → fails at
    /// "framed on Card".
    #[test]
    fn a_layer_exports_on_its_own() {
        let dir = std::env::temp_dir().join(format!("mastik-layer-export-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (file, _) = layered(&dir);
        for format in [ExportFormat::Png, ExportFormat::Jpeg, ExportFormat::Webp] {
            let out = dir.join(format!("card.{}", format.extension()));
            run_export(&OneOff {
                layers: vec!["Card".into()],
                scale: ExportScale::Times(2.0),
                ..one_off(&file, format, Some(&out.to_string_lossy()))
            })
            .unwrap();
            let img = image::load_from_memory(&std::fs::read(&out).unwrap()).unwrap();
            assert_eq!(
                (img.width(), img.height()),
                (80, 40),
                "framed on Card, {format:?}"
            );
        }
        let svg = dir.join("card.svg");
        run_export(&OneOff {
            layers: vec!["Card".into()],
            ..one_off(&file, ExportFormat::Svg, Some(&svg.to_string_lossy()))
        })
        .unwrap();
        let svg = std::fs::read_to_string(svg).unwrap();
        assert!(svg.contains("viewBox=\"0 0 40 20\""), "{svg}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `mastik export --png` leaves out a frame's fill flagged out of exports, as
    /// the app's exports do; the flag-off control draws it.
    ///
    /// flip: `run_export` drawing the document as it is (`draws` false) → fails
    /// at "no ground".
    #[test]
    fn export_leaves_a_flagged_fill_out() {
        use mastik_core::kurbo::Size;
        use mastik_core::{Document, Fill, IdSource, NodeKind, Operation, Transaction};

        let dir = std::env::temp_dir().join(format!("mastik-export-flag-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for hidden in [true, false] {
            let mut ids = IdSource::new(0xE8);
            let root = ids.mint();
            let mut doc = Document::new(root);
            let (frame, dot) = (ids.mint(), ids.mint());
            let fill = |id, color| Operation::SetFills {
                id,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::Brush::Solid(color).into(),
                    visible: true,
                }]),
            };
            doc.apply(&Transaction(vec![
                Operation::CreateNode {
                    id: frame,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Artboard {
                        size: Size::new(16.0, 16.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                },
                fill(frame, mastik_core::peniko::Color::WHITE),
                Operation::CreateNode {
                    id: dot,
                    parent: frame,
                    index: 0,
                    kind: NodeKind::Rect {
                        size: Size::new(4.0, 4.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: None,
                },
                fill(dot, mastik_core::peniko::Color::BLACK),
                Operation::SetFillHiddenInExport { id: frame, hidden },
            ]))
            .unwrap();
            let src = dir.join(format!("flag-{hidden}.mastik"));
            std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
            let out = dir.join(format!("flag-{hidden}.png"));
            run_export(&one_off(
                &src.to_string_lossy(),
                ExportFormat::Png,
                Some(&out.to_string_lossy()),
            ))
            .expect("export succeeds");
            let png = image::load_from_memory(&std::fs::read(&out).unwrap())
                .unwrap()
                .to_rgba8();
            assert_eq!(png.width(), 16, "the fixture: the page is the frame");
            let want = if hidden { 0 } else { 255 };
            assert_eq!(
                png.get_pixel(12, 12).0[3],
                want,
                "no ground, hidden={hidden}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--scale 2` doubles both sides of the raster, read out of the PNG header so
    /// the assertion survives the whole write.
    ///
    /// flip: `run_export` pinned back to `viewport_over` → fails at `2× is not
    /// twice 1×`, with both files identical.
    ///
    /// flip: `factor`'s `Width`/`Height` arms exchanged → fails on the `Width` line,
    /// `(128, 96)` against `(96, 72)`. It bites only because the fixture is 32×24.
    #[test]
    fn scale_multiplies_the_pixels_the_png_actually_carries() {
        use mastik_core::kurbo::Size;
        use mastik_core::{Document, Fill, IdSource, NodeKind, Operation, Transaction};

        let mut ids = IdSource::new(0x5CA1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let ab = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: ab,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(32.0, 24.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::SetFills {
                id: ab,
                fills: mastik_core::item::keyed_by_position([Fill {
                    brush: mastik_core::Brush::Solid(mastik_core::peniko::Color::from_rgba8(
                        10, 20, 30, 255,
                    ))
                    .into(),
                    visible: true,
                }]),
            },
        ]))
        .unwrap();

        // Process-unique, so a second `cargo test` on the same machine cannot read
        // a half-written file and fail like an export defect.
        let dir = std::env::temp_dir().join(format!("mastik-export-scale-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("doc.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let src = src.to_string_lossy().into_owned();

        let sides = |scale: ExportScale, name: &str| {
            let out = dir.join(name);
            run_export(&OneOff {
                scale,
                ..one_off(&src, ExportFormat::Png, Some(&out.to_string_lossy()))
            })
            .expect("export succeeds");
            let png = std::fs::read(&out).unwrap();
            // IHDR's width and height, big-endian, at a fixed offset in every PNG.
            let n = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
            (n(16), n(20))
        };

        let (w1, h1) = sides(ExportScale::Times(1.0), "one.png");
        let (w2, h2) = sides(ExportScale::Times(2.0), "two.png");
        assert!(
            w1 > 1 && h1 > 1,
            "the fixture has no size to double: {w1}×{h1}"
        );
        assert_eq!((w2, h2), (w1 * 2, h1 * 2), "2× is not twice 1×");

        // The pinned axis answers and the other follows: the fixture is 32×24, so 96
        // wide is 3× and 72 tall, and 96 tall is 4× and 128 wide. Asserting both
        // sides of both catches swapped axes.
        assert_eq!(sides(ExportScale::Width(96), "w.png"), (96, 72));
        assert_eq!(sides(ExportScale::Height(96), "h.png"), (128, 96));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// The ad-hoc path reports a clamp (`viewport_at`'s), and stays silent on a floor.
    ///
    /// The third case's flip does not bite: `>=` to `==` in `clamp_note` changes
    /// nothing, because `px` takes `ceil` of the same positive product (0.01× of
    /// 100×50 asks for 1×1 and gets 1×1). It pins only that a sub-pixel scale is silent.
    #[test]
    fn a_clamped_scale_is_reported_and_a_floored_one_is_not() {
        use mastik_core::kurbo::Rect;
        let view = Rect::new(0.0, 0.0, 100.0, 50.0);

        // Served exactly: nothing to say.
        let limit = mastik_export::png::MAX_RASTER_SIDE;
        assert_eq!(
            clamp_note(view, ExportScale::Times(2.0), (200, 100), limit),
            None
        );

        // Past the area cap (and the side cap); checked against what
        // `viewport_at` actually returned.
        let big = ExportScale::Times(2000.0);
        let vp = mastik_export::png::viewport_at(view, big.factor(100.0, 50.0));
        let note = clamp_note(view, big, vp.pixel_size, limit).expect("2000× is past the limit");
        assert!(
            note.contains(&format!(
                "past the {} px side",
                mastik_export::png::MAX_RASTER_SIDE
            )),
            "{note}"
        );
        // Named in the vocabulary that was typed, not the multiplier it became.
        assert!(note.starts_with("2000x "), "{note}");
        // The effective multiplier, derived from the area cap so a change to
        // `MAX_RASTER_PIXELS` moves it too.
        let area_scale = (mastik_export::png::MAX_RASTER_PIXELS as f64 / 5000.0).sqrt();
        assert!(
            (f64::from(vp.pixel_size.0) / 100.0 - area_scale).abs() < 0.02,
            "{note}"
        );
        assert!(
            note.contains(&format!("{:.3}×", f64::from(vp.pixel_size.0) / 100.0)),
            "{note}"
        );
        // Proportions kept, within a pixel per side rather than exactly: both sides
        // are `ceil`ed independently after the float multiplier, so `h * 2 == w`
        // would be wrong.
        assert!(
            vp.pixel_size.1 * 2 - vp.pixel_size.0 <= 2,
            "aspect drifted: {:?}",
            vp.pixel_size
        );

        // A pinned axis says so in its own words, which is why `clamp_note` takes the
        // spec and not the factor it resolved to.
        let wide = ExportScale::Width(200_000);
        let vp = mastik_export::png::viewport_at(view, wide.factor(100.0, 50.0));
        let note = clamp_note(view, wide, vp.pixel_size, limit).expect("200000w is past the limit");
        assert!(note.starts_with("200000w "), "{note}");

        // Floored, not clamped: every side is lifted to a whole pixel, and silent.
        let vp = mastik_export::png::viewport_at(view, 0.01);
        assert_eq!(vp.pixel_size, (1, 1));
        assert_eq!(
            clamp_note(view, ExportScale::Times(0.01), vp.pixel_size, limit),
            None
        );
    }

    /// `-o` naming the document is refused and leaves it as it was.
    ///
    /// flip: `run_export` without its same-file check → the document is a zip.
    #[test]
    fn export_refuses_to_write_over_its_document() {
        let dir = std::env::temp_dir().join(format!("mastik-export-self-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("doc.mastik");
        let saved = mastik_core::io::save(&mastik_core::Document::new(
            mastik_core::IdSource::new(7).mint(),
        ))
        .unwrap();
        std::fs::write(&src, &saved).unwrap();
        let src = src.to_string_lossy().into_owned();
        let err = run_export(&one_off(&src, ExportFormat::Vue, Some(&src))).unwrap_err();
        assert!(err.contains("refusing"), "{err}");
        assert_eq!(
            std::fs::read(&src).unwrap(),
            saved,
            "the document is untouched"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_reports_a_missing_file_instead_of_panicking() {
        let err =
            run_export(&one_off("does-not-exist.mastik", ExportFormat::Svg, None)).unwrap_err();
        assert!(err.contains("cannot read"), "{err}");
    }

    /// `--all` is its own command; a format or `--folders` without it is refused
    /// rather than ignored.
    #[test]
    fn export_all_is_a_command_of_its_own() {
        assert_eq!(
            export(&["a.mastik", "--all"]).unwrap(),
            Command::ExportAll {
                file: "a.mastik".into(),
                out: None,
                folders: false,
                scale_override: None,
                page: None,
            }
        );
        assert_eq!(
            export(&["a.mastik", "--all", "--folders", "-o", "assets"]).unwrap(),
            Command::ExportAll {
                file: "a.mastik".into(),
                out: Some("assets".into()),
                folders: true,
                scale_override: None,
                page: None,
            }
        );
        assert!(
            export(&["a.mastik", "--all", "--png"]).is_err(),
            "--all takes its formats from the document"
        );
        assert!(
            export(&["a.mastik", "--folders"]).is_err(),
            "--folders means nothing without --all"
        );
    }

    /// `--all` runs the document's own settings headlessly. Asserts the filenames
    /// (suffix rule, extension per format, de-collision), not just that files
    /// appeared; the last two thirds cover `--scale-override` on the same fixture.
    ///
    /// flip: dropping the dedupe in the plan → fails at the override's names,
    /// leaving `["Close (2).png", "Close.png", "Close.svg"]`.
    #[test]
    fn export_all_runs_the_documents_own_settings() {
        use mastik_core::kurbo::Size;
        use mastik_core::{
            Document, ExportFormat as Fmt, ExportScale, ExportSpec, IdSource, NodeKind, Operation,
            Transaction,
        };

        let mut ids = IdSource::new(0xA11);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let (frame, rect) = (ids.mint(), ids.mint());
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(64.0, 64.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Board".into()),
            },
            Operation::CreateNode {
                id: rect,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size: Size::new(24.0, 24.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Close".into()),
            },
            Operation::SetExports {
                id: rect,
                exports: mastik_core::item::keyed_by_position([
                    ExportSpec::new(Fmt::Png, ExportScale::Times(1.0)),
                    ExportSpec::new(Fmt::Png, ExportScale::Times(2.0)),
                    ExportSpec::new(Fmt::Svg, ExportScale::Times(1.0)),
                ]),
            },
        ]))
        .unwrap();

        // Process-unique: this one opens by deleting the directory.
        let dir = std::env::temp_dir().join(format!("mastik-export-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("doc.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let out = dir.join("assets");

        run_export_all(
            &src.to_string_lossy(),
            Some(&out.to_string_lossy()),
            false,
            None,
            None,
        )
        .expect("export --all succeeds");

        let mut names: Vec<String> = std::fs::read_dir(&out)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, ["Close.png", "Close.svg", "Close@2x.png"]);
        // The 2× really is twice as wide, which the filenames cannot say.
        let big = std::fs::read(out.join("Close@2x.png")).unwrap();
        assert_eq!(
            u32::from_be_bytes(big[16..20].try_into().unwrap()),
            48,
            "a 24pt layer at 2× is 48 pixels"
        );

        // `--scale-override 1x` collapses the set: the three specs become a PNG, a
        // PNG and an SVG, two of them the same file, so two files are written.
        let flat = dir.join("flat");
        run_export_all(
            &src.to_string_lossy(),
            Some(&flat.to_string_lossy()),
            false,
            Some(ExportScale::Times(1.0)),
            None,
        )
        .expect("export --all --scale-override succeeds");
        let mut names: Vec<String> = std::fs::read_dir(&flat)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["Close.png", "Close.svg"],
            "the override should have collapsed the 1× and 2× rows, not de-collided them"
        );
        let small = std::fs::read(flat.join("Close.png")).unwrap();
        assert_eq!(
            u32::from_be_bytes(small[16..20].try_into().unwrap()),
            24,
            "forced to 1×, a 24pt layer is 24 pixels"
        );

        // A pinned axis overrides just as well: across a set, "everything 96 wide"
        // has an answer.
        let wide = dir.join("wide");
        run_export_all(
            &src.to_string_lossy(),
            Some(&wide.to_string_lossy()),
            false,
            Some(ExportScale::Width(96)),
            None,
        )
        .expect("export --all --scale-override 96w succeeds");
        let big = std::fs::read(wide.join("Close@96w.png")).unwrap();
        assert_eq!(
            u32::from_be_bytes(big[16..20].try_into().unwrap()),
            96,
            "96w means 96 pixels wide whatever the layer's own size"
        );

        // A document with no export settings fails: a build step that writes
        // nothing must not exit 0.
        let bare = dir.join("bare.mastik");
        std::fs::write(&bare, mastik_core::io::save(&Document::new(root)).unwrap()).unwrap();
        let err = run_export_all(&bare.to_string_lossy(), None, false, None, None).unwrap_err();
        assert!(err.contains("no layer has export settings"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A document whose every export file is skipped fails too, and creates no
    /// output directory. The earlier gate counts layers; this counts files produced.
    ///
    /// The spec has to be raster: `plan::render`'s SVG branch always answers
    /// `Some`, so an SVG spec on the same empty group would pass under the defect.
    ///
    /// flip: removing the `written.is_empty()` branch → fails at `expect_err`.
    #[test]
    fn an_export_all_that_skips_every_file_fails_rather_than_exiting_zero() {
        use mastik_core::{
            Document, ExportFormat as Fmt, ExportScale, ExportSpec, IdSource, NodeKind, Operation,
            Transaction,
        };
        let mut ids = IdSource::new(0xE0);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let empty = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id: empty,
                parent: root,
                index: 0,
                // A group with no children has no extent, which is what makes
                // every raster spec on it render `None`.
                kind: NodeKind::Group,
                transform: None,
                name: Some("Empty".into()),
            },
            Operation::SetExports {
                id: empty,
                exports: mastik_core::item::keyed_by_position([ExportSpec::new(
                    Fmt::Png,
                    ExportScale::Times(1.0),
                )]),
            },
        ]))
        .unwrap();

        let dir =
            std::env::temp_dir().join(format!("mastik-export-skipped-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("doc.mastik");
        std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
        let out = dir.join("assets");

        let err = run_export_all(
            &src.to_string_lossy(),
            Some(&out.to_string_lossy()),
            false,
            None,
            None,
        )
        .expect_err("every file skipped is a failure");
        assert!(err.contains("every export was skipped"), "{err}");
        assert!(
            !out.exists(),
            "and nothing was created, which is the half stderr could not say"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--all` says how many files it replaced. The count is asserted on
    /// `write_planned`, since the run only prints it. The second `write_planned`
    /// shows a re-run legitimately replaces everything it wrote last time.
    ///
    /// flip: deleting `if path.exists() { replaced += 1 }` → fails at the first
    /// `write_planned` count, 0 against 1.
    #[test]
    fn export_all_says_how_many_files_it_replaced() {
        let out = std::path::Path::new("out");
        assert_eq!(export_all_report(1, 0, 0, out), "wrote 1 file to out");
        assert_eq!(
            export_all_report(4, 2, 0, out),
            "wrote 4 files to out (2 replaced)"
        );
        assert_eq!(
            export_all_report(4, 2, 1, out),
            "wrote 4 files to out (2 replaced) (1 skipped)",
            "both counts, and in the order they happened"
        );

        let dir = std::env::temp_dir().join(format!("mastik-replaced-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        // A hand-authored file where a planned export lands, and a second planned
        // file in a folder that does not exist yet.
        let decoy = dir.join("logo.svg");
        std::fs::write(&decoy, b"hand-authored").unwrap();
        let files = vec![
            (decoy.clone(), b"exported".to_vec()),
            (dir.join("icons").join("close.png"), b"png".to_vec()),
        ];

        assert_eq!(
            write_planned(&files).expect("writes"),
            1,
            "one of the two paths already held a file"
        );
        assert_eq!(
            std::fs::read(&decoy).unwrap(),
            b"exported",
            "and it really is gone — the count is the only warning there is"
        );
        assert!(
            dir.join("icons").is_dir(),
            "the `/` in a name is still a folder the writer creates"
        );

        assert_eq!(
            write_planned(&files).expect("writes again"),
            2,
            "a re-run replaces everything it wrote last time, which is ordinary"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `--all` reads the pictures beside a linked table for a per-row export,
    /// and counts a cell naming none once, though two settings' files read it.
    ///
    /// A file there but refused is reported as not read.
    ///
    /// flip: `export_all` not calling `with_row_pictures` → fails at "found
    /// beside the table"; summing each file's count → fails at "counted once";
    /// not asking `refused_count` → fails at "not read, not missing".
    #[test]
    fn export_all_reads_the_pictures_beside_a_linked_table() {
        use mastik_core::chart::{Column, DataLink, Table};
        use mastik_core::kurbo::Size;
        use mastik_core::list::DataSet;
        use mastik_core::{
            Document, ExportFormat as Fmt, ExportScale, ExportSpec, Fill, IdSource, NodeKind,
            Operation, PerRow, Transaction,
        };

        let dir = std::env::temp_dir().join(format!("mastik-all-pictures-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let png = app::rgba_to_png(&[0, 255, 0, 255], (1, 1)).unwrap();
        std::fs::write(dir.join("ada.png"), png).unwrap();

        let run = |cell: &str| {
            let mut ids = IdSource::new(0xA12);
            let root = ids.mint();
            let mut doc = Document::new(root);
            let (frame, photo, table) = (ids.mint(), ids.mint(), ids.mint_data_set());
            let mut t = Table::default();
            let column = t.next_column_id();
            t.columns.push(Column {
                id: column,
                name: "Photo".into(),
            });
            t.rows = vec![vec![cell.to_string()]];
            doc.apply(&Transaction(vec![
                Operation::CreateNode {
                    id: frame,
                    parent: root,
                    index: 0,
                    kind: NodeKind::Artboard {
                        size: Size::new(16.0, 16.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: Some("Card".into()),
                },
                Operation::CreateNode {
                    id: photo,
                    parent: frame,
                    index: 0,
                    kind: NodeKind::Rect {
                        size: Size::new(16.0, 16.0),
                        corner_radii: Default::default(),
                        corner_smoothing: 0.0,
                    },
                    transform: None,
                    name: Some("Photo".into()),
                },
                Operation::SetFills {
                    id: photo,
                    fills: mastik_core::item::keyed_by_position([Fill {
                        brush: mastik_core::image::image_brush(mastik_core::ImageId("seal".into()))
                            .into(),
                        visible: true,
                    }]),
                },
                Operation::SetDataSet {
                    id: table,
                    set: Some(Box::new(DataSet {
                        id: table,
                        name: "Speakers".into(),
                        table: t,
                        source: Some(DataLink {
                            path: dir.join("speakers.csv").to_string_lossy().into_owned(),
                            size: 0,
                            modified: 0,
                            header: None,
                        }),
                        pictures: Vec::new(),
                    })),
                },
                Operation::SetExports {
                    id: frame,
                    exports: mastik_core::item::keyed_by_position([1.0, 2.0].map(|scale| {
                        ExportSpec {
                            per_row: Some(PerRow::new(table)),
                            ..ExportSpec::new(Fmt::Png, ExportScale::Times(scale))
                        }
                    })),
                },
            ]))
            .unwrap();
            let src = dir.join("doc.mastik");
            std::fs::write(&src, mastik_core::io::save(&doc).unwrap()).unwrap();
            let out = dir.join("out");
            export_all(
                &src.to_string_lossy(),
                Some(&out.to_string_lossy()),
                false,
                None,
                None,
            )
            .expect("export --all succeeds")
        };
        let found = run("ada.png");
        assert!(
            !found.contains("not found"),
            "found beside the table: {found}"
        );
        let missing = run("nobody.png");
        assert!(
            missing.ends_with("(1 picture not found)"),
            "a cell naming no file is counted once, though two files read it: {missing}"
        );
        // There, but no picture the read takes.
        std::fs::write(dir.join("broken.png"), b"not a picture").unwrap();
        let refused = run("broken.png");
        assert!(
            refused.ends_with("(1 picture not read)") && !refused.contains("not found"),
            "a file there but refused is not read, not missing: {refused}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
