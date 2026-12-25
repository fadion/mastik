//! The Transform card's X, Y and rotation read and write in the frame round the
//! layer, for one layer and for several.

use super::{MultiEdit, MultiField};
use crate::app::MastikApp;
use eframe::egui;
use mastik_core::kurbo::{Affine, Point, RoundedRectRadii, Size};
use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction, edit};

struct F {
    ctx: egui::Context,
    app: MastikApp,
    /// A 400 × 300 frame at (1000, 500), turned as asked.
    board: NodeId,
    /// A 40 × 20 rect at (16, 24) in a plain group whose origin is at (5, 7).
    dot: NodeId,
    /// A second one, at (116, 84) in the frame itself.
    other: NodeId,
}

fn fixture(turn: Affine) -> F {
    let ctx = crate::theme::test_context();
    crate::theme::install(&ctx);
    let mut app = MastikApp::headless(&ctx);
    let mut ids = IdSource::new(0x3A);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let (board, group, dot, other) = (ids.mint(), ids.mint(), ids.mint(), ids.mint());
    let make = |id, parent, kind, at: Affine| Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(at),
        name: None,
    };
    let rect = || NodeKind::Rect {
        size: Size::new(40.0, 20.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let frame = NodeKind::Artboard {
        size: Size::new(400.0, 300.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    let at = |x: f64, y: f64| Affine::translate((x, y));
    doc.apply(&Transaction(vec![
        make(board, page, frame, at(1000.0, 500.0) * turn),
        make(group, board, NodeKind::Group, at(5.0, 7.0)),
        make(dot, group, rect(), at(11.0, 17.0)),
        make(other, board, rect(), at(116.0, 84.0)),
    ]))
    .expect("build");
    app.session.adopt_document(doc, None);
    app.session.selection.set_one(dot);
    F {
        ctx,
        app,
        board,
        dot,
        other,
    }
}

impl F {
    /// One pass of the card over the first selected layer; every text drawn, with
    /// where it is.
    fn card(&mut self, events: Vec<egui::Event>) -> Vec<(String, egui::Pos2)> {
        let id = self.app.session.selection.ids()[0];
        let world = self.app.session.preview_world_transform(id).unwrap();
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(280.0, 900.0),
            )),
            events,
            ..Default::default()
        };
        let size = Some(Size::new(40.0, 20.0));
        let app = &mut self.app;
        let out = self.ctx.run_ui(input, |ui| {
            app.inspector_transform(ui, id, world.as_coeffs(), size)
        });
        let mut texts = Vec::new();
        for shape in &out.shapes {
            collect(&shape.shape, &mut texts);
        }
        texts
    }

    fn at(&self, id: NodeId) -> Point {
        let s = &self.app.session;
        edit::position_of(&s.doc, &s.resolved, id).unwrap()
    }
}

fn collect(shape: &egui::Shape, into: &mut Vec<(String, egui::Pos2)>) {
    match shape {
        egui::Shape::Text(t) => {
            into.push((
                t.galley.text().to_owned(),
                t.visual_bounding_rect().center(),
            ));
        }
        egui::Shape::Vec(v) => v.iter().for_each(|s| collect(s, into)),
        _ => {}
    }
}

fn near(a: Point, b: (f64, f64)) -> bool {
    (a - Point::from(b)).hypot() < 1e-6
}

/// The card shows a nested layer's place in its frame, past the group between,
/// and a number typed over it lands there, in a turned frame too.
/// flip: `placed_in_reference` answering `world` → fails at "shows"; `world_of_placed`
/// leaving out the space → fails at "lands".
#[test]
fn the_card_shows_and_writes_the_place_in_the_frame() {
    for turn in [Affine::IDENTITY, Affine::rotate(0.5), Affine::FLIP_X] {
        let mut f = fixture(turn);
        f.card(Vec::new());
        let texts = f.card(Vec::new());
        let find = |s: &str| texts.iter().find(|(t, _)| t == s).map(|(_, at)| *at);
        assert!(find("24").is_some(), "shows Y: {texts:?}");
        let x = find("16").unwrap_or_else(|| panic!("shows X: {texts:?}"));

        let click = |pressed| egui::Event::PointerButton {
            pos: x,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        let enter = egui::Event::Key {
            key: egui::Key::Enter,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        for events in [
            vec![egui::Event::PointerMoved(x)],
            vec![click(true)],
            vec![click(false)],
            vec![],
            vec![egui::Event::Text("60".into())],
            vec![enter],
            vec![],
        ] {
            f.card(events);
        }
        assert!(near(f.at(f.dot), (60.0, 24.0)), "lands: {:?}", f.at(f.dot));
        assert_eq!(f.app.session.history.undo_depth(), 1, "one step");
    }
}

/// A layer's numbers hold still while its frame is dragged.
/// flip: `placed_in_reference` reading the committed frame → fails at "holds".
#[test]
fn a_dragged_frame_does_not_move_its_layers_numbers() {
    let f = &mut fixture(Affine::IDENTITY);
    f.app
        .session
        .set_preview(&Transaction(vec![Operation::SetTransform {
            id: f.board,
            transform: Affine::translate((-300.0, 80.0)),
        }]));
    let s = &f.app.session;
    let world = s.preview_world_transform(f.dot).unwrap();
    assert!(
        near(world * Point::ZERO, (-284.0, 104.0)),
        "fixture: it moves"
    );
    let placed = s.placed_in_reference(f.dot, world);
    assert!(near(placed * Point::ZERO, (16.0, 24.0)), "holds");
}

/// Editing a path's points reads and writes them in the frame too, so X does not
/// jump on the way in, and several layers read a line's own angle.
/// flip: `points_transform` with the world for its space → fails at "a point's X".
#[test]
fn points_and_lines_are_read_in_the_frame() {
    let mut f = fixture(Affine::rotate(0.5));
    let (path, line) = (f.app.session.ids.mint(), f.app.session.ids.mint());
    let mut outline = mastik_core::kurbo::BezPath::new();
    outline.move_to((0.0, 0.0));
    outline.line_to((50.0, 0.0));
    outline.line_to((50.0, 50.0));
    let make = |id, kind| Operation::CreateNode {
        id,
        parent: f.board,
        index: 0,
        kind,
        transform: Some(Affine::translate((33.0, 44.0))),
        name: None,
    };
    let kinds = Transaction(vec![
        make(
            path,
            NodeKind::Path {
                path: outline,
                corner_radii: Vec::new(),
                corner_smoothing: 0.0,
                mirror: mastik_core::symmetry::PathMirror::NONE,
            },
        ),
        make(
            line,
            NodeKind::Line {
                end: Point::new(30.0, 30.0),
            },
        ),
    ]);
    assert!(f.app.session.commit(kinds));
    f.app.points.set_one(path, (0, 1));
    let out = f.ctx.run_ui(Default::default(), |ui| {
        f.app.points_transform(ui, path);
    });
    let mut texts = Vec::new();
    for s in &out.shapes {
        collect(&s.shape, &mut texts);
    }
    // The X row's own number: an anchor's handles, below, read 83 too.
    let row = texts.iter().find(|(t, _)| t == "X").expect("the X field").1;
    assert!(
        texts
            .iter()
            .any(|(t, at)| t == "83" && (at.y - row.y).abs() < 4.0),
        "a point's X: {texts:?}"
    );

    f.app.session.selection.set(vec![line, f.dot]);
    assert!(
        f.app.shared_angle(MultiField::Rotation).is_none(),
        "45 and 0"
    );
    let tx = f
        .app
        .multi_transform_tx(MultiField::Rotation, MultiEdit::Absolute(20.0));
    assert!(f.app.session.commit(tx));
    let shown = f.app.shared_angle(MultiField::Rotation).expect("one angle");
    assert!((shown.to_degrees() - 20.0).abs() < 1e-6, "both at 20");
}

/// An empty group has no box, so it does not pull a selection's X and Y to its
/// own origin.
/// flip: `multi_box` counting a layer with no box → fails at "the rect's".
#[test]
fn an_empty_group_does_not_move_the_selections_corner() {
    let mut f = fixture(Affine::IDENTITY);
    let empty = f.app.session.ids.mint();
    assert!(
        f.app
            .session
            .commit(Transaction(vec![Operation::CreateNode {
                id: empty,
                parent: f.board,
                index: 0,
                kind: NodeKind::Group,
                transform: Some(Affine::translate((2.0, 3.0))),
                name: None,
            }]))
    );
    f.app.session.selection.set(vec![empty, f.dot]);
    let at = f.app.multi_box().expect("a box").extent.origin();
    assert!(near(at, (16.0, 24.0)), "the rect's: {at:?}");
}

/// Several stroked layers' W and H are the box X and Y start, strokes left out
/// and along the frame's axes: a typed W lands on the number and holds X and Y,
/// and `Ctrl`+arrow steps the same box.
/// flip: `multi_box` measuring `world_bounds` → fails at "less the strokes";
/// `multi_resize_tx` aiming its corner uncarried by the frame → fails at "typed".
#[test]
fn several_layers_are_sized_without_their_strokes_along_the_frame() {
    let mut f = fixture(Affine::rotate(0.5));
    let pair = [f.dot, f.other];
    let stroke = mastik_core::Stroke {
        width: 8.0,
        ..Default::default()
    };
    let strokes = pair.map(|id| Operation::SetStrokes {
        id,
        strokes: mastik_core::item::keyed_by_position([stroke.clone()]),
    });
    assert!(f.app.session.commit(Transaction(strokes.to_vec())));
    f.app.session.selection.set(pair.to_vec());
    let shown = |f: &F| f.app.multi_box().expect("a box").extent;
    let is = |f: &F, w: f64, h: f64| {
        let b = shown(f);
        near(b.origin(), (16.0, 24.0))
            && (b.width() - w).abs() < 1e-6
            && (b.height() - h).abs() < 1e-6
    };
    assert!(is(&f, 140.0, 80.0), "less the strokes: {:?}", shown(&f));

    let tx = f
        .app
        .multi_transform_tx(MultiField::W, MultiEdit::Absolute(280.0));
    assert!(f.app.session.commit(tx));
    assert!(is(&f, 280.0, 80.0), "typed: {:?}", shown(&f));

    f.app.size_step(mastik_core::kurbo::Vec2::new(0.0, 10.0));
    assert!(is(&f, 280.0, 90.0), "stepped: {:?}", shown(&f));
}

/// Over several layers at the playhead the card reads where they are drawn, and a
/// number typed there is where they are drawn next.
/// flip: `multi_box` over the committed tree → fails at "as drawn"; `shared_angle`
/// over it → fails at "the angle drawn"; `multi_transform_tx` built outside
/// `as_drawn` → fails at "lands".
#[test]
fn several_layers_at_the_playhead_are_read_as_drawn() {
    use mastik_core::Keyed;
    use mastik_core::motion::{Ease, Key, Property, Track, Value};
    let mut f = fixture(Affine::IDENTITY);
    let third = f.app.session.ids.mint();
    let tracks = |ids: &mut IdSource| {
        [(Property::X, 40.0), (Property::Rotation, 90.0)]
            .map(|(property, to)| {
                let key = |ms, v| Key {
                    ms,
                    value: Value::Number(v),
                    ease: Ease::default(),
                };
                Keyed::new(
                    ids.mint_item(),
                    Track {
                        property,
                        keys: vec![key(0, 0.0), key(500, to)],
                        by_parent: false,
                    },
                )
            })
            .to_vec()
    };
    let ids = &mut f.app.session.ids;
    let ops = vec![
        Operation::CreateNode {
            id: third,
            parent: f.board,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(20.0, 20.0),
                corner_radii: RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((200.0, 100.0))),
            name: None,
        },
        Operation::SetTracks {
            id: f.other,
            tracks: tracks(ids),
        },
        Operation::SetTracks {
            id: third,
            tracks: tracks(ids),
        },
    ];
    assert!(f.app.session.commit(Transaction(ops)));
    f.app.session.selection.set(vec![f.other, third]);
    f.app.set_motion_mode(true);
    f.app.motion_seek(500.0);
    f.app.session.refresh_playhead();

    // `other` is 40 × 20 at (116, 84), turned about its centre and moved 40.
    let left = |f: &F| f.app.multi_box().expect("a box").extent.x0;
    let angle = |f: &F| {
        f.app
            .shared_angle(MultiField::Rotation)
            .expect("one angle")
            .to_degrees()
    };
    assert!((left(&f) - 166.0).abs() < 1e-6, "as drawn: {}", left(&f));
    assert!((angle(&f) - 90.0).abs() < 1e-6, "the angle drawn");

    let tx = f
        .app
        .multi_transform_tx(MultiField::X, MultiEdit::Absolute(150.0));
    assert!(f.app.commit_edit(tx));
    f.app.session.refresh_playhead();
    assert!((left(&f) - 150.0).abs() < 1e-6, "lands: {}", left(&f));

    let tx = f
        .app
        .multi_transform_tx(MultiField::Rotation, MultiEdit::Absolute(45.0));
    assert!(f.app.commit_edit(tx));
    f.app.session.refresh_playhead();
    assert!((angle(&f) - 45.0).abs() < 1e-6, "typed: {}", angle(&f));
}

/// Level lines are 0 high together, and leaving H untouched asks for no resize;
/// W still widens them, level as they were.
/// flip: `multi_transform_in`'s `side` flooring an unchanged side at 1 → fails at
/// "untouched".
#[test]
fn level_lines_keep_their_height_of_nothing() {
    let mut f = fixture(Affine::IDENTITY);
    let lines = [f.app.session.ids.mint(), f.app.session.ids.mint()];
    let ops = lines
        .iter()
        .enumerate()
        .map(|(i, id)| Operation::CreateNode {
            id: *id,
            parent: f.board,
            index: 0,
            kind: NodeKind::Line {
                end: Point::new(50.0, 0.0),
            },
            transform: Some(Affine::translate((20.0 + 70.0 * i as f64, 40.0))),
            name: None,
        });
    let ops = ops.collect();
    assert!(f.app.session.commit(Transaction(ops)));
    f.app.session.selection.set(lines.to_vec());
    let size = |f: &F| f.app.multi_box().expect("a box").extent.size();
    assert_eq!(size(&f), Size::new(120.0, 0.0), "fixture: level");
    let tx = f
        .app
        .multi_transform_tx(MultiField::H, MultiEdit::Nudge(0.0));
    assert!(tx.0.is_empty(), "untouched: {tx:?}");
    let tx = f
        .app
        .multi_transform_tx(MultiField::W, MultiEdit::Absolute(240.0));
    assert!(f.app.session.commit(tx));
    let now = size(&f);
    assert!(
        (now.width - 240.0).abs() < 1e-6 && now.height.abs() < 1e-6,
        "wider and level: {now:?}"
    );
}

/// Several layers of one frame show the left and top of them all in that frame,
/// and a typed X carries each along the frame's own axis.
/// flip: `multi_transform_tx` moving by the shown distance uncarried → fails at
/// "along the frame".
#[test]
fn several_layers_are_measured_from_the_frame_they_share() {
    let mut f = fixture(Affine::rotate(0.5));
    let pair = [f.dot, f.other];
    f.app.session.selection.set(pair.to_vec());
    let at = f.app.multi_box().expect("a box").extent.origin();
    assert!(near(at, (16.0, 24.0)), "in the frame: {at:?}");
    assert!(
        f.app
            .shared_angle(MultiField::Rotation)
            .is_some_and(|a| a.abs() < 1e-9),
        "square with the frame"
    );
    let tx = f
        .app
        .multi_transform_tx(MultiField::X, MultiEdit::Absolute(36.0));
    assert!(f.app.session.commit(tx));
    assert!(near(f.at(f.dot), (36.0, 24.0)), "along the frame");
    assert!(near(f.at(f.other), (136.0, 84.0)), "both of them");

    let tx = f
        .app
        .multi_transform_tx(MultiField::Rotation, MultiEdit::Absolute(30.0));
    assert!(f.app.session.commit(tx));
    let shown = f.app.shared_angle(MultiField::Rotation).expect("one angle");
    assert!(
        (shown.to_degrees() - 30.0).abs() < 1e-6,
        "in the frame's space"
    );
}
