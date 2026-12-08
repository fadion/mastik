//! mastik-export — SVG, PDF, PNG, JPEG, WebP, the AI-handoff JSON snapshot, and code
//! export's HTML/CSS ([`mod@code`]) (§7).
//!
//! SVG is a pure function of core state (also a model-completeness gate), and PDF
//! is that SVG converted ([`mod@pdf`]). PNG,
//! JPEG and WebP go through the CPU renderer (no GPU) and differ only in the
//! encoder at the end; ICO and ICNS ([`mod@icon`]) render once per size. The snapshot is the stable public projection MCP read tools return,
//! versioned independently of the save format.
//!
//! All the writers take a *set of subtrees* as well as the whole page — `svg_of`,
//! `png_of` — because "export the selection" is a question a viewport cannot
//! answer: a box drawn round some layers also contains whatever overlaps it.
//!
//! [`mod@plan`] sits above them and is the one place a saved [`ExportSpec`] is turned
//! into numbers and filenames, so the app's panel, the CLI and the zip cannot come
//! to disagree about what a layer's export settings mean.
//!
//! [`ExportSpec`]: mastik_core::ExportSpec

// No crate-wide `#![allow(dead_code)]`: it would hide a private helper that lost its
// last caller, which the lint otherwise reports.
//
// The rustdoc gate, and why one of the three lints is allowed: see `mastik_core`'s
// crate doc (§15 D296).
#![deny(rustdoc::broken_intra_doc_links, rustdoc::invalid_html_tags)]
#![allow(rustdoc::private_intra_doc_links)]

pub mod agent;
pub mod code;
mod css_motion;
pub mod foreign;
pub mod media;
pub mod pdf;
pub mod plan;
pub mod prototype;
pub mod raster;
pub mod stand_in;
pub mod svg;
mod svg_motion;
pub mod tokens;

pub use agent::{context, contrast, review, snapshot};
pub use code::motion_blocker;
pub use foreign::{pdf_in, penpot, sketch};
pub use media::{clip, clip_feed, video};
pub use plan::{PlanOptions, PlannedFile, plan};
pub use prototype::flow_map;
pub use raster::{icon, jpeg, png, webp};
pub use snapshot::{Snapshot, snapshot};
pub use stand_in::{mesh, pattern};
pub use tokens::{dtcg, dtcg_in};

use mastik_core::kurbo::Rect;
use mastik_core::{NodeId, Resolved};

/// The world box `origins` occupy together, or `None` when not one of them has
/// bounds at all — an empty set, or ids naming nothing.
///
/// Spelled once because both writers frame from it and they must agree: an SVG's
/// `viewBox` and a PNG's pixel grid describing different boxes is a difference
/// nobody would see until the two files were laid over each other.
///
/// **`None` rather than a fallback box**, deliberately. The two callers want
/// different answers to "there is nothing here" — the CLI frames a 512-square so a
/// blank document still writes a valid file, the SVG writer a 100-square — and a
/// helper that picked one would have the other quietly overriding it.
///
/// **`ink_bounds`, not `world_bounds`** (§5.3a). An export is a picture of what
/// the layer *draws*, and a drop shadow is drawn outside the layer's own box — so
/// framing from the editing box crops the shadow off at the layer's edge, which
/// is the whole reason those are two questions. The two are equal wherever
/// nothing draws past the box; a mitre point, a square cap, a glyph past a
/// trimmed text box or an effect does, and the export frames it whole.
///
/// It is the selection outline and the inspector's W/H that want the other one,
/// and neither comes through here.
pub fn extent(res: &Resolved, origins: &[NodeId]) -> Option<Rect> {
    origins
        .iter()
        .filter_map(|id| res.ink_bounds(*id))
        .reduce(|a: Rect, b| a.union(b))
}

/// `origins` without the slices among them, which are never drawn and so frame
/// nothing, as a container lends none of a slice's box to its own.
pub fn drawn_origins(doc: &mastik_core::Document, origins: &[NodeId]) -> Vec<NodeId> {
    origins
        .iter()
        .copied()
        .filter(|id| {
            !matches!(
                doc.get(*id).map(|n| n.kind()),
                Some(mastik_core::NodeKind::Slice { .. })
            )
        })
        .collect()
}

/// Whether `id` sits in a pinned plain group or boolean, through nested plain
/// groups — one whose insets scale its contents with its box. A design file's
/// constraints are each layer's own, so such a layer is written as scaling on
/// both axes; its own insets are inert there.
pub(crate) fn scales_with_group(doc: &mastik_core::Document, id: NodeId) -> bool {
    doc.ancestors(id)
        .map_while(|a| doc.get(a))
        .take_while(|p| mastik_core::container::placed_by_contents(p.kind(), p.display()))
        .any(|p| p.insets().is_authored())
}
