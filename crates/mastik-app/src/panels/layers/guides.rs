//! The tree guides: the dashed trunks and elbows that say which container a row is
//! inside, worked out from the drawn rows and painted over their grounds.

use super::*;

/// The tree guides' dash: 1.5pt of ink to every 2.5pt of gap.
///
/// Every run starts with a dash: `Shape::dashed_line` opens with ink, so a run
/// beginning at a junction (the elbow, or a row's top) puts ink through it. Phasing
/// the below-elbow run to continue the lattice left a visible gap at the corner.
const GUIDE_DASH: f32 = 1.5;
/// The gap between two of [`GUIDE_DASH`]'s dashes.
const GUIDE_GAP: f32 = 2.5;
/// How far clear of its trunk a row's elbow starts: one dash gap past the trunk's
/// own ink (half a point either side of its column), so the corner reads as the
/// pattern turning.
const ELBOW_CLEAR: f32 = 0.5 + GUIDE_GAP;
/// A tree guide at rest — 8.5% of the text colour. Below
/// [`theme::text`]'s dimmest tier (38%) so the gutter does not compete with names.
fn guide_rest() -> egui::Color32 {
    theme::color::text_a(22)
}
/// [`guide_rest`] lit: the trunk from the hovered row's parent down to its elbow,
/// at 34%.
fn guide_hover() -> egui::Color32 {
    theme::color::text_a(87)
}

/// A dashed run of tree guide, and what it is saying.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct GuideSeg {
    from: egui::Pos2,
    to: egui::Pos2,
    ink: GuideInk,
}

/// What a run of guide is saying — and, read as a ranking, which claim wins where
/// two of them cover one run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GuideInk {
    /// Structure and nothing else.
    Rest,
    /// On the path to the row under the pointer. Beats [`Selected`]: hover is a
    /// question asked now, a selection persists.
    ///
    /// [`Selected`]: GuideInk::Selected
    Hovered,
    /// On the path to a selected row: `color::SELECT`, the blue of the row's kind
    /// glyph, at full strength (a dashed hairline inks 37% of its length). A
    /// selected row under the pointer keeps this.
    Selected,
}

impl GuideInk {
    fn colour(self) -> egui::Color32 {
        match self {
            Self::Rest => guide_rest(),
            Self::Hovered => guide_hover(),
            Self::Selected => color::SELECT,
        }
    }
}

/// What one row's guides run over: the level its parent's trunk is on, and the
/// half-open range of rows above it that trunk crosses. The range stops before the
/// row itself (the trunk below its elbow belongs to later siblings). `None` for a
/// top-level row. `parents` is [`guide_parents`] of the same rows.
fn guide_path(
    rows: &[TreeRow],
    parents: &[Option<usize>],
    row: usize,
) -> Option<(usize, std::ops::Range<usize>)> {
    let level = rows[row].depth.checked_sub(1).filter(|l| *l >= 1)?;
    // The parent's own row — or, in a filtered tree whose parent is absent, the row
    // itself, which then claims nothing above it.
    let start = parents[row].map_or(row, |p| p + 1);
    Some((level, start..row))
}

/// For each row, the nearest row above it one level up — its parent's row — in
/// one pass: a row at that depth further up would be the parent's sibling, which
/// comes after the parent's whole branch.
fn guide_parents(rows: &[TreeRow]) -> Vec<Option<usize>> {
    let mut last: Vec<Option<usize>> = Vec::new();
    rows.iter()
        .enumerate()
        .map(|(i, r)| {
            let parent = r
                .depth
                .checked_sub(1)
                .and_then(|l| last.get(l).copied().flatten());
            if last.len() <= r.depth {
                last.resize(r.depth + 1, None);
            }
            last[r.depth] = Some(i);
            parent
        })
        .collect()
}

/// For each row, the levels whose trunk carries on *below* it — bit `n - 1` for
/// level `n`.
///
/// The trunk of a level-`n` ancestor carries on past a row when that ancestor has
/// another child after the branch this row sits in: scanning down, the first row at
/// depth `n + 1` or less is at exactly `n + 1`.
///
/// One pass up the list, so nesting cannot make this quadratic: a row at depth `d`
/// sets the bit for level `d - 1` and clears every level from `d` down. Levels past
/// 64 are not tracked (they start 1959pt from the panel's edge).
fn trunks_below(rows: &[TreeRow]) -> Vec<u64> {
    let mut out = vec![0u64; rows.len()];
    let mut mask = 0u64;
    for (i, row) in rows.iter().enumerate().rev() {
        out[i] = mask;
        let d = row.depth.clamp(1, 64);
        mask &= (1u64 << (d - 1)) - 1;
        if d >= 2 {
            mask |= 1 << (d - 2);
        }
    }
    out
}

/// Every dashed run the tree guides need, for rows in the order they are drawn
/// (§15 D331): the trunks (one per ancestor whose branch is still open, down the
/// level's [`caret_column`]), the connector (the parent's trunk above this row's
/// elbow) and the elbow (a horizontal run out to `lead`).
///
/// A trunk whose branch has already closed is not drawn: a stub for every level
/// would leave a fragment under a line that stopped a row earlier.
///
/// Hovering lights only the path from the parent to the row's elbow, not the whole
/// ancestry, and a selection lights the same path in `color::SELECT`. Where the two
/// overlap hover wins, one run at a time (see [`GuideInk`]).
///
/// Only the rows in `emit` get runs — the ones in view; the rest of `rows` is read
/// for the trunks and paths that cross them.
pub(super) fn tree_guide_segments(
    rows: &[TreeRow],
    gap: f32,
    emit: std::ops::Range<usize>,
) -> Vec<GuideSeg> {
    let below = trunks_below(rows);
    let parents = guide_parents(rows);
    // A hovered row that is itself selected has no hover path.
    let hovered = rows
        .iter()
        .position(|r| r.hovered && !r.selected)
        .and_then(|h| guide_path(rows, &parents, h).map(|(l, over)| (h, l, over)));
    // Every selected row whose path reaches `emit`: two selected siblings light two
    // legs off one trunk.
    let selected: Vec<(usize, usize, std::ops::Range<usize>)> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| r.selected)
        .filter_map(|(i, _)| guide_path(rows, &parents, i).map(|(l, over)| (i, l, over)))
        .filter(|(i, _, over)| emit.contains(i) || (over.start < emit.end && emit.start < over.end))
        .collect();
    // Is this run on that path? The whole trunk for a row the path merely crosses,
    // and only the connector for the row it ends at.
    let on = |(owner, plevel, over): &(usize, usize, std::ops::Range<usize>),
              i: usize,
              level: usize,
              connector: bool| {
        *plevel == level && (over.contains(&i) || (connector && i == *owner))
    };
    let mut out = Vec::new();
    for (i, row) in rows.iter().enumerate().take(emit.end).skip(emit.start) {
        let (top, elbow) = (row.rect.top(), row.elbow);
        let trunk_ink = |level: usize, connector: bool| {
            if hovered.as_ref().is_some_and(|p| on(p, i, level, connector)) {
                GuideInk::Hovered
            } else if selected.iter().any(|p| on(p, i, level, connector)) {
                GuideInk::Selected
            } else {
                GuideInk::Rest
            }
        };
        for level in 1..row.depth.min(64) {
            let x = caret_column(row.rect.left(), level);
            let carries_on = below[i] & (1 << (level - 1)) != 0;
            if level + 1 == row.depth {
                // The parent's trunk: drawn down to the elbow whether the branch
                // continues past this row or ends on it.
                out.push(GuideSeg {
                    from: egui::pos2(x, top),
                    to: egui::pos2(x, elbow),
                    ink: trunk_ink(level, true),
                });
                if carries_on {
                    out.push(GuideSeg {
                        from: egui::pos2(x, elbow),
                        to: egui::pos2(x, row.rect.bottom() + gap),
                        ink: trunk_ink(level, false),
                    });
                }
            } else if carries_on {
                out.push(GuideSeg {
                    from: egui::pos2(x, top),
                    to: egui::pos2(x, row.rect.bottom() + gap),
                    ink: trunk_ink(level, false),
                });
            }
        }
        if row.depth >= 2 {
            // The elbow belongs to this row alone, so a lit path is a line, not a comb.
            let x = caret_column(row.rect.left(), row.depth - 1);
            out.push(GuideSeg {
                from: egui::pos2(x + ELBOW_CLEAR, elbow),
                to: egui::pos2(row.lead, elbow),
                ink: match hovered {
                    Some((h, ..)) if h == i => GuideInk::Hovered,
                    _ if row.selected => GuideInk::Selected,
                    _ => GuideInk::Rest,
                },
            });
        }
    }
    out
}

/// Paint what [`tree_guide_segments`] worked out. The across-the-run device-pixel
/// snap lives here rather than in the geometry (a 1pt line on a whole point smudges
/// across two pixels); the elbow's own y is snapped in [`elbow_y`], so for a
/// horizontal run this is idempotent.
pub(super) fn paint_tree_guides(painter: &egui::Painter, rows: &[TreeRow], gap: f32, ppp: f32) {
    // A dashed run is a shape per dash, so a run outside the clip is skipped here
    // rather than left for the tessellator to cull.
    let clip = painter.clip_rect().expand(1.0);
    // A row's runs stay within its own pitch, so only the rows crossing the clip
    // can have one in it.
    let first = rows.partition_point(|r| r.rect.bottom() + gap < clip.top());
    let end = rows.partition_point(|r| r.rect.top() <= clip.bottom());
    for seg in tree_guide_segments(rows, gap, first..end.max(first)) {
        if !clip.intersects(egui::Rect::from_two_pos(seg.from, seg.to)) {
            continue;
        }
        let vertical = seg.from.x == seg.to.x;
        let across = if vertical { seg.from.x } else { seg.from.y };
        // 1pt wide.
        let (across, width) = snap_across(across, 1.0, ppp);
        let (from, to) = if vertical {
            (egui::pos2(across, seg.from.y), egui::pos2(across, seg.to.y))
        } else {
            (egui::pos2(seg.from.x, across), egui::pos2(seg.to.x, across))
        };
        painter.extend(egui::Shape::dashed_line(
            &[from, to],
            egui::Stroke::new(width, seg.ink.colour()),
            GUIDE_DASH,
            GUIDE_GAP,
        ));
    }
}

#[cfg(test)]
pub(super) mod tree_guide_tests {
    //! The dashed lines that say which container a row is inside, and the path
    //! that lights on hover. Mostly asserted on `tree_guide_segments` over a
    //! synthetic list of depths; the app test at the end proves the walk feeds it.
    use super::*;
    use crate::app::MastikApp;
    use mastik_core::kurbo::Size;
    use mastik_core::{Document, IdSource};

    /// The tree's own row pitch: rows do not touch, `item_spacing.y` is 1.
    const GAP: f32 = 1.0;

    /// `marked` with nothing selected.
    fn rows(depths: &[usize], hovered: Option<usize>) -> Vec<TreeRow> {
        marked(depths, hovered, &[])
    }

    /// Rows at the given depths down a panel whose left edge is 0, `ROW_H` tall on a
    /// `ROW_H + GAP` pitch; `hovered` and `selected` index `depths`. `lead` is the
    /// caret row's, and the elbow goes through `elbow_y`. `container` is read off the
    /// depths (a row the next is deeper than). `pub(super)` so `drop_indent_tests`
    /// shares the same rows.
    pub(in crate::panels::layers) fn marked(
        depths: &[usize],
        hovered: Option<usize>,
        selected: &[usize],
    ) -> Vec<TreeRow> {
        let mut ids = IdSource::new(0x9A17);
        depths
            .iter()
            .enumerate()
            .map(|(i, &depth)| {
                let rect = egui::Rect::from_min_size(
                    egui::pos2(0.0, i as f32 * (ROW_H + GAP)),
                    egui::vec2(288.0, ROW_H),
                );
                TreeRow {
                    id: ids.mint(),
                    rect,
                    depth,
                    lead: caret_column(0.0, depth) - 7.5,
                    elbow: elbow_y(rect, 1.0),
                    selected: selected.contains(&i),
                    hovered: hovered == Some(i),
                    container: depths.get(i + 1).is_some_and(|&next| next > depth),
                    // A list of depths cannot say this; spring-loading is driven
                    // through the panel over a real document.
                    closed: false,
                }
            })
            .collect()
    }

    /// The vertical runs in one row, top to bottom.
    fn verticals(segs: &[GuideSeg], row: &TreeRow) -> Vec<GuideSeg> {
        let mut v: Vec<GuideSeg> = segs
            .iter()
            .copied()
            .filter(|s| s.from.x == s.to.x && s.from.y >= row.rect.top() - 0.01)
            .filter(|s| s.from.y < row.rect.bottom() + 0.01)
            .collect();
        v.sort_by(|a, b| {
            a.from
                .x
                .total_cmp(&b.from.x)
                .then(a.from.y.total_cmp(&b.from.y))
        });
        v
    }

    /// The horizontal run in one row — its elbow.
    fn elbow(segs: &[GuideSeg], row: &TreeRow) -> GuideSeg {
        *segs
            .iter()
            .find(|s| s.from.y == s.to.y && (s.from.y - row.elbow).abs() < 0.01)
            .expect("an elbow")
    }

    /// A row hangs off the column its parent's caret is on, its elbow reaches its own
    /// glyph, and a top-level row has no guides.
    /// flip: hang the connector off `caret_column(left, depth)` → fails at 42 where 11
    /// belongs.
    #[test]
    fn a_row_hangs_off_the_column_its_parents_caret_is_on() {
        let r = rows(&[1, 2], None);
        let segs = tree_guide_segments(&r, GAP, 0..r.len());
        assert!(
            verticals(&segs, &r[0]).is_empty()
                && !segs.iter().any(|s| (s.from.y - r[0].elbow).abs() < 0.01),
            "a top-level row has nothing to hang off: {segs:#?}"
        );

        let column = caret_column(0.0, 1);
        assert_eq!(
            column, 11.0,
            "the frame's caret column, from the panel edge"
        );
        let v = verticals(&segs, &r[1]);
        assert_eq!(v.len(), 1, "one connector and no trunk past it: {v:#?}");
        assert_eq!(v[0].from, egui::pos2(column, r[1].rect.top()));
        assert_eq!(v[0].to, egui::pos2(column, r[1].elbow));

        let e = elbow(&segs, &r[1]);
        assert_eq!(
            e.from.x,
            column + ELBOW_CLEAR,
            "clear of the parent's column by one gap of the dash pattern, so the \
             corner is not a blot"
        );
        assert_eq!(
            e.to.x, r[1].lead,
            "and up to the row's own leading glyph, not past it"
        );
    }

    /// A trunk runs past every child but the last and stops at that one's elbow.
    /// flip: draw the below-elbow run unconditionally → fails at the last child's
    /// vertical count.
    #[test]
    fn a_trunk_runs_to_the_last_child_and_stops_at_its_elbow() {
        let r = rows(&[1, 2, 2, 2], None);
        let segs = tree_guide_segments(&r, GAP, 0..r.len());
        for (i, carries_on) in [(1, true), (2, true), (3, false)] {
            let v = verticals(&segs, &r[i]);
            assert_eq!(
                v.len(),
                if carries_on { 2 } else { 1 },
                "row {i} of three children: {v:#?}"
            );
            assert_eq!(v[0].to.y, r[i].elbow, "row {i}'s connector");
            if carries_on {
                assert_eq!(
                    v[1].to.y,
                    r[i].rect.bottom() + GAP,
                    "row {i}'s trunk crosses the gap to the row below, or the line \
                     breaks once per row"
                );
            }
        }
    }

    /// A trunk whose branch has already closed is not drawn: in `A → B → C`, C draws
    /// nothing in A's column.
    /// flip: end a closed level's run at the elbow instead of omitting it → fails at
    /// the single-run count (the only test here that bites).
    #[test]
    fn a_trunk_that_already_ended_leaves_no_fragment_in_a_deeper_row() {
        let r = rows(&[1, 2, 3], None);
        let segs = tree_guide_segments(&r, GAP, 0..r.len());
        let v = verticals(&segs, &r[2]);
        assert_eq!(v.len(), 1, "C hangs off B and off nothing else: {v:#?}");
        assert_eq!(
            v[0].from.x,
            caret_column(0.0, 2),
            "and the one run it has is B's column, not A's"
        );
    }

    /// Hovering a row lights the path from its parent down to its own elbow and
    /// nothing else: the parent's trunk between the two, the connector but not the
    /// trunk below the elbow, no intervening elbow, no other level.
    /// flip: light the trunk over `start..=h` rather than `start..h` → fails the
    /// below-elbow claim; drop the `*l == level` test → fails the level-1 claim.
    #[test]
    fn hovering_a_row_lights_the_trunk_it_hangs_off() {
        // frame ▸ group ▸ three deep rows ▸ a second child of the frame. The
        // hovered row needs a sibling after it (a trunk below its elbow), and the
        // frame's second child puts a level-1 trunk through the deep rows.
        let r = rows(&[1, 2, 3, 3, 3, 2], Some(3));
        let segs = tree_guide_segments(&r, GAP, 0..r.len());
        let level2 = caret_column(0.0, 2);
        let level1 = caret_column(0.0, 1);

        let lit = |s: &GuideSeg| s.ink == GuideInk::Hovered;

        let between = verticals(&segs, &r[2]);
        for s in between.iter().filter(|s| s.from.x == level2) {
            assert!(
                lit(s),
                "the whole of the parent's trunk between the two rows lights: {s:?}"
            );
        }
        assert!(
            between.iter().any(|s| s.from.x == level2),
            "the fixture: row 2 does carry the parent's trunk"
        );
        let frames_trunk: Vec<GuideSeg> = between
            .iter()
            .copied()
            .filter(|s| s.from.x == level1)
            .collect();
        assert_eq!(
            frames_trunk.len(),
            1,
            "the fixture: row 2 also carries the frame's trunk: {between:#?}"
        );
        assert_eq!(
            frames_trunk[0].ink,
            GuideInk::Rest,
            "a level the hover is not about"
        );
        assert_eq!(
            elbow(&segs, &r[2]).ink,
            GuideInk::Rest,
            "only the hovered row's own elbow lights — an intervening row's is the \
             path passing through, not a row being pointed at"
        );

        let hovered = verticals(&segs, &r[3]);
        let connector = hovered
            .iter()
            .find(|s| s.from.x == level2 && s.from.y == r[3].rect.top())
            .expect("the hovered row's connector");
        assert!(lit(connector), "the connector into the hovered row lights");
        assert!(lit(&elbow(&segs, &r[3])), "and so does its elbow");
        let under: Vec<GuideSeg> = hovered
            .iter()
            .copied()
            .filter(|s| s.from.x == level2 && s.from.y > r[3].rect.top())
            .collect();
        assert_eq!(
            under.len(),
            1,
            "the fixture: the hovered row has a sibling after it, so there is a \
             trunk under its elbow to be about"
        );
        assert_eq!(
            under[0].ink,
            GuideInk::Rest,
            "below the hovered row's elbow the trunk goes back to rest"
        );

        for (i, row) in r.iter().enumerate() {
            for s in verticals(&segs, row).iter().filter(|s| s.from.x == level1) {
                assert!(!lit(s), "row {i}: the frame's trunk is not on the path");
            }
            if i > 3 {
                assert!(
                    verticals(&segs, row).iter().all(|s| !lit(s)) && !lit(&elbow(&segs, row)),
                    "row {i} is below the hovered one and lights nothing"
                );
            }
        }
    }

    /// A selected row wears its leg (parent trunk, connector, elbow) in
    /// `GuideInk::Selected`; hovering another row greys only its own path; hovering
    /// the selected row changes nothing.
    /// flip: test `selected` before `hovered` → fails the crossed-hover claim; drop
    /// `&& !r.selected` → fails the same-row claim; mark the whole trunk (no
    /// `connector` term) → fails the below-elbow claim.
    #[test]
    fn a_selected_row_wears_its_leg_in_the_selection_blue() {
        // frame ▸ group ▸ three deep rows, the last selected: its leg crosses two
        // rows and a stretch of trunk below its elbow must not light.
        let level2 = caret_column(0.0, 2);
        let depths = [1, 2, 3, 3, 3];
        let leg = |segs: &[GuideSeg], row: &TreeRow| -> Vec<GuideSeg> {
            verticals(segs, row)
                .into_iter()
                .filter(|s| s.from.x == level2)
                .collect()
        };

        let r = marked(&depths, None, &[3]);
        let segs = tree_guide_segments(&r, GAP, 0..r.len());
        for i in [2, 3] {
            for s in leg(&segs, &r[i]) {
                let below_the_elbow = s.from.y > r[i].rect.top();
                assert_eq!(
                    s.ink,
                    if i == 3 && below_the_elbow {
                        GuideInk::Rest
                    } else {
                        GuideInk::Selected
                    },
                    "row {i}, {}: {s:?}",
                    if below_the_elbow {
                        "under the elbow"
                    } else {
                        "the connector"
                    }
                );
            }
        }
        assert_eq!(
            elbow(&segs, &r[3]).ink,
            GuideInk::Selected,
            "the selected row's own elbow"
        );
        assert_eq!(
            elbow(&segs, &r[2]).ink,
            GuideInk::Rest,
            "and not an intervening row's"
        );

        // The row between the selection and its parent, hovered.
        let crossed = tree_guide_segments(&marked(&depths, Some(2), &[3]), GAP, 0..depths.len());
        assert_eq!(
            leg(&crossed, &r[2])
                .iter()
                .map(|s| s.ink)
                .collect::<Vec<_>>(),
            vec![GuideInk::Hovered, GuideInk::Selected],
            "hover takes the connector it points at and leaves the rest of the leg \
             blue"
        );
        assert_eq!(
            leg(&crossed, &r[3])[0].ink,
            GuideInk::Selected,
            "and the selected row's own connector, below all of that, is untouched"
        );

        // The selected row itself, hovered.
        let same = tree_guide_segments(&marked(&depths, Some(3), &[3]), GAP, 0..depths.len());
        assert_eq!(
            leg(&same, &r[2]).iter().map(|s| s.ink).collect::<Vec<_>>(),
            vec![GuideInk::Selected, GuideInk::Selected],
            "a hover on the selected row adds nothing — the panel is already \
             talking about it"
        );
        assert_eq!(elbow(&same, &r[3]).ink, GuideInk::Selected);
    }

    /// Root → one frame → one group → two rects: three deep, which is the shallowest
    /// tree that has an ancestor trunk *and* a branch that closes.
    fn app_with_a_nested_tree(ctx: &egui::Context) -> MastikApp {
        theme::install(ctx);
        let mut app = MastikApp::headless(ctx);
        let mut ids = IdSource::new(0x1AEA);
        let root = ids.mint();
        let mut doc = Document::new(root);
        let frame = ids.mint();
        let group = ids.mint();
        let mut ops = vec![
            Operation::CreateNode {
                id: frame,
                parent: root,
                index: 0,
                kind: NodeKind::Artboard {
                    size: Size::new(400.0, 300.0),
                    corner_radii: mastik_core::kurbo::RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            },
            Operation::CreateNode {
                id: group,
                parent: frame,
                index: 0,
                kind: NodeKind::Group,
                transform: None,
                name: None,
            },
        ];
        for i in 0..2 {
            ops.push(Operation::CreateNode {
                id: ids.mint(),
                parent: group,
                index: i,
                kind: NodeKind::Rect {
                    size: Size::new(10.0, 10.0),
                    corner_radii: Default::default(),
                    corner_smoothing: 0.0,
                },
                transform: None,
                name: None,
            });
        }
        doc.apply(&Transaction(ops)).expect("the tree");
        app.session.adopt_document(doc, None);
        app
    }

    /// Every line segment the panel paints, with the pointer wherever `at` says.
    /// Five passes, since a widget's interaction state is last frame's.
    fn dashes(
        app: &mut MastikApp,
        ctx: &egui::Context,
        at: Option<egui::Pos2>,
    ) -> Vec<(egui::Pos2, egui::Pos2, egui::Color32)> {
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(300.0, 600.0),
            )),
            ..Default::default()
        };
        if let Some(p) = at {
            input.events.push(egui::Event::PointerMoved(p));
        }
        let mut full = ctx.run_ui(input.clone(), |ui| app.layers_tree(ui));
        for _ in 1..5 {
            full = ctx.run_ui(input.clone(), |ui| app.layers_tree(ui));
        }
        full.shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                egui::Shape::LineSegment { points, stroke } => {
                    Some((points[0], points[1], stroke.color))
                }
                _ => None,
            })
            .collect()
    }

    /// The trunk is inked through the junction the elbow leaves it at: asserted on
    /// the painted dashes, the first dash under each elbow with a carried-on trunk
    /// starts at the elbow. The ink-from-above half is only a guard.
    /// flip: restore the dash offset `(-(elbow - top)).rem_euclid(4.0)` → fails with
    /// the trunk resuming 2.5pt below the elbow.
    #[test]
    fn the_trunk_is_inked_through_the_junction() {
        let ctx = crate::theme::test_context();
        let mut app = app_with_a_nested_tree(&ctx);
        let all = dashes(&mut app, &ctx, None);
        let vertical = |c: f32| -> Vec<(egui::Pos2, egui::Pos2)> {
            all.iter()
                .filter(|(a, b, _)| a.x == b.x && (a.x - c).abs() < 0.01)
                .map(|(a, b, _)| (*a, *b))
                .collect()
        };

        // Each elbow, as the y it sits on and the column it leaves. Every dash comes
        // back separately, so a run's start is the leftmost of them.
        let mut ys: Vec<f32> = all
            .iter()
            .filter(|(a, b, _)| a.y == b.y)
            .map(|(a, ..)| a.y)
            .collect();
        ys.sort_by(f32::total_cmp);
        ys.dedup();
        assert_eq!(ys.len(), 3, "the fixture: three rows have elbows");
        let elbows: Vec<(f32, f32)> = ys
            .iter()
            .map(|&y| {
                let start = all
                    .iter()
                    .filter(|(a, b, _)| a.y == b.y && a.y == y)
                    .map(|(a, ..)| a.x)
                    .fold(f32::INFINITY, f32::min);
                (y, snap_across(start - ELBOW_CLEAR, 1.0, 1.0).0)
            })
            .collect();

        let mut carried = 0;
        for (y, column) in elbows {
            let runs = vertical(column);
            assert!(
                runs.iter().any(|(a, b)| a.y < y && b.y >= y - 0.01),
                "the guard: the trunk at x {column} reaches the elbow at y {y} from \
                 above at all"
            );
            let Some(first) = runs
                .iter()
                .filter(|(_, b)| b.y > y + 0.01)
                .map(|(a, _)| a.y)
                .min_by(f32::total_cmp)
            else {
                continue; // a last child: nothing carries on below this elbow
            };
            carried += 1;
            assert!(
                first <= y + 0.01,
                "the trunk at x {column} resumes {:.1}pt below the elbow at y {y}",
                first - y
            );
        }
        assert!(
            carried > 0,
            "the fixture: at least one elbow has a trunk carrying on below it, or \
             the assertion above was never reached"
        );
    }

    /// The pointer on a row lights that row's guides through the panel: the wiring
    /// of `hovered` into `TreeRow`. The pointer goes on the last row, so the lit path
    /// crosses a row; below the tree nothing lights.
    /// flip: push `hovered: false` into every `TreeRow` → the lit count is 0, not 18.
    #[test]
    fn the_pointer_on_a_row_lights_its_guides() {
        let ctx = crate::theme::test_context();
        let mut app = app_with_a_nested_tree(&ctx);
        let lit = |v: &[(egui::Pos2, egui::Pos2, egui::Color32)]| {
            v.iter().filter(|(.., c)| *c == guide_hover()).count()
        };

        let away = dashes(&mut app, &ctx, Some(egui::pos2(250.0, 500.0)));
        assert!(!away.is_empty(), "the fixture: the panel is drawing guides");
        assert_eq!(
            lit(&away),
            0,
            "with the pointer below the tree nothing is on the path"
        );

        // Four rows on a 27pt pitch: y 100 is the last of them.
        let on_row = dashes(&mut app, &ctx, Some(egui::pos2(120.0, 100.0)));
        assert!(lit(&on_row) > 0, "the pointer on a row lights its path");
        for (a, b, _) in on_row.iter().filter(|(.., c)| *c == guide_hover()) {
            if a.x == b.x {
                assert_eq!(
                    a.x, 42.5,
                    "the lit trunk is the one the row hangs off, not another level"
                );
            }
        }
    }

    /// The walk feeds the guides and the preference reaches the painter, asserted on
    /// the dashes' x's (the snapped columns 11.5 and 42.5) as well as their count.
    /// flip: drop the `self.prefs.tree_guides` test → the second half fails with the
    /// same count as the first.
    #[test]
    fn the_panel_draws_the_guides_and_the_preference_switches_them_off() {
        let ctx = crate::theme::test_context();
        let mut app = app_with_a_nested_tree(&ctx);
        let on = dashes(&mut app, &ctx, None);
        assert!(
            !on.is_empty(),
            "a tree three deep draws guides, and this one drew none"
        );
        for (a, b, _) in &on {
            if a.x == b.x {
                assert!(
                    [11.5_f32, 42.5].contains(&a.x),
                    "a vertical guide off the caret columns, at x {}",
                    a.x
                );
            } else {
                assert_eq!(a.y, b.y, "a guide that is neither vertical nor horizontal");
            }
        }
        assert!(
            on.iter().any(|(a, b, _)| a.y == b.y && a.x != b.x),
            "and the elbows are drawn too, not only the trunks"
        );

        app.prefs.tree_guides = false;
        assert!(
            dashes(&mut app, &ctx, None).is_empty(),
            "switched off, the panel draws no line at all"
        );
    }
}
