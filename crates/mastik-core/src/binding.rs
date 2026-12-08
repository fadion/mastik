//! Where a layer can read a variable: every bindable place of a node, and the
//! one walk over the places a node binds. The walks that ask which variables a
//! layer reads — dirtying, usage counts, carrying a copy, vendoring, the
//! families of a binding — read this list rather than naming the fields again.
//!
//! The write side (bind, detach, keep through an edit) is per field in
//! `build::bind`, since each field has its own literal to write.

use crate::build::BoundField;
use crate::item::ItemId;
use crate::node::Node;
use crate::variable::{Field, VarId};

/// One place on a layer a variable can bind.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// A fill's colour, by its index in the list, as `BoundField` names it.
    Fill(usize),
    /// A stroke's colour, by its index.
    Stroke(usize),
    /// A stroke's width, by its item id.
    StrokeWidth(ItemId),
    /// An effect's number by its item id and `EffectVars` place: X, Y, blur, spread.
    Effect(ItemId, usize),
    /// A layout item's limit by its `LimitVars` place.
    Limit(usize),
    /// A corner, 0 top-left clockwise.
    Corner(usize),
    /// A gap or padding side by its `SpacingVars` place.
    Spacing(usize),
    /// A flex container's direction (0) or wrap (1).
    Flow(usize),
    /// Width (0) or height (1).
    Size(usize),
    /// A text's slot by its `TextVars` place: content, family or a type number.
    Text(usize),
    Visible,
    Opacity,
    /// A chart's colour, by its place in `Chart::brushes`.
    Chart(usize),
}

impl Place {
    /// The family of fields the place belongs to, which says the kind of
    /// variable it binds. A chart's colours are fills, whatever its parts draw
    /// them as.
    pub fn family(self) -> Field {
        match self {
            Place::Fill(_) | Place::Chart(_) => Field::Fill,
            Place::Stroke(_) => Field::Stroke,
            Place::StrokeWidth(_) => Field::StrokeWidth,
            Place::Effect(..) => Field::Effect,
            Place::Limit(_) => Field::Limits,
            Place::Corner(_) => Field::Corner,
            Place::Spacing(_) => Field::Spacing,
            Place::Flow(0) => Field::FlexDirection,
            Place::Flow(_) => Field::FlexWrap,
            Place::Size(_) => Field::Size,
            Place::Text(k) => crate::variable::text_slot_field(k),
            Place::Visible => Field::Visible,
            Place::Opacity => Field::Opacity,
        }
    }

    /// The place in `bind_variable`'s terms, which an agent writes back; `None`
    /// for a chart's colour, which is bound through the chart's description.
    pub fn bound_field(self) -> Option<BoundField> {
        use crate::variable::{TEXT_CONTENT, TEXT_FAMILY};
        Some(match self {
            Place::Fill(i) => BoundField::Fill(i),
            Place::Stroke(i) => BoundField::Stroke(i),
            Place::StrokeWidth(item) => BoundField::StrokeWidth(item),
            Place::Effect(item, k) => BoundField::Effect(item, k),
            Place::Limit(k) => BoundField::Limit(k),
            Place::Corner(k) => BoundField::Corner(k),
            Place::Spacing(k) => BoundField::Spacing(1 << k),
            Place::Flow(k) => BoundField::Flow(k),
            Place::Size(k) => BoundField::Size(k),
            Place::Text(TEXT_CONTENT) => BoundField::Content,
            Place::Text(TEXT_FAMILY) => BoundField::Family,
            Place::Text(k) => BoundField::Type(k),
            Place::Visible => BoundField::Visible,
            Place::Opacity => BoundField::Opacity,
            Place::Chart(_) => return None,
        })
    }
}

/// Every place `n` binds, with the variable it reads there: its own fields and
/// its chart's colours. A prototype's variables (what its reactions read and
/// set, an input's) are not places a layer draws, so they are not here.
pub fn bindings(n: &Node) -> impl Iterator<Item = (Place, VarId)> + '_ {
    fn slots<const N: usize>(
        vars: [Option<VarId>; N],
        place: fn(usize) -> Place,
    ) -> impl Iterator<Item = (Place, VarId)> {
        vars.into_iter()
            .enumerate()
            .filter_map(move |(k, v)| Some((place(k), v?)))
    }
    let fills = n
        .paint
        .fills
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some((Place::Fill(i), f.brush.var()?)));
    let strokes = n
        .paint
        .strokes
        .iter()
        .enumerate()
        .filter_map(|(i, s)| Some((Place::Stroke(i), s.brush.var()?)));
    let widths = n
        .paint
        .strokes
        .iter()
        .filter_map(|s| Some((Place::StrokeWidth(s.id), s.width_var?)));
    let effects = n.effects.iter().flat_map(|e| {
        e.vars
            .into_iter()
            .enumerate()
            .filter_map(move |(k, v)| Some((Place::Effect(e.id, k), v?)))
    });
    let chart = n.chart().into_iter().flat_map(|c| {
        c.brushes()
            .enumerate()
            .filter_map(|(k, b)| Some((Place::Chart(k), b.var()?)))
    });
    // The order a copy's carried variables are added in, so it is kept.
    fills
        .chain(strokes)
        .chain(widths)
        .chain(effects)
        .chain(slots(n.corner_vars, Place::Corner))
        .chain(slots(n.spacing_vars, Place::Spacing))
        .chain(slots(n.flow_vars(), Place::Flow))
        .chain(slots(n.size_vars, Place::Size))
        .chain(slots(n.text_vars, Place::Text))
        .chain(slots(n.item.limit_vars, Place::Limit))
        .chain(n.visible_var.map(|v| (Place::Visible, v)))
        .chain(n.opacity_var.map(|v| (Place::Opacity, v)))
        .chain(chart)
}

/// The variables `n` binds, in [`bindings`]' order.
pub fn bound_vars(n: &Node) -> impl Iterator<Item = VarId> + '_ {
    bindings(n).map(|(_, v)| v)
}
