//! The document menu (§5.3e): the caret beside the document's name, with the
//! document's own verbs, its *Export ▸* list, and the kit rows.

use crate::app::{MastikApp, TOP_GAP, TopMenu};
use crate::kits::{ICON_PACK_TIP, MAKE_KIT_TIP};
use crate::menu::Item;
use crate::theme::{self, icon};
use eframe::egui;

/// The document menu's width.
const MENU_W: f32 = 232.0;

/// The document menu's area id, which its *Export ▸* list hangs from.
const DOC_MENU: &str = "document-menu";

/// A row of the document menu's *Export ▸* list, in its order: the files other
/// tools open, then the frames as images, then the tokens.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum DocExport {
    Pdf,
    Penpot,
    Sketch,
    Frames,
    FramesAllPages,
    Layers,
    Tokens,
}

impl DocExport {
    pub(crate) const ALL: [DocExport; 7] = [
        DocExport::Pdf,
        DocExport::Penpot,
        DocExport::Sketch,
        DocExport::Frames,
        DocExport::FramesAllPages,
        DocExport::Layers,
        DocExport::Tokens,
    ];

    /// The row's words: the menu's *Export* says the verb, so the row names what.
    pub(crate) fn label(self) -> &'static str {
        match self {
            DocExport::Pdf => "Frames as one PDF…",
            DocExport::Penpot => "Penpot file…",
            DocExport::Sketch => "Sketch file…",
            DocExport::Frames => "All frames…",
            DocExport::FramesAllPages => "Frames, all pages…",
            DocExport::Layers => "Layers set to export",
            DocExport::Tokens => "Tokens…",
        }
    }

    /// Whether a hairline separates this row from the one above.
    fn after_sep(self) -> bool {
        matches!(self, DocExport::Frames | DocExport::Tokens)
    }

    /// Why the row cannot run, shown dimmed with it; `None` when it can.
    /// `page_frames` is whether the page in front has a frame to export, and
    /// `any_exports` whether *Export all* would take a layer. *Frames, all
    /// pages…* is never dimmed, as on the canvas menu: it reads every page and
    /// says so itself when none has a frame.
    pub(crate) fn refusal(self, page_frames: bool, any_exports: bool) -> Option<&'static str> {
        match self {
            DocExport::Pdf | DocExport::Frames => {
                (!page_frames).then_some("No frames on the canvas")
            }
            DocExport::Layers => {
                (!any_exports).then_some("No layer in this document has export settings")
            }
            DocExport::FramesAllPages
            | DocExport::Penpot
            | DocExport::Sketch
            | DocExport::Tokens => None,
        }
    }
}

impl MastikApp {
    /// The document's title as the **document menu's head** (§5.3e) — the
    /// caret beside the name.
    ///
    /// ⚠️ **The menu holds only rows whose verbs exist**: *Rename* and *Duplicate*
    /// are left out, with no editor verb behind them yet, and a row that does
    /// nothing is worse than a short menu. *Version history…*, *Save named
    /// version…* and *Export ▸* lead, the document's own verbs above a
    /// separator; on a kit, *Publish kit…* heads the kit
    /// rows, disabled with *No changes* when there is nothing to publish; *Kits
    /// used…* is offered while the vault holds anything.
    pub(crate) fn document_menu(&mut self, ui: &mut egui::Ui, title: String) {
        let ctx = ui.ctx().clone();
        let open = self.open_menu == TopMenu::Document;
        // A head insets its content `HEAD_LEAD`; here the content is the name,
        // which has to stay 12 from the mark, as on the library screen. So the
        // head starts that much to the left and its hover ground reaches back into
        // the gap rather than moving the name.
        ui.add_space(-crate::ui::HEAD_LEAD);
        let head = crate::ui::menu_head(
            ui,
            egui::RichText::new(title)
                .size(crate::ui::HEAD_PT)
                .color(theme::text::strong()),
            TOP_GAP,
            open,
        )
        .on_hover_text("Document");
        if head.clicked() {
            self.toggle_menu(TopMenu::Document);
        }
        // The *Kit* tag is the top bar's, after the save dot (§15 D1025).
        let flyout_at = Self::flyout_id(DOC_MENU).with("row");
        if self.open_menu != TopMenu::Document {
            ctx.data_mut(|d| d.remove::<egui::Rect>(flyout_at));
            return;
        }

        // Left-aligned under the name, hanging from it.
        let anchor = egui::pos2(head.rect.left(), head.rect.bottom() + crate::ui::MENU_GAP);
        let shared = self.shared_kit().is_some();
        let publishable = self.kit_changes().is_some_and(|c| c.any());
        let uses_kits = self.verb_refusal(Item::KitsUsed).is_none();
        // Labels and glyphs from the registry the palette reads too.
        let item = |ui: &mut egui::Ui, item: Item| {
            let spec = item.spec();
            crate::ui::menu_item(ui, spec.glyph, spec.label, crate::ui::MENU_ROW_H)
        };
        self.dropdown(&ctx, DOC_MENU, anchor, MENU_W, &head, |app, ui| {
            const H: f32 = crate::ui::MENU_ROW_H;
            // The document's own verbs, above the kit's.
            if item(ui, Item::VersionHistory).clicked() {
                app.open_menu = TopMenu::None;
                app.modals.versions = true;
            }
            if item(ui, Item::SaveNamedVersion).clicked() {
                app.open_menu = TopMenu::None;
                app.save_named_version();
            }
            // *Credits…*, only while something asks to be credited: most documents
            // never carry one, and the card would have nothing to list.
            if app.has_credits() {
                let row =
                    crate::ui::MenuRow::new(Item::Credits.spec().glyph, Item::Credits.spec().label);
                if crate::ui::menu_row(ui, row, H).clicked() {
                    app.open_menu = TopMenu::None;
                    app.doc_now.credits_open = true;
                }
            }
            // *Export ▸*, the document's own exports, lit while its list is open.
            let mut flyout = ui.ctx().data(|d| d.get_temp::<egui::Rect>(flyout_at));
            let export = crate::ui::submenu_row(
                ui,
                crate::ui::MenuRow::new(icon::EXPORT, "Export"),
                flyout.is_some(),
            );
            if export.hovered() || export.clicked() {
                flyout = Some(export.rect);
            }
            if let Some(row) = flyout {
                app.document_export_flyout(ui.ctx(), row);
            }
            crate::ui::menu_sep(ui);
            if shared {
                // *Publish kit…*, disabled with its reason in the tooltip when
                // nothing would go out, as every dimmed menu row is.
                let row = crate::ui::MenuRow {
                    accel: Item::PublishKit.spec().accel,
                    enabled: publishable,
                    ..crate::ui::MenuRow::new(icon::UPLOAD_SIMPLE, "Publish kit…")
                };
                let resp = crate::ui::menu_row(ui, row, H);
                if !publishable {
                    resp.on_hover_text("No changes");
                } else if resp.clicked() {
                    app.open_menu = TopMenu::None;
                    app.open_publish();
                }
            }
            // *Kits used…*, between the publish and the mark — offered
            // when the document vendors from any kit.
            if uses_kits && item(ui, Item::KitsUsed).clicked() {
                app.open_menu = TopMenu::None;
                app.modals.kits_used = true;
            }
            if shared {
                let on = app.shared_kit().is_some_and(|k| k.icons);
                let spec = Item::IconPack.spec();
                let row = crate::ui::MenuRow::new(spec.glyph, spec.label).checked(on);
                if crate::ui::menu_row(ui, row, H)
                    .on_hover_text(ICON_PACK_TIP)
                    .clicked()
                {
                    app.open_menu = TopMenu::None;
                    app.set_icon_pack(!on);
                }
                // Asks first, as the card's row does — so an ellipsis, as on
                // this menu's other dialog rows.
                if item(ui, Item::StopSharingKit).clicked() {
                    app.modals.unsharing_kit = Some(None);
                    app.open_menu = TopMenu::None;
                }
            } else if item(ui, Item::MakeKit)
                .on_hover_text(MAKE_KIT_TIP)
                .clicked()
            {
                app.make_kit();
                app.open_menu = TopMenu::None;
            }
            crate::ui::menu_sep(ui);
            if item(ui, Item::ShowInLibrary).clicked() {
                app.open_menu = TopMenu::None;
                app.go_to_dashboard();
            }
            // Any other row of this menu hovered closes the list.
            let elsewhere = ui
                .ctx()
                .pointer_hover_pos()
                .is_some_and(|p| ui.min_rect().contains(p) && !export.rect.contains(p));
            ui.ctx().data_mut(|d| match flyout.filter(|_| !elsewhere) {
                Some(row) => {
                    d.insert_temp(flyout_at, row);
                }
                None => d.remove::<egui::Rect>(flyout_at),
            });
        });
    }

    /// The document menu's *Export ▸* list beside `row`: the document's exports,
    /// each also in the palette. A row that cannot run is dimmed with its reason
    /// ([`DocExport::refusal`]); *Frames, all pages…* shows only when there is
    /// more than one page.
    fn document_export_flyout(&mut self, ctx: &egui::Context, row: egui::Rect) {
        const H: f32 = crate::ui::MENU_ROW_H;
        let page_frames = !self.exported_frames().is_empty();
        let any_exports = self.document_exports_anything();
        let pages = self.session.doc.pages().len() > 1;
        let rows: Vec<DocExport> = DocExport::ALL
            .into_iter()
            .filter(|r| pages || *r != DocExport::FramesAllPages)
            .collect();
        let labels: Vec<(&str, Option<&str>)> = rows.iter().map(|r| (r.label(), None)).collect();
        let w = crate::ui::menu_card_width(ctx, &labels, false, crate::ui::MENU_PAD, 160.0);
        let seps = rows.iter().filter(|r| r.after_sep()).count();
        let mut picked = None;
        crate::ui::flyout(Self::flyout_id(DOC_MENU), row, w)
            .pad(crate::ui::MENU_PAD)
            .order(egui::Order::Foreground)
            .show(ctx, (rows.len(), seps), |ui| {
                for r in &rows {
                    if r.after_sep() {
                        crate::ui::menu_sep(ui);
                    }
                    let why = r.refusal(page_frames, any_exports);
                    let style = crate::ui::MenuRow::new("", r.label()).enabled(why.is_none());
                    let resp = crate::ui::menu_row(ui, style, H);
                    if let Some(why) = why {
                        resp.on_hover_text(why);
                    } else if resp.clicked() {
                        picked = Some(*r);
                    }
                }
            });
        let Some(r) = picked else {
            return;
        };
        self.open_menu = TopMenu::None;
        use crate::export::document::EditableFormat;
        use crate::input::Action;
        match r {
            DocExport::Pdf => self.export_frames_pdf(),
            DocExport::Penpot => self.dispatch(ctx, Action::ExportEditable(EditableFormat::Penpot)),
            DocExport::Sketch => self.dispatch(ctx, Action::ExportEditable(EditableFormat::Sketch)),
            DocExport::Frames => self.export_frames(),
            DocExport::FramesAllPages => self.export_frames_all_pages(),
            DocExport::Layers => self.dispatch(ctx, Action::ExportAll),
            DocExport::Tokens => self.dispatch(ctx, Action::ExportTokens),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DocExport;

    /// With no frame on the page in front, the current-page frame rows dim and
    /// *Frames, all pages…* stays live, since another page may hold frames.
    ///
    /// flip: `DocExport::refusal` giving `FramesAllPages` the frame rows' reason →
    /// fails at "all pages stays live".
    #[test]
    fn the_export_rows_dim_for_their_own_reasons() {
        assert_eq!(
            DocExport::FramesAllPages.refusal(false, false),
            None,
            "all pages stays live"
        );
        for r in [DocExport::Pdf, DocExport::Frames] {
            assert_eq!(
                r.refusal(false, true),
                Some("No frames on the canvas"),
                "{r:?}"
            );
            assert_eq!(r.refusal(true, false), None, "{r:?}");
        }
        assert!(DocExport::Layers.refusal(true, false).is_some());
        assert_eq!(DocExport::Layers.refusal(false, true), None);
        for r in [DocExport::Penpot, DocExport::Sketch, DocExport::Tokens] {
            assert_eq!(r.refusal(false, false), None, "{r:?}");
        }
    }
}
