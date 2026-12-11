//! The stroke popover's specimen: one fixed open path drawn with the stroke by
//! the renderer, the readout under it, the words the miter field adds, and the
//! sideways drag that slides the dash offset.
//!
//! A specimen rather than the layer, since joins, caps, markers and dash fitting
//! need a corner and open ends, which the layer may lack.

use super::PaintScope;
use super::stroke::{cap_label, dash_list_text};
use crate::app::MastikApp;
use crate::theme::{self, color};
use crate::ui;
use eframe::egui;
use mastik_core::kurbo::{BezPath, Cap, Join, Point};
use mastik_core::profile::Preset;
use mastik_core::{DashStyle, Marker, Stroke};

/// The strip's height; its width is the popover's inside.
pub(super) const STRIP_H: f32 = 104.0;

/// How much larger than life the specimen draws the stroke, so a 4-point stroke
/// shows its caps and joins.
const ZOOM: f64 = 2.0;

/// The widest the stroke is drawn in the strip, in points: past it the zoom
/// shrinks to fit, or the stroke buries its path.
const MAX_INK: f64 = 16.0;

/// The specimen's one sharp corner in strip points, between its two neighbours
/// along the path (the curves' handles that meet there).
const CORNER: [(f64, f64); 3] = [(82.0, 54.0), (100.0, 26.0), (112.0, 57.0)];

/// The specimen in strip points, the same for every layer: a soft open wave that
/// turns one sharp corner, so caps, ends, joins and patterns all have something
/// to act on.
fn specimen() -> BezPath {
    let [a, v, b] = CORNER;
    let mut p = BezPath::new();
    p.move_to((24.0, 81.0));
    p.curve_to((56.0, 81.0), a, v);
    p.curve_to(b, (136.0, 78.0), (166.0, 75.0));
    p.curve_to((194.0, 71.5), (210.0, 50.0), (222.0, 36.0));
    p
}

/// The specimen's sharp corner, the one a miter limit cuts: where it is in strip
/// points and its angle in degrees.
pub(super) fn sharp_corner() -> (Point, f64) {
    let [a, v, b] = CORNER.map(|(x, y)| Point::new(x, y));
    let (u, w) = (a - v, b - v);
    let cos = u.dot(w) / (u.hypot() * w.hypot());
    (v, cos.clamp(-1.0, 1.0).acos().to_degrees())
}

/// The zoom a stroke `width` wide is drawn at: [`ZOOM`], or less where that would
/// ink past [`MAX_INK`].
pub(super) fn zoom_for(width: f64) -> f64 {
    match width * ZOOM > MAX_INK {
        true => MAX_INK / width,
        false => ZOOM,
    }
}

/// Whether a corner of `degrees` keeps its point under the miter `limit` ratio,
/// as the renderer decides it: bevelled once the spike outgrows the limit.
pub(super) fn keeps_point(degrees: f64, limit: f64) -> bool {
    let half = (degrees * 0.5).to_radians().sin();
    half > 0.0 && 1.0 / half <= limit
}

/// What the miter field adds after its angle: whether the specimen's sharp
/// corner keeps its point.
pub(super) fn miter_note(s: &Stroke) -> String {
    let (_, angle) = sharp_corner();
    match keeps_point(angle, s.miter_limit) {
        true => format!("{:.0}° keeps its point", angle),
        false => format!("{:.0}° is bevelled", angle),
    }
}

/// The offset a sideways drag of `dx` points leaves, from `from`: the pattern
/// follows the pointer, at the strip's zoom, in the offset field's half steps.
/// The step is snapped, not the result, so a press that has not moved leaves a
/// stored 1.3 at 1.3 rather than writing 1.5.
pub(super) fn slid_offset(from: f64, dx: f32, zoom: f64) -> f64 {
    let step = (f64::from(dx) / zoom * 2.0).round() / 2.0;
    if step == 0.0 {
        return from;
    }
    (from - step).clamp(-ui::MAX_STROKE_WIDTH, ui::MAX_STROKE_WIDTH)
}

/// A number as the stroke fields print it.
fn num(v: f64) -> String {
    ui::number(2)(v, 0..=2)
}

/// A cap's word inside a sentence.
fn cap_word(c: Cap) -> String {
    cap_label(c).to_lowercase()
}

/// A marker's word inside a sentence, and its article.
fn marker_word(m: Marker) -> (&'static str, String) {
    let word = m.label().to_lowercase();
    let article = match word.starts_with(['a', 'e', 'i', 'o', 'u']) {
        true => "an",
        false => "a",
    };
    (article, word)
}

/// What a profile does along the path, in a phrase.
fn profile_phrase(s: &Stroke) -> Option<&'static str> {
    Some(match s.profile.as_ref()?.preset() {
        Some(Preset::TaperBoth) => "tapering at both ends",
        Some(Preset::TaperStart) => "thin at the start",
        Some(Preset::TaperEnd) => "thin at the end",
        Some(Preset::Bulge) => "swelling in the middle",
        None => "a custom width along the path",
    })
}

/// What the two ends wear: *an arrow at the end*, *circles at both ends*. `None`
/// while both are bare.
fn ends_phrase(s: &Stroke) -> Option<String> {
    let name = |m: Marker| {
        let (a, w) = marker_word(m);
        format!("{a} {w}")
    };
    let ends = match (s.start, s.end) {
        (Marker::None, Marker::None) => return None,
        (a, b) if a == b => format!("{}s at both ends", marker_word(a).1),
        (Marker::None, b) => format!("{} at the end", name(b)),
        (a, Marker::None) => format!("{} at the start", name(a)),
        (a, b) => format!("{} at the start, {} at the end", name(a), name(b)),
    };
    Some(match s.marker_size == 1.0 {
        true => ends,
        false => format!("{ends}, drawn at {}%", num(s.marker_size * 100.0)),
    })
}

/// `text` with its first letter raised.
fn capitalised(text: &str) -> String {
    let mut c = text.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The width the specimen draws and its readout states: on `Custom` sides the
/// widest side, which the per-side fields write and the weight does not;
/// otherwise `drawn`, the stroke's own.
fn specimen_width(s: &Stroke, drawn: f64) -> f64 {
    match s.sides {
        mastik_core::StrokeSides::Custom {
            top,
            right,
            bottom,
            left,
        } => top.max(right).max(bottom).max(left),
        _ => drawn,
    }
}

/// The specimen's readout: the pattern, its offset, the width along the path,
/// the caps, the corners, then the ends. `even` drops a profile that a stroke laid
/// side by side does not draw; `joins` drops the corners where the layer has none.
pub(super) fn readout(s: &Stroke, width: f64, closed: bool, joins: bool, even: bool) -> String {
    if width <= 0.0 {
        return "A stroke 0 wide draws nothing.".into();
    }
    let patterned = !s.dashes.is_empty();
    let mut out = match s.dash_style() {
        DashStyle::Solid => "Solid".to_string(),
        DashStyle::Dashed => {
            let (l, g) = s.dash_length_spacing();
            format!("Dashes {} on, {} off", num(l), num(g))
        }
        DashStyle::Dotted => format!("Dots every {}", num(s.dot_spacing())),
        DashStyle::Custom => format!("Pattern {}", dash_list_text(&s.dashes)),
    };
    let mut add = |phrase: &str| {
        out.push_str(", ");
        out.push_str(phrase);
    };
    if patterned && s.dash_fit {
        add("fitted to the corners");
    }
    if patterned && s.dash_offset != 0.0 {
        let way = if s.dash_offset > 0.0 {
            "back"
        } else {
            "forward"
        };
        add(&format!("slid {} {way}", num(s.dash_offset.abs())));
    }
    if let Some(p) = profile_phrase(s).filter(|_| !even) {
        add(p);
    }
    let (start_cap, end_cap) = s.caps();
    match (closed, patterned) {
        (false, _) if start_cap == end_cap => add(&format!("{} ends", cap_word(start_cap))),
        (false, _) => add(&format!(
            "{} start, {} end",
            cap_word(start_cap),
            cap_word(end_cap)
        )),
        (true, true) => add(&format!("{} dash ends", cap_word(start_cap))),
        (true, false) => {}
    }
    if joins {
        match s.join {
            Join::Round => add("round corners"),
            Join::Bevel => add("bevelled corners"),
            Join::Miter => {
                let (_, angle) = sharp_corner();
                match keeps_point(angle, s.miter_limit) {
                    true => add("mitred corners"),
                    false => add(&format!("mitred, but the {angle:.0}° corner is bevelled")),
                }
            }
        }
    }
    out.push('.');
    if !closed && let Some(ends) = ends_phrase(s) {
        out.push(' ');
        out.push_str(&capitalised(&ends));
        out.push('.');
    }
    out
}

/// The stroke as the strip draws it: even where it is laid side by side, at the
/// width it draws at, unbound, shown.
fn specimen_stroke(s: &Stroke, width: f64, even: bool) -> Stroke {
    Stroke {
        width,
        width_var: None,
        sides: mastik_core::StrokeSides::All,
        profile: s.profile.clone().filter(|_| !even),
        visible: true,
        ..s.clone()
    }
}

/// `c` as the renderer's colour.
fn peniko_of(c: egui::Color32) -> mastik_core::peniko::Color {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    mastik_core::peniko::Color::from_rgba8(r, g, b, a)
}

/// The strip's picture: `stroke` in `ink` on the specimen, over the path itself
/// dotted in `faint`, `size` points at `ppp`, straight-alpha RGBA8.
fn draw(
    stroke: &Stroke,
    zoom: f64,
    size: egui::Vec2,
    ppp: f32,
    ink: egui::Color32,
    faint: egui::Color32,
) -> (Vec<u8>, u32, u32) {
    use mastik_core::{Document, IdSource, NodeKind, Operation, Resolved, Transaction};
    let (w, h) = (
        ((size.x * ppp).round() as u32).max(1),
        ((size.y * ppp).round() as u32).max(1),
    );
    let mut path = specimen();
    path.apply_affine(mastik_core::kurbo::Affine::scale(1.0 / zoom));
    let mut ids = IdSource::new(1);
    let root = ids.mint();
    let (ghost, line) = (ids.mint(), ids.mint());
    let node = |id, index| Operation::CreateNode {
        id,
        parent: root,
        index,
        kind: NodeKind::Path {
            path: path.clone(),
            corner_radii: Vec::new(),
            corner_smoothing: 0.0,
            mirror: Default::default(),
        },
        transform: None,
        name: None,
    };
    let solid = |c: egui::Color32| mastik_core::Brush::Solid(peniko_of(c)).into();
    let dotted = Stroke {
        brush: solid(faint),
        width: 1.0 / zoom,
        dashes: vec![2.0 / zoom, 3.0 / zoom],
        ..Stroke::default()
    };
    let inked = Stroke {
        brush: solid(ink),
        ..stroke.clone()
    };
    let mut doc = Document::new(root);
    let tx = Transaction(vec![
        node(ghost, 0),
        node(line, 1),
        Operation::SetStrokes {
            id: ghost,
            strokes: mastik_core::item::keyed_by_position([dotted]),
        },
        Operation::SetStrokes {
            id: line,
            strokes: mastik_core::item::keyed_by_position([inked]),
        },
    ]);
    if doc.apply(&tx).is_err() {
        return (vec![0; (w * h * 4) as usize], w, h);
    }
    let res = Resolved::rebuild(&doc);
    let vp = mastik_render::Viewport {
        view: mastik_core::kurbo::Rect::new(
            0.0,
            0.0,
            f64::from(size.x) / zoom,
            f64::from(size.y) / zoom,
        ),
        pixel_size: (w, h),
    };
    mastik_render::VelloCpuRenderer::new().render_to_rgba(
        &doc,
        &res,
        &vp,
        &mastik_render::ImageStore::new(),
        root,
    )
}

/// The key the strip's picture is cached under: everything [`draw`] reads.
fn key_of(stroke: &Stroke, size: egui::Vec2, ppp: f32) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    format!("{stroke:?}").hash(&mut h);
    (size.x.to_bits(), size.y.to_bits(), ppp.to_bits()).hash(&mut h);
    (color::text(), theme::text::faint()).hash(&mut h);
    h.finish()
}

impl MastikApp {
    /// The specimen strip and its readout, `inner` wide, for stroke `index` as
    /// `s`. A sideways drag in the strip slides a patterned stroke's offset
    /// through the edit valve, so the field follows live and the drag is one undo
    /// step. `closed` says the layer has no ends, which the readout then leaves
    /// out; `joins` says it has corners.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn stroke_specimen(
        &mut self,
        ui: &mut egui::Ui,
        inner: f32,
        scope: PaintScope,
        index: usize,
        s: &Stroke,
        closed: bool,
        joins: bool,
    ) {
        let width = specimen_width(s, self.drawn_stroke_width(scope, s));
        let even =
            !s.sides.is_all() && self.stroke_rule(scope, mastik_core::geometry::stroke_sides_apply);
        let shown = specimen_stroke(s, width, even);
        let zoom = zoom_for(width.max(0.0));
        let ctx = ui.ctx().clone();
        let ppp = ctx.pixels_per_point();
        let size = egui::vec2(inner, STRIP_H);
        let key = key_of(&shown, size, ppp);
        let image = ui::tile_image(
            &ctx,
            egui::Id::unique(("stroke-specimen", index)),
            key,
            || draw(&shown, zoom, size, ppp, color::text(), theme::text::faint()),
        );
        let patterned = !s.dashes.is_empty();
        let sense = match patterned {
            true => egui::Sense::drag(),
            false => egui::Sense::hover(),
        };
        let resp = ui::preview_tile(ui, size, Some(&image), sense);
        let tile = resp.rect;
        let painter = ui.painter_at(tile);
        // The corner the miter field's note speaks of.
        if joins && s.join == Join::Miter {
            let (at, _) = sharp_corner();
            painter.circle_stroke(
                tile.min + egui::vec2(at.x as f32, at.y as f32),
                3.0,
                egui::Stroke::new(1.0, color::accent_400()),
            );
        }
        if patterned {
            let resp = resp
                .on_hover_cursor(egui::CursorIcon::ResizeHorizontal)
                .on_hover_text("Drag sideways to slide the pattern along the path");
            if resp.dragged() {
                ctx.set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            // The offset at the press, and the last one the drag reached, which the
            // release frame commits: the press origin is gone by then.
            let (from_id, last_id) = (resp.id.with("slide-from"), resp.id.with("slide-last"));
            if resp.drag_started() {
                ctx.data_mut(|d| d.insert_temp(from_id, s.dash_offset));
            }
            let mut offset = s.dash_offset;
            if resp.dragged() {
                let from = ctx.data(|d| d.get_temp::<f64>(from_id));
                let dx =
                    ctx.input(|i| Some(i.pointer.interact_pos()?.x - i.pointer.press_origin()?.x));
                if let (Some(from), Some(dx)) = (from, dx) {
                    offset = slid_offset(from, dx, zoom);
                    ctx.data_mut(|d| d.insert_temp(last_id, offset));
                }
            } else if resp.drag_stopped() {
                offset = ctx.data(|d| d.get_temp::<f64>(last_id)).unwrap_or(offset);
            }
            self.stroke_valve(&resp, scope, index, move |st| st.dash_offset = offset);
        }
        let sentence = readout(s, width, closed, joins, even);
        ui::readout_line(ui, inner, ui::READOUT_H, &sentence);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dashed() -> Stroke {
        Stroke {
            width: 4.0,
            dashes: vec![8.0, 6.0],
            cap: Cap::Round,
            end: Marker::Arrow,
            ..Stroke::default()
        }
    }

    /// A dashed, round-capped, mitred stroke with ends reads as one sentence in
    /// the app's cap words.
    /// flip: `readout` leaving out the ends sentence → fails at the equality.
    #[test]
    fn the_readout_says_the_pattern_caps_corners_and_ends() {
        assert_eq!(
            readout(&dashed(), 4.0, false, true, false),
            "Dashes 8 on, 6 off, rounded ends, mitred corners. An arrow at the end."
        );
        let s = Stroke {
            start: Marker::Circle,
            end: Marker::Circle,
            dash_offset: 3.0,
            ..dashed()
        };
        assert_eq!(
            readout(&s, 4.0, false, true, false),
            "Dashes 8 on, 6 off, slid 3 back, rounded ends, mitred corners. \
             Circles at both ends."
        );
    }

    /// A closed specimen names no ends; a solid one no dash caps; a layer without
    /// corners no join; a side-by-side stroke no profile.
    #[test]
    fn the_readout_leaves_out_what_does_not_apply() {
        let s = Stroke {
            profile: Some(Preset::TaperBoth.profile()),
            ..Stroke::default()
        };
        assert_eq!(
            readout(&s, 1.0, true, false, false),
            "Solid, tapering at both ends."
        );
        assert_eq!(readout(&s, 1.0, true, false, true), "Solid.");
        assert_eq!(
            readout(&dashed(), 4.0, true, true, false),
            "Dashes 8 on, 6 off, rounded dash ends, mitred corners."
        );
    }

    /// On Custom sides the specimen draws the widest side, so a weight of 0
    /// with a side drawn does not read as drawing nothing. flip:
    /// `specimen_width` answering the stroke's own width → fails at the width.
    #[test]
    fn custom_sides_draw_at_the_widest_side() {
        let s = Stroke {
            width: 0.0,
            sides: mastik_core::StrokeSides::Custom {
                top: 4.0,
                right: 0.0,
                bottom: 0.0,
                left: 0.0,
            },
            ..Stroke::default()
        };
        let width = specimen_width(&s, 0.0);
        assert_eq!(width, 4.0);
        assert_ne!(
            readout(&s, width, true, true, false),
            "A stroke 0 wide draws nothing.",
            "a side draws"
        );
        assert_eq!(specimen_width(&Stroke::default(), 2.0), 2.0, "not Custom");
    }

    /// The miter field's note turns as the limit passes the specimen's sharp corner.
    /// flip: `keeps_point` comparing the other way → fails at both notes.
    #[test]
    fn the_miter_note_says_whether_the_sharp_corner_keeps_its_point() {
        let (_, angle) = sharp_corner();
        assert!(
            (50.0..70.0).contains(&angle),
            "the sharp corner is {angle}°"
        );
        let at = |degrees: f64| Stroke {
            miter_limit: mastik_core::node::miter_ratio_of_degrees(degrees),
            ..Stroke::default()
        };
        assert_eq!(miter_note(&at(29.0)), "54° keeps its point");
        assert_eq!(miter_note(&at(90.0)), "54° is bevelled");
        assert!(
            readout(&at(90.0), 1.0, false, true, false).contains("but the 54° corner is bevelled")
        );
    }

    /// Dragging right slides the pattern forward along the path, at the zoom, and
    /// a press that has not moved leaves an offset off the half steps alone.
    /// flip: `slid_offset` rounding the result rather than the step → fails at
    /// "a still press keeps 1.3".
    #[test]
    fn a_drag_slides_the_offset_against_the_pointer_at_the_zoom() {
        assert_eq!(slid_offset(0.0, 10.0, 2.0), -5.0);
        assert_eq!(slid_offset(3.0, -3.0, 2.0), 4.5);
        assert_eq!(slid_offset(0.0, 0.3, 2.0), 0.0, "half steps, as the field");
        assert_eq!(slid_offset(1.3, 0.0, 2.0), 1.3, "a still press keeps 1.3");
        assert_eq!(
            slid_offset(1.3, -1.0, 2.0),
            1.8,
            "and a drag moves it by steps"
        );
    }

    /// A stroke too wide for the strip is drawn fitted.
    #[test]
    fn a_wide_stroke_is_fitted() {
        assert_eq!(zoom_for(4.0), 2.0);
        assert_eq!(zoom_for(32.0), 0.5);
    }

    /// The renderer draws the stroke into the strip, and a dash pattern draws less
    /// ink than the solid stroke on the same path.
    /// flip: `draw` leaving the stroke off its node → fails at "solid draws ink".
    #[test]
    fn the_strip_is_drawn_by_the_renderer() {
        let ink = |s: &Stroke| {
            let (rgba, w, h) = draw(
                s,
                2.0,
                egui::vec2(248.0, STRIP_H),
                1.0,
                egui::Color32::BLACK,
                egui::Color32::TRANSPARENT,
            );
            assert_eq!((w, h), (248, 104));
            rgba.chunks(4).filter(|p| p[3] > 128).count()
        };
        let solid = ink(&Stroke {
            width: 4.0,
            ..Stroke::default()
        });
        assert!(solid > 1000, "solid draws ink: {solid} pixels");
        let dashed = ink(&Stroke {
            width: 4.0,
            dashes: vec![4.0, 4.0],
            ..Stroke::default()
        });
        assert!(
            dashed < solid * 3 / 4,
            "the pattern leaves gaps: {dashed} against {solid}"
        );
    }
}

#[cfg(test)]
mod popover_tests {
    use super::*;
    use mastik_core::{NodeId, NodeKind, Operation, Transaction};

    const SCREEN: egui::Vec2 = egui::vec2(1400.0, 1600.0);
    /// The column the inspector is drawn into.
    const PANE: f32 = 296.0;

    /// A headless app holding one selected layer of `kind` wearing `stroke`, its
    /// stroke popover open after a first pass.
    fn app_with(ctx: &egui::Context, kind: NodeKind, stroke: Stroke) -> (MastikApp, NodeId) {
        theme::install(ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut app = MastikApp::headless(ctx);
        let mut ids = mastik_core::IdSource::new(0x57E);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let id = ids.mint();
        doc.apply(&Transaction(vec![
            Operation::CreateNode {
                id,
                parent: root,
                index: 0,
                kind,
                transform: None,
                name: None,
            },
            Operation::SetStrokes {
                id,
                strokes: mastik_core::item::keyed_by_position([stroke]),
            },
        ]))
        .expect("a stroked layer");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(id);
        // The frame the subject changes on forgets the stroke chrome.
        frames(&mut app, ctx, 2);
        app.popovers.stroke_menu = Some(0);
        frames(&mut app, ctx, 3);
        (app, id)
    }

    fn line() -> NodeKind {
        NodeKind::Line {
            end: Point::new(100.0, 0.0),
        }
    }

    /// One pass of the inspector with `events`.
    fn frame(
        app: &mut MastikApp,
        ctx: &egui::Context,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::pos2(0.0, 0.0), SCREEN)),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| {
            ui.set_max_width(PANE);
            app.inspector_ui(ui)
        })
    }

    fn frames(app: &mut MastikApp, ctx: &egui::Context, n: usize) -> egui::FullOutput {
        let mut out = frame(app, ctx, Vec::new());
        for _ in 1..n {
            out = frame(app, ctx, Vec::new());
        }
        out
    }

    fn press(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        }
    }

    /// A click at `at`, with the frames egui needs around it.
    fn click(app: &mut MastikApp, ctx: &egui::Context, at: egui::Pos2) {
        frame(app, ctx, vec![egui::Event::PointerMoved(at)]);
        frame(app, ctx, vec![press(at, true)]);
        frame(app, ctx, vec![press(at, false)]);
        frames(app, ctx, 2);
    }

    /// Every filled rect a pass painted that is `size`, top-left first. Any fill: a
    /// popover fades in, so its grounds are not yet their colour.
    fn rects(out: &egui::FullOutput, size: egui::Vec2) -> Vec<egui::Rect> {
        let mut v: Vec<egui::Rect> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Rect(r) if (r.rect.size() - size).length() < 0.5 && r.fill.a() > 0 => {
                    Some(r.rect)
                }
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| {
            a.top()
                .total_cmp(&b.top())
                .then(a.left().total_cmp(&b.left()))
        });
        v.dedup();
        v
    }

    /// The centre of cell `i` of `n` in a segmented `track`, as `ui::segmented` lays it.
    fn cell(track: egui::Rect, n: usize, i: usize) -> egui::Pos2 {
        let inner = track.shrink(3.0);
        let w = (inner.width() - 2.0 * (n - 1) as f32) / n as f32;
        egui::pos2(
            inner.left() + i as f32 * (w + 2.0) + w / 2.0,
            inner.center().y,
        )
    }

    /// Every text a pass painted.
    fn texts(out: &egui::FullOutput) -> Vec<String> {
        fn walk(s: &egui::Shape, v: &mut Vec<String>) {
            match s {
                egui::Shape::Text(t) => v.push(t.galley.text().to_string()),
                egui::Shape::Vec(x) => x.iter().for_each(|s| walk(s, v)),
                _ => {}
            }
        }
        let mut v = Vec::new();
        out.shapes.iter().for_each(|c| walk(&c.shape, &mut v));
        v
    }

    /// Where a pass painted `text`, if it did.
    fn text_at(out: &egui::FullOutput, text: &str) -> Option<egui::Pos2> {
        fn walk(s: &egui::Shape, text: &str) -> Option<egui::Pos2> {
            match s {
                egui::Shape::Text(t) if t.galley.text() == text => Some(t.pos),
                egui::Shape::Vec(x) => x.iter().find_map(|s| walk(s, text)),
                _ => None,
            }
        }
        out.shapes.iter().find_map(|c| walk(&c.shape, text))
    }

    fn inner() -> f32 {
        ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD)
    }

    /// A sideways drag in the strip slides the offset live, the field following, and
    /// lands as one undo step at the zoom's rate.
    /// flip: `stroke_specimen` calling the valve only on `drag_stopped` → fails at "live".
    #[test]
    fn a_drag_in_the_strip_slides_the_offset_as_one_step() {
        let ctx = crate::theme::test_context();
        let stroke = Stroke {
            width: 2.0,
            dashes: vec![4.0, 2.0],
            ..Stroke::default()
        };
        let (mut app, id) = app_with(&ctx, line(), stroke);
        let out = frames(&mut app, &ctx, 2);
        let strip = rects(&out, egui::vec2(inner(), STRIP_H));
        let strip = *strip.first().expect("the strip is drawn");
        let depth = app.session.history.undo_depth();
        let from = strip.center();
        let shown = |app: &MastikApp| {
            app.session.display_node(id).expect("node").paint().strokes[0].dash_offset
        };
        let saved =
            |app: &MastikApp| app.session.doc.get(id).expect("node").paint().strokes[0].dash_offset;
        frame(&mut app, &ctx, vec![egui::Event::PointerMoved(from)]);
        frame(&mut app, &ctx, vec![press(from, true)]);
        for dx in [5.0, 10.0, 15.0, 20.0] {
            frame(
                &mut app,
                &ctx,
                vec![egui::Event::PointerMoved(from + egui::vec2(dx, 0.0))],
            );
        }
        frame(&mut app, &ctx, Vec::new());
        assert_eq!(
            shown(&app),
            -10.0,
            "live: the drawn stroke follows the drag"
        );
        assert_eq!(saved(&app), 0.0, "nothing is committed mid-drag");
        let out = frame(&mut app, &ctx, Vec::new());
        assert!(
            texts(&out).iter().any(|t| t == "-10"),
            "the offset field shows the live value"
        );
        frame(
            &mut app,
            &ctx,
            vec![press(from + egui::vec2(20.0, 0.0), false)],
        );
        frames(&mut app, &ctx, 2);
        assert_eq!(saved(&app), -10.0, "the release commits the slide");
        assert_eq!(
            app.session.history.undo_depth(),
            depth + 1,
            "as one undo step"
        );
    }

    /// The width row's cells pick a preset; a profile moved off every preset lights no
    /// cell and the note says it is custom.
    /// flip: `stroke_popover_width` lighting cell 0 for an unmatched profile → fails at "none lit".
    #[test]
    fn the_profile_row_picks_a_preset_and_lights_none_for_custom() {
        use mastik_core::profile::{WidthPoint, WidthProfile};
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with(
            &ctx,
            line(),
            Stroke {
                width: 2.0,
                ..Stroke::default()
            },
        );
        let out = frames(&mut app, &ctx, 2);
        let eyebrow = text_at(&out, "WIDTH").expect("the Width group");
        let track = rects(&out, egui::vec2(inner(), ui::CONTROL_H))
            .into_iter()
            .find(|r| r.top() > eyebrow.y)
            .expect("the width row under its eyebrow");
        click(&mut app, &ctx, cell(track, 5, 2));
        let profile = || {
            app.session.doc.get(id).expect("node").paint().strokes[0]
                .profile
                .clone()
        };
        assert_eq!(
            profile(),
            Some(Preset::TaperStart.profile()),
            "Taper start was picked"
        );

        let custom = WidthProfile {
            points: vec![
                WidthPoint {
                    t: 0.0,
                    left: 0.2,
                    right: 0.2,
                },
                WidthPoint {
                    t: 1.0,
                    left: 0.9,
                    right: 0.9,
                },
            ],
        };
        let mut strokes = app.session.doc.get(id).unwrap().paint().strokes.to_vec();
        strokes[0].profile = Some(custom);
        assert!(
            app.session
                .commit(Transaction(vec![Operation::SetStrokes { id, strokes }]))
        );
        // Off the row, so no cell takes a hover ground.
        frame(
            &mut app,
            &ctx,
            vec![egui::Event::PointerMoved(egui::pos2(5.0, 5.0))],
        );
        let out = frames(&mut app, &ctx, 3);
        assert!(
            out.shapes
                .iter()
                .any(|c| matches!(&c.shape, egui::Shape::Rect(r) if r.rect == track)),
            "fixture: the width row is where it was"
        );
        let lit = out
            .shapes
            .iter()
            .filter(|c| match &c.shape {
                egui::Shape::Rect(r) => {
                    track.contains_rect(r.rect)
                        && r.rect.height() < track.height() - 1.0
                        && r.fill != egui::Color32::TRANSPARENT
                }
                _ => false,
            })
            .count();
        assert_eq!(lit, 0, "none lit for a custom profile");
        assert!(
            texts(&out)
                .iter()
                .any(|t| t.starts_with("Custom, from the handles")),
            "the note says it is custom"
        );
    }

    /// Each end's cap is three cells under its marker; the end's Rounded cell writes the
    /// end cap alone.
    /// flip: `cap_cells` for the end wired to the start's write → fails at the caps.
    #[test]
    fn an_ends_cap_cells_set_that_ends_cap() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with(
            &ctx,
            line(),
            Stroke {
                width: 2.0,
                ..Stroke::default()
            },
        );
        let out = frames(&mut app, &ctx, 2);
        let w = (inner() - ui::CONTROL_H - ui::CARD_COL_GAP * 2.0) / 2.0;
        // The pattern's two fields and the two ends are this wide too; the caps sit lowest.
        let mut tracks = rects(&out, egui::vec2(w, ui::CONTROL_H));
        let lowest = tracks.iter().map(|r| r.top()).fold(f32::MIN, f32::max);
        tracks.retain(|r| r.top() == lowest);
        assert_eq!(tracks.len(), 2, "a cap row under each end: {tracks:?}");
        click(&mut app, &ctx, cell(tracks[1], 3, 1));
        let caps = app.session.doc.get(id).expect("node").paint().strokes[0].caps();
        assert_eq!(
            caps,
            (Cap::Butt, Cap::Round),
            "the end cap alone is rounded"
        );
    }

    /// The popover is one height on every patterned tab with the strip and readout
    /// in it, whatever the readout says.
    /// flip: the readout sized to its sentence → fails at "one height".
    #[test]
    fn the_strip_keeps_the_popover_one_height_across_patterned_tabs() {
        let ctx = crate::theme::test_context();
        let (mut app, id) = app_with(
            &ctx,
            line(),
            Stroke {
                width: 2.0,
                ..Stroke::default()
            },
        );
        let area = egui::Id::unique(("stroke-menu", 0usize));
        let mut heights = Vec::new();
        for dashes in [vec![0.0, 4.0], vec![4.0, 2.0], vec![4.0, 2.0, 1.0, 2.0]] {
            let mut strokes = app.session.doc.get(id).unwrap().paint().strokes.to_vec();
            strokes[0].dashes = dashes;
            assert!(
                app.session
                    .commit(Transaction(vec![Operation::SetStrokes { id, strokes }]))
            );
            let out = frames(&mut app, &ctx, 3);
            assert_eq!(
                rects(&out, egui::vec2(inner(), STRIP_H)).len(),
                1,
                "fixture: the strip is drawn"
            );
            let size = egui::AreaState::load(&ctx, area).and_then(|s| s.size);
            heights.push(size.expect("the popover is drawn").y);
        }
        assert!(
            heights.windows(2).all(|w| w[0] == w[1]),
            "one height on every tab: {heights:?}"
        );
    }

    /// The options button is the sliders glyph, open or not.
    #[test]
    fn the_options_button_is_the_sliders() {
        let ctx = crate::theme::test_context();
        theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        for open in [false, true] {
            let out = ctx.run_ui(Default::default(), |ui| {
                MastikApp::stroke_options_button(ui, open);
            });
            assert!(
                texts(&out)
                    .iter()
                    .any(|t| t == crate::theme::icon::SLIDERS_HORIZONTAL),
                "the sliders glyph, open: {open}"
            );
        }
    }
}
