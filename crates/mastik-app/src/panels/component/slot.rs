//! A list item's override slot (the dot, `+` or ↺ at a row's end), the ghost
//! row an instance's removed item leaves in its list, and the source list both
//! are read against.

use super::*;

/// A list item's reserved 14-pt trailing slot: empty while the item follows its
/// main, the dot when it differs, `+` when it is the instance's own, ↺ on an
/// overridden item whose row is `hot` or which the keyboard has focused; answers
/// whether that was clicked. Only the ↺ is a tab stop, and stays one while focused.
/// ⚠️ **`hot` comes from the caller**: this right-to-left run's own box begins
/// past the row's label.
pub(crate) fn item_slot(
    ui: &mut egui::Ui,
    state: mastik_core::reset::ItemState,
    hot: bool,
) -> bool {
    item_slot_response(ui, state, hot, "Reset to main").is_some_and(|r| r.clicked())
}

/// [`item_slot`] whose overridden item also offers its push on a right-click
/// (`ui::reset_push_menu`): answers the reset or the push asked for. A push is
/// requested through `ui::request_push`, for the reset's door to take.
pub(crate) fn item_slot_menu(
    ui: &mut egui::Ui,
    state: mastik_core::reset::ItemState,
    hot: bool,
) -> Option<ui::ResetOrPush> {
    item_slot_menu_tipped(ui, state, hot, "Reset to main")
}

/// [`item_slot_menu`] whose ↺ says `tip`: the timeline's track rows, where it
/// names what differs (the track, or the field it keys).
pub(crate) fn item_slot_menu_tipped(
    ui: &mut egui::Ui,
    state: mastik_core::reset::ItemState,
    hot: bool,
    tip: &str,
) -> Option<ui::ResetOrPush> {
    let resp = item_slot_response(ui, state, hot, tip)?;
    let menu = ui::reset_push_menu(&resp, "Reset to main", "Push to main");
    match resp.clicked() {
        true => Some(ui::ResetOrPush::Reset),
        false => menu,
    }
}

/// The width of a list item's override slot (`item_slot_menu`), which a row
/// keeps clear at its end beside its own controls.
pub(crate) const ITEM_SLOT_W: f32 = 14.0;

/// What a layer, a track or a field an instance holds of its own, and not its
/// main, says wherever it is marked: the item slot, the Layers row, the card.
pub(crate) const INSTANCE_OWN: &str = "Local to this instance — not in the main";

/// The slot's painting; answers the ↺'s response on an overridden item, which
/// says `tip`.
fn item_slot_response(
    ui: &mut egui::Ui,
    state: mastik_core::reset::ItemState,
    hot: bool,
    tip: &str,
) -> Option<egui::Response> {
    use mastik_core::reset::ItemState;
    // Still a stop while it holds the focus, so a reset from the keys leaves the
    // focus where it was rather than dropping it.
    let focused = ui.memory(|m| m.has_focus(ui.next_auto_id()));
    let sense = match state {
        ItemState::Overridden => egui::Sense::click(),
        ItemState::Follows | ItemState::Local if focused => egui::Sense::click(),
        ItemState::Follows | ItemState::Local => egui::Sense::hover(),
    };
    let (rect, resp) = ui.allocate_exact_size(
        egui::vec2(ITEM_SLOT_W, ui.max_rect().height().min(ui::CONTROL_H)),
        sense,
    );
    let hot = hot || resp.has_focus();
    let p = ui.painter();
    match state {
        ItemState::Follows => None,
        ItemState::Local => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                icon::INSTANCE_LOCAL,
                theme::icon_font(ui::RESET_GLYPH_PT),
                theme::text::muted(),
            );
            resp.on_hover_text(INSTANCE_OWN);
            None
        }
        ItemState::Overridden if hot => {
            p.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                icon::ARROW_COUNTER_CLOCKWISE,
                theme::icon_font(ui::RESET_GLYPH_PT),
                theme::text::strong(),
            );
            Some(resp.on_hover_text(tip))
        }
        ItemState::Overridden => {
            ui::override_dot(p, rect.center());
            Some(resp)
        }
    }
}

/// What leads a [`ghost_row`]'s label — the live row's own lead, so the two line
/// up down a list.
#[derive(Clone, Copy)]
pub(crate) enum GhostLead<'a> {
    /// A paint row's: the grip's column left blank, then a dimmed chip where the
    /// swatch sits.
    Chip,
    /// An effect row's: its kind's glyph.
    Glyph(&'a str),
    /// Nothing: the label at the field's inset (an export, a layout grid).
    Plain,
}

/// A **ghost row**: an item the instance removed while its main still has it,
/// drawn dashed and dim with a restore button in the eye's column (a
/// [`GhostLead::Plain`] row gets one too), laid out as the live row is with 3px
/// corners (the live field's are 5). A right-click offers *Restore* and *Push
/// removal to main*. Answers which was asked for.
/// ⚠️ **Lists only**: a deleted child *layer* has only the card's *Restore
/// removed children*.
pub(crate) fn ghost_row(
    ui: &mut egui::Ui,
    lead: GhostLead<'_>,
    label: &str,
) -> Option<ui::ResetOrPush> {
    let h = ui::CONTROL_H;
    let gap = ui::CARD_COL_GAP;
    let width = ui.available_width() - h - gap;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = gap;
        let (rect, row) = ui.allocate_exact_size(egui::vec2(width, h), egui::Sense::click());
        let menu = ui::reset_push_menu(&row, "Restore", "Push removal to main");
        // The push is this row's, not a reset's: nothing else takes the request.
        if menu == Some(ui::ResetOrPush::Push) {
            ui::take_push(ui.ctx());
        }
        let p = ui.painter();
        let dash = egui::Stroke::new(1.0, theme::text::faint());
        p.extend(egui::Shape::dashed_line(
            &rounded_outline(rect.shrink(0.5), 3.0),
            dash,
            3.0,
            3.0,
        ));
        // The field's content edge: its hairline, then `FIELD_PAD_X`.
        let x0 = rect.left() + 1.0 + ui::FIELD_PAD_X;
        let y = rect.center().y;
        let text_x = match lead {
            GhostLead::Chip => {
                // The grip's 11pt and the row's spacing, then the chip.
                let chip = egui::Rect::from_min_size(
                    egui::pos2(x0 + 11.0 + PAINT_CHIP_GAP, y - PAINT_CHIP / 2.0),
                    egui::Vec2::splat(PAINT_CHIP),
                );
                p.rect_filled(chip, 4.0, theme::text::faint().gamma_multiply(0.5));
                chip.right() + PAINT_CHIP_GAP
            }
            GhostLead::Glyph(g) => {
                let r = p.text(
                    egui::pos2(x0, y),
                    egui::Align2::LEFT_CENTER,
                    g,
                    theme::icon_font(ui::CONTROL_GLYPH_PT),
                    theme::text::faint(),
                );
                r.right() + PAINT_CHIP_GAP
            }
            GhostLead::Plain => x0,
        };
        p.text(
            egui::pos2(text_x, y),
            egui::Align2::LEFT_CENTER,
            label,
            egui::FontId::proportional(ui::CONTROL_PT),
            theme::text::faint(),
        );
        let restore = ui::field_button(ui, icon::ARROW_COUNTER_CLOCKWISE, h, FieldButton::Off)
            .on_hover_text("Restore — put the main's item back")
            .clicked();
        match restore {
            true => Some(ui::ResetOrPush::Reset),
            false => menu,
        }
    })
    .inner
}

/// The closed outline of `r` with corners of radius `radius`, as points for
/// [`egui::Shape::dashed_line`] — which has no rounded-rect form of its own.
fn rounded_outline(r: egui::Rect, radius: f32) -> Vec<egui::Pos2> {
    const STEPS: usize = 4;
    let corners = [
        (r.right_top() + egui::vec2(-radius, radius), -90.0_f32),
        (r.right_bottom() + egui::vec2(-radius, -radius), 0.0),
        (r.left_bottom() + egui::vec2(radius, -radius), 90.0),
        (r.left_top() + egui::vec2(radius, radius), 180.0),
    ];
    let mut pts = vec![egui::pos2(r.left() + radius, r.top())];
    for (c, start) in corners {
        for i in 0..=STEPS {
            let a = (start + 90.0 * i as f32 / STEPS as f32).to_radians();
            pts.push(c + radius * egui::vec2(a.cos(), a.sin()));
        }
    }
    pts.push(pts[0]);
    pts
}

impl MastikApp {
    /// Whether the instance layer `id` removed any of its source's items from the
    /// list `read` takes — the ghost rows that keep a list card with no item of
    /// its own from reading, and closing, as empty. `false` for `None`
    /// and outside an instance.
    pub(crate) fn has_ghosts<T: Clone>(
        &self,
        id: Option<NodeId>,
        read: impl Fn(&mastik_core::Node) -> &[mastik_core::Keyed<T>],
    ) -> bool {
        let doc = &self.session.doc;
        let Some(cur) = id.and_then(|id| doc.get(id)) else {
            return false;
        };
        mastik_core::reset::source_of(doc, cur.id())
            .and_then(|s| doc.get(s))
            .is_some_and(|src| !mastik_core::reset::removed_items(read(src), read(cur)).is_empty())
    }

    /// The list `read` takes from the node `id` is compared with — its source's
    /// (`reset::source_of`) — or `None` outside an instance. What a list card
    /// reads its rows' trailing slots and its ghost rows against.
    pub(crate) fn source_list<T: Clone>(
        &self,
        id: NodeId,
        read: impl Fn(&mastik_core::Node) -> &[mastik_core::Keyed<T>],
    ) -> Option<Vec<mastik_core::Keyed<T>>> {
        let doc = &self.session.doc;
        mastik_core::reset::source_of(doc, id)
            .and_then(|s| doc.get(s))
            .map(|s| read(s).to_vec())
    }
}
