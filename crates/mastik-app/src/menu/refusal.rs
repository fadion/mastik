//! Why a top-menu or keymap verb does not apply right now: the one answer the
//! palette and the Document menu read, for verbs no registry row decides;
//! `dispatch` asks it for *Make this a kit*, *Kits used…* and *Stop sharing*.
//! *Publish kit…*'s answer is `MastikApp::publish_refusal`, which needs the
//! kit's cached changes.

use super::Item;
use crate::app::MastikApp;

impl MastikApp {
    /// Why `item` does not apply to the open document, or `None` when it does.
    /// Answers the Document menu's kit and version verbs and the prototype's
    /// exports, present mode and play; every other item is `None` here.
    pub(crate) fn verb_refusal(&self, item: Item) -> Option<&'static str> {
        let doc = &self.session.doc;
        match item {
            Item::MakeKit => self
                .shared_kit()
                .is_some()
                .then_some(crate::kits::ALREADY_A_KIT),
            Item::IconPack | Item::StopSharingKit => self
                .shared_kit()
                .is_none()
                .then_some(crate::kits::NOT_A_KIT),
            Item::KitsUsed => (!self.uses_kits()).then_some(crate::kits::USES_NO_KIT),
            Item::CompareVersion => (!self.in_library()).then_some(crate::versions::NOT_IN_LIBRARY),
            Item::ExportPrototype | Item::ExportFlowMap => {
                crate::export::prototype::every_flow(doc)
                    .is_empty()
                    .then_some(crate::prototype_export::NO_FLOWS)
            }
            // `dispatch` plays a flow when the document has one, from any page,
            // and presents the page's frames when it has none.
            Item::Present => (!crate::modes::player::has_flows(doc)
                && self.presentable().is_empty())
            .then_some(crate::modes::present::NO_FRAMES),
            Item::Play => {
                crate::modes::player::start_for(doc, self.session.page, self.selected_frame())
                    .is_none()
                    .then_some(crate::modes::player::NO_FRAMES_TO_PLAY)
            }
            _ => None,
        }
    }
}
