//! Whole-document exports written on an export worker: the prototype's HTML file,
//! another tool's editable file, and code. Each returns the [`Delivered`] report the
//! runner lands.

use super::run::{Delivered, ExportFlags};
use mastik_core::NodeId;

/// The prototype's one HTML file, written to `path`. `fonts` are every face
/// play may draw (`mastik_export::prototype::faces_played`), gathered on the
/// UI thread, whose text engine holds them, and registered here first.
pub(crate) fn write_prototype(
    doc: &mastik_core::Document,
    fonts: &[mastik_core::peniko::FontData],
    path: &std::path::Path,
    cancel: &ExportFlags,
) -> Delivered {
    if cancel.cancelled() {
        return Delivered::cancelled();
    }
    let made = super::prototype::html(doc, fonts, super::prototype::player_build);
    if !cancel.begin_write() {
        return Delivered::cancelled();
    }
    let written = made.and_then(|html| std::fs::write(path, html).map_err(|e| e.to_string()));
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
    Delivered {
        written: usize::from(written.is_ok()),
        failed: written.err(),
        name,
        ..Delivered::empty(path.parent().map(Into::into).unwrap_or_default())
    }
}

/// Another tool's editable file the whole document can be written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EditableFormat {
    Penpot,
    Sketch,
}

impl EditableFormat {
    pub(crate) const ALL: [EditableFormat; 2] = [EditableFormat::Penpot, EditableFormat::Sketch];

    /// The palette row.
    pub(crate) fn label(self) -> &'static str {
        match self {
            EditableFormat::Penpot => "Export as Penpot file…",
            EditableFormat::Sketch => "Export as Sketch file…",
        }
    }

    pub(crate) fn aliases(self) -> &'static [&'static str] {
        match self {
            EditableFormat::Penpot => &["penpot", "editable", "save as"],
            EditableFormat::Sketch => &["sketch", "lunacy", "editable", "save as"],
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            EditableFormat::Penpot => "Penpot",
            EditableFormat::Sketch => "Sketch",
        }
    }

    pub(crate) fn extension(self) -> &'static str {
        match self {
            EditableFormat::Penpot => "penpot",
            EditableFormat::Sketch => "sketch",
        }
    }

    /// The file's bytes and what it draws differently.
    fn write(
        self,
        doc: &mastik_core::Document,
        resolved: &mastik_core::Resolved,
        name: &str,
    ) -> std::io::Result<(Vec<u8>, Vec<String>)> {
        match self {
            EditableFormat::Penpot => mastik_export::penpot::export(doc, resolved, name)
                .map(|e| (e.bytes, e.approximated)),
            EditableFormat::Sketch => mastik_export::sketch::export(doc, resolved, name)
                .map(|e| (e.bytes, e.approximated)),
        }
    }
}

/// Write the whole document as `format` to `path`, named `name` inside, off the
/// UI thread; nothing is written once `cancel` is set.
pub(crate) fn write_editable(
    doc: &mastik_core::Document,
    resolved: &mastik_core::Resolved,
    format: EditableFormat,
    name: &str,
    path: &std::path::Path,
    cancel: &ExportFlags,
) -> Delivered {
    if cancel.cancelled() {
        return Delivered::cancelled();
    }
    // Text is set again on this thread, line by line, in the document's faces.
    mastik_core::text::register_font_data(&resolved.text_fonts());
    let made = format.write(doc, resolved, name);
    if !cancel.begin_write() {
        return Delivered::cancelled();
    }
    let written = made.and_then(|(bytes, notes)| std::fs::write(path, bytes).map(|()| notes));
    let head = match &written {
        Ok(notes) if notes.is_empty() => format!("Exported {} file", format.name()),
        Ok(notes) => format!(
            "Exported {} file — drawn differently: {}",
            format.name(),
            notes.join("; ")
        ),
        Err(_) => format!("Could not export the {} file", format.name()),
    };
    Delivered {
        written: usize::from(written.is_ok()),
        failed: written.err().map(|e| e.to_string()),
        head: Some(head),
        ..Delivered::empty(path.parent().map(Into::into).unwrap_or_default())
    }
}

/// Write `subjects` as `target` code into the zip at `path`, off the UI thread,
/// reported as an export is; nothing is written once `cancel` is set.
pub(crate) fn write_code(
    doc: &mastik_core::Document,
    resolved: &mastik_core::Resolved,
    subjects: &[NodeId],
    target: mastik_export::code::Target,
    options: &mastik_export::code::Options,
    path: &std::path::Path,
    cancel: &ExportFlags,
) -> Delivered {
    if cancel.cancelled() {
        return Delivered::cancelled();
    }
    // A kit's components are laid out again on this thread, in the document's faces.
    mastik_core::text::register_font_data(&resolved.text_fonts());
    let export = target.export_with(doc, resolved, subjects, options);
    if !cancel.begin_write() {
        return Delivered::cancelled();
    }
    let written = export.zip().and_then(|bytes| std::fs::write(path, bytes));
    Delivered {
        written: usize::from(written.is_ok()),
        failed: written.err().map(|e| e.to_string()),
        head: Some(code_export_summary(target, &export)),
        ..Delivered::empty(path.parent().map(Into::into).unwrap_or_default())
    }
}

/// The status line after a code export: what was written, then what the report
/// lists, by count.
fn code_export_summary(
    target: mastik_export::code::Target,
    export: &mastik_export::code::CodeExport,
) -> String {
    let mut notes = Vec::new();
    for (n, what) in [
        (export.approximated.len(), "drawn differently"),
        (export.positioned.len(), "with fixed positions"),
        (export.inlined.len(), "written out as layers"),
    ] {
        if n > 0 {
            notes.push(format!("{n} {what}"));
        }
    }
    match notes.is_empty() {
        true => format!("Exported {} code", target.label()),
        false => format!(
            "Exported {} code — {}; see report.txt",
            target.label(),
            notes.join(", ")
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::code_export_summary;
    use mastik_export::code::Target;

    /// The status line names the target and counts each list the report holds.
    #[test]
    fn a_code_export_says_what_its_report_lists() {
        let clean = mastik_export::code::CodeExport::default();
        assert_eq!(
            code_export_summary(Target::Vue, &clean),
            "Exported Vue code"
        );
        let noted = mastik_export::code::CodeExport {
            approximated: vec!["a".into()],
            inlined: vec!["b".into(), "c".into()],
            ..Default::default()
        };
        assert_eq!(
            code_export_summary(Target::React, &noted),
            "Exported React code — 1 drawn differently, 2 written out as layers; see report.txt"
        );
    }
}
