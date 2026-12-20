//! The context-menu registry (`docs/context-menus.md`).
//!
//! One list, not a list per menu: a row's label, glyph, chord, group and verb live
//! here once, and every menu is a filtered projection of the canonical order in
//! [`Group`] (`docs/context-menus.md` §3), so the canvas and layers-panel menus
//! show identical rows in identical order. Nothing here may know it is drawn as a
//! menu; the command palette and cheatsheet read the same shape.
//!
//! Kind decides presence; state decides enabled. A row whose only purpose is to
//! undo a non-default state (*Reset crop*, *Reset origin*) is omitted when the
//! state is default rather than shown dim.
//!
//! Opening, closing and placing the menu is `MastikApp::context_menu_ui`; painting
//! a row is `ui::menu_row`. This module answers which rows apply to a target, in
//! what state.
//!
//! Both *Export* rows were withdrawn (a decided non-goal) and the ruler's unit menu
//! was struck. A frame's *Background…* row (§5.1) is absent: the background is now
//! its fill list, and whether the row returns against it is open for the
//! maintainer.

use crate::theme::icon;
use mastik_core::chart::ChartKind;
use mastik_core::repeat::Way;
use mastik_core::{BoolOp, GuideId, NodeId, NodeKind, build};

use crate::input::ViewSwitch;

mod doc_menu;
mod host;
mod perform;
mod refusal;
mod registry;
mod rows;

pub(crate) use host::MENU_W;
#[cfg(test)]
use host::{ROW_H, SEP_H};
pub use registry::*;
pub use rows::*;

use crate::app::{ContextMenu, MastikApp, TopMenu};
use crate::panels::{PaintSlot, paint};
use crate::tools::Tool;
use crate::ui::{Nav, Step, navigate_index, pointer_moved};
use eframe::egui;
use mastik_core::edit;
use mastik_core::kurbo::Point;
use mastik_core::{Operation, Transaction};

#[cfg(test)]
mod tests {
    use super::*;

    fn id(seq: u64) -> NodeId {
        NodeId { actor: 1, seq }
    }

    /// R4: opening a context menu clears every floating thing but image editing's
    /// card and the lane cards; `open_context_menu` says how this set differs from
    /// `MastikApp::a_popover_is_open`.
    #[test]
    fn opening_a_context_menu_clears_every_floating_thing() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let mut app = crate::app::MastikApp::headless(&ctx);
        app.open_menu = crate::app::TopMenu::Zoom;
        app.popovers.stroke_menu = Some(0);
        app.popovers.effect_menu = Some((id(2), 0));
        app.popovers.export_menu = true;
        app.popovers.export_row = Some(0);
        app.popovers.stroke_dash_text = Some((0, "4 2".into()));
        app.popovers.action = Some(crate::panels::prototype::ActionAt {
            node: id(3),
            reaction: mastik_core::ItemId(id(4)),
            action: mastik_core::ItemId(id(5)),
        });
        app.tool = crate::tools::Tool::ImageEdit;
        app.lane = Some(crate::app::LaneCard::Brush);

        app.open_context_menu(&ctx, Target::Canvas, None);

        assert!(app.context_menu.is_some(), "the menu opened");
        assert_eq!(app.open_menu, crate::app::TopMenu::None);
        assert!(app.doc_now.picker.is_none());
        assert!(app.popovers.stroke_menu.is_none());
        assert!(app.popovers.type_menu.is_none());
        assert!(
            app.popovers.effect_menu.is_none(),
            "the effects popover survived"
        );
        assert!(!app.popovers.export_menu, "the Export menu survived");
        assert!(app.popovers.export_row.is_none(), "an Export row survived");
        assert!(
            app.popovers.stroke_dash_text.is_none(),
            "a dash draft survived"
        );
        assert!(app.popovers.action.is_none(), "an action popover survived");
        assert_eq!(
            app.tool,
            crate::tools::Tool::ImageEdit,
            "and image editing is not a floating thing somebody opened"
        );
        assert_eq!(
            app.lane,
            Some(crate::app::LaneCard::Brush),
            "a lane card stays up beside a menu"
        );
    }

    /// Focus mode opens a menu, and a cancelled gesture still refuses (R1).
    ///
    /// flip: restoring `|| self.focus` in `open_context_menu` → fails at "focus
    /// mode is a chrome switch"; deleting the whole condition → fails at "a press
    /// that cancelled a gesture still spends the click".
    #[test]
    fn focus_mode_opens_a_menu_and_a_cancelled_gesture_still_does_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);

        let mut app = crate::app::MastikApp::headless(&ctx);
        app.focus = true;
        app.open_context_menu(&ctx, Target::Canvas, None);
        assert!(
            app.context_menu.is_some(),
            "focus mode is a chrome switch, not a switch over what the canvas \
             answers — the menu is the canvas answering a click (§15 D750, D756)"
        );

        let mut app = crate::app::MastikApp::headless(&ctx);
        app.gesture_cancelled = true;
        app.open_context_menu(&ctx, Target::Canvas, None);
        assert!(
            app.context_menu.is_none(),
            "a press that cancelled a gesture still spends the click (R1, §15 D168)"
        );

        let mut app = crate::app::MastikApp::headless(&ctx);
        app.focus = true;
        app.gesture_cancelled = true;
        app.open_context_menu(&ctx, Target::Canvas, None);
        assert!(
            app.context_menu.is_none(),
            "a cancelled gesture refuses in focus mode too"
        );
    }

    /// A menu open, with everything not named left at its quietest. Fields that
    /// dim a row (`can_frame`, `can_copy_props`, `drifted`, ...) default to the
    /// ordinary case so a test about their dimming cannot pass by accident; fields
    /// that add a row default off so row counts stay stable.
    fn open<'a>(target: Target, selection: &'a [NodeId], kinds: &'a [Kind]) -> Context<'a> {
        Context {
            target,
            selection,
            can_paste: false,
            can_replace: false,
            assistant_on: false,
            scope_row: None,
            kinds,
            state: LayerState::default(),
            any_guides: false,
            view: ViewState::default(),
            focus: false,
            segment_selected: false,
            on_segment: false,
            can_join: false,
            split_refused: None,
            mesh_lines: None,
            join_paths_refused: None,
            text_outlineable: true,
            on_a_rail: false,
            rail_flipped: false,
            can_copy_props: true,
            has_key: false,
            has_props: false,
            prototype: false,
            can_copy_interactions: false,
            has_interactions: false,
            system_text: false,
            text_selection: false,
            text_empty: true,
            spelling: None,
            can_frame: true,
            ungroups_frame: false,
            mask_refused: None,
            role: Role::Plain,
            drifted: true,
            children_differ: false,
            pushable: false,
            push_refused: None,
            layer_name: String::new(),
            kit: None,
            combinable: false,
            in_set: false,
            holds_main: false,
            copies_mains: false,
            create_refused: None,
            combine_refused: None,
            property_reset: None,
            any_exports: true,
            any_frames: true,
            page_draft: false,
            one_page: false,
            other_pages: Vec::new(),
            can_align: true,
            all_charts: false,
            all_lists: false,
            chart_mark: (None, None),
            list_refused: None,
            data_sets: Vec::new(),
        }
    }

    /// No row's label reaches its accelerator at the drawn width (4pt margin). The
    /// label and accelerator are painted at fixed anchors, so an over-long label
    /// overlaps silently.
    ///
    /// flip: restoring the label *Reverse subpath direction* → fails at the clearance assertion.
    #[test]
    fn no_menu_label_runs_into_its_accelerator() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        // One pass so the fonts exist to measure with.
        let _ = ctx.run_ui(Default::default(), |_| {});
        let width = |s: &str, size: f32| -> f32 {
            ctx.fonts_mut(|f| {
                f.layout_no_wrap(
                    s.to_owned(),
                    egui::FontId::proportional(size),
                    egui::Color32::WHITE,
                )
            })
            .rect
            .width()
        };

        // `ui::menu_row`'s own anchors.
        let inner = crate::ui::menu_inner_w(MENU_W, crate::ui::MENU_PAD);
        let label_x = 8.0 + 15.0 + 9.0;
        let accel_x = inner - 8.0;
        const CLEAR: f32 = 4.0;

        for item in Item::ALL {
            let spec = item.spec();
            // The label a menu draws: an align row's is *Align ▸*'s short one.
            let label = match item {
                Item::Align(axis, edge) => align_row_label(*axis, *edge),
                _ => spec.label,
            };
            let label_end = label_x + width(label, 11.5);
            let accel_start = accel_x - spec.accel.map_or(0.0, |a| width(a, 10.5));
            assert!(
                label_end + CLEAR <= accel_start,
                "{:?}: \"{}\" ends at {label_end:.1} and \"{}\" starts at \
                 {accel_start:.1} — the two are painted at fixed anchors, so they \
                 overlap rather than reflowing",
                item,
                label,
                spec.accel.unwrap_or("")
            );
        }
    }

    /// The height a menu is placed by is the height it paints, over shapes that
    /// exercise both separators and row gaps.
    ///
    /// flip: giving `SEP_H` its own value differing from `menu_sep`'s → every shape
    /// with a separator fails; the one-group shape still passes.
    #[test]
    fn a_menus_computed_height_is_the_height_it_paints() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});

        for shape in [
            vec![1usize],
            vec![3],
            vec![1, 1],
            vec![5, 1, 4],
            vec![2, 3, 1, 6],
        ] {
            let painted = std::cell::Cell::new(0.0_f32);
            let _ = ctx.run_ui(Default::default(), |ui| {
                let out = crate::ui::menu_frame(crate::ui::MENU_PAD).show(ui, |ui| {
                    ui.set_width(crate::ui::menu_inner_w(MENU_W, crate::ui::MENU_PAD));
                    ui.spacing_mut().item_spacing.y = 1.0;
                    for (g, rows) in shape.iter().enumerate() {
                        if g > 0 {
                            crate::ui::menu_sep(ui);
                        }
                        for _ in 0..*rows {
                            crate::ui::menu_row(
                                ui,
                                crate::ui::MenuRow {
                                    label: "Row",
                                    glyph: icon::CIRCLE,
                                    accel: None,
                                    note: None,
                                    checked: None,
                                    enabled: true,
                                    danger: false,
                                    highlight: None,
                                    selected: false,
                                    mark: None,
                                },
                                ROW_H,
                            );
                        }
                    }
                });
                painted.set(out.response.rect.height());
            });

            let groups: Vec<Vec<Row>> = shape
                .iter()
                .map(|n| (0..*n).map(|_| Row::new(Item::Copy)).collect())
                .collect();
            let computed = height(&groups, ROW_H, 1.0, SEP_H, crate::ui::MENU_PAD);
            assert!(
                (computed - painted.get()).abs() < 0.01,
                "{shape:?}: menu_place would put this at {computed} tall and it paints \
                 {} — a menu opened near an edge flips and clamps against the wrong \
                 number and lands off the viewport",
                painted.get()
            );
        }
    }

    fn flat(groups: &[Vec<Row>]) -> Vec<Item> {
        groups.iter().flatten().map(|r| r.item).collect()
    }

    fn labels(groups: &[Vec<Row>]) -> Vec<&str> {
        groups.iter().flatten().map(|r| &*r.label).collect()
    }

    /// Every row a menu holds, its submenus' rows after their own row.
    fn deep(groups: &[Vec<Row>]) -> Vec<&Row> {
        groups
            .iter()
            .flatten()
            .flat_map(|r| std::iter::once(r).chain(deep(&r.sub)))
            .collect()
    }

    /// The labels of `item`'s submenu, a group to an inner `Vec`.
    fn sub_labels(groups: &[Vec<Row>], item: Item) -> Vec<Vec<&str>> {
        let row = deep(groups)
            .into_iter()
            .find(|r| r.item == item)
            .unwrap_or_else(|| panic!("{item:?} is offered"));
        row.sub
            .iter()
            .map(|g| g.iter().map(|r| &*r.label).collect())
            .collect()
    }

    /// Every row a menu can produce is in `Item::ALL`, and every entry there has a
    /// label, a glyph and a group. `ALL` is hand-written, so building every menu
    /// and demanding each row is in it is what makes the list answerable.
    #[test]
    fn every_registry_entry_has_a_label_a_glyph_and_a_group() {
        for item in Item::ALL {
            let spec = item.spec();
            assert!(!spec.label.is_empty(), "{item:?} has no label");
            assert!(!spec.glyph.is_empty(), "{item:?} has no glyph");
            // Reading `group` is the assertion; a wrong group is the ordering test's.
            let _ = spec.group;
        }
        let mut seen: Vec<Item> = Vec::new();
        for item in Item::ALL {
            assert!(!seen.contains(item), "{item:?} is in ALL twice");
            seen.push(*item);
        }

        let all = [id(1), id(2)];
        for target in [
            Target::Canvas,
            Target::PanelBackground,
            Target::Guide(GuideId(id(9))),
            Target::TextSession,
            Target::Points,
            Target::Page(id(7)),
            Target::Flow(mastik_core::prototype::FlowRef {
                page: id(7),
                flow: mastik_core::ItemId(id(8)),
            }),
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            Target::Layer {
                id: id(1),
                door: Door::Panel,
            },
        ] {
            for kinds in [
                vec![Kind::Shape],
                vec![Kind::Frame],
                vec![Kind::Group],
                vec![Kind::Boolean(BoolOp::Subtract)],
                vec![Kind::Path],
                vec![Kind::Text],
                vec![Kind::Shape, Kind::Shape],
            ] {
                let sel = &all[..kinds.len().min(2)];
                let mut cx = open(target, sel, &kinds);
                cx.other_pages = vec![(id(7), "Page 2".into())];
                // A *Move to page ▸* row names a page, which `ALL` cannot list.
                for row in deep(&build(&cx))
                    .into_iter()
                    .filter(|r| !matches!(r.item, Item::MoveTo(_) | Item::MakeListFrom(_)))
                {
                    assert!(
                        Item::ALL.contains(&row.item),
                        "{:?} is produced by {target:?} and missing from Item::ALL",
                        row.item
                    );
                }
            }
        }
    }

    /// A dimmed row always says why, asserted over every menu.
    #[test]
    fn a_dimmed_row_always_carries_its_reason() {
        let sel = [id(1)];
        for kinds in [
            vec![Kind::Shape],
            vec![Kind::Frame],
            vec![Kind::Group],
            vec![Kind::Boolean(BoolOp::Union)],
            vec![Kind::Text],
        ] {
            for state in [
                LayerState::default(),
                LayerState {
                    locked: true,
                    ..LayerState::default()
                },
            ] {
                let mut cx = open(
                    Target::Layer {
                        id: id(1),
                        door: Door::Panel,
                    },
                    &sel,
                    &kinds,
                );
                cx.state = state;
                for row in deep(&build(&cx)) {
                    assert_eq!(
                        row.enabled,
                        row.why.is_none(),
                        "{:?}: enabled and `why` must be exact opposites",
                        row.item
                    );
                }
            }
        }
    }

    /// A primitive's menu is 22 rows in three groups, the empty head collapsed, with
    /// the clipboard's rest, the code exports, the aligns and the order in
    /// *Copy/Paste as ▸*, *Export ▸*, *Align ▸* and *Arrange ▸*. Asserts the label
    /// sequence, since `build` buckets by `Spec::group` and only a wrong assignment
    /// in `spec()` can still break order.
    #[test]
    fn a_primitives_menu_is_twenty_two_rows_in_three_groups() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            &sel,
            &kinds,
        );
        cx.other_pages = vec![(id(7), "Page 2".into())];
        let groups = build(&cx);
        assert_eq!(flat(&groups).len(), 22, "{:?}", labels(&groups));
        assert_eq!(groups.len(), 3, "the head is empty and must collapse");

        assert_eq!(
            labels(&groups),
            [
                "Cut",
                "Copy",
                "Paste here",
                "Copy/Paste as",
                "Export",
                "Duplicate",
                "Delete",
                "Group selection",
                "Frame selection",
                "Slice selection",
                "Create component",
                "Use as mask",
                "Outline shape",
                "Outline stroke",
                "Pixel-fit",
                "Warp…",
                "Align",
                "Arrange",
                "Move to page",
                "Hide",
                "Lock",
                "Rename",
            ]
        );
        assert_eq!(
            sub_labels(&groups, Item::AlignMenu),
            [vec![
                "Left",
                "Horizontal centres",
                "Right",
                "Top",
                "Vertical centres",
                "Bottom",
            ]]
        );
        assert_eq!(
            sub_labels(&groups, Item::CopyPasteAs),
            [
                vec![
                    "Copy as SVG",
                    "Copy as CSS",
                    "Copy as PNG",
                    "Copy as PNG 2×"
                ],
                vec!["Paste to replace", "Copy properties", "Paste properties"],
            ]
        );
        assert_eq!(
            sub_labels(&groups, Item::ExportMenu),
            [vec!["HTML…", "React…", "Vue…"]]
        );
        assert_eq!(
            sub_labels(&groups, Item::Arrange),
            [vec![
                "Bring to front",
                "Bring forward",
                "Send backward",
                "Send to back"
            ]]
        );
        assert_eq!(sub_labels(&groups, Item::MoveToPage), [vec!["Page 2"]]);
    }

    /// *Align ▸* dims with its reason where the selection has nothing to align to
    /// (a lone layer on the page), and *Boolean ▸* holds the four operations over
    /// two layers.
    ///
    /// flip: `layer_menu` without *Align ▸*'s `can_align` dim → fails at "nothing to
    /// align to".
    #[test]
    fn align_dims_with_nothing_to_align_to_and_boolean_holds_the_four() {
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let (sel, kinds) = ([id(1)], [Kind::Shape]);
        let mut cx = open(target, &sel, &kinds);
        cx.can_align = false;
        let groups = build(&cx);
        let align = deep(&groups)
            .into_iter()
            .find(|r| r.item == Item::AlignMenu)
            .expect("Align is offered");
        assert_eq!(
            (align.enabled, align.why),
            (
                false,
                Some("Select two or more layers, or a layer inside a frame")
            ),
            "nothing to align to"
        );

        let (two, kinds) = ([id(1), id(2)], [Kind::Shape, Kind::Shape]);
        let groups = build(&open(target, &two, &kinds));
        assert_eq!(
            sub_labels(&groups, Item::BooleanMenu),
            [
                vec!["Union", "Subtract", "Intersect", "Exclude"],
                vec!["Divide"]
            ]
        );
        assert!(
            !flat(&groups).contains(&Item::Boolean(BoolOp::Union)),
            "the operations are in the submenu, not on the card"
        );
    }

    /// One rename row, as `Ctrl+R` is: *Rename* over one layer, *Batch rename…*
    /// over several. *Reset origin* joins the State group when the pivot has moved.
    #[test]
    fn one_rename_row_names_what_ctrl_r_opens() {
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let one = build(&open(target, &[id(1)], &[Kind::Shape]));
        let state = |groups: &[Vec<Row>]| -> Vec<String> {
            groups
                .last()
                .expect("a State group")
                .iter()
                .map(|r| r.label.to_string())
                .collect()
        };
        assert_eq!(state(&one), ["Hide", "Lock", "Rename"]);
        // With the assistant on, its row is the menu's last group, alone.
        let (sel, kinds) = ([id(1)], [Kind::Shape]);
        let mut on = open(target, &sel, &kinds);
        on.assistant_on = true;
        let with = build(&on);
        assert_eq!(state(&with), ["Ask the assistant"]);
        assert_eq!(state(&with[..with.len() - 1]), ["Hide", "Lock", "Rename"]);
        // On a top-level frame, the scope row follows it.
        on.scope_row = Some(ScopeRow::Offer);
        assert_eq!(
            state(&build(&on)),
            ["Ask the assistant", "Scope the assistant here"]
        );
        on.scope_row = Some(ScopeRow::Remove);
        assert_eq!(
            state(&build(&on)),
            ["Ask the assistant", "Remove the scope"]
        );
        let two = build(&open(target, &[id(1), id(2)], &[Kind::Shape, Kind::Shape]));
        assert_eq!(state(&two), ["Hide", "Lock", "Batch rename…"]);

        let (sel, kinds) = ([id(1)], [Kind::Shape]);
        let mut cx = open(target, &sel, &kinds);
        cx.state.pivot_moved = true;
        assert_eq!(
            state(&build(&cx)),
            ["Hide", "Lock", "Rename", "Reset origin"]
        );
    }

    /// Several charts selected offer *Flatten chart*, which flattens each;
    /// several frames that are not all charts do not.
    /// flip: `head_rows` dropping the several-charts arm → fails at "offered over two charts".
    #[test]
    fn flatten_chart_is_offered_over_several_charts() {
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let (two, kinds) = ([id(1), id(2)], [Kind::Frame, Kind::Frame]);
        let mut cx = open(target, &two, &kinds);
        assert!(
            !flat(&build(&cx)).contains(&Item::FlattenChart),
            "not over two plain frames"
        );
        cx.all_charts = true;
        assert!(
            flat(&build(&cx)).contains(&Item::FlattenChart),
            "offered over two charts"
        );
    }

    /// *Detach list* is offered over several lists, as *Flatten chart* is over
    /// several charts. flip: `head_rows` without its `all_lists` arm → fails at
    /// "offered over two lists".
    #[test]
    fn detach_list_is_offered_over_several_lists() {
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let (two, kinds) = ([id(1), id(2)], [Kind::Frame, Kind::Frame]);
        let mut cx = open(target, &two, &kinds);
        assert!(
            !flat(&build(&cx)).contains(&Item::DetachList),
            "not over two plain frames"
        );
        cx.all_lists = true;
        assert!(
            flat(&build(&cx)).contains(&Item::DetachList),
            "offered over two lists"
        );
    }

    /// *Slice selection* is live for any selection and dims on one of slices only.
    #[test]
    fn slice_selection_dims_on_slices_only() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let row = |all_slices: bool| {
            let mut cx = open(target, &sel, &kinds);
            cx.state.all_slices = all_slices;
            build(&cx)
                .into_iter()
                .flatten()
                .find(|r| r.item == Item::SliceSelection)
                .expect("the row is offered")
        };
        assert!(row(false).enabled);
        assert!(!row(true).enabled, "a slice on a slice cuts nothing new");
    }

    /// A verb promoted into a kind's head is moved, not duplicated (§3).
    ///
    /// flip: `head_rows` pushing *Flatten* and *Ungroup* without Structure dropping
    /// them → fails at the "appears twice" assertion.
    #[test]
    fn a_boolean_promotes_flatten_and_ungroup_without_repeating_them() {
        let sel = [id(1)];
        let kinds = [Kind::Boolean(BoolOp::Subtract)];
        let groups = build(&open(
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            &sel,
            &kinds,
        ));
        let rows = flat(&groups);
        for want in [Item::Flatten, Item::Ungroup] {
            assert_eq!(
                rows.iter().filter(|i| **i == want).count(),
                1,
                "{want:?} appears twice in {:?}",
                labels(&groups)
            );
        }
        let head = groups.first().expect("a boolean has a head");
        assert!(head.iter().any(|r| r.item == Item::Flatten));
        assert!(head.iter().any(|r| r.item == Item::Ungroup));

        // The four operations, in *Boolean ▸*, are checkable here, and exactly one
        // is ticked; *Divide* follows after a rule.
        assert_eq!(
            sub_labels(&groups, Item::BooleanMenu),
            [
                vec!["Union", "Subtract", "Intersect", "Exclude"],
                vec!["Divide"]
            ]
        );
        let ticked: Vec<&str> = deep(&groups)
            .into_iter()
            .filter(|r| r.checked == Some(true))
            .map(|r| &*r.label)
            .collect();
        assert_eq!(ticked, ["Subtract"]);
    }

    /// A plain boolean's menu: head 3 · Clipboard 7 · Structure 12 · State 3.
    #[test]
    fn a_booleans_menu_is_twenty_five_rows() {
        let sel = [id(1)];
        let kinds = [Kind::Boolean(BoolOp::Subtract)];
        let groups = build(&open(
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            &sel,
            &kinds,
        ));
        assert_eq!(flat(&groups).len(), 25, "{:?}", labels(&groups));
    }

    /// Row counts for a text layer on a rail and the component roles, with the
    /// arithmetic in each case's message. The bound text child on a rail is the long
    /// end, at 29.
    #[test]
    fn the_menus_the_two_ends_do_not_count() {
        let sel = [id(1)];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let count = |kind: Kind, f: &dyn Fn(&mut Context<'_>)| {
            let kinds = [kind];
            let mut cx = open(target, &sel, &kinds);
            f(&mut cx);
            let groups = build(&cx);
            (flat(&groups).len(), format!("{:?}", labels(&groups)))
        };
        let cases: [(&str, usize, (usize, String)); 7] = [
            (
                "text on a rail: the plain 25, plus *Flip to other side* and \
                 *Detach from path*",
                27,
                count(Kind::Text, &|cx| {
                    cx.state.text_sizing = Some(0);
                    cx.on_a_rail = true;
                }),
            ),
            (
                "a main frame: head 1 · Clipboard 7 · Structure 9 (*Group \
                 selection*, *Frame selection*, *Slice selection*, *Duplicate as \
                 component*, *Select all instances*, *Pixel-fit*, *Align*, \
                 *Arrange*, *Move to page*) · State 3",
                20,
                count(Kind::Frame, &|cx| cx.role = Role::Main),
            ),
            (
                "an instance frame: a main's, with *Go to main component*, *Reset \
                 all*, *Detach instance* and *Make a list from data…* for its two",
                22,
                count(Kind::Frame, &|cx| cx.role = Role::Instance),
            ),
            (
                "a linked shape in an instance: the primitive's 22, with *Go to \
                 main component* and *Reset <layer>* for *Create component*",
                23,
                count(Kind::Shape, &|cx| {
                    cx.role = Role::Member;
                    cx.layer_name = "Label".into();
                }),
            ),
            (
                "a bound text child: text's 25, with *Go to main component*, \
                 *Reset <property>* and *Reset <layer>* for *Create component*",
                27,
                count(Kind::Text, &|cx| {
                    cx.state.text_sizing = Some(0);
                    cx.role = Role::Member;
                    cx.layer_name = "Label".into();
                    cx.property_reset = Some("Label text".into());
                }),
            ),
            (
                "a bound text child on a rail: the railed 27, with the bound \
                 child's three rows for *Create component* — the long end",
                29,
                count(Kind::Text, &|cx| {
                    cx.state.text_sizing = Some(0);
                    cx.on_a_rail = true;
                    cx.role = Role::Member;
                    cx.layer_name = "Label".into();
                    cx.property_reset = Some("Label text".into());
                }),
            ),
            (
                "a linked boolean whose bound visibility differs: the boolean's \
                 25, with the bound child's three rows for *Create component*",
                27,
                count(Kind::Boolean(BoolOp::Union), &|cx| {
                    cx.role = Role::Member;
                    cx.layer_name = "Label".into();
                    cx.property_reset = Some("Label".into());
                }),
            ),
        ];
        let wrong: Vec<String> = cases
            .into_iter()
            .filter(|(_, want, (got, _))| got != want)
            .map(|(what, want, (got, labels))| format!("{what}: {got} not {want}, {labels}"))
            .collect();
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// Only *Create component* and *Duplicate as component* draw the filled
    /// hexagon as their glyph.
    ///
    /// flip: *Duplicate as component* back on `icon::HEXAGON` → fails at the
    /// assertion for that item.
    #[test]
    fn the_rows_that_make_a_main_draw_its_filled_hexagon() {
        for item in Item::ALL {
            assert_eq!(
                item.spec().glyph == icon::HEXAGON_FILL,
                matches!(item, Item::CreateComponent | Item::DuplicateAsComponent),
                "{item:?}"
            );
        }
    }

    /// A text layer's menu is 25 rows: head 5 · Clipboard 7 · Structure 10 · State 3.
    /// The fixture must carry a `text_sizing`, which a real text layer always has.
    #[test]
    fn a_text_layers_menu_is_twenty_five_rows() {
        let sel = [id(1)];
        let kinds = [Kind::Text];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            &sel,
            &kinds,
        );
        cx.state = LayerState {
            text_sizing: Some(0),
            ..LayerState::default()
        };
        let groups = build(&cx);
        assert_eq!(flat(&groups).len(), 25, "{:?}", labels(&groups));
    }

    /// One layer with an outline offers *Apply brush…*, the brush to be picked on
    /// the card; one drawn with a brush offers *Edit brush…* instead, and one with
    /// no outline neither. flip: the row's gate kept at two layers → fails at "a
    /// path alone".
    #[test]
    fn one_path_offers_apply_brush() {
        let sel = [id(1)];
        let kinds = [Kind::Path];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let has = |state: LayerState| {
            let mut cx = open(target, &sel, &kinds);
            cx.state = state;
            flat(&build(&cx)).contains(&Item::ApplyBrush)
        };
        let path = LayerState {
            runs_along: true,
            ..LayerState::default()
        };
        assert!(has(path), "a path alone");
        let brushed = LayerState {
            brushed: true,
            ..path
        };
        assert!(!has(brushed), "a brushed path edits its brush instead");
        assert!(!has(LayerState::default()), "nothing to run along");
    }

    /// The component rows sit in Structure directly after *Slice selection*, the
    /// last of the three rows that make a layer out of the selection, one role at a
    /// time in `context-menus.md` §4's order.
    ///
    /// flip: filing *Go to main component* under `Group::Navigate` → fails at "an
    /// instance"; dropping the `holds_main` guard → fails at "several mains:
    /// Combine and nothing else".
    #[test]
    fn the_component_rows_follow_slice_selection_in_structure() {
        let sel = [id(1)];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let cases: [(&str, Kind, Role, &[&str]); 5] = [
            ("a shape", Kind::Shape, Role::Plain, &["Create component"]),
            (
                "a main",
                Kind::Frame,
                Role::Main,
                &["Duplicate as component", "Select all instances"],
            ),
            (
                "a set",
                Kind::Frame,
                Role::Set,
                &["Add variant", "Select all instances"],
            ),
            // A nested copy bound to a property is an instance root, so the
            // instance arm carries the property's row too.
            (
                "an instance",
                Kind::Frame,
                Role::Instance,
                &[
                    "Go to main component",
                    "Reset Label text",
                    "Reset all",
                    "Detach instance",
                ],
            ),
            (
                "a child in an instance",
                Kind::Text,
                Role::Member,
                &["Go to main component", "Reset Label text", "Reset Label"],
            ),
        ];
        let after_frame = |cx: &Context<'_>| -> Vec<String> {
            let groups = build(cx);
            let structure: Vec<&Row> = groups
                .iter()
                .flatten()
                .filter(|r| r.item.spec().group == Group::Structure)
                .collect();
            let at = structure
                .iter()
                .position(|r| r.item == Item::SliceSelection)
                .unwrap_or_else(|| panic!("no Slice selection in {:?}", labels(&groups)));
            structure[at + 1..]
                .iter()
                .map(|r| r.label.to_string())
                .collect()
        };
        for (what, kind, role, want) in cases {
            let kinds = [kind];
            let mut cx = open(target, &sel, &kinds);
            cx.role = role;
            cx.layer_name = "Label".into();
            cx.property_reset = Some("Label text".into());
            let got = after_frame(&cx);
            assert_eq!(&got[..want.len().min(got.len())], want, "{what}: {got:?}");
        }
        // Several mains are `Role::Plain` (`component_role`); `holds_main` withholds
        // *Create component* and `combinable` offers *Combine as variants*.
        let two = [id(1), id(2)];
        let kinds = [Kind::Frame, Kind::Frame];
        let mut cx = open(target, &two, &kinds);
        cx.holds_main = true;
        cx.combinable = true;
        let got = after_frame(&cx);
        assert_eq!(
            got.first().map(String::as_str),
            Some("Combine as variants"),
            "several mains: {got:?}"
        );
        let others = [
            "Create component",
            "Duplicate as component",
            "Select all instances",
            "Add variant",
        ];
        assert!(
            !got.iter().any(|l| others.contains(&l.as_str())),
            "several mains: Combine and nothing else of the block, {got:?}"
        );
    }

    /// A locked layer's menu is whole: every editing row dimmed, the way-back rows
    /// live (§5.9).
    #[test]
    fn a_locked_layer_dims_the_editing_rows_and_keeps_the_way_back() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Panel,
            },
            &sel,
            &kinds,
        );
        cx.state = LayerState {
            locked: true,
            all_locked: true,
            ..LayerState::default()
        };
        let groups = build(&cx);
        assert_eq!(flat(&groups).len(), 22, "{:?}", labels(&groups));

        let row = |item: Item| {
            deep(&groups)
                .into_iter()
                .find(|r| r.item == item)
                .unwrap_or_else(|| panic!("{item:?} is missing from a locked layer's menu"))
        };
        // §5.9's live list plus *Copy properties*, and the submenu that holds it:
        // reading a locked layer is not editing it. Its partner writes, so it dims
        // with the lock's sentence.
        for live in [
            Item::Copy,
            Item::CopyPasteAs,
            Item::ExportMenu,
            Item::CopyProperties,
            Item::Rename,
            Item::ToggleHidden,
            Item::ToggleLocked,
        ] {
            assert!(
                row(live).enabled,
                "{live:?} must stay live on a locked layer"
            );
        }
        assert_eq!(row(Item::ToggleLocked).label, "Unlock");
        for dim in [
            Item::Cut,
            Item::Delete,
            Item::PasteProperties,
            Item::AlignMenu,
            Item::Arrange,
        ] {
            assert!(
                !row(dim).enabled,
                "{dim:?} must be dimmed on a locked layer"
            );
            assert_eq!(row(dim).why, Some("This layer is locked"));
        }
    }

    /// The canvas menu carries no selection rows, even with layers selected (C3).
    #[test]
    fn the_canvas_menu_ignores_the_selection() {
        let sel = [id(1), id(2)];
        let kinds = [Kind::Shape, Kind::Shape];
        let groups = build(&open(Target::Canvas, &sel, &kinds));
        let rows = flat(&groups);
        assert!(
            !rows.iter().any(|i| matches!(
                i,
                Item::Delete | Item::Group | Item::ToggleHidden | Item::Flip(_)
            )),
            "the canvas menu has selection rows on it: {:?}",
            labels(&groups)
        );
        // *Lock guides* must be reversible from the canvas (C7); the full set is
        // pinned by `the_canvas_menu_carries_every_view_row_live_in_focus_mode_too`.
        assert!(rows.contains(&Item::ViewSwitch(ViewSwitch::GuideLock)));
    }

    /// The canvas menu's View rows are the View menu's canvas and mode switches
    /// less the chrome-wide modes §6.1 keeps out, all live in focus mode too. The
    /// expected set is derived from `ViewSwitch::VIEW_CANVAS` and `VIEW_MODES`, so a
    /// new switch either appears here or fails here.
    ///
    /// flip: dropping `LayoutGrid` from `view_rows` → fails at the set assertion;
    /// dimming *Show rulers* on `cx.focus` → fails at "and every one live".
    #[test]
    fn the_canvas_menu_carries_every_view_row_live_in_focus_mode_too() {
        let view_rows_of = |cx: &Context<'_>| -> Vec<(ViewSwitch, bool, Option<&'static str>)> {
            build(cx)
                .iter()
                .flatten()
                .filter_map(|r| match r.item {
                    Item::ViewSwitch(sw) => Some((sw, r.enabled, r.why)),
                    _ => None,
                })
                .collect()
        };
        // The ask button and the dimension badge sit on the selection, not in the
        // artwork: a menu over the canvas does not offer to hide them.
        let expected: Vec<ViewSwitch> = ViewSwitch::VIEW_CANVAS
            .into_iter()
            .chain(ViewSwitch::VIEW_MODES)
            .filter(|sw| {
                !matches!(
                    sw,
                    ViewSwitch::Focus
                        | ViewSwitch::Private
                        | ViewSwitch::AskAssistant
                        | ViewSwitch::AssistantScope
                        | ViewSwitch::SizeBadge
                        | ViewSwitch::Annotations
                )
            })
            .collect();

        let cx = open(Target::Canvas, &[], &[]);
        let got = view_rows_of(&cx);
        assert_eq!(
            got.iter().map(|(sw, _, _)| *sw).collect::<Vec<_>>(),
            expected,
            "the canvas menu's View rows are not the View menu's, less the chrome switches"
        );
        assert!(
            got.iter().all(|(_, enabled, _)| *enabled),
            "every View row is live when focus mode is off"
        );

        let mut cx = open(Target::Canvas, &[], &[]);
        cx.focus = true;
        let got = view_rows_of(&cx);
        assert_eq!(
            got.iter().map(|(sw, _, _)| *sw).collect::<Vec<_>>(),
            expected,
            "focus mode keeps every row — §6 says kind decides presence"
        );
        assert!(
            got.iter().all(|(_, enabled, _)| *enabled),
            "and every one live: focus mode hides panels, not the rulers, guides \
             or grids these rows switch"
        );
    }

    /// Each View row ticks from its own field.
    ///
    /// flip: `ViewState::get` answering `LayoutGrid` with `self.grid` → fails
    /// naming *Show layout grid*.
    #[test]
    fn every_view_row_ticks_from_its_own_field() {
        // `grid` off and `layout_grid` on is the pair a copy-paste would collapse.
        let st = ViewState {
            rulers: true,
            guides: false,
            guide_lock: true,
            grid: false,
            layout_grid: true,
            outline: false,
            pixel_preview: true,
            pause_animations: false,
        };
        let mut cx = open(Target::Canvas, &[], &[]);
        cx.view = st;
        for (sw, want) in [
            (ViewSwitch::Rulers, true),
            (ViewSwitch::Guides, false),
            (ViewSwitch::GuideLock, true),
            (ViewSwitch::Grid, false),
            (ViewSwitch::LayoutGrid, true),
            (ViewSwitch::Outline, false),
            (ViewSwitch::PixelPreview, true),
            (ViewSwitch::PauseAnimations, false),
        ] {
            let row = build(&cx)
                .iter()
                .flatten()
                .find(|r| r.item == Item::ViewSwitch(sw))
                .map(|r| r.checked)
                .unwrap_or_else(|| panic!("{} has no row in the canvas menu", sw.label()));
            assert_eq!(
                row,
                Some(want),
                "{} ticked from the wrong field",
                sw.label()
            );
        }
    }

    /// A text session's four rows act on the editor, and its *Paste* reads the
    /// system clipboard's text, not the layer clipboard (§6.4).
    ///
    /// flip: the *Paste* predicate becoming `!cx.can_paste` → fails at "there is no
    /// *text* to paste".
    #[test]
    fn a_text_sessions_paste_reads_the_system_clipboard_and_not_the_layer_one() {
        let sel: [NodeId; 0] = [];
        let kinds: [Kind; 0] = [];
        let mut cx = open(Target::TextSession, &sel, &kinds);
        // A pasteable payload in the app and no text on the system clipboard.
        cx.can_paste = true;

        let groups = build(&cx);
        assert_eq!(
            labels(&groups),
            ["Cut", "Copy", "Paste", "Select all"],
            "§6.4's four rows, in §6.4's order, in one group"
        );
        assert_eq!(groups.len(), 1, "all four are Clipboard rows");
        let rows = &groups[0];
        assert!(!rows[2].enabled, "there is no *text* to paste");
        assert!(!rows[0].enabled, "Cut with a bare caret");
        assert!(!rows[1].enabled, "Copy with a bare caret");
        assert!(!rows[3].enabled, "Select all in an empty buffer");

        cx.system_text = true;
        cx.text_selection = true;
        cx.text_empty = false;
        let groups = build(&cx);
        let rows = &groups[0];
        assert!(rows.iter().all(|r| r.enabled), "{:?}", labels(&groups));
    }

    /// Several mains are offered *Combine as variants* and not *Create component*,
    /// which would nest them in a main.
    ///
    /// flip: dropping the `holds_main` guard → offers both.
    #[test]
    fn several_mains_combine_and_are_not_made_a_component() {
        let sel = [id(1), id(2)];
        let kinds = [Kind::Frame, Kind::Frame];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let mut cx = open(target, &sel, &kinds);
        let plain = flat(&build(&cx));
        assert!(plain.contains(&Item::CreateComponent), "two plain frames");
        cx.combinable = true;
        cx.holds_main = true;
        let mains = flat(&build(&cx));
        assert!(mains.contains(&Item::CombineAsVariants));
        assert!(!mains.contains(&Item::CreateComponent));
    }

    /// A plain layer holding mains is offered *Duplicate as component*, the copy
    /// that keeps them mains; one holding none is not.
    ///
    /// flip: dropping the `copies_mains` row → fails at "a component sheet".
    #[test]
    fn a_layer_holding_mains_is_offered_duplicate_as_component() {
        let sel = [id(1)];
        let kinds = [Kind::Frame];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let mut cx = open(target, &sel, &kinds);
        assert!(
            !flat(&build(&cx)).contains(&Item::DuplicateAsComponent),
            "a plain frame"
        );
        cx.copies_mains = true;
        assert!(
            flat(&build(&cx)).contains(&Item::DuplicateAsComponent),
            "a component sheet"
        );
    }

    /// A refusal the commit would make dims the row with its reason: *Create
    /// component* and *Combine as variants* over mains of two kinds. That the
    /// fields are the commit's answers is `app::component_verb_tests`'.
    ///
    /// flip: deleting the `create_refused` dim → fails at "dim inside a main"; the
    /// `combine_refused` dim → fails at "dim over two kinds".
    #[test]
    fn a_component_row_the_commit_would_refuse_is_dim_with_the_reason() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let mut cx = open(target, &sel, &kinds);
        let row = |cx: &Context, item: Item| {
            build(cx)
                .into_iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };
        assert_eq!(
            row(&cx, Item::CreateComponent),
            Some((true, None)),
            "the fixture: offered and live"
        );
        let inside = create_refusal(mastik_core::component::NotMain::Inside);
        cx.create_refused = Some(inside);
        assert_eq!(
            row(&cx, Item::CreateComponent),
            Some((false, Some(inside))),
            "dim inside a main"
        );

        cx.combinable = true;
        cx.holds_main = true;
        assert_eq!(row(&cx, Item::CombineAsVariants), Some((true, None)));
        cx.combine_refused = Some(COMBINE_MIXED);
        assert_eq!(
            row(&cx, Item::CombineAsVariants),
            Some((false, Some(COMBINE_MIXED))),
            "dim over two kinds"
        );
    }

    /// *Reset origin* is omitted at the default state and present once moved
    /// (§3's exception); both halves, since "always absent" passes the first.
    #[test]
    fn reset_origin_appears_only_once_the_origin_has_been_moved() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let plain = build(&open(target, &sel, &kinds));
        assert!(!flat(&plain).contains(&Item::ResetOrigin));

        let mut moved = open(target, &sel, &kinds);
        moved.state = LayerState {
            pivot_moved: true,
            ..LayerState::default()
        };
        let groups = build(&moved);
        assert!(
            flat(&groups).contains(&Item::ResetOrigin),
            "{:?}",
            labels(&groups)
        );
    }

    /// *Reset all* on an instance and *Reset* named for a linked child are each
    /// omitted when nothing differs from the main.
    #[test]
    fn the_reset_rows_name_their_layer_and_go_at_zero() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let row = |cx: &Context<'_>, item: Item| {
            build(cx)
                .into_iter()
                .flatten()
                .find(|r| r.item == item)
                .unwrap_or_else(|| panic!("no {item:?} row"))
        };
        let mut cx = open(target, &sel, &kinds);
        cx.role = Role::Instance;
        assert!(row(&cx, Item::ResetInstance).enabled);
        cx.drifted = false;
        assert!(!flat(&build(&cx)).contains(&Item::ResetInstance));
        assert!(
            flat(&build(&cx)).contains(&Item::DetachInstance),
            "only the reset goes"
        );

        cx.role = Role::Member;
        cx.drifted = true;
        cx.layer_name = "Label".into();
        assert_eq!(row(&cx, Item::ResetChild).label, "Reset Label");
        assert!(!flat(&build(&cx)).contains(&Item::ResetInstance));
        cx.drifted = false;
        assert!(!flat(&build(&cx)).contains(&Item::ResetChild));
    }

    /// *Push all to main* sits right after *Reset all* on an instance with
    /// something to push, is left out with nothing, and dims with the reason when
    /// its main refuses a push. Flip: building the row without
    /// `cx.pushable`'s gate fails at "left out".
    #[test]
    fn push_all_sits_after_reset_all_and_dims_on_a_refused_main() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let mut cx = open(target, &sel, &kinds);
        cx.role = Role::Instance;
        cx.pushable = true;
        let items = flat(&build(&cx));
        let reset = items.iter().position(|i| *i == Item::ResetInstance);
        let push = items.iter().position(|i| *i == Item::PushToMain);
        assert_eq!(push, reset.map(|r| r + 1), "{items:?}");
        let row = |cx: &Context<'_>| {
            build(cx)
                .into_iter()
                .flatten()
                .find(|r| r.item == Item::PushToMain)
        };
        assert!(row(&cx).unwrap().enabled);
        cx.push_refused = Some(PUSH_LOCKED);
        let dim = row(&cx).unwrap();
        assert!(!dim.enabled);
        assert_eq!(dim.why, Some(PUSH_LOCKED));
        cx.pushable = false;
        assert!(row(&cx).is_none(), "left out with nothing to push");
    }

    /// A kit instance's menu gains its kit rows (*Go to main in Atlas*, *Accept kit
    /// updates* when one waits, *Make local…* last) and a local instance's does not.
    #[test]
    fn a_kit_instance_gains_its_kit_rows_and_a_local_one_does_not() {
        let sel = [id(1)];
        let kinds = [Kind::Frame];
        let target = Target::Layer {
            id: id(1),
            door: Door::Canvas,
        };
        let mut cx = open(target, &sel, &kinds);
        cx.role = Role::Instance;
        let local = flat(&build(&cx));
        assert!(!local.contains(&Item::AcceptKitUpdates) && !local.contains(&Item::MakeLocal));

        cx.kit = Some(("Atlas".into(), true));
        let rows: Vec<Row> = build(&cx).into_iter().flatten().collect();
        let go = rows.iter().find(|r| r.item == Item::GoToMain).unwrap();
        assert_eq!(go.label, "Go to main in Atlas");
        let order: Vec<Item> = rows.iter().map(|r| r.item).collect();
        let at = |i: Item| order.iter().position(|o| *o == i).unwrap();
        assert_eq!(at(Item::AcceptKitUpdates), at(Item::GoToMain) + 1);
        assert!(at(Item::MakeLocal) > at(Item::DetachInstance));

        cx.kit = Some(("Atlas".into(), false));
        assert!(
            !flat(&build(&cx)).contains(&Item::AcceptKitUpdates),
            "only when one waits"
        );
    }

    /// `height` is rows, separators, gaps, padding and border, term by term; the
    /// companion to `a_menus_computed_height_is_the_height_it_paints`, which checks
    /// the total against the drawing.
    #[test]
    fn a_menus_height_is_its_rows_its_separators_and_its_gaps() {
        let border = crate::ui::MENU_BORDER * 2.0;
        let groups = vec![vec![Row::new(Item::Copy)], vec![Row::new(Item::Delete)]];
        // 5 + 5 padding, two 26pt rows, one 9pt separator, two 1pt gaps.
        assert_eq!(
            height(&groups, 26.0, 1.0, 9.0, 5.0),
            border + 10.0 + 52.0 + 9.0 + 2.0
        );
        // One group: no separator, and one fewer gap than there are rows.
        let one = vec![vec![Row::new(Item::Copy), Row::new(Item::Cut)]];
        assert_eq!(
            height(&one, 26.0, 1.0, 9.0, 5.0),
            border + 10.0 + 52.0 + 1.0
        );
    }

    /// The picture head is two rows and a lock dims both (§5.7): *Original size*
    /// resizes the node and a crop is a resize too. The guard is
    /// `app::image_edit_lock_tests::a_locked_picture_refuses_every_door`; the mode
    /// must refuse first and this row follow.
    ///
    /// flip: dropping `dim_if(locked, why)` from either row fails that row's assertion only.
    #[test]
    fn a_lock_dims_both_of_the_picture_rows() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            &sel,
            &kinds,
        );
        cx.state = LayerState {
            locked: true,
            has_picture: true,
            ..LayerState::default()
        };
        let groups = build(&cx);
        let row = |item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .unwrap_or_else(|| panic!("{item:?} is missing: {:?}", labels(&groups)))
        };
        let head: Vec<Item> = groups
            .iter()
            .flatten()
            .map(|r| r.item)
            .filter(|i| matches!(i, Item::EditImage | Item::OriginalSize))
            .collect();
        assert_eq!(
            head,
            vec![Item::EditImage, Item::OriginalSize],
            "the picture head is two rows: {:?}",
            labels(&groups)
        );

        assert!(
            !row(Item::EditImage).enabled,
            "a crop is a resize, and the lock reaches it — the mode refuses first \
             and this row follows: {:?}",
            labels(&groups)
        );
        assert_eq!(row(Item::EditImage).why, Some("This layer is locked"));

        assert!(
            !row(Item::OriginalSize).enabled,
            "resizing the node is a write and the lock reaches it: {:?}",
            labels(&groups)
        );
        assert_eq!(row(Item::OriginalSize).why, Some("This layer is locked"));
    }

    /// A layer inside a locked group dims the same rows with the group's reason,
    /// and *Unlock* does not appear: the label reads `all_locked`, the selection's
    /// own flags, which are clear.
    ///
    /// flip: `locked_within` reading `locked` alone → every row live; `why`
    /// unconditional → wrong sentence; `ToggleLocked`'s label on `locked_within()`
    /// → *Unlock* appears. Each fails one assertion only.
    #[test]
    fn a_layer_inside_a_locked_group_dims_with_the_groups_reason() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Panel,
            },
            &sel,
            &kinds,
        );
        cx.state = LayerState {
            locked_by_ancestor: true,
            has_picture: true,
            ..LayerState::default()
        };
        assert!(
            !cx.state.locked && cx.state.locked_within(),
            "the fixture is the ancestor case: own flag clear, effectively locked"
        );
        let groups = build(&cx);
        let row = |item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .unwrap_or_else(|| panic!("{item:?} is missing: {:?}", labels(&groups)))
        };

        for item in [Item::EditImage, Item::OriginalSize, Item::Delete] {
            assert!(
                !row(item).enabled,
                "{item:?} must dim inside a locked group: {:?}",
                labels(&groups)
            );
            assert_eq!(
                row(item).why,
                Some("A group containing this layer is locked"),
                "{item:?} must name the group rather than this layer, which is not \
                 itself locked"
            );
        }

        assert_eq!(
            row(Item::ToggleLocked).label,
            "Lock",
            "the toggle reads the selection's own flags: offering *Unlock* here \
             would write a flag that is already clear and appear to do nothing"
        );
    }

    /// *Edit image* is the picture's head verb: present only with a picture and
    /// first of the picture rows.
    ///
    /// flip: pushing the row after *Original size* → fails the order assertion
    /// alone; gating it on something but `has_picture` → fails the absence one.
    #[test]
    fn edit_image_heads_the_picture_rows_and_appears_only_with_a_picture() {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let menu = |has_picture: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &sel,
                &kinds,
            );
            cx.state = LayerState {
                has_picture,
                ..LayerState::default()
            };
            build(&cx)
        };

        let with = menu(true);
        let items: Vec<Item> = with.iter().flatten().map(|r| r.item).collect();
        let at = |item: Item| {
            items
                .iter()
                .position(|i| *i == item)
                .unwrap_or_else(|| panic!("{item:?} is missing: {:?}", labels(&with)))
        };
        assert!(
            at(Item::EditImage) < at(Item::OriginalSize),
            "the head verb must come before Original size: {:?}",
            labels(&with)
        );

        let without = menu(false);
        assert!(
            !without.iter().flatten().any(|r| r.item == Item::EditImage),
            "a layer with no picture must not offer to edit one: {:?}",
            labels(&without)
        );
    }

    /// A locked layer's menu: mostly dimmed, which suits the keyboard walk.
    fn locked_menu() -> Vec<Vec<Row>> {
        let sel = [id(1)];
        let kinds = [Kind::Shape];
        let mut cx = open(
            Target::Layer {
                id: id(1),
                door: Door::Panel,
            },
            &sel,
            &kinds,
        );
        cx.state = LayerState {
            locked: true,
            ..LayerState::default()
        };
        build(&cx)
    }

    /// `↓` visits only the rows a press could run (§8).
    ///
    /// flip: dropping the `.filter(|r| r.enabled)` in `navigate` → the first `↓`
    /// lands on the dimmed *Cut*.
    #[test]
    fn the_keyboard_walk_visits_only_the_rows_a_press_could_run() {
        let groups = locked_menu();
        let live: Vec<Item> = groups
            .iter()
            .flatten()
            .filter(|r| r.enabled)
            .map(|r| r.item)
            .collect();
        let all = flat(&groups).len();
        assert_eq!(all, 22, "{:?}", labels(&groups));
        assert!(
            live.len() > 1 && live.len() < all,
            "the fixture needs live rows *and* dimmed ones, and has {} of {all}",
            live.len()
        );
        assert!(
            !groups
                .iter()
                .flatten()
                .take_while(|r| !r.enabled)
                .collect::<Vec<_>>()
                .is_empty(),
            "and a dimmed row *before* the first live one, or `Next` from nothing \
             cannot tell the two walks apart"
        );

        let mut at = None;
        let mut walked = Vec::new();
        for _ in 0..live.len() + 1 {
            at = navigate(&groups, at, Step::Next);
            walked.push(at.expect("a menu with live rows always has a next"));
        }
        assert_eq!(walked[..live.len()], live[..]);
        assert_eq!(
            walked[live.len()],
            live[0],
            "the walk has to wrap, or the last row is a dead end"
        );

        let mut back = Vec::new();
        let mut at = None;
        for _ in 0..live.len() {
            at = navigate(&groups, at, Step::Prev);
            back.push(at.expect("a menu with live rows always has a previous"));
        }
        let mut reversed = live.clone();
        reversed.reverse();
        assert_eq!(back, reversed);
    }

    /// `↑` on a fresh menu is the last live row, and `Home`/`End` are the ends of
    /// the live run (§8); a naive `unwrap_or(0)` gets only the `↑` arm wrong.
    #[test]
    fn up_from_nothing_is_the_last_row_and_the_ends_are_live_ones() {
        let groups = locked_menu();
        let live: Vec<Item> = groups
            .iter()
            .flatten()
            .filter(|r| r.enabled)
            .map(|r| r.item)
            .collect();
        let last = *live.last().expect("the fixture has live rows");

        assert_eq!(navigate(&groups, None, Step::Prev), Some(last));
        assert_eq!(navigate(&groups, None, Step::Next), Some(live[0]));
        assert_eq!(navigate(&groups, None, Step::First), Some(live[0]));
        assert_eq!(navigate(&groups, None, Step::Last), Some(last));
        assert_eq!(navigate(&groups, Some(last), Step::First), Some(live[0]));
        assert_eq!(navigate(&groups, Some(live[0]), Step::Last), Some(last));
        let bottom = flat(&groups).last().copied().expect("16 rows");
        if bottom != last {
            assert_ne!(
                navigate(&groups, None, Step::Last),
                Some(bottom),
                "`End` must be the last *live* row"
            );
        }

        let stale = flat(&groups)
            .into_iter()
            .find(|i| !live.contains(i))
            .expect("the fixture has a dimmed row");
        assert_eq!(navigate(&groups, Some(stale), Step::Next), Some(live[0]));
        assert_eq!(navigate(&groups, Some(stale), Step::Prev), Some(last));

        let dead = vec![vec![Row::new(Item::Cut).dim_if(true, "no")]];
        for step in [Step::Next, Step::Prev, Step::First, Step::Last] {
            assert_eq!(navigate(&dead, None, step), None, "{step:?}");
        }
    }

    /// The even-odd row is offered on a path and nothing else: a shape's rules
    /// agree, a boolean derives its rule, and a multi-selection has no one answer
    /// to tick.
    #[test]
    fn even_odd_is_offered_on_a_path_alone() {
        let two = [id(1), id(2)];
        let menu = |kinds: &[Kind], even_odd: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..kinds.len().min(2)],
                kinds,
            );
            cx.state = LayerState {
                even_odd,
                ..LayerState::default()
            };
            build(&cx)
        };
        let row = |groups: &'_ [Vec<Row>]| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == Item::EvenOdd)
                .map(|r| r.checked)
        };

        assert_eq!(
            row(&menu(&[Kind::Path], false)),
            Some(Some(false)),
            "on a path"
        );
        assert_eq!(
            row(&menu(&[Kind::Path], true)),
            Some(Some(true)),
            "and it reports the rule the path has"
        );
        assert_eq!(row(&menu(&[Kind::Shape], false)), None, "not on a shape");
        assert_eq!(
            row(&menu(&[Kind::Boolean(mastik_core::BoolOp::Exclude)], true)),
            None,
            "and never on a boolean, whose rule is its operation's"
        );
        assert_eq!(
            row(&menu(&[Kind::Path, Kind::Path], false)),
            None,
            "nor on two, which have no one answer to tick"
        );
    }

    /// *Join paths* appears on exactly two path layers, dim with the reason where
    /// `join_layers_subject` refused, in its words; *Outline stroke* on one stroked shape.
    /// flip: the *Join paths* condition reading `kinds.len() == 2` → fails at "a path
    /// and a shape".
    #[test]
    fn join_paths_and_outline_stroke_appear_on_their_subjects() {
        let two = [id(1), id(2)];
        let menu = |kinds: &[Kind], f: &dyn Fn(&mut Context<'_>)| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..kinds.len()],
                kinds,
            );
            f(&mut cx);
            build(&cx)
        };
        let row = |groups: &[Vec<Row>], item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };
        let m = menu(&[Kind::Path, Kind::Path], &|_| {});
        assert_eq!(row(&m, Item::JoinPaths), Some((true, None)));
        let m = menu(&[Kind::Path, Kind::Path], &|cx| {
            cx.join_paths_refused = Some("Both paths need an open end")
        });
        assert_eq!(
            row(&m, Item::JoinPaths),
            Some((false, Some("Both paths need an open end")))
        );
        let m = menu(&[Kind::Path, Kind::Shape], &|_| {});
        assert_eq!(row(&m, Item::JoinPaths), None, "a path and a shape");

        let m = menu(&[Kind::Shape], &|cx| cx.state.stroke_outlineable = true);
        assert_eq!(row(&m, Item::OutlineStroke), Some((true, None)));
        let m = menu(&[Kind::Shape], &|_| {});
        assert_eq!(
            row(&m, Item::OutlineStroke),
            Some((false, Some("This layer has no stroke")))
        );
        assert_eq!(
            row(&menu(&[Kind::Text], &|_| {}), Item::OutlineStroke),
            None
        );
    }

    /// *Outline shape* appears on one shape or path, is dim where there is nothing
    /// to bake, and is never offered beside *Flatten*.
    ///
    /// flip: dropping `one` from the row's condition → fails at the pair case,
    /// where *Outline shape* appears next to *Flatten*.
    #[test]
    fn outline_shape_appears_on_one_shape_and_never_beside_flatten() {
        let two = [id(1), id(2)];
        let one_of = |kinds: &[Kind], state: LayerState| {
            let sel = &two[..kinds.len().min(2)];
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                sel,
                kinds,
            );
            cx.state = state;
            build(&cx)
        };
        let has = |groups: &[Vec<Row>], item: Item| groups.iter().flatten().any(|r| r.item == item);
        let row = |groups: &'_ [Vec<Row>], item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };
        let outlineable = LayerState {
            outlineable: true,
            ..LayerState::default()
        };

        let m = one_of(&[Kind::Shape], outlineable);
        assert_eq!(row(&m, Item::OutlineShape), Some((true, None)));
        assert!(!has(&m, Item::Flatten), "and Flatten is not beside it");

        let m = one_of(&[Kind::Path], outlineable);
        assert_eq!(row(&m, Item::OutlineShape), Some((true, None)));

        // Present and dim: the kind can be outlined, this instance has nothing to gain.
        let m = one_of(&[Kind::Path], LayerState::default());
        assert_eq!(
            row(&m, Item::OutlineShape),
            Some((false, Some("This path is already an outline")))
        );

        let m = one_of(
            &[Kind::Path],
            LayerState {
                locked: true,
                ..LayerState::default()
            },
        );
        assert_eq!(
            row(&m, Item::OutlineShape),
            Some((false, Some("This layer is locked")))
        );

        for (kinds, why) in [
            (vec![Kind::Boolean(BoolOp::Union)], "a boolean is Flatten's"),
            (vec![Kind::Group], "a group has no outline of its own"),
            (vec![Kind::Frame], "a frame is a page"),
            (vec![Kind::Text], "text needs its glyphs converted"),
            (
                vec![Kind::Shape, Kind::Shape],
                "a set is Flatten's, however outlineable each member is",
            ),
        ] {
            let m = one_of(&kinds, outlineable);
            assert!(!has(&m, Item::OutlineShape), "{why}: {:?}", labels(&m));
        }
        assert!(
            has(
                &one_of(&[Kind::Shape, Kind::Shape], outlineable),
                Item::Flatten
            ),
            "the fixture: Flatten is what a pair gets, so the exclusion is about \
             something rather than about an empty menu"
        );
    }

    /// The three sizing rows tick exactly one, and only over a single text layer
    /// (§5.6): the tick is a fact about one node.
    ///
    /// flip: ticking from a constant `TextSizing::Auto` → fails at the second
    /// assertion; pushing on `all_are(Kind::Text)` without the `Option` → the pair
    /// grows three rows.
    #[test]
    fn the_three_sizing_rows_tick_one_and_only_over_a_single_text_layer() {
        let two = [id(1), id(2)];
        let menu = |n: usize, cell: Option<u8>| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..n],
                &[Kind::Text, Kind::Text][..n],
            );
            cx.state = LayerState {
                text_sizing: cell,
                ..LayerState::default()
            };
            build(&cx)
        };

        for cell in 0..3u8 {
            let m = menu(1, Some(cell));
            let ticked: Vec<&str> = m
                .iter()
                .flatten()
                .filter(|r| r.checked == Some(true))
                .map(|r| &*r.label)
                .collect();
            assert_eq!(
                ticked,
                [["Auto width", "Auto height", "Fixed size"][usize::from(cell)]],
                "cell {cell} must tick itself and nothing else"
            );
            assert_eq!(
                m.iter()
                    .flatten()
                    .filter(|r| matches!(r.item, Item::TextSizing(_)))
                    .count(),
                3
            );
        }

        // `Some`, not `None`: `layer_menu_state` reads the field off the hit node
        // alone, so a real two-layer selection never has `None`.
        assert!(
            !menu(2, Some(0))
                .iter()
                .flatten()
                .any(|r| matches!(r.item, Item::TextSizing(_))),
            "two text layers have no single state for the tick to report, \
             whatever the hit layer's own state is"
        );
    }

    /// *Convert to path* is text's own row in *Outline shape*'s slot: on text only,
    /// dim on empty content with a reason, and in Structure rather than under *Edit
    /// text*.
    ///
    /// flip: pushing it in `head_rows` beside *Edit text* → fails the Structure
    /// assertion only; dropping the `can_outline_text` dim → fails the dim one only.
    #[test]
    fn convert_to_path_is_texts_row_and_never_beside_outline_shape() {
        let two = [id(1), id(2)];
        let menu = |kinds: &[Kind], outlineable: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..kinds.len().min(2)],
                kinds,
            );
            cx.text_outlineable = outlineable;
            cx.state = LayerState {
                outlineable: true,
                ..LayerState::default()
            };
            build(&cx)
        };
        let row = |groups: &'_ [Vec<Row>], item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };

        let text = menu(&[Kind::Text], true);
        assert_eq!(row(&text, Item::OutlineText), (Some((true, None))));
        assert_eq!(
            row(&text, Item::OutlineShape),
            None,
            "the two never share a menu"
        );
        assert_eq!(
            row(&menu(&[Kind::Text], false), Item::OutlineText),
            Some((false, Some("This text has no glyphs to convert")))
        );

        for kinds in [
            vec![Kind::Shape],
            vec![Kind::Path],
            vec![Kind::Group],
            vec![Kind::Frame],
            vec![Kind::Boolean(BoolOp::Union)],
            vec![Kind::Text, Kind::Text],
        ] {
            assert_eq!(
                row(&menu(&kinds, true), Item::OutlineText),
                None,
                "{kinds:?}"
            );
        }

        // Asserted as which group, since a position passes under any grouping that sorts the same.
        let structure = text
            .iter()
            .find(|g| g.iter().any(|r| r.item == Item::Group))
            .expect("Structure holds Group selection");
        assert!(
            structure.iter().any(|r| r.item == Item::OutlineText),
            "it belongs beside the other structural verbs, not under Edit text: {:?}",
            labels(&text)
        );
    }

    /// *Frame selection* and *Group selection* are both offered on frames, and
    /// *Frame selection* dims where the parent chain bars a frame (an `Artboard`
    /// cannot go under a boolean or a mask).
    ///
    /// flip: dropping the `can_frame` dim → the row is live under a mask; restoring
    /// a `!cx.kinds.contains(&Kind::Frame)` gate around *Group selection* → fails
    /// at "a frame groups".
    #[test]
    fn frame_selection_is_offered_where_group_is_and_on_the_frames_group_refuses() {
        let two = [id(1), id(2)];
        let menu = |kinds: &[Kind], can_frame: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..kinds.len().min(2)],
                kinds,
            );
            cx.can_frame = can_frame;
            build(&cx)
        };
        let row = |groups: &'_ [Vec<Row>], item: Item| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };

        let m = menu(&[Kind::Shape, Kind::Shape], true);
        assert_eq!(row(&m, Item::FrameSelection), Some((true, None)));
        assert!(row(&m, Item::Group).is_some(), "the fixture: Group is here");

        let m = menu(&[Kind::Frame], true);
        assert_eq!(row(&m, Item::Group), Some((true, None)), "a frame groups");
        assert_eq!(row(&m, Item::FrameSelection), Some((true, None)));

        // Under a boolean or a mask: present, dim, and saying why.
        let m = menu(&[Kind::Shape], false);
        assert_eq!(
            row(&m, Item::FrameSelection),
            Some((false, Some("A frame cannot go inside a boolean or a mask")))
        );
    }

    /// *Use as mask* dims with the inspector's sentence wherever the verb would
    /// refuse. The sentence is `mask_action`'s, pinned by the inspector's
    /// `every_mask_refusal_says_which_thing_to_fix`.
    ///
    /// flip: deleting the `mask_refused` dim → fails at "dim, with the sentence".
    #[test]
    fn use_as_mask_dims_with_the_sentence_the_inspector_gives() {
        const WHY: &str = "A group holding a frame cannot be a mask; use a shape above it instead";
        let one = [id(1)];
        let mask_row = |refused: Option<&'static str>| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &one,
                &[Kind::Group],
            );
            cx.mask_refused = refused;
            build(&cx)
                .iter()
                .flatten()
                .find(|r| r.item == Item::Mask)
                .map(|r| (r.enabled, r.why))
        };
        assert_eq!(mask_row(None), Some((true, None)), "the control: live");
        assert_eq!(
            mask_row(Some(WHY)),
            Some((false, Some(WHY))),
            "dim, with the sentence"
        );
    }

    /// *Add point here* is alone in the point menu's head (a group of its own, so
    /// a hairline separates it from *Delete points*), dim with a sentence off the
    /// ink rather than absent, and live on it.
    ///
    /// flip: `Group::Clipboard` in the spec → fails the head assertion only (order
    /// alone would pass); pushing the row only `if cx.on_segment` → fails the
    /// dim assertion only.
    #[test]
    fn add_point_here_leads_the_point_menu_and_dims_off_the_ink() {
        let sel = [id(1)];
        let kinds = [Kind::Path];
        let menu = |on_segment: bool| {
            let mut cx = open(Target::Points, &sel, &kinds);
            cx.on_segment = on_segment;
            build(&cx)
        };

        let on = menu(true);
        assert_eq!(
            on.first().map(|g| flat(std::slice::from_ref(g))),
            Some(vec![Item::AddPointHere]),
            "§6.5 puts it above Delete points and the head is a group of its own, \
             so a hairline separates the two"
        );

        let row = |groups: &'_ [Vec<Row>]| {
            groups
                .iter()
                .flatten()
                .find(|r| r.item == Item::AddPointHere)
                .map(|r| (r.enabled, r.why))
        };
        assert_eq!(row(&on), Some((true, None)));
        assert_eq!(
            row(&menu(false)),
            Some((
                false,
                Some("Right-click on the path's outline to add a point to it")
            )),
            "off the ink the row stays and says why — it does not disappear"
        );
    }

    /// *Copy/Paste as ▸* offers the interactions' rows in prototype mode only, each
    /// dimmed on its own question.
    ///
    /// flip: `build` pushing the group whatever `prototype` says → fails at "not
    /// outside prototype mode".
    #[test]
    fn the_interaction_rows_show_in_prototype_mode_only() {
        let one = [id(1)];
        let menu = |prototype: bool, can_copy: bool, has: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &one,
                &[Kind::Shape],
            );
            cx.prototype = prototype;
            cx.can_copy_interactions = can_copy;
            cx.has_interactions = has;
            build(&cx)
        };
        let row = |groups: &'_ [Vec<Row>], item: Item| {
            deep(groups)
                .into_iter()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
        };
        let off = menu(false, true, true);
        assert_eq!(
            row(&off, Item::CopyInteractions),
            None,
            "not outside prototype mode"
        );
        assert_eq!(
            row(&off, Item::PasteInteractions),
            None,
            "not outside prototype mode"
        );
        let empty = menu(true, false, false);
        assert_eq!(
            row(&empty, Item::CopyInteractions),
            Some((false, Some("This layer has no interactions")))
        );
        assert_eq!(
            row(&empty, Item::PasteInteractions),
            Some((false, Some("No interactions have been copied yet")))
        );
        let live = menu(true, true, true);
        assert_eq!(row(&live, Item::CopyInteractions), Some((true, None)));
        assert_eq!(row(&live, Item::PasteInteractions), Some((true, None)));
    }

    /// The two property rows dim on different questions (a layer to read from vs.
    /// anything read yet), and *Copy properties* gives a different reason to each
    /// of its refusals.
    ///
    /// flip: collapsing the sentences into one → fails the key-layer assertions;
    /// hanging *Paste properties* on `can_copy_props` → live with an empty clipboard.
    #[test]
    fn the_property_rows_dim_on_two_different_questions() {
        let two = [id(1), id(2)];
        let kinds = [Kind::Shape, Kind::Shape];
        let menu = |n: usize, can_copy: bool, has: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..n],
                &kinds[..n],
            );
            cx.can_copy_props = can_copy;
            cx.has_props = has;
            build(&cx)
        };
        let keyed = |n: usize| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..n],
                &kinds[..n],
            );
            cx.can_copy_props = false;
            cx.has_key = true;
            build(&cx)
        };
        let row = |groups: &'_ [Vec<Row>], item: Item| {
            deep(groups)
                .into_iter()
                .find(|r| r.item == item)
                .map(|r| (r.enabled, r.why))
                .expect("both property rows are on every layer menu")
        };

        let m = menu(1, true, false);
        assert_eq!(row(&m, Item::CopyProperties), (true, None));
        assert_eq!(
            row(&m, Item::PasteProperties),
            (false, Some("No properties have been copied yet"))
        );

        let m = menu(1, true, true);
        assert_eq!(row(&m, Item::PasteProperties), (true, None));

        assert_eq!(
            row(&menu(1, false, true), Item::CopyProperties),
            (false, Some("This layer has no fill or stroke of its own"))
        );
        assert_eq!(
            row(&menu(2, false, true), Item::CopyProperties),
            (
                false,
                Some("Make one of these the key layer to copy from it")
            ),
            "several layers and no key is a different problem from an empty one"
        );
        // A key is set and has no paint; telling the user to set one would be wrong.
        assert_eq!(
            row(&keyed(2), Item::CopyProperties),
            (
                false,
                Some("The key layer has no fill or stroke of its own")
            )
        );
    }

    /// No menu offers the same verb twice, which is what lets a keyboard highlight
    /// be an `Item` rather than an index (§8); asserted over every menu the app
    /// can open.
    #[test]
    fn no_menu_offers_the_same_verb_twice() {
        let all = [id(1), id(2)];
        for target in [
            Target::Canvas,
            Target::PanelBackground,
            Target::Guide(GuideId(id(9))),
            Target::TextSession,
            Target::Points,
            Target::Layer {
                id: id(1),
                door: Door::Canvas,
            },
            Target::Layer {
                id: id(1),
                door: Door::Panel,
            },
        ] {
            for kinds in [
                vec![Kind::Shape],
                vec![Kind::Frame],
                vec![Kind::Group],
                vec![Kind::Boolean(BoolOp::Subtract)],
                vec![Kind::Path],
                vec![Kind::Text],
                vec![Kind::Shape, Kind::Shape],
            ] {
                let sel = &all[..kinds.len().min(2)];
                let groups = build(&open(target, sel, &kinds));
                // Submenus included: an item there and on the card would be twice.
                let rows: Vec<Item> = deep(&groups).iter().map(|r| r.item).collect();
                assert!(
                    !rows.is_empty(),
                    "{target:?} over {kinds:?} builds nothing, so this asserts \
                     over an empty menu"
                );
                let mut seen: Vec<Item> = Vec::new();
                for item in rows {
                    assert!(
                        !seen.contains(&item),
                        "{target:?} over {kinds:?} offers {item:?} twice: {:?}",
                        labels(&groups)
                    );
                    seen.push(item);
                }
            }
        }
    }

    /// The two rail rows (*Flip to other side*, *Detach from path*) need a rail; an
    /// ordinary text layer or a text-and-shape pair offers neither, since there is
    /// no *Text on path* row (the Text tool's gesture replaced it).
    #[test]
    fn the_rail_rows_need_a_rail_and_the_pair_offers_nothing() {
        let two = [id(1), id(2)];
        let menu = |n: usize, railed: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &two[..n],
                &[Kind::Text, Kind::Path][..n],
            );
            cx.on_a_rail = railed;
            build(&cx)
        };
        let has = |groups: &[Vec<Row>], item: Item| groups.iter().flatten().any(|r| r.item == item);

        let plain = menu(1, false);
        assert!(
            !has(&plain, Item::DetachTextPath) && !has(&plain, Item::FlipTextPath),
            "an ordinary text layer offers neither: {:?}",
            labels(&plain)
        );

        let pair = menu(2, false);
        assert!(
            !has(&pair, Item::DetachTextPath) && !has(&pair, Item::FlipTextPath),
            "selecting a text layer with a shape offers no rail verb: {:?}",
            labels(&pair)
        );

        let railed = menu(1, true);
        assert!(
            has(&railed, Item::DetachTextPath) && has(&railed, Item::FlipTextPath),
            "a railed layer offers the way back and the flip: {:?}",
            labels(&railed)
        );
    }

    /// *Flip to other side* ticks the state it is in. Asserted as `Some(false)`
    /// rather than "not `Some(true)`", since `None` is a row that is not checkable
    /// at all.
    ///
    /// flip: hard-coding `checked(false)` → fails at "flipped: ticked".
    #[test]
    fn the_flip_row_ticks_the_state_it_is_in() {
        let one = [id(1)];
        let tick = |flipped: bool| {
            let mut cx = open(
                Target::Layer {
                    id: id(1),
                    door: Door::Canvas,
                },
                &one,
                &[Kind::Text],
            );
            cx.on_a_rail = true;
            cx.rail_flipped = flipped;
            build(&cx)
                .iter()
                .flatten()
                .find(|r| r.item == Item::FlipTextPath)
                .map(|r| r.checked)
                .expect("the row is offered on a railed layer")
        };
        assert_eq!(tick(false), Some(false), "unflipped: checkable, unticked");
        assert_eq!(tick(true), Some(true), "flipped: ticked");
    }
}

/// A context-menu row's label fitted to the 210pt card.
#[cfg(test)]
mod label_fit_tests {
    use super::*;

    /// The label galley one `ui::menu_row` paints at the menu's content width:
    /// whether it was cut (`Galley::elided`), its right edge, and the row's.
    fn painted(label: &str, accel: Option<&str>) -> (bool, f32, f32) {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let mut row_right = 0.0;
        let out = ctx.run_ui(Default::default(), |ui| {
            ui.set_width(crate::ui::menu_inner_w(MENU_W, crate::ui::MENU_PAD));
            let row = crate::ui::MenuRow::new(icon::ARROW_COUNTER_CLOCKWISE, label).accel(accel);
            row_right = crate::ui::menu_row(ui, row, crate::ui::MENU_ROW_H)
                .rect
                .right();
        });
        // The label is the one 11.5pt galley.
        let (cut, right) =
            out.shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t)
                        if t.galley.job.sections.first().is_some_and(|s| {
                            s.format.font_id == egui::FontId::proportional(11.5)
                        }) =>
                    {
                        Some((t.galley.elided, t.visual_bounding_rect().right()))
                    }
                    _ => None,
                })
                .expect("the label");
        (cut, right, row_right)
    }

    /// A *Reset ‹layer›* label from a long name is cut with an ellipsis inside the
    /// row; every fixed label in the registry still fits whole beside its chord.
    ///
    /// flip: the label's `max_width` made `f32::INFINITY` → fails at "the long
    /// name stays inside the row". The registry loop also bounds `ui::MENU_ACCEL_GAP`.
    #[test]
    fn a_long_reset_label_is_cut_inside_the_row_and_fixed_labels_are_whole() {
        let name = "Card title — a long product name that goes on and on here";
        let label = format!("Reset {name}");
        let (cut, right, row_right) = painted(&label, None);
        assert!(
            right <= row_right - 8.0 + 0.5,
            "the long name stays inside the row: {right} against {row_right}"
        );
        assert!(cut, "and the cut is an ellipsis");

        let (cut, ..) = painted("Reset Label", None);
        assert!(!cut, "a short one is whole");

        for item in Item::ALL {
            let spec = item.spec();
            let (cut, right, row_right) = painted(spec.label, spec.accel);
            assert!(!cut, "{item:?} fits whole");
            assert!(right <= row_right, "{item:?} inside the row");
        }
    }
}

/// *Restore children*, the context-menu row the layers panel's child dot owes.
#[cfg(test)]
mod restore_children_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// The labels of the menu a user opens on `id` from the layers panel, through
    /// `open_context_menu` → `open_menu_rows` — not a synthetic `Context`.
    fn labels_on(app: &mut MastikApp, ctx: &egui::Context, id: NodeId) -> Vec<String> {
        labels_through(app, ctx, id, Door::Panel)
    }

    /// `labels_on` through either door.
    fn labels_through(
        app: &mut MastikApp,
        ctx: &egui::Context,
        id: NodeId,
        door: Door,
    ) -> Vec<String> {
        app.session.selection.set_one(id);
        app.open_context_menu(ctx, Target::Layer { id, door }, None);
        let labels = app
            .open_menu_rows()
            .iter()
            .flatten()
            .map(|r| r.label.to_string())
            .collect();
        app.context_menu = None;
        labels
    }

    /// *Hide*/*Show* and *Lock*/*Unlock* say what the action does over the whole
    /// selection, and *Rename* dims in focus mode.
    ///
    /// flip: `layer_menu_state` reading the right-clicked layer's own flags → fails
    /// at the mixed selection's *Hide*; dropping *Rename*'s focus-mode dim →
    /// fails at the last assertion.
    #[test]
    fn the_toggle_labels_read_the_whole_selection() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xB1D);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [f, a, b, h] = [(); 4].map(|_| ids.mint());
        let create = |id, parent, kind| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: None,
        };
        let rect = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(
                f,
                root,
                NodeKind::Artboard {
                    size: Size::new(100.0, 100.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
            ),
            create(a, f, rect()),
            create(b, f, rect()),
            create(h, f, rect()),
            Operation::SetVisible {
                id: h,
                visible: false,
            },
            Operation::SetLocked {
                id: h,
                locked: true,
            },
        ]))
        .expect("a frame of three rects, one hidden and locked");
        app.session.adopt_document(doc, None);

        let rows = |app: &mut MastikApp, sel: Vec<NodeId>, id: NodeId| {
            app.session.selection.set(sel);
            app.open_context_menu(
                &ctx,
                Target::Layer {
                    id,
                    door: Door::Panel,
                },
                None,
            );
            let rows: Vec<(Item, String, bool)> = app
                .open_menu_rows()
                .iter()
                .flatten()
                .map(|r| (r.item, r.label.to_string(), r.enabled))
                .collect();
            app.context_menu = None;
            rows
        };
        let label = |rows: &[(Item, String, bool)], item: Item| {
            rows.iter()
                .find(|r| r.0 == item)
                .map(|r| r.1.clone())
                .expect("the row")
        };

        let mixed = rows(&mut app, vec![a, b, h], h);
        assert_eq!(
            label(&mixed, Item::ToggleHidden),
            "Hide",
            "it hides all three"
        );
        assert_eq!(
            label(&mixed, Item::ToggleLocked),
            "Lock",
            "it locks all three"
        );
        let alone = rows(&mut app, vec![h], h);
        assert_eq!(label(&alone, Item::ToggleHidden), "Show");
        assert_eq!(label(&alone, Item::ToggleLocked), "Unlock");

        let rename = |rows: &[(Item, String, bool)]| {
            rows.iter()
                .find(|r| r.0 == Item::Rename)
                .expect("the row")
                .2
        };
        assert!(rename(&rows(&mut app, vec![a], a)), "live on one layer");
        app.focus = true;
        assert!(
            !rename(&rows(&mut app, vec![a], a)),
            "dim in focus mode, where the field's panel is hidden"
        );
    }

    /// The row is offered exactly where the row's dot is and puts back exactly what
    /// its tooltip names. Main `m` holds a rect `A` and a frame `G` holding `X`; in
    /// instance `i` the two top copies are swapped, `G`'s copy of `X` is deleted
    /// and `A`'s copy is renamed. Untouched, nothing offers the row; run on `i`,
    /// only the order comes back; run on `G`'s copy, `X` comes back linked.
    ///
    /// flip: `restore_own_children` built from the subtree-wide resets → fails at
    /// "nothing deeper"; the member arm gated on `drifted` → fails at "a childless
    /// member is not offered it"; the instance arm likewise → fails at the last
    /// assertion.
    #[test]
    fn restore_children_is_offered_where_the_dot_is_and_restores_what_it_names() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xBCE);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [m, a, g, x] = [(); 4].map(|_| ids.mint());
        let create = |id, parent, kind, name: &str| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: None,
            name: Some(name.into()),
        };
        let rect = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let frame = |w: f64| NodeKind::Artboard {
            size: Size::new(w, w),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(m, root, frame(100.0), "M"),
            create(a, m, rect(), "A"),
            create(g, m, frame(40.0), "G"),
            create(x, g, rect(), "X"),
        ]))
        .expect("a frame holding a rect and a frame");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(m);
        app.create_component();
        app.duplicate_selection();
        let i = app.session.selection.single().expect("the instance");
        assert_eq!(app.session.doc.get(i).unwrap().link(), Some(m));
        let copy_of = |app: &MastikApp, s: NodeId| {
            app.session
                .doc
                .get(i)
                .unwrap()
                .children()
                .iter()
                .copied()
                .find(|c| app.session.doc.get(*c).unwrap().link() == Some(s))
                .expect("a copy")
        };
        let (ai, gi) = (copy_of(&app, a), copy_of(&app, g));
        let xi = app.session.doc.get(gi).unwrap().children()[0];

        for id in [i, gi, ai] {
            assert!(
                !labels_on(&mut app, &ctx, id).contains(&"Restore children".to_string()),
                "untouched: omitted"
            );
        }

        let order = app.session.doc.get(i).unwrap().children().to_vec();
        assert!(app.session.commit(Transaction(vec![
            Operation::Reorder {
                id: order[0],
                index: 1
            },
            Operation::DeleteNode { id: xi },
            Operation::SetName {
                id: ai,
                name: "Mine".into()
            },
        ])));
        assert_ne!(
            app.session.doc.get(i).unwrap().children(),
            order.as_slice(),
            "the fixture: reordered"
        );

        let on_i = labels_on(&mut app, &ctx, i);
        assert!(
            on_i.contains(&"Restore children".to_string()),
            "the instance, its order changed: {on_i:?}"
        );
        let on_gi = labels_on(&mut app, &ctx, gi);
        assert!(
            on_gi.contains(&"Restore children".to_string()),
            "G's copy, a child removed: {on_gi:?}"
        );
        let on_ai = labels_on(&mut app, &ctx, ai);
        assert!(
            on_ai.contains(&"Reset Mine".to_string())
                && !on_ai.contains(&"Restore children".to_string()),
            "a childless member is not offered it: {on_ai:?}"
        );

        app.session.selection.set_one(i);
        let target = Target::Layer {
            id: i,
            door: Door::Panel,
        };
        app.perform_menu_item(&ctx, Item::RestoreChildren, target, None);
        assert_eq!(
            app.session.doc.get(i).unwrap().children(),
            order.as_slice(),
            "the order is back"
        );
        assert_eq!(
            app.session.doc.get(gi).unwrap().children().len(),
            0,
            "nothing deeper: G's copy stays empty"
        );
        assert_eq!(
            app.session.doc.get(ai).unwrap().name(),
            "Mine",
            "no field: A's copy keeps its name"
        );

        app.session.selection.set_one(gi);
        let target = Target::Layer {
            id: gi,
            door: Door::Panel,
        };
        app.perform_menu_item(&ctx, Item::RestoreChildren, target, None);
        let back = app.session.doc.get(gi).unwrap().children().to_vec();
        assert_eq!(back.len(), 1, "X is back");
        assert_eq!(app.session.doc.get(back[0]).unwrap().link(), Some(x));
        assert!(
            !labels_on(&mut app, &ctx, i).contains(&"Restore children".to_string()),
            "and the instance's menu no longer offers it"
        );
    }

    /// A collapsed row's *Restore children* covers what its dot covers. In instance
    /// `i` only grandchildren and a field differ, so expanded `i` is not offered
    /// the row and collapsed `i` is, through both doors, with the tooltip counting
    /// the subtree. Run on the collapsed `i`, `X` comes back linked and `G`'s order
    /// is its source's, but `A`'s copy keeps its name.
    ///
    /// flip: `child_drift_scoped` ignoring `folded` → fails at "collapsed: offered";
    /// the collapsed restore as `reset::reset_all` → fails at "no field"; as
    /// `reset::restore_children` alone → fails at "X is back, linked, and G's
    /// order is its source's".
    #[test]
    fn a_collapsed_rows_restore_children_covers_its_whole_subtree() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xBCF);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [m, a, g, x, y, z] = [(); 6].map(|_| ids.mint());
        let create = |id, parent, index, kind, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind,
            transform: None,
            name: Some(name.into()),
        };
        let rect = || NodeKind::Rect {
            size: Size::new(10.0, 10.0),
            corner_radii: Default::default(),
            corner_smoothing: 0.0,
        };
        let frame = |w: f64| NodeKind::Artboard {
            size: Size::new(w, w),
            corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
            corner_smoothing: 0.0,
        };
        doc.apply(&Transaction(vec![
            create(m, root, 0, frame(100.0), "M"),
            create(a, m, 0, rect(), "A"),
            create(g, m, 1, frame(40.0), "G"),
            create(x, g, 0, rect(), "X"),
            create(y, g, 1, rect(), "Y"),
            create(z, g, 2, rect(), "Z"),
        ]))
        .expect("a frame holding a rect and a frame of three");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(m);
        app.create_component();
        app.duplicate_selection();
        let i = app.session.selection.single().expect("the instance");
        let copy_in = |app: &MastikApp, p: NodeId, s: NodeId| {
            app.session
                .doc
                .get(p)
                .unwrap()
                .children()
                .iter()
                .copied()
                .find(|c| app.session.doc.get(*c).unwrap().link() == Some(s))
        };
        let ai = copy_in(&app, i, a).expect("A's copy");
        let gi = copy_in(&app, i, g).expect("G's copy");
        let (xi, yi) = (copy_in(&app, gi, x).unwrap(), copy_in(&app, gi, y).unwrap());
        let own = app.session.doc.get(i).unwrap().children().to_vec();
        assert!(app.session.commit(Transaction(vec![
            Operation::DeleteNode { id: xi },
            Operation::Reorder { id: yi, index: 1 },
            Operation::SetName {
                id: ai,
                name: "Mine".into()
            },
        ])));
        assert_eq!(
            app.session.doc.get(i).unwrap().children(),
            own.as_slice(),
            "the fixture: i's own children untouched"
        );
        let srcs = |app: &MastikApp, p: NodeId| -> Vec<Option<NodeId>> {
            app.session
                .doc
                .get(p)
                .unwrap()
                .children()
                .iter()
                .map(|c| app.session.doc.get(*c).unwrap().link())
                .collect()
        };
        assert_eq!(
            srcs(&app, gi),
            vec![Some(z), Some(y)],
            "the fixture: X gone, Y and Z swapped"
        );
        let restore = "Restore children".to_string();

        assert!(
            !labels_on(&mut app, &ctx, i).contains(&restore),
            "expanded: its own children are its source's"
        );
        assert!(labels_on(&mut app, &ctx, gi).contains(&restore), "G's copy");

        app.layers.collapsed.insert(i);
        for door in [Door::Panel, Door::Canvas] {
            let on_i = labels_through(&mut app, &ctx, i, door);
            assert!(
                on_i.contains(&restore),
                "collapsed: offered, its dot bubbled from a grandchild ({door:?}): {on_i:?}"
            );
        }
        assert_eq!(
            crate::panels::layers::child_drift_tip(app.child_drift_of(i)).as_deref(),
            Some("1 removed · order changed"),
            "the tooltip counts the subtree"
        );

        app.session.selection.set_one(i);
        let target = Target::Layer {
            id: i,
            door: Door::Panel,
        };
        app.perform_menu_item(&ctx, Item::RestoreChildren, target, None);
        assert_eq!(
            srcs(&app, gi),
            vec![Some(x), Some(y), Some(z)],
            "X is back, linked, and G's order is its source's"
        );
        assert_eq!(
            app.session.doc.get(ai).unwrap().name(),
            "Mine",
            "no field: A's copy keeps its name"
        );

        let on_i = labels_on(&mut app, &ctx, i);
        assert!(
            on_i.contains(&"Reset all".to_string()) && !on_i.contains(&restore),
            "collapsed, lit by a field alone: Reset all only: {on_i:?}"
        );
        assert_eq!(
            crate::panels::layers::child_drift_tip(app.child_drift_of(i)),
            None
        );
    }

    /// Over several layers *Reset origin* answers for the set's placed origin, not
    /// the clicked layer's pivot, and puts it back on the centre with no history
    /// step, leaving each layer's own pivot alone.
    /// flip: `layer_menu_state` reading the clicked layer's pivot over a set → fails
    /// at "a member's own pivot is not the set's"; `perform_menu_item` without the
    /// set's arm → fails at "back on the centre".
    #[test]
    fn reset_origin_over_a_set_resets_the_sets_origin() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xB1E);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let [a, b] = [(); 2].map(|_| ids.mint());
        let rect = |id, x: f64| Operation::CreateNode {
            id,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(mastik_core::kurbo::Affine::translate((x, 0.0))),
            name: None,
        };
        doc.apply(&Transaction(vec![
            rect(a, 0.0),
            rect(b, 40.0),
            Operation::SetPivot {
                id: a,
                pivot: Some(mastik_core::Pivot::Normalized(
                    mastik_core::kurbo::Vec2::ZERO,
                )),
            },
        ]))
        .expect("two rects, one with a placed pivot");
        app.session.adopt_document(doc, None);
        let reset = "Reset origin".to_string();
        let on_set = |app: &mut MastikApp| {
            app.session.selection.set(vec![a, b]);
            let door = Target::Layer {
                id: a,
                door: Door::Canvas,
            };
            app.open_context_menu(&ctx, door, None);
            let labels: Vec<String> = app
                .open_menu_rows()
                .iter()
                .flatten()
                .map(|r| r.label.to_string())
                .collect();
            app.context_menu = None;
            labels
        };
        assert!(
            !on_set(&mut app).contains(&reset),
            "a member's own pivot is not the set's"
        );

        let origin = Some(mastik_core::kurbo::Vec2::new(0.0, 1.0));
        app.session.selection.set(vec![a, b]);
        app.session.selection.set_pivot(origin);
        // `on_set` reselects, which drops the origin; read the rows without it.
        app.open_context_menu(
            &ctx,
            Target::Layer {
                id: a,
                door: Door::Canvas,
            },
            None,
        );
        let labels: Vec<String> = app
            .open_menu_rows()
            .iter()
            .flatten()
            .map(|r| r.label.to_string())
            .collect();
        app.context_menu = None;
        assert!(
            labels.contains(&reset),
            "the set's origin is placed: {labels:?}"
        );
        assert_eq!(
            app.session.selection.pivot(),
            origin,
            "the menu kept the selection"
        );

        let before = app.session.revision();
        let target = Target::Layer {
            id: a,
            door: Door::Canvas,
        };
        app.perform_menu_item(&ctx, Item::ResetOrigin, target, None);
        assert_eq!(app.session.selection.pivot(), None, "back on the centre");
        assert_eq!(app.session.revision(), before, "no history step");
        assert!(
            app.session.doc.get(a).unwrap().pivot().is_some(),
            "the layer's own pivot stays"
        );
    }
}

#[cfg(test)]
mod kit_rows_tests {
    use super::*;
    use crate::app::MastikApp;
    use crate::kits::picker::tests::{app_on, temp_root};
    use mastik_core::kurbo::Size;
    use mastik_core::meta::KitMark;
    use mastik_core::variant::{VariantProp, VariantSet};
    use mastik_core::{Document, IdSource, NodeId, NodeKind, Operation, Transaction};

    /// The canvas menu opened on `id`: its kit as `menu_context` computed it, and
    /// the rows' labels.
    fn kit_on(
        app: &mut MastikApp,
        ctx: &egui::Context,
        id: NodeId,
    ) -> (Option<(String, bool)>, Vec<String>) {
        app.session.selection.set_one(id);
        let door = Door::Canvas;
        app.open_context_menu(ctx, Target::Layer { id, door }, None);
        let kinds: Vec<Kind> = app
            .session
            .selection
            .ids()
            .iter()
            .filter_map(|id| app.session.doc.get(*id).map(|n| Kind::of(n.kind())))
            .collect();
        let kit = app
            .menu_context(app.context_menu.as_ref().expect("a menu"), &kinds)
            .kit;
        let labels = app
            .open_menu_rows()
            .iter()
            .flatten()
            .map(|r| r.label.to_string())
            .collect();
        app.context_menu = None;
        (kit, labels)
    }

    /// The kit rows belong to a kit instance's root and do what they say. Kit
    /// *Atlas* publishes a set *Button* of *Small* (holding a *Dot*) and *Large*;
    /// the page holds an instance of *Small*. On the instance the rows read *Go to
    /// main in Atlas* and *Make local…*; on its *Dot* neither is offered.
    /// *Make local…* arms the dialog with the vault top (the set, not the
    /// variant); *Go to main* opens the kit with *Small* selected.
    ///
    /// flip: swapping the two arms of the `AcceptKitUpdates | MakeLocal` dispatch →
    /// fails at "the set, not the variant"; swapping *Go to main*'s arms → fails at
    /// "into the kit".
    ///
    /// Coverage gap: removing `menu_context`'s `instance_root == id` filter leaves
    /// this green, since `main_of` already answers `None` for a member.
    #[test]
    fn the_kit_rows_are_an_instance_roots_and_go_where_they_say() {
        let ctx = crate::theme::test_context();
        let root = temp_root("menu-kit");
        let mut ids = IdSource::new(0xAE);
        let r = ids.mint();
        let mut kit = Document::new(r);
        let [set, small, dot, large] = [(); 4].map(|_| ids.mint());
        let frame = |id, parent, index, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(40.0, 30.0),
                corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some(name.into()),
        };
        kit.apply(&Transaction(vec![
            frame(set, r, 0, "Button"),
            frame(small, set, 0, "Small"),
            frame(dot, small, 0, "Dot"),
            frame(large, set, 1, "Large"),
            Operation::SetComponent {
                id: small,
                component: true,
            },
            Operation::SetComponent {
                id: large,
                component: true,
            },
            Operation::SetVariantSet {
                id: set,
                set: Some(VariantSet {
                    props: vec![VariantProp::new(
                        "Size",
                        vec!["Small".into(), "Large".into()],
                    )],
                }),
            },
            Operation::SetVariant {
                id: small,
                values: vec!["Small".into()],
            },
            Operation::SetVariant {
                id: large,
                values: vec!["Large".into()],
            },
        ]))
        .unwrap();
        let kit_path =
            crate::library::store::file_document(&root, None, "Atlas", &mut kit).unwrap();
        let mut meta = kit.meta().clone();
        meta.kit = Some(KitMark {
            version: 3,
            ..KitMark::default()
        });
        kit.set_meta(meta);
        mastik_core::kit::publish(&mut kit, None, 1).unwrap();
        crate::library::store::write_document(&kit_path, &kit).unwrap();
        let kit_id = kit.meta().id.clone().unwrap();
        let published = kit.published().unwrap().clone();

        let mut app = app_on(&ctx, root.clone());
        let consumer = app.session.path.clone().unwrap();
        let page = app.session.doc.first_page();
        let (tx, inst) = mastik_core::kit::insert(
            &app.session.doc,
            &mut app.session.ids,
            &kit_id,
            4,
            &published,
            set,
            page,
        )
        .unwrap();
        assert!(app.session.commit(tx));
        let doc = &app.session.doc;
        let main = doc.get(inst).unwrap().link().unwrap();
        let vault_set = doc.get(main).unwrap().parent();
        let child = doc.get(inst).unwrap().children()[0];
        assert!(
            doc.get(child)
                .unwrap()
                .link()
                .is_some_and(|l| doc.in_vault(l)),
            "the fixture: the Dot is a copy of a vault node"
        );

        let (on_root, labels) = kit_on(&mut app, &ctx, inst);
        assert_eq!(on_root, Some(("Atlas".to_string(), false)));
        assert!(
            labels.contains(&"Go to main in Atlas".to_string())
                && labels.contains(&"Make local…".to_string()),
            "{labels:?}"
        );
        let (on_child, labels) = kit_on(&mut app, &ctx, child);
        assert_eq!(
            on_child, None,
            "a layer inside it is not the kit's instance"
        );
        assert!(
            !labels
                .iter()
                .any(|l| l.starts_with("Go to main in") || l == "Make local…"),
            "{labels:?}"
        );

        app.session.selection.set_one(inst);
        let target = Target::Layer {
            id: inst,
            door: Door::Canvas,
        };
        app.perform_menu_item(&ctx, Item::MakeLocal, target, None);
        assert_eq!(
            app.modals.making_local, vault_set,
            "the set, not the variant"
        );
        app.modals.making_local = None;

        app.perform_menu_item(&ctx, Item::GoToMain, target, None);
        assert_eq!(
            app.session.path.as_deref(),
            Some(kit_path.as_path()),
            "into the kit"
        );
        assert_eq!(app.session.selection.ids(), &[small], "its main selected");
        app.open_path(&consumer);
        let _ = std::fs::remove_dir_all(&root);
    }
}

/// The layer menu's submenus, driven through `context_menu_ui` by keys and pointer.
#[cfg(test)]
mod submenu_tests {
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    /// A headless app with one rectangle, its layer menu open from the panel.
    fn open_on_a_rect(ctx: &egui::Context) -> MastikApp {
        crate::theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x5B);
        let root = ids.mint();
        let rect = ids.mint();
        let mut doc = Document::new(root);
        doc.apply(&Transaction(vec![Operation::CreateNode {
            id: rect,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: None,
        }]))
        .expect("one rect");
        app.session.adopt_document(doc, None);
        app.session.selection.set_one(rect);
        app.open_context_menu(
            ctx,
            Target::Layer {
                id: rect,
                door: Door::Panel,
            },
            None,
        );
        app.context_menu.as_mut().expect("open").at = egui::pos2(100.0, 40.0);
        app
    }

    /// One frame at `time`: the menu drawn with `nav` and `events`, its shapes back.
    fn frame(
        ctx: &egui::Context,
        app: &mut MastikApp,
        time: f64,
        nav: Option<Nav>,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 900.0),
            )),
            time: Some(time),
            events,
            ..Default::default()
        };
        ctx.run_ui(input, |ui| app.context_menu_ui(ui.ctx(), nav))
            .shapes
    }

    /// Where the row labelled `label` is drawn.
    fn at(shapes: &[egui::epaint::ClippedShape], label: &str) -> egui::Pos2 {
        shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == label => {
                    Some(t.pos + t.galley.size() / 2.0)
                }
                _ => None,
            })
            .unwrap_or_else(|| panic!("the row {label}"))
    }

    fn parent(app: &MastikApp) -> Option<Item> {
        app.context_menu.as_ref()?.flyout.map(|f| f.parent)
    }

    /// `→` or `Enter` on a submenu row opens it on its first row, `↓` walks it,
    /// `←` goes back to the row, and `Enter` inside runs the submenu's row.
    ///
    /// flip: `context_menu_ui` running `Enter` on a submenu row as a pick → fails at
    /// "`Enter` opens *Arrange*".
    #[test]
    fn the_keys_walk_into_a_submenu_and_back() {
        let ctx = crate::theme::test_context();
        let mut app = open_on_a_rect(&ctx);
        frame(&ctx, &mut app, 0.0, None, Vec::new());
        app.context_menu.as_mut().expect("open").highlight = Some(Item::CopyPasteAs);

        frame(&ctx, &mut app, 0.1, Some(Nav::Open), Vec::new());
        let flyout = app.context_menu.as_ref().and_then(|m| m.flyout);
        assert_eq!(
            flyout.map(|f| f.parent),
            Some(Item::CopyPasteAs),
            "`→` opens it"
        );
        assert_eq!(
            flyout.and_then(|f| f.highlight),
            Some(Item::CopyAsSvg),
            "on its first row"
        );

        frame(&ctx, &mut app, 0.2, Some(Nav::Move(Step::Next)), Vec::new());
        let flyout = app.context_menu.as_ref().and_then(|m| m.flyout);
        assert_eq!(
            flyout.and_then(|f| f.highlight),
            Some(Item::CopyAsCss),
            "`↓` walks it"
        );

        frame(&ctx, &mut app, 0.3, Some(Nav::Back), Vec::new());
        assert_eq!(parent(&app), None, "`←` closes it");
        assert_eq!(
            app.context_menu.as_ref().and_then(|m| m.highlight),
            Some(Item::CopyPasteAs),
            "back on its row"
        );

        app.context_menu.as_mut().expect("open").highlight = Some(Item::Arrange);
        frame(&ctx, &mut app, 0.4, Some(Nav::Activate), Vec::new());
        assert_eq!(parent(&app), Some(Item::Arrange), "`Enter` opens *Arrange*");
        frame(&ctx, &mut app, 0.5, Some(Nav::Activate), Vec::new());
        assert!(
            app.context_menu.is_none(),
            "`Enter` inside runs *Bring to front*"
        );
    }

    /// Where the row labelled `label` is drawn, at the card's right edge: a step
    /// there from its row's middle heads towards a submenu on the right.
    fn at_right(
        ctx: &egui::Context,
        shapes: &[egui::epaint::ClippedShape],
        label: &str,
    ) -> egui::Pos2 {
        let card = ctx
            .memory(|m| m.area_rect(egui::Id::unique("context-menu")))
            .expect("the card is drawn");
        egui::pos2(card.right() - 12.0, at(shapes, label).y)
    }

    /// Hovering a submenu row opens it; another row crossed on a run heading into
    /// the submenu does not take over, but one rested on for `AIM_GRACE` does.
    ///
    /// flip: `context_menu_ui` switching on the first hover of another row → fails
    /// at "a row crossed on the way leaves it open".
    #[test]
    fn a_crossed_row_waits_out_the_grace_before_it_takes_over() {
        let ctx = crate::theme::test_context();
        let mut app = open_on_a_rect(&ctx);
        frame(&ctx, &mut app, 0.0, None, Vec::new());
        let shapes = frame(&ctx, &mut app, 0.0, None, Vec::new());
        let copy_as = at(&shapes, "Copy/Paste as");
        let duplicate = at_right(&ctx, &shapes, "Duplicate");
        let mv = |p| vec![egui::Event::PointerMoved(p)];

        frame(&ctx, &mut app, 0.1, None, mv(copy_as));
        frame(&ctx, &mut app, 0.1, None, Vec::new());
        assert_eq!(parent(&app), Some(Item::CopyPasteAs), "a hover opens it");

        // Diagonally across *Duplicate* and into the submenu inside the grace.
        frame(&ctx, &mut app, 0.15, None, mv(duplicate));
        frame(&ctx, &mut app, 0.2, None, Vec::new());
        assert_eq!(
            parent(&app),
            Some(Item::CopyPasteAs),
            "a row crossed on the way leaves it open"
        );
        let sub = ctx
            .memory(|m| m.area_rect(egui::Id::unique("context-menu-sub")))
            .expect("the submenu is drawn");
        frame(&ctx, &mut app, 0.25, None, mv(sub.center()));
        frame(&ctx, &mut app, 0.9, None, Vec::new());
        assert_eq!(
            parent(&app),
            Some(Item::CopyPasteAs),
            "reaching it keeps it"
        );

        // Back to its row, then the same diagonal step, resting on *Duplicate* past
        // the grace: that closes it.
        frame(&ctx, &mut app, 1.0, None, mv(copy_as));
        frame(&ctx, &mut app, 1.05, None, mv(duplicate));
        frame(&ctx, &mut app, 1.05 + AIM_GRACE / 2.0, None, Vec::new());
        assert_eq!(
            parent(&app),
            Some(Item::CopyPasteAs),
            "not before the grace"
        );
        frame(&ctx, &mut app, 1.05 + AIM_GRACE + 0.01, None, Vec::new());
        assert_eq!(parent(&app), None, "a row rested on takes over");
    }

    /// `Escape` shuts a hovered row's submenu for good while the pointer rests on
    /// the row; leaving the row and coming back opens it again.
    ///
    /// flip: `context_menu_ui` ignoring `shut` in the hover arm → fails at "it
    /// stays shut under the pointer".
    #[test]
    fn escape_keeps_a_hovered_rows_submenu_shut_until_the_pointer_leaves() {
        let ctx = crate::theme::test_context();
        let mut app = open_on_a_rect(&ctx);
        frame(&ctx, &mut app, 0.0, None, Vec::new());
        let shapes = frame(&ctx, &mut app, 0.0, None, Vec::new());
        let copy_as = at(&shapes, "Copy/Paste as");
        let duplicate = at(&shapes, "Duplicate");
        let mv = |p| vec![egui::Event::PointerMoved(p)];

        frame(&ctx, &mut app, 0.1, None, mv(copy_as));
        frame(&ctx, &mut app, 0.1, None, Vec::new());
        assert_eq!(parent(&app), Some(Item::CopyPasteAs), "a hover opens it");

        let closes = app.context_menu.as_mut().expect("open").escape();
        assert!(!closes, "the first press is the submenu's");
        for t in [0.2, 0.3, 0.4] {
            frame(&ctx, &mut app, t, None, Vec::new());
        }
        assert_eq!(parent(&app), None, "it stays shut under the pointer");

        frame(&ctx, &mut app, 0.5, None, mv(duplicate));
        frame(&ctx, &mut app, 0.6, None, mv(copy_as));
        frame(&ctx, &mut app, 0.6, None, Vec::new());
        assert_eq!(
            parent(&app),
            Some(Item::CopyPasteAs),
            "back on the row, it opens again"
        );
    }

    /// An open submenu's row stays lit with the pointer between the row's end and
    /// the submenu, where it is over neither.
    ///
    /// flip: `context_menu_ui` passing no `held` row to `menu_row_of` → fails at
    /// "lit in the gap".
    #[test]
    fn a_submenus_row_stays_lit_across_the_gap() {
        let ctx = crate::theme::test_context();
        let mut app = open_on_a_rect(&ctx);
        frame(&ctx, &mut app, 0.0, None, Vec::new());
        let shapes = frame(&ctx, &mut app, 0.0, None, Vec::new());
        let arrange = at(&shapes, "Arrange");
        frame(
            &ctx,
            &mut app,
            0.1,
            None,
            vec![egui::Event::PointerMoved(arrange)],
        );
        frame(&ctx, &mut app, 0.1, None, Vec::new());
        let row = app
            .context_menu
            .as_ref()
            .and_then(|m| m.flyout)
            .filter(|f| f.parent == Item::Arrange)
            .expect("the hover opens *Arrange*")
            .row;

        let gap = egui::pos2(row.right() + 2.0, row.center().y);
        frame(
            &ctx,
            &mut app,
            0.2,
            None,
            vec![egui::Event::PointerMoved(gap)],
        );
        let shapes = frame(&ctx, &mut app, 0.2, None, Vec::new());
        let lit = shapes.iter().any(|s| {
            matches!(&s.shape, egui::Shape::Rect(r)
                if r.fill == crate::theme::color::hover() && r.rect == row)
        });
        assert!(lit, "lit in the gap");
    }

    /// A move down the card, away from the open submenu, switches at once: from
    /// *Arrange ▸* straight down to *Move to page ▸* opens the page list without
    /// waiting out the grace.
    ///
    /// flip: `context_menu_ui` without its `moved_away` arm → fails at "at once".
    #[test]
    fn a_move_down_the_card_switches_submenus_at_once() {
        let ctx = crate::theme::test_context();
        let mut app = open_on_a_rect(&ctx);
        // A second page, so *Move to page ▸* is live and has a list.
        let id = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::AddPage {
            id,
            index: 1,
            name: "Second".into(),
            ground: None,
            draft: false,
            modes: Vec::new(),
            flows: Vec::new(),
            play: Default::default(),
        }])));
        frame(&ctx, &mut app, 0.0, None, Vec::new());
        let shapes = frame(&ctx, &mut app, 0.0, None, Vec::new());
        let (arrange, move_to) = (at(&shapes, "Arrange"), at(&shapes, "Move to page"));
        let mv = |p| vec![egui::Event::PointerMoved(p)];

        frame(&ctx, &mut app, 0.1, None, mv(arrange));
        frame(&ctx, &mut app, 0.1, None, Vec::new());
        assert_eq!(
            parent(&app),
            Some(Item::Arrange),
            "the hover opens *Arrange*"
        );
        frame(&ctx, &mut app, 0.15, None, mv(move_to));
        frame(&ctx, &mut app, 0.16, None, Vec::new());
        assert_eq!(parent(&app), Some(Item::MoveToPage), "at once");
    }
}
