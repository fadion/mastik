//! The kit chrome (§5.3e, §15 D1011–D1014) — making a document a kit (whose
//! document-menu rows are `menu::doc_menu`'s) and the *Kit* tag that says it is
//! one (here), the library's kits
//! as the picker reads them ([`index`]), and the floating insert picker
//! ([`picker`]).
//!
//! The model is `mastik_core::kit`; this module is the editor's face of it. A kit
//! is a document whose `meta.kit` mark is present and sharing
//! (`mastik_core::meta::KitMark`): marking writes that block and saves, because
//! the mark is an outward act — *Save* and *Export* are its company — and is not
//! undoable (§15 D1011 (2)).

pub(crate) mod card;
pub(crate) mod index;
pub(crate) mod picker;
pub(crate) mod publish;
pub(crate) mod summary;
pub(crate) mod updates;
pub(crate) mod used;
pub(crate) mod users;

use crate::app::MastikApp;
use crate::theme::{self, color, icon};
use eframe::egui;
use mastik_core::meta::KitMark;

/// The kit chrome's state on [`MastikApp`]: the insert picker, the update and
/// publish popovers, and the kit dialogs' questions.
pub(crate) struct KitUi {
    /// The floating insert picker, while it is open.
    pub(crate) picker: Option<picker::Picker>,
    /// A picker placement waiting one painted frame; here, not on the picker, so closing
    /// it in the wait keeps the click.
    pub(crate) placing: Option<picker::Placing>,
    /// The update popover's summary, kept against the document revision and waiting kits'
    /// versions it was read at (a dry run, too dear for every frame). `None` inside when
    /// the dry run failed.
    pub(crate) summary: Option<(summary::Key, Option<summary::Summary>)>,
    /// The update popover's review: its unticked components, its opened kits.
    pub(crate) review: updates::KitReview,
    /// When the kits this document uses were last looked at on disk (`kits::updates`).
    pub(crate) watch: updates::KitWatch,
    /// The *Stop sharing* dialog's count of the documents using the kit (`kits::users`).
    pub(crate) users: Option<users::KitUsers>,
    /// Where the rail's insert button was drawn last frame; the picker hangs beside it.
    /// `NOTHING` until the rail has drawn.
    pub(crate) button: egui::Rect,
    /// The publish popover's draft, while it is open.
    pub(crate) publishing: Option<publish::PublishDraft>,
    /// This kit's changes since its last publish, with the session revision and mark
    /// version they were counted at (`MastikApp::kit_changes`).
    pub(crate) changes: Option<(u64, u32, mastik_core::kit::Changes)>,
}

impl KitUi {
    /// Nothing open, the insert button not yet drawn.
    pub(crate) fn new() -> Self {
        Self {
            picker: None,
            placing: None,
            summary: None,
            review: Default::default(),
            watch: Default::default(),
            users: None,
            button: egui::Rect::NOTHING,
            publishing: None,
            changes: None,
        }
    }
}

/// *Make this a kit*'s tooltip, in the menu and the palette alike.
pub(crate) const MAKE_KIT_TIP: &str = "Other documents can use its components once you publish it";

/// *Show in Icons tab*'s tooltip, in the menus and the palette alike.
pub(crate) const ICON_PACK_TIP: &str =
    "Offer its published components as icons in the assets browser, once switched on in Settings";

impl MastikApp {
    /// Whether the document vendors anything from a kit — when *Kits used…* is offered.
    pub(crate) fn uses_kits(&self) -> bool {
        let doc = &self.session.doc;
        doc.vault()
            .and_then(|v| doc.get(v))
            .is_some_and(|v| !v.children().is_empty())
            || doc.variables().iter().any(|v| v.origin.is_some())
            || doc.styles().iter().any(|s| s.origin.is_some())
    }

    /// This document's kit mark, when it is a kit that is sharing — what the top
    /// bar's tag and the menu's kit rows ask. A mark that stopped sharing is kept
    /// for its version and answers `None` here.
    pub(crate) fn shared_kit(&self) -> Option<&KitMark> {
        self.session
            .doc
            .meta()
            .kit
            .as_ref()
            .filter(|k| k.is_shared())
    }

    /// *Make this a kit* (§5.3e): write the mark and save. One click and safe —
    /// nothing is shared until the first publish.
    ///
    /// **An unfiled document is given its identity here** (§15 D1013, D1010's
    /// premise (a)): a kit is found by `meta.id` through the library scan, so a
    /// mark on a document with none would be a kit nobody could ever find. The id
    /// is minted the way filing mints one (`library::store::file_document`), and
    /// the save that follows files a document that has no path yet. A mark that
    /// stopped sharing is turned back on with its version kept, so a re-made kit
    /// continues from its last publish.
    pub(crate) fn make_kit(&mut self) {
        if self.refused_by_compare() {
            return;
        }
        // The save below is of `session.doc`, which holds no typed text until
        // the session ends.
        self.finish_text_first();
        if mark_kit(&mut self.session).is_err() {
            return;
        }
        // A failed save's own message stands — the status line has one slot
        // (`D1013`'s fix); the mark is in the document and goes out with the
        // next save that works.
        if !self.save_file(false) {
            return;
        }
        let name = self.shown_title();
        self.session.info(made_kit_said(&name));
    }

    /// What a paste carrying kit mains says when the kit refuses it: an update
    /// owed for a main this document holds at an older version (§15 D1036 (7)),
    /// a kit built on this one (D1036 (2)), or a kit held here without a mode
    /// the copy read (§15 D1064).
    pub(crate) fn carry_refused(&self, e: &mastik_core::kit::KitError) -> String {
        use mastik_core::kit::KitError;
        let doc = &self.session.doc;
        match e {
            KitError::NeedsUpdate(held) => match self.kit_line(*held) {
                Some(line) => format!("Accept {}'s update first, then paste again", line.kit_name),
                None => "Accept the kit's update first, then paste again".to_string(),
            },
            KitError::Circular(own) => format!(
                "The pasted component uses this kit's {}, so it cannot be pasted here",
                match doc.get(*own) {
                    Some(_) => crate::private::layer(doc, *own),
                    None => "component".into(),
                }
            ),
            // The kit's modes held here at another version than the copy's
            // (§15 D1064, `kit_tokens::plan`).
            KitError::Modes(kit) => {
                match doc
                    .variables()
                    .kits()
                    .get(kit)
                    .and_then(|k| k.name.as_deref())
                {
                    Some(name) => format!(
                        "Accept {}'s update first, then paste again",
                        crate::private::document(name, 0)
                    ),
                    None => "Accept the kit's update first, then paste again".to_string(),
                }
            }
            // The carry answers only the three above; this is for a future one,
            // worded rather than printed (D1024: no error prints its Debug).
            _ => "That paste could not be placed — the kit it carries is incomplete".to_string(),
        }
    }

    /// *Stop sharing as kit*: the mark stays, no longer sharing, so its
    /// version carries on if the document is made a kit again. Documents that use
    /// it keep their copies; they read it as no longer a kit. Reached through
    /// [`MastikApp::stop_sharing_dialog`], which asks first.
    pub(crate) fn stop_sharing_kit(&mut self) {
        if self.refused_by_compare() {
            return;
        }
        // As `make_kit`: the save holds no typed text until the session ends.
        self.finish_text_first();
        if unmark_kit(&mut self.session).is_err() {
            return;
        }
        // A failed save's own message stands — the status line has one slot
        // (`D1013`'s fix); the mark is in the document and goes out with the
        // next save that works.
        if !self.save_file(false) {
            return;
        }
        let name = self.shown_title();
        self.session.info(stopped_sharing_said(&name));
    }

    /// *Show in Icons tab* on the open kit: write the flag and save, as
    /// *Make this a kit* does. Nothing reaches a consumer's Icons tab until they
    /// switch the kit on in Settings, so it acts at once.
    pub(crate) fn set_icon_pack(&mut self, on: bool) {
        if self.refused_by_compare() {
            return;
        }
        // As `make_kit`: the save holds no typed text until the session ends.
        self.finish_text_first();
        let mut meta = self.session.doc.meta().clone();
        match meta.kit.as_mut() {
            Some(kit) if kit.is_shared() && kit.icons != on => kit.icons = on,
            _ => return,
        }
        self.session.doc.set_meta(meta);
        self.session.touched();
        if !self.save_file(false) {
            return;
        }
        let name = self.shown_title();
        self.session.info(icon_pack_said(&name, on));
    }

    /// The card menu's *Show in Icons tab* on a library file: the open
    /// document's through [`Self::set_icon_pack`], a closed one written into
    /// its file and every open tab's copy patched, as [`Self::set_kit_at`] does.
    pub(crate) fn set_icon_pack_at(&mut self, path: &std::path::Path, on: bool) {
        if self.view != crate::app::View::Dashboard && self.session.path.as_deref() == Some(path) {
            self.set_icon_pack(on);
            self.library.refresh();
            return;
        }
        let Some(entry) = self.library.entry_at(path).cloned() else {
            return;
        };
        if let Err(e) = crate::library::store::set_kit_icons(&self.library.root, &entry, on) {
            self.session.fail(format!(
                "Could not change “{}”: {e}",
                self.library.shown_entry(&entry)
            ));
            return;
        }
        self.kit_mark_written(path);
        let name = self.library.shown_entry(&entry);
        self.session.info(icon_pack_said(&name, on));
    }

    /// After a kit mark was written into the file at `path`: the library read
    /// again, and every tab holding the file, parked ones included, given the
    /// mark from disk — a stale one would go back with that tab's next save.
    fn kit_mark_written(&mut self, path: &std::path::Path) {
        self.library.refresh();
        if let Some(on_disk) = self.library.entry_at(path).map(|e| e.meta.clone()) {
            for session in self.open_sessions() {
                if session.path.as_deref() != Some(path) {
                    continue;
                }
                let mut meta = session.doc.meta().clone();
                meta.id = on_disk.id.clone();
                meta.kit = on_disk.kit.clone();
                session.doc.set_meta(meta);
            }
        }
    }

    /// The card menu's *Make a kit* / *Stop sharing as kit* on a library file.
    /// The open document goes through the editor's own verbs, which save it; a
    /// closed one has its mark written into the file
    /// (`library::store::set_kit`). Stopping is confirmed first — this is
    /// what the confirmation runs.
    ///
    /// **On the dashboard every file is closed**, the one the session holds
    /// included: saving that copy here would write it over whatever reached the
    /// disk since (another window's publish). The file is changed on disk, and
    /// every open tab's copy has its mark patched to match, as the dashboard's
    /// rename and move patch them.
    pub(crate) fn set_kit_at(&mut self, path: &std::path::Path, sharing: bool) {
        if self.view != crate::app::View::Dashboard && self.session.path.as_deref() == Some(path) {
            if sharing {
                self.make_kit();
            } else {
                self.stop_sharing_kit();
            }
            self.library.refresh();
            return;
        }
        let Some(entry) = self.library.entry_at(path).cloned() else {
            return;
        };
        if let Err(e) = crate::library::store::set_kit(&self.library.root, &entry, sharing) {
            self.session.fail(format!(
                "Could not change “{}”: {e}",
                self.library.shown_entry(&entry)
            ));
            return;
        }
        self.kit_mark_written(path);
        let name = self.library.shown_entry(&entry);
        self.session.info(if sharing {
            made_kit_said(&name)
        } else {
            stopped_sharing_said(&name)
        });
    }

    /// *Stop sharing as kit*'s confirmation (§5.3e), for the document menu
    /// and the card menu alike: how many documents use the kit and what happens
    /// to them, and that making it a kit again continues from its last version.
    ///
    /// **The count is read by loading every library file on a worker** (§15
    /// D1021, [`users`]), started when the dialog opens and dropped when it
    /// closes, so each opening counts afresh; until it arrives the first line
    /// says it is checking ([`users::CHECKING`]).
    pub(crate) fn stop_sharing_dialog(&mut self, ctx: &egui::Context) {
        let Some(target) = self.modals.unsharing_kit.clone() else {
            self.kits.users = None;
            return;
        };
        // The document menu's, or a card's for the file the editor holds — but
        // on the dashboard every file is read from the library, as
        // `set_kit_at` writes it there (§15 D1036 (6)).
        let here = target.as_deref().is_none_or(|p| {
            self.view != crate::app::View::Dashboard && self.session.path.as_deref() == Some(p)
        });
        let found = if here {
            self.session
                .doc
                .meta()
                .kit
                .as_ref()
                .map(|k| (self.shown_title(), k.version))
        } else {
            target
                .as_deref()
                .and_then(|p| self.library.entry_at(p))
                .and_then(|e| {
                    let name = self.library.shown_entry(e);
                    e.meta.kit.as_ref().map(|k| (name, k.version))
                })
        };
        let Some((name, version)) = found else {
            self.modals.unsharing_kit = None;
            return;
        };
        let kit_id = if here {
            self.session.doc.meta().id.clone()
        } else {
            target
                .as_deref()
                .and_then(|p| self.library.entry_at(p))
                .and_then(|e| e.meta.id.clone())
        };
        if let Some(id) = kit_id
            && self.kits.users.as_ref().is_none_or(|u| u.kit != id)
        {
            // From the editor the library is as last scanned, and nothing
            // rescans a kit's own window, so without this a consumer filed since
            // goes uncounted and the card says no document uses the kit. The
            // dashboard refreshed on the way in.
            if self.view != crate::app::View::Dashboard {
                self.library.refresh();
            }
            // Every library file but the kit's own and its conflict copies,
            // which carry its id and never vendor it.
            let paths = self
                .library
                .entries
                .iter()
                .filter(|e| e.meta.id.as_deref() != Some(id.as_str()))
                .map(|e| e.path.clone())
                .collect();
            self.kits.users = Some(users::KitUsers::start(id, paths));
        }
        if self.kits.users.as_mut().is_some_and(|u| u.pass()) {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        let count = self.kits.users.as_ref().and_then(|u| u.count);
        let counting = self
            .kits
            .users
            .as_ref()
            .is_some_and(users::KitUsers::counting);
        let mut decision: Option<bool> = None;
        let modal = crate::ui::modal_card("stop-sharing-kit", ctx, |ui| {
            ui.set_width(crate::ui::menu_inner_w(
                crate::ui::CARD_W,
                crate::ui::CANVAS_CARD_PAD,
            ));
            if crate::ui::modal_title(ui, &format!("Stop sharing {name} as a kit?")) {
                decision = Some(false);
            }
            crate::ui::title_gap(ui);
            let again = if version == 0 {
                "You can make it a kit again later.".to_string()
            } else {
                format!(
                    "You can make it a kit again later. Publishing then continues from v{version}."
                )
            };
            for line in [users::sentence(&name, count, counting), again] {
                ui.label(
                    egui::RichText::new(line)
                        .size(crate::ui::CONTROL_PT)
                        .color(theme::text::muted()),
                );
                ui.add_space(4.0);
            }
            if let Some(d) = crate::ui::modal_footer(ui, "Stop sharing", true) {
                decision = Some(matches!(d, crate::ui::Decision::Save));
            }
        });
        // `Escape` and the backdrop are *Cancel*, as on every card (§15 D525).
        if modal.should_close() {
            decision = Some(false);
        }
        match decision {
            Some(true) => {
                self.modals.unsharing_kit = None;
                match target {
                    Some(path) => self.set_kit_at(&path, false),
                    None => self.stop_sharing_kit(),
                }
            }
            Some(false) => self.modals.unsharing_kit = None,
            None => {}
        }
        if self.modals.unsharing_kit.is_none() {
            self.kits.users = None;
        }
    }
}

/// *Make this a kit* on `s`'s document, before its save: the kit mark set to
/// sharing, its version kept, and an id minted for a document with none, as
/// filing mints one. Shared by the menu row and the agent's `make_kit`, and
/// refused with [`ALREADY_A_KIT`], nothing changed, for a kit already sharing.
pub(crate) fn mark_kit(s: &mut crate::session::EditorSession) -> Result<(), &'static str> {
    let mut meta = s.doc.meta().clone();
    if meta.kit.as_ref().is_some_and(KitMark::is_shared) {
        return Err(ALREADY_A_KIT);
    }
    if meta.id.is_none() {
        meta.id = Some(crate::library::ids::mint());
    }
    meta.kit.get_or_insert_with(KitMark::default).sharing = true;
    s.doc.set_meta(meta);
    s.touched();
    Ok(())
}

/// *Stop sharing as kit* on `s`'s document, before its save: the mark kept, no
/// longer sharing. Refused with [`NOT_A_KIT`], nothing changed, unless it is
/// sharing.
pub(crate) fn unmark_kit(s: &mut crate::session::EditorSession) -> Result<(), &'static str> {
    let mut meta = s.doc.meta().clone();
    let Some(kit) = meta.kit.as_mut().filter(|k| k.is_shared()) else {
        return Err(NOT_A_KIT);
    };
    kit.sharing = false;
    s.doc.set_meta(meta);
    s.touched();
    Ok(())
}

/// Why a kit row does not apply to a document that is not a sharing kit.
pub(crate) const NOT_A_KIT: &str = "This document is not a kit";

/// Why *Make this a kit* does not apply to a kit already sharing.
pub(crate) const ALREADY_A_KIT: &str = "This document is already a kit";

/// Why *Kits used…* does not apply, and what its card says when empty.
pub(crate) const USES_NO_KIT: &str = "This document uses no kit";

/// The status line after `name` is made a kit.
pub(crate) fn made_kit_said(name: &str) -> String {
    format!("{name} is a kit — nothing is shared until you publish it")
}

/// The status line after the kit `name` stops sharing.
pub(crate) fn stopped_sharing_said(name: &str) -> String {
    format!("{name} is no longer shared — documents using it keep their copies")
}

/// The status line after *Show in Icons tab* on the kit `name`.
fn icon_pack_said(name: &str, on: bool) -> String {
    match on {
        true => format!("{name} shows in the Icons tab of documents that switch it on"),
        false => format!("{name} no longer shows in the Icons tab"),
    }
}

/// The neutral *Kit* tag after the save dot: a package glyph and the word
/// on an 8% chip — so the author always knows this file reaches others. Neutral
/// rather than the component violet, which belongs to selection (§15 D1001,
/// D1011 (1)).
///
/// Publish's box exactly: [`crate::ui::TOOLBAR_H`] tall, 10 in from each end, 7
/// between glyph and word, the same corner and type — the two sit side by side,
/// and two heights would read as two sizes of one thing.
pub(crate) fn kit_tag(ui: &mut egui::Ui) {
    const PAD: f32 = 10.0;
    const GAP: f32 = 7.0;
    let scale = crate::ui::Scale::Toolbar;
    let ink = theme::text::strong();
    let glyph = egui::WidgetText::from(theme::icon_text(icon::PACKAGE, scale.glyph_pt(), ink))
        .into_galley(
            ui,
            Some(egui::TextWrapMode::Extend),
            f32::INFINITY,
            egui::TextStyle::Body,
        );
    let word = ui.ctx().fonts_mut(|f| {
        f.layout_no_wrap(
            "Kit".into(),
            egui::FontId::proportional(scale.text_pt()),
            ink,
        )
    });
    let w = PAD + glyph.size().x + GAP + word.size().x + PAD;
    let (rect, resp) =
        ui.allocate_exact_size(egui::vec2(w, crate::ui::TOOLBAR_H), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(
        rect,
        egui::CornerRadius::same(crate::ui::BUTTON_R),
        color::text_a(20),
    );
    let mid = rect.center().y;
    p.galley(
        egui::pos2(rect.left() + PAD, mid - glyph.size().y / 2.0),
        glyph.clone(),
        ink,
    );
    p.galley(
        egui::pos2(
            rect.left() + PAD + glyph.size().x + GAP,
            mid - word.size().y / 2.0,
        ),
        word,
        ink,
    );
    resp.on_hover_text("This document is a kit: other documents can use what it publishes");
}

#[cfg(test)]
mod tests {
    use crate::app::MastikApp;
    use mastik_core::kit::KitError;
    use mastik_core::{Document, IdSource, NodeKind, Operation, Transaction};

    /// A refused paste names the kit whose modes are held at another version,
    /// and a component of this kit by its name, masked in private mode.
    /// flip: the `Modes` arm falling through to the catch-all → fails at "names
    /// the kit"; the `Circular` arm reading the name without `private::layer` →
    /// fails at "masked".
    #[test]
    fn a_refused_paste_says_which_kit_or_component_in_words() {
        let ctx = crate::theme::test_context();
        let mut app = MastikApp::headless(&ctx);
        let mut ids = IdSource::new(0xCA1);
        app.session.adopt_document(Document::new(ids.mint()), None);
        let page = app.session.doc.first_page();
        let button = app.session.ids.mint();
        assert!(app.session.commit(Transaction(vec![Operation::CreateNode {
            id: button,
            parent: page,
            index: 0,
            kind: NodeKind::Rect {
                size: mastik_core::kurbo::Size::new(10.0, 10.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: None,
            name: Some("Button".into()),
        }])));
        let kit = crate::library::ids::mint();
        app.session
            .try_commit(Transaction(vec![Operation::SetKitModes {
                kit: kit.clone(),
                modes: Some(mastik_core::variable::KitModes {
                    name: Some("Atlas".into()),
                    ..Default::default()
                }),
            }]))
            .expect("the kit's modes");
        assert_eq!(
            app.carry_refused(&KitError::Modes(kit)),
            "Accept Atlas's update first, then paste again",
            "names the kit"
        );
        assert_eq!(
            app.carry_refused(&KitError::Circular(button)),
            "The pasted component uses this kit's Button, so it cannot be pasted here"
        );
        crate::private::set(true);
        let masked = app.carry_refused(&KitError::Circular(button));
        crate::private::set(false);
        assert!(!masked.contains("Button"), "masked: {masked}");
    }
}
