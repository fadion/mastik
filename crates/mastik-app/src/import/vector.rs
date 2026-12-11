//! Vector files read into layers without the app: SVG markup and PDF pages become a
//! transaction under a given parent, on any thread, with the pictures inside them
//! decoded on the way. Placing and committing the result is the canvas's
//! (`MastikApp::place_svg`, `MastikApp::place_pdf`).

use mastik_core::kurbo::Affine;
use mastik_core::peniko::Color;
use mastik_core::{NodeId, NodeKind, Operation, Transaction};

/// What reading ([`read_svg`], [`read_pdf`]) or placing
/// ([`crate::app::MastikApp::place_svg`], [`crate::app::MastikApp::place_pdf`]) a
/// vector file came to.
pub(crate) enum SvgImport {
    /// Committed and selected; what was made, as `5 layers, skipped filter`.
    Placed(String),
    /// Nested past what the reader will descend into.
    TooDeep,
    /// A PDF the empty password does not open.
    Locked,
    /// A PDF whose every page would rasterise or decode past the budget
    /// (`mastik_export::pdf_in::MAX_SHADING_PIXELS`).
    TooLarge,
    /// Not SVG, no shapes in it, or the build did not apply.
    Unreadable,
}

/// The space between the frames a many-page PDF is laid out as, in world units.
const PDF_PAGE_GAP: f64 = 40.0;

/// Whether a byte run is SVG, sniffed from the bytes (a browser drop's name is not
/// trustworthy). A byte adapter over `svg_in::looks_like_svg`, capped at 512 bytes and
/// decoded lossily because the cap can split a multi-byte character.
pub(crate) fn looks_like_svg(bytes: &[u8]) -> bool {
    let head = &bytes[..bytes.len().min(512)];
    mastik_core::svg_in::looks_like_svg(&String::from_utf8_lossy(head))
}

/// The pictures inside imported SVG or PDF (`mastik_core::image::ImageSink`),
/// decoded where the import reads, for the decode cache once it lands
/// ([`crate::app::MastikApp::adopt_decoded`]), each under its
/// [`super::picture::content_hash`]. A GIF that moves has every frame decoded there
/// too, not on the frame it lands in.
#[derive(Default)]
pub(crate) struct Decoded(
    pub(crate)  Vec<(
        mastik_core::ImageId,
        mastik_core::peniko::ImageData,
        Option<std::sync::Arc<mastik_render::images::Motion>>,
    )>,
);

impl mastik_core::image::ImageSink for Decoded {
    fn place(
        &mut self,
        bytes: Vec<u8>,
        format: mastik_core::ImageFormat,
    ) -> Option<(mastik_core::ImageId, mastik_core::ImageEntry)> {
        // The bytes decide the format, as `picture::read_picture` does for `Pictures`:
        // the file's declared one answers only when the magic number says nothing.
        let format = super::picture::image_format_of(Some(format.extension()), &bytes)?;
        let id = super::picture::content_hash(&bytes);
        // The decode both proves the file drawable and supplies its size.
        let (w, h) = match self.0.iter().find(|(held, ..)| *held == id) {
            Some((_, data, _)) => (data.width, data.height),
            None => {
                let data = mastik_render::images::decode(&bytes, format).ok()?;
                let size = (data.width, data.height);
                let motion =
                    mastik_render::images::decode_frames(&bytes, format).map(std::sync::Arc::new);
                self.0.push((id.clone(), data, motion));
                size
            }
        };
        Some((
            id,
            mastik_core::ImageEntry {
                source: mastik_core::ImageSource::Embedded(bytes.into()),
                format,
                width: w,
                height: h,
            },
        ))
    }

    fn draw(
        &mut self,
        width: u32,
        height: u32,
        art: &[(mastik_core::kurbo::BezPath, mastik_core::peniko::Color)],
    ) -> Option<(mastik_core::ImageId, mastik_core::ImageEntry)> {
        self.place(art_png(width, height, art)?, mastik_core::ImageFormat::Png)
    }
}

/// Vector art rasterised on the CPU and encoded as a PNG: how an
/// `ImageSink::draw` makes its picture.
pub(crate) fn art_png(
    width: u32,
    height: u32,
    art: &[(mastik_core::kurbo::BezPath, mastik_core::peniko::Color)],
) -> Option<Vec<u8>> {
    let rgba = mastik_render::rasterize_paths(width, height, art)?;
    Some(mastik_export::png::encode_rgba8(&rgba, width, height))
}

/// SVG markup read into layers under `parent`, on any thread: the root group named
/// `name` when given, the pictures decoded into `images`.
/// [`crate::app::MastikApp::place_svg`] places and commits it.
pub(crate) fn read_svg(
    text: &str,
    ids: &mut mastik_core::IdSource,
    parent: NodeId,
    name: Option<&str>,
    images: &mut Decoded,
) -> Result<mastik_core::svg_in::Import, SvgImport> {
    let mut out = match mastik_core::svg_in::import(text, ids, parent, 0, Some(images)) {
        Ok(out) => out,
        Err(mastik_core::svg_in::SvgError::TooDeep) => return Err(SvgImport::TooDeep),
        Err(_) => return Err(SvgImport::Unreadable),
    };
    if out.shapes == 0 {
        return Err(SvgImport::Unreadable);
    }
    if let Some(name) = name
        && let Some(Operation::CreateNode { name: root, .. }) = root_op(&mut out.tx, out.root)
    {
        *root = Some(name.to_string());
    }
    Ok(out)
}

/// The operation creating `root` in `tx`.
pub(crate) fn root_op(tx: &mut Transaction, root: NodeId) -> Option<&mut Operation> {
    tx.0.iter_mut()
        .find(|op| matches!(op, Operation::CreateNode { id, .. } if *id == root))
}

/// A PDF read into one white frame per page under `parent`, on any thread
/// ([`read_pdf`]); [`crate::app::MastikApp::place_pdf`] places and commits it.
pub(crate) struct PdfRead {
    pub(crate) ops: Vec<Operation>,
    /// The frames, in page order, laid out in a row from the origin.
    pub(crate) frames: Vec<NodeId>,
    /// The row's extent.
    pub(crate) size: mastik_core::kurbo::Size,
    pub(crate) left_out: usize,
    pub(crate) shapes: usize,
    pub(crate) skipped: Vec<String>,
    pub(crate) approximated: Vec<String>,
}

/// Read a PDF (`mastik_export::pdf_in`) into one white frame per page, its size,
/// named `name` or, of several, "`name` — page N", side by side under `parent`.
/// A frame, not a group, so the page keeps its paper and its edge.
pub(crate) fn read_pdf(
    bytes: Vec<u8>,
    ids: &mut mastik_core::IdSource,
    parent: NodeId,
    name: &str,
    images: &mut Decoded,
) -> Result<PdfRead, SvgImport> {
    use mastik_export::pdf_in::PdfInError;
    // Drawn in a child process (`crate::reader`): a PDF that crashes hayro costs
    // the import, not the app.
    let pdf = match crate::reader::pdf(bytes) {
        Ok(Ok(pdf)) => pdf,
        Ok(Err(PdfInError::Encrypted)) => return Err(SvgImport::Locked),
        Ok(Err(PdfInError::Unreadable)) | Err(_) => return Err(SvgImport::Unreadable),
        Ok(Err(PdfInError::TooLarge)) => return Err(SvgImport::TooLarge),
    };
    place_pages(pdf, ids, parent, name, images)
}

/// [`read_pdf`]'s pages as frames. A page whose drawing will not read stays an
/// empty frame, so the numbering holds, and is reported; when no page reads at
/// all the file is refused rather than landing as blank paper.
fn place_pages(
    pdf: mastik_export::pdf_in::PdfImport,
    ids: &mut mastik_core::IdSource,
    parent: NodeId,
    name: &str,
    images: &mut Decoded,
) -> Result<PdfRead, SvgImport> {
    let pages = pdf.pages;
    let mut read = PdfRead {
        ops: Vec::new(),
        frames: Vec::new(),
        size: mastik_core::kurbo::Size::new(
            pages
                .iter()
                .map(|p| p.size.width + PDF_PAGE_GAP)
                .sum::<f64>()
                - PDF_PAGE_GAP,
            pages.iter().map(|p| p.size.height).fold(0.0, f64::max),
        ),
        left_out: pdf.left_out,
        shapes: 0,
        skipped: match pdf.too_large {
            0 => Vec::new(),
            1 => vec!["1 page too large to draw".to_owned()],
            n => vec![format!("{n} pages too large to draw")],
        },
        approximated: Vec::new(),
    };
    let mut x = 0.0;
    let mut unread = 0usize;
    for (i, page) in pages.iter().enumerate() {
        let frame = ids.mint();
        read.ops.push(Operation::CreateNode {
            id: frame,
            parent,
            index: i,
            kind: NodeKind::Artboard {
                size: page.size,
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, 0.0))),
            name: Some(match pages.len() {
                1 => name.to_string(),
                _ => format!("{name} — page {}", i + 1),
            }),
        });
        read.ops.push(Operation::SetFills {
            id: frame,
            fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                brush: mastik_core::Brush::Solid(Color::WHITE).into(),
                visible: true,
            }]),
        });
        x += page.size.width + PDF_PAGE_GAP;
        read.frames.push(frame);
        match mastik_core::svg_in::import(&page.svg, ids, frame, 0, Some(images)) {
            Ok(page) => {
                read.shapes += page.shapes;
                read.ops.extend(page.tx.0);
                read.skipped.extend(page.skipped);
                read.approximated.extend(page.approximated);
            }
            Err(_) => unread += 1,
        }
    }
    if unread > 0 && unread == pages.len() {
        return Err(SvgImport::Unreadable);
    }
    match unread {
        0 => {}
        1 => read.skipped.push("1 page too complex to read".to_owned()),
        n => read.skipped.push(format!("{n} pages too complex to read")),
    }
    Ok(read)
}

#[cfg(test)]
mod tests {
    use super::looks_like_svg;

    /// The drop door (bytes) and the paste door (a string) give one answer per file.
    /// The last two rows are this side's own 512-byte cap and lossy decode.
    ///
    /// flip: the old `text.starts_with("<svg") || (text.starts_with("<?xml") && text.contains("<svg"))` body over a giving-up `str::from_utf8` → fails at the first assertion
    #[test]
    fn the_drop_door_and_the_paste_door_agree_about_a_file() {
        assert!(looks_like_svg(
            br#"<!DOCTYPE svg PUBLIC "-//W3C//DTD SVG 1.1//EN" "">
<svg/>"#
        ));
        assert!(looks_like_svg(
            b"<!-- Generator: Adobe Illustrator -->\n<svg/>"
        ));
        assert!(looks_like_svg(b"<?xml version=\"1.0\"?>\n<svg/>"));
        assert!(
            !looks_like_svg(b"\xef\xbb\xbf<svg/>"),
            "a BOM is still refused"
        );
        assert!(!looks_like_svg(b"\x89PNG\r\n\x1a\n"));
        assert!(!looks_like_svg(b""));

        // The cap truncates rather than refusing: a split multi-byte character does not
        // make the file unreadable.
        let mut long = b"<!--".to_vec();
        long.extend(std::iter::repeat_n(b'x', 600));
        long.extend_from_slice(b"--><svg/>");
        assert!(
            !looks_like_svg(&long),
            "past the cap, and that is the cap's job"
        );
        let mut split = "<!-- é".repeat(90).into_bytes();
        split.extend_from_slice(b"--><svg/>");
        assert!(
            !looks_like_svg(&split),
            "no panic on a character cut in half"
        );
    }

    /// A PDF page whose drawing will not read is counted in the report, and a
    /// file none of whose pages read is refused, not placed as blank paper.
    /// flip: `place_pages` dropping the unread count → fails at "said".
    #[test]
    fn a_pdf_page_that_will_not_read_is_reported() {
        use super::{Decoded, SvgImport, place_pages};
        use mastik_export::pdf_in::{PdfImport, PdfPage};
        let good = r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"><rect width="5" height="5"/></svg>"#;
        let deep = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10">{}<rect width="5" height="5"/>{}</svg>"#,
            "<g>".repeat(200),
            "</g>".repeat(200)
        );
        let page = |svg: &str| PdfPage {
            svg: svg.to_owned(),
            size: mastik_core::kurbo::Size::new(10.0, 10.0),
        };
        let pdf = |pages| PdfImport {
            pages,
            left_out: 0,
            too_large: 0,
        };
        let mut ids = mastik_core::IdSource::new(0xD0C);
        let parent = ids.mint();
        let mut images = Decoded::default();
        let both = vec![page(good), page(&deep)];
        let read = place_pages(pdf(both), &mut ids, parent, "plan", &mut images)
            .ok()
            .expect("one page reads");
        assert_eq!(read.frames.len(), 2, "the numbering holds");
        assert_eq!(read.skipped, ["1 page too complex to read"], "said");
        let none = place_pages(
            pdf(vec![page(&deep)]),
            &mut ids,
            parent,
            "plan",
            &mut images,
        );
        assert!(matches!(none, Err(SvgImport::Unreadable)), "refused");
    }
}
