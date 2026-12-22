//! Expression fields: an expression's shown and stored text, the `{` completion
//! list's rows and keys, and the field the List card borrows.

use super::*;

/// What a typed field of prototype mode is for. An action's field is keyed by
/// the layer holding it too: an instance's copy shares its main's action ids,
/// and a draft typed on one must not show in, or commit to, the other.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum DraftKey {
    /// *Set variable*'s value (0), or a row action's *Where* (`usize::MAX`).
    Expr(NodeId, ItemId, usize),
    /// A conditional's branch condition, by its action and [`branch_mark`]: not
    /// by place, so a branch removed, restored or reordered never hands its
    /// draft to another; between empty twins the draft is dropped instead.
    Branch(NodeId, ItemId, u64),
    /// A row action's cell, by its column.
    Cell(NodeId, ItemId, mastik_core::chart::ColumnId),
    /// *Open link*'s address.
    Url(NodeId, ItemId),
    /// A flow's name.
    FlowName(ItemId),
    /// A flow's starting value, by the variable it sets.
    FlowValue(ItemId, VarId),
    /// A snap point's name: the layer, and the point (`None` where it is drawn).
    PointName(NodeId, Option<ItemId>),
    /// A list filter test's value: the list frame, and the test's place.
    ListTest(NodeId, usize),
}

/// What an expression field stores.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum ExprWant {
    /// An expression, of this kind when named.
    Kind(Option<VarKind>),
    /// Literal text when it names no `{…}`, else an expression: a list
    /// filter's value, where `2024-01` and `12` mean what they say.
    LiteralOr,
    /// An expression of any kind, or nothing: *Add row*'s cell, where an empty
    /// field writes an empty cell.
    OrEmpty,
}

/// An expression as its field shows it: each variable and table read by name,
/// a name that is gone left as its id.
pub(crate) fn expr_shown(doc: &Document, e: &Expr) -> String {
    mastik_core::prototype::expr_shown(doc, e, None)
}

/// What was typed into an expression field, as stored
/// ([`mastik_core::prototype::expr_stored`]), the refusal's reason starting with
/// a capital as the field shows it.
pub(crate) fn expr_stored(
    doc: &Document,
    text: &str,
    want: Option<VarKind>,
    reads: Reads,
) -> Result<Expr, (String, Option<std::ops::Range<usize>>)> {
    mastik_core::prototype::expr_stored(doc, text, want, reads)
        .map_err(|(why, at)| (ui::upper_first(&why), at))
}

/// One row of the list an open `{` shows under an expression field.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct AtRow {
    /// The eyebrow it sits under.
    pub(super) group: &'static str,
    pub(super) label: String,
    /// The faint words after it: a table's row count, what a word reads.
    pub(super) note: String,
    /// What replaces the opener and what follows it…
    pub(super) insert: String,
    /// …in braces when this names something whole; else after the same opener,
    /// for the next step's list (a table's rows and columns, a column's totals).
    pub(super) done: bool,
}

/// Where `text` ends naming something for the list under its field: the byte
/// offset of a `{` still open at its end, outside quotes, as `Expr` reads them.
/// The brace is the one way to name a variable or a table, typed or picked.
pub(crate) fn name_opener(text: &str) -> Option<usize> {
    let mut quote = None;
    let mut i = 0;
    while let Some(c) = text[i..].chars().next() {
        let next = i + c.len_utf8();
        i = match quote {
            Some(_) if c == '\\' => next + text[next..].chars().next().map_or(0, char::len_utf8),
            Some(q) if c == q => {
                quote = None;
                next
            }
            Some(_) => next,
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                next
            }
            None if c == '{' => match text[next..].find('}') {
                Some(k) => next + k + 1,
                None => return Some(i),
            },
            None => next,
        };
    }
    None
}

/// What an expression's `text` may be naming after an open `{`
/// ([`name_opener`]): the variables whose names hold what follows it, then
/// (where `reads` takes tables) the tables; after `<table>.`, what the table
/// holds — its row count, its rows, its columns; after a row, its columns;
/// after a column, its totals. None when no brace is open.
pub(crate) fn at_rows(doc: &Document, text: &str, reads: Reads) -> Vec<AtRow> {
    use mastik_core::prototype::expr::{Agg, ROW};
    let Some(at) = name_opener(text) else {
        return Vec::new();
    };
    // Inside a brace only `}` ends the name, so it may hold spaces and symbols.
    let query = text[at + 1..].trim_start();
    let row = |group, label: &str, note: String, insert: String, done| AtRow {
        group,
        label: label.to_owned(),
        note,
        insert,
        done,
    };
    let holds = |name: &str, q: &str| name.to_lowercase().contains(&q.to_lowercase());
    let mut out: Vec<AtRow> = doc
        .variables()
        .iter()
        .filter(|v| holds(&v.name, query))
        .map(|v| row("Variables", &v.name, String::new(), v.name.clone(), true))
        .collect();
    let Reads::Tables(row_table) = reads else {
        out.truncate(AT_LIST_MAX);
        return out;
    };
    let sets = doc.data_sets();
    let count = |n: usize| match n {
        1 => "1 row".to_string(),
        n => format!("{n} rows"),
    };
    // The columns of `t`, each named whole after `head` or opening its totals;
    // only a number column has totals, so a text one is left out of those.
    let columns = |t: &mastik_core::list::DataSet, head: &str, rest: &str, whole: bool| {
        t.table
            .columns
            .iter()
            .filter(|c| holds(&c.name, rest) && (whole || t.table.is_numeric(c.id)))
            .map(|c| {
                let numbers = t.table.is_numeric(c.id);
                let note = match (numbers, whole) {
                    (true, false) => "# · sum min max avg",
                    (true, true) => "#",
                    (false, _) => "Aa",
                };
                let insert = match whole {
                    true => format!("{head}{}", c.name),
                    false => format!("{head}{}.", c.name),
                };
                row("Columns", &c.name, note.into(), insert, whole)
            })
            .collect::<Vec<_>>()
    };
    // `row.` and `<table>.` with what follows them.
    let row_set = row_table.and_then(|r| sets.iter().find(|d| d.id == r));
    if let (Some(t), Some(rest)) = (row_set, query.strip_prefix("row.")) {
        return columns(t, "row.", rest, true);
    }
    if let Some((t, rest)) = sets.iter().find_map(|t| {
        let rest = query.strip_prefix(t.name.as_str())?.strip_prefix('.')?;
        Some((t, rest))
    }) {
        let head = format!("{}.", t.name);
        // After a column: its totals.
        if let Some((c, q)) = rest.rsplit_once('.')
            && let Some(column) = t.table.columns.iter().find(|x| x.name == c)
        {
            if !t.table.is_numeric(column.id) {
                return Vec::new();
            }
            return Agg::ALL
                .iter()
                .filter(|a| a.word().starts_with(q))
                .map(|a| {
                    let insert = format!("{head}{c}.{}", a.word());
                    row("Totals", a.word(), String::new(), insert, true)
                })
                .collect();
        }
        // After a row: its columns.
        if let Some((sel, q)) = rest.split_once('.') {
            let ok = matches!(sel, "opened" | "first" | "last")
                || sel.parse::<u32>().is_ok_and(|n| n >= 1);
            return match ok {
                true => columns(t, &format!("{head}{sel}."), q, true),
                false => Vec::new(),
            };
        }
        let n = t.table.rows.len();
        let mut words = vec![
            row(
                "Rows",
                "rows",
                format!("{} · how many rows", count(n)),
                format!("{head}rows"),
                true,
            ),
            row(
                "Rows",
                "opened",
                "the opened row".into(),
                format!("{head}opened."),
                false,
            ),
            row(
                "Rows",
                "first",
                "row 1".into(),
                format!("{head}first."),
                false,
            ),
            row(
                "Rows",
                "last",
                format!("row {}", n.max(1)),
                format!("{head}last."),
                false,
            ),
        ];
        if let Ok(k) = rest.parse::<u32>()
            && k >= 1
        {
            words.push(row(
                "Rows",
                rest,
                format!("row {k}"),
                format!("{head}{k}."),
                false,
            ));
        }
        words.retain(|w| w.label.starts_with(rest));
        words.extend(columns(t, &head, rest, false));
        words.truncate(AT_LIST_MAX);
        return words;
    }
    if row_set.is_some() && holds(ROW, query) {
        out.push(row(
            "Tables",
            ROW,
            "the row acted on".into(),
            "row.".into(),
            false,
        ));
    }
    out.extend(sets.iter().filter(|t| holds(&t.name, query)).map(|t| {
        row(
            "Tables",
            &t.name,
            count(t.table.rows.len()),
            format!("{}.", t.name),
            false,
        )
    }));
    out.truncate(AT_LIST_MAX);
    out
}

/// `text` once `row` is picked from its list: the open brace and what follows
/// it become `{name}`, or, for a step that names nothing whole yet (a table, a
/// row, a column before its total), the brace left open on that step, so the
/// next step's list opens.
pub(super) fn picked(text: &str, row: &AtRow) -> String {
    let head = &text[..name_opener(text).unwrap_or(text.len())];
    match row.done {
        true => format!("{head}{{{}}}", row.insert),
        false => format!("{head}{{{}", row.insert),
    }
}

/// The most variables the list an open `{` shows in an expression.
pub(super) const AT_LIST_MAX: usize = 12;
impl MastikApp {
    /// An expression's field: the source with variables by name, refused (kept,
    /// ringed, the reason under it) when it does not read. Answers what to store
    /// once it commits.
    pub(crate) fn expr_field(
        &mut self,
        ui: &mut egui::Ui,
        key: DraftKey,
        e: &Expr,
        w: f32,
        want: ExprWant,
        reads: Reads,
    ) -> Option<Expr> {
        let empty_ok = want == ExprWant::OrEmpty;
        let (want, literal) = match want {
            ExprWant::Kind(k) => (k, false),
            ExprWant::LiteralOr => (None, true),
            ExprWant::OrEmpty => (None, false),
        };
        let shown = mastik_core::prototype::expr_shown(&self.session.doc, e, reads.row());
        let ctx = ui.ctx().clone();
        let live = ui::Draft::live(&mut self.proto.draft, &ctx, key);
        let refused = live.as_ref().and_then(|d| d.refused.clone());
        let mut text = live.map_or(shown.clone(), |d| d.text.clone());
        // An open `{` asks for a variable or a table: while the field holds one
        // being named, its keys move through the list under it rather than commit.
        let at_id = ui.scope_id().with(("expr-at", key));
        let (pick_key, pressed_in) = self.at_list_keys(ui, at_id, &text, reads);
        let hint = match (literal, reads) {
            (true, _) => "A value, or { to pick a variable",
            (false, Reads::Vars) => {
                "An expression, such as {count} + 1 or fixed({price}, 2); { picks a variable"
            }
            (false, Reads::Tables(_)) => {
                "An expression, such as {count} + 1 or fixed({price}, 2); { picks a name"
            }
        };
        let (resp, text_left) = ui::refusable_field_at(
            ui,
            egui::vec2(w, ui::CONTROL_H),
            &mut text,
            hint,
            refused.as_deref(),
        );
        // A narrow field cuts its hint short, so an empty field's tooltip is the hint.
        let resp = match text.is_empty() {
            true => resp.on_hover_text(hint),
            false => resp,
        };
        if refused.is_some()
            && let Some((k, at)) = &self.proto.expr_fault
            && *k == key
        {
            ui::field_underline(ui, &resp, ui::CONTROL_H, &text, at.clone(), text_left);
        }
        // A press on the list keeps the field's focus and its draft.
        if pressed_in && resp.lost_focus() {
            resp.request_focus();
            return None;
        }
        if let Some(row) = self.at_list(ui, at_id, &resp, &text, pick_key, reads) {
            let next = picked(&text, &row);
            let mut state = egui::TextEdit::load_state(&ctx, resp.id).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(egui::text::CCursorRange::one(
                    egui::text::CCursor::new(next.chars().count()),
                )));
            state.store(&ctx, resp.id);
            resp.request_focus();
            self.proto.draft = Some(ui::Draft::new(&ctx, key, next));
            return None;
        }
        let typed = ui::Draft::follow(&mut self.proto.draft, &resp, key, &text)?;
        if typed == shown {
            return None;
        }
        if (literal && mastik_core::prototype::expr::var_tokens(&typed).is_empty())
            || (empty_ok && typed.trim().is_empty())
        {
            self.proto.expr_fault = None;
            return Some(Expr(typed));
        }
        match expr_stored(&self.session.doc, &typed, want, reads) {
            Ok(e) => {
                self.proto.expr_fault = None;
                Some(e)
            }
            Err((why, at)) => {
                self.proto.expr_fault = at.map(|at| (key, at));
                self.proto.draft = Some(ui::Draft::new(&ctx, key, typed).refuse(why));
                None
            }
        }
    }

    /// Before an expression field draws: while its `text` names a variable after
    /// an open `{` and the field held focus last pass, take the arrows, Enter and Tab
    /// for the list. Answers the variable Enter or Tab picked, and whether the
    /// pointer pressed on the list this pass.
    pub(super) fn at_list_keys(
        &self,
        ui: &egui::Ui,
        at_id: egui::Id,
        text: &str,
        reads: Reads,
    ) -> (Option<AtRow>, bool) {
        let shown: Option<(Vec<AtRow>, egui::Rect, egui::Id)> = ui
            .ctx()
            .data(|d| d.get_temp::<(egui::Rect, egui::Id)>(at_id))
            .map(|(r, f)| (at_rows(&self.session.doc, text, reads), r, f));
        let Some((names, list, field)) = shown else {
            return (None, false);
        };
        // An `Escape` the list took closes it in `at_list`; no key is the list's.
        if names.is_empty()
            || !ui.ctx().memory(|m| m.has_focus(field))
            || ui::popup_escaped(ui.ctx())
        {
            return (None, false);
        }
        let pressed_in = ui.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| list.contains(p))
        });
        let hi_id = at_id.with("hi");
        let mut hi: usize = ui.ctx().data(|d| d.get_temp(hi_id)).unwrap_or(0);
        let (down, up, enter) = ui.input_mut(|i| {
            (
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowDown),
                i.consume_key(egui::Modifiers::NONE, egui::Key::ArrowUp),
                i.consume_key(egui::Modifiers::NONE, egui::Key::Enter)
                    || i.consume_key(egui::Modifiers::NONE, egui::Key::Tab),
            )
        });
        if down {
            hi = (hi + 1) % names.len();
        }
        if up {
            hi = (hi + names.len() - 1) % names.len();
        }
        hi = hi.min(names.len() - 1);
        ui.ctx().data_mut(|d| d.insert_temp(hi_id, hi));
        (enter.then(|| names[hi].clone()), pressed_in)
    }

    /// The list an open `{` shows under the expression field `resp`, its highlighted
    /// row lit, each group under its eyebrow; answers the row clicked, or
    /// `picked` by Enter or Tab. `Escape` closes the list alone, the field keeping
    /// its focus and text, until the text changes.
    pub(super) fn at_list(
        &self,
        ui: &egui::Ui,
        at_id: egui::Id,
        resp: &egui::Response,
        text: &str,
        picked: Option<AtRow>,
        reads: Reads,
    ) -> Option<AtRow> {
        let ctx = ui.ctx();
        let names = at_rows(&self.session.doc, text, reads);
        let dismissed_id = at_id.with("dismissed");
        let was_shown = ctx
            .data(|d| d.get_temp::<(egui::Rect, egui::Id)>(at_id))
            .is_some();
        if was_shown && ui::popup_escaped(ctx) {
            ctx.data_mut(|d| d.insert_temp(dismissed_id, text.to_string()));
        }
        let dismissed = ctx
            .data(|d| d.get_temp::<String>(dismissed_id))
            .is_some_and(|t| t == text && resp.has_focus());
        if !dismissed {
            ctx.data_mut(|d| d.remove::<String>(dismissed_id));
        }
        if names.is_empty() || !resp.has_focus() || dismissed {
            ctx.data_mut(|d| d.remove::<(egui::Rect, egui::Id)>(at_id));
            return picked;
        }
        // While the list shows, `Escape` and `Tab` are its: egui neither drops the
        // field's focus on the one nor moves it on the other, and the surface's
        // ring leaves `Tab` with the field. Next frame's `Escape` is claimed at
        // the end, only when no row was picked.
        ui::keep_tab(ctx, resp.id);
        ctx.memory_mut(|m| {
            m.set_focus_lock_filter(
                resp.id,
                egui::EventFilter {
                    tab: true,
                    horizontal_arrows: true,
                    vertical_arrows: true,
                    escape: true,
                },
            );
        });
        let hi: usize = ui.ctx().data(|d| d.get_temp(at_id.with("hi"))).unwrap_or(0);
        let mut clicked = None;
        let shown = egui::Popup::new(at_id, ui.ctx().clone(), resp.rect, ui.layer_id())
            .kind(egui::PopupKind::Menu)
            .layout(egui::Layout::top_down_justified(egui::Align::Min))
            .style(egui::containers::menu::menu_style)
            .open(true)
            .align(egui::RectAlign::BOTTOM_START)
            .gap(ui::MENU_GAP)
            .show(|ui| {
                ui::popup_rows(ui);
                ui.set_width(resp.rect.width());
                let mut group = None;
                for (i, n) in names.iter().enumerate() {
                    if group != Some(n.group) {
                        ui::menu_eyebrow(ui, n.group);
                        group = Some(n.group);
                    }
                    let mut row = ui::MenuRow::new("", &n.label).highlight(i == hi);
                    if !n.note.is_empty() {
                        row = row.note(&n.note);
                    }
                    if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() {
                        clicked = Some(n.clone());
                    }
                }
            });
        if let Some(s) = shown {
            ui.ctx()
                .data_mut(|d| d.insert_temp(at_id, (s.response.rect, resp.id)));
        }
        let chosen = picked.or(clicked);
        if chosen.is_none() {
            ui::keep_escape(ctx);
        }
        chosen
    }
}
