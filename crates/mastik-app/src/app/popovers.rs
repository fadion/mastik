//! The inspector's own popovers, which share the popover lane: one value owning
//! them, so the sets that open, ask about and close them cannot drift apart.

use super::TypeTab;
use mastik_core::NodeId;

/// What the inspector's popovers hold open. Not one slot: each opener sets its own
/// field and the others are put away by their own click-away, so two can stand for
/// a frame, and the dash draft lives beside the stroke menu it belongs to.
#[derive(Default)]
pub(crate) struct InspectorPopovers {
    /// Which tab of the typography popup is showing, or `None` when closed; one field,
    /// so reopening lands where the user left off.
    pub(crate) type_menu: Option<TypeTab>,
    /// The stroke whose options menu (dash, cap, join) is open, by index. At most one.
    pub(crate) stroke_menu: Option<usize>,
    /// The custom dash list being typed, buffered verbatim: typing "5, 10" passes
    /// through `5`, a different real pattern, and each keystroke would be an undo step.
    pub(crate) stroke_dash_text: Option<(usize, String)>,
    /// The effect row whose popover is open: its layer and its index in that stack.
    /// Keyed by node too, so a selection change cannot leave it editing another layer's
    /// effect. At most one.
    pub(crate) effect_menu: Option<(NodeId, usize)>,
    /// The chart reference whose popover is open, by chart and id: set by its row on
    /// the Chart card or by a double-click on the canvas, and cleared when the row is
    /// no longer drawn.
    pub(crate) reference: Option<(NodeId, u32)>,
    /// Whether the Export panel's own menu — presets, copy/paste, the folder rule — is showing.
    pub(crate) export_menu: bool,
    /// The export spec whose settings block is showing. One at a time: two open blocks
    /// would push the export button off the panel.
    pub(crate) export_row: Option<usize>,
    /// Prototype mode's action whose popover is open.
    pub(crate) action: Option<crate::panels::prototype::ActionAt>,
}

impl InspectorPopovers {
    /// Whether one of them holds the lane. The dash draft is no popover of its own.
    pub(crate) fn any(&self) -> bool {
        let Self {
            type_menu,
            stroke_menu,
            stroke_dash_text: _,
            effect_menu,
            reference,
            export_menu,
            export_row,
            action,
        } = self;
        type_menu.is_some()
            || stroke_menu.is_some()
            || effect_menu.is_some()
            || reference.is_some()
            || *export_menu
            || export_row.is_some()
            || action.is_some()
    }

    /// Put every one away, the dash draft with its menu.
    pub(crate) fn close_all(&mut self) {
        *self = Self::default();
    }
}
