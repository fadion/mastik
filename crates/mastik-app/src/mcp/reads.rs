//! The reads that list what a document defines and render what it exports:
//! `get_outline`, `run_exports`, `export_code`, `export_prototype`,
//! `export_flow_map`, `list_components`, `list_variables` and `list_styles`
//! (§8.4). Files come back with their names and are never written.

use super::Answer;
use crate::session::EditorSession;
use mastik_core::{Document, NodeId};
use mastik_mcp::wire::Content;
use serde_json::{Value, json};

/// A file's media type, from its name.
fn mime(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or_default() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "pdf" => "application/pdf",
        "ico" => "image/x-icon",
        "icns" => "image/icns",
        "html" => "text/html",
        "css" => "text/css",
        "js" | "jsx" | "mjs" => "application/javascript",
        "vue" | "txt" | "md" => "text/plain",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

/// The most pixels one raster file of `run_exports` may have: each is drawn on
/// the person's UI thread, where a failed allocation aborts the window. 8192²,
/// 256 MB as RGBA, still takes a 2× export of a long landing page.
const EXPORT_PIXELS: u64 = 8192 * 8192;

/// The most bytes `run_exports` answers across its files. Every file crosses
/// the pipe as base64 inside one JSON line, held whole on both ends.
const FILES_BUDGET: usize = 16 * 1024 * 1024;

/// Render the export settings on `ids`, or on every layer that has some,
/// through the plan *Export all* and `mastik export --all` use.
///
/// A raster past [`EXPORT_PIXELS`] is refused before anything is drawn, and
/// the answer stops once its files pass [`FILES_BUDGET`]. `rows` keeps a
/// *One file per row* setting to those rows; a run of rows past the budget is
/// refused naming how many fit, and one past the table's end naming its rows.
pub(super) fn run_exports(
    s: &EditorSession,
    ids: Option<Vec<NodeId>>,
    rows: Option<std::ops::Range<usize>>,
) -> Result<Answer, String> {
    let subjects = match ids {
        Some(ids) => mastik_core::build::all_in_document_order(&s.doc, &ids),
        None => mastik_core::build::exportable_layers(&s.doc, s.doc.gathered_pages()),
    };
    let opts = mastik_export::PlanOptions {
        folders_from_names: false,
        scale_override: None,
        unset: None,
        rows_unfilled: false,
    };
    let mut plan = mastik_export::plan(&s.doc, &s.resolved, &subjects, opts);
    if let Some(rows) = &rows {
        let longest = plan.iter().filter_map(|f| f.row).max().map(|r| r + 1);
        plan.retain(|f| f.row.is_none_or(|r| rows.contains(&r)));
        if let Some(n) = longest
            && !plan.iter().any(|f| f.row.is_some())
        {
            let has = crate::ui::count_as(n, "row", "rows");
            return Err(match rows.start >= n {
                true => format!(
                    "The longest table has {has}, so `rows` from {} is past its end",
                    rows.start + 1
                ),
                false => format!("`rows` asks for no row; the longest table has {has}"),
            });
        }
    }
    if plan.is_empty() {
        return Err("No layer has export settings: add them with `set_exports`.".into());
    }
    if let Some(file) = plan.iter().find(|f| {
        f.pixels
            .is_some_and(|(w, h)| u64::from(w) * u64::from(h) > EXPORT_PIXELS)
    }) {
        let (w, h) = file.pixels.unwrap_or_default();
        return Err(format!(
            "`{}` of layer `{}` would be {w}×{h} pixels, past the 8192² one file may \
             have: lower that row's scale with `set_exports`, or look with `export_png`",
            file.path,
            file.node.to_wire(),
        ));
    }
    // A row's pictures beside a linked table, read as the export worker reads them.
    let pictured;
    let doc = match plan.iter().any(crate::export::run::draws_rows) {
        true => {
            pictured = crate::export::run::with_row_pictures(s.doc.clone(), &plan);
            &pictured
        }
        false => &s.doc,
    };
    let mut listed = Vec::new();
    let mut files = Vec::new();
    let mut total = 0;
    // Each row's bytes drawn so far and how many files they are, and the bytes
    // of the files that are no row's, for the refusal's advice.
    let mut drawn: Vec<RowDrawn> = Vec::new();
    let mut plain = 0;
    for file in &plan {
        let entry = match mastik_export::plan::render(doc, &s.resolved, file) {
            Some(bytes) => {
                total += bytes.len();
                match file.row {
                    Some(row) => match drawn.iter_mut().find(|d| d.row == row) {
                        Some(d) => {
                            d.bytes += bytes.len();
                            d.files += 1;
                        }
                        None => drawn.push(RowDrawn {
                            row,
                            bytes: bytes.len(),
                            files: 1,
                        }),
                    },
                    None => plain += bytes.len(),
                }
                if total > FILES_BUDGET {
                    let mb = FILES_BUDGET / (1024 * 1024);
                    let files_of = |r| plan.iter().filter(|f| f.row == Some(r)).count();
                    let fit = rows_that_fit(&drawn, files_of, FILES_BUDGET.saturating_sub(plain));
                    let from = rows.as_ref().map_or(1, |r| r.start + 1);
                    return Err(match file.row {
                        Some(_) if fit > 0 => format!(
                            "{} files pass {mb} MB, past what one answer carries: ask for \
                             `rows: {{\"from\": {from}, \"count\": {fit}}}`, then the rest",
                            plan.len()
                        ),
                        Some(_) => format!(
                            "One row's files pass {mb} MB, past what one answer carries: \
                             lower the setting's scale with `set_exports`"
                        ),
                        None => format!(
                            "The files come to more than {mb} MB, past what one answer \
                             carries: export fewer layers with `ids`, or look with `export_png`"
                        ),
                    });
                }
                let mut entry = json!({ "path": file.path, "layer": file.node.to_wire(), "bytes": bytes.len() });
                if let Some(r) = file.row {
                    entry["row"] = json!(r + 1);
                }
                // What an animated SVG holds at the design, which its bytes never say.
                if file.spec.format == mastik_core::ExportFormat::Svg
                    && file.spec.motion == mastik_core::SvgMotion::Animated
                {
                    let held =
                        mastik_export::svg::svg_spec(doc, &s.resolved, file.node, &file.spec).held;
                    if !held.is_empty() {
                        entry["held"] = json!(held);
                    }
                }
                files.push(Content::File {
                    name: file.path.clone(),
                    mime: mime(&file.path),
                    bytes,
                });
                entry
            }
            None => json!({ "path": file.path, "layer": file.node.to_wire(), "failed": true }),
        };
        listed.push(entry);
    }
    Ok(Answer::Files(json!({ "files": listed }), files))
}

/// One table row's files drawn so far by `run_exports`.
struct RowDrawn {
    row: usize,
    bytes: usize,
    files: usize,
}

/// How many rows, from the first drawn, an answer of `room` bytes carries:
/// each row's bytes so far scaled to all `files_of(row)` of its files, since
/// a second setting's files for a row are drawn only after the first
/// setting's for every row.
fn rows_that_fit(drawn: &[RowDrawn], files_of: impl Fn(usize) -> usize, room: usize) -> usize {
    let mut order: Vec<&RowDrawn> = drawn.iter().collect();
    order.sort_by_key(|d| d.row);
    let mut left = room;
    let mut fit = 0;
    for d in order {
        let whole = d.bytes * files_of(d.row).max(d.files) / d.files.max(1);
        if whole > left {
            break;
        }
        left -= whole;
        fit += 1;
    }
    fit
}

/// Layers as code, with the three lists of what it could not say exactly.
pub(super) fn export_code(
    s: &EditorSession,
    args: &Value,
    ids: Option<Vec<NodeId>>,
) -> Result<Answer, String> {
    use mastik_export::code::Target;
    let target = match args.get("target").and_then(Value::as_str) {
        Some("html") => Target::Html,
        Some("react") => Target::React,
        Some("vue") => Target::Vue,
        _ => return Err("`target` is one of html, react, vue".into()),
    };
    let origins = match ids {
        Some(ids) => ids,
        None if !s.selection.ids().is_empty() => s.selection.ids().to_vec(),
        None => s
            .doc
            .get(s.page)
            .map(|p| p.children().to_vec())
            .unwrap_or_default(),
    };
    if let Some(missing) = origins.iter().find(|id| s.doc.get(**id).is_none()) {
        return Err(format!("no layer `{}`", missing.to_wire()));
    }
    let origins = mastik_core::build::in_document_order(&s.doc, &origins);
    let export = target.export(&s.doc, &s.resolved, &origins);
    let report = json!({
        "files": export.files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(),
        "approximated": export.approximated,
        "positioned": export.positioned,
        "inlined": export.inlined,
    });
    let files = export
        .files
        .into_iter()
        .map(|f| Content::File {
            mime: mime(&f.path),
            name: f.path,
            bytes: f.bytes,
        })
        .collect();
    Ok(Answer::Files(report, files))
}

/// Where `export_prototype` finds the browser player: `player_build`, or in
/// tests a stand-in, since no test builds the player.
#[cfg(not(test))]
const PLAYER: crate::export::prototype::PlayerLookup = crate::export::prototype::player_build;
#[cfg(test)]
const PLAYER: crate::export::prototype::PlayerLookup =
    |_| Ok((b"\0asm\x01\0\0\0".to_vec(), "/* glue */".into()));

/// One file as `export_prototype` and `export_flow_map` answer it: refused past
/// [`FILES_BUDGET`], else named in the report's `files` and embedded.
fn one_file(mut report: Value, name: String, bytes: Vec<u8>) -> Result<Answer, String> {
    if bytes.len() > FILES_BUDGET {
        return Err(format!(
            "`{name}` is {} MB, past the {} MB one answer carries: export it from the \
             export card instead",
            bytes.len() / (1024 * 1024),
            FILES_BUDGET / (1024 * 1024)
        ));
    }
    report["files"] = json!([{ "path": name, "bytes": bytes.len() }]);
    let file = Content::File {
        mime: mime(&name),
        name,
        bytes,
    };
    Ok(Answer::Files(report, vec![file]))
}

/// The file-packing work of an export, started on the owning thread and run on
/// a worker.
pub(super) type ExportWork = Box<dyn FnOnce() -> Result<Answer, String> + Send>;

/// `export_prototype` or `export_flow_map` checked against `s` now, and its
/// file left to pack on a copy of the document: the work a worker runs, as the
/// export card's does. `None` for any other tool.
pub(super) fn export_work(tool: &str, s: &EditorSession) -> Option<Result<ExportWork, String>> {
    let stem = crate::export::prototype::stem_of(s.path.as_deref());
    match tool {
        "export_prototype" => Some(prototype_held(s).map(|()| {
            let fonts = mastik_export::prototype::faces_played(&s.doc, &s.resolved);
            let doc = s.doc.clone();
            Box::new(move || {
                let html = crate::export::prototype::html(&doc, &fonts, PLAYER)?;
                let settings = doc.play_export();
                let name = crate::export::prototype::html_name(&doc, settings, &stem);
                let flows = crate::export::prototype::flows_in(&doc, settings);
                // Every switch in force, those at their default too, which the
                // saved form leaves out.
                let mut echo = serde_json::to_value(settings).unwrap_or(Value::Null);
                echo["device_frame"] = json!(settings.device_frame);
                echo["player_bar"] = json!(settings.player_bar);
                echo["hotspot_hints"] = json!(settings.hotspot_hints);
                let settings = echo;
                let report = json!({ "settings": settings, "flows": flows });
                one_file(report, name, html.into_bytes())
            }) as ExportWork
        })),
        "export_flow_map" => {
            if mastik_export::flow_map::plans(&s.doc).is_empty() {
                return Some(Err(NO_FLOW_TO_MAP.into()));
            }
            let (doc, resolved) = (s.doc.clone(), s.resolved.clone());
            Some(Ok(Box::new(move || {
                let export = mastik_export::flow_map::flow_map(&doc, &resolved)
                    .ok_or("The flow map could not be made")?;
                let name = crate::export::prototype::flow_map_name(&stem);
                one_file(
                    json!({ "approximated": export.approximated }),
                    name,
                    export.pdf,
                )
            })))
        }
        _ => None,
    }
}

const NO_FLOW_TO_MAP: &str = "No page has a flow to map: add one with `set_flows`";

/// Each interaction holding the export, by its layer and in words, as the card
/// names it.
fn holds_said(doc: &Document) -> Vec<String> {
    use mastik_export::prototype::HoldWhy;
    mastik_export::prototype::holds(doc)
        .iter()
        .map(|h| match &h.why {
            HoldWhy::Missing => format!(
                "`{}` acts on a layer or table that is gone",
                h.layer.to_wire()
            ),
            HoldWhy::Expression(e) => {
                format!("`{}`'s expression doesn't read: {e}", h.layer.to_wire())
            }
        })
        .collect()
}

/// `get_motion`: `mastik_core::motion::read::read` on the timeline `id` is on,
/// else every one, sampled at `at` (a list of ms, or one).
pub(super) fn motion(
    doc: &Document,
    res: &mastik_core::Resolved,
    args: &Value,
) -> Result<Value, String> {
    let only = super::node(args, "id")?;
    let ms = |v: &Value| {
        v.as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or_else(|| format!("`at`: {v} is not a time in whole ms"))
    };
    let at = match args.get("at") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(list)) => list.iter().map(ms).collect::<Result<_, _>>()?,
        Some(one) => vec![ms(one)?],
    };
    mastik_core::motion::read::read(doc, res, only, &at)
}

/// `get_prototype`: every flow with its starting modes and values and the
/// frames it reaches, starting frame first; each of those frames once, with its
/// interactions and inputs in the flow map's words, a list's row read once for
/// all its copies; the sets whose hover and pressed states play live; and what
/// holds the export.
pub(super) fn prototype(doc: &Document) -> Value {
    use mastik_export::flow_map;
    let name = |id: NodeId| doc.get(id).map(|n| n.name().to_owned()).unwrap_or_default();
    let named = |id: NodeId| json!({ "id": id.to_wire(), "name": name(id) });
    let mut reached: Vec<NodeId> = Vec::new();
    let mut flows = Vec::new();
    for page in doc.pages() {
        for flow in &page.flows {
            let frames = flow_map::reached(doc, flow.value.start);
            for f in &frames {
                if !reached.contains(f) {
                    reached.push(*f);
                }
            }
            // The id is what `set_play_export` and `set_flows` name a flow by.
            let mut out = json!({
                "id": flow.id.0.to_wire(),
                "page": page.id.to_wire(),
                "name": flow.value.name,
                "frames": frames.iter().map(|f| named(*f)).collect::<Vec<_>>(),
            });
            let modes: Vec<String> = flow
                .value
                .modes
                .iter()
                .filter_map(|m| flow_map::mode_names(doc, *m))
                .map(|(c, m)| format!("{c}: {m}"))
                .collect();
            if !modes.is_empty() {
                out["modes"] = json!(modes);
            }
            if !flow.value.values.is_empty() {
                let values: serde_json::Map<String, Value> = flow
                    .value
                    .values
                    .iter()
                    .map(|(v, cell)| (var_name(doc, *v), cell_json(doc, cell)))
                    .collect();
                out["values"] = Value::Object(values);
            }
            flows.push(out);
        }
    }
    let mut live: Vec<NodeId> = Vec::new();
    let mut live_states = Vec::new();
    let frames: Vec<Value> = reached
        .iter()
        .map(|&frame| {
            let mut interactions = Vec::new();
            for layer in mastik_core::build::subtree_nodes(doc, &[frame]) {
                if mastik_core::list::copy_owner(doc, layer).is_some() {
                    continue;
                }
                let Some(n) = doc.get(layer) else { continue };
                let row = row_template_of(doc, layer);
                // The player opens the row a reaction fires in before its
                // actions run, so a detail screen's *Opened row* lists show it.
                let opens = row
                    .and_then(|l| doc.get(l)?.list().map(|l| l.data))
                    .and_then(|d| doc.data_set(d))
                    .map(|d| format!("its row of {}", d.name));
                let mut push = |does: String, reaction: bool| {
                    let mut e = json!({
                        "layer": layer.to_wire(),
                        "layer_name": name(layer),
                        "does": does,
                    });
                    if let Some(list) = row {
                        e["on_each_row_of"] = named(list);
                    }
                    if let Some(opens) = opens.as_ref().filter(|_| reaction) {
                        e["opens"] = json!(opens);
                    }
                    interactions.push(e);
                };
                for r in n.reactions() {
                    push(flow_map::describe(doc, layer, &r.value), true);
                }
                if let Some(input) = &n.play().input {
                    push(input_words(doc, input), false);
                }
                if let Some(words) = play_words(doc, n.play()) {
                    push(words, false);
                }
                let set = n
                    .link()
                    .filter(|_| mastik_core::component::instance_root(doc, layer) == Some(layer))
                    .and_then(|m| mastik_core::variant::set_of(doc, m));
                if let Some(set) = set.filter(|s| !live.contains(s)) {
                    let states = mastik_core::prototype::live_states(doc, layer);
                    if !states.is_empty() {
                        live.push(set);
                        let mut e = named(set);
                        for (state, value) in states {
                            e[state.to_lowercase()] = json!(value);
                        }
                        live_states.push(e);
                    }
                }
            }
            let mut out = named(frame);
            out["interactions"] = json!(interactions);
            out
        })
        .collect();
    json!({
        "flows": flows,
        "frames": frames,
        "live_states": live_states,
        "holds": holds_said(doc),
    })
}

/// The list whose template holds `id`, `id` itself or a layer above it, so its
/// interactions play on each of the list's rows.
fn row_template_of(doc: &Document, id: NodeId) -> Option<NodeId> {
    doc.self_and_ancestors(id)
        .filter_map(|a| doc.get(a))
        .find_map(|n| match mastik_core::list::row_of(doc, n.id()) {
            Some((list, 0)) => Some(list),
            _ => None,
        })
}

/// A variable by its name, or its id where it is gone.
fn var_name(doc: &Document, v: mastik_core::VarId) -> String {
    doc.variables()
        .get(v)
        .map_or_else(|| v.0.to_wire(), |x| x.name.clone())
}

/// A flow's starting value as `set_flows` takes one: bare, a colour as
/// `#rrggbbaa`, an alias as the variable it names.
fn cell_json(doc: &Document, cell: &mastik_core::variable::Cell) -> Value {
    use mastik_core::variable::Cell;
    match cell {
        Cell::Color(c) => hex(*c),
        Cell::Number(n) => json!(n),
        Cell::Boolean(b) => json!(b),
        Cell::String(s) => json!(s),
        Cell::Alias(v) => json!({ "Alias": var_name(doc, *v) }),
        Cell::Not(v) => json!({ "Not": var_name(doc, *v) }),
    }
}

/// A layer bound as an input, in words: what playing it writes.
fn input_words(doc: &Document, input: &mastik_core::prototype::Input) -> String {
    let var = format!("“{}”", var_name(doc, input.var));
    match &input.property {
        Some(p) => format!("Input: a click toggles {var}, which its “{p}” shows"),
        None => format!("Input: typing sets {var}"),
    }
}

/// A layer's play settings in words, `None` when it has none: how it scrolls and
/// snaps, where it is pinned, how it follows a drag and what it changes as its
/// scroller moves. Its input is said by [`input_words`].
fn play_words(doc: &Document, play: &mastik_core::prototype::LayerPlay) -> Option<String> {
    use mastik_core::prototype::{FollowRange, Pin, Release, ScrollAxis, Snap};
    // A variant's name as words: `MoveX` reads "move x".
    let word = |x: &dyn std::fmt::Debug| {
        let mut out = String::new();
        for (i, c) in format!("{x:?}").chars().enumerate() {
            if i > 0 && c.is_uppercase() {
                out.push(' ');
            }
            out.extend(c.to_lowercase());
        }
        out
    };
    let axis = |a: ScrollAxis| match a {
        ScrollAxis::Both => "both ways".to_owned(),
        a => format!("{}ly", word(&a)),
    };
    let mut said = Vec::new();
    if play.scroll != ScrollAxis::None {
        let mut s = format!("scrolls {}", axis(play.scroll));
        if play.snap != Snap::None {
            s += &format!(
                ", snapping to its {} at the {}",
                word(&play.snap),
                word(&play.snap_align)
            );
        }
        said.push(s);
    }
    match play.pin {
        Pin::Fixed => said.push("stays fixed as its frame scrolls".into()),
        Pin::Sticky => said.push("sticks as its frame scrolls".into()),
        Pin::Scrolls => {}
    }
    if let Some(f) = &play.follow {
        let mut s = format!("follows a drag {}", axis(f.axis));
        if f.range == FollowRange::Parent {
            s += " within its parent";
        }
        let points: Vec<&str> = f.points.iter().map(|p| p.value.name.as_str()).collect();
        s += &match f.release {
            Release::Stays => ", staying where it is let go".to_owned(),
            Release::Returns => ", going back when let go".to_owned(),
            Release::Snaps => format!(", snapping to {} when let go", points.join(", ")),
        };
        said.push(s);
    }
    if let Some(e) = &play.scroll_effect {
        let props: Vec<String> = e
            .props
            .iter()
            .map(|p| format!("{} {} to {}", word(&p.prop), p.start, p.end))
            .collect();
        let scroller = match e.frame {
            Some(f) => format!(
                "“{}”",
                doc.get(f).map(|n| n.name().to_owned()).unwrap_or_default()
            ),
            None => "its scroller".to_owned(),
        };
        said.push(format!(
            "as {scroller} scrolls from {} to {} px: {}",
            e.from,
            e.to,
            props.join(", ")
        ));
    }
    (!said.is_empty()).then(|| format!("Plays: {}", said.join("; ")))
}

/// Why `export_prototype` cannot run on `s`: no flow, or an interaction holding
/// it, each named by its layer, as the card is held.
fn prototype_held(s: &EditorSession) -> Result<(), String> {
    if crate::export::prototype::every_flow(&s.doc).is_empty() {
        return Err("No page has a flow to export: add one with `set_flows`".into());
    }
    let each = holds_said(&s.doc);
    if each.is_empty() {
        return Ok(());
    }
    Err(format!(
        "The export is held until these interactions are fixed with `set_reactions`: {}",
        each.join("; ")
    ))
}

/// Every main component and variant set, in document order.
pub(super) fn components(doc: &Document) -> Value {
    let mut out = Vec::new();
    for page in doc.page_ids() {
        let mut stack = vec![page];
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get(id) else { continue };
            let set = mastik_core::variant::is_set(doc, id);
            if set || node.component() {
                let mut entry = json!({
                    "id": id.to_wire(),
                    "name": node.name(),
                    "kind": if set { "set" } else { "main" },
                    "page": page.to_wire(),
                    "description": node.description(),
                    "doc_link": node.doc_link(),
                });
                // The properties sit on their owner: the set, or a main in none.
                match mastik_core::variant::set_of(doc, id).filter(|_| !set) {
                    Some(of) => {
                        entry["set"] = json!(of.to_wire());
                        entry["variant"] = json!(node.variant());
                    }
                    None => {
                        entry["properties"] =
                            serde_json::to_value(node.props()).unwrap_or(Value::Null);
                    }
                }
                // A set's variant properties name what each variant's `variant` lists.
                if let Some(s) = node.set().filter(|_| set) {
                    entry["variant_properties"] =
                        serde_json::to_value(&s.props).unwrap_or(Value::Null);
                }
                out.push(entry);
            }
            stack.extend(node.children().iter().rev().copied());
        }
    }
    json!({ "components": out })
}

/// `answer` with its `list` kept to the entries whose name holds `args`'
/// `query`, ignoring case; whole when there is none.
pub(super) fn named(mut answer: Value, list: &str, args: &Value) -> Value {
    let Some(query) = args.get("query").and_then(Value::as_str) else {
        return answer;
    };
    let query = query.to_lowercase();
    if let Some(Value::Array(entries)) = answer.get_mut(list) {
        entries.retain(|e| {
            e.get("name")
                .and_then(Value::as_str)
                .is_some_and(|n| n.to_lowercase().contains(&query))
        });
    }
    answer
}

/// A colour as the reads write one, `#rrggbbaa`.
pub(super) fn hex(c: mastik_core::peniko::Color) -> Value {
    use mastik_core::words::HexAlpha;
    json!(mastik_core::words::hex(c, HexAlpha::Always))
}

/// A resolved value as JSON: a colour as `#rrggbbaa`.
fn value(v: mastik_core::variable::Value) -> Value {
    use mastik_core::variable::Value as V;
    match v {
        V::Color(c) => hex(c),
        V::Number(n) => json!(n),
        V::Boolean(b) => json!(b),
        V::String(s) => json!(s),
    }
}

/// Every collection with its modes, and every variable with its cells as
/// written and the value each mode resolves it to. A kit's variable is in none
/// of the document's collections: its cells are keyed by its kit collection's
/// own modes, which its `kit` entry names, with the document collection whose
/// modes pick its column.
pub(super) fn variables(doc: &Document) -> Value {
    let vars = doc.variables();
    let collections: Vec<Value> = vars
        .collections()
        .iter()
        .map(|c| {
            json!({
                "id": serde_json::to_value(c.id).unwrap_or(Value::Null),
                "name": c.name,
                "modes": c.modes.iter().map(|m| json!({
                    "id": serde_json::to_value(m.id).unwrap_or(Value::Null),
                    "name": m.name,
                })).collect::<Vec<_>>(),
            })
        })
        .collect();
    let variables: Vec<Value> = vars
        .iter()
        .map(|v| {
            let mut entry = serde_json::to_value(v).unwrap_or(Value::Null);
            mastik_core::verbs::shorten(&mut entry);
            if let Some(c) = vars.collection_of(v.id) {
                entry["collection"] = serde_json::to_value(c.id).unwrap_or(Value::Null);
                let resolved: serde_json::Map<String, Value> = c
                    .modes
                    .iter()
                    .filter_map(|m| {
                        let id = serde_json::to_value(m.id).ok()?.as_str()?.to_owned();
                        Some((id, value(vars.resolve(v.id, m.id)?)))
                    })
                    .collect();
                entry["resolved"] = Value::Object(resolved);
            } else if let Some(kit) = kit_collection(vars, v) {
                entry["kit"] = kit;
                let resolved: serde_json::Map<String, Value> = vars
                    .columns(v)
                    .into_iter()
                    .filter_map(|m| {
                        let id = serde_json::to_value(m).ok()?.as_str()?.to_owned();
                        Some((id, value(vars.resolve(v.id, m)?)))
                    })
                    .collect();
                entry["resolved"] = Value::Object(resolved);
            }
            // The layers a person sees: a kit's frozen vault mains are left out,
            // as the browser's count leaves them.
            let users = mastik_core::variable::users(doc, v.id)
                .into_iter()
                .filter(|u| !doc.in_vault(*u))
                .count();
            entry["users"] = json!(users);
            entry
        })
        .collect();
    json!({ "collections": collections, "variables": variables })
}

/// The kit collection kit variable `v` is in: the kit's id and name, the
/// collection's name (absent for a kit's only one) and modes, the document
/// collection it is read from, which of its modes each of that collection's
/// modes reads, and the one read where no frame sets a mode.
fn kit_collection(
    vars: &mastik_core::variable::Variables,
    v: &mastik_core::variable::Variable,
) -> Option<Value> {
    fn wire(id: impl serde::Serialize) -> Value {
        serde_json::to_value(id).unwrap_or(Value::Null)
    }
    let kit = v.kit()?;
    let k = vars.kits().get(kit)?;
    let name = vars.kit_collection_of(v)?;
    let mut out = json!({
        "id": kit,
        "name": k.name,
        "modes": k.modes_in(name).map(|m| json!({
            "id": wire(m.id),
            "name": m.name,
        })).collect::<Vec<_>>(),
    });
    if !name.is_empty() {
        out["collection"] = json!(name);
    }
    if let Some(onto) = vars.kit_onto(name) {
        out["read_from"] = wire(onto.id);
        let mapped: serde_json::Map<String, Value> = onto
            .modes
            .iter()
            .filter_map(|m| {
                let at = vars.kit_mode_at(kit, name, &[m.id])?;
                Some((wire(m.id).as_str()?.to_owned(), wire(at)))
            })
            .collect();
        out["mapped"] = Value::Object(mapped);
    }
    out["default"] = wire(vars.kit_mode_at(kit, name, &[]));
    Some(out)
}

/// Every style with its slot and how many layers use it.
pub(super) fn styles(doc: &Document) -> Value {
    let styles: Vec<Value> = doc
        .styles()
        .iter()
        .map(|s| {
            let mut entry = serde_json::to_value(s).unwrap_or(Value::Null);
            mastik_core::verbs::shorten(&mut entry);
            entry["slot"] = json!(format!("{:?}", s.slot()).to_lowercase());
            entry["users"] = json!(mastik_core::style::users(doc, s.id).len());
            entry
        })
        .collect();
    json!({ "styles": styles })
}

/// Every table: its id, name, size, whether it is linked, and how many lists
/// and charts read it.
pub(super) fn tables(doc: &Document) -> Value {
    let tables: Vec<Value> = doc
        .data_sets()
        .iter()
        .map(|d| {
            let (lists, charts) = mastik_core::verbs::readers(doc, d.id);
            json!({
                "id": d.id.0.to_wire(),
                "name": d.name,
                "rows": d.table.rows.len(),
                "columns": d.table.columns.len(),
                "linked": d.source.is_some(),
                "read_by": { "lists": lists.len(), "charts": charts.len() },
            })
        })
        .collect();
    json!({ "tables": tables })
}

/// Every document script: its id, name and source, and the names of the inputs
/// its header asks for, which keep it from running under *Run script*.
pub(super) fn scripts(doc: &Document) -> Value {
    let scripts: Vec<Value> = doc
        .scripts()
        .iter()
        .map(|s| {
            let inputs: Vec<String> = mastik_vm::header(&s.source)
                .map(|h| h.inputs.into_iter().map(|i| i.name).collect())
                .unwrap_or_default();
            json!({
                "id": s.id.0.to_wire(),
                "name": s.name,
                "source": s.source,
                "inputs": inputs,
            })
        })
        .collect();
    json!({ "scripts": scripts })
}

/// The most rows `get_table` answers unless asked for more.
const TABLE_ROWS: u64 = 200;

/// `get_table`: a table's columns and a page of its rows, every cell text, rows
/// counted from 1: `from` (1) and `count` (200), narrowed to `columns` by name.
/// `total` is always the whole table's row count.
pub(super) fn table(doc: &Document, args: &Value) -> Result<Value, String> {
    let text = args
        .get("table")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let set = mastik_core::verbs::find_table(doc, text)?;
    let t = &set.table;
    let total = t.rows.len();
    let from = args.get("from").and_then(Value::as_u64).unwrap_or(1);
    let count = args
        .get("count")
        .and_then(Value::as_u64)
        .unwrap_or(TABLE_ROWS);
    if from == 0 {
        return Err("`from`: rows count from 1".into());
    }
    if from as usize > total + 1 {
        return Err(format!(
            "`from`: {} has {}, not {from}",
            set.name,
            crate::ui::count_as(total, "row", "rows")
        ));
    }
    let picked: Vec<usize> = match args.get("columns").and_then(Value::as_array) {
        None => (0..t.columns.len()).collect(),
        Some(names) => names
            .iter()
            .map(|n| {
                let n = n.as_str().unwrap_or_default();
                t.columns.iter().position(|c| c.name == n).ok_or_else(|| {
                    let all: Vec<String> =
                        t.columns.iter().map(|c| format!("`{}`", c.name)).collect();
                    format!(
                        "`columns`: `{n}` is no column of {}; its columns are {}",
                        set.name,
                        all.join(", ")
                    )
                })
            })
            .collect::<Result<_, _>>()?,
    };
    let columns: Vec<Value> = picked
        .iter()
        .map(|i| {
            let c = &t.columns[*i];
            let mut col = json!({ "id": c.id.0, "name": c.name, "numeric": t.is_numeric(c.id) });
            if matches!(
                mastik_core::list::column_order(t, c.id),
                mastik_core::list::Order::Date { .. }
            ) {
                col["date"] = Value::Bool(true);
            }
            col
        })
        .collect();
    let rows: Vec<Value> = t
        .rows
        .iter()
        .skip(from as usize - 1)
        .take(count as usize)
        .map(|r| json!(picked.iter().map(|i| &r[*i]).collect::<Vec<_>>()))
        .collect();
    let mut answer = json!({
        "id": set.id.0.to_wire(),
        "name": set.name,
        "columns": columns,
        "rows": rows,
        "from": from,
        "total": total,
    });
    if let Some(link) = &set.source {
        answer["link"] = json!(link.path);
    }
    Ok(answer)
}

/// Where a layer's own (0, 0) lies in world space; `design_context`'s root
/// carries the same answer.
pub(super) use mastik_export::context::origin;

/// A layer's own box in world space as `[x, y, w, h]` to 0.1, its stroke left
/// out, as the inspector's W and H read it: the outline and the find place
/// layers, and a stroke's ink would put a 64 square at 67. Null for a layer
/// without one. The box is `design_context`'s, so the two reads agree.
pub(super) fn bounds_box(s: &EditorSession, id: NodeId) -> Value {
    use mastik_export::context::{own_box, tenth};
    match own_box(&s.doc, &s.resolved, id) {
        Some(r) => json!([
            tenth(r.x0),
            tenth(r.y0),
            tenth(r.width()),
            tenth(r.height())
        ]),
        None => Value::Null,
    }
}

/// The left and top of a layer's own box in the frame round it, to 0.1: what
/// `set`'s `at` takes back.
pub(super) fn placed_at(s: &EditorSession, id: NodeId) -> Value {
    use mastik_export::context::tenth;
    match mastik_core::edit::position_of(&s.doc, &s.resolved, id) {
        Some(p) => json!([tenth(p.x), tenth(p.y)]),
        None => Value::Null,
    }
}

/// Whether `id` is `root` or lies under it.
pub(super) fn within(doc: &Document, id: NodeId, root: NodeId) -> bool {
    doc.self_and_ancestors(id).any(|n| n == root)
}

/// `get_outline`: the layers under `root` down to `depth` levels, one row each
/// in paint order with a parent before its children, bounds to 0.1. A layer
/// `root` is its own first row at depth 0; a page is not a row. Rows past `limit`
/// are counted in `more`, and `selected` lists the selected layers under `root`
/// at any depth, so a selection below the outline still shows. `origin` is
/// [`origin`] of `root`.
pub(super) fn outline(s: &EditorSession, root: NodeId, depth: u64, limit: usize) -> Value {
    let mut stack: Vec<(NodeId, u64)> = match s.doc.page_ids().any(|p| p == root) {
        true => s
            .doc
            .get(root)
            .map(|p| p.children().iter().rev().map(|c| (*c, 1)).collect())
            .unwrap_or_default(),
        false => vec![(root, 0)],
    };
    let mut rows = Vec::new();
    let mut more = 0;
    while let Some((id, d)) = stack.pop() {
        let Some(n) = s.doc.get(id) else { continue };
        if d > depth {
            continue;
        }
        if rows.len() < limit {
            let mut row = vec![
                json!(id.to_wire()),
                json!(n.name()),
                json!(mastik_export::snapshot::kind_name(n.kind())),
            ];
            match bounds_box(s, id) {
                Value::Array(b) => row.extend(b),
                _ => row.extend([Value::Null, Value::Null, Value::Null, Value::Null]),
            }
            row.push(json!(d));
            rows.push(Value::Array(row));
        } else {
            more += 1;
        }
        if d < depth {
            stack.extend(n.children().iter().rev().map(|c| (*c, d + 1)));
        }
    }
    let selected: Vec<String> = s
        .selection
        .ids()
        .iter()
        .filter(|id| within(&s.doc, **id, root))
        .map(|id| id.to_wire())
        .collect();
    json!({
        "origin": origin(&s.doc, &s.resolved, root),
        "columns": ["id", "name", "kind", "x", "y", "w", "h", "depth"],
        "rows": rows,
        "more": more,
        "selected": selected,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::peniko::Color;
    use mastik_core::variable::{
        Cell, CollectionId, KitMode, KitModes, Mode, VarKind, VarOrigin, Variable,
    };
    use mastik_core::{IdSource, Operation, Transaction};

    /// Two settings over 100 rows, the budget passed at the second setting's
    /// row 11: the advice counts both files of a row, so it asks for rows that
    /// then fit, not for the 99 rows the first setting drew.
    ///
    /// flip: `rows_that_fit` counting a row's bytes so far without scaling to
    /// its files → fails at "both files of a row".
    #[test]
    fn the_advice_counts_every_file_of_a_row() {
        let mut drawn: Vec<RowDrawn> = (0..100)
            .map(|row| RowDrawn {
                row,
                bytes: 1000,
                files: 1,
            })
            .collect();
        for d in drawn.iter_mut().take(11) {
            d.bytes += 1000;
            d.files += 1;
        }
        let fit = rows_that_fit(&drawn, |_| 2, 110_000);
        assert_eq!(fit, 55, "both files of a row");
        assert_eq!(rows_that_fit(&drawn, |_| 2, 1999), 0, "not one row");
    }

    /// `export_prototype`'s file packed on a worker carries the face the
    /// document's text is set in, the same file as one packed on this thread.
    ///
    /// flip: `prototype::html` not registering the fonts it is given → fails at
    /// "the worker's file carries the face".
    #[test]
    fn export_prototype_on_a_worker_carries_the_documents_faces() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        let emoji = include_bytes!("../../assets/fonts/NotoEmoji.ttf");
        assert!(
            mastik_core::text::register_fonts_as(emoji.to_vec(), "Worker Emoji"),
            "fixture: registered under an alias"
        );
        let mut s = EditorSession::new();
        let (board, label, flow) = (s.ids.mint(), s.ids.mint(), s.ids.mint_item());
        let kind = mastik_core::NodeKind::Text {
            content: "😀".into(),
            style: Box::new(mastik_core::TextStyle {
                font_family: "Worker Emoji".into(),
                font_size: 16.0,
                ..Default::default()
            }),
            spans: Default::default(),
            para_spans: Default::default(),
            paragraph: Default::default(),
            block: Default::default(),
            sizing: mastik_core::TextSizing::Auto,
            on_path: None,
            on_path_flip: false,
            on_path_offset: 0.0,
        };
        s.try_commit(Transaction(vec![
            Operation::CreateNode {
                id: board,
                parent: s.page,
                index: 0,
                kind: mastik_core::NodeKind::Artboard {
                    size: Size::new(100.0, 80.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: Some("Home".into()),
            },
            Operation::CreateNode {
                id: label,
                parent: board,
                index: 0,
                kind,
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            Operation::SetFlows {
                id: s.page,
                flows: vec![mastik_core::Keyed::new(
                    flow,
                    mastik_core::prototype::Flow {
                        name: "Browse".into(),
                        start: board,
                        modes: Vec::new(),
                        values: Vec::new(),
                    },
                )],
            },
        ]))
        .expect("a frame, its text and a flow");
        assert!(
            !s.resolved.text_fonts().is_empty(),
            "fixture: the text is laid out in the face"
        );
        let file = |answer: Result<Answer, String>| match answer {
            Ok(Answer::Files(_, files)) => match files.into_iter().next() {
                Some(Content::File { bytes, .. }) => bytes,
                _ => panic!("one file"),
            },
            _ => panic!("the file"),
        };
        let work = || export_work("export_prototype", &s).unwrap().unwrap();
        let here = file(work()());
        let there = file(std::thread::spawn(work()).join().unwrap());
        assert!(
            there.len() == here.len() && there == here,
            "the worker's file carries the face: {} bytes here, {} there",
            here.len(),
            there.len()
        );
    }

    /// A kit's variable, its cells keyed by the kit's own mode, names its kit
    /// collection, the document collection it is read from, and the kit mode
    /// read with no document mode and then through one added later.
    ///
    /// flip: `variables` leaving a kit's variable without its `kit` entry →
    /// fails at "the kit's name".
    #[test]
    fn a_kit_variable_names_its_kit_collection() {
        const KIT: &str = "0123456789abcdef0123456789abcdef";
        let mut ids = IdSource::new(7);
        let mut doc = Document::new(ids.mint());
        let (light, from, var, foreign) = (
            ids.mint_mode(),
            ids.mint_mode(),
            ids.mint_var(),
            ids.mint_var(),
        );
        doc.apply(&Transaction(vec![
            Operation::SetKitModes {
                kit: KIT.into(),
                modes: Some(KitModes {
                    name: Some("Review Kit".into()),
                    modes: vec![KitMode {
                        id: light,
                        name: "Light".into(),
                        from,
                        collection: String::new(),
                    }],
                    map: Default::default(),
                }),
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "brand/primary".into(),
                    kind: VarKind::Color,
                    cells: [(light, Cell::Color(Color::from_rgba8(59, 120, 231, 255)))]
                        .into_iter()
                        .collect(),
                    scope: None,
                    origin: Some(VarOrigin {
                        kit: KIT.into(),
                        var: foreign,
                        version: 1,
                    }),
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .expect("a kit's variable");
        let wire = |m| serde_json::to_value(m).unwrap();
        let read = variables(&doc);
        assert_eq!(read["collections"][0]["modes"], json!([]), "the fixture");
        let v = &read["variables"][0];
        assert!(v.get("collection").is_none(), "in none of the document's");
        let kit = &v["kit"];
        assert_eq!(kit["name"], "Review Kit", "the kit's name: {v}");
        assert_eq!(kit["modes"][0]["id"], wire(light));
        assert_eq!(kit["modes"][0]["name"], "Light");
        assert_eq!(
            kit["read_from"],
            serde_json::to_value(CollectionId::FIRST).unwrap()
        );
        assert_eq!(kit["default"], wire(light), "its only mode, with none here");
        let key = wire(light).as_str().unwrap().to_owned();
        assert_eq!(v["resolved"][&key], json!("#3b78e7ff"));

        let mode = ids.mint_mode();
        doc.apply(&Transaction(vec![Operation::AddMode {
            collection: CollectionId::FIRST,
            mode: Mode {
                id: mode,
                name: "Mode 1".into(),
            },
            index: 0,
            cells: vec![],
        }]))
        .expect("a document mode");
        let read = variables(&doc);
        let key = wire(mode).as_str().unwrap().to_owned();
        assert_eq!(
            read["variables"][0]["kit"]["mapped"][&key],
            wire(light),
            "Mode 1 reads the kit's first: {read}"
        );
    }

    /// `get_outline` and `design_context` on a turned frame inside another give
    /// the same origin and the same stroke-free box for its stroked child, so a
    /// box less the origin is one position whichever read it came from.
    ///
    /// flip: `bounds_box` reading `world_bounds` → fails at the child's box,
    /// which grows by the stroke.
    #[test]
    fn the_outline_and_design_context_place_a_layer_alike() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{NodeKind, Stroke};
        let frame = |w: f64, h: f64| {
            json!(NodeKind::Artboard {
                size: Size::new(w, h),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            })
        };
        let rect = json!(NodeKind::Rect {
            size: Size::new(50.0, 30.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        });
        let turned = Affine::translate((40.0, 30.0)) * Affine::rotate(0.5);
        let tree = json!({
            "kind": frame(600.0, 400.0), "name": "Outer", "transform": Affine::translate((100.0, 50.0)),
            "children": [{
                "kind": frame(300.0, 200.0), "name": "Inner", "transform": turned,
                "children": [{
                    "kind": rect, "name": "Box", "transform": Affine::translate((20.0, 10.0)),
                    "strokes": [Stroke { width: 6.0, ..Default::default() }],
                }],
            }],
        });
        let mut s = EditorSession::new();
        let starter: Vec<String> = s
            .doc
            .get(s.page)
            .unwrap()
            .children()
            .iter()
            .map(|c| c.to_wire())
            .collect();
        let page = s.page.to_wire();
        let call = |s: &mut EditorSession, name: &str, args: Value| {
            let done = {
                let mut ctx = mastik_core::verbs::Ctx {
                    doc: &s.doc,
                    res: &s.resolved,
                    ids: &mut s.ids,
                    images: None,
                    contrast: None,
                };
                mastik_core::verbs::call(&mut ctx, name, &args).unwrap()
            };
            s.try_commit(done.tx).unwrap();
        };
        if !starter.is_empty() {
            call(&mut s, "delete_node", json!({ "nodes": starter }));
        }
        call(
            &mut s,
            "insert_subtree",
            json!({ "parent": page, "tree": tree }),
        );
        let outer = s.doc.get(s.page).unwrap().children()[0];
        let inner = s.doc.get(outer).unwrap().children()[0];
        let outline = outline(&s, inner, 1, 50);
        let context = mastik_export::context::design_context(&s.doc, &s.resolved, inner).unwrap();
        assert_eq!(
            outline["origin"], context["root"]["origin"],
            "{outline} {context}"
        );
        assert_eq!(outline["origin"], json!([140, 80]), "{outline}");
        let row = outline["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r[1] == "Box")
            .unwrap()
            .clone();
        assert!(
            row[5].as_f64().unwrap() > 51.0,
            "the fixture turns the box: {row}"
        );
        let section = &context["sections"][0]["box"];
        for k in 0..4 {
            let (a, b) = (row[3 + k].as_f64().unwrap(), section[k].as_f64().unwrap());
            assert!((a - b).abs() < 0.06, "edge {k}: {row} against {section}");
        }
    }

    /// `get_table` answers 200 rows unless asked for a range, always with the
    /// total; `columns` narrows the read, each column saying whether it is
    /// numeric, and `list_tables` counts the table's rows and readers.
    ///
    /// flip: `table` answering every row past `from` → fails at "200 rows".
    #[test]
    fn get_table_reads_a_page_of_rows() {
        use crate::mcp::Engine;
        use crate::mcp::tests::{One, call, ok, open};
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let rows: Vec<Value> = (1..=250)
            .map(|i| json!([format!("Row {i}"), i.to_string()]))
            .collect();
        let args = json!({ "name": "Big", "columns": ["Name", "N"], "rows": rows });
        let made = call(&mut engine, &mut docs, 1, "add_table", args);
        let id = ok(&made)["table"].clone();
        let read = call(
            &mut engine,
            &mut docs,
            1,
            "get_table",
            json!({ "table": "Big" }),
        );
        let t = ok(&read).clone();
        assert_eq!(t["id"], id);
        assert_eq!(t["rows"].as_array().map(Vec::len), Some(200), "200 rows");
        assert_eq!(
            (t["from"].clone(), t["total"].clone()),
            (json!(1), json!(250))
        );
        assert_eq!(
            t["columns"][1],
            json!({ "id": 1, "name": "N", "numeric": true })
        );
        let args = json!({ "table": id, "from": 249, "count": 5, "columns": ["N"] });
        let page = ok(&call(&mut engine, &mut docs, 1, "get_table", args)).clone();
        assert_eq!(page["rows"], json!([["249"], ["250"]]));
        let past = json!({ "table": "Big", "from": 300 });
        assert!(call(&mut engine, &mut docs, 1, "get_table", past).is_error);
        let listed = ok(&call(&mut engine, &mut docs, 1, "list_tables", json!({}))).clone();
        let row = &listed["tables"][0];
        assert_eq!(
            (row["rows"].clone(), row["read_by"]["lists"].clone()),
            (json!(250), json!(0))
        );
    }

    /// `list_scripts` answers each stored script's id, name, source and the
    /// inputs its header asks for, narrowed by `query`.
    ///
    /// flip: `scripts` answering no `inputs` → fails at "the header's inputs".
    #[test]
    fn list_scripts_reads_each_script_and_its_inputs() {
        use crate::mcp::Engine;
        use crate::mcp::tests::{One, call, ok, open};
        let (mut engine, mut docs) = (Engine::default(), One::new());
        open(&mut engine, &mut docs, 1);
        let asks = "---@input cols integer = 3 -- Columns\nlocal n = param.cols\n";
        for (name, source) in [("Grid", asks), ("Add to cart", "play.vars.Count += 1\n")] {
            let args = json!({ "name": name, "source": source });
            ok(&call(&mut engine, &mut docs, 1, "add_script", args));
        }
        let listed = ok(&call(&mut engine, &mut docs, 1, "list_scripts", json!({}))).clone();
        let all = listed["scripts"].as_array().unwrap();
        assert_eq!(all.len(), 2, "{listed}");
        assert_eq!(all[0]["inputs"], json!(["cols"]), "the header's inputs");
        assert_eq!(all[1]["inputs"], json!([]));
        assert_eq!(all[1]["source"], json!("play.vars.Count += 1\n"));
        assert!(all[0]["id"].is_string() && all[0]["id"] != all[1]["id"]);
        let one = call(
            &mut engine,
            &mut docs,
            1,
            "list_scripts",
            json!({ "query": "cart" }),
        );
        let one = ok(&one)["scripts"].as_array().unwrap().clone();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0]["name"], "Add to cart");
    }
}
