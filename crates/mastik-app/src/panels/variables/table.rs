//! The *Variables* tab's table and the chrome over it: the tabs, the search row,
//! the lines, the group, variable and kit rows, the sideways bar and the
//! in-place field every row types into.

use super::*;

/// A collection's header over its rows in a search spanning the collections:
/// its glyph and name in small caps, its modes at the right.
pub(super) fn collection_row(ui: &mut egui::Ui, c: &mastik_core::variable::Collection) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), GROUP_H),
        egui::Sense::hover(),
    );
    let p = ui.painter();
    let ink = theme::text::dim();
    p.text(
        egui::pos2(rect.left() + 2.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon::DATABASE,
        theme::icon_font(13.0),
        ink,
    );
    ui::paint_eyebrow(
        p,
        egui::pos2(rect.left() + 20.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &c.name,
    );
    let modes: Vec<&str> = c.modes.iter().map(|m| m.name.as_str()).collect();
    p.text(
        egui::pos2(rect.right() - 2.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        modes.join(" · "),
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::faint(),
    );
}

/// The glyph a variable's kind wears in its row.
pub(super) fn kind_glyph(k: VarKind) -> &'static str {
    match k {
        VarKind::Color => icon::PALETTE,
        VarKind::Number => icon::HASH,
        VarKind::Boolean => icon::TOGGLE,
        VarKind::String => icon::TEXT_T,
    }
}

/// Whether `name` sits directly in group `path`: the rows its header lists, as
/// `lines_of` groups them. A subgroup `path/b` has a header of its own, so its
/// rows are not this group's.
pub(super) fn in_group(name: &str, path: &str) -> bool {
    var::split_name(name).0 == path
}

/// The document's own variables under group `path`'s header — what its menu
/// deletes and selects the users of. A kit's group of the same path lists
/// apart, and its rows are inert.
pub(super) fn group_members<'a>(
    table: &'a mastik_core::Variables,
    c: CollectionId,
    path: &str,
) -> Vec<&'a Variable> {
    table
        .of_collection(c)
        .filter(|v| in_group(&v.name, path))
        .collect()
}

/// The table's lines: each group's header (the unnamed top group has none) and
/// its variables, by name, filtered by the search and by *In selection*.
fn lines_of<'a>(
    vars: impl Iterator<Item = &'a Variable>,
    of: GroupOf<'a>,
    query: &str,
    picked: Option<&HashSet<VarId>>,
    collapsed: &HashSet<String>,
) -> Vec<Line<'a>> {
    let mut groups: BTreeMap<&'a str, (Vec<&'a Variable>, usize)> = BTreeMap::new();
    for v in vars {
        let (group, _) = var::split_name(&v.name);
        let entry = groups.entry(group).or_default();
        entry.1 += 1;
        let hit = query.is_empty() || v.name.to_lowercase().contains(query);
        let chosen = picked.is_none_or(|p| p.contains(&v.id));
        if hit && chosen {
            entry.0.push(v);
        }
    }
    let mut out = Vec::new();
    for (path, (mut shown, total)) in groups {
        if shown.is_empty() {
            continue;
        }
        shown.sort_by(|a, b| a.name.cmp(&b.name));
        if !path.is_empty() {
            out.push(Line::Group {
                path,
                shown: shown.len(),
                total,
                of,
            });
        }
        // A search opens the groups it matches (D1038 G).
        if path.is_empty() || !query.is_empty() || !collapsed.contains(&group_key(of, path)) {
            out.extend(shown.into_iter().map(Line::Var));
        }
    }
    out
}

/// The whole table's lines: collection `shown`'s own, then each kit's that maps
/// from it under its header, by the kit's name — *kit groups last* (D1038 B,
/// §15 D1065). A kit with nothing shown has no header.
///
/// **`across`, a search or *In selection* spans every collection**, each under
/// its header with its own rows, and every kit after them.
pub(super) fn all_lines<'a>(
    doc: &'a Document,
    shown: CollectionId,
    across: bool,
    query: &str,
    picked: Option<&HashSet<VarId>>,
    collapsed: &HashSet<String>,
) -> Vec<Line<'a>> {
    let table = doc.variables();
    let mut out = Vec::new();
    if across {
        for c in table.collections() {
            let of = GroupOf::Own(c.id);
            let lines = lines_of(table.of_collection(c.id), of, query, picked, collapsed);
            if !lines.is_empty() {
                out.push(Line::Collection(c));
                out.extend(lines);
            }
        }
    } else {
        let of = GroupOf::Own(shown);
        out = lines_of(table.of_collection(shown), of, query, picked, collapsed);
    }
    let mut kits: Vec<(String, &'a str)> = table
        .kits()
        .keys()
        .map(|k| (super::binding::kit_name(doc, k), k.as_str()))
        .collect();
    kits.sort();
    for (_, k) in kits {
        // Shown under the collection its variables map from, unless spanning.
        let maps_here = |v: &&Variable| {
            across
                || table
                    .kit_onto(table.kit_collection_of(v).unwrap_or_default())
                    .is_some_and(|c| c.id == shown)
        };
        let vars = table.of_kit(k).filter(maps_here);
        let lines = lines_of(vars, GroupOf::Kit(k), query, picked, collapsed);
        if !lines.is_empty() {
            out.push(Line::Kit(k));
            out.extend(lines);
        }
    }
    out
}

/// The *Variables* / *Styles* strip.
pub(super) fn tabs(ui: &mut egui::Ui, tab: &mut Tab) {
    const TABS: [(&str, Tab); 2] = [("Variables", Tab::Variables), ("Styles", Tab::Styles)];
    let w = ui.available_width();
    let selected = TABS.iter().position(|(_, t)| t == tab).unwrap_or(0);
    let picked = ui::segmented(
        ui,
        w,
        ui::SEGMENT_CELL_H,
        TABS.len(),
        selected,
        |p, i, r, on| {
            ui::segment_label(p, r, TABS[i].0, on);
        },
    );
    if let Some(i) = picked {
        *tab = TABS[i].1;
    }
}

/// The collection picker's width, when it shows.
pub(super) const PICKER_W: f32 = 150.0;

/// The collection picker: a dropdown of the document's collections, the shown
/// one checked with its modes beside it, then *New collection*; a right-click
/// opens the shown one's menu, and its rename types over it. Only with two
/// collections, or one renamed or being renamed.
fn collection_picker(
    ui: &mut egui::Ui,
    doc: &Document,
    shown: CollectionId,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    let t = doc.variables();
    let Some(current) = t.collection(shown) else {
        return;
    };
    let refused = b.refused.clone();
    if let Some(Edit::Collection { id, text }) = &mut b.edit
        && *id == shown
    {
        let (r, _) = ui.allocate_exact_size(egui::vec2(PICKER_W, SEARCH_H), egui::Sense::hover());
        let resp = edit_field(
            ui,
            r,
            text,
            egui::Id::unique("var-collection-name"),
            ui::CONTROL_PT,
            Some("Collection name"),
            refused.as_deref(),
        );
        if b.edit_focus {
            b.edit_focus = false;
            resp.request_focus();
        }
        ui::select_all_on_focus(ui, &resp, text);
        if ui::defocus_commits(&resp) {
            acts.push(Act::CollectionName(shown, text.clone()));
        }
        return;
    }
    ui.spacing_mut().interact_size.y = SEARCH_H;
    ui.spacing_mut().button_padding.y = 0.0;
    // A truncating face lays its text out against the room it is given, so the
    // room is the picker's width: a long name ends in `…` instead of widening it.
    let combo = ui
        .scope(|ui| {
            ui.set_max_width(PICKER_W);
            egui::ComboBox::from_id_salt("var-collection")
                .icon(ui::combo_chevron)
                .width(PICKER_W)
                .truncate()
                .selected_text(ui::glyph_and_text(icon::DATABASE, &current.name))
                .show_ui(ui, |ui| {
                    ui::menu_rows(ui);
                    for c in t.collections() {
                        let summary = modes_summary(c);
                        let row = ui::MenuRow::new("", &c.name)
                            .selected(c.id == shown)
                            .accel(Some(&summary));
                        if ui::menu_row(ui, row, MENU_ROW_H).clicked() {
                            acts.push(Act::ShowCollection(c.id));
                        }
                    }
                    ui::menu_sep(ui);
                    if ui::menu_row(
                        ui,
                        ui::MenuRow::new(icon::DATABASE, "New collection"),
                        MENU_ROW_H,
                    )
                    .clicked()
                    {
                        acts.push(Act::NewCollection);
                    }
                })
                .response
        })
        .inner;
    // The whole name, which a long one's face cuts.
    let combo = combo.on_hover_text(format!("{} · right-click for its menu", current.name));
    if combo.secondary_clicked() {
        acts.push(Act::OpenMenu(
            Menu::Collection(shown),
            combo.rect.left_bottom() + egui::vec2(0.0, ui::MENU_GAP),
        ));
    }
}

/// The search, the *In selection* toggle and the `+` — and, with two
/// collections, the collection picker before them.
pub(super) fn search_row(
    ui: &mut egui::Ui,
    doc: &Document,
    shown: CollectionId,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    let t = doc.variables();
    let renaming = matches!(&b.edit, Some(Edit::Collection { .. }));
    let picker = matches!(b.tab, Tab::Variables) && (t.has_collections() || renaming);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if picker {
            collection_picker(ui, doc, shown, b, acts);
        }
        let w = ui.available_width() - 3.0 * (SEARCH_H + 6.0);
        let hint = match b.tab {
            Tab::Variables if t.has_collections() => "Search all collections",
            Tab::Variables => "Search variables",
            Tab::Styles => "Search styles",
        };
        let resp = ui::search_box(
            ui,
            egui::vec2(w, SEARCH_H),
            &mut b.query,
            hint,
            egui::Id::unique(SEARCH_ID),
        );
        if b.focus {
            b.focus = false;
            resp.request_focus();
        }
        let toggle = ui::field_button(
            ui,
            icon::SELECTION,
            SEARCH_H,
            ui::FieldButton::on_if(b.in_selection),
        )
        .on_hover_text(match b.tab {
            Tab::Variables => "In selection: only the variables the selection uses",
            Tab::Styles => "In selection: only the styles the selection uses",
        });
        if toggle.clicked() {
            b.in_selection = !b.in_selection;
        }
        let toggle = ui::field_button(ui, icon::FUNNEL, SEARCH_H, ui::FieldButton::on_if(b.unused))
            .on_hover_text(match b.tab {
                Tab::Variables => "Unused: only this document's variables nothing uses",
                Tab::Styles => "Unused: only this document's styles no layer uses",
            });
        if toggle.clicked() {
            b.unused = !b.unused;
        }
        // Open, the `+` wears an open dropdown's border.
        let adding = matches!(b.menu, Some((Menu::Add, _)));
        let add_state = match adding {
            true => ui::FieldButton::Set,
            false => ui::FieldButton::Off,
        };
        let add =
            ui::field_button(ui, icon::PLUS, SEARCH_H, add_state).on_hover_text(match b.tab {
                Tab::Variables => "New variable or mode",
                // A style is made from a card's values, and the `+` takes
                // the browser to the variables it can make (§15 D1063). The
                // menu named in words: the chrome's text face has no `⋯`, and
                // the tooltip drew a missing-glyph box in its place.
                Tab::Styles => "New variable or mode — a style is made from a card's … menu",
            });
        if add.clicked() {
            acts.push(Act::OpenMenu(
                Menu::Add,
                add.rect.left_bottom() + egui::vec2(0.0, 4.0),
            ));
        }
    });
}

/// *Unused*'s line under the search row: how many unused styles or variables
/// (`noun`, one and many) the list shows, and *Delete unused*, dim with its
/// reason when there are none. True when *Delete unused* is clicked.
pub(super) fn unused_line(ui: &mut egui::Ui, n: usize, noun: (&str, &str)) -> bool {
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(match n {
                0 => format!("No unused {} here", noun.1),
                n => ui::count(n, &format!("unused {}", noun.0)),
            })
            .size(ui::CAPTION_PT)
            .color(theme::text::dim()),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let state = match n {
                0 => ui::FieldButton::Disabled,
                _ => ui::FieldButton::Off,
            };
            let resp = crate::ui::label_button_fit(ui, "Delete unused", state);
            let resp = match n {
                0 => resp.on_hover_text(format!("No {} here is unused", noun.0)),
                _ => resp.on_hover_text(crate::input::keys(
                    "Delete them in one step; Ctrl+Z brings them back",
                )),
            };
            n > 0 && resp.clicked()
        })
        .inner
    })
    .inner
}

/// The linked tokens file under the search row: its path, and how many changes
/// it holds since it was last applied. True when clicked, which opens their
/// review.
pub(super) fn linked_line(ui: &mut egui::Ui, path: &str, changes: usize) -> bool {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, SEARCH_H), egui::Sense::click());
    let p = ui.painter();
    let ground = if resp.hovered() {
        color::text_a(20)
    } else {
        color::text_a(13)
    };
    p.rect(
        rect,
        5,
        ground,
        egui::Stroke::new(1.0, color::text_a(20)),
        egui::StrokeKind::Inside,
    );
    let y = rect.center().y;
    p.text(
        egui::pos2(rect.left() + 9.0, y),
        egui::Align2::LEFT_CENTER,
        icon::LINK_SIMPLE,
        theme::icon_font(13.0),
        theme::text::dim(),
    );
    let tail = match changes {
        0 => String::new(),
        1 => "1 change".to_string(),
        n => format!("{n} changes"),
    };
    let tail_g = ui.fonts_mut(|f| {
        f.layout_no_wrap(
            tail,
            egui::FontId::proportional(ui::CAPTION_PT),
            color::accent_300(),
        )
    });
    let tail_w = tail_g.size().x;
    ui.painter().galley(
        egui::pos2(rect.right() - 9.0 - tail_w, y - tail_g.size().y / 2.0),
        tail_g,
        color::accent_300(),
    );
    // The path elided from the left, so the file's own name stays.
    let font = egui::FontId::proportional(ui::SMALL_PT);
    let room = rect.width() - 9.0 - 20.0 - 9.0 - tail_w - 8.0;
    let mut shown = path.replace('\\', "/");
    let width = |s: &str, ui: &egui::Ui| {
        ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font.clone(), color::text()))
            .size()
            .x
    };
    while width(&shown, ui) > room && shown.chars().count() > 2 {
        let cut: String = shown.chars().skip(2).collect();
        shown = format!("…{}", cut.trim_start_matches('…'));
    }
    ui.painter().text(
        egui::pos2(rect.left() + 9.0 + 20.0, y),
        egui::Align2::LEFT_CENTER,
        shown,
        font,
        theme::text::strong(),
    );
    resp.on_hover_text(match changes {
        0 => format!("{path} · linked, nothing new since it was applied"),
        _ => format!("{path} · click to review what it changed"),
    })
    .clicked()
}

/// The description field in box `r` — where the row's rename field sits — when
/// the browser is typing `of`'s. Answers whether it drew, so the row draws
/// nothing else in its place.
pub(super) fn describe_row(
    ui: &mut egui::Ui,
    r: egui::Rect,
    of: Described,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) -> bool {
    let Some(Edit::Describe { of: o, text }) = b.edit.as_mut() else {
        return false;
    };
    if *o != of {
        return false;
    }
    let id = ui.scope_id().with(("describe", of));
    let field = edit_field(ui, r, text, id, ui::SMALL_PT, Some("Description"), None);
    if b.edit_focus {
        b.edit_focus = false;
        field.request_focus();
    }
    if ui::defocus_commits(&field) {
        acts.push(Act::Describe(of, text.clone()));
    }
    true
}

/// The browser's empty state, under the tabs.
pub(super) fn empty(ui: &mut egui::Ui, head: &str, sub: &str) {
    ui.add_space(40.0);
    ui::empty_state(ui, None, head, sub, |_| ());
}

/// The columns' x for mode `i`, scrolled.
fn mode_x(left: f32, i: usize, scroll: f32) -> f32 {
    left + NAME_W + MODE_W * i as f32 - scroll
}

/// *Name* and the mode headers — *Value* while there is one mode — each mode of
/// a collection picked by width followed by its minimum, the first's 0 left
/// unwritten. Double-click renames a mode; a right-click opens its menu.
pub(super) fn header(
    ui: &mut egui::Ui,
    modes: &[Mode],
    widths: Option<&var::Breakpoints>,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, HEAD_H), egui::Sense::hover());
    ui.painter().hline(
        rect.x_range(),
        rect.bottom() - 0.5,
        egui::Stroke::new(1.0, color::text_a(20)),
    );
    ui::paint_eyebrow(
        ui.painter(),
        egui::pos2(rect.left() + LEAD, rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Name",
    );
    let clip = egui::Rect::from_x_y_ranges(rect.left() + NAME_W..=rect.right(), rect.y_range());
    for (i, m) in modes.iter().enumerate() {
        let x = mode_x(rect.left(), i, b.scroll_x);
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(MODE_W, HEAD_H));
        if !cell.intersects(clip) {
            continue;
        }
        let id = ui.scope_id().with(("var-mode-head", m.id));
        let refused = b.refused.clone();
        if let Some(Edit::Mode { mode, text }) = b.edit.as_mut()
            && *mode == m.id
        {
            let r = cell.shrink2(egui::vec2(3.0, 2.0)).intersect(clip);
            let resp = edit_field(
                ui,
                r,
                text,
                id.with("edit"),
                ui::SMALL_PT,
                None,
                refused.as_deref(),
            );
            if b.edit_focus {
                b.edit_focus = false;
                resp.request_focus();
            }
            ui::select_all_on_focus(ui, &resp, text);
            if ui::defocus_commits(&resp) {
                acts.push(Act::ModeName(m.id, text.clone()));
            }
            continue;
        }
        let resp = ui.interact(cell.intersect(clip), id, egui::Sense::click());
        let label = if modes.len() == 1 {
            "Value"
        } else {
            m.name.as_str()
        };
        let painter = ui.painter().with_clip_rect(cell.intersect(clip));
        let named = painter.text(
            egui::pos2(cell.left() + 6.0, cell.center().y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(ui::SMALL_PT),
            if resp.hovered() {
                theme::text::strong()
            } else {
                theme::text::muted()
            },
        );
        if let Some(w) = widths.and_then(|b| b.get(&m.id)).filter(|w| **w > 0.0) {
            painter.text(
                egui::pos2(named.right() + 4.0, cell.center().y),
                egui::Align2::LEFT_CENTER,
                format!("≥{}", var::px(*w)),
                egui::FontId::proportional(ui::CAPTION_PT),
                theme::text::faint(),
            );
        }
        if ui::double_clicked(ui, &resp) || ui::rename_key(ui, &resp) {
            acts.push(Act::StartEdit(Edit::Mode {
                mode: m.id,
                text: m.name.clone(),
            }));
        } else if resp.secondary_clicked()
            && let Some(at) = resp.interact_pointer_pos()
        {
            acts.push(Act::OpenMenu(Menu::Mode(m.id), at + egui::vec2(6.0, 8.0)));
        }
    }
}

/// A group's header: its caret, its path, its count (*1 of 3* while filtered).
/// A kit's folds and nothing else — no rename, no menu (§15 D1065).
#[allow(clippy::too_many_arguments)]
pub(super) fn group_row(
    ui: &mut egui::Ui,
    path: &str,
    of: GroupOf<'_>,
    shown: usize,
    total: usize,
    filtered: bool,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    ui.add_space(2.0);
    let w = b.inner_w;
    let key = group_key(of, path);
    let id = ui.scope_id().with(("var-group", &key));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, GROUP_H), egui::Sense::click());
    let refused = b.refused.clone();
    if let Some(Edit::Group {
        collection,
        path: p,
        text,
    }) = b.edit.as_mut()
        && p == path
        && of.own() == Some(*collection)
    {
        let r = egui::Rect::from_min_size(
            rect.min + egui::vec2(20.0, 2.0),
            egui::vec2(NAME_W - 26.0, GROUP_H - 4.0),
        );
        let resp = edit_field(
            ui,
            r,
            text,
            id.with("edit"),
            ui::SMALL_PT,
            None,
            refused.as_deref(),
        );
        if b.edit_focus {
            b.edit_focus = false;
            resp.request_focus();
        }
        ui::select_all_on_focus(ui, &resp, text);
        if ui::defocus_commits(&resp) {
            acts.push(Act::GroupName(*collection, path.to_string(), text.clone()));
        }
        return;
    }
    // Lit while its menu is open, as the style groups' rows are.
    let menu_open = matches!(&b.menu, Some((Menu::Group(c, p), _))
        if Some(*c) == of.own() && p == path);
    let p = ui.painter();
    ui::list_row_ground(p, rect, menu_open, resp.hovered());
    let open = !b.collapsed.contains(&key) || !b.query.trim().is_empty();
    let count = if filtered {
        format!("{shown} of {total}")
    } else {
        total.to_string()
    };
    let row = ui::FoldRow {
        open: Some(open),
        glyph: None,
        name: path,
        name_pt: ui::SMALL_PT,
        name_ink: color::text(),
        count: Some(&count),
        tail: None,
    };
    let (cut, _) = ui::paint_fold_row(p, rect, LEAD, &row, resp.hovered());
    let resp = ui::say_whole_if_cut(resp, cut, path);
    if let Some(collection) = of.own()
        && (ui::double_clicked(ui, &resp) || ui::rename_key(ui, &resp))
    {
        acts.push(Act::StartEdit(Edit::Group {
            collection,
            path: path.to_string(),
            text: path.to_string(),
        }));
    } else if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        acts.push(Act::ToggleAll(key));
    } else if resp.clicked() {
        acts.push(Act::Toggle(key));
    } else if let Some(collection) = of.own()
        && resp.secondary_clicked()
        && let Some(at) = resp.interact_pointer_pos()
    {
        acts.push(Act::OpenMenu(
            Menu::Group(collection, path.to_string()),
            at + egui::vec2(6.0, 8.0),
        ));
    }
}

/// Where a variable row's name starts: past its group's caret, or at the
/// header's inset when it is in no group.
pub(super) fn name_indent(v: &Variable) -> f32 {
    match var::split_name(&v.name).0.is_empty() {
        true => LEAD,
        false => INDENT,
    }
}

/// A variable's row: its leaf name and usage count, then a cell per mode.
#[allow(clippy::too_many_arguments)]
pub(super) fn var_row(
    ui: &mut egui::Ui,
    doc: &Document,
    v: &Variable,
    modes: &[Mode],
    users: &[NodeId],
    b: &mut Browser,
    acts: &mut Vec<Act>,
    pending: Option<(VarId, ModeId, Color)>,
) {
    let table = doc.variables();
    let w = b.inner_w;
    let id = ui.scope_id().with(("var-row", v.id));
    let indent = name_indent(v);
    // The bare flag: the name and the cells are the row's tab stops.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::CLICK);
    let menu_open = matches!(&b.menu, Some((Menu::Var(m), _)) if *m == v.id);
    // Not the row's own response for the hover: the name's and the cells' hit
    // areas lie over it and take it.
    ui::list_row_ground(
        ui.painter(),
        rect,
        menu_open,
        ui.rect_contains_pointer(rect),
    );
    // From where the rename field starts, across the cells: a variable's name
    // column is too narrow for a sentence.
    let field = egui::Rect::from_min_max(
        egui::pos2(rect.left() + indent - 6.0, rect.top() + 3.0),
        egui::pos2(rect.right() - 6.0, rect.bottom() - 3.0),
    );
    if describe_row(ui, field, Described::Variable(v.id), b, acts) {
        return;
    }
    let name_rect = egui::Rect::from_min_size(rect.min, egui::vec2(NAME_W, ROW_H));

    // The name: the leaf, or the whole name while it is being renamed.
    let editing_name = matches!(&b.edit, Some(Edit::Name { var, .. }) if *var == v.id);
    let refused = b.refused.clone();
    if let Some(Edit::Name { var: _, text }) = b.edit.as_mut().filter(|_| editing_name) {
        let r = egui::Rect::from_min_size(
            rect.min + egui::vec2(indent - 6.0, 3.0),
            egui::vec2(NAME_W - indent, ROW_H - 6.0),
        );
        let field = edit_field(
            ui,
            r,
            text,
            id.with("name"),
            ui::SMALL_PT,
            Some("Name, / to group"),
            refused.as_deref(),
        );
        if b.edit_focus {
            b.edit_focus = false;
            field.request_focus();
        }
        ui::select_all_on_focus(ui, &field, text);
        if ui::defocus_commits(&field) {
            acts.push(Act::Name(v.id, text.clone()));
        }
    } else {
        let (_, leaf) = var::split_name(&v.name);
        let count = users.len();
        let count_text = count.to_string();
        let p = ui.painter();
        let count_galley = p.layout_no_wrap(
            count_text,
            egui::FontId::proportional(ui::CAPTION_PT),
            theme::text::faint(),
        );
        let count_rect = egui::Rect::from_min_size(
            egui::pos2(
                name_rect.right() - 6.0 - count_galley.size().x,
                rect.center().y - count_galley.size().y / 2.0,
            ),
            count_galley.size(),
        );
        let leaf_w = count_rect.left() - (rect.left() + indent) - 6.0;
        let galley = p.layout(
            leaf.to_string(),
            egui::FontId::proportional(ui::SMALL_PT),
            color::text(),
            f32::INFINITY,
        );
        let clip = egui::Rect::from_min_size(
            egui::pos2(rect.left() + indent, rect.top()),
            egui::vec2(leaf_w.max(0.0), ROW_H),
        );
        p.with_clip_rect(clip).galley(
            egui::pos2(
                rect.left() + indent,
                rect.center().y - galley.size().y / 2.0,
            ),
            galley,
            color::text(),
        );
        let count_resp = ui.interact(
            count_rect.expand(3.0),
            id.with("count"),
            egui::Sense::click(),
        );
        let count_col = if count_resp.hovered() && count > 0 {
            color::text()
        } else {
            theme::text::faint()
        };
        ui.painter().text(
            count_rect.left_center(),
            egui::Align2::LEFT_CENTER,
            count.to_string(),
            egui::FontId::proportional(ui::CAPTION_PT),
            count_col,
        );
        if count > 0 {
            let count_resp = count_resp.on_hover_text(layers_label(count));
            if count_resp.clicked() {
                acts.push(Act::Select(users.to_vec()));
            }
        }
        let mut name_resp = ui.interact(name_rect, id.with("name-hit"), egui::Sense::click());
        // The description, and under it the scope when it is not every field.
        let tip = match (v.description.is_empty(), scope_line(v)) {
            (true, None) => None,
            (false, None) => Some(v.description.clone()),
            (true, Some(s)) => Some(format!("Binds {s}")),
            (false, Some(s)) => Some(format!("{}\nBinds {s}", v.description)),
        };
        if let Some(tip) = tip {
            name_resp = name_resp.on_hover_text(tip);
        }
        if ui::double_clicked(ui, &name_resp) || ui::rename_key(ui, &name_resp) {
            acts.push(Act::StartEdit(Edit::Name {
                var: v.id,
                text: v.name.clone(),
            }));
        } else if name_resp.secondary_clicked()
            && let Some(at) = name_resp.interact_pointer_pos()
        {
            acts.push(Act::OpenMenu(Menu::Var(v.id), at + egui::vec2(6.0, 8.0)));
        }
    }

    // The cells.
    let clip = egui::Rect::from_x_y_ranges(rect.left() + NAME_W..=rect.right(), rect.y_range());
    for (i, m) in modes.iter().enumerate() {
        let x = mode_x(rect.left(), i, b.scroll_x);
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(MODE_W, ROW_H));
        if !cell.intersects(clip) {
            continue;
        }
        let Some(c) = v.cells.get(&m.id) else {
            continue;
        };
        let editing =
            matches!(&b.edit, Some(Edit::Cell { var, mode, .. }) if *var == v.id && *mode == m.id);
        if editing {
            let Some(Edit::Cell { text, .. }) = b.edit.as_mut() else {
                unreachable!()
            };
            let r = cell.shrink2(egui::vec2(3.0, 3.0)).intersect(clip);
            let field = edit_field(
                ui,
                r,
                text,
                id.with(("cell", m.id)),
                ui::SMALL_PT,
                None,
                refused.as_deref(),
            );
            if b.edit_focus {
                b.edit_focus = false;
                field.request_focus();
            }
            ui::select_all_on_focus(ui, &field, text);
            // A plain `Tab` has taken the field's focus by now; a `Shift+Tab`
            // would only take it next frame, when the key is no longer read.
            let tab = (field.lost_focus() || field.has_focus())
                && ui.input(|i| i.key_pressed(egui::Key::Tab));
            if tab {
                field.surrender_focus();
                // `Shift+Tab` steps back a column, as the data window's grid does.
                let back = ui.input(|i| i.modifiers.shift);
                let to = if back { i.checked_sub(1) } else { Some(i + 1) };
                let next = to.and_then(|j| modes.get(j)).map(|next| Edit::Cell {
                    var: v.id,
                    mode: next.id,
                    text: v
                        .cells
                        .get(&next.id)
                        .map(|c| cell_text(table, c))
                        .unwrap_or_default(),
                });
                let has_next = next.is_some();
                acts.push(Act::Cell(v.id, m.id, text.clone(), next));
                // Scrolled so the next column is wholly on show: a field off
                // the clip is never drawn nor focused, and the keys typed for
                // it would reach the canvas's shortcuts.
                if let Some(j) = to.filter(|_| has_next) {
                    let lo = MODE_W * j.saturating_sub(MAX_COLS - 1) as f32;
                    b.scroll_x = b.scroll_x.clamp(lo, MODE_W * j as f32);
                }
            } else if ui::defocus_commits(&field) {
                acts.push(Act::Cell(v.id, m.id, text.clone(), None));
            }
            continue;
        }
        let cell_resp = ui.interact(
            cell.intersect(clip),
            id.with(("cell-hit", m.id)),
            egui::Sense::click(),
        );
        let p = ui.painter().with_clip_rect(clip);
        // The colour a drag on the popup is giving this cell, which the table
        // does not hold yet (§15 D1052's preview fork).
        let shown = match pending {
            Some((pv, pm, colour)) if pv == v.id && pm == m.id => Cell::Color(colour),
            _ => c.clone(),
        };
        draw_cell(&p, table, cell, &shown);
        // **A colour cell opens the colour popup; a double-click types into it**
        // (D1038 G-series, §15 D1052 — the gesture split the session's call): the
        // popup beside the panel, its *Variables* tab making an alias, and the
        // text for a hex or `--name` one click further. A number keeps the
        // single click, having no popup.
        let colour = v.kind == VarKind::Color;
        let start = Edit::Cell {
            var: v.id,
            mode: m.id,
            text: cell_text(table, c),
        };
        // `F2` types into the focused cell, as a spreadsheet's does.
        if colour && (ui::double_clicked(ui, &cell_resp) || ui::rename_key(ui, &cell_resp)) {
            acts.push(Act::StartEdit(start));
        } else if colour && cell_resp.clicked() {
            acts.push(Act::OpenPicker(
                v.id,
                m.id,
                egui::pos2(rect.right() + 20.0, cell.top() - 12.0),
            ));
        } else if let Cell::Boolean(b) = c
            && cell_resp.clicked()
            && cell_resp
                .interact_pointer_pos()
                .is_some_and(|at| at.x < cell.left() + 6.0 + 12.0 + 4.0)
        {
            // **A boolean's box toggles it** (§15 D1059); the word beside it
            // types, as a number's cell does — `--name` for an alias.
            acts.push(Act::Cell(
                v.id,
                m.id,
                super::binding::bool_word(!b).into(),
                None,
            ));
        } else if !var::flex_words(v).is_empty()
            && matches!(c, Cell::String(_))
            && !ui::double_clicked(ui, &cell_resp)
            && cell_resp.clicked()
        {
            // **A string of flex words picks one from a menu**; a double-click
            // still types, for an alias.
            acts.push(Act::OpenMenu(
                Menu::Words(v.id, m.id),
                cell.left_bottom() + egui::vec2(0.0, 2.0),
            ));
        } else if !colour && cell_resp.clicked() {
            acts.push(Act::StartEdit(start));
        } else if cell_resp.secondary_clicked()
            && let Some(at) = cell_resp.interact_pointer_pos()
        {
            acts.push(Act::OpenMenu(Menu::Var(v.id), at + egui::vec2(6.0, 8.0)));
        }
        if let Some(target) = c.target()
            && let Some(t) = table.get(target)
        {
            let what = match c {
                Cell::Not(_) => "The opposite of",
                _ => "Uses",
            };
            cell_resp.on_hover_text(format!("{what} {}", t.name));
        }
    }
}

/// The columns a kit's rows fill: each of the document's modes, or — in a
/// document with none of its own — one, the kit's default (§15 D1065).
fn kit_columns(modes: &[Mode]) -> Vec<Option<ModeId>> {
    if modes.is_empty() {
        vec![None]
    } else {
        modes.iter().map(|m| Some(m.id)).collect()
    }
}

/// A kit's header (D1038 (b), §15 D1065): the kit mark and its name, and in each
/// mode column **the per-kit mapping** — the kit mode that document mode reads,
/// *Day →* under *Light*. A click on one opens its menu: the kit's modes, and
/// *Match by name*.
///
/// While an update of the kit waits (`waiting`, held and published versions)
/// the name reads on *· v8 → v9* (§15 D1038's *Kit updates*), a click opening
/// the update summary; its rows keep showing what the document holds — the
/// summary is the one place that says what v9 changes.
pub(super) fn kit_row(
    ui: &mut egui::Ui,
    doc: &Document,
    kit: &str,
    modes: &[Mode],
    waiting: Option<(u32, u32)>,
    b: &Browser,
    acts: &mut Vec<Act>,
) {
    let table = doc.variables();
    let Some(km) = table.kits().get(kit) else {
        return;
    };
    ui.add_space(6.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(b.inner_w, GROUP_H), egui::Sense::hover());
    let p = ui.painter();
    p.hline(
        rect.x_range(),
        rect.top(),
        egui::Stroke::new(1.0, color::text_a(20)),
    );
    let g = p.text(
        egui::pos2(rect.left() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon::PACKAGE,
        theme::icon_font(12.0),
        theme::text::dim(),
    );
    let named = p.text(
        egui::pos2(g.right() + 6.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        super::binding::kit_name(doc, kit),
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::strong(),
    );
    if let Some((held, next)) = waiting {
        let at = egui::pos2(named.right() + 5.0, rect.center().y);
        let galley = ui.ctx().fonts_mut(|f| {
            f.layout_no_wrap(
                format!("· v{held} → v{next}"),
                egui::FontId::proportional(ui::CAPTION_PT),
                theme::text::dim(),
            )
        });
        let hit = egui::Rect::from_min_size(
            at - egui::vec2(2.0, galley.size().y / 2.0 + 2.0),
            galley.size() + egui::vec2(4.0, 4.0),
        )
        .intersect(egui::Rect::from_x_y_ranges(
            rect.left()..=rect.left() + NAME_W,
            rect.y_range(),
        ));
        let resp = ui
            .interact(
                hit,
                ui.scope_id().with(("kit-update", kit)),
                egui::Sense::click(),
            )
            .on_hover_text(format!("v{next} is waiting — click for what it changes"));
        let p = ui.painter().with_clip_rect(hit);
        p.galley(
            egui::pos2(at.x, at.y - galley.size().y / 2.0),
            galley,
            if resp.hovered() {
                theme::text::strong()
            } else {
                theme::text::dim()
            },
        );
        if resp.clicked() {
            acts.push(Act::KitUpdates);
        }
    }
    let clip = egui::Rect::from_x_y_ranges(rect.left() + NAME_W..=rect.right(), rect.y_range());
    for (i, col) in kit_columns(modes).into_iter().enumerate() {
        let x = mode_x(rect.left(), i, b.scroll_x);
        let cell =
            egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(MODE_W, GROUP_H));
        if !cell.intersects(clip) {
            continue;
        }
        let read = table.kit_mode(kit, col);
        let name = read
            .and_then(|m| km.mode(m))
            .map_or(String::new(), |m| format!("{} →", m.name));
        let hand = col.is_some_and(|c| km.map.contains_key(&c));
        let resp = ui.interact(
            cell.intersect(clip),
            ui.scope_id().with(("kit-map", kit, i)),
            egui::Sense::click(),
        );
        let p = ui.painter().with_clip_rect(clip);
        if resp.hovered() && col.is_some() {
            p.rect_filled(cell.shrink2(egui::vec2(2.0, 3.0)), 4, color::text_a(16));
        }
        p.text(
            egui::pos2(cell.left() + 6.0, cell.center().y),
            egui::Align2::LEFT_CENTER,
            name,
            egui::FontId::proportional(ui::SMALL_PT),
            if hand {
                theme::text::strong()
            } else {
                theme::text::dim()
            },
        );
        if let Some(c) = col {
            let resp = resp.on_hover_text(if hand {
                "Set by hand — click to change"
            } else {
                "Matched by name, else the kit's first mode — click to change"
            });
            if resp.clicked() {
                acts.push(Act::OpenMenu(
                    Menu::KitMap(kit.to_string(), c),
                    cell.left_bottom() + egui::vec2(0.0, 2.0),
                ));
            }
        }
    }
}

/// A kit's variable's row — **inert** (D1038 G's *"a kit's rows are inert"*,
/// §15 D1065): its leaf name dimmed and its usage count, which selects its
/// users, then in each mode column the value it reads there through the mapping.
pub(super) fn kit_var_row(
    ui: &mut egui::Ui,
    doc: &Document,
    v: &Variable,
    modes: &[Mode],
    users: &[NodeId],
    b: &Browser,
    acts: &mut Vec<Act>,
) {
    let table = doc.variables();
    let id = ui.scope_id().with(("kit-var-row", v.id));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(b.inner_w, ROW_H), egui::Sense::hover());
    // The pointer, not the row's response, which the count's and the cells' hit
    // areas lying over it take.
    ui::list_row_ground(ui.painter(), rect, false, ui.rect_contains_pointer(rect));
    let name_rect = egui::Rect::from_min_size(rect.min, egui::vec2(NAME_W, ROW_H));
    let (_, leaf) = var::split_name(&v.name);
    let count = users.len();
    let p = ui.painter();
    let count_galley = p.layout_no_wrap(
        count.to_string(),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
    let count_rect = egui::Rect::from_min_size(
        egui::pos2(
            name_rect.right() - 6.0 - count_galley.size().x,
            rect.center().y - count_galley.size().y / 2.0,
        ),
        count_galley.size(),
    );
    let clip = egui::Rect::from_min_max(
        egui::pos2(rect.left() + INDENT, rect.top()),
        egui::pos2(count_rect.left() - 6.0, rect.bottom()),
    );
    p.with_clip_rect(clip).text(
        egui::pos2(rect.left() + INDENT, rect.center().y),
        egui::Align2::LEFT_CENTER,
        leaf,
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::muted(),
    );
    let count_resp = ui.interact(
        count_rect.expand(3.0),
        id.with("count"),
        egui::Sense::click(),
    );
    ui.painter().text(
        count_rect.left_center(),
        egui::Align2::LEFT_CENTER,
        count.to_string(),
        egui::FontId::proportional(ui::CAPTION_PT),
        if count_resp.hovered() && count > 0 {
            color::text()
        } else {
            theme::text::faint()
        },
    );
    if count > 0 && count_resp.on_hover_text(layers_label(count)).clicked() {
        acts.push(Act::Select(users.to_vec()));
    }
    let clip = egui::Rect::from_x_y_ranges(rect.left() + NAME_W..=rect.right(), rect.y_range());
    for (i, col) in kit_columns(modes).into_iter().enumerate() {
        let x = mode_x(rect.left(), i, b.scroll_x);
        let cell = egui::Rect::from_min_size(egui::pos2(x, rect.top()), egui::vec2(MODE_W, ROW_H));
        if !cell.intersects(clip) {
            continue;
        }
        let Some(value) = table.resolve_opt(v.id, col) else {
            continue;
        };
        draw_cell(
            &ui.painter().with_clip_rect(clip),
            table,
            cell,
            &Cell::from(value),
        );
    }
    let _ = resp.on_hover_text(format!(
        "From {} — edited in the kit, read-only here",
        super::binding::kit_name(doc, v.kit().unwrap_or(""))
    ));
}

/// The sideways bar under the mode columns, past three modes (§15 D1055): 4
/// points tall from the name column's edge to 12 short of the panel's right, 6
/// above its bottom — a 6% track and a 22% thumb as wide as the
/// share of the columns on show, where `scroll_x` puts it. Its thumb drags; the
/// wheel scrolls as before.
pub(super) fn scroll_bar(ctx: &egui::Context, panel: egui::Rect, modes: usize, b: &mut Browser) {
    let track = egui::Rect::from_min_max(
        egui::pos2(panel.left() + PAD + NAME_W, panel.bottom() - 10.0),
        egui::pos2(panel.right() - 12.0, panel.bottom() - 6.0),
    );
    let total = MODE_W * modes as f32;
    let shown = MODE_W * MAX_COLS as f32;
    let max = total - shown;
    let thumb_w = (track.width() * shown / total).max(16.0);
    let room = (track.width() - thumb_w).max(1.0);
    let thumb = egui::Rect::from_min_size(
        egui::pos2(track.left() + room * (b.scroll_x / max), track.top()),
        egui::vec2(thumb_w, track.height()),
    );
    let (pos, pressed, down) = ctx.input(|i| {
        (
            i.pointer.interact_pos(),
            i.pointer.primary_pressed(),
            i.pointer.primary_down(),
        )
    });
    match (b.bar_drag, pos) {
        (None, Some(p)) if pressed && thumb.expand2(egui::vec2(0.0, 5.0)).contains(p) => {
            b.bar_drag = Some((p.x, b.scroll_x));
        }
        (Some((x0, s0)), Some(p)) if down => {
            b.scroll_x = (s0 + (p.x - x0) * max / room).clamp(0.0, max);
        }
        _ if !down => b.bar_drag = None,
        _ => {}
    }
    let p = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("var-browser"),
    ));
    p.rect_filled(track, 2, color::text_a(15));
    let thumb = egui::Rect::from_min_size(
        egui::pos2(track.left() + room * (b.scroll_x / max), track.top()),
        thumb.size(),
    );
    p.rect_filled(thumb, 2, color::text_a(56));
}

/// One of the browser's in-place fields, placed in `r` as `ui.put` places a
/// widget, and **refused as the inspector's fields are** (§15 D1038, D1053):
/// while its text is still the text a refusal answered
/// (`refused`), that text is laid out dim over a dotted underline, the
/// inspector's fields' own layouter and dots (`binding::refusal_galley`,
/// `underline_refusal`), and the sentence above the table says why. A keystroke
/// makes it ordinary text again.
///
/// `r` is the field: [`ui::inline_edit`]'s ground, its text
/// [`ui::INLINE_EDIT_PAD_X`] inside and centred on its height, and
/// [`ui::typing_edge`] while it holds focus. Not `inline_edit` itself, which
/// takes no layouter for the refusal or a hint.
pub(super) fn edit_field(
    ui: &mut egui::Ui,
    r: egui::Rect,
    text: &mut String,
    id: egui::Id,
    pt: f32,
    hint: Option<&str>,
    refused: Option<&str>,
) -> egui::Response {
    let font = egui::FontId::proportional(pt);
    let mut layouter = |ui: &egui::Ui, buf: &dyn egui::TextBuffer, _wrap: f32| {
        let at = (refused == Some(buf.as_str()) && !buf.as_str().is_empty()).then_some(0);
        super::binding::refusal_galley(ui, buf.as_str(), at, &font)
    };
    let mut edit = ui::edit_frame(
        ui,
        &egui::FontId::proportional(pt),
        r.height(),
        ui::INLINE_EDIT_PAD_X,
    )
    .single_line(text)
    .id(id)
    .font(egui::FontId::proportional(pt))
    .layouter(&mut layouter);
    if let Some(h) = hint {
        edit = edit.hint_text(h);
    }
    // **Over the whole of `r`, its text inset and centred** (`ui::edit_frame`):
    // `centered_and_justified` stretches the edit to the box, and the padding,
    // being the edit's, takes a press anywhere in it.
    // **A child that leaves the parent's cursor alone**, not a scope: a scope
    // advances the cursor past what it drew, and a field inside a row the
    // caller had already allocated put the cursor back *above* that row's
    // bottom — the table under a mode being renamed came up five points.
    ui::paint_inline_ground(ui, r);
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(r).layout(
        egui::Layout::centered_and_justified(egui::Direction::TopDown),
    ));
    let out = edit.show(&mut child);
    let at = (refused == Some(text.as_str())).then_some(0);
    super::binding::underline_refusal(ui, &out, at);
    if out.response.response.has_focus() {
        ui::typing_edge(ui, r);
    }
    out.response.response
}
