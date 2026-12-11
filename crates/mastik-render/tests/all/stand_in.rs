//! A stand-in picture — pixels the store holds under an id the document's
//! table never carries, as the retouch mode's live picture is — is framed
//! over its layer's box like the picture it stands in for.

use mastik_core::kurbo::{Rect, RoundedRectRadii, Size};
use mastik_core::peniko::{Blob, ImageAlphaType, ImageData, ImageFormat};
use mastik_core::{
    Document, Fill, IdSource, ImageId, NodeKind, Operation, Resolved, Transaction,
    image::image_brush, item::keyed_by_position,
};
use mastik_render::{ImageStore, VelloCpuRenderer, Viewport};

/// A 4 × 2 stand-in, its top-left pixel red and the rest blue, filling a
/// 40 × 20 rect: world (5, 5) is source (0.5, 0.5), red; world (15, 5) is
/// source (1.5, 0.5), blue. Flip: `framing_of` reading only the document's
/// table → unframed, world (5, 5) samples past the picture's edge, blue.
#[test]
fn a_stand_in_is_framed_over_its_box() {
    assert_framed(|images, id, data| images.stand_in(id, data));
}

/// A picture adopted for a placement whose `AddImage` is still only previewed
/// is framed the same way, so the Image tool's drag shows what its release
/// commits. Flip: `ImageStore::held_size` answering only stand-ins → fails at
/// "source (0, 0) at (5, 5)".
#[test]
fn a_placed_picture_not_yet_in_the_table_is_framed_over_its_box() {
    assert_framed(|images, id, data| images.adopt(id, data));
}

/// Renders a rect filled with a 4 × 2 picture the document's table lacks,
/// held in the store by `hold`, and asserts it is framed over the rect.
fn assert_framed(hold: impl FnOnce(&mut ImageStore, &ImageId, ImageData)) {
    let mut ids = IdSource::new(5);
    let mut doc = Document::new(ids.mint());
    let page = doc.first_page();
    let rect = ids.mint();
    let id = ImageId("retouch:picture:1".into());
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id: rect,
            parent: page,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(40.0, 20.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        },
        Operation::SetFills {
            id: rect,
            fills: keyed_by_position([Fill {
                brush: image_brush(id.clone()).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("the fixture builds");
    assert!(doc.image(&id).is_none(), "the fixture: the table lacks it");

    let mut px = Vec::new();
    for i in 0..8 {
        px.extend_from_slice(if i == 0 {
            &[255, 0, 0, 255]
        } else {
            &[0, 0, 255, 255]
        });
    }
    let mut images = ImageStore::new();
    hold(
        &mut images,
        &id,
        ImageData {
            data: Blob::new(std::sync::Arc::new(px)),
            format: ImageFormat::Rgba8,
            alpha_type: ImageAlphaType::Alpha,
            width: 4,
            height: 2,
        },
    );

    let res = Resolved::rebuild(&doc);
    let vp = Viewport {
        view: Rect::new(0.0, 0.0, 40.0, 20.0),
        pixel_size: (40, 20),
    };
    let (rgba, ..) = VelloCpuRenderer::new().render_to_rgba(&doc, &res, &vp, &images, page);
    let at = |x: usize, y: usize| {
        let i = (y * 40 + x) * 4;
        [rgba[i], rgba[i + 1], rgba[i + 2], rgba[i + 3]]
    };
    let (red, blue) = (at(5, 5), at(15, 5));
    assert!(
        red[0] > 200 && red[2] < 50,
        "source (0, 0) at (5, 5): {red:?}"
    );
    assert!(
        blue[2] > 200 && blue[0] < 50,
        "source (1, 0) at (15, 5): {blue:?}"
    );
}
