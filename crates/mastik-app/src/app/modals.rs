//! The modal cards' open state, in one value whose [`Modals::any`] is derived
//! from its fields, so a new modal cannot be left out of `MastikApp::dialog_is_up`.

use mastik_core::NodeId;
use std::path::PathBuf;

/// Every modal card whose open state is a field of its own: each paints an
/// `egui::Modal` with a backdrop and takes `Escape` before any popover. The modals
/// whose state belongs to another owner (a save clash, recovery, page deletion,
/// the script editor's) are asked of that owner in `MastikApp::dialog_is_up`.
#[derive(Default)]
pub(crate) struct Modals {
    /// The Settings modal's staged edits (`crate::settings`); `Some` is the modal open.
    pub(crate) settings: Option<crate::settings::Settings>,
    /// Play asked for, held while its scripts are shown first.
    pub(crate) play_disclosure: Option<crate::modes::player::Owed>,
    /// The prototype's export card, while open (`prototype_export.rs`).
    pub(crate) proto_export: Option<crate::prototype_export::ExportCard>,
    /// Set when the window manager asked to close and there are unsaved edits.
    pub(crate) confirming_close: bool,
    /// The tabs whose close is waiting on the *Unsaved changes* card.
    pub(crate) closing_tabs: Vec<crate::tabs::TabId>,
    /// A set's value the user asked to delete while variants use it, until the
    /// confirmation modal is answered.
    pub(crate) deleting_value: Option<crate::panels::ValueDelete>,
    /// The vendored main *Make local*'s confirmation is asking about.
    pub(crate) making_local: Option<NodeId>,
    /// *Kits used…*, while it is open.
    pub(crate) kits_used: bool,
    /// The kit *Make all local*'s confirmation is asking about.
    pub(crate) making_all_local: Option<String>,
    /// *Stop sharing as kit*'s confirmation: `Some(None)` asks about the open document,
    /// `Some(Some(path))` about a library file from its card.
    pub(crate) unsharing_kit: Option<Option<PathBuf>>,
    /// *Version history…*, while it is open (`crate::versions`).
    pub(crate) versions: bool,
    /// The open shortcut cheatsheet (`crate::cheatsheet`); a modal on either screen.
    pub(crate) cheatsheet: Option<crate::cheatsheet::Cheatsheet>,
    /// The design tokens review, while it is open (`tokens_import.rs`).
    pub(crate) tokens_import: Option<crate::tokens_import::TokensImport>,
    /// The chart import box, while it is open (`crate::data`).
    pub(crate) chart_import: Option<crate::data::import_box::ChartImport>,
    /// *Trace image…*'s card while it is open (`crate::cards::trace`).
    pub(crate) trace: Option<crate::cards::trace::TraceCard>,
    /// *Reduce picture…*'s card, while it is open.
    pub(crate) reduce: Option<crate::pictures::ReduceCard>,
}

impl Modals {
    /// Whether any of them is up. Destructured, so a new field is a compile error
    /// here until it is asked.
    pub(crate) fn any(&self) -> bool {
        let Self {
            settings,
            play_disclosure,
            proto_export,
            confirming_close,
            closing_tabs,
            deleting_value,
            making_local,
            kits_used,
            making_all_local,
            unsharing_kit,
            versions,
            cheatsheet,
            tokens_import,
            chart_import,
            trace,
            reduce,
        } = self;
        settings.is_some()
            || play_disclosure.is_some()
            || proto_export.is_some()
            || *confirming_close
            || !closing_tabs.is_empty()
            || deleting_value.is_some()
            || making_local.is_some()
            || *kits_used
            || making_all_local.is_some()
            || unsharing_kit.is_some()
            || *versions
            || cheatsheet.is_some()
            || tokens_import.is_some()
            || chart_import.is_some()
            || trace.is_some()
            || reduce.is_some()
    }
}

#[cfg(test)]
mod tests {
    use crate::app::MastikApp;

    /// A case's name and how it raises its modal.
    type Case = (&'static str, fn(&mut MastikApp, &egui::Context));

    /// Each `Modals` field alone arms `modal_is_up`; the untouched app is the control.
    /// The fields whose cards need a document fixture of their own (the play
    /// disclosure, prototype export, value delete, tokens, chart import, trace and
    /// reduce cards) are kept named by `Modals::any`'s destructuring and raised by
    /// their own modules' tests. flip: drop `kits_used` from `Modals::any` → fails at
    /// the `kits_used` row
    #[test]
    fn every_modals_field_arms_modal_is_up() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let cases: [Case; 9] = [
            ("settings", |a, ctx| a.toggle_settings(ctx, None)),
            ("confirming_close", |a, _| a.modals.confirming_close = true),
            ("closing_tabs", |a, _| {
                let tab = a.tabs.active.expect("the starter tab");
                a.modals.closing_tabs.push(tab);
            }),
            ("making_local", |a, _| {
                a.modals.making_local = Some(a.session.doc.first_page());
            }),
            ("kits_used", |a, _| a.modals.kits_used = true),
            ("making_all_local", |a, _| {
                a.modals.making_all_local = Some("kit".into());
            }),
            ("unsharing_kit", |a, _| a.modals.unsharing_kit = Some(None)),
            ("versions", |a, _| a.modals.versions = true),
            ("cheatsheet", |a, _| {
                a.open_cheatsheet(crate::cheatsheet::Opened::Editor);
            }),
        ];
        assert!(
            !MastikApp::headless(&ctx).modal_is_up(),
            "the control: a fresh app has no modal"
        );
        for (name, raise) in cases {
            let mut app = MastikApp::headless(&ctx);
            raise(&mut app, &ctx);
            // The two openers, asked of their own fields rather than through `any`.
            assert!(
                app.modals.settings.is_some() || name != "settings",
                "the fixture: Settings opened"
            );
            assert!(
                app.modals.cheatsheet.is_some() || name != "cheatsheet",
                "the fixture: the cheatsheet opened"
            );
            assert!(app.modal_is_up(), "{name} did not arm modal_is_up");
        }
    }
}
