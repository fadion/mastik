//! Data a document reads from outside itself, and the UI that reviews it: the
//! import box, the data window and *Data tables*, and lists made from data.

pub(crate) mod import_box;
pub(crate) mod link;
pub(crate) mod lists;
pub(crate) mod read;
pub(crate) mod tables;
pub(crate) mod window;

/// The chart data chrome's state on `MastikApp`: the data window, the import box,
/// the linked files' watch and read, and the table *Data tables* last showed.
#[derive(Default)]
pub(crate) struct ChartUi {
    /// The chart data window, while it is open on the selected chart.
    pub(crate) data: Option<window::ChartData>,
    /// The table *Data tables* last showed, which it opens on again this session.
    pub(crate) tables_last: Option<mastik_core::list::DataSetId>,
    /// The chart import box, while it is open.
    pub(crate) import: Option<import_box::ChartImport>,
    /// What the watch last saw of the files charts link.
    pub(crate) watch: import_box::ChartWatch,
    /// A chart data file being read on a worker, and what lands it.
    pub(crate) read: Option<read::ChartRead>,
}
