//! The browser's *Styles* tab: a group per card, a group per slash path inside
//! it, each style's row, and the keys their folds are kept under.

use super::*;

/// The document's own styles of `slot` under group `path`'s header — what its
/// menu deletes and selects the users of; a subgroup's rows are its own header's.
pub(super) fn style_group_members(doc: &Document, slot: StyleSlot, path: &str) -> Vec<StyleId> {
    doc.styles()
        .of_slot(slot)
        .filter(|s| s.origin.is_none() && in_group(&s.name, path))
        .map(|s| s.id)
        .collect()
}

/// The key a slot's collapse is kept under, apart from every variable group's
/// path by a leading `\u{1}` — and a kit's by its id after it.
fn slot_key(kit: Option<&str>, slot: StyleSlot) -> String {
    match kit {
        None => format!("\u{1}{}", slot.title()),
        Some(k) => format!("\u{1}{k}\u{1}{}", slot.title()),
    }
}

/// The key a style group's collapse is kept under, inside its slot's.
pub(super) fn style_group_key(kit: Option<&str>, slot: StyleSlot, path: &str) -> String {
    format!("{}\u{1}{path}", slot_key(kit, slot))
}

/// Every style group's key — what `Alt`+click folds or opens at once.
pub(super) fn style_group_keys(doc: &Document) -> HashSet<String> {
    doc.styles()
        .iter()
        .filter_map(|s| {
            let (group, _) = var::split_name(&s.name);
            (!group.is_empty()).then(|| style_group_key(s.kit(), s.slot(), group))
        })
        .collect()
}

/// The *Styles* tab (§15 D1063): one group per card, in the inspector's
/// order, each row a preview, the style's whole name and its usage count; a
/// right-click or a double-click opens *Rename*, *Edit*, *Select*, *Delete*.
/// *In selection* keeps the styles the selection uses, a group's count reading
/// *1 of 4*, and a group with none of them drops out.
pub(super) fn styles_tab(
    ui: &mut egui::Ui,
    doc: &Document,
    users: &BTreeMap<StyleId, Vec<NodeId>>,
    picked: Option<&HashSet<StyleId>>,
    query: &str,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    // The document's own by card, then each kit's by card under the kit's
    // header — *kit groups last* (§15 D1065).
    let mut kits: Vec<(String, &str)> = doc
        .styles()
        .iter()
        .filter_map(|s| s.kit())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .map(|k| (super::binding::kit_name(doc, k), k))
        .collect();
    kits.sort();
    let owners: Vec<Option<&str>> = std::iter::once(None)
        .chain(kits.iter().map(|(_, k)| Some(*k)))
        .collect();
    let groups: Vec<(Option<&str>, StyleSlot, Vec<&Style>, usize)> = owners
        .into_iter()
        .flat_map(|kit| StyleSlot::ALL.into_iter().map(move |slot| (kit, slot)))
        .map(|(kit, slot)| {
            let all: Vec<&Style> = doc
                .styles()
                .of_slot(slot)
                .filter(|s| s.kit() == kit)
                .collect();
            let total = all.len();
            let mut shown: Vec<&Style> = all
                .into_iter()
                .filter(|s| query.is_empty() || s.name.to_lowercase().contains(query))
                .filter(|s| picked.is_none_or(|p| p.contains(&s.id)))
                .collect();
            shown.sort_by(|a, b| a.name.cmp(&b.name));
            (kit, slot, shown, total)
        })
        .filter(|(_, _, shown, _)| !shown.is_empty())
        .collect();
    if groups.is_empty() {
        empty(
            ui,
            "No styles match",
            if b.in_selection {
                "Turn off In selection to see them all."
            } else if b.unused {
                "Turn off Unused to see them all."
            } else {
                "Try another name."
            },
        );
        return;
    }
    egui::ScrollArea::vertical()
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let mut header: Option<&str> = None;
            for (kit, slot, shown, total) in groups {
                if let Some(k) = kit
                    && header != Some(k)
                {
                    header = Some(k);
                    ui.add_space(6.0);
                    super::binding::kit_header(ui, &super::binding::kit_name(doc, k), b.inner_w);
                }
                let key = slot_key(kit, slot);
                let open = !b.collapsed.contains(&key) || !query.is_empty();
                ui.add_space(2.0);
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(b.inner_w, GROUP_H), egui::Sense::click());
                let p = ui.painter();
                ui::list_row_ground(p, rect, false, resp.hovered());
                let count = if picked.is_some() {
                    format!("{} of {total}", shown.len())
                } else {
                    total.to_string()
                };
                let row = ui::FoldRow {
                    open: Some(open),
                    glyph: None,
                    name: slot.title(),
                    name_pt: ui::SMALL_PT,
                    name_ink: color::text(),
                    count: Some(&count),
                    tail: None,
                };
                ui::paint_fold_row(p, rect, LEAD, &row, resp.hovered());
                if resp.clicked() {
                    acts.push(Act::Toggle(key));
                }
                if !open {
                    continue;
                }
                // Then the slot's own groups, by the slash path in the names:
                // the top level first, with no header, then each group's.
                let mut groups: BTreeMap<&str, (Vec<&Style>, usize)> = BTreeMap::new();
                for s in doc.styles().of_slot(slot).filter(|s| s.kit() == kit) {
                    groups.entry(var::split_name(&s.name).0).or_default().1 += 1;
                }
                for s in shown {
                    groups
                        .entry(var::split_name(&s.name).0)
                        .or_default()
                        .0
                        .push(s);
                }
                for (path, (rows, total)) in groups {
                    if rows.is_empty() {
                        continue;
                    }
                    let depth = if path.is_empty() {
                        0.0
                    } else {
                        let g = StyleGroupRow {
                            kit,
                            slot,
                            path,
                            shown: rows.len(),
                            total,
                            filtered: picked.is_some(),
                        };
                        if !style_group_row(ui, &g, b, acts) {
                            continue;
                        }
                        GROUP_STEP
                    };
                    for s in rows {
                        let count = users.get(&s.id).map_or(0, Vec::len);
                        style_row(ui, doc, s, count, depth, b, acts);
                    }
                }
            }
            ui::keep_focus_in_view(ui);
        });
}

/// How far a style group sits in from its slot, and its rows with it.
const GROUP_STEP: f32 = 14.0;

/// A style group's header, as drawn.
struct StyleGroupRow<'a> {
    kit: Option<&'a str>,
    slot: StyleSlot,
    path: &'a str,
    shown: usize,
    total: usize,
    filtered: bool,
}

/// A style group's header, `GROUP_STEP` in from its slot's: its caret, its path,
/// its count. Double-click renames it, a right-click opens its menu; a kit's
/// folds and nothing else. Answers whether the group is open.
fn style_group_row(
    ui: &mut egui::Ui,
    g: &StyleGroupRow,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) -> bool {
    ui.add_space(2.0);
    let key = style_group_key(g.kit, g.slot, g.path);
    let open = !b.collapsed.contains(&key) || !b.query.trim().is_empty();
    let id = ui.scope_id().with(("style-group", &key));
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(b.inner_w, GROUP_H), egui::Sense::click());
    let left = rect.left() + GROUP_STEP;
    let refused = b.refused.clone();
    if let Some(Edit::StyleGroup { slot, path, text }) = b.edit.as_mut()
        && *slot == g.slot
        && path == g.path
        && g.kit.is_none()
    {
        let r = egui::Rect::from_min_max(
            egui::pos2(left + 20.0, rect.top() + 2.0),
            egui::pos2(rect.right() - 40.0, rect.bottom() - 2.0),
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
            acts.push(Act::StyleGroupName(
                g.slot,
                g.path.to_string(),
                text.clone(),
            ));
        }
        return open;
    }
    // Only the document's own groups open the menu, so a kit's never lights.
    let menu_open = g.kit.is_none()
        && matches!(&b.menu, Some((Menu::StyleGroup(s, p), _)) if *s == g.slot && p == g.path);
    let p = ui.painter();
    ui::list_row_ground(p, rect, menu_open, resp.hovered());
    let count = if g.filtered {
        format!("{} of {}", g.shown, g.total)
    } else {
        g.total.to_string()
    };
    let row = ui::FoldRow {
        open: Some(open),
        glyph: None,
        name: g.path,
        name_pt: ui::SMALL_PT,
        name_ink: color::text(),
        count: Some(&count),
        tail: None,
    };
    let inset = left - rect.left() + LEAD;
    let (cut, _) = ui::paint_fold_row(p, rect, inset, &row, resp.hovered());
    let resp = ui::say_whole_if_cut(resp, cut, g.path);
    if g.kit.is_none() && (ui::double_clicked(ui, &resp) || ui::rename_key(ui, &resp)) {
        acts.push(Act::StartEdit(Edit::StyleGroup {
            slot: g.slot,
            path: g.path.to_string(),
            text: g.path.to_string(),
        }));
    } else if resp.clicked() && ui.input(|i| i.modifiers.alt) {
        acts.push(Act::ToggleAllStyles(key));
    } else if resp.clicked() {
        acts.push(Act::Toggle(key));
    } else if g.kit.is_none()
        && resp.secondary_clicked()
        && let Some(at) = resp.interact_pointer_pos()
    {
        acts.push(Act::OpenMenu(
            Menu::StyleGroup(g.slot, g.path.to_string()),
            at + egui::vec2(6.0, 8.0),
        ));
    }
    open
}

/// One style's row on the *Styles* tab, `depth` in past its slot's: its preview,
/// its name past its group's path, its count. A rename types the whole name.
fn style_row(
    ui: &mut egui::Ui,
    doc: &Document,
    s: &Style,
    count: usize,
    depth: f32,
    b: &mut Browser,
    acts: &mut Vec<Act>,
) {
    let id = ui.scope_id().with(("style-row", s.id));
    let (rect, mut resp) =
        ui.allocate_exact_size(egui::vec2(b.inner_w, ROW_H), egui::Sense::click());
    if !s.description.is_empty() {
        resp = resp.on_hover_text(&s.description);
    }
    let menu_open = matches!(&b.menu, Some((Menu::Style(m), _)) if *m == s.id);
    ui::list_row_ground(ui.painter(), rect, menu_open, resp.hovered());
    let sw = egui::Rect::from_min_size(
        egui::pos2(rect.left() + INDENT + depth, rect.center().y - 7.0),
        egui::vec2(14.0, 14.0),
    );
    crate::panels::styles::paint_preview(ui.painter(), doc, s, sw);
    // A rename's and a description's field share the box past the preview.
    let r = egui::Rect::from_min_max(
        egui::pos2(sw.right() + 6.0, rect.top() + 3.0),
        egui::pos2(rect.right() - 40.0, rect.bottom() - 3.0),
    );
    if describe_row(ui, r, Described::Style(s.id), b, acts) {
        return;
    }
    let refused = b.refused.clone();
    if let Some(Edit::Style { style, text }) = b.edit.as_mut()
        && *style == s.id
    {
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
            acts.push(Act::StyleName(s.id, text.clone()));
        }
        return;
    }
    let p = ui.painter();
    p.text(
        egui::pos2(sw.right() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        var::split_name(&s.name).1,
        egui::FontId::proportional(ui::SMALL_PT),
        theme::text::strong(),
    );
    p.text(
        egui::pos2(rect.right() - 6.0, rect.center().y),
        egui::Align2::RIGHT_CENTER,
        count.to_string(),
        egui::FontId::proportional(ui::CAPTION_PT),
        theme::text::faint(),
    );
    let menu_at = |r: &egui::Response| {
        r.interact_pointer_pos().unwrap_or(rect.left_bottom()) + egui::vec2(6.0, 8.0)
    };
    if ui::double_clicked(ui, &resp) || resp.secondary_clicked() {
        acts.push(Act::OpenMenu(Menu::Style(s.id), menu_at(&resp)));
    }
}
