//! The handlers for a frame's chart and list descriptions and the document's
//! data sets. None of them dirties a layer: what a chart or a list draws is
//! written by the regeneration in the same step, and a data set is never drawn.

use crate::document::Document;
use crate::id::NodeId;
use crate::list::{DataSet, DataSetId, ListRule};
use crate::node::NodeKind;
use crate::op::{OpError, Operation};

impl Document {
    /// **A chart keeps its parts** under a new description, so undoing an edit
    /// never puts back a parts list a later regeneration replaced; only a chart
    /// made from none (a flatten undone) takes the parts it is given.
    pub(in crate::document) fn op_set_chart(
        &mut self,
        id: NodeId,
        chart: &Option<Box<crate::chart::Chart>>,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let mut chart = chart.clone();
        if let Some(c) = &mut chart {
            if !matches!(node.kind, NodeKind::Artboard { .. }) {
                return Err(OpError::WrongKindForOp);
            }
            if let Some(now) = &node.chart {
                c.parts = now.parts.clone();
                c.minted = now.minted;
                c.grounded = now.grounded;
                // Stale once the description differs, so settle regenerates.
                c.generated = now.generated.filter(|_| now.same_description(c));
            }
            c.validate().map_err(OpError::BadChart)?;
        }
        let old = std::mem::replace(&mut node.chart, chart);
        Ok(Operation::SetChart { id, chart: old })
    }

    pub(in crate::document) fn op_set_chart_parts(
        &mut self,
        id: NodeId,
        parts: &[(crate::chart::PartKey, NodeId)],
        at: Option<[f64; 2]>,
        ground: Option<peniko::Color>,
    ) -> Result<Operation, OpError> {
        if ground.is_some_and(|c| !crate::limits::color_is_finite(c))
            || at.is_some_and(|a| !a.iter().all(|v| v.is_finite()))
        {
            return Err(OpError::NonFinite);
        }
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        let chart = node.chart.as_mut().ok_or(OpError::WrongKindForOp)?;
        let old = std::mem::replace(&mut chart.parts, parts.to_vec());
        let old_at = std::mem::replace(&mut chart.generated, at);
        let old_ground = std::mem::replace(&mut chart.grounded, ground);
        // The inverse leaves the mark: an undone part's id stays spent.
        let actor = crate::chart::part_actor(id);
        chart.minted = parts
            .iter()
            .filter(|(_, p)| p.actor == actor)
            .map(|(_, p)| p.seq)
            .fold(chart.minted, u64::max);
        chart.validate().map_err(OpError::BadChart)?;
        Ok(Operation::SetChartParts {
            id,
            parts: old,
            at: old_at,
            ground: old_ground,
        })
    }

    /// A list keeps nothing of the description it replaces: its copies are
    /// written by the regeneration in the same step.
    pub(in crate::document) fn op_set_list(
        &mut self,
        id: NodeId,
        list: &Option<Box<crate::list::List>>,
    ) -> Result<Operation, OpError> {
        let node = self.nodes.get_mut(&id).ok_or(OpError::NoSuchNode(id))?;
        if let Some(l) = list {
            if !matches!(node.kind, NodeKind::Artboard { .. }) {
                return Err(OpError::BadList(ListRule::NotAFrame));
            }
            l.validate(id).map_err(OpError::BadList)?;
        }
        let old = std::mem::replace(&mut node.list, list.clone());
        Ok(Operation::SetList { id, list: old })
    }

    pub(in crate::document) fn op_set_data_set(
        &mut self,
        id: DataSetId,
        set: &Option<Box<DataSet>>,
    ) -> Result<Operation, OpError> {
        if let Some(s) = set {
            if s.id != id {
                return Err(OpError::BadList(ListRule::BadTable));
            }
            s.validate().map_err(OpError::BadList)?;
        }
        let at = self.data.iter().position(|d| d.id == id);
        let old = match (at, set) {
            (Some(i), Some(s)) => Some(std::mem::replace(&mut self.data[i], (**s).clone())),
            (Some(index), None) => {
                let set = Box::new(self.data.remove(index));
                return Ok(Operation::InsertDataSet { set, index });
            }
            (None, Some(s)) => {
                self.data.push((**s).clone());
                None
            }
            (None, None) => None,
        };
        Ok(Operation::SetDataSet {
            id,
            set: old.map(Box::new),
        })
    }

    pub(in crate::document) fn op_insert_data_set(
        &mut self,
        set: &DataSet,
        index: usize,
    ) -> Result<Operation, OpError> {
        if self.data.iter().any(|d| d.id == set.id) {
            return Err(OpError::BadList(ListRule::BadTable));
        }
        if index > self.data.len() {
            return Err(OpError::IndexOutOfRange);
        }
        set.validate().map_err(OpError::BadList)?;
        self.data.insert(index, set.clone());
        Ok(Operation::SetDataSet {
            id: set.id,
            set: None,
        })
    }
}
