//! The cards that hold the one lane slot, so opening one puts the last away:
//! Repeat, Blend and Apply brush in the popover lane beside the inspector, and
//! Warp, whose bar takes the path bar's place instead.

use super::MastikApp;

/// Which card holds the lane. The cards' settings stay on their own structs, which
/// remember their numbers while closed; Warp's envelope is `MastikApp::warp`, which
/// is `Some` exactly while this is `Warp`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaneCard {
    Repeat,
    Blend,
    Brush,
    Warp,
}

impl MastikApp {
    /// Give the lane to `card`: the inspector's popovers go, and so does the card
    /// holding it, unless it is `card` itself, which keeps its state.
    pub(crate) fn open_lane(&mut self, card: LaneCard) {
        self.close_inspector_popovers();
        if let Some(held) = self.lane.filter(|&c| c != card) {
            match held {
                LaneCard::Repeat => self.close_repeat(),
                LaneCard::Blend => self.close_blend(),
                LaneCard::Brush => self.close_brush(),
                LaneCard::Warp => self.close_warp(),
            }
        }
        self.lane = Some(card);
    }

    /// Whether `card` holds the lane.
    pub(crate) fn lane_is(&self, card: LaneCard) -> bool {
        self.lane == Some(card)
    }

    /// Free the lane if `card` holds it; another card's hold is left alone.
    pub(crate) fn leave_lane(&mut self, card: LaneCard) {
        if self.lane_is(card) {
            self.lane = None;
        }
    }

    /// Whether the gesture preview is a card's standing result rather than a
    /// gesture: the lane's card, or Clean up's, Distort's or the retouch mode's,
    /// while no drag is live. A right-click must still open its menu over one.
    pub(crate) fn preview_standing(&self) -> bool {
        (self.lane.is_some() && self.doc_now.drag.is_none())
            || self.cleanup_preview_standing()
            || self.distort_preview_standing()
            || self.retouch_preview_standing()
    }
}
