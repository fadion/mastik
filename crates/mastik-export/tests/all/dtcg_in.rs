//! `mastik_export::dtcg_in`: a `tokens.json` read back, compared with a document
//! and applied as one transaction.

use crate::common;
use mastik_core::peniko::Color;
use mastik_core::style::{Style, StyleValue};
use mastik_core::{
    Cell, Document, Effect, EffectKind, IdSource, Mode, ModeId, Operation, Transaction, VarId,
    VarKind, Variable, item::keyed_by_position,
};
use mastik_export::dtcg::tokens;
use mastik_export::dtcg_in::{Change, File, Review, parse, review};
use serde_json::{Value, json};

fn add_var(id: VarId, name: &str, kind: VarKind, cells: Vec<(ModeId, Cell)>) -> Operation {
    Operation::AddVariable {
        var: Variable {
            id,
            name: name.into(),
            kind,
            cells: cells.into_iter().collect(),
            scope: None,
            origin: None,
            forked: None,
            description: String::new(),
        },
    }
}

fn add_style(ids: &mut IdSource, name: &str, value: StyleValue) -> Operation {
    Operation::AddStyle {
        style: Style {
            id: ids.mint_style(),
            name: name.into(),
            value,
            origin: None,
            forked: None,
            description: String::new(),
        },
    }
}

/// Two modes; colours with an alias, numbers bound to a rect's corners, a
/// string and a boolean; a fill, shadow, text and border style, the border's
/// width bound.
struct Doc {
    doc: Document,
    ids: IdSource,
    rect: mastik_core::NodeId,
    light: ModeId,
    dark: ModeId,
    brand: VarId,
    bg: VarId,
    radius: VarId,
    count: VarId,
}

fn doc() -> Doc {
    let f = common::fixture();
    let mut doc = f.doc;
    let mut ids = IdSource::new(0xD71);
    let (light, dark) = (ids.mint_mode(), ids.mint_mode());
    let [brand, bg, radius, count, label, shown] = [(); 6].map(|_| ids.mint_var());
    let num = |a: f64, b: f64| vec![(light, Cell::Number(a)), (dark, Cell::Number(b))];
    let mode = |id, name: &str, index| Operation::AddMode {
        collection: mastik_core::variable::CollectionId::FIRST,
        mode: Mode {
            id,
            name: name.into(),
        },
        index,
        cells: vec![],
    };
    let mut ops = vec![
        mode(light, "Light", 0),
        mode(dark, "Dark", 1),
        add_var(
            brand,
            "brand/500",
            VarKind::Color,
            vec![
                (light, Cell::Color(Color::from_rgba8(91, 127, 214, 255))),
                (dark, Cell::Color(Color::new([0.2, 0.3, 0.7, 0.5]))),
            ],
        ),
        add_var(
            bg,
            "button/bg",
            VarKind::Color,
            vec![(light, Cell::Alias(brand)), (dark, Cell::Alias(brand))],
        ),
        add_var(radius, "radius/m", VarKind::Number, num(8.0, 12.0)),
        add_var(count, "count", VarKind::Number, num(3.0, 3.0)),
        add_var(
            label,
            "copy/label",
            VarKind::String,
            vec![
                (light, Cell::String("Buy".into())),
                (dark, Cell::String("Buy".into())),
            ],
        ),
        add_var(
            shown,
            "flags/beta",
            VarKind::Boolean,
            vec![(light, Cell::Boolean(true)), (dark, Cell::Boolean(false))],
        ),
    ];
    let drop = mastik_core::Shadow {
        offset: mastik_core::kurbo::Vec2::new(0.0, 4.0),
        blur: 12.0,
        spread: 0.0,
        color: Color::from_rgba8(0, 0, 0, 64),
        blend: mastik_core::BlendMode::Normal,
    };
    ops.push(add_style(
        &mut ids,
        "Surface/Card",
        StyleValue::Fills(keyed_by_position([mastik_core::Fill {
            brush: mastik_core::Brush::Solid(Color::from_rgba8(250, 250, 250, 255)).into(),
            visible: true,
        }])),
    ));
    ops.push(add_style(
        &mut ids,
        "Brand",
        StyleValue::Fills(keyed_by_position([mastik_core::Fill {
            brush: mastik_core::BrushSource::Bound {
                var: brand,
                alpha: 1.0,
            },
            visible: true,
        }])),
    ));
    ops.push(add_style(
        &mut ids,
        "Elevation/1",
        StyleValue::Effects(keyed_by_position([Effect {
            kind: EffectKind::DropShadow(drop),
            visible: true,
            vars: Default::default(),
        }])),
    ));
    ops.push(add_style(
        &mut ids,
        "Body",
        StyleValue::Text(Box::new(mastik_core::style::type_part(
            &mastik_core::TextStyle {
                font_family: "Inter".into(),
                font_size: 16.0,
                weight: 400,
                line_height: Some(mastik_core::Length::Px(24.0)),
                letter_spacing: mastik_core::Length::Em(0.01),
                ..Default::default()
            },
        ))),
    ));
    ops.push(add_style(
        &mut ids,
        "Hairline",
        StyleValue::Strokes(keyed_by_position([mastik_core::Stroke {
            width: 0.0,
            width_var: Some(radius),
            ..Default::default()
        }])),
    ));
    doc.apply(&Transaction(ops)).unwrap();
    let corners = mastik_core::build::bind_corners_ops(&doc, f.rect, [Some(radius); 4]);
    doc.apply(&Transaction(corners)).unwrap();
    Doc {
        doc,
        ids,
        rect: f.rect,
        light,
        dark,
        brand,
        bg,
        radius,
        count,
    }
}

fn exported(d: &Doc) -> Value {
    serde_json::from_str(&tokens(&d.doc, None).json).unwrap()
}

fn read(v: &Value) -> File {
    parse(&v.to_string()).unwrap_or_else(|r| panic!("refused: {r}"))
}

fn reviewed(d: &mut Doc, v: &Value) -> Review {
    let into = d.doc.variables().first_collection().id;
    review(&d.doc, &read(v), into, &mut d.ids).unwrap_or_else(|r| panic!("refused: {r}"))
}

/// Apply every row as it starts ticked, or as `tick` says for the named ones.
fn apply(d: &mut Doc, r: &Review, tick: &[(&str, bool)]) {
    let ticked: Vec<bool> = r
        .rows
        .iter()
        .map(|row| {
            tick.iter()
                .find(|(n, _)| *n == row.name)
                .map_or(row.ticked, |(_, on)| *on)
        })
        .collect();
    let ops = r.ops(&d.doc, &ticked).unwrap();
    d.doc.apply(&Transaction(ops)).unwrap();
}

fn row<'a>(r: &'a Review, name: &str) -> &'a mastik_export::dtcg_in::Row {
    r.rows
        .iter()
        .find(|x| x.name == name)
        .unwrap_or_else(|| panic!("no row {name}: {:?}", names(r)))
}

fn names(r: &Review) -> Vec<(String, Change)> {
    r.rows.iter().map(|x| (x.name.clone(), x.change)).collect()
}

/// The document's own export read back changes nothing: every value, alias,
/// binding, style and name the export writes is read as what it was.
#[test]
fn the_documents_own_export_reads_back_as_no_change() {
    let mut d = doc();
    let v = exported(&d);
    let r = reviewed(&mut d, &v);
    assert!(r.rows.is_empty(), "{:?}", names(&r));
    assert!(r.left_out.is_empty(), "{:?}", r.left_out);
    assert_eq!(r.columns, ["Light", "Dark"]);
}

/// A boolean's opposite is exported as one and read back as one: the own
/// export changes nothing, and the opposite still flips with its target.
/// flip: `loose_variable` writing an opposite as the value it comes to →
/// fails at "no change".
#[test]
fn an_opposite_reads_back_as_an_opposite() {
    let mut d = doc();
    let (on, off) = (d.ids.mint_var(), d.ids.mint_var());
    let (light, dark) = (d.light, d.dark);
    let both = |c: Cell| vec![(light, c.clone()), (dark, c)];
    d.doc
        .apply(&Transaction(vec![
            add_var(on, "on", VarKind::Boolean, both(Cell::Boolean(true))),
            add_var(off, "off", VarKind::Boolean, both(Cell::Not(on))),
        ]))
        .unwrap();
    let v = exported(&d);
    let r = reviewed(&mut d, &v);
    assert!(r.rows.is_empty(), "no change: {:?}", names(&r));
    let mut changed = v.clone();
    let ext = &mut changed["$extensions"]["io.github.fadion.mastik"]["variables"];
    assert_eq!(
        ext["off"]["modes"]["Light"],
        json!({ "not": "on" }),
        "{ext}"
    );
    ext["on"]["modes"]["Light"] = json!(false);
    let r = reviewed(&mut d, &changed);
    assert_eq!(names(&r), [("on".to_string(), Change::Changed)]);
    apply(&mut d, &r, &[]);
    let off_cell = d.doc.variables().get(off).unwrap().cells[&d.light].clone();
    assert_eq!(off_cell, Cell::Not(on), "still an opposite");
}

/// A mode the file adds gives an opposite whose target is ticked for removal the
/// value it came to in the default mode, so the new mode reads nothing removed.
/// flip: `Review::ops` folding only an `Alias` → fails at "applies".
#[test]
fn an_added_mode_folds_an_opposite_of_a_removed_variable() {
    let mut d = doc();
    let (on, off) = (d.ids.mint_var(), d.ids.mint_var());
    let (light, dark) = (d.light, d.dark);
    let both = |c: Cell| vec![(light, c.clone()), (dark, c)];
    d.doc
        .apply(&Transaction(vec![
            add_var(on, "on", VarKind::Boolean, both(Cell::Boolean(true))),
            add_var(off, "off", VarKind::Boolean, both(Cell::Not(on))),
        ]))
        .unwrap();
    let mut v = exported(&d);
    let ext = &mut v["$extensions"]["io.github.fadion.mastik"];
    ext["modes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "Dim" }));
    // Neither is in the file, so the new mode takes `off`'s default cell; only
    // `on`'s removal is ticked, which turns `off`'s held cells into values.
    let vars = ext["variables"].as_object_mut().unwrap();
    vars.remove("on");
    vars.remove("off");
    let r = reviewed(&mut d, &v);
    let ticked: Vec<bool> = r
        .rows
        .iter()
        .map(|row| match row.name.as_str() {
            "on" => true,
            "off" => false,
            _ => row.ticked,
        })
        .collect();
    let ops = r.ops(&d.doc, &ticked);
    let ops = ops.unwrap_or_else(|e| panic!("applies: {e}"));
    let cells = ops
        .iter()
        .find_map(|op| match op {
            Operation::AddMode { mode, cells, .. } if mode.name == "Dim" => Some(cells),
            _ => None,
        })
        .unwrap_or_else(|| panic!("the mode is added: {:?}", names(&r)));
    let cell = cells.iter().find(|(id, _)| *id == off).map(|(_, c)| c);
    assert_eq!(cell, Some(&Cell::Boolean(false)), "folded to its value");
}

/// The opposite of a kit's boolean, which the export does not write, is written
/// as the value it comes to, so the document's own export reads back without a
/// refusal.
/// flip: `loose_variable` naming the kit's variable → fails at "written as it
/// comes to".
#[test]
fn an_opposite_of_a_kits_boolean_reads_back() {
    const KIT: &str = "5eed0000000000000000000000000033";
    let mut d = doc();
    let (on, off) = (d.ids.mint_var(), d.ids.mint_var());
    let (k_light, k_dark) = (d.ids.mint_mode(), d.ids.mint_mode());
    let (light, dark) = (d.light, d.dark);
    let kit_mode = |id, name: &str| mastik_core::variable::KitMode {
        id,
        name: name.into(),
        from: id,
        collection: String::new(),
    };
    d.doc
        .apply(&Transaction(vec![
            Operation::SetKitModes {
                kit: KIT.into(),
                modes: Some(mastik_core::variable::KitModes {
                    name: None,
                    modes: vec![kit_mode(k_light, "Light"), kit_mode(k_dark, "Dark")],
                    map: Default::default(),
                }),
            },
            Operation::AddVariable {
                var: Variable {
                    id: on,
                    name: "on".into(),
                    kind: VarKind::Boolean,
                    cells: [
                        (k_light, Cell::Boolean(true)),
                        (k_dark, Cell::Boolean(false)),
                    ]
                    .into(),
                    scope: None,
                    origin: Some(mastik_core::variable::VarOrigin {
                        kit: KIT.into(),
                        var: on,
                        version: 1,
                    }),
                    forked: None,
                    description: String::new(),
                },
            },
            add_var(
                off,
                "off",
                VarKind::Boolean,
                vec![(light, Cell::Not(on)), (dark, Cell::Not(on))],
            ),
        ]))
        .unwrap();
    let out = tokens(&d.doc, None);
    let v: Value = serde_json::from_str(&out.json).unwrap();
    let modes = &v["$extensions"]["io.github.fadion.mastik"]["variables"]["off"]["modes"];
    assert_eq!(
        (&modes["Light"], &modes["Dark"]),
        (&json!(false), &json!(true)),
        "written as it comes to: {modes}"
    );
    assert!(
        out.notes.iter().any(|n| n.starts_with("off:")),
        "and noted: {:?}",
        out.notes
    );
    let into = d.doc.variables().first_collection().id;
    let r = review(&d.doc, &read(&v), into, &mut d.ids);
    assert!(r.is_ok(), "refused: {:?}", r.err());
}

/// **An import never writes a kit's variable or style**: a token at a kit
/// variable's path, one carrying its id and one at a kit style's path are
/// *Kit* rows, unticked, and every row ticked still writes neither.
///
/// flip: `want_variables` without its kit-origin skip → fails at the variable
/// tokens' *Kit* rows.
#[test]
fn a_token_matching_a_kits_variable_or_style_is_a_kit_row() {
    const KIT: &str = "5eed0000000000000000000000000034";
    let mut d = doc();
    let (kv, kw, km) = (d.ids.mint_var(), d.ids.mint_var(), d.ids.mint_mode());
    let ks = d.ids.mint_style();
    let kit_var = |id, name: &str| Operation::AddVariable {
        var: Variable {
            id,
            name: name.into(),
            kind: VarKind::Color,
            cells: [(km, Cell::Color(Color::BLACK))].into(),
            scope: None,
            origin: Some(mastik_core::variable::VarOrigin {
                kit: KIT.into(),
                var: id,
                version: 1,
            }),
            forked: None,
            description: String::new(),
        },
    };
    d.doc
        .apply(&Transaction(vec![
            Operation::SetKitModes {
                kit: KIT.into(),
                modes: Some(mastik_core::variable::KitModes {
                    name: None,
                    modes: vec![mastik_core::variable::KitMode {
                        id: km,
                        name: "Light".into(),
                        from: km,
                        collection: String::new(),
                    }],
                    map: Default::default(),
                }),
            },
            kit_var(kv, "kit/ink"),
            kit_var(kw, "kit/line"),
            Operation::AddStyle {
                style: Style {
                    id: ks,
                    name: "Kit fill".into(),
                    value: StyleValue::Fills(keyed_by_position([mastik_core::Fill {
                        brush: mastik_core::Brush::Solid(Color::BLACK).into(),
                        visible: true,
                    }])),
                    origin: Some(mastik_core::style::StyleOrigin {
                        kit: KIT.into(),
                        style: ks,
                        version: 1,
                    }),
                    forked: None,
                    description: String::new(),
                },
            },
        ]))
        .unwrap();
    let mut v = exported(&d);
    v["kit"] = json!({"ink": {"$type": "color", "$value": "#ff0000"}});
    v["other"] = json!({"$type": "color", "$value": "#00ff00",
        "$extensions": {"io.github.fadion.mastik": {"id": kw.0.to_wire()}}});
    let fills = v["styles"]["fill"].as_object_mut().unwrap();
    fills.insert(
        "Kit fill".into(),
        json!({"$type": "color", "$value": "#ff0000"}),
    );
    let r = reviewed(&mut d, &v);
    for name in ["kit.ink", "other", "styles.fill.Kit fill"] {
        let row = row(&r, name);
        assert_eq!(row.change, Change::Kit, "{name}");
        assert!(!row.ticked, "{name}");
    }
    let ops = r.ops(&d.doc, &vec![true; r.rows.len()]).unwrap();
    assert!(
        !ops.iter().any(|o| match o {
            Operation::SetVariable { var } => var.id == kv || var.id == kw,
            Operation::SetStyleValue { id, .. } | Operation::SetStyleName { id, .. } => *id == ks,
            _ => false,
        }),
        "{ops:?}"
    );
}

/// A variable ticked for removal that an opposite still reads is refused with
/// the sentence that says so, as for an alias.
/// flip: `Review::ops` collecting alias targets alone → fails at "named".
#[test]
fn removing_what_an_opposite_reads_is_refused_by_name() {
    let mut d = doc();
    let (on, off) = (d.ids.mint_var(), d.ids.mint_var());
    let (light, dark) = (d.light, d.dark);
    let both = |c: Cell| vec![(light, c.clone()), (dark, c)];
    d.doc
        .apply(&Transaction(vec![
            add_var(on, "on", VarKind::Boolean, both(Cell::Boolean(true))),
            add_var(off, "off", VarKind::Boolean, both(Cell::Not(on))),
        ]))
        .unwrap();
    let mut v = exported(&d);
    let ext = &mut v["$extensions"]["io.github.fadion.mastik"]["variables"];
    ext.as_object_mut().unwrap().remove("on");
    ext["off"]["modes"].as_object_mut().unwrap().remove("Light");
    ext["off"]["modes"]["Dark"] = json!(true);
    let r = reviewed(&mut d, &v);
    let ticked: Vec<bool> = r
        .rows
        .iter()
        .map(|row| row.ticked || row.name == "on")
        .collect();
    let err = r.ops(&d.doc, &ticked).expect_err("refused");
    assert!(err.contains("ticked for removal"), "named: {err}");
}

/// A token renamed in code is a rename, matched by the id the export wrote:
/// the variable keeps its id, so the alias and the corners still read it.
#[test]
fn a_rename_in_code_is_a_rename_that_keeps_bindings() {
    let mut d = doc();
    let mut v = exported(&d);
    let token = v["radius"].as_object_mut().unwrap().remove("m").unwrap();
    v["radius"]["medium"] = token;
    let r = reviewed(&mut d, &v);
    assert_eq!(names(&r), [("radius.medium".to_string(), Change::Renamed)]);
    assert_eq!(
        row(&r, "radius.medium").sub.as_deref(),
        Some("was radius.m \u{b7} 2 bindings kept")
    );
    apply(&mut d, &r, &[]);
    let var = d.doc.variables().get(d.radius).unwrap();
    assert_eq!(var.name, "radius/medium");
    assert_eq!(
        d.doc.get(d.rect).unwrap().corner_vars(),
        [Some(d.radius); 4],
        "the corners are still bound"
    );
}

/// A token renamed in code keeps its variable even when a new token without an
/// id takes its old path and comes first in the file: an id claim outranks a
/// path claim.
/// flip: `match_tokens` letting a path claim take a variable another token's
/// id names → fails at the rows.
#[test]
fn a_new_token_at_a_renamed_ones_old_path_does_not_take_its_variable() {
    let mut d = doc();
    let mut v = exported(&d);
    let token = v["radius"].as_object_mut().unwrap().remove("m").unwrap();
    v["radius"]["medium"] = token;
    v["radius"]["m"] = json!({ "$type": "dimension", "$value": { "value": 2, "unit": "px" } });
    let r = reviewed(&mut d, &v);
    // The hairline style's `{radius.m}` now names the new token, a change of its
    // own.
    let mut rows: Vec<_> = names(&r)
        .into_iter()
        .filter(|(n, _)| n.starts_with("radius"))
        .collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    assert_eq!(
        rows,
        [
            ("radius.m".to_string(), Change::Added),
            ("radius.medium".to_string(), Change::Renamed),
        ]
    );
    apply(&mut d, &r, &[]);
    assert_eq!(
        d.doc.variables().get(d.radius).unwrap().name,
        "radius/medium"
    );
    assert_eq!(
        d.doc.get(d.rect).unwrap().corner_vars(),
        [Some(d.radius); 4],
        "the corners follow the renamed token"
    );
}

/// A string variable whose name no path can hold (`label.text`) matches its
/// namesake in another document by that name, so the import changes nothing
/// rather than adding a second variable of the name, which the commit refuses.
/// flip: `match_tokens` looking a loose token up by its raw name → fails at
/// "no rows".
#[test]
fn a_string_variable_named_with_a_dot_matches_its_namesake() {
    let mut d = doc();
    let cells = |d: &Doc| {
        vec![
            (d.light, Cell::String("Hi".into())),
            (d.dark, Cell::String("Hi".into())),
        ]
    };
    let ours = IdSource::new(0xE1).mint_var();
    d.doc
        .apply(&Transaction(vec![add_var(
            ours,
            "label.text",
            VarKind::String,
            cells(&d),
        )]))
        .unwrap();
    let v = exported(&d);
    let theirs = IdSource::new(0xE2).mint_var();
    d.doc
        .apply(&Transaction(vec![
            Operation::RemoveVariable { id: ours },
            add_var(theirs, "label.text", VarKind::String, cells(&d)),
        ]))
        .unwrap();
    let r = reviewed(&mut d, &v);
    assert!(
        !names(&r).iter().any(|(n, _)| n.contains("label")),
        "no rows: {:?}",
        names(&r)
    );
    apply(&mut d, &r, &[]);
    assert_eq!(d.doc.variables().ids_named("label.text"), [theirs]);
}

/// Two modes of one name, filed under `Dark` and `Dark 2`, land in another
/// document as two modes each holding its own value, and read back as no change.
///
/// flip: `Plan::land` mapping each mode by its name rather than its key → fails
/// at the second mode's value.
#[test]
fn two_modes_of_one_name_land_apart() {
    let mut f = common::fixture();
    let mut ids = IdSource::new(0xE3);
    let (one, two) = (ids.mint_mode(), ids.mint_mode());
    let n = ids.mint_var();
    let mode = |id, index| Operation::AddMode {
        collection: mastik_core::variable::CollectionId::FIRST,
        mode: Mode {
            id,
            name: "Dark".into(),
        },
        index,
        cells: vec![],
    };
    f.doc
        .apply(&Transaction(vec![
            mode(one, 0),
            mode(two, 1),
            add_var(
                n,
                "n",
                VarKind::Number,
                vec![(one, Cell::Number(1.0)), (two, Cell::Number(2.0))],
            ),
        ]))
        .unwrap();
    let file = parse(&tokens(&f.doc, None).json).unwrap();

    let mut into = Document::new(ids.mint());
    let at = into.variables().first_collection().id;
    let r = review(&into, &file, at, &mut ids).unwrap();
    let ops = r.ops(&into, &vec![true; r.rows.len()]).unwrap();
    into.apply(&Transaction(ops)).unwrap();
    let c = into.variables().first_collection();
    let modes: Vec<_> = c.modes.iter().filter(|m| m.name == "Dark").collect();
    assert_eq!(modes.len(), 2, "{:?}", c.modes);
    let v = into.variables().by_name("n").expect("n came in");
    assert_eq!(v.cells.get(&modes[0].id), Some(&Cell::Number(1.0)));
    assert_eq!(v.cells.get(&modes[1].id), Some(&Cell::Number(2.0)));
    let again = review(&into, &file, at, &mut ids).unwrap();
    assert!(again.rows.is_empty(), "{:?}", names(&again));
}

/// **The awkward shapes the export writes come back into another document**: a
/// token that is also a group (`$root`) and a reference to it, a legalised
/// name, and string and boolean names with a dot land, alias what they aliased,
/// and read back as no change.
///
/// flip: `parse` keeping a trailing `$root` in a reference → fails at the
/// review, the reference naming no token.
#[test]
fn awkward_names_land_in_another_document_and_read_back_unchanged() {
    let mut ids = IdSource::new(0xE4);
    let mut from = Document::new(ids.mint());
    let m = ids.mint_mode();
    let [a, b, c, s, flag, link] = [(); 6].map(|_| ids.mint_var());
    let num = |n: f64| vec![(m, Cell::Number(n))];
    from.apply(&Transaction(vec![
        Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: Mode {
                id: m,
                name: "Mode".into(),
            },
            index: 0,
            cells: vec![],
        },
        add_var(a, "brand", VarKind::Number, num(1.0)),
        add_var(b, "brand/strong", VarKind::Number, num(2.0)),
        add_var(c, "v1.5/x", VarKind::Number, num(3.0)),
        add_var(
            s,
            "copy.title",
            VarKind::String,
            vec![(m, Cell::String("Hi".into()))],
        ),
        add_var(
            flag,
            "show.it",
            VarKind::Boolean,
            vec![(m, Cell::Boolean(true))],
        ),
        add_var(link, "link", VarKind::Number, vec![(m, Cell::Alias(a))]),
    ]))
    .unwrap();
    let file = parse(&tokens(&from, None).json).unwrap();

    let mut into = Document::new(ids.mint());
    let at = into.variables().first_collection().id;
    let r = review(&into, &file, at, &mut ids).unwrap();
    let ops = r.ops(&into, &vec![true; r.rows.len()]).unwrap();
    into.apply(&Transaction(ops)).unwrap();
    let t = into.variables();
    let named = |n: &str| t.by_name(n).unwrap_or_else(|| panic!("no {n}"));
    let m2 = t.first_collection().modes[0].id;
    assert_eq!(named("brand").cells[&m2], Cell::Number(1.0));
    assert_eq!(named("brand/strong").cells[&m2], Cell::Number(2.0));
    assert_eq!(named("v1_5/x").cells[&m2], Cell::Number(3.0));
    assert_eq!(named("copy.title").cells[&m2], Cell::String("Hi".into()));
    assert_eq!(named("show.it").cells[&m2], Cell::Boolean(true));
    assert_eq!(named("link").cells[&m2], Cell::Alias(named("brand").id));
    let again = review(&into, &file, at, &mut ids).unwrap();
    assert!(again.rows.is_empty(), "{:?}", names(&again));
}

/// A changed `$value`, a new token, a token gone and a mode the document lacks:
/// each is its own row, the removal unticked and saying what reads it.
#[test]
fn added_changed_removed_and_a_new_mode_are_rows() {
    let mut d = doc();
    let mut v = exported(&d);
    v["radius"]["m"]["$value"] = json!({ "value": 10, "unit": "px" });
    v["space"] =
        json!({ "gutter": { "$type": "dimension", "$value": { "value": 24, "unit": "px" } } });
    v.as_object_mut().unwrap().remove("count");
    let ext = &mut v["$extensions"]["io.github.fadion.mastik"];
    ext["modes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "name": "High contrast" }));
    v["brand"]["500"]["$extensions"]["io.github.fadion.mastik"]["modes"]["High contrast"] =
        json!("#000000");
    let r = reviewed(&mut d, &v);
    assert_eq!(r.columns, ["Light", "Dark", "High contrast"]);
    let mode = row(&r, "Adds mode \u{201c}High contrast\u{201d}");
    assert_eq!((mode.change, mode.ticked), (Change::Added, true));
    let radius = row(&r, "radius.m");
    assert_eq!(radius.change, Change::Changed);
    assert_eq!(radius.cells[0].old.as_ref().unwrap().text, "8");
    assert_eq!(radius.cells[0].new.as_ref().unwrap().text, "10");
    assert!(radius.cells[1].old.is_none(), "Dark did not change");
    assert_eq!(row(&r, "space.gutter").change, Change::Added);
    let gone = row(&r, "count");
    assert_eq!((gone.change, gone.ticked), (Change::Removed, false));
    assert_eq!(gone.sub.as_deref(), Some("read by nothing"));
    // The brand colour gains a value for the new mode only: that is the mode's
    // row, not one of its own, and it still lands below.
    assert!(
        r.rows.iter().all(|x| x.name != "brand.500"),
        "{:?}",
        names(&r)
    );

    apply(&mut d, &r, &[("count", true)]);
    let t = d.doc.variables();
    assert_eq!(t.modes().count(), 3);
    let hc = t.modes().nth(2).unwrap().id;
    assert_eq!(
        t.get(d.brand).unwrap().cells[&hc],
        Cell::Color(Color::from_rgba8(0, 0, 0, 255))
    );
    // A variable without a value for the new mode takes its value-mode one.
    assert_eq!(t.get(d.radius).unwrap().cells[&hc], Cell::Number(10.0));
    assert_eq!(t.get(d.radius).unwrap().cells[&d.light], Cell::Number(10.0));
    assert_eq!(t.get(d.radius).unwrap().cells[&d.dark], Cell::Number(12.0));
    assert!(t.get(d.count).is_none());
    assert!(t.by_name("space/gutter").is_some());
}

/// Removing a bound variable is opt-in, and once ticked its users keep the
/// value they drew, detached.
#[test]
fn a_ticked_removal_detaches_its_users() {
    let mut d = doc();
    let mut v = exported(&d);
    v.as_object_mut().unwrap().remove("radius");
    // The border style reads it by reference; it goes with it.
    v["styles"].as_object_mut().unwrap().remove("stroke");
    let r = reviewed(&mut d, &v);
    let gone = row(&r, "radius.m");
    assert_eq!(gone.sub.as_deref(), Some("read by 1 layer and 1 style"));
    apply(&mut d, &r, &[("radius.m", true)]);
    assert!(d.doc.variables().get(d.radius).is_none());
    assert_eq!(d.doc.get(d.rect).unwrap().corner_vars(), [None; 4]);
}

/// A reference between two new tokens is an alias; leaving the target unticked
/// is refused with both names.
#[test]
fn an_alias_to_an_unticked_token_is_refused() {
    let mut d = doc();
    let mut v = exported(&d);
    v["accent"] = json!({
        "base": { "$type": "color", "$value": "#ff8800" },
        "text": { "$type": "color", "$value": "{accent.base}" },
    });
    let r = reviewed(&mut d, &v);
    assert_eq!(
        row(&r, "accent.text").cells[0].new.as_ref().unwrap().text,
        "\u{2192} accent.base"
    );
    let ticked: Vec<bool> = r.rows.iter().map(|x| x.name != "accent.base").collect();
    let why = r.ops(&d.doc, &ticked).unwrap_err();
    assert_eq!(why, "accent.text reads accent.base, which is not ticked");
    apply(&mut d, &r, &[]);
    let t = d.doc.variables();
    let base = t.by_name("accent/base").unwrap().id;
    let text = t.by_name("accent/text").unwrap();
    assert!(text.cells.values().all(|c| *c == Cell::Alias(base)));
}

/// Kinds with no home are left out and named; the rest of the file still reads.
#[test]
fn a_type_with_no_home_is_left_out() {
    let mut d = doc();
    let mut v = exported(&d);
    v["motion"] =
        json!({ "ease": { "out": { "$type": "cubicBezier", "$value": [0.2, 0, 0, 1] } } });
    v["border"] = json!({ "focus": { "$type": "border", "$value": {
        "color": "#ff0000", "width": { "value": 2, "unit": "px" }, "style": "solid" } } });
    let r = reviewed(&mut d, &v);
    let left: Vec<_> = r
        .left_out
        .iter()
        .map(|l| (l.path.as_str(), l.ty.as_str()))
        .collect();
    // In the file's order, which `json!` writes sorted.
    assert_eq!(
        left,
        [
            ("border.focus", "border"),
            ("motion.ease.out", "cubicBezier")
        ]
    );
    assert!(r.rows.is_empty());
}

/// The review's own refusals name the token: one referring to itself, and a
/// loop; and what matches a variable or style of another kind is left out
/// rather than written over it.
///
/// flip: `match_tokens` without its kind check → the review is refused, the
/// border style's width now reading a colour.
#[test]
fn the_reviews_own_refusals_and_kind_mismatches() {
    let mut d = doc();
    let into = d.doc.variables().first_collection().id;
    let refused = |d: &mut Doc, v: Value| {
        review(&d.doc, &read(&v), into, &mut d.ids)
            .unwrap_err()
            .to_string()
    };
    let mut v = exported(&d);
    v["a"] = json!({"$type": "color", "$value": "{a}"});
    assert_eq!(refused(&mut d, v), "a: the token refers to itself");
    let mut v = exported(&d);
    v["a"] = json!({"$type": "color", "$value": "{b}"});
    v["b"] = json!({"$type": "color", "$value": "{a}"});
    assert!(refused(&mut d, v).ends_with("its references loop"));

    let mut v = exported(&d);
    v["radius"]["m"] = json!({"$type": "color", "$value": "#ff0000"});
    let styles = v["styles"]["fill"].as_object_mut().unwrap();
    styles.insert(
        "x".into(),
        json!({"$type": "color", "$value": "{styles.stroke.Hairline}"}),
    );
    let r = reviewed(&mut d, &v);
    let left: Vec<_> = r
        .left_out
        .iter()
        .map(|l| (l.path.as_str(), l.ty.as_str()))
        .collect();
    assert!(left.contains(&("radius.m", "a number here")), "{left:?}");
    assert!(
        left.contains(&("styles.fill.x", "a style of another kind here")),
        "{left:?}"
    );
    let ops = r.ops(&d.doc, &vec![true; r.rows.len()]).unwrap();
    assert!(
        !ops.iter().any(|o| matches!(o,
            Operation::SetVariable { var } if var.id == d.radius)),
        "radius/m is not written"
    );
}

/// What is not DTCG, or cannot be read, is refused with the first reason and
/// where it is.
#[test]
fn unreadable_files_are_refused_with_a_path() {
    assert!(
        parse("not json")
            .unwrap_err()
            .reason
            .starts_with("this is not JSON")
    );
    assert_eq!(
        parse("[1]").unwrap_err().reason,
        "a token file is a JSON object"
    );
    assert_eq!(
        parse("{}").unwrap_err().reason,
        "the file holds no design token"
    );
    let r =
        parse(r#"{"space": {"s": {"$type": "dimension", "$value": {"value": 4, "unit": "em"}}}}"#)
            .unwrap_err();
    assert_eq!(
        r.to_string(),
        "space.s: a dimension in em cannot be read; px or rem"
    );
    let r = parse(r#"{"a": {"$value": "{b}"}}"#).unwrap_err();
    assert_eq!(r.to_string(), "a: the token has no $type");
    // A px line height, the common slip, is told the multiplier DTCG means,
    // worked from the token's own size.
    let r = parse(
        r#"{"t": {"$type": "typography", "$value": {"fontSize": "16px", "lineHeight": "24px"}}}"#,
    )
    .unwrap_err();
    assert_eq!(
        r.to_string(),
        "t.lineHeight: a typography's `lineHeight` is a number, the multiple of its `fontSize`: 24px on 16px is 1.5"
    );
    // An sRGB object is held to the ranges every other spelling is.
    let r = parse(
        r#"{"c": {"$type": "color", "$value": {"colorSpace": "srgb", "components": [1, 0, 0], "alpha": 255}}}"#,
    )
    .unwrap_err();
    assert_eq!(r.to_string(), "c: an alpha of 255 is not between 0 and 1");
    let r = parse(
        r#"{"c": {"$type": "color", "$value": {"colorSpace": "srgb", "components": [1e39, 0, 0]}}}"#,
    )
    .unwrap_err();
    assert_eq!(r.to_string(), "c: a colour component is too large to hold");
    let mut d = doc();
    let dangling = parse(r#"{"a": {"$type": "color", "$value": "{nowhere.at.all}"}}"#).unwrap();
    let into = d.doc.variables().first_collection().id;
    let r = review(&d.doc, &dangling, into, &mut d.ids).unwrap_err();
    assert_eq!(
        r.to_string(),
        "a: refers to {nowhere.at.all}, which is not in the file"
    );
}

/// A file from elsewhere — no modes, no ids — is matched by path into the
/// default mode; group types are inherited, rem is 16px, and a typography token
/// becomes a text style.
#[test]
fn a_foreign_file_matches_by_path_into_the_default_mode() {
    let mut d = doc();
    let v = json!({
        "radius": { "$type": "dimension", "m": { "$value": "0.75rem" } },
        "brand": { "500": { "$type": "color", "$value": {
            "colorSpace": "oklch", "components": [0.7, 0.1, 250] } } },
        "heading": { "$type": "typography", "$value": {
            "fontFamily": ["Inter", "sans-serif"], "fontSize": "{radius.m}",
            "fontWeight": "bold", "letterSpacing": { "value": 0, "unit": "px" }, "lineHeight": 1.25 } },
    });
    let r = reviewed(&mut d, &v);
    assert_eq!(
        row(&r, "radius.m").cells[0].new.as_ref().unwrap().text,
        "12"
    );
    assert!(
        row(&r, "radius.m").cells[1].old.is_none(),
        "Dark keeps its value"
    );
    assert_eq!(row(&r, "brand.500").change, Change::Changed);
    assert_eq!(row(&r, "heading").change, Change::Added);
    // Everything of the document's own the file lacks is offered for removal.
    assert_eq!(row(&r, "count").change, Change::Removed);
    apply(&mut d, &r, &[]);
    let heading = d
        .doc
        .styles()
        .iter()
        .find(|s| s.name == "heading")
        .expect("the style was added");
    let StyleValue::Text(t) = &heading.value else {
        panic!("a text style")
    };
    assert_eq!(
        (t.font_family.as_str(), t.font_size, t.weight),
        ("Inter", 12.0, 700)
    );
    assert!(
        d.doc.variables().get(d.count).is_some(),
        "an unticked removal keeps it"
    );
    assert_eq!(
        d.doc.variables().get(d.radius).unwrap().cells[&d.dark],
        Cell::Number(12.0)
    );
}

/// A new typography token's line height of 1.2 is written as 1.2em: only a
/// held style's Auto, which exports as 1.2, is kept for it.
///
/// flip: the line height reading a missing one as 1.2 with no style held →
/// fails at "a new style's 1.2".
#[test]
fn a_new_type_style_keeps_a_line_height_of_one_point_two() {
    let mut d = doc();
    let v = json!({ "h2": { "$type": "typography", "$value": {
        "fontFamily": "Inter", "fontSize": "36px", "fontWeight": 700, "lineHeight": 1.2 } } });
    let r = reviewed(&mut d, &v);
    apply(&mut d, &r, &[]);
    let h2 = d
        .doc
        .styles()
        .iter()
        .find(|s| s.name == "h2")
        .expect("added");
    let StyleValue::Text(t) = &h2.value else {
        panic!("a text style")
    };
    assert_eq!(
        t.line_height,
        Some(mastik_core::Length::Em(1.2)),
        "a new style's 1.2"
    );
}

/// A linked file's review holds only what changed since the file was last
/// applied: a value the document changed meanwhile is not offered back.
#[test]
fn since_keeps_only_what_the_file_changed() {
    let mut d = doc();
    let applied = exported(&d);
    // The document moves on; so does the file, elsewhere.
    d.doc
        .apply(&Transaction(vec![Operation::SetVariableCell {
            id: d.count,
            mode: d.light,
            cell: Cell::Number(4.0),
        }]))
        .unwrap();
    let mut now = applied.clone();
    now["radius"]["m"]["$value"] = json!({ "value": 6, "unit": "px" });
    let mut r = reviewed(&mut d, &now);
    assert_eq!(r.rows.len(), 2, "{:?}", names(&r));
    r.since(&read(&now), &read(&applied));
    assert_eq!(names(&r), [("radius.m".to_string(), Change::Changed)]);
    assert_eq!(r.changes(), 1);
}

/// `since` offers a removal only of a token the old file held, and an added
/// mode only when the old file lacked it: a variable the document added since
/// and a mode both files have are left alone.
/// flip: `since`'s removal arm keeping every row → fails at "added since".
#[test]
fn since_keeps_a_removal_and_a_mode_only_when_the_file_changed_them() {
    let mut d = doc();
    let mut applied = exported(&d);
    let with_mode = |v: &mut Value, name: &str| {
        v["$extensions"]["io.github.fadion.mastik"]["modes"]
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": name }));
    };
    with_mode(&mut applied, "Sepia");
    // The document adds a variable the file never had.
    let extra = d.ids.mint_var();
    d.doc
        .apply(&Transaction(vec![add_var(
            extra,
            "extra",
            VarKind::Number,
            vec![(d.light, Cell::Number(1.0)), (d.dark, Cell::Number(1.0))],
        )]))
        .unwrap();
    let mut now = applied.clone();
    now.as_object_mut().unwrap().remove("count");
    with_mode(&mut now, "High contrast");
    let mut r = reviewed(&mut d, &now);
    let before: Vec<String> = names(&r).into_iter().map(|(n, _)| n).collect();
    assert!(
        before.contains(&"extra".to_string()) && before.contains(&"count".to_string()),
        "both removals are offered before `since`: {before:?}"
    );
    r.since(&read(&now), &read(&applied));
    let after: Vec<String> = names(&r).into_iter().map(|(n, _)| n).collect();
    assert!(
        !after.contains(&"extra".to_string()),
        "added since: {after:?}"
    );
    assert!(after.contains(&"count".to_string()), "the file dropped it");
    assert!(after.contains(&"Adds mode \u{201c}High contrast\u{201d}".to_string()));
    assert!(
        !after.contains(&"Adds mode \u{201c}Sepia\u{201d}".to_string()),
        "both files have it: {after:?}"
    );
}

/// A layout style's bound direction is a reader: a removal of its variable says
/// so.
/// flip: `style_vars` leaving out a layout's flow bindings → fails here.
#[test]
fn a_layout_styles_flow_binding_reads_its_variable() {
    let mut d = doc();
    let label = d.doc.variables().by_name("copy/label").unwrap().id;
    let mut v = exported(&d);
    // A string rides in the extension's `variables`, by name.
    v["$extensions"]["io.github.fadion.mastik"]["variables"]
        .as_object_mut()
        .unwrap()
        .remove("copy/label")
        .expect("the export wrote it");
    let layout = StyleValue::Layout(Box::new(mastik_core::style::LayoutStyle {
        display: mastik_core::container::Display::Flex(mastik_core::container::Flex {
            direction_var: Some(label),
            ..Default::default()
        }),
        spacing_vars: Default::default(),
    }));
    let op = add_style(&mut d.ids, "Stack", layout);
    d.doc.apply(&Transaction(vec![op])).unwrap();
    let r = reviewed(&mut d, &v);
    assert_eq!(
        row(&r, "copy.label").sub.as_deref(),
        Some("read by 1 style")
    );
}

/// A border's width read by reference binds the stroke style to the variable,
/// and a fill bound to a colour variable stays bound — both from the export's
/// `styles` group.
#[test]
fn style_references_bind_variables() {
    let mut d = doc();
    let mut v = exported(&d);
    v["styles"]["fill"]["Brand"]["$value"] = json!("{button.bg}");
    let r = reviewed(&mut d, &v);
    let brand = row(&r, "styles.fill.Brand");
    assert_eq!(brand.change, Change::Changed);
    assert_eq!(
        brand.cells[0].new.as_ref().unwrap().text,
        "\u{2192} button.bg"
    );
    apply(&mut d, &r, &[]);
    let style = d.doc.styles().iter().find(|s| s.name == "Brand").unwrap();
    let StyleValue::Fills(f) = &style.value else {
        panic!("a fill style")
    };
    assert_eq!(f[0].brush.var(), Some(d.bg));
    let _ = d.dark;
}

/// A style renamed in code keeps its id when a new style without one takes its
/// old path and comes first in the file.
/// flip: `want_styles` letting a path claim take a style another token's id
/// names → fails at the renamed style's name.
#[test]
fn a_new_style_at_a_renamed_ones_old_path_does_not_take_it() {
    let mut d = doc();
    let mut v = exported(&d);
    let card = v["styles"]["fill"]["Surface"]
        .as_object_mut()
        .unwrap()
        .remove("Card")
        .unwrap();
    let mut fresh = card.clone();
    fresh.as_object_mut().unwrap().remove("$extensions");
    v["styles"]["fill"]["Surface"]["Panel"] = card;
    v["styles"]["fill"]["Surface"]["Card"] = fresh;
    let id = d
        .doc
        .styles()
        .iter()
        .find(|s| s.name == "Surface/Card")
        .unwrap()
        .id;
    let r = reviewed(&mut d, &v);
    apply(&mut d, &r, &[]);
    assert_eq!(d.doc.styles().get(id).unwrap().name, "Surface/Panel");
    assert!(
        d.doc
            .styles()
            .iter()
            .any(|s| s.name == "Surface/Card" && s.id != id)
    );
}

/// A file starting with a byte-order mark, as Windows PowerShell's `>` writes
/// one, reads as the same file without it. flip: `parse` not skipping the mark
/// → refused as "not JSON".
#[test]
fn a_byte_order_mark_is_skipped() {
    let text = json!({ "space": { "$type": "dimension", "$value": "8px" } }).to_string();
    let plain = parse(&text).expect("tokens");
    let marked = parse(&format!("\u{feff}{text}")).expect("the same tokens");
    assert_eq!(format!("{marked:?}"), format!("{plain:?}"));
}
