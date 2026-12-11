//! The Chart card's head picture: the chart's own description drawn through
//! its generator at tile size, on a scratch document, so every option, colour
//! and theme shows as it does on the canvas. Its table is cut to a few rows so
//! the marks read at this size and a long table costs nothing. The parts the
//! open tab edits stay lit and the rest fade to a fifth; the parts a click can
//! open are answered as regions in the picture's own points.

use eframe::egui;
use mastik_core::chart::{Chart, ChartKind, PartRole};
use mastik_core::kurbo::{Affine, Point};
use mastik_core::peniko::Color;
use mastik_core::{
    Document, IdSource, NodeId, Operation, Resolved, Transaction, edit as core_edit,
};
use std::collections::HashMap;

/// World units the scratch chart is drawn at per picture point: the chart's
/// own text sizes (a 10-point tick label) come out near 6 points, which a
/// tile of this size can hold.
const SCALE: f64 = 1.75;
/// What an unlit part keeps of its opacity.
const FADED: f32 = 0.2;
/// The least height a reference line's region is given, so a hairline can be
/// clicked.
const LINE_HIT: f32 = 8.0;

/// A part of the picture that answers a click by opening its tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::panels) enum Part {
    Marks,
    ValueAxis,
    CategoryAxis,
    Legend,
    References,
}

/// Which parts stay lit: those the open tab edits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(in crate::panels) enum Lit {
    Data,
    Marks,
    /// The value axis when true, else the category axis.
    Axis(bool),
    Labels,
    References,
}

/// The groups the generator's roles fall into, for lighting.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Group {
    Marks,
    Ground,
    Grid,
    ValueAxis,
    CategoryAxis,
    Legend,
    Values,
    Words,
    References,
    /// A container with no group of its own (the body, the plot): lit when
    /// anything it holds is.
    Frame,
}

fn group(role: PartRole) -> Group {
    use PartRole as R;
    match role {
        R::Bar
        | R::Line
        | R::Area
        | R::Point
        | R::Slice
        | R::Stem
        | R::Head
        | R::Connector
        | R::Track
        | R::Flow
        | R::SankeyNode => Group::Marks,
        R::Ground => Group::Ground,
        R::Grid | R::Gridline => Group::Grid,
        R::ValueAxis => Group::ValueAxis,
        R::CategoryAxis => Group::CategoryAxis,
        R::Legend | R::LegendItem | R::LegendSwatch | R::LegendLabel => Group::Legend,
        R::Values | R::ValueLabel | R::Total | R::EndLabel | R::LeaderLine | R::NodeLabel => {
            Group::Values
        }
        R::TickLabel | R::CategoryLabel | R::AxisTitle => Group::Words,
        R::References | R::Band | R::Reference | R::ReferenceLabel => Group::References,
        // A pie's or radar's frame holds its labels and grid, a Sankey's nodes
        // their labels: containers, lit only through what they hold.
        R::Body
        | R::Plot
        | R::AxisLine
        | R::Tick
        | R::Series
        | R::PieFrame
        | R::Connectors
        | R::Flows
        | R::Nodes => Group::Frame,
    }
}

/// Whether a part of `g` stays lit under `lit`.
fn lights(lit: Lit, g: Group) -> bool {
    match lit {
        Lit::Data => matches!(g, Group::Marks | Group::Legend),
        Lit::Marks => matches!(g, Group::Marks | Group::Ground),
        Lit::Axis(true) => matches!(g, Group::ValueAxis | Group::Grid),
        Lit::Axis(false) => matches!(g, Group::CategoryAxis | Group::Grid),
        Lit::Labels => matches!(g, Group::Values | Group::Legend | Group::Words),
        Lit::References => g == Group::References,
    }
}

/// How many rows of its table the picture draws for a chart of `kind`.
fn rows_for(kind: ChartKind) -> usize {
    match kind {
        ChartKind::Scatter => 80,
        ChartKind::Sankey => 40,
        _ => 8,
    }
}

/// A picture drawn: straight-alpha RGBA8, its size in pixels, and the parts a
/// click opens, in the picture's points.
pub(in crate::panels) struct Drawn {
    pub rgba: Vec<u8>,
    pub px: [u32; 2],
    pub regions: Vec<(Part, egui::Rect)>,
}

/// A generated chart's parts, each key with the layer it made.
type Parts = Vec<(mastik_core::chart::PartKey, NodeId)>;

/// A document holding `chart`'s sample, `size` points big on `ground`,
/// generated and settled: the document, the chart's frame and its parts.
fn generated(chart: &Chart, ground: Color, size: egui::Vec2) -> Option<(Document, NodeId, Parts)> {
    let mut sample = chart.clone();
    sample.parts = Vec::new();
    sample.generated = None;
    sample.grounded = None;
    sample.minted = 0;
    sample.data = None;
    sample.source = None;
    sample.table.rows.truncate(rows_for(chart.kind));

    let mut ids = IdSource::new(7);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let page = doc.first_page();
    let frame = ids.mint();
    let world = egui::vec2(size.x, size.y) * SCALE as f32;
    let tx: Transaction = core_edit::create_chart(
        frame,
        page,
        0,
        Affine::IDENTITY,
        Point::ZERO,
        Point::new(f64::from(world.x), f64::from(world.y)),
        Some(ground),
        sample,
    );
    doc.apply(&tx).ok()?;
    let _ = Resolved::settled(&mut doc);
    let parts = doc.get(frame)?.chart()?.parts.clone();
    Some((doc, frame, parts))
}

/// `chart` drawn `size` points big at `ppp` pixels a point on `ground`, the
/// parts `lit` names lit. Bound brushes must be resolved first.
pub(in crate::panels) fn draw(
    chart: &Chart,
    ground: Color,
    size: egui::Vec2,
    ppp: f32,
    lit: Lit,
) -> Drawn {
    let px = [
        ((size.x * ppp).round() as u32).max(1),
        ((size.y * ppp).round() as u32).max(1),
    ];
    let blank = || Drawn {
        rgba: vec![0; (px[0] * px[1] * 4) as usize],
        px,
        regions: Vec::new(),
    };
    let Some((doc, frame, parts)) = generated(chart, ground, size) else {
        return blank();
    };
    let world = egui::vec2(size.x, size.y) * SCALE as f32;

    // A part fades when nothing in it is lit and its parent does not fade
    // already, so no part is faded twice.
    let by_node: HashMap<NodeId, PartRole> = parts.iter().map(|(k, n)| (*n, k.role)).collect();
    let lit_self = |n: NodeId| by_node.get(&n).is_some_and(|r| lights(lit, group(*r)));
    let lit_up = |n: NodeId| {
        std::iter::once(n)
            .chain(
                doc.ancestors(n)
                    .take_while(|p| *p != frame && by_node.contains_key(p)),
            )
            .any(lit_self)
    };
    let mut any_lit_below: HashMap<NodeId, bool> = HashMap::new();
    for (_, n) in &parts {
        if lit_up(*n) {
            for a in doc
                .self_and_ancestors(*n)
                .take_while(|a| by_node.contains_key(a))
            {
                any_lit_below.insert(a, true);
            }
        }
    }
    let dark = |n: &NodeId| !any_lit_below.get(n).copied().unwrap_or(false);
    let ops: Vec<Operation> = parts
        .iter()
        .filter(|(k, n)| {
            group(k.role) != Group::Ground
                && dark(n)
                && doc
                    .get(*n)
                    .and_then(|x| x.parent())
                    .is_none_or(|p| !by_node.contains_key(&p) || !dark(&p))
        })
        .filter_map(|(_, n)| {
            let now = doc.get(*n)?.opacity();
            Some(Operation::SetOpacity {
                id: *n,
                opacity: now * FADED,
            })
        })
        .collect();
    // Drawn as a preview: the document keeps a chart's parts to its generator.
    let res = Resolved::rebuild(&doc);
    let fades = mastik_render::RenderOverrides::from_transaction(&doc, &res, &Transaction(ops))
        .unwrap_or_default();

    let to_pt = |r: mastik_core::kurbo::Rect| {
        let k = 1.0 / SCALE as f32;
        egui::Rect::from_min_max(
            egui::pos2(r.x0 as f32 * k, r.y0 as f32 * k),
            egui::pos2(r.x1 as f32 * k, r.y1 as f32 * k),
        )
    };
    let bounds_of = |roles: &[PartRole]| {
        parts
            .iter()
            .filter(|(k, _)| roles.contains(&k.role))
            .filter_map(|(_, n)| res.world_bounds(*n))
            .map(to_pt)
            .reduce(|a, b| a.union(b))
    };
    let mut regions = Vec::new();
    if let Some(r) = bounds_of(&[PartRole::Plot]).or_else(|| bounds_of(&[PartRole::Body])) {
        regions.push((Part::Marks, r));
    }
    // A radar's axis frames are its whole square, so as regions they would cover
    // the marks and each other; it has no axis strip to point at.
    let axes = chart.kind.rect_plot();
    for (part, role) in [
        (Part::ValueAxis, PartRole::ValueAxis),
        (Part::CategoryAxis, PartRole::CategoryAxis),
        (Part::Legend, PartRole::Legend),
    ] {
        if part != Part::Legend && !axes {
            continue;
        }
        if let Some(r) = bounds_of(&[role]) {
            regions.push((part, r));
        }
    }
    for (k, n) in &parts {
        if matches!(k.role, PartRole::Reference | PartRole::Band)
            && let Some(r) = res.world_bounds(*n).map(to_pt)
        {
            let grow = ((LINE_HIT - r.height()) / 2.0).max(0.0);
            let grow_x = ((LINE_HIT - r.width()) / 2.0).max(0.0);
            regions.push((Part::References, r.expand2(egui::vec2(grow_x, grow))));
        }
    }

    let vp = mastik_render::Viewport {
        view: mastik_core::kurbo::Rect::new(0.0, 0.0, f64::from(world.x), f64::from(world.y)),
        pixel_size: (px[0], px[1]),
    };
    let (rgba, w, h) = mastik_render::VelloCpuRenderer::new().render_subtrees_with(
        &doc,
        &res,
        &vp,
        &mastik_render::ImageStore::new(),
        &[frame],
        &fades,
    );
    Drawn {
        rgba,
        px: [w, h],
        regions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On every kind, with its labels on, a part of the Marks group holds only
    /// marks: a container of labels or grid is a Frame, lit only through what
    /// it holds, so Marks and Data never light them through their parent. (An
    /// axis holds its tick labels on purpose: the Axes tab edits them.)
    /// flip: `group` putting `PieFrame` in the Marks group → fails at the pie's values.
    #[test]
    fn a_marks_part_holds_only_marks() {
        let size = egui::vec2(256.0, 160.0);
        for kind in ChartKind::ALL {
            let mut chart = Chart::sample(kind);
            chart.options.values.position = mastik_core::chart::ValuePosition::Inside;
            let (doc, _, parts) = generated(&chart, Color::WHITE, size).expect("generated");
            let role: HashMap<NodeId, PartRole> = parts.iter().map(|(k, n)| (*n, k.role)).collect();
            for (k, n) in &parts {
                let g = group(k.role);
                if g == Group::Frame {
                    continue;
                }
                for a in doc.ancestors(*n) {
                    let Some(r) = role.get(&a) else { break };
                    let up = group(*r);
                    assert!(
                        up != Group::Marks || g == Group::Marks,
                        "{kind:?}: {:?} holds {:?}",
                        r,
                        k.role
                    );
                }
            }
        }
    }
}
