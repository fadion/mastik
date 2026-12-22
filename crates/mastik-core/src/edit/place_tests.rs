//! What a layer's X, Y and rotation are measured from, and that a place written
//! is the place read back.

use super::*;
use crate::IdSource;

/// A document built layer by layer, each made at a transform in its parent.
struct Built {
    doc: Document,
    ids: IdSource,
}

impl Built {
    fn new() -> Self {
        let mut ids = IdSource::new(1);
        let doc = Document::new(ids.mint());
        Self { doc, ids }
    }

    fn add(&mut self, parent: NodeId, kind: NodeKind, at: Affine) -> NodeId {
        let id = self.ids.mint();
        let index = self.doc.get(parent).unwrap().children().len();
        self.apply(Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: Some(at),
            name: None,
        });
        id
    }

    fn apply(&mut self, op: Operation) {
        self.doc.apply(&Transaction(vec![op])).unwrap();
    }

    fn page(&self) -> NodeId {
        self.doc.first_page()
    }

    fn res(&self) -> Resolved {
        Resolved::rebuild(&self.doc)
    }

    fn at(&self, id: NodeId) -> Point {
        position_of(&self.doc, &self.res(), id).unwrap()
    }
}

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    }
}

fn frame(w: f64, h: f64) -> NodeKind {
    NodeKind::Artboard {
        size: Size::new(w, h),
        corner_radii: Default::default(),
        corner_smoothing: 0.0,
    }
}

fn move_to(x: f64, y: f64) -> Affine {
    Affine::translate((x, y))
}

fn near(a: Point, b: (f64, f64)) -> bool {
    (a - Point::from(b)).hypot() < 1e-6
}

/// A layer is measured from the nearest frame, past any plain group between.
/// flip: `is_reference` answering true for a plain group → fails at "past the group".
#[test]
fn a_layer_is_measured_from_the_nearest_frame_past_plain_groups() {
    let mut b = Built::new();
    let page = b.page();
    let outer = b.add(page, frame(400.0, 400.0), move_to(1000.0, 500.0));
    let inner = b.add(outer, frame(200.0, 200.0), move_to(50.0, 60.0));
    let group = b.add(inner, NodeKind::Group, move_to(7.0, 9.0));
    let dot = b.add(group, rect(10.0, 10.0), move_to(3.0, 1.0));

    assert!(near(b.at(outer), (1000.0, 500.0)), "a top frame, the page");
    assert!(near(b.at(inner), (50.0, 60.0)), "a frame in a frame");
    assert!(near(b.at(dot), (10.0, 10.0)), "past the group");
    assert_eq!(reference_of(&b.doc, &b.res(), dot), Some(inner));
    assert_eq!(reference_of(&b.doc, &b.res(), outer), None);
}

/// A group with a layout has edges, so its layers are measured from it.
/// flip: `is_reference` without its `used_frame` half → fails at "the laid group".
#[test]
fn a_group_with_a_layout_is_measured_from() {
    let mut b = Built::new();
    let page = b.page();
    let board = b.add(page, frame(400.0, 400.0), move_to(100.0, 100.0));
    let group = b.add(board, NodeKind::Group, move_to(20.0, 30.0));
    let dot = b.add(group, rect(10.0, 10.0), Affine::IDENTITY);
    b.apply(Operation::SetDisplay {
        id: group,
        display: Some(crate::container::Display::Flex(Default::default())),
    });
    assert_eq!(
        reference_of(&b.doc, &b.res(), dot),
        Some(group),
        "the laid group"
    );
}

/// The place written is the place read, whatever turns the frame, the group
/// between or the layer itself, and a side not given does not move.
/// flip: `moved_in` shifting by `by` uncarried → fails at "on the page: turned frame".
#[test]
fn a_place_written_is_read_back_under_turned_and_mirrored_ancestors() {
    let turn = |d: f64| Affine::rotate(d.to_radians());
    for (label, board_at, group_at, dot_at) in [
        ("plain", move_to(300.0, 40.0), move_to(5.0, 5.0), turn(0.0)),
        ("turned frame", turn(30.0), move_to(5.0, 5.0), turn(0.0)),
        ("turned group", move_to(300.0, 40.0), turn(70.0), turn(15.0)),
        ("mirrored", Affine::FLIP_X, turn(20.0), Affine::FLIP_Y),
    ] {
        let mut b = Built::new();
        let page = b.page();
        let board = b.add(page, frame(400.0, 400.0), board_at);
        let group = b.add(board, NodeKind::Group, group_at);
        let dot = b.add(group, rect(20.0, 10.0), move_to(30.0, 30.0) * dot_at);
        let before = b.at(dot);
        let transform =
            positioned_at(&b.doc, &b.res(), dot, Some(16.0), None).expect("a place to write");
        b.apply(Operation::SetTransform { id: dot, transform });
        assert!(near(b.at(dot), (16.0, before.y)), "read back: {label}");

        let transform =
            page_positioned_at(&b.doc, &b.res(), dot, Some(1.0), Some(2.0)).expect("a page place");
        b.apply(Operation::SetTransform { id: dot, transform });
        let on_page = page_position_of(&b.doc, &b.res(), dot).unwrap();
        assert!(near(on_page, (1.0, 2.0)), "on the page: {label}");
    }
}

/// A flipped layer's X is its drawn left, and a stroke does not move it.
/// flip: `corner_of` carrying the box's own corner → fails at "drawn left".
#[test]
fn a_flipped_stroked_layer_reads_its_drawn_left() {
    let mut b = Built::new();
    let page = b.page();
    let dot = b.add(
        page,
        rect(40.0, 10.0),
        move_to(100.0, 20.0) * Affine::FLIP_X,
    );
    b.apply(Operation::SetStrokes {
        id: dot,
        strokes: keyed_by_position([Stroke {
            width: 8.0,
            ..Default::default()
        }]),
    });
    assert!(near(b.at(dot), (60.0, 20.0)), "drawn left: {:?}", b.at(dot));
}

/// Several layers share the nearest frame round them all, and the page when
/// their top frames differ.
/// flip: `shared_reference` answering the first layer's own → fails at "two cards".
#[test]
fn several_layers_share_the_nearest_frame_round_them_all() {
    let mut b = Built::new();
    let page = b.page();
    let screen = b.add(page, frame(400.0, 400.0), move_to(100.0, 0.0));
    let other = b.add(page, frame(400.0, 400.0), move_to(900.0, 0.0));
    let cards = [10.0, 210.0].map(|x| b.add(screen, frame(100.0, 100.0), move_to(x, 0.0)));
    let dots = cards.map(|c| b.add(c, rect(10.0, 10.0), Affine::IDENTITY));
    let beside = b.add(cards[0], rect(10.0, 10.0), Affine::IDENTITY);
    let far = b.add(other, rect(10.0, 10.0), Affine::IDENTITY);
    let res = b.res();
    let shared = |ids: &[NodeId]| shared_reference(&b.doc, &res, ids);
    assert_eq!(shared(&[dots[0], beside]), Some(cards[0]), "one card");
    assert_eq!(shared(&dots), Some(screen), "two cards");
    assert_eq!(shared(&[dots[0], far]), None, "two screens");
    assert_eq!(shared(&[]), None);
}

/// A place in the frame, carried into a plain group's own coordinates, is where
/// a new layer in that group lands; under the frame itself nothing is carried.
/// flip: `reference_in` answering the identity for a group → fails at "in the group".
#[test]
fn a_new_layers_place_is_carried_into_a_plain_group() {
    let mut b = Built::new();
    let page = b.page();
    let board = b.add(page, frame(400.0, 400.0), move_to(100.0, 0.0));
    let group = b.add(board, NodeKind::Group, move_to(70.0, 90.0));
    let res = b.res();
    assert_eq!(reference_in(&b.doc, &res, board), Affine::IDENTITY);
    assert_eq!(reference_in(&b.doc, &res, page), Affine::IDENTITY);
    let p = reference_in(&b.doc, &res, group) * Point::new(16.0, 20.0);
    let dot = b.add(group, rect(10.0, 10.0), Affine::translate(p.to_vec2()));
    assert!(near(b.at(dot), (16.0, 20.0)), "in the group");
}

/// An angle is set and read in the frame's space: a layer in a turned or a
/// mirrored frame reads the angle it was given, about the centre it had.
/// flip: `turned_to` turning in world space → fails at "mirrored: reads back".
#[test]
fn an_angle_is_measured_in_the_frames_space() {
    for (label, board_at) in [
        ("turned", Affine::rotate(0.5)),
        ("mirrored", Affine::FLIP_X * Affine::rotate(0.2)),
    ] {
        let mut b = Built::new();
        let page = b.page();
        let board = b.add(page, frame(400.0, 400.0), board_at);
        let dot = b.add(board, rect(40.0, 10.0), move_to(50.0, 50.0));
        let angle = |b: &Built| {
            let placed = placed_in_reference(&b.doc, &b.res(), dot).unwrap();
            shown_angle(b.doc.get(dot).unwrap().kind(), placed)
        };
        assert!(angle(&b).abs() < 1e-9, "{label}: square with its frame");
        let centre = |b: &Built| b.doc.get(dot).unwrap().transform() * Point::new(20.0, 5.0);
        let held = centre(&b);
        let tx = turned_to(&b.doc, &b.res(), dot, 0.7).expect("a turn");
        b.doc.apply(&tx).unwrap();
        assert!((angle(&b) - 0.7).abs() < 1e-9, "{label}: reads back");
        assert!((centre(&b) - held).hypot() < 1e-6, "{label}: its centre");
    }
}
