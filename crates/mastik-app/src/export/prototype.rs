//! The prototype's HTML export without its card: the browser player found on
//! disk, the file built from a document under its own export settings, the flows
//! that go in and the names the files take, and the pictures made smaller for
//! one export. The card, the CLI's `--prototype`, the phone server and the MCP's
//! `export_prototype` all build through here.

use mastik_core::prototype::{FlowRef, PlayExport};
use mastik_core::{Document, ImageEntry, ImageId, ImageSource, NodeId, Operation, Transaction};

/// A picture made smaller for this export only, and the size it is made.
pub(crate) type Downscale = (ImageId, (u32, u32));

/// Every flow of `doc`, with the words its row shows: the page, then the flow.
pub(crate) fn every_flow(doc: &Document) -> Vec<(FlowRef, String)> {
    let mut out = Vec::new();
    for (pi, p) in doc.pages().iter().enumerate() {
        for (fi, f) in p.flows.iter().enumerate() {
            let page = crate::private::page_named(doc.get(p.id).map_or("", |n| n.name()), pi);
            let flow = crate::private::flow(&f.name, fi);
            out.push((
                FlowRef {
                    page: p.id,
                    flow: f.id,
                },
                format!("{page} · {flow}"),
            ));
        }
    }
    out
}

/// The flows of `list` that `all` still holds: deleting a flow leaves the
/// export's list as it was. Empty, every flow, when it names none that does,
/// as `prototype::chosen_flows` reads it.
pub(crate) fn live_flows(list: &[FlowRef], all: &[FlowRef]) -> Vec<FlowRef> {
    list.iter().filter(|f| all.contains(f)).copied().collect()
}

/// `list` (empty is every one of `all`) with `flow` in (`on`) or out. Turning
/// one off writes out the rest, and the last one back on empties it again.
pub(crate) fn toggled(list: &[FlowRef], all: &[FlowRef], flow: FlowRef, on: bool) -> Vec<FlowRef> {
    let list = live_flows(list, all);
    let mut list = match list.is_empty() {
        true => all.to_vec(),
        false => list,
    };
    list.retain(|f| *f != flow);
    if on {
        list.push(flow);
        list.sort_by_key(|f| all.iter().position(|a| a == f));
    }
    match list.len() == all.len() {
        true => Vec::new(),
        false => list,
    }
}

/// `settings` with `flow` in (`on`) or out of the file. An empty list is every
/// flow, so turning one off writes out the rest, and the last one back on
/// empties the list again.
pub(crate) fn with_flow(
    settings: &PlayExport,
    all: &[FlowRef],
    flow: FlowRef,
    on: bool,
) -> PlayExport {
    let mut out = settings.clone();
    out.flows = toggled(&settings.flows, all, flow, on);
    if out
        .opens
        .is_some_and(|o| !out.flows.is_empty() && !out.flows.contains(&o))
    {
        out.opens = None;
    }
    out
}

/// The folders to look for a browser player in, in order: `dirs` as they are, or,
/// for a document that runs a script, each preceded by its `-scripts` sibling,
/// the player that carries Luau. Only such a file pays for it, and without that
/// player the plain one plays, skipping *Run script* with a notice.
pub(crate) fn player_folders(
    dirs: Vec<std::path::PathBuf>,
    scripts: bool,
) -> Vec<std::path::PathBuf> {
    if !scripts {
        return dirs;
    }
    dirs.into_iter()
        .flat_map(|dir| {
            let mut name = dir.file_name().unwrap_or_default().to_os_string();
            name.push("-scripts");
            [dir.with_file_name(name), dir]
        })
        .collect()
}

/// The browser player `crates/mastik-web/build.sh` writes: from the folder
/// `MASTIK_PLAYER_DIR` names, else `player` beside the executable (Windows, the
/// Linux archive and AppImage) or one folder up (`target/player` for a `cargo
/// run` build), else where a package puts data: `../share/mastik/player` from
/// `/usr/bin`, `../Resources/player` from a macOS bundle's `Contents/MacOS`.
///
/// When `doc` runs a script, each folder's `-scripts` sibling is tried first: the
/// player that carries Luau, which only such a file pays for. Without it the
/// plain player plays, skipping *Run script* with a notice.
pub(crate) fn player_build(doc: &mastik_core::Document) -> Result<(Vec<u8>, String), String> {
    const WASM: &str = "mastik_web_bg.wasm";
    const GLUE: &str = "mastik_web.js";
    let scripts = !crate::modes::player::scripts_played(doc).is_empty();
    let mut dirs: Vec<std::path::PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("MASTIK_PLAYER_DIR") {
        dirs.push(dir.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        for dir in exe.ancestors().skip(1).take(2) {
            dirs.push(dir.join("player"));
        }
        if let Some(up) = exe.parent().and_then(|d| d.parent()) {
            dirs.push(up.join("share").join("mastik").join("player"));
            dirs.push(up.join("Resources").join("player"));
        }
    }
    let dirs = player_folders(dirs, scripts);
    for dir in &dirs {
        if let (Ok(wasm), Ok(glue)) = (
            std::fs::read(dir.join(WASM)),
            std::fs::read_to_string(dir.join(GLUE)),
        ) {
            return Ok((wasm, glue));
        }
    }
    Err(format!(
        "no browser player found (looked for {WASM} in {}); build it with \
         crates/mastik-web/build.sh, or name its folder in MASTIK_PLAYER_DIR",
        dirs.iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Replace each picture `list` names in `doc` by one resized to its size, as
/// *Reduce picture…* would: a JPEG at a keeping quality, or a PNG when the
/// picture has see-through pixels. A picture that does not decode is left.
pub(crate) fn downscale(doc: &mut Document, list: &[Downscale]) {
    use crate::pictures::{Out, decode_rgba, encode, has_alpha};
    for (id, (w, h)) in list {
        let Some(entry) = doc.image(id).cloned() else {
            continue;
        };
        // A moving picture's frames can't be rewritten: a re-encode keeps one.
        if crate::pictures::moves(&entry) {
            continue;
        }
        let Some(px) = decode_rgba(&entry) else {
            continue;
        };
        let small = image::imageops::resize(&px, *w, *h, image::imageops::FilterType::Lanczos3);
        let out = match has_alpha(&small) {
            true => Out::Png,
            false => Out::Jpeg(DOWNSCALE_JPEG),
        };
        let Some(e) = encode(&small, out) else {
            continue;
        };
        let new = crate::app::content_hash(&e.bytes);
        let mut ops = Vec::new();
        if !doc.has_image(&new) {
            ops.push(Operation::AddImage {
                id: new.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(e.bytes.into()),
                    format: e.format,
                    width: e.width,
                    height: e.height,
                },
            });
        }
        let scale = f64::from(entry.width) / f64::from(e.width.max(1));
        // A table's picture column follows too: its rows draw when a list
        // refills in play.
        ops.extend(mastik_core::edit::repoint_image(doc, id, &new, scale));
        if doc.apply(&Transaction(ops)).is_err() {
            continue;
        }
        // Gone only once nothing names it: a cell may name it by its id.
        if mastik_core::io::unused_images(doc).contains(id) {
            let _ = doc.apply(&Transaction(vec![Operation::RemoveImage {
                id: id.clone(),
            }]));
        }
    }
}

/// The quality a picture downscaled for the export is encoded at.
const DOWNSCALE_JPEG: u8 = 85;

/// Where a document's browser player is found: [`player_build`], or a test's
/// stand-in, since no test builds one.
pub(crate) type PlayerLookup = fn(&Document) -> Result<(Vec<u8>, String), String>;

/// The HTML file of `doc` under its own export settings: the player `lookup`
/// finds, packed with the document by `prototype::Parts`. What the card writes
/// and `export_prototype` answers. `fonts` (`Resolved::text_fonts`) are
/// registered first: a worker's engine holds only Inter, and the file carries
/// the faces the text is laid out in here.
pub(crate) fn html(
    doc: &Document,
    fonts: &[mastik_core::peniko::FontData],
    lookup: PlayerLookup,
) -> Result<String, String> {
    mastik_core::text::register_font_data(fonts);
    let (wasm, glue) = lookup(doc)?;
    let player = mastik_export::prototype::Player {
        wasm: &wasm,
        glue: &glue,
    };
    mastik_export::prototype::Parts::of(doc, player)
        .map(|p| p.html())
        .map_err(|e| e.to_string())
}

/// The name the export's files start with: the document's file name, or
/// *Prototype* for one never saved.
pub(crate) fn stem_of(path: Option<&std::path::Path>) -> String {
    path.and_then(|p| p.file_stem())
        .map_or_else(|| "Prototype".into(), |s| s.to_string_lossy().into_owned())
}

/// The HTML file's name under `settings`: `stem — flow.html` after the flow it
/// opens on, or `stem.html` when no flow goes in.
pub(crate) fn html_name(doc: &Document, settings: &PlayExport, stem: &str) -> String {
    let every = every_flow(doc);
    let refs: Vec<FlowRef> = every.iter().map(|(r, _)| *r).collect();
    let chosen = live_flows(&settings.flows, &refs);
    let flow = every
        .into_iter()
        .filter(|(r, _)| chosen.is_empty() || chosen.contains(r))
        .find(|(r, _)| settings.opens.is_none_or(|o| o == *r))
        .and_then(|(r, _)| {
            let page = doc.page(r.page)?;
            let at = page.flows.iter().position(|f| f.id == r.flow)?;
            Some(crate::private::flow(&page.flows[at].name, at).into_owned())
        })
        .unwrap_or_default();
    match flow.is_empty() {
        true => format!("{stem}.html"),
        false => format!("{stem} — {}.html", file_safe(&flow)),
    }
}

/// Each flow that goes in under `settings`, as *Page · Flow*: what the HTML's
/// name, which names the opening flow alone, does not say.
pub(crate) fn flows_in(doc: &Document, settings: &PlayExport) -> Vec<String> {
    let every = every_flow(doc);
    let refs: Vec<FlowRef> = every.iter().map(|(r, _)| *r).collect();
    let chosen = live_flows(&settings.flows, &refs);
    every
        .into_iter()
        .filter(|(r, _)| chosen.is_empty() || chosen.contains(r))
        .map(|(_, label)| label)
        .collect()
}

/// The flow map's file name.
pub(crate) fn flow_map_name(stem: &str) -> String {
    format!("{stem} — Flow map.pdf")
}

/// The first layer that shows `id` in `doc`, by its name.
pub(crate) fn layer_showing(doc: &Document, id: &ImageId) -> Option<NodeId> {
    doc.node_ids().find(|n| {
        doc.get(*n).is_some_and(|node| {
            let paint = node.paint();
            (paint.fills.iter().map(|f| &f.brush))
                .chain(paint.strokes.iter().map(|s| &s.brush))
                .any(|b| matches!(b.literal(), Some(mastik_core::Brush::Image(i)) if i.image.id == *id))
        })
    })
}

/// `name` with the file name's forbidden characters taken out.
pub(crate) fn file_safe(name: &str) -> String {
    name.chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A document that runs a script looks for the scripts player before each
    /// plain one; any other looks only for the plain ones.
    /// flip: `player_folders` ignoring `scripts` → fails at "scripts first".
    #[test]
    fn a_scripted_export_looks_for_the_scripts_player_first() {
        let dirs = || {
            vec![
                std::path::PathBuf::from("target/player"),
                std::path::PathBuf::from("share/mastik/player"),
            ]
        };
        assert_eq!(player_folders(dirs(), false), dirs(), "plain only");
        let both: Vec<String> = player_folders(dirs(), true)
            .iter()
            .map(|d| d.to_string_lossy().replace('\\', "/"))
            .collect();
        assert_eq!(
            both,
            [
                "target/player-scripts",
                "target/player",
                "share/mastik/player-scripts",
                "share/mastik/player",
            ],
            "scripts first"
        );
    }

    fn flow(n: u64) -> FlowRef {
        let mut ids = mastik_core::IdSource::new(7);
        let page = ids.mint();
        let item = (0..n).map(|_| ids.mint_item()).last().expect("n ≥ 1");
        FlowRef { page, flow: item }
    }

    /// Every flow is the empty list; one off writes out the rest, and the last
    /// back on empties it again. The flow the file opens on goes with its flow.
    /// flip: `with_flow` keeping the full list when all are on → fails at "all on is empty".
    #[test]
    fn the_flow_list_keeps_every_flow_as_empty() {
        let all = [flow(1), flow(2), flow(3)];
        let s = PlayExport {
            opens: Some(all[1]),
            ..PlayExport::default()
        };
        let off = with_flow(&s, &all, all[1], false);
        assert_eq!(off.flows, vec![all[0], all[2]]);
        assert_eq!(off.opens, None, "the opening flow went out with it");
        let on = with_flow(&off, &all, all[1], true);
        assert!(on.flows.is_empty(), "all on is empty");
    }

    /// A deleted flow left in the list counts for nothing: a list naming only
    /// gone flows is every flow, so unticking one writes out the rest, and a
    /// list of one live flow beside a gone one holds that flow alone.
    /// flip: `toggled` reading `list` without `live_flows` → fails at "the rest".
    #[test]
    fn a_gone_flow_in_the_list_counts_for_nothing() {
        let all = [flow(1), flow(2)];
        let gone = flow(3);
        let s = PlayExport {
            flows: vec![gone],
            ..PlayExport::default()
        };
        let off = with_flow(&s, &all, all[0], false);
        assert_eq!(off.flows, vec![all[1]], "the rest");
        assert_eq!(live_flows(&[all[0], gone], &all), [all[0]], "one left");
    }

    /// A picture downscaled for the export is replaced in the copy by one of the
    /// size asked, and the layer showing it, and the table naming it, name the
    /// new one.
    /// flip: `downscale` not repointing the layers → fails at "the original is shown by nothing";
    /// not repointing the tables → fails at "the original goes" (kept, as still named).
    #[test]
    fn a_downscaled_picture_replaces_the_original_in_the_copy() {
        let mut ids = mastik_core::IdSource::new(0x31);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let px = image::RgbaImage::from_pixel(400, 200, image::Rgba([200, 40, 40, 255]));
        let mut bytes = Vec::new();
        px.write_with_encoder(image::codecs::png::PngEncoder::new(&mut bytes))
            .expect("png");
        let old = crate::app::content_hash(&bytes);
        let rect = ids.mint();
        let table = ids.mint_data_set();
        doc.apply(&Transaction(vec![
            Operation::AddImage {
                id: old.clone(),
                entry: ImageEntry {
                    source: ImageSource::Embedded(bytes.into()),
                    format: mastik_core::ImageFormat::Png,
                    width: 400,
                    height: 200,
                },
            },
            Operation::CreateNode {
                id: rect,
                parent: page,
                index: 0,
                kind: mastik_core::NodeKind::Rect {
                    size: mastik_core::kurbo::Size::new(40.0, 20.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Hero".into()),
            },
            Operation::SetFills {
                id: rect,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(old.clone()).into(),
                    visible: true,
                }]),
            },
            Operation::SetDataSet {
                id: table,
                set: Some(Box::new(mastik_core::list::DataSet {
                    id: table,
                    name: "People".into(),
                    table: mastik_core::chart::Table {
                        columns: vec![mastik_core::chart::Column {
                            id: mastik_core::chart::ColumnId(0),
                            name: "Photo".into(),
                        }],
                        rows: vec![vec!["a.png".into()]],
                    },
                    source: None,
                    pictures: vec![("a.png".into(), old.clone())],
                })),
            },
        ]))
        .expect("fixture");
        downscale(&mut doc, &[(old.clone(), (80, 40))]);
        let shown = layer_showing(&doc, &old);
        assert_eq!(shown, None, "the original is shown by nothing");
        assert!(!doc.has_image(&old), "the original goes");
        let set = doc.data_set(table).expect("the table");
        let row = set.picture(&doc, "a.png").expect("the row's picture");
        assert!(doc.has_image(&row), "the table's row draws a picture held");
        let new = doc
            .images()
            .map(|(id, _)| id.clone())
            .find(|id| *id != old)
            .expect("a new picture");
        assert_eq!(doc.image(&new).map(|e| e.width), Some(80));
        assert_eq!(
            layer_showing(&doc, &new),
            Some(rect),
            "the layer shows the new picture"
        );
    }
}
