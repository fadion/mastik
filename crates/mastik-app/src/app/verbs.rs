//! The selection and arrangement verbs that live on the app: select all, same and
//! inverse, nudge and size steps, restack, group and ungroup, frame, the component
//! verbs, duplicate and delete.

use super::*;

impl MastikApp {
    /// Ctrl+D: a copy in place, then — for a copy of a copy ([`CloneChain`]) — a copy
    /// that repeats however far the last one was moved, so repeated presses lay out a row.
    pub(crate) fn duplicate_selection(&mut self) {
        if self.duplicate_guides() {
            return;
        }
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        let step = self.clone_step(&ids);
        let placements = build::duplicate_placements(&self.session.doc, &ids);
        // A duplicate lands in its own document: no pictures or kits to carry.
        self.insert_all(
            placements,
            "Duplicated",
            step,
            &[],
            &[],
            &Default::default(),
            &[],
        );

        let mut made = build::outermost(&self.session.doc, self.session.selection.ids());
        made.sort();
        self.clones = made
            .first()
            .and_then(|&first| self.origin_of(first))
            .map(|at| CloneChain {
                last: made,
                placed_at: at,
                step,
            });
    }

    /// How far the next duplicate of `ids` is offset: zero unless they are the chain's
    /// last clones, then how far they have moved since (or, if unmoved, the step
    /// already being repeated).
    pub(super) fn clone_step(&self, ids: &[NodeId]) -> Vec2 {
        let mut ids = ids.to_vec();
        ids.sort();
        let Some(chain) = self.clones.as_ref().filter(|c| c.last == ids) else {
            return Vec2::ZERO;
        };
        let Some(now) = ids.first().and_then(|&id| self.origin_of(id)) else {
            return Vec2::ZERO;
        };
        let moved = now - chain.placed_at;
        if moved.hypot() > 1e-6 {
            moved
        } else {
            chain.step
        }
    }

    /// A node's origin in world space, which the clone chain measures movement against.
    pub(super) fn origin_of(&self, id: NodeId) -> Option<Point> {
        Some(self.session.resolved.world_transform(id)? * Point::ZERO)
    }

    pub(crate) fn delete_selection(&mut self) {
        if !self.session.selection.guides().is_empty() {
            self.remove_selected_guides();
            return;
        }
        // Counted before the delete, which bakes them (`live_brush::orphaned`).
        let baked = mastik_core::live_brush::orphaned(
            &self.session.doc,
            &build::outermost(&self.session.doc, self.session.selection.ids()),
        )
        .len();
        // Likewise the pattern fills that tile what goes.
        let unsourced = mastik_core::pattern::orphaned(
            &self.session.doc,
            &build::outermost(&self.session.doc, self.session.selection.ids()),
        );
        let Some(d) = self.delete_layers() else {
            return;
        };
        if unsourced > 0 {
            let what = match &d.name {
                Some(name) => format!("“{name}”"),
                None => crate::ui::count(d.count, "layer"),
            };
            let fills = match unsourced {
                1 => "1 pattern fill lost its source".to_string(),
                n => format!("{n} pattern fills lost their source"),
            };
            let baked = match baked {
                0 => String::new(),
                n => format!(" · baked the {} it brushed", crate::ui::count(n, "layer")),
            };
            return self
                .session
                .info(format!("Deleted {what} — {fills}{baked} · Ctrl+Z to undo"));
        }
        if baked > 0 {
            let what = match &d.name {
                Some(name) => name.clone(),
                None => crate::ui::count(d.count, "layer"),
            };
            return self.session.info(format!(
                "Deleted {what} · baked the {} it brushed",
                crate::ui::count(baked, "layer")
            ));
        }
        let lost = playing_without(&d.lost);
        self.session.info(match (d.guides, d.detached, d.name) {
            (_, n @ 1.., Some(name)) => format!(
                "Deleted “{name}” — {} detached{lost} · Ctrl+Z to undo",
                crate::ui::count(n, "instance")
            ),
            (_, n @ 1.., None) => format!(
                "Deleted {} — {} detached{lost} · Ctrl+Z to undo",
                crate::ui::count(d.count, "layer"),
                crate::ui::count(n, "instance")
            ),
            (0, _, _) => format!("Deleted {}", crate::ui::count(d.count, "layer")),
            (n, _, _) => format!(
                "Deleted {} and {}",
                crate::ui::count(d.count, "layer"),
                crate::ui::count(n, "guide")
            ),
        });
    }

    /// Delete the selected layers in one commit and say what that did; `None` when
    /// nothing was selected or the commit refused. Shared by [`Self::delete_selection`]
    /// and [`Self::cut_selection`].
    pub(super) fn delete_layers(&mut self) -> Option<Deleted> {
        let ids = build::outermost(&self.session.doc, self.session.selection.ids());
        if ids.is_empty() {
            return None;
        }
        // The registry's `delete_node` edit: the frames' guides, the layers, and the
        // relinks that detach a deleted main's instances. Counted for the status line.
        let tx = build::delete(&self.session.doc, &ids);
        let guides =
            tx.0.iter()
                .filter(|op| matches!(op, Operation::RemoveGuide { .. }))
                .count();
        let detached =
            tx.0.iter()
                .filter(|op| {
                    matches!(op, Operation::SetLink { id, link: None }
                    if mastik_core::component::instance_root(&self.session.doc, *id) == Some(*id))
                })
                .count();
        let lost = mastik_core::keying::stranded_dropped(&self.session.doc, &tx);
        // For the message, so as drawn.
        let name = match ids.as_slice() {
            [one] => (self.session.doc.get(*one).is_some())
                .then(|| crate::private::layer(&self.session.doc, *one).into_owned()),
            _ => None,
        };
        // Every link into what goes, read before the commit, so a cut can give them back.
        let doc = &self.session.doc;
        let going: HashSet<NodeId> = build::subtree_nodes(doc, &ids).into_iter().collect();
        let pages: Vec<NodeId> = doc.page_ids().collect();
        let held: Vec<(NodeId, NodeId, Option<NodeId>)> = build::subtree_nodes(doc, &pages)
            .into_iter()
            .filter(|id| !going.contains(id))
            .filter_map(|id| {
                let n = doc.get(id)?;
                Some((id, n.link()?, n.swap()))
            })
            .filter(|(_, src, _)| going.contains(src))
            .collect();
        if !self.session.commit(tx) {
            return None;
        }
        self.session.selection.clear();
        let links = held
            .into_iter()
            .filter_map(|(id, src, swap)| {
                let n = self.session.doc.get(id)?;
                (n.link() != Some(src)).then(|| TakenLink {
                    id,
                    was: (src, swap),
                    left: (n.link(), n.swap()),
                })
            })
            .collect();
        Some(Deleted {
            count: ids.len(),
            guides,
            detached,
            lost,
            name,
            links,
        })
    }

    pub(crate) fn child_count(&self, parent: NodeId) -> usize {
        self.session
            .doc
            .get(parent)
            .map(|n| n.children().len())
            .unwrap_or(0)
    }
}
