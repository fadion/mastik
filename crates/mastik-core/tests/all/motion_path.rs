//! A layer moving along another layer's outline (`Property::Path`): the door's
//! refusals, the pose it draws, the save format, and a path gone since.

use mastik_core::keying::{self, Refusal};
use mastik_core::kurbo::{Affine, BezPath, Point, RoundedRectRadii, Size};
use mastik_core::motion::eval::pose;
use mastik_core::motion::{Ease, Key, MotionError, Property, Track, Value};
use mastik_core::prototype::Easing;
use mastik_core::{
    Document, IdSource, Keyed, NodeId, NodeKind, Operation, Resolved, Transaction, io,
};

fn node(id: NodeId, parent: NodeId, kind: NodeKind, at: (f64, f64), name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index: 0,
        kind,
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    }
}

fn rect(w: f64, h: f64) -> NodeKind {
    NodeKind::Rect {
        size: Size::new(w, h),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    }
}

/// An L: right 100 px, then down 100 px.
fn ell() -> NodeKind {
    let mut path = BezPath::new();
    path.move_to((0.0, 0.0));
    path.line_to((100.0, 0.0));
    path.line_to((100.0, 100.0));
    NodeKind::Path {
        path,
        corner_radii: Vec::new(),
        corner_smoothing: 0.0,
        mirror: Default::default(),
    }
}

struct Fixture {
    doc: Document,
    ids: IdSource,
    card: NodeId,
    path: NodeId,
}

/// A screen holding a 10 px card at its origin and the L placed at (20, 30).
fn fixture() -> Fixture {
    let mut ids = IdSource::new(0x9A);
    let page = ids.mint();
    let mut doc = Document::new(page);
    let [screen, card, path] = [(); 3].map(|_| ids.mint());
    // The screen, a top-level frame, owns the timeline.
    let frame = NodeKind::Artboard {
        size: Size::new(400.0, 400.0),
        corner_radii: RoundedRectRadii::default(),
        corner_smoothing: 0.0,
    };
    doc.apply(&Transaction(vec![
        node(screen, page, frame, (0.0, 0.0), "Screen"),
        node(path, screen, ell(), (20.0, 30.0), "Route"),
        node(card, screen, rect(10.0, 10.0), (0.0, 0.0), "Card"),
    ]))
    .expect("seed");
    Fixture {
        doc,
        ids,
        card,
        path,
    }
}

fn linear(ms: u32, v: f64) -> Key {
    Key {
        ms,
        value: Value::Number(v),
        ease: Ease::Curve(Easing::Linear),
    }
}

fn along(ids: &mut IdSource, path: NodeId, turn: bool) -> Keyed<Track> {
    Keyed::new(
        ids.mint_item(),
        Track {
            property: Property::Path { layer: path, turn },
            keys: vec![linear(0, 0.0), linear(1000, 1.0)],
            by_parent: false,
        },
    )
}

/// The transform the pose at `ms` draws the card with.
fn drawn_at(f: &Fixture, ms: f64) -> Affine {
    let res = Resolved::rebuild(&f.doc);
    let n = f.doc.get(f.card).unwrap();
    let p = pose(n.tracks(), false, ms);
    let ops = keying::pose_ops(
        &f.doc,
        &res,
        f.card,
        n.transform(),
        &p,
        &keying::Fields::of(n),
    );
    ops.iter()
        .find_map(|op| match op {
            Operation::SetTransform { transform, .. } => Some(*transform),
            _ => None,
        })
        .unwrap_or_else(|| n.transform())
}

fn close(a: Point, b: Point) -> bool {
    (a - b).hypot() < 1e-3
}

/// The card travels the L's shape from where it stands at the design time: its
/// pivot moves by how far the path's point lies from the design distance's, and
/// turns with the tangent when the track says so.
///
/// flip: `keying::pose_ops` drawing the pose without `follow` → fails at
/// "half way along".
#[test]
fn a_layer_travels_the_paths_shape_from_its_design() {
    let mut f = fixture();
    let t = along(&mut f.ids, f.path, false);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![t],
        }]))
        .unwrap();
    let pivot = Point::new(5.0, 5.0);
    assert!(close(drawn_at(&f, 0.0) * pivot, pivot), "the design at 0%");
    let half = drawn_at(&f, 500.0) * pivot;
    assert!(
        close(half, Point::new(105.0, 5.0)),
        "half way along: {half:?}"
    );
    // Three quarters: on the down stroke, unturned.
    let m = drawn_at(&f, 750.0);
    assert!(close(m * pivot, Point::new(105.0, 55.0)), "{:?}", m * pivot);
    assert!(close(m * Point::new(10.0, 5.0), Point::new(110.0, 55.0)));

    // Turning with it: a quarter turn about the pivot on the down stroke.
    let t = along(&mut f.ids, f.path, true);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![t],
        }]))
        .unwrap();
    let m = drawn_at(&f, 750.0);
    assert!(close(m * pivot, Point::new(105.0, 55.0)));
    assert!(
        close(m * Point::new(10.0, 5.0), Point::new(105.0, 60.0)),
        "turned down: {:?}",
        m * Point::new(10.0, 5.0)
    );
}

/// A path track is refused beside a rotation or a scale on either side, a
/// layer cannot travel itself or a layer with no outline, and one path track
/// per timeline.
///
/// flip: `motion::check` skipping its path-and-turn test → fails at
/// `PathTurns`; `keyable` checking the path before the field → fails at "the
/// layer's refusal before the path's".
#[test]
fn the_door_refuses_a_path_that_would_turn() {
    let mut f = fixture();
    let turn = Keyed::new(
        f.ids.mint_item(),
        Track {
            property: Property::Rotation,
            keys: vec![linear(0, 0.0), linear(1000, 90.0)],
            by_parent: false,
        },
    );
    let path = along(&mut f.ids, f.path, false);
    assert_eq!(
        mastik_core::motion::check(&[path.clone(), turn.clone()]),
        Err(MotionError::PathTurns)
    );
    let twice = along(&mut f.ids, f.card, true);
    assert!(matches!(
        mastik_core::motion::check(&[path.clone(), twice]),
        Err(MotionError::DuplicateProperty(_))
    ));
    let p = Property::Path {
        layer: f.path,
        turn: false,
    };
    assert!(keying::keyable(&f.doc, f.card, p).is_ok());
    let own = Property::Path {
        layer: f.card,
        turn: false,
    };
    // The card is a rectangle, so it has an outline, but never its own.
    assert_eq!(keying::keyable(&f.doc, f.card, own), Err(Refusal::NoPath));
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![turn],
        }]))
        .unwrap();
    assert_eq!(keying::keyable(&f.doc, f.card, p), Err(Refusal::Turned));
    // The card's self-probe answers the layer's own refusal first: the Motion
    // path card reads anything but NoPath as the layer's.
    assert_eq!(
        keying::keyable(&f.doc, f.card, own),
        Err(Refusal::Turned),
        "the layer's refusal before the path's"
    );
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![path],
        }]))
        .unwrap();
    assert_eq!(
        keying::keyable(&f.doc, f.card, Property::ScaleX),
        Err(Refusal::OnPath)
    );
    assert!(keying::keyable(&f.doc, f.card, Property::X).is_ok());
}

/// A path track saves its layer by its wire id and loads as it was.
///
/// flip: `Property::Path`'s `path` written without `prototype::wire` → fails at
/// "the wire id".
#[test]
fn a_path_track_round_trips_through_the_file() {
    let mut f = fixture();
    let t = along(&mut f.ids, f.path, true);
    f.doc
        .apply(&Transaction(vec![Operation::SetTracks {
            id: f.card,
            tracks: vec![t],
        }]))
        .unwrap();
    let bytes = io::save(&f.doc).expect("saves");
    let text = String::from_utf8_lossy(&bytes);
    assert!(
        text.contains(&format!("\"layer\": \"{}\"", f.path.to_wire())),
        "the wire id"
    );
    let back = io::load(&bytes).expect("loads");
    assert_eq!(
        back.get(f.card).unwrap().tracks(),
        f.doc.get(f.card).unwrap().tracks()
    );
}

/// With its path deleted the track dangles, and the layer stands at its design.
///
/// flip: `keying::along` reading a deleted layer's outline → cannot (the layer
/// is gone); this pins that the reader skips rather than panics.
#[test]
fn a_dangling_path_leaves_the_layer_where_it_stands() {
    let mut f = fixture();
    let t = along(&mut f.ids, f.path, false);
    f.doc
        .apply(&Transaction(vec![
            Operation::SetTracks {
                id: f.card,
                tracks: vec![t],
            },
            Operation::DeleteNode { id: f.path },
        ]))
        .unwrap();
    let pivot = Point::new(5.0, 5.0);
    assert!(close(drawn_at(&f, 500.0) * pivot, pivot));
}

/// A follower under a parent whose transform is singular has no route, so
/// it stands where it is rather than taking a pose that is not a number.
///
/// flip: `keying::route` inverting the parent without asking
/// `affine_is_invertible` → still passes: `Route::new` refuses the outline the
/// singular inverse makes not a number, a second defence this test cannot
/// tell from the first.
#[test]
fn a_follower_under_a_singular_parent_has_no_route() {
    let mut f = fixture();
    let screen = f.doc.get(f.card).unwrap().parent().unwrap();
    let group = f.ids.mint();
    f.doc
        .apply(&Transaction(vec![
            node(group, screen, NodeKind::Group, (0.0, 0.0), "Flat"),
            Operation::Reparent {
                id: f.card,
                new_parent: group,
                index: 0,
            },
            Operation::SetTransform {
                id: group,
                transform: Affine::scale_non_uniform(0.0, 1.0),
            },
        ]))
        .expect("a flat group");
    let res = Resolved::rebuild(&f.doc);
    assert!(
        keying::route(&f.doc, &res, f.card, f.path).is_none(),
        "no route"
    );
}

/// A route is measured once while its outline and place stand, and measured
/// again when the path's shape or its place changes.
///
/// flip: `keying::route` keeping a measure without comparing the outline →
/// fails at "the new shape".
#[test]
fn a_route_is_measured_again_only_when_it_changes() {
    let mut f = fixture();
    let res = Resolved::rebuild(&f.doc);
    let first = keying::route(&f.doc, &res, f.card, f.path).expect("a route");
    let again = keying::route(&f.doc, &res, f.card, f.path).expect("a route");
    assert!(std::rc::Rc::ptr_eq(&first, &again), "kept while it stands");
    // Straight down 200 px: half way is (20, 130), not the L's corner.
    let mut line = BezPath::new();
    line.move_to((0.0, 0.0));
    line.line_to((0.0, 200.0));
    f.doc
        .apply(&Transaction(vec![Operation::SetGeometry {
            id: f.path,
            geometry: mastik_core::GeometryPatch::Path {
                path: line,
                corner_radii: Vec::new(),
                mirror: None,
            },
        }]))
        .unwrap();
    let res = Resolved::rebuild(&f.doc);
    let (p, _) = keying::route(&f.doc, &res, f.card, f.path)
        .expect("a route")
        .at(0.5);
    assert!(close(p, Point::new(20.0, 130.0)), "the new shape: {p:?}");
    f.doc
        .apply(&Transaction(vec![Operation::SetTransform {
            id: f.path,
            transform: Affine::translate((60.0, 30.0)),
        }]))
        .unwrap();
    let res = Resolved::rebuild(&f.doc);
    let (p, _) = keying::route(&f.doc, &res, f.card, f.path)
        .expect("a route")
        .at(0.5);
    assert!(close(p, Point::new(60.0, 130.0)), "the new place: {p:?}");
}

/// The design distance is read as the timeline plays the track: a key past
/// the timeline's end plays nowhere, so at a design time of the full length
/// the distance is the last key within it, held, as with the key gone.
/// flip: `keying::along` sampling every key → fails at "the last key within".
#[test]
fn the_design_distance_leaves_out_a_key_past_the_end() {
    use mastik_core::motion::Timeline;
    let mut f = fixture();
    let screen = f.doc.get(f.card).unwrap().parent().unwrap();
    f.doc
        .apply(&Transaction(vec![Operation::SetTimeline {
            id: screen,
            timeline: Some(Timeline {
                length_ms: 1000,
                design_ms: 1000,
                ..Timeline::default()
            }),
        }]))
        .unwrap();
    let path = f.path;
    let mut track = |keys: Vec<Key>| {
        vec![Keyed::new(
            f.ids.mint_item(),
            Track {
                property: Property::Path {
                    layer: path,
                    turn: false,
                },
                keys,
                by_parent: false,
            },
        )]
    };
    let past = track(vec![linear(0, 0.0), linear(600, 0.5), linear(1500, 1.0)]);
    let within = track(vec![linear(0, 0.0), linear(600, 0.5)]);
    let res = Resolved::rebuild(&f.doc);
    // The offset from the design to the path's start.
    let at_start = pose(&within, false, 0.0);
    let read = |tracks: &[Keyed<Track>]| {
        let (offset, _) = keying::along(&f.doc, &res, f.card, tracks, &at_start);
        offset
    };
    let (got, want) = (read(&past), read(&within));
    assert!(
        (got - want).hypot() < 1e-6,
        "the last key within: {got:?} against {want:?}"
    );
}
