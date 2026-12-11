//! The override marks every inspector card wears on a field an instance holds
//! away from its main (`components.md`): the mark itself ([`OverrideMark`]), a
//! marked label or eyebrow whose click is the reset, an overridden dropdown's
//! dot and reset row, and how a mark's tooltip names a number.

use crate::theme::{self, icon};
use crate::ui;
use eframe::egui;
use mastik_core::Transaction;

/// One overridden field's mark: its tooltip, *Reset to main · 168*, and the
/// transaction that writes the main's value back into that field alone.
#[derive(Clone)]
pub(super) struct OverrideMark {
    pub(super) tip: String,
    pub(super) tx: Transaction,
}

impl OverrideMark {
    pub(super) fn field(&self) -> ui::FieldMark<'_> {
        ui::FieldMark { tip: &self.tip }
    }

    /// One mark for a field two stored values stand behind — a laid-out W, which
    /// is the size and the item's `width` — resetting both, and naming the first's
    /// value where both differ.
    pub(super) fn and(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        match (a, b) {
            (Some(mut a), Some(b)) => {
                a.tx.0.extend(b.tx.0);
                Some(a)
            }
            (a, b) => a.or(b),
        }
    }

    /// [`Self::and`] for two marks that each write a layer's whole layout (a
    /// `SetDisplay`, a `SetLayoutItem`) from its current one with their own field
    /// put back: applied in turn, the second would write the first's field back
    /// over its reset, so two such ops on one layer merge field by field against
    /// the layer's value in `doc`.
    pub(super) fn and_in(
        doc: &mastik_core::Document,
        a: Option<Self>,
        b: Option<Self>,
    ) -> Option<Self> {
        let (mut a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (a, b) => return a.or(b),
        };
        for op in b.tx.0 {
            let merged =
                a.tx.0
                    .iter()
                    .enumerate()
                    .find_map(|(i, x)| merged_layout(doc, x, &op).map(|m| (i, m)));
            match merged {
                Some((i, m)) => a.tx.0[i] = m,
                None => a.tx.0.push(op),
            }
        }
        Some(a)
    }
}

/// Two whole-layout writes of one layer as one: each leaf that `a` changed from
/// the layer's value in `doc` taken from `a`, the rest from `b`. `None` for ops of
/// another kind or layer.
fn merged_layout(
    doc: &mastik_core::Document,
    a: &mastik_core::Operation,
    b: &mastik_core::Operation,
) -> Option<mastik_core::Operation> {
    use mastik_core::Operation as O;
    let base = match (a, b) {
        (O::SetDisplay { id, .. }, O::SetDisplay { id: other, .. }) if id == other => {
            O::SetDisplay {
                id: *id,
                display: doc.get(*id)?.display().cloned(),
            }
        }
        (O::SetLayoutItem { id, .. }, O::SetLayoutItem { id: other, .. }) if id == other => {
            O::SetLayoutItem {
                id: *id,
                item: *doc.get(*id)?.item(),
            }
        }
        _ => return None,
    };
    let [base, a, b] = [&base, a, b].map(|op| serde_json::to_value(op).ok());
    serde_json::from_value(merge3(&base?, &a?, &b?)).ok()
}

/// `a` and `b`, two edits of `base`, as one: where `a` left a leaf as it was, `b`'s.
fn merge3(
    base: &serde_json::Value,
    a: &serde_json::Value,
    b: &serde_json::Value,
) -> serde_json::Value {
    use serde_json::Value;
    if a == base {
        return b.clone();
    }
    if b == base {
        return a.clone();
    }
    match (base, a, b) {
        (Value::Object(o), Value::Object(x), Value::Object(y)) => {
            let mut out = serde_json::Map::new();
            for k in x.keys().chain(y.keys()) {
                if out.contains_key(k) {
                    continue;
                }
                let at =
                    |m: &serde_json::Map<String, Value>| m.get(k).cloned().unwrap_or(Value::Null);
                let leaf = merge3(&at(o), &at(x), &at(y));
                // A key a side left out is its default: left out again, not null.
                let written = [x.get(k), y.get(k)].contains(&Some(&Value::Null));
                if !leaf.is_null() || written {
                    out.insert(k.clone(), leaf);
                }
            }
            Value::Object(out)
        }
        _ => a.clone(),
    }
}

/// An overridden dropdown's reset, as the open list's first row — ↺ *Reset to
/// main · Alpha*, then a rule. A dropdown's face is one press target that opens
/// the list, with no label slot to give the ↺, so the reset is the first thing
/// the press shows, and *Push to main* the second (`ui::request_push`). Answers
/// whether either was clicked.
pub(super) fn menu_reset_row(ui: &mut egui::Ui, mark: &OverrideMark) -> bool {
    let hit = ui
        .selectable_label(
            false,
            ui::glyph_and_text(icon::ARROW_COUNTER_CLOCKWISE, &mark.tip),
        )
        .clicked();
    let refused = ui::push_refusal(ui.ctx());
    let push = ui
        .add_enabled_ui(refused.is_none(), |ui| {
            ui.selectable_label(
                false,
                ui::glyph_and_text(icon::PUSH_TO_MAIN, "Push to main"),
            )
        })
        .inner
        .on_disabled_hover_text(refused.unwrap_or_default())
        .clicked();
    if push {
        ui::request_push(ui.ctx());
    }
    ui::popup_rule(ui);
    hit || push
}

/// [`ui::labelled`] whose fields an instance overrides: the mark sits on the
/// eyebrow (full brightness with a dot, ↺ under the pointer), and a click on it
/// is the reset, which the second return value reports. Unmarked, exactly
/// [`ui::labelled`].
pub(super) fn labelled_marked<R>(
    ui: &mut egui::Ui,
    label: &str,
    mark: Option<&OverrideMark>,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    match mark {
        None => (ui::labelled(ui, label, add), false),
        Some(_) => labelled_marked_lit(ui, label, mark, false, add),
    }
}

/// [`labelled_marked`] whose eyebrow lights when `lit` (`ui::labelled_lit`). A
/// marked eyebrow keeps the mark's ink: the dot says more than the light.
pub(super) fn labelled_marked_lit<R>(
    ui: &mut egui::Ui,
    label: &str,
    mark: Option<&OverrideMark>,
    lit: bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> (R, bool) {
    if mark.is_none() {
        return (ui::labelled_lit(ui, label, lit, add), false);
    }
    let mut hit = false;
    let r = ui
        .scope(|ui| {
            // `ui::labelled`'s two gaps, with the eyebrow drawn by `label_mark`.
            ui.spacing_mut().item_spacing.y = 0.0;
            hit = label_mark(ui, None, label, ui::EYEBROW_PT, theme::text::faint(), mark);
            ui.add_space(ui::SECTION_LABEL_GAP);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.y = ui::CARD_ROW_GAP;
                add(ui)
            })
            .inner
        })
        .inner;
    (r, hit)
}

/// A row's label carrying an override mark: at full brightness with the dot after
/// it, and with the pointer on the label ↺ in the dot's place, the mark's
/// tooltip, and a click that is the reset. Unmarked, the label in `ink`. `size`
/// is the label's slot, its text centred in it; `None` is the text's own width.
/// Answers whether the reset was clicked. Drawn in capitals, as an eyebrow,
/// while the menu and tooltip name `text` as written.
pub(super) fn label_mark(
    ui: &mut egui::Ui,
    size: Option<egui::Vec2>,
    text: &str,
    pt: f32,
    ink: egui::Color32,
    mark: Option<&OverrideMark>,
) -> bool {
    label_mark_cased(ui, size, egui::Align::Center, text, true, pt, ink, mark)
}

/// The room a right-aligned [`label_mark_in`] keeps after its text for the dot,
/// and for the ↺ that takes its place on hover — 12pt, so neither reaches the
/// control beside it. The centred [`label_mark`] does not read it.
pub(super) const MARK_ROOM: f32 = 12.0;

/// [`label_mark`] with the text placed by `align` in its slot: centred, or —
/// [`egui::Align::Max`] — **right-aligned against the control it labels**, with
/// [`MARK_ROOM`] kept for the mark and a label too long for the slot cut with an
/// ellipsis, its whole name in the tooltip. The Component card's label column
/// uses it.
pub(super) fn label_mark_in(
    ui: &mut egui::Ui,
    size: Option<egui::Vec2>,
    align: egui::Align,
    text: &str,
    pt: f32,
    ink: egui::Color32,
    mark: Option<&OverrideMark>,
) -> bool {
    label_mark_cased(ui, size, align, text, false, pt, ink, mark)
}

/// [`label_mark_in`], drawn in capitals when `caps`; the menu row and the
/// tooltips name `text` as written, in the app's sentence case.
#[allow(clippy::too_many_arguments)]
fn label_mark_cased(
    ui: &mut egui::Ui,
    size: Option<egui::Vec2>,
    align: egui::Align,
    text: &str,
    caps: bool,
    pt: f32,
    ink: egui::Color32,
    mark: Option<&OverrideMark>,
) -> bool {
    let color = match mark {
        Some(_) => theme::text::strong(),
        None => ink,
    };
    let shown = match caps {
        true => text.to_uppercase(),
        false => text.to_owned(),
    };
    let right = align == egui::Align::Max && size.is_some();
    let (galley, cut) = match size.filter(|_| right) {
        Some(slot) => fitted_label(ui, &shown, pt, color, (slot.x - MARK_ROOM).max(0.0)),
        None => (
            ui.painter()
                .layout_no_wrap(shown, egui::FontId::proportional(pt), color),
            false,
        ),
    };
    let w = galley.size().x;
    // The dot's room beside the text, so a marked label's width does not move
    // what follows it.
    let want = size.unwrap_or(galley.size() + egui::vec2(8.0, 0.0));
    let sense = match mark {
        Some(_) => egui::Sense::click(),
        None => egui::Sense::hover(),
    };
    let (rect, resp) = ui.allocate_exact_size(want, sense);
    let left = match size {
        Some(_) if right => rect.right() - MARK_ROOM - w,
        Some(_) => rect.center().x - w / 2.0,
        None => rect.left(),
    };
    let at = egui::pos2(left, rect.center().y - galley.size().y / 2.0);
    ui.painter().galley(at, galley, color);
    let Some(m) = mark else {
        if cut {
            resp.on_hover_text(text);
        }
        return false;
    };
    if resp.hovered() {
        ui.painter().text(
            egui::pos2(at.x + w + 6.0, rect.center().y),
            egui::Align2::CENTER_CENTER,
            icon::ARROW_COUNTER_CLOCKWISE,
            theme::icon_font(ui::RESET_GLYPH_PT),
            theme::text::strong(),
        );
    } else {
        ui::override_dot(ui.painter(), at + egui::vec2(w + 1.5, 3.0));
    }
    // A cut label names itself in the tooltip too, over the mark's reset.
    let resp = match cut {
        true => resp.on_hover_text(format!("{text}\n{}", m.tip)),
        false => resp.on_hover_text(&m.tip),
    };
    // The push beside the reset, on a right-click (`ui::reset_push_menu`).
    let menu = ui::reset_push_menu(&resp, "Reset to main", &format!("Push {text} to main"));
    resp.clicked() || menu.is_some()
}

/// `text` laid out on one line no wider than `max_w`, cut with an ellipsis, and
/// whether it was cut — what decides that a label names itself in a tooltip.
/// 🚨 **Asked of `Galley::elided`, never of the text**: `Galley::text()` is the
/// *job's* whole text, so comparing it with `text` is false for every label.
fn fitted_label(
    ui: &egui::Ui,
    text: &str,
    pt: f32,
    color: egui::Color32,
    max_w: f32,
) -> (std::sync::Arc<egui::Galley>, bool) {
    let mut job = egui::text::LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat::simple(egui::FontId::proportional(pt), color),
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w,
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let galley = ui.painter().layout_job(job);
    let cut = galley.elided;
    (galley, cut)
}

/// An overridden dropdown's dot, where it has no label to sit after: beside its
/// chevron, at the height a field's dot sits beside its label.
pub(super) fn combo_dot(p: &egui::Painter, face: egui::Rect) {
    ui::override_dot(p, egui::pos2(face.right() - 26.0, face.center().y - 4.0));
}

/// A number as a mark's tooltip names it — two decimals at most, trailing zeros
/// dropped: *Reset to main · 168*.
pub(super) fn mark_num(v: f64) -> String {
    let s = format!("{v:.2}");
    match s.trim_end_matches('0').trim_end_matches('.') {
        "-0" => "0".to_owned(),
        s => s.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// **A label cut to its slot says so, and one that fits does not.** A tooltip
    /// never reaches `FullOutput::shapes`, so the answer it hangs from is what is
    /// asserted. Flip, run: `cut` back to `galley.text() != text` fails *"a long
    /// name is cut"*.
    #[test]
    fn a_label_cut_to_its_slot_names_itself_and_one_that_fits_does_not() {
        let ctx = crate::theme::test_context();
        crate::theme::install(&ctx);
        let _ = ctx.run_ui(Default::default(), |_| {});
        let _ = ctx.run_ui(Default::default(), |ui| {
            let w = 76.0 - MARK_ROOM;
            let long = "Initials kana for the avatar";
            let (galley, cut) = fitted_label(ui, long, 12.0, egui::Color32::WHITE, w);
            assert_eq!(galley.text(), long, "the job's text, whole");
            assert!(galley.size().x <= w + 0.5, "laid out inside the slot");
            assert!(cut, "a long name is cut");
            let (_, cut) = fitted_label(ui, "Size", 12.0, egui::Color32::WHITE, w);
            assert!(!cut, "a name that fits is not");
        });
    }
}
