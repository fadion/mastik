//! The browser player's video slots (`crates/mastik-web/src/video.rs`), tested
//! here: `mastik-web` is its own workspace and builds only for the page, and
//! the file uses no browser API.

#[path = "../../../mastik-web/src/video.rs"]
#[expect(
    dead_code,
    reason = "the page's own calls (stills, ids, bytes) are not this test's"
)]
mod video;

use mastik_core::{
    Document, IdSource, ImageEntry, ImageFormat, ImageId, ImageSource, Operation, Transaction,
};
use std::sync::Arc;

/// A document holding one video, `bytes` its file, as a fresh copy each call.
fn with_video(bytes: &[u8]) -> Document {
    let mut ids = IdSource::new(0x7E1);
    let mut doc = Document::new(ids.mint());
    doc.apply(&Transaction(vec![Operation::AddImage {
        id: ImageId("clip".into()),
        entry: ImageEntry {
            source: ImageSource::Embedded(Arc::from(bytes)),
            format: ImageFormat::Mp4,
            width: 2,
            height: 2,
        },
    }]))
    .expect("a video");
    doc
}

/// A video kept across a re-read keeps its slot, so the feed the store opened
/// before still takes the frames the page brings after, and still asks for
/// them; a frame of the wrong length is not taken.
/// flip: `Videos::read` minting a fresh slot for every video → fails at "the
/// ask is heard".
#[test]
fn a_video_kept_across_a_reread_keeps_its_feed() {
    let bytes = b"an mp4 the page decodes".to_vec();
    let videos = video::Videos::default();
    videos.read(&with_video(&bytes));
    let mut feed = videos
        .codec()
        .open(Arc::from(bytes.as_slice()))
        .expect("the codec knows the bytes");
    assert!(videos.bring("clip", 2, 2, vec![1; 16]));
    assert!(feed.take().is_some(), "the feed takes the page's frame");

    // The mirrored edit's re-read: the same video, its bytes a new copy.
    videos.read(&with_video(&bytes));
    feed.want(0.0);
    assert_eq!(
        videos.wanted(),
        vec!["clip".to_string()],
        "the ask is heard"
    );
    assert!(videos.bring("clip", 2, 2, vec![2; 16]));
    assert!(feed.take().is_some(), "the old feed takes the new frame");

    assert!(!videos.bring("clip", 2, 2, vec![0; 15]), "a short frame");
}
