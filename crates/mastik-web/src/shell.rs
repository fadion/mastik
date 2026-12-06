//! The page's arithmetic, apart from the browser so it builds and is tested on the
//! desktop (`mastik-export`'s `tests/all/web_shell.rs` includes this file): where the
//! screen goes under a *Scaling*, how a pointer maps back into screen space, how
//! a browser key is named the way a key trigger names it, where play opens, what
//! a notice says, and inspect mode's pick and measures.

use mastik_core::kurbo::{Point, Rect, Size, Vec2};
use mastik_core::measure;
use mastik_core::prototype::{FlowRef, Scaling};
use mastik_core::{Document, NodeId, NodeKind, subtree_nodes};
use mastik_play::{Notice, Start};

/// Every flow in the document, in page order, with its name.
pub fn flows(doc: &Document) -> Vec<(FlowRef, String)> {
    doc.pages()
        .iter()
        .flat_map(|p| {
            p.flows.iter().map(|f| {
                let r = FlowRef {
                    page: p.id,
                    flow: f.id,
                };
                (r, f.value.name.clone())
            })
        })
        .collect()
}

/// The first page's first frame, where a file with no flow opens.
pub fn first_frame(doc: &Document) -> Option<NodeId> {
    let page = doc.first_page();
    doc.get(page)?.children().iter().copied().find(|c| {
        doc.get(*c)
            .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
    })
}

/// Where play opens: frame `asked` (a frame's id; a mirrored page's) when the
/// document holds that frame, else the export's opening flow among `flows`, else
/// the first flow, else the first page's first frame. With it, the index in
/// `flows` of the flow playing, none when a frame was asked. `None` when the
/// document has no frame to open.
pub fn opening(
    doc: &Document,
    flows: &[(FlowRef, String)],
    asked: &str,
) -> Option<(Start, Option<usize>)> {
    let opens = doc.play_export().opens;
    let flow = flows
        .iter()
        .position(|(r, _)| Some(*r) == opens)
        .or((!flows.is_empty()).then_some(0));
    let asked = NodeId::from_wire(asked).filter(|id| {
        doc.get(*id)
            .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
    });
    match (asked, flow) {
        (Some(f), _) => Some((Start::Frame(f), None)),
        (None, Some(i)) => Some((Start::Flow(flows[i].0), Some(i))),
        (None, None) => Some((Start::Frame(first_frame(doc)?), None)),
    }
}

/// The device frame's bezel round the screen, in screen units.
pub const BEZEL: f64 = 14.0;

/// The gap a fitted device frame keeps from the window's edges, in CSS pixels.
pub const MARGIN: f64 = 24.0;

/// A screen whose shorter side is under this many units is a phone's, drawn with
/// a phone's rounder corners; at or over it, a tablet's.
const PHONE_SIDE: f64 = 600.0;

/// Where the page puts the screen, all in CSS pixels but `scale`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// CSS pixels per screen unit.
    pub scale: f64,
    /// The scrolling stage's size: the room, grown to hold a screen larger than
    /// it, so the page scrolls to the rest.
    pub stage: Size,
    /// The screen's top-left within the stage.
    pub at: Point,
    /// The screen's size.
    pub screen: Size,
    /// The device frame's bezel; 0 with none.
    pub bezel: f64,
    /// The screen's corner radius; 0 with no device frame.
    pub radius: f64,
}

/// Place a `screen` (screen units) in a `room` (CSS pixels) by `scaling`, inside
/// a device frame when `device`. *Fit* shows the whole device, larger or smaller
/// than life; *Actual size* is one CSS pixel a unit; *Fill width* fits the
/// width and lets the height run on, for the stage to scroll.
pub fn place(scaling: Scaling, screen: Size, room: Size, device: bool) -> Placement {
    let bezel = if device { BEZEL } else { 0.0 };
    let outer = Size::new(screen.width + 2.0 * bezel, screen.height + 2.0 * bezel);
    let margin = if device { MARGIN } else { 0.0 };
    let avail = Size::new(
        (room.width - 2.0 * margin).max(1.0),
        (room.height - 2.0 * margin).max(1.0),
    );
    let w = outer.width.max(1.0);
    let h = outer.height.max(1.0);
    let scale = match scaling {
        // Laid out at the room, a screen with no device fits it one to one;
        // a device's size is fitted.
        Scaling::Fit | Scaling::Responsive => (avail.width / w).min(avail.height / h),
        Scaling::ActualSize => 1.0,
        Scaling::FillWidth => avail.width / w,
    };
    let drawn = Size::new(outer.width * scale, outer.height * scale);
    let stage = Size::new(
        room.width.max(drawn.width + 2.0 * margin),
        room.height.max(drawn.height + 2.0 * margin),
    );
    let at = Point::new(
        ((stage.width - drawn.width) / 2.0 + bezel * scale).round(),
        ((stage.height - drawn.height) / 2.0 + bezel * scale).round(),
    );
    let radius = match device {
        false => 0.0,
        true if screen.width.min(screen.height) < PHONE_SIDE => 40.0 * scale,
        true => 18.0 * scale,
    };
    Placement {
        scale,
        stage,
        at,
        screen: Size::new(screen.width * scale, screen.height * scale),
        bezel: bezel * scale,
        radius,
    }
}

/// A point on the screen canvas, in CSS pixels from its top-left, in screen space.
pub fn to_screen(css: Point, scale: f64) -> Point {
    let s = if scale > 0.0 { scale } else { 1.0 };
    Point::new(css.x / s, css.y / s)
}

/// A wheel event's delta in screen units, positive into the content. `mode` is
/// the DOM's `deltaMode`: pixels (0), lines (1) or pages (2), a page being
/// `page` CSS pixels tall.
pub fn wheel_delta(dx: f64, dy: f64, mode: u32, scale: f64, page: f64) -> Vec2 {
    let unit = match mode {
        1 => 16.0,
        2 => page.max(1.0),
        _ => 1.0,
    };
    let s = if scale > 0.0 { scale } else { 1.0 };
    Vec2::new(dx * unit / s, dy * unit / s)
}

/// A DOM `KeyboardEvent.key` as a key trigger names it (egui's `Key::name`:
/// `"A"`, `"Space"`, `"Left"`, `"Comma"`), or `None` for a key a trigger never
/// names: a modifier alone, a dead key, a key the browser cannot name.
pub fn key_name(key: &str) -> Option<String> {
    let named = match key {
        "ArrowDown" => "Down",
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        " " => "Space",
        ":" => "Colon",
        "," => "Comma",
        "-" => "Minus",
        "." => "Period",
        "+" => "Plus",
        "=" => "Equals",
        ";" => "Semicolon",
        "\\" => "Backslash",
        "/" => "Slash",
        "|" => "Pipe",
        "?" => "Questionmark",
        "!" => "Exclamationmark",
        "[" => "OpenBracket",
        "]" => "CloseBracket",
        "{" => "OpenCurlyBracket",
        "}" => "CloseCurlyBracket",
        "`" => "Backtick",
        "'" => "Quote",
        "Escape" | "Tab" | "Backspace" | "Enter" | "Insert" | "Delete" | "Home" | "End"
        | "PageUp" | "PageDown" | "Copy" | "Cut" | "Paste" => key,
        _ => {
            let mut chars = key.chars();
            return match (chars.next(), chars.next()) {
                (Some(c), None) if c.is_ascii_alphanumeric() => Some(c.to_ascii_uppercase().into()),
                (Some('F'), Some(_))
                    if key[1..].parse::<u8>().is_ok_and(|n| (1..=35).contains(&n)) =>
                {
                    Some(key.into())
                }
                _ => None,
            };
        }
    };
    Some(named.into())
}

/// What play's notice says, a sentence; a first character `!` marks one the
/// viewer is shown, the rest go to the console.
pub fn notice_text(n: Notice) -> String {
    match n {
        Notice::ScriptsOff => "!Scripts do not run in an exported prototype".into(),
        Notice::Script { name, message } => format!("Script {name} failed: {message}"),
        Notice::ScriptNeedsInput { name } => {
            format!("Script {name} asks for input, which an action cannot give")
        }
        Notice::Loop => "Reactions set each other off too deep; the chain was cut".into(),
        Notice::Missing { .. } => "An action's target is not there; it was skipped".into(),
        Notice::Expression { error, .. } => format!("An expression failed: {error}"),
        Notice::Fallback(f) => format!("Play fell back: {f:?}"),
        Notice::ScrollFrameGone { .. } => {
            "A scroll trigger watches a frame that is gone; it never fires".into()
        }
        Notice::TableFull { table, .. } => {
            let n = mastik_core::chart::MAX_ROWS;
            format!(
                "Skipped Add row: {table} holds {},{:03} rows, the most a table can",
                n / 1000,
                n % 1000
            )
        }
    }
}

/// The topmost layer of `frame` (the frame itself under its children) whose box,
/// by `rect`, holds `at`, leaving out a layer hidden itself or under a hidden
/// parent: inspect mode's pick.
pub fn topmost(
    doc: &Document,
    frame: NodeId,
    at: Point,
    rect: impl Fn(NodeId) -> Option<Rect>,
) -> Option<NodeId> {
    let hidden = |id: NodeId| doc.get(id).is_none_or(|n| !n.visible());
    let mut hit = None;
    for id in subtree_nodes(doc, &[frame]) {
        let shown = !std::iter::successors(Some(id), |n| doc.get(*n)?.parent())
            .take_while(|n| *n != frame)
            .any(hidden);
        if shown && rect(id).is_some_and(|r| r.contains(at)) {
            hit = Some(id);
        }
    }
    hit
}

/// The distances between boxes `a` and `b` as the canvas's `Alt` measure quotes
/// them, at `scale` CSS pixels per screen unit: each `"h"` or `"v"` (the line's
/// direction), where it sits, where it runs from and to, and its label, joined
/// by `|`.
pub fn measure_lines(a: Rect, b: Rect, scale: f64) -> Vec<String> {
    measure::between(a, b)
        .into_iter()
        .map(|m| {
            let axis = match m.axis {
                measure::Axis::Horizontal => "h",
                measure::Axis::Vertical => "v",
            };
            let label = measure::label(m.distance());
            format!(
                "{axis}|{}|{}|{}|{label}",
                m.at * scale,
                m.from * scale,
                m.to * scale
            )
        })
        .collect()
}

/// The device pixels per screen unit to draw a `screen` at: `scale`, lowered so
/// neither side of the drawing passes `side` pixels (WebGPU's texture limit) and
/// its area stays within `area` (Mobile Safari's canvas cap). Lowering costs only
/// sharpness; past either limit the canvas draws nothing at all.
///
/// The limits hold for the sides as `viewport` rounds them: each side may round
/// up by half a pixel, so the area cap solves `(w·s + ½)(h·s + ½) ≤ area`.
pub fn draw_scale(screen: Size, scale: f64, side: u32, area: f64) -> f64 {
    let (w, h) = (screen.width.max(1.0), screen.height.max(1.0));
    let side = f64::from(side);
    let (a, b, c) = (w * h, (w + h) / 2.0, 0.25 - area);
    let within_area = (-b + (b * b - 4.0 * a * c).sqrt()) / (2.0 * a);
    scale.min(side / w).min(side / h).min(within_area)
}

/// The 2D canvas's limits: Chrome's and Firefox's longest side, and Mobile
/// Safari's largest area, past which the canvas stays blank.
pub const CANVAS_SIDE: u32 = 32_767;
pub const CANVAS_AREA: f64 = 16_777_216.0;

/// The device pixels per CSS pixel of the hints canvas, which the page sizes
/// as the placed screen (`p.screen`, CSS pixels) times this: `dpr`, lowered so
/// the canvas stays within the 2D canvas's limits.
pub fn hint_density(p: &Placement, dpr: f64) -> f64 {
    draw_scale(p.screen, dpr.max(0.1), CANVAS_SIDE, CANVAS_AREA)
}

/// The share of the room a drawn window reaches past what shows, each way, while
/// nothing in play moves.
pub const OVERSCAN: f64 = 0.25;

/// [`OVERSCAN`] while play moves and every frame is drawn anyway: enough to
/// cover the stage's scroll between reading it and the paint, about 50 CSS
/// pixels on a phone's room, against a fling's 30 or so a frame.
pub const MOVING_OVERSCAN: f64 = 0.0625;

/// The part of `p`'s screen the page draws, in CSS pixels from the screen's
/// top-left: the room grown by `overscan` of itself each way, centred on what a
/// `room` scrolled to `scroll` shows and held to the screen, on whole device
/// pixels at `dpr`. `None` when none of the screen shows.
///
/// `last`, the window drawn before, is kept while it is this size and still
/// holds what shows with half the overscan to spare, so a scroll moves the
/// window in steps of about half the overscan: each step one size, its pixels
/// shifted and only the strip it uncovers drawn. A screen that fits the room is
/// drawn whole, so a frame's cost is the room's, never a tall screen's.
pub fn window(
    p: &Placement,
    room: Size,
    scroll: Vec2,
    dpr: f64,
    overscan: f64,
    last: Option<Rect>,
) -> Option<Rect> {
    let screen = Rect::from_origin_size(Point::ZERO, p.screen);
    let view = Rect::from_origin_size(scroll.to_point(), room) - p.at.to_vec2();
    let shows = view.intersect(screen);
    if shows.width() <= 0.0 || shows.height() <= 0.0 {
        return None;
    }
    let d = dpr.max(0.1);
    let (x0, x1) = span(
        view.x0,
        view.x1,
        p.screen.width,
        room.width * (1.0 + 2.0 * overscan),
        d,
    );
    let (y0, y1) = span(
        view.y0,
        view.y1,
        p.screen.height,
        room.height * (1.0 + 2.0 * overscan),
        d,
    );
    let fresh = Rect::new(x0, y0, x1, y1);
    let spare = shows
        .inflate(room.width * overscan / 2.0, room.height * overscan / 2.0)
        .intersect(screen);
    match last {
        Some(l) if l.size() == fresh.size() && l.contains_rect(spare) => Some(l),
        _ => Some(fresh),
    }
}

/// One axis of [`window`]: `len` round the centre of `view0..view1`, held to
/// `0..screen`, its length and start on whole device pixels at `d`. The whole
/// screen when `len` reaches it; at the far end it may pass the screen by less
/// than a device pixel, so its start stays on the grid.
fn span(view0: f64, view1: f64, screen: f64, len: f64, d: f64) -> (f64, f64) {
    let len = (len * d).ceil() / d;
    if len >= screen {
        return (0.0, screen);
    }
    let start = ((view0 + view1 - len) / 2.0).clamp(0.0, screen - len);
    let start = match start >= screen - len {
        true => ((screen - len) * d).ceil() / d,
        false => (start * d).floor() / d,
    };
    (start, start + len)
}

/// How a frame brings the canvas to its window: see [`redraw`].
#[derive(Debug, PartialEq, Eq)]
pub enum Redraw {
    /// The canvas already holds it.
    Keep,
    /// Shift the canvas's pixels by this many device rows (down when
    /// positive) and draw the strip they uncover.
    Shift(i64),
    /// Draw the whole window.
    Whole,
}

/// How to bring the canvas from `was`, the window it holds, to `window`, both
/// in CSS pixels. `kept`: it still holds this picture at this pixel size;
/// `native`: it is drawn at the device's `dpr`, so shifted pixels land on the
/// new grid; `rows`: its device rows. An unmoved window is kept at any density.
pub fn redraw(
    kept: bool,
    was: Option<Rect>,
    window: Rect,
    native: bool,
    dpr: f64,
    rows: u32,
) -> Redraw {
    let Some(was) = was.filter(|_| kept) else {
        return Redraw::Whole;
    };
    if was == window {
        return Redraw::Keep;
    }
    if !native || (was.x0, was.x1) != (window.x0, window.x1) {
        return Redraw::Whole;
    }
    match ((window.y0 - was.y0) * dpr).round() as i64 {
        0 => Redraw::Keep,
        n if n.unsigned_abs() < u64::from(rows) => Redraw::Shift(n),
        _ => Redraw::Whole,
    }
}

/// The text a DOM key types into a focused field: one printable character, or
/// `None` for a named key (`"Enter"`, `"Backspace"`).
pub fn typed(key: &str) -> Option<&str> {
    let mut chars = key.chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) if !c.is_control() => Some(key),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHONE: Size = Size::new(390.0, 844.0);

    /// Fit with no device fills the room's tighter side and centres the other.
    #[test]
    fn fit_fills_the_tighter_side_and_centres_the_other() {
        let p = place(Scaling::Fit, PHONE, Size::new(1000.0, 422.0), false);
        assert_eq!(p.scale, 0.5);
        assert_eq!(p.screen, Size::new(195.0, 422.0));
        assert_eq!(p.at, Point::new(403.0, 0.0));
        assert_eq!(p.stage, Size::new(1000.0, 422.0));
        assert_eq!((p.bezel, p.radius), (0.0, 0.0));
    }

    /// Fit grows a small screen to the room as well as shrinking a large one.
    #[test]
    fn fit_grows_a_small_screen() {
        let p = place(
            Scaling::Fit,
            Size::new(100.0, 50.0),
            Size::new(400.0, 400.0),
            false,
        );
        assert_eq!(p.scale, 4.0);
    }

    /// The device frame's bezel and margin come out of the room before fitting,
    /// and the screen sits inside the bezel.
    #[test]
    fn a_device_frame_fits_the_whole_device() {
        let room = Size::new(2000.0, 844.0 + 2.0 * BEZEL + 2.0 * MARGIN);
        let p = place(Scaling::Fit, PHONE, room, true);
        assert_eq!(p.scale, 1.0);
        assert_eq!(p.bezel, BEZEL);
        assert_eq!(p.at.y, MARGIN + BEZEL);
        assert_eq!(p.radius, 40.0, "a phone's corners");
        let tablet = place(Scaling::Fit, Size::new(820.0, 1180.0), room, true);
        assert!(
            tablet.radius < 18.0 && tablet.radius > 0.0,
            "a tablet's corners, scaled"
        );
    }

    /// Actual size never scales, and a screen larger than the room grows the
    /// stage so the page scrolls to the rest.
    #[test]
    fn actual_size_grows_the_stage_past_the_room() {
        let p = place(Scaling::ActualSize, PHONE, Size::new(300.0, 500.0), false);
        assert_eq!(p.scale, 1.0);
        assert_eq!(p.stage, PHONE);
        assert_eq!(p.at, Point::ZERO);
    }

    /// Fill width fits the width and lets a tall screen run on below the room.
    #[test]
    fn fill_width_runs_the_height_on() {
        let p = place(Scaling::FillWidth, PHONE, Size::new(780.0, 600.0), false);
        assert_eq!(p.scale, 2.0);
        assert_eq!(p.stage, Size::new(780.0, 1688.0));
        assert_eq!(p.at, Point::ZERO);
    }

    /// A tall screen is drawn only round what the room shows, one size wherever
    /// it is, kept while a small scroll stays inside it with room to spare and
    /// moved by a longer one; with no overscan it is what shows, and while play
    /// moves a fling's frame of lag past it. A screen that fits is drawn whole,
    /// and one scrolled out of view not at all.
    ///
    /// flip: `window` answering the whole screen → fails at "the room's part";
    /// `span` leaving its start off the grid and snapping its end → fails at
    /// "one size"; `MOVING_OVERSCAN` at 0 → fails at "a fling's frame of lag".
    #[test]
    fn a_tall_screen_is_drawn_round_what_shows() {
        let room = Size::new(390.0, 844.0);
        let tall = place(Scaling::FillWidth, Size::new(390.0, 3800.0), room, false);
        let at = |y: f64, last| window(&tall, room, Vec2::new(0.0, y), 3.0, OVERSCAN, last);
        let w = at(1000.0, None).expect("shows");
        // 844 tall, a quarter of the room above and below.
        assert_eq!(w, Rect::new(0.0, 789.0, 390.0, 2055.0), "the room's part");
        assert_eq!(at(1100.0, Some(w)), Some(w), "a small scroll keeps it");
        let moved = at(1400.0, Some(w)).expect("shows");
        assert!(moved != w && moved.contains_rect(Rect::new(0.0, 1400.0, 390.0, 2244.0)));
        assert_eq!(
            at(0.0, None),
            Some(Rect::new(0.0, 0.0, 390.0, 1266.0)),
            "held to the screen's top"
        );
        let end = at(2956.0, None).expect("shows");
        assert!(
            end.y1 >= 3800.0 && end.y1 - 3800.0 < 1.0 / 3.0,
            "the end: {end:?}"
        );
        for y in [0.0, 333.3, 1000.1, 1400.0, 2956.0] {
            let s = at(y, None).expect("shows").size();
            assert!((s.height - 1266.0).abs() < 1e-9, "one size at {y}: {s:?}");
        }
        let still = window(&tall, room, Vec2::new(0.0, 1000.0), 3.0, 0.0, None);
        assert_eq!(
            still,
            Some(Rect::new(0.0, 1000.0, 390.0, 1844.0)),
            "what shows"
        );
        // While play moves, a fling's scroll between the read and the paint.
        let moving = window(
            &tall,
            room,
            Vec2::new(0.0, 1000.0),
            3.0,
            MOVING_OVERSCAN,
            None,
        );
        assert!(
            moving.is_some_and(|m| m.contains_rect(Rect::new(0.0, 960.0, 390.0, 1884.0))),
            "a fling's frame of lag: {moving:?}"
        );

        // Off a whole device pixel, its start falls back onto one.
        let w = at(1000.1, None).expect("shows");
        assert!(
            ((w.y0 * 3.0) - (w.y0 * 3.0).round()).abs() < 1e-9 && w.y0 <= 789.1,
            "{w:?}"
        );

        let fits = place(Scaling::Fit, PHONE, room, false);
        assert_eq!(
            window(&fits, room, Vec2::ZERO, 3.0, OVERSCAN, None),
            Some(Rect::from_origin_size(Point::ZERO, fits.screen)),
            "a screen that fits, whole"
        );
        assert_eq!(at(10_000.0, None), None, "out of view");
    }

    /// A frame that leaves the window where it was keeps the canvas, at a scale
    /// lowered to the canvas's cap too; a straight move at the device's density
    /// shifts it, and anything else draws it whole.
    ///
    /// flip: `redraw` testing `native` before an unmoved window → fails at "a
    /// lowered scale".
    #[test]
    fn a_frame_that_moves_nothing_is_not_drawn() {
        let w = Rect::new(0.0, 789.0, 390.0, 2055.0);
        let down = w + Vec2::new(0.0, 10.0);
        assert_eq!(
            redraw(true, Some(w), w, false, 2.0, 2532),
            Redraw::Keep,
            "a lowered scale"
        );
        assert_eq!(redraw(true, Some(w), w, true, 2.0, 2532), Redraw::Keep);
        assert_eq!(
            redraw(true, Some(w), down, true, 2.0, 2532),
            Redraw::Shift(20)
        );
        assert_eq!(redraw(true, Some(w), down, false, 2.0, 2532), Redraw::Whole);
        assert_eq!(
            redraw(false, Some(w), w, true, 2.0, 2532),
            Redraw::Whole,
            "changed"
        );
        assert_eq!(
            redraw(true, None, w, true, 2.0, 2532),
            Redraw::Whole,
            "none drawn"
        );
        let far = w + Vec2::new(0.0, 2000.0);
        assert_eq!(redraw(true, Some(w), far, true, 2.0, 2532), Redraw::Whole);
    }

    /// A pointer maps back by the scale the screen was placed at.
    #[test]
    fn a_pointer_maps_back_into_screen_space() {
        assert_eq!(
            to_screen(Point::new(100.0, 50.0), 0.5),
            Point::new(200.0, 100.0)
        );
        assert_eq!(to_screen(Point::new(7.0, 9.0), 0.0), Point::new(7.0, 9.0));
    }

    /// Wheel deltas in lines and pages become pixels, then screen units.
    #[test]
    fn wheel_deltas_become_screen_units() {
        assert_eq!(wheel_delta(0.0, 100.0, 0, 2.0, 600.0), Vec2::new(0.0, 50.0));
        assert_eq!(wheel_delta(0.0, 3.0, 1, 1.0, 600.0), Vec2::new(0.0, 48.0));
        assert_eq!(wheel_delta(1.0, 0.0, 2, 1.0, 600.0), Vec2::new(600.0, 0.0));
    }

    /// Browser keys come out as a key trigger records them.
    #[test]
    fn browser_keys_are_named_as_triggers_name_them() {
        for (dom, name) in [
            ("a", "A"),
            ("A", "A"),
            ("7", "7"),
            (" ", "Space"),
            ("ArrowLeft", "Left"),
            ("Enter", "Enter"),
            (",", "Comma"),
            ("F5", "F5"),
        ] {
            assert_eq!(key_name(dom).as_deref(), Some(name), "{dom:?}");
        }
        for dom in ["Shift", "Control", "Dead", "Unidentified", "é", "F0", "Fn"] {
            assert_eq!(key_name(dom), None, "{dom:?}");
        }
    }

    /// A tall screen at a high density draws within the limits: a 1440 × 5000
    /// page at 2× keeps its side within 8192 and its area within the cap, while a
    /// phone screen keeps its full scale.
    /// flip: `draw_scale` returning `scale` → fails at "within the side".
    #[test]
    fn a_tall_screen_draws_within_the_limits() {
        let tall = Size::new(1440.0, 5000.0);
        let s = draw_scale(tall, 2.0, 8192, f64::INFINITY);
        assert!((tall.height * s).round() <= 8192.0, "within the side");
        assert!(s > 1.6, "lowered no more than it must: {s}");
        let s = draw_scale(tall, 2.0, 32_767, 16_777_216.0);
        assert!(
            (tall.width * s).round() * (tall.height * s).round() <= 16_777_216.0,
            "within the area"
        );
        assert_eq!(draw_scale(PHONE, 3.0, 8192, 16_777_216.0), 3.0, "a phone");
    }

    /// The area cap holds for the sides as the viewport rounds them: a 390 × 5000
    /// screen at 3× rounds to 1144 × 14666 at the unrounded square-root scale,
    /// over the cap.
    /// flip: the area term back to `(area / (w * h)).sqrt()` → fails at "rounded area".
    #[test]
    fn the_area_cap_holds_on_the_rounded_sides() {
        let tall = Size::new(390.0, 5000.0);
        let area = 16_777_216.0;
        let s = draw_scale(tall, 3.0, 32_767, area);
        let (w, h) = ((tall.width * s).round(), (tall.height * s).round());
        assert!(w * h <= area, "rounded area: {w} × {h} = {}", w * h);
        assert!(s > 2.93, "lowered no more than it must: {s}");
    }

    /// The hints canvas the page sizes from the placed screen and its density
    /// stays within Mobile Safari's area on an iPad at *Fill width*, where the
    /// screen is drawn larger than its units.
    /// flip: `hint_density` solving for the unscaled screen → fails at "area".
    #[test]
    fn the_hints_canvas_stays_within_the_area_at_fill_width() {
        let p = place(
            Scaling::FillWidth,
            Size::new(390.0, 5000.0),
            Size::new(1024.0, 1366.0),
            false,
        );
        assert!(p.scale > 2.0, "fixture: drawn larger than its units");
        let d = hint_density(&p, 2.0);
        let (w, h) = ((p.screen.width * d).round(), (p.screen.height * d).round());
        assert!(w * h <= CANVAS_AREA, "area: {w} × {h} = {}", w * h);
        assert!(d > 1.0, "lowered no more than it must: {d}");
    }

    /// One printable character types; a named key does not.
    #[test]
    fn only_a_printable_character_types() {
        assert_eq!(typed("é"), Some("é"));
        assert_eq!(typed(" "), Some(" "));
        assert_eq!(typed("Enter"), None);
        assert_eq!(typed("\u{8}"), None);
    }
}
