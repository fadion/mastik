//! `mastik_core::diff`: what two states of one document report as changed.

use mastik_core::container::LayoutItem;
use mastik_core::diff::{Change, Diff, LayerDiff, Status, diff};
use mastik_core::kit::Origin;
use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
use mastik_core::meta::KitMark;
use mastik_core::peniko::Color;
use mastik_core::variable::{VarKind, Variable};
use mastik_core::{
    Brush, Cell, Document, Fill, IdSource, Mode, ModeId, NodeId, NodeKind, Operation, Transaction,
    VarId, io, item::keyed_by_position,
};

const RED: Color = Color::from_rgba8(255, 0, 0, 255);
const BLUE: Color = Color::from_rgba8(0, 0, 255, 255);

/// A frame `Card` holding `Bg` (at 10, 10, red) and `Dot`; a main `Button`
/// holding `Label`, and an instance of it holding a copy of `Label`; and a
/// two-mode table with one colour variable.
struct F {
    doc: Document,
    ids: IdSource,
    card: NodeId,
    bg: NodeId,
    dot: NodeId,
    label: NodeId,
    copy: NodeId,
    dark: ModeId,
    brand: VarId,
}

fn rect(id: NodeId, parent: NodeId, index: usize, name: &str, at: (f64, f64)) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Rect {
            size: Size::new(20.0, 20.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: Some(Affine::translate(at)),
        name: Some(name.into()),
    }
}

fn frame(id: NodeId, parent: NodeId, index: usize, name: &str) -> Operation {
    Operation::CreateNode {
        id,
        parent,
        index,
        kind: NodeKind::Artboard {
            size: Size::new(100.0, 100.0),
            corner_radii: RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        },
        transform: None,
        name: Some(name.into()),
    }
}

fn fill(id: NodeId, color: Color) -> Operation {
    Operation::SetFills {
        id,
        fills: keyed_by_position([Fill {
            brush: Brush::Solid(color).into(),
            visible: true,
        }]),
    }
}

fn fixture() -> F {
    let mut ids = IdSource::new(0xD1);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let [card, bg, dot, main, label, instance, copy] = [(); 7].map(|_| ids.mint());
    let (light, dark) = (ids.mint_mode(), ids.mint_mode());
    let brand = ids.mint_var();
    doc.apply(&Transaction(vec![
        frame(card, root, 0, "Card"),
        rect(bg, card, 0, "Bg", (10.0, 10.0)),
        fill(bg, RED),
        rect(dot, card, 1, "Dot", (40.0, 40.0)),
        frame(main, root, 1, "Button"),
        rect(label, main, 0, "Label", (0.0, 0.0)),
        Operation::SetComponent {
            id: main,
            component: true,
        },
        frame(instance, root, 2, "Button"),
        rect(copy, instance, 0, "Label", (0.0, 0.0)),
        Operation::SetLink {
            id: instance,
            link: Some(main),
        },
        Operation::SetLink {
            id: copy,
            link: Some(label),
        },
        Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: Mode {
                id: light,
                name: "Light".into(),
            },
            index: 0,
            cells: vec![],
        },
        Operation::AddMode {
            collection: mastik_core::variable::CollectionId::FIRST,
            mode: Mode {
                id: dark,
                name: "Dark".into(),
            },
            index: 1,
            cells: vec![],
        },
        Operation::AddVariable {
            var: Variable {
                id: brand,
                name: "brand/500".into(),
                kind: VarKind::Color,
                cells: [(light, Cell::Color(RED)), (dark, Cell::Color(BLUE))].into(),
                scope: None,
                origin: None,
                forked: None,
                description: String::new(),
            },
        },
    ]))
    .expect("the fixture");
    F {
        doc,
        ids,
        card,
        bg,
        dot,
        label,
        copy,
        dark,
        brand,
    }
}

fn edited(f: &F, ops: Vec<Operation>) -> Document {
    let mut doc = f.doc.clone();
    doc.apply(&Transaction(ops)).expect("the edit");
    doc
}

/// The entry whose trail is `trail`, on any page.
fn layer<'a>(d: &'a Diff, trail: &[&str]) -> Option<&'a LayerDiff> {
    d.pages
        .iter()
        .flat_map(|p| &p.layers)
        .find(|l| l.trail == trail)
}

fn change(what: &str, before: &str, after: &str) -> Change {
    Change {
        what: what.into(),
        before: Some(before.into()),
        after: Some(after.into()),
    }
}

fn moved(id: NodeId, x: f64, y: f64) -> Operation {
    Operation::SetTransform {
        id,
        transform: Affine::translate((x, y)),
    }
}

/// A document against its own save and reload: deterministic ids and values,
/// so nothing at all.
#[test]
fn a_document_and_its_reload_differ_in_nothing() {
    let f = fixture();
    let reloaded = io::load(&io::save(&f.doc).unwrap()).unwrap();
    let d = diff(&f.doc, &reloaded);
    assert!(d.is_empty(), "{}", d.text());
}

/// A half-pixel move, a rename and a recolour each read as the inspector shows
/// them; a move under `EPSILON` is noise and reports nothing.
///
/// flip: `differs` answering any non-zero difference → fails at the `Dot` assertion.
#[test]
fn a_half_pixel_move_is_reported_and_float_noise_is_not() {
    let f = fixture();
    let b = edited(
        &f,
        vec![
            moved(f.bg, 10.5, 10.0),
            Operation::SetName {
                id: f.bg,
                name: "Background".into(),
            },
            fill(f.bg, BLUE),
            moved(f.dot, 40.004, 40.0),
        ],
    );
    let d = diff(&f.doc, &b);
    let bg = layer(&d, &["Card", "Background"]).expect("Bg is reported");
    assert_eq!(bg.status, Status::Changed);
    for c in [
        change("name", "“Bg”", "“Background”"),
        change("position", "10, 10", "10.5, 10"),
        change("fill 1", "#FF0000", "#0000FF"),
    ] {
        assert!(
            bg.changes.contains(&c),
            "{c:?} missing from {:?}",
            bg.changes
        );
    }
    assert!(layer(&d, &["Card", "Dot"]).is_none(), "{}", d.text());
}

/// A deleted frame is one entry counting its contents, and a new layer is one
/// entry; neither lists its descendants.
#[test]
fn a_removed_frame_counts_the_layers_it_took() {
    let mut f = fixture();
    let fresh = f.ids.mint();
    let root = f.doc.first_page();
    let b = edited(
        &f,
        vec![
            Operation::DeleteNode { id: f.card },
            rect(fresh, root, 0, "New", (0.0, 0.0)),
        ],
    );
    let d = diff(&f.doc, &b);
    let card = layer(&d, &["Card"]).expect("Card is reported");
    assert_eq!((card.status, card.inside), (Status::Removed, 2));
    assert!(layer(&d, &["Card", "Bg"]).is_none(), "{}", d.text());
    let new = layer(&d, &["New"]).expect("New is reported");
    assert_eq!(
        (new.status, new.kind.as_str()),
        (Status::Added, "Rectangle")
    );
}

/// A new frame holding two new layers is one entry counting them, as its
/// deletion is; a layer it holds that was there before is listed as moved in.
///
/// flip: `visit` listing an added layer under an added one → fails at the
/// entry count, `Hero › Shape` and `Hero › Line` listed too.
#[test]
fn an_added_frame_counts_the_layers_it_brought() {
    let mut f = fixture();
    let [hero, shape, line] = [(); 3].map(|_| f.ids.mint());
    let root = f.doc.first_page();
    let added = |into| {
        edited(
            &f,
            vec![
                frame(hero, root, 0, "Hero"),
                rect(shape, hero, 0, "Shape", (0.0, 0.0)),
                rect(line, hero, 1, "Line", (0.0, 0.0)),
            ]
            .into_iter()
            .chain(into)
            .collect(),
        )
    };
    let d = diff(&f.doc, &added(None));
    assert_eq!(d.pages[0].layers.len(), 1, "{}", d.text());
    let hero_entry = layer(&d, &["Hero"]).expect("Hero is reported");
    assert_eq!((hero_entry.status, hero_entry.inside), (Status::Added, 2));
    assert_eq!(diff(&added(None), &f.doc).pages[0].layers.len(), 1);

    let moved_in = Operation::Reparent {
        id: f.dot,
        new_parent: hero,
        index: 0,
    };
    let d = diff(&f.doc, &added(Some(moved_in)));
    let dot = layer(&d, &["Hero", "Dot"]).expect("Dot is reported under Hero");
    assert_eq!(dot.status, Status::Changed);
    assert!(dot.changes.iter().any(|c| c.what == "parent"), "{dot:?}");
    assert_eq!(layer(&d, &["Hero"]).map(|l| l.inside), Some(2));
}

/// Raising one layer past its siblings reports that layer's order, not theirs.
///
/// flip: `moved_in_order` answering every shared item whose index changed →
/// fails at the layer count, the frames moved past reported too.
#[test]
fn a_raised_layer_is_the_one_reported_as_reordered() {
    let f = fixture();
    let card = f.card;
    let b = edited(&f, vec![Operation::Reorder { id: card, index: 2 }]);
    let d = diff(&f.doc, &b);
    let entry = layer(&d, &["Card"]).expect("Card is reported");
    assert_eq!(
        entry.changes,
        [change(
            "order",
            "3 of 3 from the top",
            "1 of 3 from the top"
        )]
    );
    assert_eq!(d.pages[0].layers.len(), 1, "{}", d.text());
}

/// A change a copy shares with the layer it was copied from is reported once,
/// on the main; a copy's own override reads under its instance.
///
/// flip: dropping the echo filter in `layer_changes` → fails at the first
/// `is_none`, the copy's fill reported beside the main's.
#[test]
fn a_copy_reports_its_overrides_under_its_instance_and_not_its_mains_changes() {
    let f = fixture();
    let b = edited(&f, vec![fill(f.label, BLUE), fill(f.copy, BLUE)]);
    let d = diff(&f.doc, &b);
    assert!(layer(&d, &["Button", "Label"]).is_some(), "{}", d.text());
    assert!(
        layer(&d, &["Button (instance)", "Label"]).is_none(),
        "{}",
        d.text()
    );

    let b = edited(
        &f,
        vec![Operation::SetOpacity {
            id: f.copy,
            opacity: 0.5,
        }],
    );
    let d = diff(&f.doc, &b);
    let copy = layer(&d, &["Button (instance)", "Label"]).expect("the override is reported");
    assert_eq!(copy.changes, [change("opacity", "1", "0.5")]);
}

/// A field this module never names is compared through the saved form all the
/// same, under its own key.
#[test]
fn a_field_with_no_word_here_is_still_compared() {
    let f = fixture();
    let b = edited(
        &f,
        vec![Operation::SetProportionsLocked {
            id: f.dot,
            locked: true,
        }],
    );
    let d = diff(&f.doc, &b);
    let dot = layer(&d, &["Card", "Dot"]).expect("Dot is reported");
    assert_eq!(dot.changes, [change("proportions locked", "off", "on")]);
}

/// A variable's cell reads under the variable's and the mode's names, not ids.
#[test]
fn a_variable_cell_reads_by_name() {
    let f = fixture();
    let b = edited(
        &f,
        vec![Operation::SetVariableCell {
            id: f.brand,
            mode: f.dark,
            cell: Cell::Color(RED),
        }],
    );
    let d = diff(&f.doc, &b);
    assert_eq!(
        d.document,
        [change("variable “brand/500” Dark", "#0000FF", "#FF0000")],
        "{}",
        d.text()
    );
}

/// A later collection's cell reads under its mode's name, and the first
/// collection's own name change reads as the collection's.
///
/// flip: `Differ::new` leaving out the later collections' modes → fails at the
/// first `assert_eq`, the mode read as its id.
#[test]
fn a_later_collections_cell_and_the_first_collections_name_read_by_name() {
    let mut f = fixture();
    let (theme, night, surface) = (f.ids.mint_collection(), f.ids.mint_mode(), f.ids.mint_var());
    let a = edited(
        &f,
        vec![
            Operation::AddCollection {
                collection: mastik_core::variable::Collection {
                    id: theme,
                    name: "Theme".into(),
                    modes: vec![Mode {
                        id: night,
                        name: "Night".into(),
                    }],
                    breakpoints: None,
                },
                index: 1,
            },
            Operation::AddVariable {
                var: Variable {
                    id: surface,
                    name: "surface".into(),
                    kind: VarKind::Color,
                    cells: [(night, Cell::Color(RED))].into(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ],
    );
    let mut b = a.clone();
    b.apply(&Transaction(vec![Operation::SetVariableCell {
        id: surface,
        mode: night,
        cell: Cell::Color(BLUE),
    }]))
    .expect("the edit");
    let d = diff(&a, &b);
    assert_eq!(
        d.document,
        [change("variable “surface” Night", "#FF0000", "#0000FF")]
    );

    let mut b = a.clone();
    b.apply(&Transaction(vec![Operation::SetCollectionName {
        id: mastik_core::variable::CollectionId::FIRST,
        name: "Brand".into(),
    }]))
    .expect("the rename");
    let d = diff(&a, &b);
    assert_eq!(
        d.document,
        [change("collection “Brand” name", "“Variables”", "“Brand”")]
    );
    assert_eq!(d.document[0].kind(), "collection");
}

/// A tokens file applied again is one change, not one per leaf of the copy kept
/// of it; a link made or moved is one change naming the file.
///
/// flip: `document_changes` without its `tokens_link` arm → fails at the first
/// `assert_eq`, a line per changed token.
#[test]
fn a_tokens_file_applied_again_is_one_change() {
    let f = fixture();
    let link = |path: &str, base: u32| mastik_core::meta::TokensLink {
        path: path.into(),
        applied: serde_json::json!({
            "color": {
                "a": { "$value": format!("#{base:06X}") },
                "b": { "$value": format!("#{:06X}", base + 1) },
                "c": { "$value": format!("#{:06X}", base + 2) },
            }
        }),
        into: None,
    };
    let with = |l: Option<mastik_core::meta::TokensLink>| {
        let mut doc = f.doc.clone();
        doc.set_tokens_link(l);
        doc
    };
    let a = with(Some(link("C:/t.json", 0x10)));
    let d = diff(&a, &with(Some(link("C:/t.json", 0x20))));
    assert_eq!(
        d.document,
        [change("tokens link", "applied", "applied again")]
    );
    let d = diff(&with(None), &a);
    assert_eq!(
        d.document,
        [Change {
            what: "tokens link".into(),
            before: None,
            after: Some("C:/t.json".into()),
        }]
    );
    let d = diff(&a, &with(Some(link("D:/t_2.json", 0x10))));
    assert_eq!(
        d.document,
        [change("tokens link", "C:/t.json", "D:/t_2.json")]
    );
}

/// A change outside every page names its subject: a list item by its noun and its
/// name or place, a block by its first word.
///
/// flip: `Change::subject` answering the noun alone → fails at the first `assert_eq`.
#[test]
fn a_document_change_names_its_subject() {
    let mut f = fixture();
    let var = f.ids.mint_var();
    let cells = f.doc.variables().modes().map(|m| (m.id, Cell::Color(RED)));
    let b = edited(
        &f,
        vec![
            Operation::SetVariableCell {
                id: f.brand,
                mode: f.dark,
                cell: Cell::Color(RED),
            },
            Operation::AddVariable {
                var: Variable {
                    id: var,
                    name: "brand / 600".into(),
                    kind: VarKind::Color,
                    cells: cells.collect(),
                    scope: None,
                    origin: None,
                    forked: None,
                    description: String::new(),
                },
            },
        ],
    );
    let d = diff(&f.doc, &b);
    let subjects: Vec<&str> = d.document.iter().map(Change::subject).collect();
    assert_eq!(
        subjects,
        ["variable “brand/500”", "variable “brand / 600”"],
        "{}",
        d.text()
    );
    assert!(d.document.iter().all(|c| c.kind() == "variable"));
    assert_eq!(change("guide 3 position", "1", "2").subject(), "guide 3");
    assert_eq!(
        change("library kit sharing", "on", "off").subject(),
        "library"
    );
    assert_eq!(change("styles", "a", "b").subject(), "styles");
}

/// A list the file leaves out while empty reads as items added to an empty
/// list, not as the whole list appearing.
///
/// flip: `skipped_default` answering `None` for a list → fails at the `assert_eq`, the
/// change reading `effects added: [drop shadow]`.
#[test]
fn a_first_effect_reads_as_an_item_added() {
    let f = fixture();
    let shadow = mastik_core::EffectKind::all_defaults()[0].clone();
    let b = edited(
        &f,
        vec![Operation::SetEffects {
            id: f.dot,
            effects: keyed_by_position([mastik_core::Effect::new(shadow)]),
        }],
    );
    let d = diff(&f.doc, &b);
    let dot = layer(&d, &["Card", "Dot"]).expect("Dot is reported");
    assert_eq!(
        dot.changes,
        [Change {
            what: "effect 1".into(),
            before: None,
            after: Some("drop shadow".into()),
        }]
    );
}

/// A number the file skips at one reads from one: a flex child's shrink.
///
/// flip: `("shrink", "1")` taken out of `SKIPPED_AT` → 1 → 0 reads as `none → 0`
/// and fails at the first `assert_eq`.
#[test]
fn a_number_skipped_at_one_reads_from_one() {
    let f = fixture();
    let item = |shrink| Operation::SetLayoutItem {
        id: f.dot,
        item: LayoutItem {
            grow: 1.0,
            shrink,
            ..Default::default()
        },
    };
    let a = edited(&f, vec![item(1.0)]);
    let to = |shrink| {
        let mut b = a.clone();
        b.apply(&Transaction(vec![item(shrink)])).expect("the edit");
        b
    };
    let d = diff(&a, &to(0.0));
    let dot = layer(&d, &["Card", "Dot"]).expect("Dot is reported");
    assert_eq!(dot.changes, [change("item shrink", "1", "0")]);
    let d = diff(&a, &to(2.0));
    let dot = layer(&d, &["Card", "Dot"]).expect("Dot is reported");
    assert_eq!(dot.changes, [change("item shrink", "1", "2")]);
}

/// A noise's density, which the file skips at one, reads from one.
/// flip: `("density", "1.0")` taken out of `SKIPPED_AT` → reads `0 → 0.4`.
#[test]
fn a_noise_density_skipped_at_one_reads_from_one() {
    let f = fixture();
    let noise = |density| Operation::SetEffects {
        id: f.dot,
        effects: keyed_by_position([mastik_core::Effect::new(mastik_core::EffectKind::Noise(
            mastik_core::Noise {
                density,
                ..Default::default()
            },
        ))]),
    };
    let a = edited(&f, vec![noise(1.0)]);
    let b = edited(&f, vec![noise(0.4)]);
    let d = diff(&a, &b);
    let dot = layer(&d, &["Card", "Dot"]).expect("Dot is reported");
    assert_eq!(dot.changes.len(), 1, "{:?}", dot.changes);
    let c = &dot.changes[0];
    assert_eq!(
        (c.before.as_deref(), c.after.as_deref()),
        (Some("1"), Some("0.4")),
        "{c:?}"
    );
}

/// A kit that stops sharing is a change, though the file skips `sharing` at on.
///
/// flip: `("sharing", "true")` taken out of `SKIPPED_AT` → still reported, by
/// the flag rule in `skipped_default`; flipping both is what makes it read as
/// nothing.
#[test]
fn a_kit_that_stops_sharing_differs() {
    let f = fixture();
    let mut a = f.doc.clone();
    let mut meta = a.meta().clone();
    meta.kit = Some(KitMark::default());
    a.set_meta(meta.clone());
    let mut b = a.clone();
    meta.kit.as_mut().expect("a kit").sharing = false;
    b.set_meta(meta);
    let d = diff(&a, &b);
    assert!(!d.is_empty());
    assert_eq!(d.document, [change("library kit sharing", "on", "off")]);
}

fn add_page(id: NodeId, index: usize, name: &str) -> Operation {
    Operation::AddPage {
        id,
        index,
        name: name.into(),
        ground: Some(Color::from_rgba8(255, 255, 255, 255)),
        draft: false,
        modes: Vec::new(),
        flows: Vec::new(),
        play: Default::default(),
    }
}

/// A page added reads as one entry counting its layers, with none of them
/// listed; the same page taken away reads as removed, counted alike.
#[test]
fn an_added_or_removed_page_counts_its_layers() {
    let mut f = fixture();
    let (page, frame_id, inner) = (f.ids.mint(), f.ids.mint(), f.ids.mint());
    let b = edited(
        &f,
        vec![
            add_page(page, 1, "Second"),
            frame(frame_id, page, 0, "Hero"),
            rect(inner, frame_id, 0, "Shape", (0.0, 0.0)),
        ],
    );
    let d = diff(&f.doc, &b);
    assert_eq!(d.pages.len(), 1, "{}", d.text());
    let added = &d.pages[0];
    assert_eq!(
        (added.name.as_str(), added.status, added.inside),
        ("Second", Status::Added, 2)
    );
    assert!(added.layers.is_empty());
    let d = diff(&b, &f.doc);
    assert_eq!(d.pages.len(), 1, "{}", d.text());
    let removed = &d.pages[0];
    assert_eq!(
        (removed.name.as_str(), removed.status, removed.inside),
        ("Second", Status::Removed, 2)
    );
}

/// Two pages swapped are one order change, on the page that moved; a page's
/// background reads as its colour.
#[test]
fn a_page_move_and_background_are_page_changes() {
    let mut f = fixture();
    let page = f.ids.mint();
    let first = f.doc.first_page();
    let a = edited(&f, vec![add_page(page, 1, "Second")]);
    let mut b = a.clone();
    b.apply(&Transaction(vec![
        Operation::MovePage { id: page, index: 0 },
        Operation::SetPageGround {
            id: first,
            ground: Some(RED),
        },
    ]))
    .expect("the edit");
    let d = diff(&a, &b);
    let orders: Vec<&Change> = d
        .pages
        .iter()
        .flat_map(|p| &p.changes)
        .filter(|c| c.what == "order")
        .collect();
    assert_eq!(orders.len(), 1, "{}", d.text());
    let ground = d
        .pages
        .iter()
        .find(|p| p.id == first.to_wire())
        .expect("the first page is reported");
    assert!(
        ground
            .changes
            .iter()
            .any(|c| c.what == "background" && c.after.as_deref() == Some("#FF0000")),
        "{}",
        d.text()
    );
}

/// A main vendored into the vault reads under the vault, as a layer added.
#[test]
fn a_layer_added_in_the_vault_is_reported_under_it() {
    let mut f = fixture();
    let (vault, main, source) = (f.ids.mint(), f.ids.mint(), f.ids.mint());
    let a = edited(&f, vec![Operation::OpenVault { id: vault }]);
    let mut b = a.clone();
    b.apply(&Transaction(vec![
        frame(main, vault, 0, "Chip"),
        Operation::SetComponent {
            id: main,
            component: true,
        },
        Operation::SetOrigin {
            id: main,
            origin: Some(Origin {
                kit: "0123456789abcdef0123456789abcdef".into(),
                node: source,
                version: 1,
                name: Some("Kit".into()),
            }),
        },
    ]))
    .expect("a vendored main");
    let d = diff(&a, &b);
    let block = d
        .pages
        .iter()
        .find(|p| p.id == vault.to_wire())
        .expect("the vault is reported");
    assert_eq!(block.layers.len(), 1, "{}", d.text());
    assert_eq!(block.layers[0].status, Status::Added);
    assert_eq!(block.layers[0].trail, ["Chip"]);
}

/// One layer raised among twenty thousand siblings is one order change. That it
/// is worked out in linear work, not a 1.6 GB table of every pair, is pinned by
/// `moved_in_order_compares_linearly` in `src/diff.rs`.
#[test]
fn a_raise_among_many_siblings_is_one_change() {
    const N: usize = 20_000;
    let mut ids = IdSource::new(0xD2);
    let root = ids.mint();
    let mut a = Document::new(root);
    let dots: Vec<NodeId> = (0..N).map(|_| ids.mint()).collect();
    let ops = (dots.iter().enumerate())
        .map(|(i, id)| rect(*id, root, i, "Dot", (0.0, 0.0)))
        .collect();
    a.apply(&Transaction(ops)).expect("the dots");
    let mut b = a.clone();
    b.apply(&Transaction(vec![Operation::Reorder {
        id: dots[10],
        index: N - 1,
    }]))
    .expect("the raise");
    let d = diff(&a, &b);
    let layers = &d.pages[0].layers;
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].id, dots[10].to_wire());
    assert_eq!(
        layers[0].changes,
        [change(
            "order",
            "19990 of 20000 from the top",
            "1 of 20000 from the top"
        )]
    );
}

/// A layer's motion reads as *motion* lines: a track as its keys in the
/// inspector's units, an ease alone as changed, the timeline's settings by name;
/// none of it as the saved form's fields.
///
/// flip: `fields` comparing the saved `tracks` too → fails at "the added tracks".
#[test]
fn motion_is_reported_per_layer_in_its_own_words() {
    use mastik_core::motion::{Ease, Key, Property, Repeat, Timeline, Track, Value};
    use mastik_core::prototype::Easing;
    let mut f = fixture();
    let track = |p, ease, keys: &[(u32, f64)]| Track {
        property: p,
        keys: keys
            .iter()
            .map(|&(ms, v)| Key {
                ms,
                value: Value::Number(v),
                ease,
            })
            .collect(),
        by_parent: false,
    };
    let (x, op) = (f.ids.mint_item(), f.ids.mint_item());
    let tracks = |xs: &[(u32, f64)], ease| Operation::SetTracks {
        id: f.bg,
        tracks: vec![
            mastik_core::Keyed::new(x, track(Property::X, Ease::default(), xs)),
            mastik_core::Keyed::new(op, track(Property::Opacity, ease, &[(0, 0.0), (500, 1.0)])),
        ],
    };
    let a = edited(&f, vec![tracks(&[(0, 0.0), (500, 40.0)], Ease::default())]);
    let added = diff(&f.doc, &a);
    let bg = layer(&added, &["Card", "Bg"]).expect("Bg");
    assert_eq!(
        bg.changes,
        [
            Change {
                what: "motion x".into(),
                before: None,
                after: Some("0 s: 0, 0.5 s: 40".into()),
            },
            Change {
                what: "motion opacity".into(),
                before: None,
                after: Some("0 s: 0%, 0.5 s: 100%".into()),
            },
        ],
        "the added tracks"
    );
    let b = edited(
        &f,
        vec![
            tracks(&[(0, 0.0), (600, 50.0)], Ease::Curve(Easing::Linear)),
            Operation::SetTimeline {
                id: f.card,
                timeline: Some(Timeline {
                    length_ms: 2000,
                    repeat: Repeat::Forever,
                    ..Timeline::default()
                }),
            },
        ],
    );
    let d = diff(&a, &b);
    assert_eq!(
        layer(&d, &["Card", "Bg"]).expect("Bg").changes,
        [
            change("motion x", "0 s: 0, 0.5 s: 40", "0 s: 0, 0.6 s: 50"),
            Change {
                what: "motion opacity ease changed".into(),
                before: None,
                after: None,
            },
        ],
        "the x track"
    );
    assert_eq!(
        layer(&d, &["Card"]).expect("Card").changes,
        [
            change("motion length", "1 s", "2 s"),
            change("motion repeat", "once", "forever"),
        ]
    );
}

/// A track whose property changes under the same id and keys — a path turned
/// to turn with it, or moved to another layer — reads as a change of what it
/// keys.
///
/// flip: `motion_changes` comparing only the keys and eases → fails at "turn
/// with path".
#[test]
fn a_tracks_property_changed_alone_is_reported() {
    use mastik_core::motion::{Ease, Key, Property, Track, Value};
    let f = fixture();
    let id = mastik_core::IdSource::new(0xD2).mint_item();
    let along = |layer, turn| Operation::SetTracks {
        id: f.bg,
        tracks: vec![mastik_core::Keyed::new(
            id,
            Track {
                property: Property::Path { layer, turn },
                keys: [(0, 0.0), (500, 1.0)]
                    .map(|(ms, v)| Key {
                        ms,
                        value: Value::Number(v),
                        ease: Ease::default(),
                    })
                    .to_vec(),
                by_parent: false,
            },
        )],
    };
    let a = edited(&f, vec![along(f.dot, false)]);
    let b = edited(&f, vec![along(f.dot, true)]);
    assert_eq!(
        layer(&diff(&a, &b), &["Card", "Bg"]).expect("Bg").changes,
        [change("motion path", "along Dot", "along Dot, turning")],
        "turn with path"
    );
    let c = edited(&f, vec![along(f.card, true)]);
    assert_eq!(
        layer(&diff(&b, &c), &["Card", "Bg"]).expect("Bg").changes,
        [change(
            "motion path",
            "along Dot, turning",
            "along Card, turning"
        )],
        "another path"
    );
}

/// What a timeline plays reads as *motion plays*, its scroller by name and its
/// range with it, and a range changed alone as *motion range*.
///
/// flip: `motion_changes` saying the range only on its own line → fails at
/// "the range rides the change".
#[test]
fn a_timeline_that_follows_the_scroll_reads_as_what_it_plays() {
    use mastik_core::motion::{Drive, Timeline};
    let f = fixture();
    let scroll = |from, to| Operation::SetTimeline {
        id: f.card,
        timeline: Some(Timeline {
            drive: Drive::Scroll {
                frame: Some(f.bg),
                from,
                to,
            },
            ..Timeline::default()
        }),
    };
    let over_time = edited(
        &f,
        vec![Operation::SetTimeline {
            id: f.card,
            timeline: Some(Timeline::default()),
        }],
    );
    let a = edited(&f, vec![scroll(0.0, 600.0)]);
    assert_eq!(
        layer(&diff(&over_time, &a), &["Card"])
            .expect("Card")
            .changes,
        [change(
            "motion plays",
            "after the transition",
            "with Bg's scroll, 0–600 px"
        )],
        "the range rides the change"
    );
    let b = edited(&f, vec![scroll(0.0, 400.0)]);
    assert_eq!(
        layer(&diff(&a, &b), &["Card"]).expect("Card").changes,
        [change("motion range", "0–600 px", "0–400 px")]
    );
}

/// An instance's clock reads setting by setting, one it leaves to the timeline
/// as *the timeline's*.
///
/// flip: `motion_changes` not calling `clock_changes` → fails at "the clock".
#[test]
fn an_instance_clock_is_reported_setting_by_setting() {
    use mastik_core::motion::{InstanceClock, Repeat};
    let f = fixture();
    let instance = f.doc.get(f.copy).unwrap().parent().unwrap();
    let b = edited(
        &f,
        vec![Operation::SetClock {
            id: instance,
            clock: InstanceClock {
                delay_ms: Some(-400),
                repeat: Some(Repeat::Hold),
                ..InstanceClock::default()
            },
        }],
    );
    let d = diff(&f.doc, &b);
    assert_eq!(
        layer(&d, &["Button (instance)"])
            .expect("the instance")
            .changes,
        [
            change("motion clock delay", "the timeline's", "-400 ms"),
            change("motion clock repeat", "the timeline's", "hold"),
        ],
        "the clock"
    );
}
