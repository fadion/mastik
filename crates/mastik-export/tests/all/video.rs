//! Video from a take: replayed frame by frame, encoded as GIF and MP4.

use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::peniko::Color;
use mastik_core::prototype::{Action, Reaction, Transition, Trigger};
use mastik_core::{
    Brush, Document, Fill, IdSource, Keyed, NodeId, NodeKind, Operation, Transaction,
    item::keyed_by_position,
};
use mastik_export::video::{
    Format, Options, VideoError, frame_count, frame_size, screen_size, video,
};
use mastik_play::{Input, Start, Take};

/// The replay's own actor.
const ACTOR: u64 = 0x91A7;

fn frame(doc: &mut Document, ids: &mut IdSource, page: NodeId, x: f64, rgb: [u8; 3]) -> NodeId {
    sized_frame(doc, ids, page, x, Size::new(40.0, 30.0), rgb)
}

fn sized_frame(
    doc: &mut Document,
    ids: &mut IdSource,
    page: NodeId,
    x: f64,
    size: Size,
    rgb: [u8; 3],
) -> NodeId {
    let id = ids.mint();
    doc.apply(&Transaction(vec![
        Operation::CreateNode {
            id,
            parent: page,
            index: doc.get(page).map_or(0, |p| p.children().len()),
            kind: NodeKind::Artboard {
                size,
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((x, 0.0))),
            name: Some("Screen".into()),
        },
        Operation::SetFills {
            id,
            fills: keyed_by_position([Fill {
                brush: Brush::Solid(Color::from_rgba8(rgb[0], rgb[1], rgb[2], 255)).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("a frame");
    id
}

/// A red frame whose click goes to a blue one at once, and a take that clicks
/// at 100 ms and ends at 200 ms.
fn red_to_blue() -> (Document, Take) {
    red_to_blue_of(Size::new(40.0, 30.0))
}

/// `red_to_blue` with the blue frame `blue` units in size.
fn red_to_blue_of(blue: Size) -> (Document, Take) {
    let mut ids = IdSource::new(0x7E57);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let a = frame(&mut doc, &mut ids, page, 0.0, [255, 0, 0]);
    let b = sized_frame(&mut doc, &mut ids, page, 100.0, blue, [0, 0, 255]);
    doc.apply(&Transaction(vec![Operation::SetReactions {
        id: a,
        reactions: vec![Keyed::new(
            ids.mint_item(),
            Reaction {
                trigger: Trigger::Click,
                actions: vec![Keyed::new(
                    ids.mint_item(),
                    Action::Navigate {
                        to: b,
                        transition: Transition::INSTANT,
                        keep_scroll: false,
                    },
                )],
            },
        )],
    }]))
    .expect("a link");
    let at = Point::new(10.0, 10.0);
    let take = Take {
        start: Start::Frame(a),
        inputs: vec![
            (100.0, Input::PointerMove(at)),
            (100.0, Input::PointerDown(at)),
            (100.0, Input::PointerUp(at)),
        ],
        length: 200.0,
    };
    (doc, take)
}

fn options(format: Format) -> Options {
    Options {
        format,
        fps: 10,
        scale: 1.0,
        clicks: false,
        device: false,
    }
}

fn is_red(p: &[u8]) -> bool {
    p[0] > 200 && p[1] < 60 && p[2] < 60
}

fn is_blue(p: &[u8]) -> bool {
    p[0] < 60 && p[1] < 60 && p[2] > 200
}

/// A GIF draws a frame at every tenth of a second from the start to the
/// take's end, red before the click and blue from it; the two blue ones are
/// one frame two tenths long.
///
/// flip: `video` drawing every frame at the start time → fails at "blue at the
/// end".
#[test]
fn a_take_becomes_a_gif() {
    let (doc, take) = red_to_blue();
    assert_eq!(frame_count(&take, 10), 3);
    let mut heard = Vec::new();
    let gif = video(
        &doc,
        &take,
        ACTOR,
        &options(Format::Gif),
        &mut |done, of| {
            heard.push((done, of));
            true
        },
    )
    .expect("a gif");
    assert_eq!(&gif[..6], b"GIF89a");
    assert_eq!(heard, vec![(1, 3), (2, 3), (3, 3)], "progress per frame");
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts.read_info(&gif[..]).expect("it reads back");
    let mut frames = Vec::new();
    while let Some(f) = decoder.read_next_frame().expect("a frame") {
        assert_eq!((f.width, f.height), (40, 30));
        frames.push((f.buffer.to_vec(), f.delay));
    }
    assert_eq!(frames.len(), 2);
    assert!(is_red(&frames[0].0[..4]), "red at the start");
    assert!(is_blue(&frames[1].0[..4]), "blue at the end");
    let delays: Vec<u16> = frames.iter().map(|(_, d)| *d).collect();
    assert_eq!(delays, vec![10, 20]);
}

/// Two seconds on which nothing moves are one GIF frame two seconds long,
/// however many frame times they span.
///
/// flip: `Sink::push` writing every frame → fails at "one frame".
#[test]
fn a_still_screen_is_one_gif_frame() {
    let (doc, mut take) = red_to_blue();
    take.inputs.clear();
    take.length = 2000.0;
    let options = Options {
        fps: 30,
        ..options(Format::Gif)
    };
    assert_eq!(frame_count(&take, 30), 61);
    let gif = video(&doc, &take, ACTOR, &options, &mut |_, _| true).expect("a gif");
    let frames = gif_frames(&gif);
    assert_eq!(frames.len(), 1, "one frame: {frames:?}");
    // 61 frame times at 30 fps run to 61/30 s.
    assert_eq!(frames[0].1, 203, "the delays add up to the frame times");
}

/// An MP4 holds one H.264 sample a frame at the frame rate, sized evenly, and
/// decodes back to red, then blue.
///
/// flip: `Sink::push` keeping no parameter sets → fails at "an mp4", which
/// `Sink::finish` refuses rather than let the muxer panic; `Sink::finish`
/// passing 1000 as the timescale → fails at the timescale.
#[test]
fn a_take_becomes_an_mp4() {
    let (doc, take) = red_to_blue();
    let mp4 = video(&doc, &take, ACTOR, &options(Format::Mp4), &mut |_, _| true).expect("an mp4");
    assert_eq!(&mp4[4..8], b"ftyp");
    let size = mp4.len() as u64;
    let mut reader =
        mp4::Mp4Reader::read_header(std::io::Cursor::new(mp4), size).expect("it reads back");
    let track = reader.tracks().get(&1).expect("a video track");
    assert_eq!((track.width(), track.height()), (40, 30));
    let (sps, pps) = (
        track.sequence_parameter_set().unwrap().to_vec(),
        track.picture_parameter_set().unwrap().to_vec(),
    );
    assert_eq!(reader.sample_count(1).unwrap(), 3);
    // One tick a frame in a timescale of the frame rate, so the three frames
    // play for 300 ms.
    assert_eq!(track.timescale(), 10, "the timescale is the frame rate");
    assert_eq!(
        track.duration(),
        std::time::Duration::from_millis(300),
        "the track lasts its frames"
    );
    let ticks: Vec<u32> = (1..=3)
        .map(|i| reader.read_sample(1, i).unwrap().unwrap().duration)
        .collect();
    assert_eq!(ticks, [1, 1, 1], "each sample one tick");
    let mut decoder = openh264::decoder::Decoder::new().expect("a decoder");
    let annex_b = |nal: &[u8]| [&[0, 0, 0, 1][..], nal].concat();
    let mut packet = [annex_b(&sps), annex_b(&pps)].concat();
    let mut colours = Vec::new();
    for i in 1..=3 {
        let sample = reader.read_sample(1, i).unwrap().expect("a sample");
        let mut rest = &sample.bytes[..];
        while rest.len() > 4 {
            let n = u32::from_be_bytes([rest[0], rest[1], rest[2], rest[3]]) as usize;
            packet.extend(annex_b(&rest[4..4 + n]));
            rest = &rest[4 + n..];
        }
        let yuv = decoder
            .decode(&packet)
            .expect("decodes")
            .expect("a picture each sample");
        let mut rgb = vec![0u8; 40 * 30 * 3];
        yuv.write_rgb8(&mut rgb);
        colours.push(rgb[..3].to_vec());
        packet.clear();
    }
    assert!(is_red(&colours[0]), "red at the start: {colours:?}");
    assert!(is_blue(&colours[2]), "blue at the end: {colours:?}");
}

/// Every GIF frame's size and delay.
fn gif_frames(gif: &[u8]) -> Vec<((u16, u16), u16)> {
    let mut decoder = gif::DecodeOptions::new()
        .read_info(gif)
        .expect("it reads back");
    let mut out = Vec::new();
    while let Some(f) = decoder.read_next_frame().expect("a frame") {
        out.push(((f.width, f.height), f.delay));
    }
    out
}

/// A take that moves to a screen too wide for its scale keeps the first
/// screen's scale: every frame, bezel included, is the first one's size.
///
/// flip: `draw` taking each frame's scale from its own screen → fails at "one
/// size".
#[test]
fn a_wider_screen_later_keeps_the_first_scale() {
    let (doc, take) = red_to_blue_of(Size::new(2000.0, 30.0));
    let options = Options {
        scale: 3.0,
        device: true,
        ..options(Format::Gif)
    };
    let gif = video(&doc, &take, ACTOR, &options, &mut |_, _| true).expect("a gif");
    let sizes: Vec<(u16, u16)> = gif_frames(&gif).iter().map(|(s, _)| *s).collect();
    // 40 × 30 at 3, with a bezel of 14 at 3 on each side.
    assert!(sizes.len() >= 2, "the take reaches the wide screen");
    assert!(
        sizes.iter().all(|s| *s == (204, 174)),
        "one size: {sizes:?}"
    );
}

/// `red_to_blue` with the blue screen filled by a 10 fps video: green, then
/// yellow, then magenta for the rest of its second.
fn red_to_video() -> (Document, Take) {
    let (mut doc, mut take) = red_to_blue();
    take.length = 300.0;
    let page = doc.first_page();
    let blue = doc.get(page).expect("the page").children()[1];
    let mut colours = vec![[255, 0, 255]; 10];
    colours[0] = [0, 200, 0];
    colours[1] = [255, 255, 0];
    let clip = mastik_export::media::clip::solid((40, 30), 10, &colours).expect("a clip");
    let video = mastik_core::ImageId("v".into());
    doc.apply(&Transaction(vec![
        Operation::AddImage {
            id: video.clone(),
            entry: mastik_core::ImageEntry {
                source: mastik_core::ImageSource::Embedded(clip.into()),
                format: mastik_core::ImageFormat::Mp4,
                width: 40,
                height: 30,
            },
        },
        Operation::SetFills {
            id: blue,
            fills: keyed_by_position([Fill {
                brush: mastik_core::image::image_brush(video).into(),
                visible: true,
            }]),
        },
    ]))
    .expect("a video fill");
    (doc, take)
}

/// A video in a take plays on the take's clock: the screen it fills comes on
/// at 100 ms showing the video's frame at 100 ms, not its first, and the next
/// frame time shows the frame after.
///
/// flip: `draw_on_clock` never calling `catch_up_videos` → fails at "the
/// clock's frame as it comes on"; without its `set_time` → fails at the frame
/// count, the video standing at its poster. The frames asked in `set_time` are
/// only a saving: the catch-up would draw them too.
#[test]
fn a_video_in_a_take_plays_on_the_take_clock() {
    let (doc, take) = red_to_video();
    let gif = video(&doc, &take, ACTOR, &options(Format::Gif), &mut |_, _| true).expect("a gif");
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts.read_info(&gif[..]).expect("it reads back");
    let mut frames = Vec::new();
    while let Some(f) = decoder.read_next_frame().expect("a frame") {
        frames.push(f.buffer[..4].to_vec());
    }
    let yellow = |p: &[u8]| p[0] > 200 && p[1] > 200 && p[2] < 80;
    let magenta = |p: &[u8]| p[0] > 200 && p[1] < 80 && p[2] > 200;
    // Four frame times; the codec's noise may keep the last two apart.
    assert!(frames.len() >= 3, "{frames:?}");
    assert!(is_red(&frames[0]), "red at the start: {frames:?}");
    assert!(
        yellow(&frames[1]),
        "the clock's frame as it comes on: {frames:?}"
    );
    assert!(magenta(&frames[2]), "the next frame after: {frames:?}");
}

/// Answering `false` from the progress stops the video.
#[test]
fn a_video_can_be_stopped() {
    let (doc, take) = red_to_blue();
    let out = video(&doc, &take, ACTOR, &options(Format::Gif), &mut |done, _| {
        done < 2
    });
    assert!(matches!(out, Err(VideoError::Cancelled)));
}

/// The size the export card shows (`frame_size`) is the size of the frames the
/// written file holds: GIF and MP4, with and without the device, for a screen
/// of odd pixel sizes and one whose scale the side cap lowers.
///
/// flip: `frame_size` without its MP4 even cut → fails at the MP4 arm of the
/// odd screen; `scale_for` without `MP4_SIDES` → fails at "a video", OpenH264
/// refusing the 4096-wide frame.
#[test]
fn the_card_size_is_the_written_frame_size() {
    for (size, scale) in [(Size::new(41.0, 31.0), 1.0), (Size::new(2000.0, 31.0), 3.0)] {
        let mut ids = IdSource::new(0x7E57);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let a = sized_frame(&mut doc, &mut ids, page, 0.0, size, [255, 0, 0]);
        let take = Take {
            start: Start::Frame(a),
            inputs: Vec::new(),
            length: 100.0,
        };
        let screen = screen_size(&doc, &take, ACTOR).expect("a screen");
        for format in [Format::Gif, Format::Mp4] {
            for device in [false, true] {
                let options = Options {
                    scale,
                    device,
                    ..options(format)
                };
                let shown = frame_size(&options, screen);
                let file = video(&doc, &take, ACTOR, &options, &mut |_, _| true).expect("a video");
                let written = match format {
                    Format::Gif => {
                        let (s, _) = gif_frames(&file)[0];
                        (u32::from(s.0), u32::from(s.1))
                    }
                    Format::Mp4 => {
                        let n = file.len() as u64;
                        let reader = mp4::Mp4Reader::read_header(std::io::Cursor::new(file), n)
                            .expect("it reads back");
                        let track = reader.tracks().get(&1).expect("a video track");
                        (u32::from(track.width()), u32::from(track.height()))
                    }
                };
                assert_eq!(
                    shown, written,
                    "{size:?} at {scale}, {format:?}, device {device}"
                );
            }
        }
    }
}
