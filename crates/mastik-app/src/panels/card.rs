//! Which inspector card a thing belongs to: the identity that overrides, folds,
//! the palette's *Show ‹card›* rows and the header key by, apart from its title;
//! and the key a fold is remembered by.

use mastik_core::style::StyleSlot;

/// An inspector card. Its [`Card::title`] is what the header shows, and the undo
/// and push labels derive from it; everything that keys by card holds this. The
/// palette's saved *Recent* rows key by the title text (`palette::verb_key`), so
/// a renamed title must keep its old text as that key or those rows drop out.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum Card {
    Align,
    Appearance,
    Chart,
    Component,
    Container,
    Credit,
    Effects,
    Export,
    Fill,
    Flows,
    FrameTemplates,
    GroupColours,
    InteractionStates,
    Interactions,
    Item,
    LayoutGrid,
    List,
    Mask,
    MissingFonts,
    Motion,
    MotionPath,
    Position,
    Properties,
    Prototype,
    Stroke,
    Transform,
    Type,
    Variants,
}

impl Card {
    /// The card's header, as the inspector shows it.
    pub(crate) fn title(self) -> &'static str {
        match self {
            Card::Align => "Align",
            Card::Appearance => "Appearance",
            Card::Chart => "Chart",
            Card::Component => "Component",
            Card::Container => "Container",
            Card::Credit => "Credit",
            Card::Effects => "Effects",
            Card::Export => "Export",
            Card::Fill => "Fill",
            Card::Flows => "Flows",
            Card::FrameTemplates => "Frame templates",
            Card::GroupColours => "Group colours",
            Card::InteractionStates => "Interaction states",
            Card::Interactions => "Interactions",
            Card::Item => "Item",
            Card::LayoutGrid => "Layout grid",
            Card::List => "List",
            Card::Mask => "Mask",
            Card::MissingFonts => "Missing fonts",
            Card::Motion => "Motion",
            Card::MotionPath => "Motion path",
            Card::Position => "Position",
            Card::Properties => "Properties",
            Card::Prototype => "Prototype",
            Card::Stroke => "Stroke",
            Card::Transform => "Transform",
            Card::Type => "Type",
            Card::Variants => "Variants",
        }
    }

    /// The card a style slot's rows sit in.
    pub(crate) fn of_slot(slot: StyleSlot) -> Card {
        match slot {
            StyleSlot::Fills => Card::Fill,
            StyleSlot::Strokes => Card::Stroke,
            StyleSlot::Effects => Card::Effects,
            StyleSlot::Text => Card::Type,
            StyleSlot::Layout => Card::Container,
            StyleSlot::Chart => Card::Chart,
        }
    }
}

/// By title, so the palette lists the cards a selection does not show
/// alphabetically.
impl Ord for Card {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.title().cmp(other.title())
    }
}

impl PartialOrd for Card {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// What `MastikApp::collapsed_panels` remembers a fold by: a whole card, or a
/// fold inside one (a card's section, an image adjustment, the Export preview),
/// which keeps a name of its own so [`Card`] stays the closed list of cards.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) enum FoldKey {
    Card(Card),
    Other(&'static str),
}

impl From<Card> for FoldKey {
    fn from(card: Card) -> Self {
        FoldKey::Card(card)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A style slot's card is the card core names the slot after.
    #[test]
    fn a_slots_card_has_the_slots_title() {
        for slot in StyleSlot::ALL {
            assert_eq!(Card::of_slot(slot).title(), slot.title(), "{slot:?}");
        }
    }
}
