//! Asset placement without the panel: the credits an icon or photo carries, which
//! layers can take a photo, and the transaction filling them. The assets panel and
//! the MCP's `place_asset` both build their edits here.

use super::sets::SetSpec;
use mastik_core::{NodeId, NodeKind, Operation, Transaction};

/// What an icon's `currentColor` becomes: the ink a new text layer draws in,
/// which has no fill of its own and reads as black.
pub(crate) const ICON_INK: &str = "#000000";

/// Today as the credit records it, `YYYY-MM-DD` (UTC).
pub(crate) fn today() -> String {
    let (y, m, d) = crate::library::clock::civil_from_unix(crate::library::clock::now());
    format!("{y:04}-{m:02}-{d:02}")
}

/// An icon's credit: the set's licence and author, and for a set whose licence
/// asks for it (CC BY), the attribution the Credits card lists.
pub(crate) fn icon_credit(spec: &SetSpec, today: &str) -> mastik_core::Credit {
    let author = match spec.key {
        "font-awesome" => "Font Awesome".to_string(),
        _ => spec.author.to_string(),
    };
    mastik_core::Credit {
        kind: mastik_core::CreditKind::Icon,
        text: format!("Icons by {author}, {}", spec.licence),
        author,
        author_url: String::new(),
        provider: spec.name.to_string(),
        provider_url: spec.home.to_string(),
        source_url: String::new(),
        licence: spec.licence.to_string(),
        licence_url: spec.licence_url.to_string(),
        required: spec.credit_required,
        inserted: today.to_string(),
    }
}

/// An icon ready to lay down: its name, its square markup
/// ([`super::sets::Icon::squared`]), the side of that square and its credit.
pub(crate) struct IconArt<'a> {
    pub(crate) name: &'a str,
    pub(crate) svg: &'a str,
    pub(crate) side: f64,
    pub(crate) credit: &'a mastik_core::Credit,
}

/// `art` as layers under `parent`, credited: a frame `side` square holding the
/// importer's group, pinned to scale with it, so icons of one size line up whatever
/// each one draws. The group alone where a frame would be a screen (straight on the
/// page) or is refused (under a boolean or a mask).
pub(crate) fn icon_layers(
    doc: &mastik_core::Document,
    ids: &mut mastik_core::IdSource,
    parent: NodeId,
    index: usize,
    art: &IconArt<'_>,
) -> Result<mastik_core::svg_in::Import, String> {
    let unread = || format!("{} could not be read", art.name);
    let mut out = mastik_core::svg_in::import(art.svg, ids, parent, index, None)
        .map_err(|e| format!("{}: {e}", unread()))?;
    if out.shapes == 0 {
        return Err(unread());
    }
    if let Some(Operation::CreateNode { name, .. }) =
        crate::import::vector::root_op(&mut out.tx, out.root)
    {
        *name = Some(art.name.to_owned());
    }
    if !doc.is_page(parent) && doc.frame_may_sit_under(parent) {
        frame_icon(&mut out, ids, parent, index, art).ok_or_else(unread)?;
    }
    out.tx.0.push(Operation::SetCredit {
        id: out.root,
        credit: Some(Box::new(art.credit.clone())),
    });
    Ok(out)
}

/// Put `out`'s group in a new frame `art.side` square, which becomes its root.
/// No fill and no clip: the frame draws nothing, cuts no stroke, and *Ungroup*
/// lets it go.
fn frame_icon(
    out: &mut mastik_core::svg_in::Import,
    ids: &mut mastik_core::IdSource,
    parent: NodeId,
    index: usize,
    art: &IconArt<'_>,
) -> Option<()> {
    let (group, frame) = (out.root, ids.mint());
    let size = mastik_core::kurbo::Size::new(art.side, art.side);
    let Some(Operation::CreateNode {
        parent: under,
        index: at,
        ..
    }) = crate::import::vector::root_op(&mut out.tx, group)
    else {
        return None;
    };
    (*under, *at) = (frame, 0);
    let make = |parent, index| Operation::CreateNode {
        id: frame,
        parent,
        index,
        kind: NodeKind::Artboard {
            size,
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        },
        transform: None,
        name: Some(art.name.to_owned()),
    };
    // The art's box is read off a document of its own, not a copy of the whole one.
    let mut probe = mastik_core::Document::new(mastik_core::IdSource::new(1).mint());
    let page = probe.first_page();
    let mut alone = vec![make(page, 0)];
    alone.extend(out.tx.0.iter().cloned());
    probe.apply(&Transaction(alone)).ok()?;
    let drawn = mastik_core::Resolved::rebuild(&probe).contents_box(&probe, group)?;
    let local = probe.get(group)?.transform();

    out.tx.0.insert(0, make(parent, index));
    out.tx.0.push(Operation::SetClip {
        id: frame,
        clip: false,
    });
    out.tx.0.push(Operation::SetInsets {
        id: group,
        insets: mastik_core::container::scale_pins(size, local, drawn),
    });
    out.root = frame;
    Some(())
}

/// Whether a layer can take a photo as its fill: a closed shape or a frame,
/// unlocked, and not part of an inserted icon, on itself or an ancestor — a layer
/// holds one credit, and the photo's would take the place of the icon's (a CC BY
/// set's attribution) once the icon is ungrouped. Never in a list's copy, which
/// the next regeneration makes again from its template.
pub(crate) fn fillable(doc: &mastik_core::Document, id: NodeId) -> bool {
    let in_icon = doc
        .self_and_ancestors(id)
        .filter_map(|a| doc.get(a))
        .any(|n| {
            n.credit()
                .is_some_and(|c| c.kind == mastik_core::CreditKind::Icon)
        });
    doc.get(id).is_some_and(|n| {
        n.kind().takes_paint()
            && !matches!(
                n.kind(),
                NodeKind::Text { .. }
                    | NodeKind::Line { .. }
                    | NodeKind::Spiral { .. }
                    | NodeKind::Arc { .. }
            )
    }) && !in_icon
        && !mastik_core::query::is_effectively_locked(doc, id)
        && mastik_core::list::copy_owner(doc, id).is_none()
}

/// The transaction giving `id` `image` as its fill, framed to fill the layer:
/// its picture fill replaced, else its top fill, else a new fill.
pub(crate) fn fill_tx(
    doc: &mastik_core::Document,
    id: NodeId,
    image: &crate::app::LoadedImage,
) -> Option<Transaction> {
    let paint = doc.get(id)?.paint();
    match mastik_core::edit::croppable_fill(paint).or_else(|| paint.fills.len().checked_sub(1)) {
        Some(index) => mastik_core::build::replace_image_fill(
            doc,
            id,
            index,
            &image.id,
            Some(image.entry.clone()),
        ),
        None => {
            let mut ops = Vec::new();
            if !doc.has_image(&image.id) {
                ops.push(Operation::AddImage {
                    id: image.id.clone(),
                    entry: image.entry.clone(),
                });
            }
            ops.push(Operation::SetFills {
                id,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(image.id.clone()).into(),
                    visible: true,
                }]),
            });
            Some(Transaction(ops))
        }
    }
}

/// Why [`fill_photos_tx`] left a layer out.
pub(crate) enum NotFilled {
    /// No longer [`fillable`]: locked, changed or part of an icon meanwhile.
    NotFillable,
    /// [`fill_tx`] found no way to give it the picture.
    NoFill,
    /// The document refused the fill, with why.
    Refused(String),
}

/// *Fill with photo* for each `(layer, picture, credit)`, as one transaction: each
/// fill built by [`fill_tx`] and credited against the document the ones before it
/// leave, so two photos on one layer stack as two steps would. Beside it, per item
/// in order, whether that layer was filled; a layer left out leaves the rest to fill.
pub(crate) fn fill_photos_tx<'a>(
    doc: &mastik_core::Document,
    fills: impl IntoIterator<Item = (NodeId, &'a crate::app::LoadedImage, mastik_core::Credit)>,
) -> (Transaction, Vec<Result<(), NotFilled>>) {
    let mut advanced = doc.clone();
    let mut ops = Vec::new();
    let mut outcomes = Vec::new();
    for (id, image, credit) in fills {
        if !fillable(&advanced, id) {
            outcomes.push(Err(NotFilled::NotFillable));
            continue;
        }
        let Some(mut tx) = fill_tx(&advanced, id, image) else {
            outcomes.push(Err(NotFilled::NoFill));
            continue;
        };
        tx.0.push(Operation::SetCredit {
            id,
            credit: Some(Box::new(credit)),
        });
        match advanced.apply(&tx) {
            Ok(_) => {
                ops.extend(tx.0);
                outcomes.push(Ok(()));
            }
            Err(e) => outcomes.push(Err(NotFilled::Refused(e.to_string()))),
        }
    }
    (Transaction(ops), outcomes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CC BY set's icon owes its credit; an MIT one keeps it as provenance.
    #[test]
    fn only_a_cc_by_icon_owes_its_credit() {
        let fa = icon_credit(SetSpec::by_key("font-awesome").unwrap(), "2026-11-08");
        assert_eq!(fa.text, "Icons by Font Awesome, CC BY 4.0");
        assert!(fa.required);
        assert!(fa.is_well_formed());
        let ph = icon_credit(SetSpec::by_key("phosphor").unwrap(), "2026-11-08");
        assert!(!ph.required);
    }

    use mastik_core::kurbo::{Rect, Size};
    use mastik_core::{Document, IdSource, Resolved};

    /// A document with a frame on its page, and the frame.
    fn board() -> (Document, IdSource, NodeId) {
        let mut ids = IdSource::new(7);
        let mut doc = Document::new(ids.mint());
        let board = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: board,
            parent: doc.first_page(),
            index: 0,
            kind: NodeKind::Artboard {
                size: Size::new(400.0, 400.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .unwrap();
        (doc, ids, board)
    }

    /// The icon drawing `body` in `view` laid under `parent`, 20 across: its root.
    fn lay(
        doc: &mut Document,
        ids: &mut IdSource,
        parent: NodeId,
        view: [f64; 4],
        body: &str,
    ) -> NodeId {
        let icon = super::super::sets::Icon {
            name: "bell".into(),
            variant: 0,
            body: body.into(),
            view,
            aliases: Vec::new(),
        };
        let art = IconArt {
            name: "bell",
            svg: &icon.squared().svg(20.0, ICON_INK),
            side: 20.0,
            credit: &icon_credit(SetSpec::by_key("lucide").unwrap(), "2026-11-08"),
        };
        let out = icon_layers(doc, ids, parent, 0, &art).unwrap();
        doc.apply(&out.tx).unwrap();
        out.root
    }

    fn near(a: Rect, b: Rect) -> bool {
        (a.origin() - b.origin()).hypot() < 1e-6
            && (a.width() - b.width()).abs() < 1e-6
            && (a.height() - b.height()).abs() < 1e-6
    }

    /// An icon in a frame is a frame of its size, its art where the view box puts
    /// it and scaled with the frame, a wide view centred and a flat line kept flat.
    /// flip: `frame_icon` without its `SetInsets` → fails at "scaled"; `squared`
    /// answering the view it has → fails at "wide".
    #[test]
    fn an_icon_in_a_frame_keeps_its_size_box() {
        let square = [0.0, 0.0, 24.0, 24.0];
        let cases = [
            (
                "inset",
                square,
                r#"<path d="M6 3h12v18H6z"/>"#,
                Rect::new(5.0, 2.5, 15.0, 17.5),
            ),
            (
                "flat",
                square,
                r#"<path fill="none" stroke="currentColor" d="M6 12h12"/>"#,
                Rect::new(5.0, 10.0, 15.0, 10.0),
            ),
            (
                "wide",
                [0.0, 0.0, 40.0, 20.0],
                r#"<path d="M0 0h40v20H0z"/>"#,
                Rect::new(0.0, 5.0, 20.0, 15.0),
            ),
        ];
        for (what, view, body, at) in cases {
            let (mut doc, mut ids, board) = board();
            let root = lay(&mut doc, &mut ids, board, view, body);
            let node = doc.get(root).unwrap();
            assert!(
                matches!(node.kind(), NodeKind::Artboard { size, .. } if *size == Size::new(20.0, 20.0)),
                "{what}: {:?}",
                node.kind()
            );
            assert!(mastik_core::query::is_icon_frame(&doc, root), "{what}");
            assert!(
                mastik_core::build::ungroups(&doc, root),
                "{what}: Ungroup lets it go"
            );
            let group = node.children()[0];
            let drawn = |doc: &Document| {
                let res = Resolved::rebuild(doc);
                let b = res.contents_box(doc, group).unwrap();
                mastik_core::geometry::transform_rect(res.used_local(doc, group).unwrap(), b)
            };
            assert!(near(drawn(&doc), at), "{what}: {:?}", drawn(&doc));

            let res = Resolved::rebuild(&doc);
            let tx = mastik_core::edit::resize_to(&doc, &res, root, Size::new(40.0, 40.0));
            doc.apply(&tx).unwrap();
            let twice = Rect::new(at.x0 * 2.0, at.y0 * 2.0, at.x1 * 2.0, at.y1 * 2.0);
            assert!(near(drawn(&doc), twice), "{what} scaled: {:?}", drawn(&doc));
        }
    }

    /// The Scale tool takes an icon's strokes with its box, alone, among a
    /// selection or inside a scaled group, and from a size a resize left it at; a
    /// resize keeps them.
    /// flip: `resize_to_handle` without `scale_icon_art` → fails at "alone";
    /// `resize_selection` without it → fails at "selected".
    #[test]
    fn the_scale_tool_scales_an_icons_strokes_with_its_box() {
        use mastik_core::edit::{self, Handle, Resize, Scaling, SelectionBox};
        use mastik_core::kurbo::Point;
        let corner = Handle::BottomRight;
        let opts = |scaling| Resize {
            scaling,
            ..Default::default()
        };
        let photo = opts(Scaling::Photographic);
        for (what, before, factor) in [
            ("resized", 20.0, 1.0),
            ("alone", 20.0, 2.0),
            ("alone, resized first", 40.0, 2.0),
            ("selected", 20.0, 2.0),
            ("grouped", 20.0, 2.0),
        ] {
            let (mut doc, mut ids, board) = board();
            let group = ids.mint();
            doc.apply(&Transaction(vec![Operation::CreateNode {
                id: group,
                parent: board,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            }]))
            .unwrap();
            let root = lay(
                &mut doc,
                &mut ids,
                group,
                [0.0, 0.0, 24.0, 24.0],
                r#"<path fill="none" stroke="currentColor" stroke-width="2" d="M6 3h12v18H6z"/>"#,
            );
            let art = doc.get(root).unwrap().children()[0];
            let stroke = |doc: &Document| {
                mastik_core::build::subtree_nodes(doc, &[root])
                    .into_iter()
                    .find_map(|n| doc.get(n)?.paint().strokes.first().map(|s| s.width))
                    .expect("the art's stroke")
            };
            let (first, side) = (stroke(&doc), before * 2.0);
            let res = Resolved::rebuild(&doc);
            doc.apply(&edit::resize_to(
                &doc,
                &res,
                root,
                Size::new(before, before),
            ))
            .unwrap();

            let res = Resolved::rebuild(&doc);
            let to = Point::new(side, side);
            let box_now = Rect::new(0.0, 0.0, before, before);
            let tx = match what {
                "resized" => {
                    edit::resize_layer(&doc, &res, root, corner, to, opts(Scaling::Geometry))
                }
                "selected" => edit::resize_selection(
                    &doc,
                    &res,
                    &[root],
                    SelectionBox::upright(box_now),
                    corner,
                    to,
                    photo,
                ),
                "grouped" => edit::resize_layer(&doc, &res, group, corner, to, photo),
                _ => edit::resize_layer(&doc, &res, root, corner, to, photo),
            };
            doc.apply(&tx).unwrap();

            let res = Resolved::rebuild(&doc);
            let used = res.used_kind(&doc, root).and_then(NodeKind::box_size);
            assert_eq!(used, Some(Size::new(side, side)), "{what}: its box");
            let b = res.contents_box(&doc, art).unwrap();
            let drawn =
                mastik_core::geometry::transform_rect(res.used_local(&doc, art).unwrap(), b);
            let k = side / 24.0;
            assert!(
                near(drawn, Rect::new(6.0 * k, 3.0 * k, 18.0 * k, 21.0 * k)),
                "{what}: its art at {drawn:?}"
            );
            assert!(
                (stroke(&doc) - first * factor).abs() < 1e-6,
                "{what}: a stroke of {first} is {}",
                stroke(&doc)
            );
        }
    }

    /// Straight on the page, and under a boolean, which refuses a frame, an icon is
    /// the group alone.
    /// flip: `icon_layers` framing on the page → fails at "page"; dropping its
    /// `frame_may_sit_under` → the boolean's apply is refused.
    #[test]
    fn an_icon_on_the_page_or_in_a_boolean_is_a_group() {
        let (mut doc, mut ids, board) = board();
        let boolean = ids.mint();
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: boolean,
            parent: board,
            index: 0,
            kind: NodeKind::Boolean {
                op: mastik_core::BoolOp::Union,
            },
            transform: None,
            name: None,
        }]))
        .unwrap();
        for (what, parent) in [("page", doc.first_page()), ("boolean", boolean)] {
            let root = lay(
                &mut doc,
                &mut ids,
                parent,
                [0.0, 0.0, 24.0, 24.0],
                r#"<path d="M6 3h12v18H6z"/>"#,
            );
            let node = doc.get(root).unwrap();
            assert!(matches!(node.kind(), NodeKind::Group), "{what}");
            assert!(node.credit().is_some(), "{what}: credited");
        }
    }
}
