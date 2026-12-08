//! Icon search without the panel: the remote sets' icons and the library's kit
//! icon packs ranked for a query. The assets panel and the MCP's `search_assets`
//! both ask here.

use super::sets::{self, IconSet, SetSpec};
use mastik_core::{NodeId, NodeKind};
use std::sync::Arc;

/// One icon of the results: a remote set's, by where it sits there, or a kit's
/// published main (a set's by its default variant, as `kit::insert` places it).
#[derive(Clone)]
pub(crate) enum Hit {
    Set {
        spec: &'static SetSpec,
        set: Arc<IconSet>,
        index: usize,
    },
    Kit {
        pack: Arc<KitPack>,
        top: NodeId,
    },
}

impl Hit {
    pub(crate) fn key(&self) -> String {
        match self {
            Hit::Set { spec, set, index } => {
                let i = &set.icons[*index];
                format!("{}/{}/{}", spec.key, i.name, i.variant)
            }
            Hit::Kit { pack, top } => {
                format!("{}/{}", sets::pack_key(&pack.entry.id), top.to_wire())
            }
        }
    }

    /// The name the tile's card and the status line show.
    pub(crate) fn name(&self) -> String {
        match self {
            Hit::Set { set, index, .. } => set.icons[*index].name.clone(),
            Hit::Kit { pack, top } => {
                crate::private::layer(pack.published.document(), *top).into_owned()
            }
        }
    }
}

/// A kit's published state, read for the Icons tab.
pub(crate) struct KitPack {
    pub(crate) entry: crate::kits::index::KitEntry,
    /// The version the state was read at, which a placement records.
    pub(crate) version: u32,
    pub(crate) published: Arc<mastik_core::kit::Published>,
    /// The size field's default: the width most of its icons share.
    pub(crate) grid: f64,
}

impl KitPack {
    pub(crate) fn new(
        entry: crate::kits::index::KitEntry,
        version: u32,
        published: Arc<mastik_core::kit::Published>,
    ) -> Self {
        let grid = kit_grid(&published).unwrap_or(24.0);
        KitPack {
            entry,
            version,
            published,
            grid,
        }
    }
}

/// The width most of `published`'s icons share, each set's by its default
/// variant: the size an icon of the kit is placed at until the field is set.
fn kit_grid(published: &mastik_core::kit::Published) -> Option<f64> {
    let doc = published.document();
    let mut widths: Vec<i64> = published
        .tops()
        .iter()
        .filter_map(|&top| {
            let shown = crate::kits::index::tile_subject(doc, top);
            match doc.get(shown)?.kind() {
                NodeKind::Artboard { size, .. } => Some(size.width.round() as i64),
                _ => None,
            }
        })
        .filter(|w| *w > 0)
        .collect();
    widths.sort_unstable();
    // The longest run of one width; the smaller width wins a tie.
    let mut best: Option<(usize, i64)> = None;
    for run in widths.chunk_by(|a, b| a == b) {
        if best.is_none_or(|(n, _)| run.len() > n) {
            best = Some((run.len(), run[0]));
        }
    }
    best.map(|(_, w)| w as f64)
}

/// A kit icon's name as it is searched: lower case, its words joined by hyphens
/// as Iconify's names are, so `sets::rank_name` ranks it as any icon.
fn search_name(name: &str) -> String {
    name.to_lowercase()
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '_' | '-'))
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join("-")
}

/// The icons of `sets` answering `query` in `variant` (each set's default under
/// *All sets*), then those of `kits`, each main once by its default variant,
/// best first: by rank, then name, then source order.
pub(crate) fn find_icons(
    query: &str,
    sets: &[(&'static SetSpec, Arc<IconSet>)],
    kits: &[Arc<KitPack>],
    variant: Option<usize>,
) -> Vec<Hit> {
    let query = query.trim().to_lowercase();
    let words: Vec<&str> = query.split([' ', '-']).filter(|w| !w.is_empty()).collect();
    let mut ranked: Vec<(u8, String, usize, Hit)> = Vec::new();
    for (order, (spec, set)) in sets.iter().enumerate() {
        let v = variant.unwrap_or(0);
        for (index, icon) in set.icons.iter().enumerate() {
            if icon.variant != v {
                continue;
            }
            let rank = match words.is_empty() {
                true => Some(0),
                false => sets::rank(icon, &query, &words),
            };
            if let Some(r) = rank {
                let hit = Hit::Set {
                    spec,
                    set: Arc::clone(set),
                    index,
                };
                ranked.push((r, icon.name.clone(), order, hit));
            }
        }
    }
    for (order, pack) in kits.iter().enumerate() {
        let doc = pack.published.document();
        for &top in pack.published.tops() {
            let Some(node) = doc.get(top) else { continue };
            let name = search_name(node.name());
            let rank = match words.is_empty() {
                true => Some(0),
                false => sets::rank_name(&name, &[], &query, &words),
            };
            if let Some(r) = rank {
                let hit = Hit::Kit {
                    pack: Arc::clone(pack),
                    top,
                };
                ranked.push((r, name, sets.len() + order, hit));
            }
        }
    }
    ranked.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
    });
    ranked.into_iter().map(|(_, _, _, h)| h).collect()
}

/// A set of one-path icons named `names`, for tests.
#[cfg(test)]
pub(crate) fn set_with(names: &[&str]) -> Arc<IconSet> {
    Arc::new(IconSet {
        icons: names
            .iter()
            .map(|n| sets::Icon {
                name: n.to_string(),
                variant: 0,
                body: "<path d='M0 0h1v1z'/>".into(),
                view: [0.0, 0.0, 24.0, 24.0],
                aliases: Vec::new(),
            })
            .collect(),
        grid: 24.0,
        variant_grids: Vec::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Results rank across sets, then fall back to name order, and an empty
    /// query browses everything.
    #[test]
    fn icons_rank_across_sets() {
        let a = SetSpec::by_key("lucide").unwrap();
        let b = SetSpec::by_key("tabler").unwrap();
        let sets = vec![
            (a, set_with(&["arrow-right", "sparrow"])),
            (b, set_with(&["arrow", "car"])),
        ];
        let names = |q: &str| -> Vec<String> {
            find_icons(q, &sets, &[], None)
                .iter()
                .map(|h| match h {
                    Hit::Set { spec, .. } => format!("{}:{}", spec.key, h.name()),
                    Hit::Kit { .. } => unreachable!("no kits here"),
                })
                .collect()
        };
        assert_eq!(
            names("arrow"),
            ["tabler:arrow", "lucide:arrow-right", "lucide:sparrow"]
        );
        assert_eq!(names("").len(), 4);
        assert!(names("zebra").is_empty());
    }
}
