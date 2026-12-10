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
}
