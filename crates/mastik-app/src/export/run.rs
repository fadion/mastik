//! The export runner: render planned files and write them where they were sent,
//! off the UI thread and in the order asked, with the report a worker hands back.
//! The Export panel starts runs; the CLI's `export --all` and the MCP read the
//! same per-row pictures and refusal counts.

use mastik_core::{NodeId, Operation, Transaction};
use mastik_export::PlannedFile;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// Where a finished export goes.
pub(crate) enum Destination {
    /// One named file.
    File(std::path::PathBuf),
    /// A folder, with one file written into it per plan entry.
    Folder(std::path::PathBuf),
    /// One archive holding the lot.
    Archive(std::path::PathBuf),
}

/// The order export workers write in: the order they were asked for. They render
/// side by side, but each writes only once every earlier one has, so two
/// re-exports on save leave the later save's files, never a mix.
#[derive(Default)]
pub(crate) struct ExportTurns {
    /// The ticket whose turn it is to write.
    now: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    /// The next ticket to hand out.
    next: u64,
}

impl ExportTurns {
    pub(crate) fn ticket(&mut self) -> Turn {
        self.next += 1;
        Turn {
            now: self.now.clone(),
            n: self.next - 1,
        }
    }
}

/// One export's place in [`ExportTurns`]. Dropped, it passes the turn on, after
/// waiting for its own, so a worker that fails early still keeps the order.
pub(crate) struct Turn {
    now: std::sync::Arc<(std::sync::Mutex<u64>, std::sync::Condvar)>,
    n: u64,
}

impl Turn {
    /// Block until every earlier export has written.
    pub(crate) fn wait(&self) {
        let (lock, ready) = &*self.now;
        let mut now = lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        while *now < self.n {
            now = ready
                .wait(now)
                .unwrap_or_else(std::sync::PoisonError::into_inner);
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.wait();
        let (lock, ready) = &*self.now;
        *lock
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = self.n + 1;
        ready.notify_all();
    }
}

/// What an export worker did: the files written, those with no size, how many a
/// folder export replaced, and the first write error. `written` and `failed` both
/// empty means nothing had a size.
pub(crate) struct Delivered {
    pub(crate) written: usize,
    pub(crate) skipped: usize,
    pub(crate) replaced: usize,
    pub(crate) to_folder: bool,
    pub(crate) failed: Option<String>,
    pub(crate) where_: std::path::PathBuf,
    /// The status line's report when the export words its own.
    pub(crate) head: Option<String>,
    /// The file of the document that asked, so a report landing on another tab
    /// names it.
    pub(crate) asker: Option<std::path::PathBuf>,
    /// The one file written by name, which the report shows instead of a count.
    pub(crate) name: Option<String>,
    /// Cancelled before it wrote anything
    /// ([`crate::app::MastikApp::cancel_exports`]).
    pub(crate) cancelled: bool,
    /// The cells of *One file per row* files naming no picture the table or
    /// the document holds, whose layers kept their own.
    pub(crate) missing_pictures: usize,
    /// Those of them whose file was found beside the table but refused
    /// (`data::lists::refused_picture`): not read, rather than not found.
    pub(crate) refused_pictures: usize,
    /// The *One file per row* rows whose text is cut or runs outside its
    /// fixed box ([`mastik_core::list::RowFilled::overflowing`]).
    pub(crate) overflowing_rows: usize,
}

impl Delivered {
    /// Nothing written yet, to `where_`.
    pub(crate) fn empty(where_: std::path::PathBuf) -> Self {
        Self {
            written: 0,
            skipped: 0,
            replaced: 0,
            to_folder: false,
            failed: None,
            where_,
            head: None,
            asker: None,
            name: None,
            cancelled: false,
            missing_pictures: 0,
            refused_pictures: 0,
            overflowing_rows: 0,
        }
    }

    /// An export cancelled before it wrote.
    pub(crate) fn cancelled() -> Self {
        Self {
            cancelled: true,
            ..Self::empty(Default::default())
        }
    }
}

/// An export on its worker, with the flags it shares with it and what the status
/// bar calls it.
pub(crate) struct RunningExport {
    pub(crate) job: crate::infra::job::Job<Delivered>,
    pub(crate) flags: Arc<ExportFlags>,
    pub(crate) label: String,
}

impl RunningExport {
    pub(crate) fn cancelled(&self) -> bool {
        self.flags.cancelled()
    }
}

/// What the UI thread and an export's worker share: the UI sets `cancel`, the
/// worker sets `writing` once it has committed to writing, so quitting knows
/// which cancelled exports it must still wait for.
#[derive(Default)]
pub(crate) struct ExportFlags {
    pub(crate) cancel: AtomicBool,
    pub(crate) writing: AtomicBool,
}

impl ExportFlags {
    pub(crate) fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::SeqCst)
    }

    /// Claim the write: `false` when the export is cancelled, which then writes
    /// nothing. Marked before the check, so a cancel that lands between the two
    /// either stops the write or finds it marked.
    pub(crate) fn begin_write(&self) -> bool {
        self.writing.store(true, Ordering::SeqCst);
        if self.cancelled() {
            self.writing.store(false, Ordering::SeqCst);
            return false;
        }
        true
    }
}

/// How many of the `missing` picture cells (data set, row, column) name a file
/// that is there but was refused, so a report says *not read* for them and *not
/// found* for the rest; the app's export and the CLI's `--all` both ask.
pub(crate) fn refused_count(
    doc: &mastik_core::Document,
    missing: &[(
        mastik_core::list::DataSetId,
        usize,
        mastik_core::chart::ColumnId,
    )],
) -> usize {
    missing
        .iter()
        .filter(|(d, row, col)| {
            doc.data_set(*d).is_some_and(|set| {
                set.table
                    .index_of(*col)
                    .and_then(|i| set.table.rows.get(*row)?.get(i))
                    .is_some_and(|cell| crate::data::lists::refused_picture(set, cell).is_some())
            })
        })
        .count()
}

/// Whether `file` draws a table's rows: one row's file, or a *One PDF* holding
/// a page per row.
pub(crate) fn draws_rows(file: &PlannedFile) -> bool {
    file.row.is_some() || file.spec.rows_as_pages()
}

/// `doc` with the pictures named beside each linked table a per-row file
/// reads, for every row, added and mapped in the table, outside history:
/// the worker's throwaway copy, so a row's photo draws without a list over the
/// table having read it first. The CLI's `export --all` reads them the same way.
pub(crate) fn with_row_pictures(
    mut doc: mastik_core::Document,
    files: &[PlannedFile],
) -> mastik_core::Document {
    let mut sets: Vec<mastik_core::list::DataSetId> = Vec::new();
    for f in files.iter().filter(|f| draws_rows(f)) {
        if let Some(p) = &f.spec.per_row
            && !sets.contains(&p.table)
        {
            sets.push(p.table);
        }
    }
    for id in sets {
        add_row_pictures(&mut doc, id, None);
    }
    doc
}

/// Add to `doc`, outside history, the pictures beside linked table `id`'s file
/// that the cells of row `only` (every row when `None`) name and the table does
/// not map yet, and map them; whether any were added.
fn add_row_pictures(
    doc: &mut mastik_core::Document,
    id: mastik_core::list::DataSetId,
    only: Option<usize>,
) -> bool {
    // A picture that does not apply leaves the cell missing, as before.
    row_pictures(doc, id, only).is_some_and(|tx| doc.apply(&tx).is_ok())
}

/// The transaction [`add_row_pictures`] applies, read without touching `doc`;
/// `None` when nothing is left to add. A cell the table already maps is never
/// read from disk, so a preview over a mapped table costs no file reads.
fn row_pictures(
    doc: &mastik_core::Document,
    id: mastik_core::list::DataSetId,
    only: Option<usize>,
) -> Option<Transaction> {
    let set = doc.data_set(id)?;
    let rows: Vec<usize> = match only {
        None => (0..set.table.rows.len()).collect(),
        Some(row) => vec![row],
    };
    let columns: Vec<_> = set.table.columns.iter().map(|c| c.id).collect();
    let (mut ops, next) = crate::data::lists::set_pictures(doc, set, &columns, &rows)?;
    ops.push(Operation::SetDataSet {
        id,
        set: Some(Box::new(next)),
    });
    Some(Transaction(ops))
}

/// A planned path's file name, folders and all left off.
pub(crate) fn file_name_of(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

/// Render `files` and write them to `destination`, off the UI thread, writing
/// when `turn` comes; nothing is rendered further or written once `cancel` is
/// set.
///
/// A failure stops nothing that has already succeeded, and is reported rather
/// than raised.
pub(crate) fn deliver(
    doc: &mastik_core::Document,
    resolved: &mastik_core::Resolved,
    files: &[PlannedFile],
    destination: Destination,
    turn: &Turn,
    cancel: &ExportFlags,
) -> Delivered {
    let mut rendered: Vec<(String, Vec<u8>)> = Vec::with_capacity(files.len());
    let mut skipped = 0usize;
    // A row, and a cell naming a missing picture, count once however many
    // files read them.
    let mut missing = Vec::new();
    let mut overflowing: Vec<(NodeId, usize)> = Vec::new();
    for f in files {
        if cancel.cancelled() {
            return Delivered::cancelled();
        }
        let (bytes, filled) = mastik_export::plan::render_noted(doc, resolved, f);
        for cell in filled.missing_pictures {
            if !missing.contains(&cell) {
                missing.push(cell);
            }
        }
        for row in filled.overflowing {
            if !overflowing.contains(&(f.node, row)) {
                overflowing.push((f.node, row));
            }
        }
        match bytes {
            Some(bytes) => rendered.push((f.path.clone(), bytes)),
            // The one refusal both writers make: a subject with no bounds at
            // all — an empty group, a layer whose contents are all hidden.
            None => skipped += 1,
        }
    }
    let refused = refused_count(doc, &missing);
    let mut out = Delivered {
        skipped,
        missing_pictures: missing.len() - refused,
        refused_pictures: refused,
        overflowing_rows: overflowing.len(),
        ..Delivered::empty(Default::default())
    };
    if rendered.is_empty() {
        return out;
    }
    // Asked after the wait too: an earlier export can hold the turn a while.
    turn.wait();
    if !cancel.begin_write() {
        return Delivered::cancelled();
    }
    // The folder arm owes a replacement count (§15 D636): a File or Archive was
    // named in a save dialog, but a Folder export can arrive with no dialog
    // (`export_all` takes `prefs.export_dir`, and *Re-export on save* fires it
    // on an autosave), replacing same-named files with a bare `fs::write`.
    match destination {
        Destination::File(path) => {
            out.where_ = path.parent().map(Into::into).unwrap_or_default();
            // As the folder arm does (§15 D656): a name like `icons/close`
            // may carry a folder the save dialog did not create.
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match std::fs::write(&path, &rendered[0].1) {
                Ok(()) => out.written = 1,
                Err(e) => out.failed = Some(e.to_string()),
            }
            out.name = path.file_name().map(|n| n.to_string_lossy().into_owned());
        }
        Destination::Archive(path) => {
            out.where_ = path.parent().map(Into::into).unwrap_or_default();
            let packed =
                mastik_export::plan::zip(&rendered).and_then(|bytes| std::fs::write(&path, bytes));
            match packed {
                Ok(()) => out.written = rendered.len(),
                Err(e) => out.failed = Some(e.to_string()),
            }
        }
        Destination::Folder(dir) => {
            for (name, bytes) in &rendered {
                let path = dir.join(name);
                // The `/` in a name is a folder the user asked for, and it
                // may not exist yet. Created here rather than by the plan,
                // which never touches the filesystem.
                if let Some(parent) = path.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                // Asked before the write: afterwards it always exists.
                let existed = path.exists();
                match std::fs::write(&path, bytes) {
                    Ok(()) => {
                        out.written += 1;
                        if existed {
                            out.replaced += 1;
                        }
                    }
                    Err(e) => out.failed = out.failed.or(Some(e.to_string())),
                }
            }
            out.to_folder = true;
            out.where_ = dir;
            if let [(name, _)] = rendered.as_slice() {
                out.name = Some(file_name_of(name));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::{ExportFormat, ExportScale, ExportSpec, PerRow};
    use mastik_export::PlanOptions;

    /// An export writes only once every export asked before it has written, even
    /// when it finishes rendering first.
    ///
    /// flip: `Turn::wait` returning at once → fails at "held behind the earlier".
    #[test]
    fn exports_write_in_the_order_asked() {
        let mut turns = ExportTurns::default();
        let (first, second, third) = (turns.ticket(), turns.ticket(), turns.ticket());
        let (tx, rx) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            third.wait();
            tx.send(()).unwrap();
        });
        let held = rx.recv_timeout(std::time::Duration::from_millis(200));
        assert!(held.is_err(), "held behind the earlier");
        drop(first);
        drop(second);
        rx.recv().expect("its turn came");
        worker.join().unwrap();
    }

    /// A cell naming a missing picture counts once, though two settings write
    /// a file of its row each.
    ///
    /// flip: `deliver` adding each file's cells without looking for them first
    /// → fails at "counted once".
    #[test]
    fn a_missing_picture_counts_once_across_the_files_reading_it() {
        use mastik_core::NodeKind;
        use mastik_core::chart::{Column, Table};
        use mastik_core::list::DataSet;
        let mut ids = mastik_core::IdSource::new(0xC0E);
        let root = ids.mint();
        let mut doc = mastik_core::Document::new(root);
        let (frame, photo, table) = (ids.mint(), ids.mint(), ids.mint_data_set());
        let mut t = Table::default();
        let id = t.next_column_id();
        t.columns.push(Column {
            id,
            name: "Photo".into(),
        });
        t.rows = vec![vec!["nobody.png".into()]];
        let size = mastik_core::kurbo::Size::new(16.0, 16.0);
        doc.apply(&mastik_core::Transaction(vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size,
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Card".into()),
            },
            Operation::CreateNode {
                id: photo,
                parent: frame,
                index: 0,
                kind: NodeKind::Rect {
                    size,
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: Some("Photo".into()),
            },
            Operation::SetFills {
                id: photo,
                fills: mastik_core::item::keyed_by_position([mastik_core::Fill {
                    brush: mastik_core::image::image_brush(mastik_core::ImageId("seal".into()))
                        .into(),
                    visible: true,
                }]),
            },
            Operation::SetDataSet {
                id: table,
                set: Some(Box::new(DataSet {
                    id: table,
                    name: "People".into(),
                    table: t,
                    source: None,
                    pictures: Vec::new(),
                })),
            },
            Operation::SetExports {
                id: frame,
                exports: mastik_core::item::keyed_by_position([1.0, 2.0].map(|scale| ExportSpec {
                    per_row: Some(PerRow::new(table)),
                    ..ExportSpec::new(ExportFormat::Png, ExportScale::Times(scale))
                })),
            },
        ]))
        .expect("the fixture");
        let res = mastik_core::Resolved::rebuild(&doc);
        let files = mastik_export::plan(&doc, &res, &[frame], PlanOptions::default());
        assert_eq!(files.len(), 2, "fixture: a file per setting");
        let dir = std::env::temp_dir().join(format!("mastik-missing-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut turns = ExportTurns::default();
        let flags = ExportFlags::default();
        let destination = Destination::Folder(dir.clone());
        let out = deliver(&doc, &res, &files, destination, &turns.ticket(), &flags);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(out.missing_pictures, 1, "counted once");
    }

    /// The worker's copy reads the pictures beside a linked table for every row,
    /// past the 200 a list reads, and the table maps them; a *One PDF* file,
    /// which has no row of its own, reads them too, and a preview reads only its
    /// row's, and not a cell the table already maps.
    /// flip: `with_row_pictures` reading `list::MAX_DRAWN` rows → fails at "row 201";
    /// `draws_rows` reading only `row` → fails at "one PDF"; `row_pictures`
    /// not blanking mapped cells → fails at "a mapped cell is not read".
    #[test]
    fn the_worker_reads_every_rows_picture_beside_a_linked_table() {
        use mastik_core::list::DataSet;
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let app = crate::app::MastikApp::headless(&ctx);
        let mut doc = app.session.doc.clone();
        let frame = doc.get(doc.first_page()).expect("the page").children()[0];
        let dir = std::env::temp_dir().join(format!("mastik-row-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = crate::app::rgba_to_png(&[0, 255, 0, 255], (1, 1)).unwrap();
        std::fs::write(dir.join("last.png"), png).unwrap();
        let mut t = mastik_core::chart::Table::default();
        let column = t.next_column_id();
        t.columns.push(mastik_core::chart::Column {
            id: column,
            name: "Photo".into(),
        });
        t.rows = (0..200).map(|_| vec![String::new()]).collect();
        t.rows.push(vec!["last.png".into()]);
        let table = mastik_core::list::DataSetId(mastik_core::NodeId::from_wire("1:77").unwrap());
        doc.apply(&Transaction(vec![Operation::SetDataSet {
            id: table,
            set: Some(Box::new(DataSet {
                id: table,
                name: "Speakers".into(),
                table: t,
                source: Some(mastik_core::chart::DataLink {
                    path: dir.join("speakers.csv").to_string_lossy().into_owned(),
                    size: 0,
                    modified: 0,
                    header: None,
                }),
                pictures: Vec::new(),
            })),
        }]))
        .unwrap();
        let file = PlannedFile {
            node: frame,
            spec: ExportSpec {
                per_row: Some(PerRow::new(table)),
                ..ExportSpec::new(ExportFormat::Png, ExportScale::Times(1.0))
            },
            path: "a.png".into(),
            pixels: None,
            clamped: false,
            row: Some(200),
        };
        // A *One PDF* file is planned with no row of its own.
        let one_pdf = PlannedFile {
            spec: ExportSpec {
                per_row: Some(PerRow {
                    rows_as: mastik_core::export::RowsAs::Pages,
                    ..PerRow::new(table)
                }),
                ..ExportSpec::new(ExportFormat::Pdf, ExportScale::Times(1.0))
            },
            path: "a.pdf".into(),
            row: None,
            ..file.clone()
        };
        let read = with_row_pictures(doc.clone(), &[file]);
        let pdf = with_row_pictures(doc.clone(), &[one_pdf]);
        // The preview reads its one row alone.
        let (mut first, mut last) = (doc.clone(), doc);
        let previews = (
            add_row_pictures(&mut first, table, Some(0)),
            add_row_pictures(&mut last, table, Some(200)),
        );
        // A cell the table now maps is not read again, though its file is there.
        let again = row_pictures(&last, table, Some(200));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(previews, (false, true), "one row's pictures");
        assert!(again.is_none(), "a mapped cell is not read");
        let set = read.data_set(table).expect("the table");
        assert!(set.picture(&read, "last.png").is_some(), "row 201");
        let set = pdf.data_set(table).expect("the table");
        assert!(set.picture(&pdf, "last.png").is_some(), "one PDF");
    }
}
