//! A paint list's rows and their drag order: which list a row is in, the drag
//! carrying one, and the pure index arithmetic of a live reorder.

use mastik_core::NodeId;

/// Which of a node's two paint lists a row belongs to.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PaintList {
    Fill,
    Stroke,
}

impl PaintList {
    pub fn target(self) -> mastik_core::PaintTarget {
        match self {
            PaintList::Fill => mastik_core::PaintTarget::Fill,
            PaintList::Stroke => mastik_core::PaintTarget::Stroke,
        }
    }
}

/// A paint row being dragged up or down its list.
///
/// Paint order matters (translucent fills stack differently either way round), so
/// the list order is editable by a grip on the row.
///
/// `PartialEq` exists only for `app::InFlight::any`, which compares the whole struct
/// against `Default`. Never compare two live drags: `slots` is last frame's pixels.
#[derive(PartialEq)]
pub struct PaintDrag {
    /// The node the panel is anchored on; the drag is dropped when this stops
    /// matching what the panel shows, since the indices below would mean nothing.
    pub anchor: NodeId,
    pub list: PaintList,
    /// The index in the model's `Vec` of the paint being carried.
    pub from: usize,
    /// Where it will land as a model index, and (the reorder being live) also where
    /// it is currently shown.
    pub to: usize,
    /// The vertical span of each display slot, top-first, as the panel last laid
    /// them out. Carried across frames because the target must be known before the
    /// rows are laid out; exact, since reordering contents does not move the slots.
    pub slots: Slots,
}

/// An Effects row being dragged up or down its card: [`PaintDrag`] for a list drawn
/// in model order, first at the top ([`forward_order`], [`forward_landing`]).
#[derive(PartialEq)]
pub struct EffectDrag {
    /// The layer the card is anchored on; the drag is dropped when it stops matching.
    pub anchor: NodeId,
    pub from: usize,
    pub to: usize,
    pub slots: Slots,
}

/// A grid track row being dragged up or down its list in the Container card:
/// [`EffectDrag`] for the column list, or the row list when `rows`.
#[derive(PartialEq)]
pub struct TrackDrag {
    /// The first subject the card was drawn for; the drag is dropped when it stops matching.
    pub anchor: Option<NodeId>,
    pub rows: bool,
    pub from: usize,
    pub to: usize,
    pub slots: Slots,
}

/// The model indices to draw a top-first list in, with `moved`'s entry shown at
/// its landing.
pub fn forward_order(n: usize, moved: Option<(usize, usize)>) -> Vec<usize> {
    let base: Vec<usize> = (0..n).collect();
    match moved {
        Some((from, to)) if from != to && from < n && to < n => reordered(&base, from, to),
        _ => base,
    }
}

/// [`landing`] for a top-first list, where a display slot is a model index.
pub fn forward_landing(n: usize, shown_at: usize, gap: usize) -> usize {
    let landing = if gap > shown_at { gap - 1 } else { gap };
    landing.min(n.saturating_sub(1))
}

/// Where each display slot of a list landed, top-first.
///
/// Slot-based rather than keyed by item: contents move while slots stay put, so a
/// drop resolves against stable geometry without feeding back into layout. Real
/// spans rather than a pitch, so uneven rows (a stroke is two rows, a fill one) need
/// no special case. `PartialEq` is for [`PaintDrag`]'s.
#[derive(Default, Clone, PartialEq)]
pub struct Slots(Vec<(f32, f32)>);

impl Slots {
    pub fn push(&mut self, top: f32, bottom: f32) {
        self.0.push((top, bottom));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The gap a pointer at `y` falls into, counted from the top: `0` above every
    /// slot, `len` below all of them.
    ///
    /// A slot is claimed once the pointer passes its middle, which is what makes
    /// two entries trade places exactly where they would have to.
    pub fn gap(&self, y: f32) -> usize {
        self.0
            .iter()
            .take_while(|(top, bottom)| y >= (top + bottom) * 0.5)
            .count()
    }
}

/// The model indices of a list in draw order, top row first, with a carried entry
/// moved to where it would land. The last element is painted last, so it is the top.
pub fn display_order(n: usize, moved: Option<(usize, usize)>) -> Vec<usize> {
    let base: Vec<usize> = (0..n).rev().collect();
    match moved {
        Some((from, to)) if from != to && from < n && to < n => {
            reordered(&base, n - 1 - from, n - 1 - to)
        }
        _ => base,
    }
}

/// The model index a carried entry lands on, given the gap the pointer is in and
/// the display slot the entry is currently shown at.
///
/// Two off-by-one conversions make a live reorder settle instead of oscillate: the
/// entry is already in the list at `shown_at`, so a gap below it is one too many
/// (taking it out closes the gap); and slots count from the top while the model
/// counts from the bottom. A pure function of pointer and shown position, so a still
/// pointer leaves the entry where it is.
pub fn landing(n: usize, shown_at: usize, gap: usize) -> usize {
    if n == 0 {
        return 0;
    }
    let landing = if gap > shown_at { gap - 1 } else { gap };
    n - 1 - landing.min(n - 1)
}

/// Reorder `items` so that `from` lands at `to`, both model indices.
///
/// Removing the carried item shifts everything after it down, so the insert index
/// is taken against the shortened list.
pub fn reordered<T: Clone>(items: &[T], from: usize, to: usize) -> Vec<T> {
    let mut out = items.to_vec();
    if from >= out.len() {
        return out;
    }
    let item = out.remove(from);
    out.insert(to.min(out.len()), item);
    out
}

/// Where the paint currently at `i` ends up after [`reordered`] moves `from` to
/// `to`. `None` when `i` names nothing.
///
/// [`reordered`] read the other way round, for the chrome: an open options popup,
/// sides row, picker and half-typed dash list are keyed by list index, so a reorder
/// must renumber them or each describes whichever paint inherited its number.
pub fn reordered_index(n: usize, from: usize, to: usize, i: usize) -> Option<usize> {
    if from >= n || i >= n {
        return None;
    }
    let to = to.min(n - 1);
    if i == from {
        return Some(to);
    }
    let shortened = if i > from { i - 1 } else { i };
    Some(if shortened >= to {
        shortened + 1
    } else {
        shortened
    })
}

/// Where the paint currently at `i` ends up once the one at `gone` is removed.
/// `None` for the one that went — whatever was keyed to it has nothing left to
/// name.
pub fn removed_index(gone: usize, i: usize) -> Option<usize> {
    match i.cmp(&gone) {
        std::cmp::Ordering::Less => Some(i),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(i - 1),
    }
}

#[cfg(test)]
mod reorder_tests {
    use super::*;

    /// Three slots 28px tall at a 40px pitch, as a paint list lays them out.
    fn slots() -> Slots {
        let mut s = Slots::default();
        for top in [0.0_f32, 40.0, 80.0] {
            s.push(top, top + 28.0);
        }
        s
    }

    /// The gap the pointer is in: 0 above everything, `len` below it, and a slot is
    /// claimed once the pointer passes its middle.
    #[test]
    fn the_pointers_gap_is_counted_from_the_top() {
        let s = slots();
        assert_eq!(s.gap(-5.0), 0, "above every slot");
        assert_eq!(s.gap(10.0), 0, "in the first slot's upper half");
        assert_eq!(s.gap(20.0), 1, "past the first slot's middle");
        assert_eq!(s.gap(60.0), 2, "past the second's");
        assert_eq!(s.gap(500.0), 3, "below every slot");
    }

    /// The last paint is the top row.
    #[test]
    fn the_display_order_puts_the_last_paint_on_top() {
        assert_eq!(display_order(3, None), vec![2, 1, 0]);
        assert_eq!(display_order(0, None), Vec::<usize>::new());
        // A carried entry is shown where it would land, so the order is the result.
        assert_eq!(display_order(3, Some((0, 2))), vec![0, 2, 1]);
        assert_eq!(display_order(3, Some((2, 0))), vec![1, 0, 2]);
        // Nothing moved, and out-of-range indices, both fall back to the base order.
        assert_eq!(display_order(3, Some((1, 1))), vec![2, 1, 0]);
        assert_eq!(display_order(3, Some((9, 0))), vec![2, 1, 0]);
    }

    /// A live reorder settles: with the pointer still, the landing is the slot the
    /// entry is already in. Either off-by-one wrong would flip the rows every frame.
    #[test]
    fn a_live_reorder_settles_where_the_pointer_is() {
        // Three paints. Display slots run 0,1,2 top-down; model indices run the
        // other way, so model 0 starts shown at slot 2.
        let n = 3;
        let mut to = 0_usize; // carrying model 0, still in place
        let shown = |to: usize| n - 1 - to;

        // Pointer in the middle slot's upper half: gap 1. The entry is at slot 2, so
        // taking it out does not close that gap — it lands at slot 1, model 1.
        to = landing(n, shown(to), 1);
        assert_eq!(to, 1, "should move up one");
        // Pointer unchanged: it is already there, so it stays.
        for _ in 0..3 {
            to = landing(n, shown(to), 1);
            assert_eq!(to, 1, "a still pointer must not keep moving it");
        }

        // All the way to the top.
        to = landing(n, shown(to), 0);
        assert_eq!(to, 2, "the top slot is the last model index");
        to = landing(n, shown(to), 0);
        assert_eq!(to, 2, "and it settles there");

        // All the way to the bottom: gap 3 with the entry shown at slot 0, so the
        // gap closes up by one and it lands at slot 2, model 0.
        to = landing(n, shown(to), 3);
        assert_eq!(to, 0, "the bottom slot is model 0");
        to = landing(n, shown(to), 3);
        assert_eq!(to, 0, "and it settles there too");
    }

    /// `reordered` is the list edit the drop applies.
    #[test]
    fn reordering_moves_one_paint_and_keeps_the_rest_in_order() {
        let items = ['a', 'b', 'c', 'd'];
        assert_eq!(reordered(&items, 0, 3), vec!['b', 'c', 'd', 'a']);
        assert_eq!(reordered(&items, 3, 0), vec!['d', 'a', 'b', 'c']);
        assert_eq!(reordered(&items, 1, 2), vec!['a', 'c', 'b', 'd']);
        assert_eq!(reordered(&items, 2, 2), items.to_vec());
        // Out of range is a no-op rather than a panic: the list can shrink between
        // the frame a drag started on and the frame it is resolved on.
        assert_eq!(reordered(&items, 9, 0), items.to_vec());
    }

    /// What the panel draws through `display_order` equals what `reordered` commits.
    #[test]
    fn the_shown_order_and_the_committed_order_agree() {
        let n = 4;
        let fills = ['a', 'b', 'c', 'd']; // model order, 'd' on top
        for gap in 0..=n {
            let from = 1_usize;
            let to = landing(n, n - 1 - from, gap);
            // What the panel draws while carrying...
            let shown: Vec<char> = display_order(n, Some((from, to)))
                .into_iter()
                .map(|i| fills[i])
                .collect();
            // ...and what the release commits, read top-down to compare.
            let committed: Vec<char> = reordered(&fills, from, to).into_iter().rev().collect();
            assert_eq!(
                shown, committed,
                "gap {gap}: the panel showed {shown:?} but would commit {committed:?}"
            );
        }
    }

    /// Rows of different heights: a drop resolves against each slot's own middle, not
    /// a pitch, so passing a tall stroke takes until its midpoint.
    #[test]
    fn a_drop_resolves_against_each_slots_own_middle_however_tall_it_is() {
        // Slot 0 is a plain stroke (two 28px rows, 6px apart = 62), slot 1 is one
        // showing its sides selector and four custom widths (four rows = 130).
        let mut s = Slots::default();
        s.push(0.0, 62.0);
        s.push(71.0, 201.0);
        s.push(210.0, 272.0);

        // The tall slot's middle is at 136, not at 71 + 31.
        assert_eq!(s.gap(100.0), 1, "still in the tall slot's upper half");
        assert_eq!(s.gap(130.0), 1, "and still, most of the way down it");
        assert_eq!(s.gap(140.0), 2, "past its own middle at 136");
        // A pitch-based reading would have claimed it at 71 + 31 = 102, so this is
        // the pair of assertions that tells the two apart.
        assert_ne!(
            s.gap(110.0),
            2,
            "a tall slot must not be claimed a short row in"
        );
        // The ends still behave.
        assert_eq!(s.gap(-5.0), 0);
        assert_eq!(s.gap(500.0), 3);
    }

    /// The live reorder still settles over uneven slots.
    #[test]
    fn a_live_reorder_settles_over_slots_of_different_heights() {
        let mut s = Slots::default();
        s.push(0.0, 62.0);
        s.push(71.0, 201.0);
        s.push(210.0, 272.0);
        let n = 3;
        let shown = |to: usize| n - 1 - to;

        // Carrying model 2 (the top slot), pointer deep in the tall middle slot.
        let mut to = 2_usize;
        for _ in 0..4 {
            let next = landing(n, shown(to), s.gap(140.0));
            assert_eq!(next, to.min(1), "a still pointer must not keep moving it");
            to = next;
        }
        assert_eq!(to, 1, "it landed in the middle slot and stayed");
    }

    /// Following `reordered_index` to the new slot finds the same paint there; stated
    /// against `reordered` itself rather than a table of indices.
    #[test]
    fn a_reorder_renumbers_the_chrome_the_way_it_renumbers_the_list() {
        let items = ["a", "b", "c", "d"];
        for from in 0..items.len() {
            for to in 0..items.len() {
                let after = reordered(&items, from, to);
                for i in 0..items.len() {
                    let landed = reordered_index(items.len(), from, to, i).unwrap();
                    assert_eq!(
                        after[landed], items[i],
                        "moving {from}->{to}, item {i} ({}) claimed slot {landed} of {after:?}",
                        items[i]
                    );
                }
            }
        }
        assert_eq!(reordered_index(2, 0, 0, 5), None, "out of range");
        assert_eq!(reordered_index(0, 0, 0, 0), None, "an empty list");
    }

    /// A removal drops what belonged to the paint that went and brings the rest down.
    #[test]
    fn a_removal_brings_the_chrome_above_it_down_one() {
        let items = ["a", "b", "c"];
        for gone in 0..items.len() {
            let mut after = items.to_vec();
            after.remove(gone);
            for (i, item) in items.iter().enumerate() {
                match removed_index(gone, i) {
                    None => assert_eq!(i, gone, "only the removed one loses its key"),
                    Some(landed) => assert_eq!(&after[landed], item),
                }
            }
        }
    }
}
