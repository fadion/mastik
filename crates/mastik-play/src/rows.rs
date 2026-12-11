//! Row actions: *Add row*, *Edit row* and *Delete row* on the played copy's
//! tables, the expressions that read tables, and *When a table changes*.
//!
//! A table edited in play is the copy's: it goes through [`Player::commit`],
//! which brings every list and chart over it along, and never reaches the
//! document, the save or undo. *Restart* puts every table back.

use crate::player::{Notice, Player};
use mastik_core::chart::{MAX_CELL_CHARS, MAX_ROWS, Table};
use mastik_core::list::{self, DataSetId};
use mastik_core::prototype::expr::{self, Ref, TableEnv, Unread};
use mastik_core::prototype::{CellWrite, Expr, ExprError, RowEnd, Trigger, WhichRow};
use mastik_core::variable::Value;
use mastik_core::{ItemId, NodeId, Operation, Transaction, build::subtree_nodes};
use std::collections::BTreeMap;

/// One table in the state card's *Tables*: a table play wrote this run.
#[derive(Clone, Debug, PartialEq)]
pub struct TableRow {
    pub data: DataSetId,
    pub name: String,
    /// How many rows it has in play.
    pub rows: usize,
    /// How many the document's table has.
    pub in_file: usize,
}

/// What play did to the tables and lists this run: the rows it opened, the
/// tables it wrote, and what keeps a held row path on its row.
#[derive(Default)]
pub(crate) struct Played {
    /// The row play opened in each data set, opened again after a live edit:
    /// the edit's own regeneration, or a re-clone, puts every list back on row 1.
    pub(crate) opened: BTreeMap<DataSetId, usize>,
    /// Each table play wrote this run, by a row action or a script, with the document's table as
    /// it was then: the state card's *Tables*, and what a live edit compares
    /// against to keep the played rows.
    pub(crate) tables: BTreeMap<DataSetId, Table>,
    /// How many lists play has made again: a row path made since none was
    /// finds its layer still standing ([`Player::still`]).
    pub(crate) remade: u64,
    /// The rows *Add row* and *Delete row* moved while a row path was held,
    /// each a table and its row inserted (`true`) or removed, so the path
    /// follows its row ([`Player::hold_path`]).
    pub(crate) row_shifts: Vec<(DataSetId, usize, bool)>,
    /// How many row paths are held; the shifts are dropped when none is.
    pub(crate) paths_held: usize,
}

impl Player {
    /// What `e` comes to on the copy, read from a reaction on `holder`, with
    /// `row` the row a row action is on.
    pub(crate) fn eval(
        &self,
        holder: NodeId,
        e: &Expr,
        row: Option<(DataSetId, &[String])>,
    ) -> Result<Value, ExprError> {
        self.with_tables(row, |env| {
            e.eval_with(&|r| match r {
                Ref::Var(v) => self.doc.resolve_var(holder, *v).ok_or(Unread::Missing),
                _ => env.read(r),
            })
        })
    }

    /// `f` on where a table read looks on the copy, with `row` the row a row
    /// action is on.
    fn with_tables<T>(
        &self,
        row: Option<(DataSetId, &[String])>,
        f: impl FnOnce(&TableEnv) -> T,
    ) -> T {
        let opened = |d: DataSetId| self.played.opened.get(&d).copied().unwrap_or(0);
        f(&TableEnv {
            tables: self.doc.data_sets(),
            opened: &opened,
            row,
        })
    }

    /// What `e` writes into a cell, as [`Player::eval`] reads it: a bare cell
    /// read copies the cell as written, since read as a number it would lose
    /// its spelling (`12.50`, `007`); anything else is written as it shows.
    fn cell_text(
        &self,
        holder: NodeId,
        e: &Expr,
        row: Option<(DataSetId, &[String])>,
    ) -> Result<String, ExprError> {
        let v = self.eval(holder, e, row)?;
        Ok(self
            .as_written(e, row)
            .unwrap_or_else(|| expr::format_value(&v)))
    }

    /// The cell `e` reads alone, as written in its table; `None` when `e` is
    /// anything but one cell read.
    pub(crate) fn as_written(
        &self,
        e: &Expr,
        row: Option<(DataSetId, &[String])>,
    ) -> Option<String> {
        e.bare_ref()
            .and_then(|r| self.with_tables(row, |env| env.written(&r).ok()?.map(str::to_owned)))
    }

    fn missing(&mut self, holder: NodeId, action: ItemId) {
        self.notice_once(
            holder,
            action,
            Notice::Missing {
                layer: holder,
                action,
            },
        );
    }

    fn expression(&mut self, holder: NodeId, action: ItemId, error: ExprError) {
        self.notice_once(
            holder,
            action,
            Notice::Expression {
                layer: holder,
                action,
                error,
            },
        );
    }

    /// The cells `cells` write into `row` of `table`, each worked out from
    /// `row` as it was; `{row.…}` reads it when `reads` names its table's id.
    /// `None`, with a notice, when one does not evaluate; a column the table
    /// lacks is passed over.
    fn written(
        &mut self,
        holder: NodeId,
        action: ItemId,
        table: &Table,
        row: &[String],
        reads: Option<DataSetId>,
        cells: &[CellWrite],
    ) -> Option<Vec<String>> {
        let mut out = row.to_vec();
        for c in cells {
            let Some(i) = table.index_of(c.column) else {
                continue;
            };
            let at = reads.map(|set| (set, row));
            match self.cell_text(holder, &c.to, at) {
                Ok(text) => out[i] = text.chars().take(MAX_CELL_CHARS).collect(),
                Err(error) => {
                    self.expression(holder, action, error);
                    return None;
                }
            }
        }
        Some(out)
    }

    /// The row of `set` that `which` names, from a reaction on `holder`.
    /// `None` when there is none: with a notice when the action cannot apply
    /// (*This row* outside a list over the table, a test that does not
    /// evaluate), silently when the table is empty or no row passes the test.
    fn pick(
        &mut self,
        holder: NodeId,
        action: ItemId,
        set: DataSetId,
        which: &WhichRow,
    ) -> Option<usize> {
        let len = self.doc.data_set(set)?.table.rows.len();
        match which {
            WhichRow::This => {
                let at = list::row_at(&self.doc, holder).filter(|(l, ..)| {
                    self.doc
                        .get(*l)
                        .and_then(|n| n.list())
                        .is_some_and(|x| x.data == set)
                });
                match at {
                    Some((_, _, row)) if row < len => Some(row),
                    Some(_) => None,
                    None => {
                        self.missing(holder, action);
                        None
                    }
                }
            }
            WhichRow::Opened => {
                let row = self.played.opened.get(&set).copied().unwrap_or(0);
                (len > 0).then(|| row.min(len - 1))
            }
            WhichRow::FirstWhere { when } => {
                let rows = self.doc.data_set(set)?.table.rows.clone();
                for (i, row) in rows.iter().enumerate() {
                    match self.eval(holder, when, Some((set, row))) {
                        Ok(Value::Boolean(true)) => return Some(i),
                        Ok(Value::Boolean(false)) => {}
                        Ok(_) => {
                            let error = ExprError::Type {
                                at: 0..when.0.len(),
                                msg: "a test comes to true or false".into(),
                            };
                            self.expression(holder, action, error);
                            return None;
                        }
                        Err(error) => {
                            self.expression(holder, action, error);
                            return None;
                        }
                    }
                }
                None
            }
        }
    }

    /// *Add row*: a row at `at` of `set`, its listed cells worked out and the
    /// rest empty. Skipped with a notice on a full table.
    pub(crate) fn add_row(
        &mut self,
        holder: NodeId,
        action: ItemId,
        set: DataSetId,
        at: RowEnd,
        cells: &[CellWrite],
    ) {
        let Some(d) = self.doc.data_set(set).cloned() else {
            return self.missing(holder, action);
        };
        if d.table.rows.len() >= MAX_ROWS {
            return self.notice_once(
                holder,
                action,
                Notice::TableFull {
                    layer: holder,
                    action,
                    table: d.name.clone(),
                },
            );
        }
        let empty = vec![String::new(); d.table.columns.len()];
        let Some(row) = self.written(holder, action, &d.table, &empty, None, cells) else {
            return;
        };
        let mut table = d.table;
        match at {
            RowEnd::End => table.rows.push(row),
            RowEnd::Start => {
                self.shift_rows(set, 0, true);
                table.rows.insert(0, row);
            }
        }
        self.write_table(set, table);
    }

    /// *Edit row*: the listed cells of the row `which` names, each worked out
    /// from the row as it was before the edit.
    pub(crate) fn edit_row(
        &mut self,
        holder: NodeId,
        action: ItemId,
        set: DataSetId,
        which: &WhichRow,
        cells: &[CellWrite],
    ) {
        let Some(d) = self.doc.data_set(set).cloned() else {
            return self.missing(holder, action);
        };
        let Some(i) = self.pick(holder, action, set, which) else {
            return;
        };
        let was = d.table.rows[i].clone();
        let Some(row) = self.written(holder, action, &d.table, &was, Some(set), cells) else {
            return;
        };
        let mut table = d.table;
        table.rows[i] = row;
        self.write_table(set, table);
    }

    /// *Delete row*: the row `which` names.
    pub(crate) fn delete_row(
        &mut self,
        holder: NodeId,
        action: ItemId,
        set: DataSetId,
        which: &WhichRow,
    ) {
        let Some(d) = self.doc.data_set(set).cloned() else {
            return self.missing(holder, action);
        };
        let Some(i) = self.pick(holder, action, set, which) else {
            return;
        };
        let mut table = d.table;
        table.rows.remove(i);
        self.shift_rows(set, i, false);
        self.write_table(set, table);
    }

    /// Note row `at` of `set` inserted (`added`) or removed for the row paths
    /// held, before the write whose reactions may hold more, and keep the
    /// opened row on its record: the next write makes its lists again there.
    /// A deleted opened row leaves the row after it opened.
    fn shift_rows(&mut self, set: DataSetId, at: usize, added: bool) {
        if self.played.paths_held > 0 {
            self.played.row_shifts.push((set, at, added));
        }
        let moved = |o: usize| match added {
            true if at <= o => o + 1,
            false if at < o => o - 1,
            _ => o,
        };
        if let Some(o) = self.played.opened.get_mut(&set) {
            *o = moved(*o);
        }
        let lists: Vec<Operation> = list::lists(&self.doc)
            .into_iter()
            .filter_map(|l| {
                let x = self.doc.get(l)?.list()?;
                (x.data == set && x.rows == list::Rows::Opened && moved(x.opened) != x.opened).then(
                    || Operation::SetList {
                        id: l,
                        list: Some(Box::new(list::List {
                            opened: moved(x.opened),
                            ..x.clone()
                        })),
                    },
                )
            })
            .collect();
        if !lists.is_empty() {
            let _ = self.commit(Transaction(lists));
        }
    }

    /// Give the copy's table `set` the rows of `table`: its lists and charts
    /// follow (`Player::commit`, which also notes the table as played) and
    /// *When a table changes* fires.
    fn write_table(&mut self, set: DataSetId, table: Table) {
        let Some(d) = self.doc.data_set(set).cloned() else {
            return;
        };
        if d.table == table {
            return;
        }
        let tx = Transaction(vec![Operation::SetDataSet {
            id: set,
            set: Some(Box::new(list::DataSet { table, ..d })),
        }]);
        if self.commit(tx).is_ok() {
            self.table_changed(set);
        }
    }

    /// Every *When a table changes* reaction on `set` in the shown frames runs.
    fn table_changed(&mut self, set: DataSetId) {
        let mut fire = Vec::new();
        for frame in self.shown() {
            for id in subtree_nodes(&self.doc, &[frame]) {
                let Some(n) = self.doc.get(id) else { continue };
                for r in n.reactions() {
                    if r.value.trigger == (Trigger::TableChanges { table: set }) {
                        fire.push((id, r.id));
                    }
                }
            }
        }
        for (id, reaction) in fire {
            self.run_reaction(id, reaction, None);
        }
    }

    /// Table `set` of the copy put back as the document has it.
    pub(crate) fn reset_table(&mut self, set: DataSetId) -> bool {
        let Some(table) = self.base.data_set(set).map(|d| d.table.clone()) else {
            return false;
        };
        let changed = self.doc.data_set(set).is_some_and(|d| d.table != table);
        self.write_table(set, table);
        self.played.tables.remove(&set);
        changed
    }

    /// The state card's *Tables*: each table play wrote this run, by a row
    /// action or a script, in the document's order.
    pub fn tables(&self) -> Vec<TableRow> {
        self.doc
            .data_sets()
            .iter()
            .filter(|d| self.played.tables.contains_key(&d.id))
            .map(|d| TableRow {
                data: d.id,
                name: d.name.clone(),
                rows: d.table.rows.len(),
                in_file: self.base.data_set(d.id).map_or(0, |b| b.table.rows.len()),
            })
            .collect()
    }

    /// The tables play changed, as the copy holds them, taken before a
    /// re-clone puts the document's back.
    pub(crate) fn played_tables(&self) -> Vec<(DataSetId, Table)> {
        self.played
            .tables
            .keys()
            .filter_map(|id| Some((*id, self.doc.data_set(*id)?.table.clone())))
            .collect()
    }

    /// After a live edit: each table play changed whose document table is
    /// still the one play started from gets its played rows back (`played`,
    /// taken before a re-clone); one the edit changed is the document's again.
    pub(crate) fn carry_tables(&mut self, played: Vec<(DataSetId, Table)>) {
        for (id, rows) in played {
            let same = self
                .base
                .data_set(id)
                .is_some_and(|b| self.played.tables.get(&id) == Some(&b.table));
            if !same {
                self.played.tables.remove(&id);
                continue;
            }
            if self.doc.data_set(id).is_some_and(|d| d.table != rows)
                && let Some(d) = self.doc.data_set(id).cloned()
            {
                let tx = Transaction(vec![Operation::SetDataSet {
                    id,
                    set: Some(Box::new(list::DataSet { table: rows, ..d })),
                }]);
                // A refusal leaves the document's rows, as a dropped table.
                if self.commit(tx).is_err() {
                    self.played.tables.remove(&id);
                }
            }
        }
    }
}
