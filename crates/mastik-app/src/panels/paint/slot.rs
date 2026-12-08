//! What a colour control names: [`PaintSlot`] and the slots that divert from a
//! document transaction (a character attribute, a Settings colour), and an
//! effect's colours by index.

use mastik_core::peniko::Color;

/// Which paint the picker is editing. Indices are into the node's
/// `fills` / `strokes`, so a stale index (the row was removed while the picker
/// was open) simply reads back `None` and closes the picker.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaintSlot {
    Fill(usize),
    Stroke(usize),
    /// The canvas ground behind and around every frame: a property of the view, with
    /// no node behind it. The node-less slots ride `PaintSlot` because the swatch,
    /// picker and hex field are all written against a slot.
    Canvas,
    /// The selected ruler guides' colour: a write emits one `SetGuideColor` per
    /// selected guide, and the row reports `Swatch::Mixed` where they disagree.
    Guide,
    /// One row of the fill (or stroke) list every paint target in the selection
    /// shares: the same index in all of them at once.
    Selection(mastik_core::PaintTarget, usize),
    /// Every fill (or stroke) of every paint target in the selection, at once; the
    /// slot the mixed row edits.
    ///
    /// The write is a property edit, not a replacement: `build::edit_fills_all`
    /// leaves each target's list length, order and untouched properties alone. The
    /// row states a value only where they agree (`build::shared_over_fills`).
    SelectionAll(mastik_core::PaintTarget),
    /// The colour of a text node's underline or strikethrough: a character
    /// attribute, not an entry in `fills` or `strokes`.
    ///
    /// Its write may not be a document transaction: while a live editing session
    /// owns a selection it goes into the session's spans (§9.3), so all three slot
    /// verbs divert it; see [`PaintSlot::char_scoped`].
    TextDecoration(DecorationSide),
    /// The colour of the text itself over the range a character control acts on (a
    /// run colour). No span means the run draws the node's fill stack, so the row's
    /// swatch can show a gradient (`TypeSubject::text_ramp`) where this slot holds
    /// one colour.
    TextColor,
    /// One colour of the Group Colors panel: every fill and stroke in the selection
    /// carrying this exact colour.
    ///
    /// Keyed by the committed RGBA, so it stays valid for a whole drag (the document
    /// is unchanged until release) and is retargeted once the edit commits.
    GroupColor([u8; 4]),
    /// One gradient of the Group Colors panel: every use of that exact gradient in
    /// the selection.
    ///
    /// Keyed by a place, since a gradient's identity (stops and geometry) does not
    /// fit a `Copy + Eq` slot: the first place the census found it
    /// (`build::GradientUse::at`), and `build::repaint` changes every use. A place
    /// still holds the paint after the edit, so no retargeting is needed.
    GroupGradient(mastik_core::PaintAt),
    /// One effect's colour, by index in the layer's effect stack (§5.3a) and which
    /// of its colours ([`effect_colour`]): a shadow's one at 0, a noise's first or
    /// second at 0 or 1.
    ///
    /// The alpha here is the shadow's opacity with no second spelling, so the row is
    /// the Fill row's (chip, hex, percentage). A stale index reads back `None` from
    /// `slot_brush` and closes the picker, as for every index-keyed slot.
    Effect(usize, usize),
    /// One layout grid's colour, by index in the frame's list (`mastik_core::container::grid`).
    ///
    /// The only slot whose paint is chrome rather than ink: `RenderOverrides` cannot
    /// preview it (`Operation::SetLayoutGrids` is a no-op there), so the preview forks
    /// the way a guide's does (`MastikApp::preview_grid`). The alpha is the grid's own
    /// translucency, as [`PaintSlot::Effect`]'s is a shadow's opacity. A stale index
    /// reads back `None` from `slot_brush` and closes the picker.
    Grid(usize),
    /// One end of the duotone on the image in fill `usize`, the fill the image card
    /// edits ([`mastik_core::ImageAdjust::duotone_dark`] / `duotone_light`). Its
    /// write is the image fill's own, through [`PaintSlot::Fill`]; solid and
    /// opaque, since the alpha is not read.
    Duotone(usize, mastik_core::DuotoneEnd),
    /// A colour variable's value in one mode (a cell of the styles and variables
    /// browser). Solid only, alpha kept; the picker's *Variables* face makes the
    /// cell an alias where a layer's makes a binding.
    VarCell(mastik_core::VarId, mastik_core::ModeId),
    /// A colour in the Settings modal's draft, not the document
    /// ([`PaintSlot::pref_scoped`]); node-less, as [`PaintSlot::Canvas`] is.
    Pref(PrefColour),
    /// One colour of a chart's description on the slot's node (the Chart card's
    /// Series rows, its text ink, axes and gridlines): solid or bound, written as
    /// a `SetChart`.
    Chart(ChartColour),
    /// The shade an overlay action on the slot's node draws behind its frame
    /// (`OverlaySettings::backdrop`), by the action's id. Its operation draws
    /// nothing, so a drag is held in `InFlight::backdrop_paint`, as a grid's is.
    Backdrop(mastik_core::ItemId),
}

/// Which colour of a chart a [`PaintSlot::Chart`] edits: core's slot, which
/// holds where each colour sits in the chart description.
pub use mastik_core::chart::ColourSlot as ChartColour;

/// Which Settings colour a [`PaintSlot::Pref`] edits (`prefs::CanvasPrefs`).
///
/// Its write is the draft's, staged until *Save changes* as every Settings row is,
/// so it makes no undo step. `MastikApp::write_pref_colour` is the route every slot
/// verb diverts it to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrefColour {
    /// The colour a guide with no colour of its own draws in. Opaque, as a guide is.
    Guide,
    /// The pixel grid's ink while *Adaptive pixel grid* is off, alpha and all.
    Grid,
    /// The fill a frame drawn with the frame tool starts with.
    FrameFill,
    /// The fill a drawn rectangle, ellipse, polygon or star starts with.
    ShapeFill,
}

/// Which of a text node's two decorations a [`PaintSlot::TextDecoration`] names.
///
/// Its own enum rather than a `CharAttrKind`, which would let the slot name `Size`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DecorationSide {
    Underline,
    Strikethrough,
}

impl DecorationSide {
    pub fn kind(self) -> mastik_core::CharAttrKind {
        match self {
            DecorationSide::Underline => mastik_core::CharAttrKind::Underline,
            DecorationSide::Strikethrough => mastik_core::CharAttrKind::Strikethrough,
        }
    }

    /// The side a decoration attribute names, or `None` for anything else.
    pub fn of(kind: mastik_core::CharAttrKind) -> Option<Self> {
        match kind {
            mastik_core::CharAttrKind::Underline => Some(DecorationSide::Underline),
            mastik_core::CharAttrKind::Strikethrough => Some(DecorationSide::Strikethrough),
            _ => None,
        }
    }
}

/// A paint slot that writes a **character attribute** rather than a document
/// transaction.
///
/// Every other slot ends in `slot_transaction`; these cannot, because while a live
/// editing session owns a selection the write belongs in that session's spans (§9.3).
/// `MastikApp::write_char_slot` is the single route all three slot verbs divert to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CharSlot {
    Decoration(DecorationSide),
    /// The text's own ink over the acted-on range.
    Color,
}

impl CharSlot {
    /// The attribute this slot's colour lives in.
    pub fn kind(self) -> mastik_core::CharAttrKind {
        match self {
            CharSlot::Decoration(side) => side.kind(),
            CharSlot::Color => mastik_core::CharAttrKind::Color,
        }
    }

    /// The `PaintSlot` that names this; the round trip of [`PaintSlot::char_scoped`].
    pub fn paint_slot(self) -> PaintSlot {
        match self {
            CharSlot::Decoration(side) => PaintSlot::TextDecoration(side),
            CharSlot::Color => PaintSlot::TextColor,
        }
    }

    /// What the swatch says on hover, given whether the slot holds its own colour
    /// and whether what it inherits is a gradient.
    ///
    /// The inherited state reads differently per slot: a decoration inherits the
    /// text's ink, the text inherits the layer's fill.
    pub fn swatch_tooltip(self, has_own: bool, inherits_gradient: bool) -> &'static str {
        match (self, has_own, inherits_gradient) {
            (_, true, _) => "Edit this colour",
            // Taking a colour of its own cannot keep the gradient:
            // `write_char_slot` collapses one to its first stop.
            (CharSlot::Decoration(_), false, true) => {
                "Inherited from the text's gradient — click to take its first colour as \
                 this line's own"
            }
            (CharSlot::Decoration(_), false, false) => {
                "Inherited from the text — click to give it its own"
            }
            (CharSlot::Color, false, true) => {
                "Inherited from the layer's gradient fill — click to take its first \
                 colour as this text's own"
            }
            (CharSlot::Color, false, false) => {
                "Inherited from the layer's fill — click to give this text its own colour"
            }
        }
    }

    /// What the row's reset button puts the colour back to.
    pub fn reset_tip(self) -> (&'static str, &'static str) {
        match self {
            CharSlot::Decoration(_) => (
                "Reset to the text's own colour",
                "Already the text's own colour",
            ),
            CharSlot::Color => ("Reset to the layer's fill", "Already the layer's fill"),
        }
    }
}

/// Which of the three slot verbs a character-scoped write is performing.
///
/// Named rather than an `Option<&Response>`: the third state is "a response, and do
/// not commit on it".
#[derive(Clone, Copy)]
pub enum CharWrite<'a> {
    /// A click, or a hex typed and committed: write it now.
    Commit,
    /// A key step: write it now, folding into the run of `verb` before it, so a
    /// held arrow is one undo step (`EditorSession::commit_run`).
    Step(&'static str),
    /// A drag: preview each frame, commit once on release.
    Valve(&'a egui::Response),
    /// A pointer down on a colour control that has not travelled far enough to be a
    /// drag: show it, commit nothing.
    Preview,
}

impl PaintSlot {
    /// The character-scoped slot this is, or `None` for the ones whose write is an
    /// ordinary transaction.
    ///
    /// The one predicate all three slot verbs ask, so none can forget a slot the
    /// others divert.
    pub fn char_scoped(self) -> Option<CharSlot> {
        match self {
            PaintSlot::TextDecoration(side) => Some(CharSlot::Decoration(side)),
            PaintSlot::TextColor => Some(CharSlot::Color),
            _ => None,
        }
    }

    /// The Settings colour this is, or `None` for every slot that writes the
    /// document. The one predicate every slot verb asks, as [`Self::char_scoped`] is.
    pub fn pref_scoped(self) -> Option<PrefColour> {
        match self {
            PaintSlot::Pref(p) => Some(p),
            _ => None,
        }
    }

    /// Whether this slot can hold a gradient.
    ///
    /// This answers whether the picker's gradient tabs are live (they are shown
    /// disabled otherwise), not whether they are drawn. The canvas ground is one
    /// clear colour and a guide a hairline; a Group Colors row sits in a list of
    /// solid colours; `Decoration::color`, `Shadow::color` and `LayoutGrid::color` are
    /// one `Color` (grids are flat polygons in `CanvasRenderer::draw_layout_grids`);
    /// and a run colour is a model decision, since a ramp pinned to a reflowing run
    /// box would move as you type (`TextStyle::color` is a `Color`).
    pub fn takes_gradients(self) -> bool {
        !matches!(
            self,
            PaintSlot::Canvas
                | PaintSlot::Guide
                | PaintSlot::GroupColor(_)
                | PaintSlot::TextDecoration(_)
                | PaintSlot::TextColor
                | PaintSlot::Effect(..)
                | PaintSlot::Grid(_)
                | PaintSlot::Duotone(..)
                | PaintSlot::VarCell(..)
                | PaintSlot::Pref(_)
                | PaintSlot::Chart(_)
                | PaintSlot::Backdrop(_)
        )
    }

    /// Whether this slot has an opacity worth showing. The canvas ground has nothing
    /// behind it to be transparent against, a guide faded to nothing is a deleted
    /// guide, and a duotone end's alpha is never read.
    pub fn takes_alpha(self) -> bool {
        !matches!(
            self,
            PaintSlot::Canvas
                | PaintSlot::Guide
                | PaintSlot::Pref(PrefColour::Guide)
                | PaintSlot::Duotone(..)
        )
    }
}

/// Colour `end` of an effect, as [`PaintSlot::Effect`] names it: a shadow's one
/// at 0, a glass's rim at 0, a two-colour noise's first or second. `None` for a
/// kind or an end with no colour, a multicolour noise's included, which closes a
/// picker left open on it.
pub fn effect_colour(kind: &mastik_core::EffectKind, end: usize) -> Option<Color> {
    use mastik_core::EffectKind as E;
    match kind {
        E::DropShadow(s) | E::InnerShadow(s) if end == 0 => Some(s.color),
        E::Glass(g) if end == 0 => Some(g.rim.color),
        E::Noise(n) if !n.multi => n.colors.get(end).copied(),
        _ => None,
    }
}

/// Write `colour` as [`effect_colour`] reads it; `false` where there is no such
/// colour to write.
pub fn set_effect_colour(kind: &mut mastik_core::EffectKind, end: usize, colour: Color) -> bool {
    use mastik_core::EffectKind as E;
    match kind {
        E::DropShadow(s) | E::InnerShadow(s) if end == 0 => s.color = colour,
        E::Glass(g) if end == 0 => g.rim.color = colour,
        E::Noise(n) if !n.multi && end < 2 => n.colors[end] = colour,
        _ => return false,
    }
    true
}
