//! Schema migrations old→current (§5.11).
//!
//! Migrations run on the parsed JSON `Value` before it is deserialized into the
//! current `DocumentDto`, so each step is a self-contained transform between two
//! on-disk shapes. The loader repeatedly applies the step for the file's version
//! until it reaches `CURRENT_SCHEMA_VERSION`.

use crate::io::{CURRENT_SCHEMA_VERSION, IoError};
use serde_json::Value;

/// Migrate a raw document value up to the current schema version.
///
/// The range check is made on the header's own `u64` and the value is never
/// narrowed (§15 D638): `as u32` first would truncate 2³³ to 0 and migrate it as
/// the oldest file, and name a version the file does not claim in the refusal.
pub(crate) fn migrate(mut value: Value) -> Result<Value, IoError> {
    loop {
        let version = value
            .get("schema_version")
            .and_then(Value::as_u64)
            .ok_or_else(|| IoError::Integrity("missing or non-integer schema_version".into()))?;

        if version == u64::from(CURRENT_SCHEMA_VERSION) {
            return Ok(value);
        }
        if version > u64::from(CURRENT_SCHEMA_VERSION) {
            return Err(IoError::UnsupportedVersion(version));
        }

        match version {
            0 => migrate_0_to_1(&mut value),
            1 => migrate_1_to_2(&mut value),
            2 => migrate_2_to_3(&mut value),
            3 => migrate_3_to_4(&mut value),
            4 => migrate_4_to_5(&mut value),
            5 => migrate_5_to_6(&mut value),
            6 => migrate_6_to_7(&mut value),
            7 => migrate_7_to_8(&mut value),
            8 => migrate_8_to_9(&mut value),
            9 => migrate_9_to_10(&mut value),
            10 => migrate_10_to_11(&mut value),
            11 => migrate_11_to_12(&mut value),
            12 => migrate_12_to_13(&mut value),
            13 => migrate_13_to_14(&mut value),
            14 => migrate_14_to_15(&mut value),
            15 => migrate_15_to_16(&mut value),
            16 => migrate_16_to_17(&mut value),
            17 => migrate_17_to_18(&mut value),
            18 => migrate_18_to_19(&mut value),
            19 => migrate_19_to_20(&mut value),
            20 => migrate_20_to_21(&mut value),
            21 => migrate_21_to_22(&mut value),
            22 => migrate_22_to_23(&mut value),
            23 => migrate_23_to_24(&mut value),
            24 => migrate_24_to_25(&mut value),
            25 => migrate_25_to_26(&mut value),
            26 => migrate_26_to_27(&mut value),
            27 => migrate_27_to_28(&mut value),
            28 => migrate_28_to_29(&mut value),
            29 => migrate_29_to_30(&mut value),
            30 => migrate_30_to_31(&mut value),
            other => return Err(IoError::UnsupportedVersion(other)),
        }
    }
}

/// v0 → v1. v0 is structurally identical to v1; this stub exists to prove the
/// migration chain runs end-to-end before any real migration is needed.
fn migrate_0_to_1(value: &mut Value) {
    value["schema_version"] = Value::from(1u32);
}

/// v1 → v2. A rect's single `corner_radius` became per-corner `corner_radii`
/// (§5.3); an old file's one number is spread over all four corners.
///
/// A node that is not a `Rect`, or already carries `corner_radii`, is left alone:
/// rejecting here would hide the `DocumentDto` parse error that says why.
fn migrate_1_to_2(value: &mut Value) {
    if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            let Some(rect) = node.get_mut("kind").and_then(|k| k.get_mut("Rect")) else {
                continue;
            };
            let Some(r) = rect
                .get("corner_radius")
                .and_then(Value::as_f64)
                .filter(|r| r.is_finite())
            else {
                continue;
            };
            if let Some(obj) = rect.as_object_mut() {
                obj.remove("corner_radius");
                obj.insert(
                    "corner_radii".into(),
                    serde_json::json!({
                        "top_left": r, "top_right": r,
                        "bottom_right": r, "bottom_left": r,
                    }),
                );
            }
        }
    }
    value["schema_version"] = Value::from(2u32);
}

/// v2 → v3. The text attribute model (§5.4, `typography.rs`) split `TextStyle`
/// into three scopes; the rest of the growth is additive under `#[serde(default)]`.
///
/// 1. `line_height` was a bare multiplier and is now `Option<Length>`: a v2
///    number `m` loads as `{"Em": m}`; serde alone would default it to `None`.
/// 2. `align` moved from the character defaults to the paragraph scope.
///    `Left`/`Right` are preserved verbatim, not mapped to `Start`/`End`, which
///    would flip an old file's alignment in an RTL document.
///
/// A node that is not `Text`, or already carries the new shape, is left alone:
/// rejecting here would hide the `DocumentDto` parse error that says why.
fn migrate_2_to_3(value: &mut Value) {
    if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            let Some(text) = node.get_mut("kind").and_then(|k| k.get_mut("Text")) else {
                continue;
            };
            let align = text
                .get_mut("style")
                .and_then(Value::as_object_mut)
                .and_then(|style| {
                    if let Some(lh) = style.get("line_height").and_then(Value::as_f64)
                        && lh.is_finite()
                    {
                        style.insert("line_height".into(), serde_json::json!({ "Em": lh }));
                    }
                    style.remove("align")
                });
            let Some(obj) = text.as_object_mut() else {
                continue;
            };
            // A default paragraph block is not written, so only a non-default
            // alignment gains a key here.
            if let Some(align) = align.filter(|a| a.as_str() != Some("Start")) {
                obj.insert("paragraph".into(), serde_json::json!({ "align": align }));
            }
        }
    }
    value["schema_version"] = Value::from(3u32);
}

/// v3 → v4. A frame's fill left `NodeKind::Artboard` and joined `Node::paint`
/// (§15 D400), so `{"Artboard": {"size": …, "background": <brush>}}` becomes
/// `{"Artboard": {"size": …}}` with the brush prepended to that node's `fills` as
/// an ordinary visible entry.
///
/// Prepended, not appended: the list is z-order, bottom first, and the background
/// was painted behind the frame's own paint. A v3 frame could not have a fill, so
/// the list is normally empty and the two agree; prepending keeps the ground
/// from landing on top of artwork in any other file.
///
/// A `null` background (how "no ground" was written) contributes no fill. A node
/// that is not an `Artboard`, or has no `background` key, is left alone.
fn migrate_3_to_4(value: &mut Value) {
    if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            let Some(bg) = node
                .get_mut("kind")
                .and_then(|k| k.get_mut("Artboard"))
                .and_then(Value::as_object_mut)
                .and_then(|ab| ab.remove("background"))
                .filter(|bg| !bg.is_null())
            else {
                continue;
            };
            // A background was always drawn, so `visible: true`.
            let fill = serde_json::json!({ "brush": bg, "visible": true });
            // Every written node has `paint` with both lists, but a hand-edited
            // file may not, and losing the ground is worse than filling the field
            // in. Built a level at a time so existing strokes are kept.
            let paint = node.as_object_mut().map(|n| {
                n.entry("paint")
                    .or_insert_with(|| serde_json::json!({ "fills": [], "strokes": [] }))
            });
            let Some(fills) = paint
                .and_then(Value::as_object_mut)
                .map(|p| p.entry("fills").or_insert_with(|| Value::Array(vec![])))
                .and_then(Value::as_array_mut)
            else {
                continue;
            };
            fills.insert(0, fill);
        }
    }
    value["schema_version"] = Value::from(4u32);
}

/// v4 → v5: every item of a node's five item lists gains an id (§15 D980).
///
/// `paint.fills`, `paint.strokes`, `effects`, `exports` and `grids` — each item is
/// given `"id": "0:<index>"`, `ItemId::positional`'s wire form. Deterministic, so a
/// migrated document saves to the same bytes twice (invariant 9), and unique
/// within its list. A v4 file holds no instances, so no cross-node match can go
/// wrong; `reserve_existing_ids` starts a later session past every item id in use.
///
/// An item that already carries an `id` keeps it, and a list that is not an array
/// or an item that is not an object is left for the loader to refuse.
fn migrate_4_to_5(value: &mut Value) {
    fn number(list: Option<&mut Value>) {
        let Some(items) = list.and_then(Value::as_array_mut) else {
            return;
        };
        for (i, item) in items.iter_mut().enumerate() {
            if let Some(obj) = item.as_object_mut() {
                obj.entry("id")
                    .or_insert_with(|| Value::from(format!("0:{i}")));
            }
        }
    }
    if let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            if let Some(paint) = node.get_mut("paint") {
                number(paint.get_mut("fills"));
                number(paint.get_mut("strokes"));
            }
            number(node.get_mut("effects"));
            number(node.get_mut("exports"));
            number(node.get_mut("grids"));
        }
    }
    value["schema_version"] = Value::from(5u32);
}

/// v5 → v6: the vault (§15 D1012). A number and nothing else: a v5 file has no
/// vault and no origins, which v6 reads from absent keys.
///
/// The bump is for the older build's sake (§5.11): a v5 reader would drop the
/// `vault` key and refuse the file with *"non-root node … has no parent"*
/// (`tests/all/kits.rs` pins that message) instead of saying it is newer.
fn migrate_5_to_6(value: &mut Value) {
    value["schema_version"] = Value::from(6u32);
}

/// v6 → v7: variables and modes (§5.3f, §15 D1039). A number and nothing else, for
/// `migrate_5_to_6`'s reason: a v6 file has no variables, modes or bindings, and a
/// v6 reader would drop `variables` and refuse a bound fill as a malformed brush.
///
/// The published document is nested where the ladder does not look, so its number
/// moves with the outer one's (§5.11, D1037).
fn migrate_6_to_7(value: &mut Value) {
    value["schema_version"] = Value::from(7u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(7u32);
    }
}

/// v7 → v8: a container's gaps and padding bound to number variables (§15
/// D1058). A number and nothing else: a v7 file binds none. The bump is for the
/// older build, which would silently drop `spacing_vars` and lay bound gaps and
/// padding out at their literal 0. The published document's number moves too, as
/// in `migrate_6_to_7`.
fn migrate_7_to_8(value: &mut Value) {
    value["schema_version"] = Value::from(8u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(8u32);
    }
}

/// v8 → v9: bound size limits and type numbers, descriptions and preferred mains.
/// A number and nothing else: a v8 file holds none of them. The bump is for the
/// older build, which would lay a bound limit out at its literal 0, refuse a
/// widened `text_vars` as a parse error, and drop descriptions and preferred mains.
/// The published document's number moves too, as in `migrate_6_to_7`.
fn migrate_8_to_9(value: &mut Value) {
    value["schema_version"] = Value::from(9u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(9u32);
    }
}

/// v9 → v10: pages (`crate::page`). The one `root` becomes the only page, its
/// ground the document's `canvas_background` (or the default a file without one
/// was drawn on); a guide with no owner ran the whole canvas, so it names that
/// page; a root still called `Root` becomes `Page 1`. The published document is
/// reshaped the same way, since the ladder does not descend into it.
///
/// A file whose `root` is missing is left for the `DocumentDto` parse to refuse
/// with its own message.
fn migrate_9_to_10(value: &mut Value) {
    one_page(value);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        one_page(inner);
    }
}

/// [`migrate_9_to_10`] for one document value.
fn one_page(doc: &mut Value) {
    doc["schema_version"] = Value::from(10u32);
    let Some(obj) = doc.as_object_mut() else {
        return;
    };
    let Some(root) = obj.remove("root") else {
        return;
    };
    let ground = obj.remove("canvas_background").unwrap_or_else(|| {
        serde_json::to_value(crate::document::DEFAULT_CANVAS_BACKGROUND)
            .expect("a colour serializes")
    });
    if let Some(guides) = obj.get_mut("guides").and_then(Value::as_array_mut) {
        // A guide that is not an object is left for the parse to refuse; indexing
        // into it would panic.
        for guide in guides.iter_mut().filter_map(Value::as_object_mut) {
            if guide.get("owner").is_none_or(Value::is_null) {
                guide.insert("owner".into(), root.clone());
            }
        }
    }
    if let Some(nodes) = obj.get_mut("nodes").and_then(Value::as_array_mut) {
        for node in nodes {
            if node.get("id") == Some(&root) && node.get("name") == Some(&Value::from("Root")) {
                node["name"] = Value::from(format!("{} 1", crate::page::PAGE_STEM));
            }
        }
    }
    obj.insert(
        "pages".into(),
        serde_json::json!([{ "id": root, "ground": ground }]),
    );
}

/// v10 → v11: the `Slice` kind. Nothing to reshape; the bump is for an older
/// build's sake, which refuses a v11 file rather than failing on a kind it does
/// not know. The published document is bumped with it.
fn migrate_10_to_11(value: &mut Value) {
    value["schema_version"] = Value::from(11u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(11u32);
    }
}

/// v11 → v12: a page's ground became optional, absent for a page with no colour
/// of its own. Before v12 there was no way to say so, and an untouched page
/// stored exactly the default, so a `ground` equal to it is removed; any other
/// colour was picked and stays. The published document is migrated with it.
///
/// Compared as a parsed colour, not as JSON: a file stores the `f32` components
/// in their shortest text, which reads back as a different `f64` than
/// `serde_json::to_value` makes of the same `f32`.
fn migrate_11_to_12(value: &mut Value) {
    unground_defaults(value);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        unground_defaults(inner);
    }
}

/// [`migrate_11_to_12`] for one document value.
fn unground_defaults(doc: &mut Value) {
    doc["schema_version"] = Value::from(12u32);
    let Some(pages) = doc.get_mut("pages").and_then(Value::as_array_mut) else {
        return;
    };
    for page in pages.iter_mut().filter_map(Value::as_object_mut) {
        let default = page.get("ground").is_some_and(|g| {
            serde_json::from_value::<peniko::Color>(g.clone())
                .is_ok_and(|c| c == crate::document::DEFAULT_CANVAS_BACKGROUND)
        });
        if default {
            page.remove("ground");
        }
    }
}

/// v12 → v13: a main's documentation link. A number and nothing else: a v12 file
/// holds none. The bump is for the older build, which would drop the link. The
/// published document's number moves too, as in `migrate_6_to_7`.
fn migrate_12_to_13(value: &mut Value) {
    value["schema_version"] = Value::from(13u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(13u32);
    }
}

/// v13 → v14: a mirrored path's axes (`NodeKind::Path::mirror`). A number and
/// nothing else: a v13 file holds none. The bump is for the older build, which
/// would drop the axes and edit the path as a plain one. The published
/// document's number moves too.
fn migrate_13_to_14(value: &mut Value) {
    value["schema_version"] = Value::from(14u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(14u32);
    }
}

/// v14 → v15: a frame's width queries (`NodeDto::queries`). A number and nothing
/// else: a v14 file holds none. The bump is for the older build, which would
/// drop the queries and save every instance back picking by nothing. The
/// published document's number moves too.
///
/// A set's `element` (Button, Link, Plain; absent is Button) moves onto its
/// variant roots and every copy showing one, through its links or a swap
/// (`swap::shown_main`'s rule), where v15 keeps a layer's HTML
/// element: a set with an interaction state writes `button` or `a` on each,
/// Plain writing nothing (Automatic). A set without states never read it, so it
/// is dropped.
fn migrate_14_to_15(value: &mut Value) {
    value["schema_version"] = Value::from(15u32);
    set_element_onto_roots(value);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(15u32);
        set_element_onto_roots(inner);
    }
}

/// v15 → v16: a frame's fill left out of exports (`NodeDto::fill_hidden_in_export`).
/// A number and nothing else: a v15 file holds none. The bump is for the older
/// build, which would drop the flag and save the fill back into every export.
/// The published document's number moves too.
fn migrate_15_to_16(value: &mut Value) {
    value["schema_version"] = Value::from(16u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(16u32);
    }
}

/// v16 → v17: the document's scripts (`DocumentDto::scripts`). A number and
/// nothing else: a v16 file holds none. The bump is for the older build, which
/// would drop the scripts on its next save. The published document's number
/// moves too.
fn migrate_16_to_17(value: &mut Value) {
    value["schema_version"] = Value::from(17u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(17u32);
    }
}

/// v17 → v18: the inverted-mask flag (`NodeDto::mask_inverted`) and a stroke's
/// markers (`Stroke::start`, `end`, `marker_size`). A number and nothing else: a
/// v17 file holds neither. The bump is for the older build, which would drop them
/// on save.
fn migrate_17_to_18(value: &mut Value) {
    value["schema_version"] = Value::from(18u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(18u32);
    }
}

/// v18 → v19: a detached layer's record (`NodeDto::detached_from`). A number and
/// nothing else: a v18 file holds none, and the older build would drop it on save.
fn migrate_18_to_19(value: &mut Value) {
    value["schema_version"] = Value::from(19u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(19u32);
    }
}

/// v19 → v20: the prototype (`NodeDto::reactions`, `NodeDto::play`,
/// `PageDto::flows`, `PageDto::play`, `DocumentDto::play_export`). A number and
/// nothing else: a v19 file holds none, and the older build would drop them on save.
fn migrate_19_to_20(value: &mut Value) {
    value["schema_version"] = Value::from(20u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(20u32);
    }
}

/// v20 → v21: lists and their data sets (`NodeDto::list`, `DocumentDto::data`).
/// A number and nothing else: a v20 file holds none, and the older build would
/// drop them on save.
fn migrate_20_to_21(value: &mut Value) {
    value["schema_version"] = Value::from(21u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(21u32);
    }
}

/// v21 → v22: charts' derived colours and the chart additions that come with
/// them. A chart's `dark` becomes its theme (*Dark*, else *Light*), each colour
/// still at that theme's starting value becomes unset
/// (`chart::unset_starting`), and inside labels keep the text ink, so every
/// saved chart draws as it did.
fn migrate_21_to_22(value: &mut Value) {
    value["schema_version"] = Value::from(22u32);
    charts_to_22(value);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(22u32);
        charts_to_22(inner);
    }
}

/// v22 → v23: motion (`NodeDto::tracks`, `NodeDto::timeline`). A number and
/// nothing else: a v22 file holds none, and the older build would drop them on
/// save.
fn migrate_22_to_23(value: &mut Value) {
    value["schema_version"] = Value::from(23u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(23u32);
    }
}

/// v23 → v24: an instance's clock (`NodeDto::clock`). A number only: a v23
/// file holds none.
fn migrate_23_to_24(value: &mut Value) {
    value["schema_version"] = Value::from(24u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(24u32);
    }
}

/// v24 → v25: the rest of the keyable set (stroke colour and width, radius,
/// shadows, blurs, size, visibility as track properties). A number only: a v24
/// file keys none of them, and the older build would drop such tracks on load.
fn migrate_24_to_25(value: &mut Value) {
    value["schema_version"] = Value::from(25u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(25u32);
    }
}

/// v25 → v26: a path track (`Property::Path`). A number only: a v25 file keys
/// none, and the older build would drop such a track on load.
fn migrate_25_to_26(value: &mut Value) {
    value["schema_version"] = Value::from(26u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(26u32);
    }
}

/// v26 → v27: a stroke's trim track (`Property::TrimStart`, `TrimEnd`). A
/// number only: a v26 file keys none, and the older build would drop such a
/// track on load.
fn migrate_26_to_27(value: &mut Value) {
    value["schema_version"] = Value::from(27u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(27u32);
    }
}

/// v27 → v28: a gradient stop's colour track (`Property::StopColor`). A number
/// only: a v27 file keys none, and the older build would drop such a track on
/// load.
fn migrate_27_to_28(value: &mut Value) {
    value["schema_version"] = Value::from(28u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(28u32);
    }
}

/// v28 → v29: an export spec's `motion` (`SvgMotion`). A number only: a v28
/// file asks for no animated SVG, and the older build would drop the setting
/// on load.
fn migrate_28_to_29(value: &mut Value) {
    value["schema_version"] = Value::from(29u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(29u32);
    }
}

/// v29 → v30: a timeline's `drive` (`motion::Drive`), skipped over time. A
/// number only: a v29 file's timelines all play over time, and the older build
/// would drop the drive and play the keys over time.
fn migrate_29_to_30(value: &mut Value) {
    value["schema_version"] = Value::from(30u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(30u32);
    }
}

/// v30 → v31: a timeline's or a clock's `start` may be `InView`
/// (`motion::Start`). A number only: a v30 file holds none, and the older build
/// could not read the word.
fn migrate_30_to_31(value: &mut Value) {
    value["schema_version"] = Value::from(31u32);
    if let Some(inner) = value
        .get_mut("published")
        .and_then(|p| p.get_mut("document"))
        .filter(|d| d.is_object())
    {
        inner["schema_version"] = Value::from(31u32);
    }
}

/// [`migrate_21_to_22`] over one document's nodes.
fn charts_to_22(doc: &mut Value) {
    let Some(nodes) = doc.get_mut("nodes").and_then(Value::as_array_mut) else {
        return;
    };
    for node in nodes {
        let Some(chart) = node.get_mut("chart").filter(|c| c.is_object()) else {
            continue;
        };
        let dark = chart
            .get_mut("options")
            .and_then(Value::as_object_mut)
            .and_then(|o| o.remove("dark"))
            .and_then(|d| d.as_bool())
            .unwrap_or(false);
        renamed_chart_options(chart);
        // A chart the parse refuses is left for the document's own parse to
        // name.
        let Ok(old) = serde_json::from_value::<crate::chart::Chart>(chart.clone()) else {
            continue;
        };
        let mut next = crate::chart::unset_starting(&old, dark);
        next.options.values.inside_ink = crate::chart::InsideInk::Text;
        if let Ok(v) = serde_json::to_value(&next) {
            *chart = v;
        }
    }
}

/// A chart's options from before v22 under their new names: `outline: w` as an
/// *Outline* mark stroke `w` wide, and a pie's `sort` as *Largest first*.
pub(crate) fn renamed_chart_options(chart: &mut Value) {
    let Some(o) = chart.get_mut("options").and_then(Value::as_object_mut) else {
        return;
    };
    match o.remove("outline") {
        Some(Value::Number(w)) => {
            o.insert(
                "stroke".into(),
                serde_json::json!({ "style": "Outline", "width": w }),
            );
        }
        // A patch's null resets it, as it reset the outline.
        Some(Value::Null) => {
            o.insert("stroke".into(), Value::Null);
        }
        _ => {}
    }
    if let Some(slices) = o.get_mut("slices").and_then(Value::as_object_mut)
        && let Some(sort) = slices.remove("sort")
    {
        let order = if sort.as_bool() == Some(true) {
            "Descending"
        } else {
            "Table"
        };
        slices.insert("order".into(), Value::from(order));
    }
}

/// [`migrate_14_to_15`]'s move of each set's element onto its roots.
fn set_element_onto_roots(value: &mut Value) {
    let Some(nodes) = value.get_mut("nodes").and_then(Value::as_array_mut) else {
        return;
    };
    // Each marked set's children and the tag its roots take.
    let mut writes: Vec<(Vec<Value>, &'static str)> = Vec::new();
    for node in nodes.iter_mut() {
        let Some(set) = node.get_mut("set").and_then(Value::as_object_mut) else {
            continue;
        };
        let element = set.remove("element");
        let marked = set
            .get("props")
            .and_then(Value::as_array)
            .is_some_and(|props| {
                props.iter().any(|p| {
                    p.get("states")
                        .and_then(Value::as_object)
                        .is_some_and(|s| !s.is_empty())
                })
            });
        let tag = match element.as_ref().and_then(Value::as_str) {
            None | Some("button") => Some("button"),
            Some("link") => Some("a"),
            _ => None,
        };
        if let (true, Some(tag)) = (marked, tag) {
            let children = node
                .get("children")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            writes.push((children, tag));
        }
    }
    if writes.is_empty() {
        return;
    }
    // Each node's link and swap, by id.
    let key = |v: &Value| v.to_string();
    let edges: std::collections::HashMap<String, (Option<String>, Option<String>)> = nodes
        .iter()
        .filter_map(|n| {
            let id = key(n.get("id")?);
            let link = n.get("link").filter(|l| !l.is_null()).map(key);
            let swap = n.get("swap").filter(|s| !s.is_null()).map(key);
            Some((id, (link, swap)))
        })
        .collect();
    // The main a node shows, as `swap::shown_main` reads it: down its links to
    // the first swap, whose target it shows, else to the chain's end. A copy's
    // element is compared with that main's, so one left without it reads as
    // an override.
    let shown = |id: &String| -> String {
        let mut at = id.clone();
        for _ in 0..64 {
            match edges.get(&at) {
                Some((_, Some(swap))) => return swap.clone(),
                Some((Some(link), None)) => at = link.clone(),
                _ => break,
            }
        }
        at
    };
    for (children, tag) in writes {
        let roots: std::collections::HashSet<String> = nodes
            .iter()
            .filter(|n| {
                n.get("id").is_some_and(|id| children.contains(id))
                    && n.get("component").and_then(Value::as_bool) == Some(true)
            })
            .filter_map(|n| n.get("id").map(key))
            .collect();
        for node in nodes.iter_mut() {
            if node
                .get("id")
                .is_some_and(|id| roots.contains(&shown(&key(id))))
            {
                node["element"] = Value::from(tag);
            }
        }
    }
}
