//! The inspector's valved fields driven through whole app frames: a field
//! focused and left writes nothing, and a field edited lands once with no
//! preview left behind.

use crate::app::MastikApp;
use eframe::egui;
use egui::{Pos2, Rect, Shape};
use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

const SCREEN: egui::Vec2 = egui::vec2(1320.0, 1600.0);

/// The app with a document, driven a frame at a time.
pub(super) struct Rig {
    pub ctx: egui::Context,
    pub app: MastikApp,
}

impl Rig {
    /// The app over the document `ops` build under a root, selecting `selected`.
    pub fn new(ops: impl FnOnce(&mut IdSource, NodeId) -> Vec<Operation>) -> (Self, Vec<NodeId>) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0x7A1);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let ops = ops(&mut ids, root);
        let made: Vec<NodeId> = ops
            .iter()
            .filter_map(|op| match op {
                Operation::CreateNode { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        doc.apply(&Transaction(ops)).expect("the fixture builds");
        app.session.adopt_document(doc, None);
        (Rig { ctx, app }, made)
    }

    /// One whole app frame.
    pub fn pass(&mut self, events: Vec<egui::Event>) -> egui::FullOutput {
        let mut frame = eframe::Frame::_new_kittest();
        let time = self.ctx.input(|i| i.time) + 1.0 / 30.0;
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            time: Some(time),
            events,
            ..Default::default()
        };
        let app = &mut self.app;
        self.ctx
            .run_ui(input, |ui| eframe::App::ui(app, ui, &mut frame))
    }

    /// A few idle frames, answering the last.
    pub fn settle(&mut self) -> egui::FullOutput {
        for _ in 0..3 {
            self.pass(Vec::new());
        }
        self.pass(Vec::new())
    }

    /// The centre of the `nth` run of text in the inspector's column reading
    /// exactly `text`, top to bottom.
    pub fn text_at(&mut self, text: &str, nth: usize) -> Pos2 {
        let runs = self.runs(text);
        *runs
            .get(nth)
            .unwrap_or_else(|| panic!("no run {nth} reading {text:?} in {runs:?}"))
    }

    /// The centre of the last run of text in the inspector's column reading
    /// exactly `text`.
    pub fn last_text_at(&mut self, text: &str) -> Pos2 {
        let runs = self.runs(text);
        *runs
            .last()
            .unwrap_or_else(|| panic!("no run reading {text:?}"))
    }

    /// The centres of the runs of text in the inspector's column reading exactly
    /// `text`, top to bottom, once the app has settled.
    fn runs(&mut self, text: &str) -> Vec<Pos2> {
        let out = self.settle();
        let column = MastikApp::inspector_column(Rect::from_min_size(Pos2::ZERO, SCREEN));
        let mut runs = Vec::new();
        for c in &out.shapes {
            walk(&c.shape, &mut |s| {
                if let Shape::Text(t) = s
                    && t.galley.text().trim() == text
                {
                    let r = t.visual_bounding_rect();
                    if column.contains(r.center()) {
                        runs.push(r.center());
                    }
                }
            });
        }
        runs.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        runs
    }

    /// Press and release at `at`, as a click into a field does.
    pub fn click(&mut self, at: Pos2) {
        self.pass(vec![egui::Event::PointerMoved(at), button(at, true)]);
        self.pass(vec![button(at, false)]);
        self.pass(Vec::new());
    }

    /// Type `text`, a character a frame.
    pub fn type_text(&mut self, text: &str) {
        for ch in text.chars() {
            self.pass(vec![egui::Event::Text(ch.to_string())]);
        }
    }

    /// Press `key` and let the frames after it run.
    pub fn key(&mut self, key: egui::Key) {
        self.pass(vec![egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        }]);
        self.settle();
    }

    /// Click into the field at `at` and press `Enter`, typing nothing. Whether
    /// the click focused a field, for the test to assert after its own.
    #[must_use]
    pub fn click_through(&mut self, at: Pos2) -> bool {
        self.click(at);
        let focused = self.ctx.memory(|m| m.focused()).is_some();
        self.key(egui::Key::Enter);
        focused
    }

    pub fn depth(&self) -> usize {
        self.app.session.history.undo_depth()
    }
}

fn walk(shape: &Shape, f: &mut impl FnMut(&Shape)) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| walk(s, f)),
        s => f(s),
    }
}

fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: Default::default(),
    }
}

/// A rect of `size` at `at` under `parent`.
pub(super) fn rect(
    id: NodeId,
    parent: NodeId,
    at: (f64, f64),
    size: (f64, f64),
    radii: RoundedRectRadii,
) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind: NodeKind::Rect {
            size: Size::new(size.0, size.1),
            corner_radii: radii,
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: None,
    }
}

fn radii_of(app: &MastikApp, id: NodeId) -> RoundedRectRadii {
    match app.session.doc.get(id).map(|n| n.kind()) {
        Some(NodeKind::Rect { corner_radii, .. }) => *corner_radii,
        other => panic!("the fixture's rect, not {other:?}"),
    }
}

/// A rect whose corners disagree, 10/10/10/4: its Radius field shows 10.
fn uneven_corners() -> (Rig, NodeId) {
    let (mut rig, made) = Rig::new(|ids, root| {
        let id = ids.mint();
        vec![rect(
            id,
            root,
            (37.0, 53.0),
            (120.0, 80.0),
            RoundedRectRadii::new(10.0, 10.0, 10.0, 4.0),
        )]
    });
    rig.app.session.selection.set_one(made[0]);
    (rig, made[0])
}

/// Typing the shown value over uneven corners by way of another (`1`, then `10`)
/// sets all four to it, and leaves no preview on the canvas. A control: the field
/// reads its corners through the preview, so they agree from the first keystroke.
#[test]
fn typing_the_shown_radius_over_uneven_corners_sets_all_four() {
    let (mut rig, id) = uneven_corners();
    let depth = rig.depth();
    let at = rig.text_at("10", 0);
    rig.click(at);
    rig.type_text("10");
    rig.key(egui::Key::Enter);
    assert_eq!(
        radii_of(&rig.app, id),
        RoundedRectRadii::from_single_radius(10.0),
        "all four at 10"
    );
    assert_eq!(rig.depth(), depth + 1, "as one step");
    assert!(
        !rig.app.session.has_gesture_preview(),
        "and no preview left"
    );
}

/// One layer's Motion *Scale* over a track keyed 100% × 200% keys 150% as
/// 150% × 300%: each axis by the field's factor.
/// flip: `scaled_axes` answering the percentage for both axes → fails at "y in
/// proportion".
#[test]
fn a_motion_scale_keeps_a_non_uniform_track_in_proportion() {
    let [x, y] = super::transform::scaled_axes([1.0, 2.0], 150.0);
    assert_eq!(x, 1.5, "x as typed");
    assert_eq!(y, 3.0, "y in proportion");
    assert_eq!(
        super::transform::scaled_axes([0.0, 2.0], 150.0),
        [1.5, 1.5],
        "a zero x has no factor to keep"
    );
}

/// A stroke of `colour` keyed at position 0.
pub(super) fn stroke_of(
    colour: mastik_core::peniko::Color,
) -> Vec<mastik_core::item::Keyed<mastik_core::Stroke>> {
    vec![mastik_core::item::Keyed::new(
        mastik_core::ItemId::positional(0),
        mastik_core::Stroke {
            brush: colour.into(),
            ..Default::default()
        },
    )]
}

/// The alpha of `id`'s first stroke.
fn stroke_alpha(app: &MastikApp, id: NodeId) -> f32 {
    let node = app.session.doc.get(id).expect("the fixture's node");
    match node.paint().strokes[0].value.brush.literal() {
        Some(mastik_core::Brush::Solid(c)) => c.components[3],
        other => panic!("a solid stroke, not {other:?}"),
    }
}

/// Two rects selected, only the first stroked: the Stroke card's row is mixed,
/// its `%` reading *Mixed*.
fn one_stroked_of_two() -> (Rig, NodeId, NodeId) {
    let (mut rig, made) = Rig::new(|ids, root| {
        let (a, b) = (ids.mint(), ids.mint());
        vec![
            rect(
                a,
                root,
                (37.0, 53.0),
                (120.0, 80.0),
                RoundedRectRadii::default(),
            ),
            rect(
                b,
                root,
                (237.0, 53.0),
                (120.0, 80.0),
                RoundedRectRadii::default(),
            ),
            Operation::SetStrokes {
                id: a,
                strokes: stroke_of(mastik_core::peniko::Color::from_rgb8(200, 30, 30)),
            },
        ]
    });
    rig.app.session.selection.set(vec![made[0], made[1]]);
    (rig, made[0], made[1])
}

/// A percentage typed into the mixed Stroke row's `%`, with one layer unstroked,
/// lands as one step on the stroked layer and leaves no preview behind.
/// flip: the `%` field's valve gated on its number differing from the row's →
/// fails at "landed".
#[test]
fn a_typed_opacity_on_a_mixed_row_over_an_unstroked_layer_lands() {
    let (mut rig, a, _) = one_stroked_of_two();
    let depth = rig.depth();
    let at = rig.text_at("Mixed", 0);
    rig.click(at);
    rig.type_text("40");
    rig.key(egui::Key::Enter);
    assert!((stroke_alpha(&rig.app, a) - 0.4).abs() < 1e-6, "landed");
    assert_eq!(rig.depth(), depth + 1, "as one step");
    assert!(
        !rig.app.session.has_gesture_preview(),
        "and no preview left"
    );
}

/// A click through the Position card's *L* over two layers pinned 13 and 41
/// from the left writes and previews nothing: the field shows the first's 13,
/// and a bare focus would move the second onto it.
/// flip: `ui::moved_by_hand` counting a focused field as moved → fails at "nothing
/// previewed" (the previewed pin ends the card's mixed note, the field moves from
/// under its focus, and the preview is stranded rather than committed).
#[test]
fn a_click_through_a_disagreeing_inset_writes_nothing() {
    use mastik_core::container::{Insets, LengthPct};
    let (mut rig, made) = Rig::new(|ids, root| {
        let (frame, a, b) = (ids.mint(), ids.mint(), ids.mint());
        let pinned = |id, left| Operation::SetInsets {
            id,
            insets: Insets {
                left: Some(LengthPct::Px(left)),
                ..Default::default()
            },
        };
        vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(300.0, 200.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::IDENTITY),
                name: None,
            },
            rect(
                a,
                frame,
                (13.0, 30.0),
                (60.0, 40.0),
                RoundedRectRadii::default(),
            ),
            rect(
                b,
                frame,
                (41.0, 110.0),
                (60.0, 40.0),
                RoundedRectRadii::default(),
            ),
            pinned(a, 13.0),
            pinned(b, 41.0),
        ]
    });
    let (a, b) = (made[1], made[2]);
    rig.app.session.selection.set(vec![a, b]);
    let depth = rig.depth();
    let at = rig.last_text_at("13");
    let focused = rig.click_through(at);
    let left = |rig: &Rig, id: NodeId| rig.app.session.doc.get(id).unwrap().insets().left;
    assert_eq!(
        (left(&rig, a), left(&rig, b)),
        (Some(LengthPct::Px(13.0)), Some(LengthPct::Px(41.0))),
        "pins kept"
    );
    assert_eq!(rig.depth(), depth, "and no step");
    assert!(!rig.app.session.has_gesture_preview(), "nothing previewed");
    assert!(focused, "the fixture: the click reached the field");
}

/// A click through *X* of a layer nested in a frame off the origin writes
/// nothing: going through the parent's inverse, its own number would come back
/// an ulp off (7.89 → 7.890000000000001).
/// flip: `ui::moved_by_hand` counting a focused field as moved → fails at "x kept".
#[test]
fn a_click_through_a_nested_layers_x_writes_nothing() {
    let (mut rig, made) = Rig::new(|ids, root| {
        let (frame, a) = (ids.mint(), ids.mint());
        vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(300.0, 200.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: Some(Affine::translate((12.3, 0.0))),
                name: None,
            },
            rect(
                a,
                frame,
                (7.89, 30.0),
                (60.0, 40.0),
                RoundedRectRadii::default(),
            ),
        ]
    });
    let a = made[1];
    rig.app.session.selection.set_one(a);
    let before = rig.app.session.doc.get(a).unwrap().transform();
    let depth = rig.depth();
    // The digits, right of the field's `X` prefix.
    let at = rig.text_at("X", 0) + egui::vec2(30.0, 0.0);
    let focused = rig.click_through(at);
    assert_eq!(
        rig.app.session.doc.get(a).unwrap().transform(),
        before,
        "x kept"
    );
    assert_eq!(rig.depth(), depth, "and no step");
    assert!(focused, "the fixture: the click reached the field");
}

/// A click through a path's corner-radius field writes nothing: the field shows
/// the largest corner, 12, and a bare focus would round every corner to it.
/// flip: `ui::moved_by_hand` counting a focused field as moved → fails at "corners kept".
#[test]
fn a_click_through_a_paths_corner_radius_writes_nothing() {
    use mastik_core::kurbo::BezPath;
    let radii = vec![0.0, 0.0, 0.0, 12.0];
    let (mut rig, made) = Rig::new(|ids, root| {
        let id = ids.mint();
        let mut path = BezPath::new();
        path.move_to((0.0, 0.0));
        path.line_to((100.0, 0.0));
        path.line_to((100.0, 70.0));
        path.line_to((0.0, 70.0));
        path.close_path();
        vec![Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Path {
                path,
                corner_radii: radii.clone(),
                corner_smoothing: 0.0,
                mirror: Default::default(),
            },
            transform: Some(Affine::translate((37.0, 53.0))),
            name: None,
        }]
    });
    let id = made[0];
    rig.app.session.selection.set_one(id);
    let depth = rig.depth();
    let at = rig.text_at("12", 0);
    let focused = rig.click_through(at);
    let now = match rig.app.session.doc.get(id).map(|n| n.kind()) {
        Some(NodeKind::Path { corner_radii, .. }) => corner_radii.clone(),
        other => panic!("the fixture's path, not {other:?}"),
    };
    assert_eq!(now, radii, "corners kept");
    assert_eq!(rig.depth(), depth, "and no step");
    assert!(focused, "the fixture: the click reached the field");
}

/// A click through the stroke Weight of a stroke with its own width per side
/// writes nothing: setting a weight flattens the sides onto it.
/// flip: `ui::moved_by_hand` counting a focused field as moved → fails at "sides kept".
#[test]
fn a_click_through_the_weight_of_custom_sides_writes_nothing() {
    use mastik_core::StrokeSides;
    let sides = StrokeSides::Custom {
        top: 4.0,
        right: 0.0,
        bottom: 4.0,
        left: 0.0,
    };
    let (mut rig, made) = Rig::new(|ids, root| {
        let id = ids.mint();
        let mut strokes = stroke_of(mastik_core::peniko::Color::from_rgb8(20, 20, 20));
        strokes[0].value.width = 7.0;
        strokes[0].value.sides = sides;
        vec![
            rect(
                id,
                root,
                (37.0, 53.0),
                (120.0, 80.0),
                RoundedRectRadii::default(),
            ),
            Operation::SetStrokes { id, strokes },
        ]
    });
    let id = made[0];
    rig.app.session.selection.set_one(id);
    let depth = rig.depth();
    let at = rig.text_at("7", 0);
    let focused = rig.click_through(at);
    let stroke = rig.app.session.doc.get(id).unwrap().paint().strokes[0]
        .value
        .clone();
    assert_eq!(stroke.sides, sides, "sides kept");
    assert_eq!(rig.depth(), depth, "and no step");
    assert!(focused, "the fixture: the click reached the field");
}
