//! A chart frame for suites that need one without regenerating it.

use mastik_core::chart::{Chart, ChartKind, PartKey, PartRole};
use mastik_core::{NodeId, Operation};

/// The ops that make frame `frame` a sample column chart whose one part is
/// `part`, already created under it: what a regeneration writes, so the part is
/// the chart's.
pub fn adopt(frame: NodeId, part: NodeId) -> [Operation; 2] {
    [
        Operation::SetChart {
            id: frame,
            chart: Some(Box::new(Chart::sample(ChartKind::Column))),
        },
        Operation::SetChartParts {
            id: frame,
            parts: vec![(
                PartKey {
                    role: PartRole::Bar,
                    series: 1,
                    index: 0,
                },
                part,
            )],
            at: None,
            ground: None,
        },
    ]
}
