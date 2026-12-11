//! What the browser's asks do once it has drawn: each `Act` applied, a typed
//! cell committed, and a refusal kept on its field.

use super::*;

impl MastikApp {
    /// Apply one of the browser's asks.
    pub(super) fn var_act(&mut self, act: Act) {
        let doc = &self.session.doc;
        let table = doc.variables();
        match act {
            Act::StyleName(id, text) => {
                if doc.styles().get(id).is_none() {
                    self.var_edit_done();
                    return;
                }
                match mastik_core::style::rename_ops(doc.styles(), id, &text) {
                    Err(why) => self.var_refuse(why),
                    Ok(ops) => {
                        self.var_edit_done();
                        if !ops.is_empty() {
                            self.session.name_step("Rename style", icon::CURSOR_TEXT);
                            self.commit_edit(Transaction(ops));
                        }
                    }
                }
            }
            Act::EditStyle(id) => self.edit_style(id),
            Act::StyleGroupName(slot, from, to) => {
                let to = to.trim().trim_matches('/').to_string();
                if to == from {
                    self.var_edit_done();
                    return;
                }
                if to.split('/').any(|s| s.trim().is_empty()) && !to.is_empty() {
                    self.var_refuse("A group's name cannot have an empty part.".into());
                    return;
                }
                match sty::rename_group_ops(doc, slot, &from, &to) {
                    Err(clash) => self.var_refuse(format!("{clash} already exists.")),
                    Ok(ops) => {
                        self.var_edit_done();
                        if !ops.is_empty() {
                            self.session.name_step("Rename group", icon::CURSOR_TEXT);
                            self.commit_edit(Transaction(ops));
                        }
                    }
                }
            }
            Act::Describe(of, text) => {
                let op = Operation::SetDescription {
                    of,
                    text: text.trim().to_string(),
                };
                let same = op.changes_nothing(doc);
                self.var_edit_done();
                if !same {
                    self.session.name_step("Description", icon::NOTE);
                    self.commit_edit(Transaction(vec![op]));
                }
            }
            Act::ToggleAllStyles(key) => {
                let all = style_group_keys(doc);
                if let Some(b) = self.vars.browser.as_mut() {
                    match b.collapsed.contains(&key) {
                        true => b.collapsed.retain(|p| !all.contains(p)),
                        false => b.collapsed.extend(all),
                    }
                }
            }
            Act::DeleteStyles(ids, name) => {
                if ids.is_empty() {
                    return;
                }
                // Counted as the browser counts users: a kit's frozen mains are the
                // kit's, never a layer of this document's to report.
                let mut who: Vec<NodeId> = ids
                    .iter()
                    .flat_map(|s| sty::users(doc, *s))
                    .filter(|u| !doc.in_vault(*u))
                    .collect();
                who.sort();
                who.dedup();
                let n = who.len();
                let tx = Transaction(sty::remove_ops(doc, &ids));
                // No confirmation; the status says it, and one undo restores (D1038 (6)).
                self.session.name_step("Delete style", icon::TRASH);
                if self.commit_edit(tx) {
                    self.session.info(match n {
                        0 => format!("Deleted {name}"),
                        1 => format!("Deleted {name}. 1 layer keeps its values."),
                        n => format!("Deleted {name}. {n} layers keep their values."),
                    });
                }
            }
            // The picker rides a node-less slot, so its node is the current
            // page, which the slot never reads (`PaintSlot::VarCell`).
            Act::OpenPicker(var, mode, at) => {
                let root = self.session.page;
                let slot = PaintSlot::VarCell(var, mode);
                match self.doc_now.picker.as_mut() {
                    Some(p) => p.retarget(root, slot),
                    None => self.doc_now.picker = Some(Picker::new(root, slot, at)),
                }
            }
            Act::ToggleAll(path) => {
                // Every group path the table has: each name's every prefix
                // before a `/`, so a nested group closes with its parent.
                let mut all: HashSet<String> = HashSet::new();
                for v in table.iter() {
                    let of = match (v.kit(), table.collection_of(v.id)) {
                        (Some(k), _) => GroupOf::Kit(k),
                        (None, Some(c)) => GroupOf::Own(c.id),
                        (None, None) => continue,
                    };
                    let mut at = 0;
                    while let Some(i) = v.name[at..].find('/') {
                        all.insert(group_key(of, &v.name[..at + i]));
                        at += i + 1;
                    }
                }
                if let Some(b) = self.vars.browser.as_mut() {
                    match b.collapsed.contains(&path) {
                        true => b.collapsed.retain(|p| !all.contains(p)),
                        false => b.collapsed.extend(all),
                    }
                }
            }
            Act::KitMap(kit, mode, to) => {
                let Some(mut km) = table.kits().get(&kit).cloned() else {
                    return;
                };
                match to {
                    Some(m) => km.map.insert(mode, m),
                    None => km.map.remove(&mode),
                };
                self.session.name_step("Kit mode", icon::PACKAGE);
                self.commit_edit(Transaction(vec![Operation::SetKitModes {
                    kit,
                    modes: Some(km),
                }]));
            }
            Act::Toggle(path) => {
                if let Some(b) = self.vars.browser.as_mut()
                    && !b.collapsed.remove(&path)
                {
                    b.collapsed.insert(path);
                }
            }
            Act::StartEdit(edit) => {
                if let Some(b) = self.vars.browser.as_mut() {
                    b.edit = Some(edit);
                    b.edit_focus = true;
                    b.refusal = None;
                    b.refused = None;
                }
            }
            Act::OpenMenu(menu, at) => {
                if let Some(b) = self.vars.browser.as_mut() {
                    b.menu = Some((menu, at));
                    b.move_to = None;
                }
            }
            Act::KitUpdates => self.open_kit_updates(),
            Act::ImportTokens => self.import_tokens_action(),
            Act::ExportTokens => self.export_tokens_action(),
            Act::UnlinkTokens => self.unlink_tokens(),
            Act::LinkedTokens => self.open_linked_tokens(),
            Act::Select(ids) => {
                self.select_on_page(ids);
            }
            Act::BindUses(var, keys) => {
                if let Some(b) = self.vars.browser.as_mut() {
                    b.offer = None;
                    b.bind = None;
                }
                self.bind_other_uses(var, &keys);
            }
            Act::BindReady(var) => {
                if let Some(b) = self.vars.browser.as_mut() {
                    b.offer = None;
                    b.bind = None;
                }
                self.bind_ready_uses(var);
            }
            Act::Reveal(id) => self.select_main(id),
            Act::NewVar(kind) => {
                // Into the collection on show.
                let shown = self.shown_collection();
                let table = self.session.doc.variables();
                let Ok((ops, id)) =
                    var::add_variable_ops(table, &mut self.session.ids, shown, kind, None, None)
                else {
                    return;
                };
                self.session.name_step("New variable", icon::BRACKETS_CURLY);
                if self.commit_edit(Transaction(ops)) {
                    let name = self.session.doc.variables().get(id).map(|v| v.name.clone());
                    if let (Some(b), Some(text)) = (self.vars.browser.as_mut(), name) {
                        b.edit = Some(Edit::Name { var: id, text });
                        b.edit_focus = true;
                    }
                }
            }
            Act::NewMode => {
                // A mode of the collection on show, copying its first.
                let shown = self.shown_collection();
                let Ok((ops, id)) =
                    var::add_mode_ops(&self.session.doc, &mut self.session.ids, shown, None)
                else {
                    return;
                };
                self.session.name_step("New mode", icon::COLUMNS_PLUS_RIGHT);
                if !ops.is_empty() && self.commit_edit(Transaction(ops)) {
                    let name = self
                        .session
                        .doc
                        .variables()
                        .mode(id)
                        .map(|m| m.name.clone());
                    if let (Some(b), Some(text)) = (self.vars.browser.as_mut(), name) {
                        b.edit = Some(Edit::Mode { mode: id, text });
                        b.edit_focus = true;
                    }
                }
            }
            Act::MoveMode(mode, to) => {
                let ops = var::move_mode_ops(doc, mode, to);
                if !ops.is_empty() {
                    self.session.name_step("Move mode", icon::MODE);
                    self.commit_edit(Transaction(ops));
                }
            }
            Act::DuplicateMode(from) => {
                let (Some(index), Some(col)) =
                    (table.mode_index(from), table.collection_of_mode(from))
                else {
                    return;
                };
                let taken: Vec<&str> = col.modes.iter().map(|m| m.name.as_str()).collect();
                let stem = format!("{} copy", col.modes[index].name);
                let name = if taken.contains(&stem.as_str()) {
                    var::numbered_name(&taken, &stem, 2)
                } else {
                    stem
                };
                let id = self.session.ids.mint_mode();
                let ops = var::copy_mode_ops(doc, from, id, &name, index + 1);
                if !ops.is_empty() {
                    self.session.name_step("Duplicate mode", icon::COPY_SIMPLE);
                    self.commit_edit(Transaction(ops));
                }
            }
            Act::Name(id, text) => match var::rename_variable_ops(table, id, &text) {
                Err(why) => self.var_refuse(why),
                Ok(ops) => {
                    self.var_edit_done();
                    if !ops.is_empty() {
                        self.session.name_step("Rename variable", icon::CURSOR_TEXT);
                        self.commit_edit(Transaction(ops));
                    }
                }
            },
            Act::ModeName(id, text) => {
                let text = text.trim().to_string();
                if let Some(why) = var::mode_name_refusal(table, id, &text) {
                    self.var_refuse(why);
                } else {
                    let ops = var::rename_mode_ops(doc, id, &text);
                    self.var_edit_done();
                    if !ops.is_empty() {
                        self.session.name_step("Rename mode", icon::CURSOR_TEXT);
                        self.commit_edit(Transaction(ops));
                    }
                }
            }
            Act::GroupName(collection, from, to) => {
                let to = to.trim().trim_matches('/').to_string();
                if to == from {
                    self.var_edit_done();
                    return;
                }
                if to.split('/').any(|s| s.trim().is_empty()) && !to.is_empty() {
                    self.var_refuse("A group's name cannot have an empty part.".into());
                    return;
                }
                match var::rename_group_ops(doc, collection, &from, &to) {
                    Err(clash) => self.var_refuse(format!("{clash} already exists.")),
                    Ok(ops) => {
                        self.var_edit_done();
                        if !ops.is_empty() {
                            self.session.name_step("Rename group", icon::CURSOR_TEXT);
                            self.commit_edit(Transaction(ops));
                        }
                    }
                }
            }
            Act::Cell(id, mode, text, next) => {
                if self.var_cell(id, mode, text)
                    && let Some(next) = next
                    && let Some(b) = self.vars.browser.as_mut()
                {
                    b.edit = Some(next);
                    b.edit_focus = true;
                }
            }
            Act::Duplicate(id) => {
                let Some(op) = var::duplicate_ops(table, &mut self.session.ids, id) else {
                    return;
                };
                self.session
                    .name_step("Duplicate variable", icon::COPY_SIMPLE);
                self.commit_edit(Transaction(vec![op]));
            }
            // Armed after a right-click's cancel is answered, so the frame it
            // lands on cannot re-arm it.
            Act::ScaleScrub(before) => {
                if !self.gesture_cancelled && self.in_flight.scale_scrub.is_none() {
                    self.in_flight.scale_scrub = Some(before);
                }
            }
            Act::Scale(ask) => {
                // `None` for a number or a kit's variable, whose rows offer it
                // disabled.
                let Some((c, mode, base)) = var::scale_source(table, ask.var) else {
                    return;
                };
                let keep = oklch::scale_subset(ask.steps);
                let ramp = oklch::scale_kept(base, ask.anchor, ask.exact, &keep);
                let span = scale_span(&keep);
                let only = ask.this_mode.then_some(mode);
                let ids = &mut self.session.ids;
                match var::scale_ops(table, ids, c, &ask.name, &ramp, only, Some(ask.var)) {
                    Ok((ops, made, updated)) => {
                        self.session.name_step("Generate scale", icon::SCALE);
                        if self.commit_edit(Transaction(ops)) {
                            let said = var::scale_said(&ask.name, made, &updated, span);
                            self.session.info(said);
                        }
                    }
                    Err(why) => self.session.info(why),
                }
            }
            Act::Delete(ids, label) => {
                let mut layers: Vec<NodeId> =
                    ids.iter().flat_map(|v| var::users(doc, *v)).collect();
                layers.sort();
                layers.dedup();
                // The value the users now hold, named only when every one of them
                // drew the same: each detaches to what it read in its own mode, and
                // two frames in two modes leave two values, so the sentence names
                // a value only in the one-value case. Not for a user styled with
                // it, which takes the style's default-mode value, nor one binding
                // it at an alpha, which keeps the colour at that alpha.
                let plain = |id: &NodeId, v: VarId| {
                    doc.get(*id).is_some_and(|n| {
                        let styled = n.styles().iter().any(|(_, s)| {
                            doc.styles().get(s).is_some_and(|s| s.value.vars().contains(&v))
                        });
                        let faded = n
                            .paint()
                            .fills
                            .iter()
                            .map(|f| &f.brush)
                            .chain(n.paint().strokes.iter().map(|s| &s.brush))
                            .any(|b| {
                                matches!(b, mastik_core::BrushSource::Bound { var, alpha } if *var == v && *alpha < 1.0)
                            });
                        !styled && !faded
                    })
                };
                let value = match ids.as_slice() {
                    [one] if layers.iter().all(|n| plain(n, *one)) => {
                        let mut drawn = layers.iter().filter_map(|n| doc.resolve_var(*n, *one));
                        drawn
                            .next()
                            .filter(|first| drawn.all(|d| d == *first))
                            .map(value_text)
                    }
                    _ => None,
                };
                let tx = Transaction(var::remove_ops(doc, &ids));
                self.session.name_step("Delete variable", icon::TRASH);
                if self.commit_edit(tx) {
                    let n = layers.len();
                    let said = match (n, value) {
                        (0, _) => format!("Deleted {label}"),
                        (1, Some(v)) => format!("Deleted {label}. 1 layer now uses {v} directly."),
                        (n, Some(v)) => {
                            format!("Deleted {label}. {n} layers now use {v} directly.")
                        }
                        (1, None) => format!("Deleted {label}. 1 layer was detached."),
                        (n, None) => format!("Deleted {label}. {n} layers were detached."),
                    };
                    self.session.info(said);
                }
            }
            Act::ShowCollection(c) => {
                let root = collapsed_key(doc);
                self.vars.collection.insert(root, c);
                if let Some(b) = self.vars.browser.as_mut() {
                    b.scroll_x = 0.0;
                }
            }
            Act::NewCollection => {
                let name = var::new_collection_name(table);
                let (id, mode) = (
                    self.session.ids.mint_collection(),
                    self.session.ids.mint_mode(),
                );
                let ops = var::new_collection_ops(id, mode, &name, table.collections().len());
                self.session.name_step("New collection", icon::DATABASE);
                if self.commit_edit(Transaction(ops)) {
                    let root = collapsed_key(&self.session.doc);
                    self.vars.collection.insert(root, id);
                    if let Some(b) = self.vars.browser.as_mut() {
                        b.tab = Tab::Variables;
                        b.edit = Some(Edit::Collection { id, text: name });
                        b.edit_focus = true;
                    }
                }
            }
            Act::CollectionName(id, text) => {
                let text = text.trim().to_string();
                let taken = table
                    .collections()
                    .iter()
                    .any(|c| c.id != id && c.name == text);
                if text.is_empty() {
                    self.var_refuse("A collection needs a name.".into());
                } else if taken {
                    self.var_refuse(format!("{text} already exists."));
                } else {
                    let changed = table.collection(id).is_some_and(|c| c.name != text);
                    self.var_edit_done();
                    if changed {
                        self.session
                            .name_step("Rename collection", icon::CURSOR_TEXT);
                        self.commit_edit(Transaction(vec![Operation::SetCollectionName {
                            id,
                            name: text,
                        }]));
                    }
                }
            }
            Act::DuplicateCollection(c) => {
                let Some(col) = table.collection(c) else {
                    return;
                };
                let taken: Vec<&str> = table
                    .collections()
                    .iter()
                    .map(|c| c.name.as_str())
                    .collect();
                let name = var::copy_name(&taken, &col.name);
                let ops = var::duplicate_collection_ops(doc, c, &name, &mut self.session.ids);
                if !ops.is_empty() {
                    self.session
                        .name_step("Duplicate collection", icon::COPY_SIMPLE);
                    self.commit_edit(Transaction(ops));
                }
            }
            Act::DeleteCollection(c) => {
                let name = table
                    .collection(c)
                    .map(|c| c.name.clone())
                    .unwrap_or_default();
                let (_, layers, _) = var::collection_reach(doc, c);
                let ops = var::remove_collection_ops(doc, c);
                if ops.is_empty() {
                    return;
                }
                self.session.name_step("Delete collection", icon::TRASH);
                if self.commit_edit(Transaction(ops)) {
                    self.session.info(match layers {
                        0 => format!("Deleted {name}"),
                        1 => format!("Deleted {name}. 1 layer keeps its values."),
                        n => format!("Deleted {name}. {n} layers keep their values."),
                    });
                }
            }
            Act::ByWidth(c, on) => match var::by_width_ops(doc, c, on) {
                Err(why) => self.session.info(why),
                Ok(ops) if ops.is_empty() => {}
                Ok(ops) => {
                    // Unticking sets each frame that picked by width to the mode
                    // it drew; say how many, since the frames now carry a pin.
                    let pinned = ops
                        .iter()
                        .filter(|op| matches!(op, Operation::SetModes { .. }))
                        .count();
                    self.session.name_step("Pick mode by width", icon::DEVICES);
                    if self.commit_edit(Transaction(ops)) && pinned > 0 {
                        self.session.info(match pinned {
                            1 => "1 frame keeps the mode it drew".to_string(),
                            n => format!("{n} frames keep the mode they drew"),
                        });
                    }
                }
            },
            Act::Breakpoint(m, width) => match var::breakpoint_ops(doc, m, width) {
                Err(why) => self.var_refuse(why),
                Ok(ops) => {
                    if !ops.is_empty() {
                        self.session.name_step("Breakpoint", icon::DEVICES);
                        self.commit_edit(Transaction(ops));
                    }
                }
            },
            Act::MoveTo(v, to) => {
                let planned = match to {
                    Some(c) => var::move_ops(doc, &[v], c).map(|ops| (ops, c)),
                    None => Ok(var::move_to_new_collection_ops(
                        doc,
                        &mut self.session.ids,
                        &[v],
                    )),
                };
                match planned {
                    Err(why) => self.session.info(why),
                    Ok((ops, target)) => {
                        self.session.name_step("Move variable", icon::DATABASE);
                        if self.commit_edit(Transaction(ops)) {
                            let root = collapsed_key(&self.session.doc);
                            self.vars.collection.insert(root, target);
                        }
                    }
                }
            }
            Act::Scope(v, scope) => {
                // Each layer counted once, however many families it loses.
                let dropped = var::users_by_field(doc, v)
                    .into_iter()
                    .filter(|(f, _)| var::scope_drops(scope, *f))
                    .flat_map(|(_, ids)| ids)
                    .collect::<std::collections::BTreeSet<_>>()
                    .len();
                if let Some(held) = var::scope_held_by(doc, v, scope) {
                    let name = |id| table.get(id).map_or("", |v| v.name.as_str());
                    self.session.info(format!(
                        "{} reads {} from another collection, so its words cannot change.",
                        name(held),
                        name(v)
                    ));
                    return;
                }
                let ops = var::scope_ops(doc, v, scope);
                if ops.is_empty() {
                    return;
                }
                self.session.name_step("Scope", icon::TARGET);
                if self.commit_edit(Transaction(ops)) && dropped > 0 {
                    self.session.info(match dropped {
                        1 => "1 layer was detached.".to_string(),
                        n => format!("{n} layers were detached."),
                    });
                }
            }
            Act::DeleteMode(mode) => {
                let name = table.mode(mode).map(|m| m.name.clone()).unwrap_or_default();
                let tx = Transaction(var::remove_mode_ops(doc, mode));
                self.session.name_step("Delete mode", icon::TRASH);
                if self.commit_edit(tx) {
                    self.session.info(format!("Deleted mode “{name}”"));
                }
            }
        }
    }

    /// Commit a typed cell, or answer why not. Whether it landed.
    pub(super) fn var_cell(&mut self, id: VarId, mode: ModeId, text: String) -> bool {
        let table = self.session.doc.variables();
        let Some(v) = table.get(id) else { return false };
        // A string of flex words takes only those words, read as the word.
        let words = var::flex_words(v);
        let parsed = match parse_cell(table, v, mode, &text) {
            Ok(Cell::String(s)) if !words.is_empty() => words
                .iter()
                .find(|w| {
                    w.eq_ignore_ascii_case(s.trim())
                        || mastik_core::container::FlexDirection::from_word(&s)
                            .is_some_and(|d| d.word() == **w)
                        || mastik_core::container::FlexWrap::from_word(&s)
                            .is_some_and(|x| x.word() == **w)
                })
                .map(|w| Cell::String(w.to_string()))
                .ok_or_else(|| format!("{} holds {}.", v.name, words.join(", "))),
            other => other,
        };
        let ops = match parsed.and_then(|cell| var::set_cell_ops(table, id, mode, cell)) {
            Ok(ops) => ops,
            Err(why) => {
                self.var_refuse(why);
                return false;
            }
        };
        self.var_edit_done();
        if ops.is_empty() {
            return true;
        }
        self.session
            .name_step("Variable value", icon::BRACKETS_CURLY);
        self.commit_edit(Transaction(ops))
    }

    pub(super) fn var_refuse(&mut self, why: String) {
        if let Some(b) = self.vars.browser.as_mut() {
            b.refusal = Some(why);
            b.refused = b.edit.as_ref().map(|e| e.text().to_owned());
            b.edit_focus = true;
        }
    }

    pub(super) fn var_edit_done(&mut self) {
        if let Some(b) = self.vars.browser.as_mut() {
            b.edit = None;
            b.refusal = None;
            b.refused = None;
        }
    }
}
