//! Another tool's file read into a document without the app: Sketch and Penpot
//! unzipped within limits and read in the reading child (`crate::reader`), their
//! pictures hashed and sized as a placed one is. The *Import files* card reads
//! through here; so does the child itself.

use mastik_core::foreign::Part;
use std::path::Path;

/// What a chosen file is, by its extension.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    Mastik,
    /// Sketch's own, which Lunacy saves too, read into a new document; the
    /// file itself is never written to.
    Sketch,
    /// Penpot 2's export, read into a new document; the file itself is never
    /// written to.
    Penpot,
    /// A Figma file read through Figma's API from a pasted link, never a file
    /// on disk.
    Figma,
    /// Figma's own `.fig` binary, which Mastik does not read: the field sends the
    /// user to the file's link instead.
    Fig,
    /// A PDF, an SVG or a picture: placed on a canvas, never imported.
    Placed,
    /// Anything else.
    Other,
}

impl Kind {
    pub(crate) fn of(path: &Path) -> Self {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .unwrap_or_default();
        match ext.as_str() {
            crate::library::scan::DOCUMENT_EXT => Self::Mastik,
            "sketch" => Self::Sketch,
            "penpot" => Self::Penpot,
            "fig" => Self::Fig,
            "pdf" | "ai" | "svg" | "png" | "jpg" | "jpeg" | "webp" | "gif" | "bmp" | "tif"
            | "tiff" | "avif" => Self::Placed,
            _ => Self::Other,
        }
    }

    /// Whether the card imports this kind of file.
    pub(crate) fn imports(self) -> bool {
        matches!(self, Self::Mastik | Self::Sketch | Self::Penpot)
    }

    /// Whether this is a design tool's document, which a canvas refuses.
    pub(crate) fn is_document(self) -> bool {
        self.imports() || self == Self::Fig
    }

    /// What the message line calls a file of this kind.
    pub(crate) fn noun(self) -> &'static str {
        match self {
            Self::Mastik => "Mastik document",
            Self::Sketch => "Sketch document",
            Self::Penpot => "Penpot file",
            Self::Figma | Self::Fig => "Figma file",
            Self::Placed | Self::Other => "File",
        }
    }
}

/// One line of the overview's report: a thing that did not come in as it was.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ReportRow {
    pub(crate) what: String,
    pub(crate) count: String,
    pub(crate) how: String,
}

/// One row of another tool's reading, with what a copy of some of its pages
/// needs to recount it ([`mastik_core::foreign::Unmapped`]'s fields).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceRow {
    /// The part it is about, so a part left out takes its rows along.
    pub(crate) part: Part,
    pub(crate) row: ReportRow,
    /// What its count counts in, a plural or empty.
    pub(crate) unit: String,
    /// The pages a layer row was counted on, each with its count; empty for a row
    /// about the whole file.
    pub(crate) pages: Vec<(mastik_core::NodeId, usize)>,
}

impl SourceRow {
    /// The row read off a reader's report.
    pub(crate) fn of(u: mastik_core::foreign::Unmapped) -> Self {
        Self {
            part: u.part,
            row: ReportRow {
                what: u.what.to_owned(),
                count: u.count,
                how: u.how.to_owned(),
            },
            unit: u.unit.to_owned(),
            pages: u.pages,
        }
    }

    /// The row as a copy holding only the pages `kept` reports it: recounted over
    /// those pages, or `None` when it was counted only on pages left out.
    pub(crate) fn on_pages(&self, kept: &[mastik_core::NodeId]) -> Option<ReportRow> {
        if self.pages.is_empty() {
            return Some(self.row.clone());
        }
        let n: usize = self
            .pages
            .iter()
            .filter(|(p, _)| kept.contains(p))
            .map(|(_, n)| n)
            .sum();
        (n > 0).then(|| ReportRow {
            count: mastik_core::foreign::count_text(&self.unit, n),
            ..self.row.clone()
        })
    }
}

/// The most another tool's zip may inflate to, all its entries together; its
/// pictures are most of that.
const ZIP_LIMIT: u64 = 2 << 30;

/// The most one JSON entry may inflate to. Parsed into `serde_json::Value`,
/// JSON takes up to some twenty times its bytes (a two-byte `0,` is a 32-byte
/// value), so this, not [`ZIP_LIMIT`], bounds what a parse can ask for: about
/// 3 GiB at most. A real `document.json` or page is tens of megabytes.
const JSON_ENTRY_LIMIT: u64 = 128 << 20;

/// The most all of a zip's JSON entries may inflate to together: a reader keeps
/// every page it parsed until it builds, so sixteen entries each within
/// [`JSON_ENTRY_LIMIT`] would otherwise ask for tens of gigabytes.
const JSON_LIMIT: u64 = 256 << 20;

/// Another tool's zip, for `mastik_core::foreign::Archive`, and how much of
/// [`ZIP_LIMIT`] its entries have used.
struct Zip<'a> {
    zip: zip::ZipArchive<std::io::Cursor<&'a [u8]>>,
    read: u64,
    /// The most one `.json` entry may inflate to, [`JSON_ENTRY_LIMIT`].
    json_limit: u64,
    /// What is left of [`JSON_LIMIT`] for the `.json` entries still to read.
    json_left: u64,
}

impl mastik_core::foreign::Archive for Zip<'_> {
    fn names(&mut self) -> Vec<String> {
        self.zip.file_names().map(str::to_owned).collect()
    }

    /// `None` for an entry that would pass the limit: whole or not at all, since a
    /// cut entry would read as a broken one.
    fn entry(&mut self, name: &str) -> Option<Vec<u8>> {
        let entry = self.zip.by_name(name).ok()?;
        let mut room = ZIP_LIMIT.saturating_sub(self.read);
        let json = name.ends_with(".json");
        if json {
            room = room.min(self.json_limit).min(self.json_left);
        }
        if entry.size() > room {
            return None;
        }
        let mut out = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(entry, room + 1), &mut out).ok()?;
        // The declared size can lie; the bytes read cannot.
        if out.len() as u64 > room {
            return None;
        }
        self.read += out.len() as u64;
        if json {
            self.json_left -= out.len() as u64;
        }
        Some(out)
    }
}

/// Pictures inside another tool's file, or a script's `add_image`, hashed and sized
/// as a placed one is; and a picture layer rendered for an agent's `trace_image`.
pub(crate) struct Pictures;

impl mastik_core::image::ImageSink for Pictures {
    fn place(
        &mut self,
        bytes: Vec<u8>,
        format: mastik_core::ImageFormat,
    ) -> Option<(mastik_core::ImageId, mastik_core::ImageEntry)> {
        let (picture, _) =
            super::picture::read_picture(bytes, Some(format.extension().to_owned()), None).ok()?;
        Some((picture.id, picture.entry))
    }

    fn draw(
        &mut self,
        width: u32,
        height: u32,
        art: &[(mastik_core::kurbo::BezPath, mastik_core::peniko::Color)],
    ) -> Option<(mastik_core::ImageId, mastik_core::ImageEntry)> {
        let png = super::vector::art_png(width, height, art)?;
        self.place(png, mastik_core::ImageFormat::Png)
    }

    fn shoot(
        &mut self,
        doc: &mastik_core::Document,
        res: &mastik_core::Resolved,
        id: mastik_core::NodeId,
    ) -> Option<mastik_core::trace::Shot> {
        crate::cards::trace::shoot(doc, res, id)
    }
}

/// Another tool's file read into a document, with what did not map, the font
/// families its text asks for, and the name the file gives itself.
pub(crate) type Read = (
    mastik_core::Document,
    Vec<SourceRow>,
    Vec<(String, usize)>,
    Option<String>,
);

/// Penpot's older binary export inflated, within [`ZIP_LIMIT`], and unpacked
/// into the entries its zip export would hold.
fn penpot_one(bytes: &[u8]) -> Result<mastik_core::penpot_v1::Entries, String> {
    use mastik_core::penpot_v1;
    if !penpot_v1::is_binfile(bytes) {
        return Err(mastik_core::penpot_in::PenpotError::OldFormat.to_string());
    }
    let unreadable = |e: &dyn std::fmt::Display| format!("Could not be read: {e}");
    let stream = ruzstd::decoding::StreamingDecoder::new(&bytes[penpot_v1::HEADER..])
        .map_err(|e| unreadable(&e))?;
    let mut body = Vec::new();
    std::io::Read::read_to_end(&mut std::io::Read::take(stream, ZIP_LIMIT + 1), &mut body)
        .map_err(|e| unreadable(&e))?;
    if body.len() as u64 > ZIP_LIMIT {
        return Err(unreadable(&"it unpacks to more than 2 GiB"));
    }
    penpot_v1::unpack(&body).map_err(|e| unreadable(&e))
}

/// Another tool's file read in a child process (`crate::reader`), so a file that
/// crashes its reader costs the import and not the app.
pub(crate) fn read_foreign(kind: Kind, bytes: &[u8]) -> Result<Read, String> {
    let request = match kind {
        Kind::Penpot => crate::reader::Request::Penpot(bytes.to_vec()),
        _ => crate::reader::Request::Sketch(bytes.to_vec()),
    };
    crate::reader::foreign(request).map_err(crate::reader::Failure::message)
}

/// [`read_foreign`]'s work, in the reading child.
pub(crate) fn read_foreign_here(kind: Kind, bytes: &[u8]) -> Result<Read, String> {
    let mut archive: Box<dyn mastik_core::foreign::Archive> =
        if kind == Kind::Penpot && mastik_core::penpot_in::is_old_format(bytes) {
            Box::new(penpot_one(bytes)?)
        } else {
            let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|_| format!("Not a {}: it does not open as one", kind.noun()))?;
            Box::new(Zip {
                zip,
                read: 0,
                json_limit: JSON_ENTRY_LIMIT,
                json_left: JSON_LIMIT,
            })
        };
    // A fresh stream, as a new document's: nothing else holds ids under it.
    let actor = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(1, |d| d.as_nanos() as u64 | 1);
    let mut ids = mastik_core::IdSource::new(actor);
    let unreadable = |e: &dyn std::fmt::Display| format!("Could not be read: {e}");
    let (doc, report, families, name) = match kind {
        Kind::Penpot => {
            let r = mastik_core::penpot_in::read(&mut *archive, &mut ids, &mut Pictures)
                .map_err(|e| unreadable(&e))?;
            (r.doc, r.report, r.families, Some(r.name))
        }
        _ => {
            let r = mastik_core::sketch_in::read(&mut *archive, &mut ids, &mut Pictures)
                .map_err(|e| unreadable(&e))?;
            (r.doc, r.report, r.families, None)
        }
    };
    let report = report.into_iter().map(SourceRow::of).collect();
    let name = name.filter(|n| !n.trim().is_empty());
    Ok((doc, report, families.into_iter().collect(), name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JSON entry past its own limit is not read, whatever room the archive
    /// has left, since a parse costs many times its bytes; a picture is.
    /// flip: drop the `.json` limit in `Zip::entry` → fails at the JSON entry.
    #[test]
    fn a_json_entry_past_its_limit_is_not_read() {
        let bytes = mastik_export::plan::zip(&[
            ("pages/P.json".into(), vec![b' '; 100]),
            ("images/p.png".into(), vec![0; 100]),
        ])
        .unwrap();
        let mut zip = Zip {
            zip: zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap(),
            read: 0,
            json_limit: 64,
            json_left: JSON_LIMIT,
        };
        use mastik_core::foreign::Archive as _;
        assert_eq!(zip.entry("pages/P.json"), None);
        assert_eq!(zip.entry("images/p.png").map(|b| b.len()), Some(100));
    }

    /// JSON entries each within their own limit are not read once together
    /// they pass the file's. flip: leave `json_left` unspent in `Zip::entry` →
    /// fails at the third page.
    #[test]
    fn json_entries_share_the_files_limit() {
        let bytes = mastik_export::plan::zip(&[
            ("pages/A.json".into(), vec![b' '; 100]),
            ("pages/B.json".into(), vec![b' '; 100]),
            ("pages/C.json".into(), vec![b' '; 100]),
        ])
        .unwrap();
        let mut zip = Zip {
            zip: zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).unwrap(),
            read: 0,
            json_limit: 100,
            json_left: 250,
        };
        use mastik_core::foreign::Archive as _;
        assert!(zip.entry("pages/A.json").is_some());
        assert!(zip.entry("pages/B.json").is_some());
        assert_eq!(zip.entry("pages/C.json"), None);
    }

    /// Penpot's binary export is inflated and unpacked before Penpot's reader
    /// sees it: one whose stream holds no file reaches the reader and is
    /// refused for having no pages, not for its format.
    /// flip: inflate from the start of the file in `penpot_one` → fails at the
    /// message.
    #[test]
    fn a_binary_penpot_export_is_inflated_for_the_reader() {
        let label = [
            &[0xef, 0xe3, 11][..],
            b"clj/keyword",
            &[2, 0xf7, 0xe3, 11],
            b"v1/metadata",
        ]
        .concat();
        let empty_map = [&[0xef, 0xe3, 7][..], b"clj/map", &[1, 0xe4]].concat();
        let mut body = vec![4, 5];
        body.extend((label.len() as u64).to_be_bytes());
        body.extend(&label);
        body.push(5);
        body.extend((empty_map.len() as u64).to_be_bytes());
        body.extend(&empty_map);
        let mut file = vec![1];
        file.extend(0x0B1A_8650_63A1_5FC5u64.to_be_bytes());
        file.extend(1u64.to_be_bytes());
        file.extend(ruzstd::encoding::compress_to_vec(
            &body[..],
            ruzstd::encoding::CompressionLevel::Fastest,
        ));
        let Err(why) = read_foreign(Kind::Penpot, &file) else {
            panic!("a file of no pages reads");
        };
        assert_eq!(why, "Could not be read: the file has no pages");
    }

    /// Files by extension: documents, files placed rather than imported, and the
    /// rest.
    #[test]
    fn a_file_is_known_by_its_extension() {
        assert_eq!(Kind::of(Path::new("a/B.MASTIK")), Kind::Mastik);
        assert_eq!(Kind::of(Path::new("Site.sketch")), Kind::Sketch);
        assert_eq!(Kind::of(Path::new("Kit.penpot")), Kind::Penpot);
        assert_eq!(Kind::of(Path::new("poster.pdf")), Kind::Placed);
        assert_eq!(Kind::of(Path::new("logo.ai")), Kind::Placed);
        assert_eq!(Kind::of(Path::new("logo.svg")), Kind::Placed);
        assert_eq!(Kind::of(Path::new("notes.txt")), Kind::Other);
    }
}
