//! The command line's subcommands, one module each; `main.rs` parses the first
//! argument and hands the rest to the module that owns the command. Here: what
//! several subcommands share: the document read, the page and layers asked for
//! and a size flag.

mod args;
pub(crate) mod check;
pub(crate) mod doc;
pub(crate) mod document_arg;
pub(crate) mod export;
pub(crate) mod inspect;
pub(crate) mod kit;
pub(crate) mod render;
pub(crate) mod run;
pub(crate) mod tokens;

use mastik_core::ExportScale;

/// The document `file` holds, or the refusal naming the file: unreadable, or
/// not a document.
fn load_document(file: &str) -> Result<mastik_core::Document, String> {
    let bytes = std::fs::read(file).map_err(|e| format!("cannot read {file}: {e}"))?;
    mastik_core::io::load(&bytes).map_err(|e| format!("cannot load {file}: {e}"))
}

/// The value of `--scale`, `--width` or `--height`, shared by `export` and
/// `render`. Zero and negative are refused here, not left to `factor`'s floor,
/// which would turn `--scale 0` into a one-pixel file.
fn size_flag(flag: &str, text: &str, usage: &str) -> Result<ExportScale, String> {
    match flag {
        "--width" => text
            .parse()
            .ok()
            .filter(|px| *px > 0)
            .map(ExportScale::Width),
        "--height" => text
            .parse()
            .ok()
            .filter(|px| *px > 0)
            .map(ExportScale::Height),
        _ => text
            .parse()
            .ok()
            .filter(|n: &f32| n.is_finite() && *n > 0.0)
            .map(ExportScale::Times),
    }
    .ok_or_else(|| format!("{flag} wants a positive number, not {text:?}\n{usage}"))
}

/// The page `--page` names — its number from 1, or its exact name — or, unasked,
/// the first page that is not a draft (the first page when every one is).
fn chosen_page(
    doc: &mastik_core::Document,
    asked: Option<&str>,
) -> Result<mastik_core::NodeId, String> {
    let Some(asked) = asked else {
        return Ok(doc.gathered_pages().next().unwrap_or(doc.first_page()));
    };
    let by_number = asked
        .parse::<usize>()
        .ok()
        .and_then(|n| n.checked_sub(1))
        .and_then(|i| doc.pages().get(i))
        .map(|p| p.id);
    let by_name = || {
        doc.page_ids()
            .find(|id| doc.get(*id).is_some_and(|n| n.name() == asked))
    };
    by_number.or_else(by_name).ok_or_else(|| {
        let names: Vec<&str> = doc
            .page_ids()
            .filter_map(|id| doc.get(id).map(|n| n.name()))
            .collect();
        format!("no page {asked:?}; the pages are {}", names.join(", "))
    })
}

/// The layers `--layer` names, outermost and in document order: each by its id,
/// or by its exact name on the page `--page` names, else on any page. A name
/// two layers share is refused, listing their ids, and so are layers on two pages,
/// whose coordinates would overlap in one file.
fn chosen_layers(
    doc: &mastik_core::Document,
    asked: &[String],
    page: Option<&str>,
) -> Result<Vec<mastik_core::NodeId>, String> {
    let pages: Vec<mastik_core::NodeId> = match page {
        Some(_) => vec![chosen_page(doc, page)?],
        None => doc.page_ids().collect(),
    };
    let mut found = Vec::new();
    for a in asked {
        if let Some(id) = mastik_core::NodeId::from_wire(a).filter(|i| doc.get(*i).is_some()) {
            if doc.is_page(id) {
                return Err(format!("{a} is a page; name it with --page"));
            }
            found.push(id);
            continue;
        }
        let mut named = Vec::new();
        let mut stack = pages.clone();
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get(id) else { continue };
            if !doc.is_page(id) && n.name() == a {
                named.push(id);
            }
            stack.extend(n.children().iter().copied());
        }
        match named.as_slice() {
            [] => {
                let on = page.map(|p| format!(" on page {p:?}")).unwrap_or_default();
                return Err(format!("no layer is named {a:?}{on}"));
            }
            [one] => found.push(*one),
            several => {
                let named = mastik_core::build::in_document_order(doc, several);
                let ids: Vec<String> = named.iter().map(|i| i.to_wire()).collect();
                return Err(format!(
                    "{} layers are named {a:?}; name one by its id: {}",
                    ids.len(),
                    ids.join(", ")
                ));
            }
        }
    }
    let mut on: Vec<_> = found.iter().filter_map(|i| doc.page_of(*i)).collect();
    on.sort_unstable();
    on.dedup();
    if on.len() > 1 {
        return Err("the layers are on different pages; export them one page at a time".into());
    }
    let outer = mastik_core::build::outermost(doc, &found);
    Ok(mastik_core::build::in_document_order(doc, &outer))
}
