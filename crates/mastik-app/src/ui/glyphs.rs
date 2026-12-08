//! A layer's kind glyph: the one picture the layers tree, the inspector, the
//! palette and every list that names a layer show for it, so a kind wears the
//! same glyph everywhere.

use crate::theme::{self, color, icon};
use eframe::egui;
use mastik_core::NodeKind;

/// The glyph for one boolean operation. Beside [`node_icon`] because the tree and
/// the inspector's dropdown both draw it and must show the same picture.
pub(crate) fn op_glyph(op: mastik_core::BoolOp) -> &'static str {
    match op {
        mastik_core::BoolOp::Union => icon::UNITE_SQUARE,
        mastik_core::BoolOp::Subtract => icon::SUBTRACT_SQUARE,
        mastik_core::BoolOp::Intersect => icon::INTERSECT_SQUARE,
        mastik_core::BoolOp::Exclude => icon::EXCLUDE_SQUARE,
    }
}

/// The layers-tree icon (glyph + resting colour) for a node.
pub(crate) fn node_icon(node: &mastik_core::Node) -> (&'static str, egui::Color32) {
    let (glyph, ink) = node_glyph(node);
    (glyph, ink.colour())
}

/// A kind glyph's resting ink as a role, read against the palette when painted,
/// so a caller that keeps it across frames follows a theme change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GlyphInk {
    Muted,
    Accent,
}

impl GlyphInk {
    pub(crate) fn colour(self) -> egui::Color32 {
        match self {
            Self::Muted => theme::text::muted(),
            Self::Accent => color::accent_400(),
        }
    }
}

/// [`node_icon`] with the ink as its role. A chart wears the chart glyph, since
/// it is a frame only in how it is built.
pub(crate) fn node_glyph(node: &mastik_core::Node) -> (&'static str, GlyphInk) {
    match node.chart() {
        Some(_) => (icon::CHART, GlyphInk::Accent),
        None => kind_glyph(node.kind()),
    }
}

/// The glyph of a kind before any node has it (the container-kind menu's rows):
/// [`node_glyph`] for a node that is not a chart.
pub(crate) fn kind_glyph(kind: &NodeKind) -> (&'static str, GlyphInk) {
    use GlyphInk::{Accent, Muted};
    match kind {
        NodeKind::Root => (icon::SELECTION, Muted),
        NodeKind::Artboard { .. } => (icon::FRAME, Accent),
        NodeKind::Group => (icon::SELECTION, Muted),
        NodeKind::Rect { .. } => (icon::SQUARE, Muted),
        NodeKind::Ellipse { .. } => (icon::CIRCLE, Muted),
        NodeKind::Polygon { .. } => (icon::TRIANGLE, Muted),
        NodeKind::Star { .. } => (icon::STAR, Muted),
        NodeKind::Line { .. } => (icon::LINE_SEGMENT, Muted),
        // The tools' own glyphs, as a polygon's and a star's are theirs.
        NodeKind::Spiral { .. } => (icon::SPIRAL, Muted),
        NodeKind::Arc { .. } => (icon::ARC, Muted),
        NodeKind::Path { .. } => (icon::POLYGON, Accent),
        NodeKind::Text { .. } => (icon::TEXT_T, Muted),
        NodeKind::Slice { .. } => (icon::KNIFE, Muted),
        // Accent, like `Path`, with the operation's own glyph: the name can be
        // renamed away, the icon cannot.
        NodeKind::Boolean { op } => (op_glyph(*op), Accent),
    }
}
