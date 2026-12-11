//! The Key popover: in Motion mode, over the key clicked in the timeline, the
//! keys picked there — their time, their value and the ease to the next key
//! (`docs/design/motion.md`).
//!
//! The ease is the Prototype card's timing rows (`timing_fields`), with *Steps*
//! added, which keys alone offer. Several keys picked show what they share and
//! *Mixed* for the rest; an edit gives every one of them the value set.

use crate::app::MastikApp;
use crate::motion::{self, KeyRef, panel::place};
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use mastik_core::motion::{Ease, Jump, Property, Track, Value};
use mastik_core::peniko::Color;
use mastik_core::prototype::Timing;
use mastik_core::{Keyed, NodeId, Transaction};

/// The ease kinds a key offers, in the card's order.
const KINDS: [&str; 3] = ["Curve", "Spring", "Steps"];

/// `steps()`'s jumps, as the card names them.
const JUMPS: [(Jump, &str); 4] = [
    (Jump::End, "Jump end"),
    (Jump::Start, "Jump start"),
    (Jump::None, "Jump none"),
    (Jump::Both, "Jump both"),
];

impl MastikApp {
    /// The Key popover, above the key the timeline drew it from
    /// (`Motion::popover_at`) while it is open: a *Key* head with its ×, then
    /// the picked keys' rows. It closes on the ×, `Escape` or a click away;
    /// the lanes close it when no picked key is drawn.
    pub(crate) fn key_popover(&mut self, ctx: &egui::Context) {
        let Some(at) = self
            .session
            .motion
            .popover_at
            .filter(|_| self.session.motion.popover.is_some())
        else {
            return;
        };
        // A press on a list of the popover's own (the curve, the jump) is no
        // click away.
        let over_overlay = ctx
            .pointer_interact_pos()
            .and_then(|p| ctx.layer_id_at(p))
            .is_some_and(|l| l.order >= egui::Order::Foreground);
        let mut close = false;
        let shown = egui::Area::new(egui::Id::unique("motion-key-popover"))
            .order(egui::Order::Foreground)
            .pivot(egui::Align2::CENTER_BOTTOM)
            .fixed_pos(at.center_top() - egui::vec2(0.0, ui::MENU_GAP))
            .constrain_to(ctx.input(|i| i.content_rect()).shrink(ui::SCREEN_MARGIN))
            .show(ctx, |ui| {
                ui::hold_tab(ui);
                ui::menu_frame(ui::POPOVER_PAD).show(ui, |ui| {
                    let inner = ui::menu_inner_w(crate::app::POPOVER_W, ui::POPOVER_PAD);
                    ui.set_width(inner);
                    ui.spacing_mut().item_spacing.y = ui::POPOVER_SECTION_GAP;
                    if ui::popover_head_glyph(ui, Some(icon::KEYFRAME), "Key") {
                        close = true;
                    }
                    self.key_body(ui, inner);
                });
            });
        let menu = shown.response;
        // Its rows come and go with the ease's kind, and it hangs from its foot.
        ui::settle_size(ctx, menu.id.with("size"), menu.rect.size());
        let press_away = super::press_began_away(ctx, menu.layer_id.id, menu.rect, at);
        let clicked_away = super::dismissed_by_click(super::ClickAway {
            clicked: ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Primary)),
            over_overlay,
            on_menu: menu.contains_pointer(),
            on_head: ctx.pointer_latest_pos().is_some_and(|p| at.contains(p)),
            on_picker: false,
            in_gesture: ctx.dragged_id().is_some() || self.gesture_cancelled,
            press_away,
        });
        if close || clicked_away {
            self.session.motion.popover = None;
        } else if ui::popover_escaped(ctx) {
            // Closed after the body: its fields read the same press as given up.
            self.session.motion.popover = None;
        } else {
            ui::keep_popover_escape(ctx);
        }
    }

    /// The picked keys' rows, `w` wide: what they are, their *Time* and
    /// *Value*, and the ease to the next key.
    pub(crate) fn key_body(&mut self, ui: &mut egui::Ui, w: f32) {
        let picked = self.session.motion.selected.clone();
        let doc = &self.session.doc;
        // The picked keys that still stand, with their track.
        let keys: Vec<(KeyRef, Keyed<Track>)> = picked
            .iter()
            .filter_map(|k| {
                let t = doc.get(k.node)?.tracks().iter().find(|t| t.id == k.track)?;
                t.key_at(k.ms)?;
                Some((*k, t.clone()))
            })
            .collect();
        if keys.is_empty() {
            return;
        }
        let Some(cx) = motion::Ctx::of(&self.session) else {
            return;
        };
        let (first, track) = &keys[0];
        let layer = doc
            .get(first.node)
            .map(|n| n.name().to_string())
            .unwrap_or_default();
        let next = track.keys.iter().find(|k| k.ms > first.ms).map(|k| k.ms);
        // Under a scroll a key's place reads in px, in view in percent.
        let t = self.motion_timeline().unwrap_or_default();
        let head = match (keys.len(), next) {
            (1, Some(n)) => format!(
                "{layer} {} · {} → {}",
                motion::property_name(doc, first.node, track.property),
                place(&t, f64::from(first.ms)),
                place(&t, f64::from(n))
            ),
            (1, None) => format!(
                "{layer} {} · {}",
                motion::property_name(doc, first.node, track.property),
                place(&t, f64::from(first.ms))
            ),
            (n, _) => format!("{n} keys"),
        };
        ui.label(
            egui::RichText::new(head)
                .size(ui::SMALL_PT)
                .color(theme::text::muted()),
        );
        self.key_time_value(ui, w, &keys, cx.design_ms);
        // The ease: of each picked key that has a next one.
        let eased: Vec<(KeyRef, Ease)> = keys
            .iter()
            .filter(|(k, t)| t.keys.iter().any(|o| o.ms > k.ms))
            .filter_map(|(k, t)| t.key_at(k.ms).map(|key| (*k, key.ease)))
            .collect();
        if eased.is_empty() {
            ui::note_line(
                ui,
                icon::INFO,
                theme::text::dim(),
                "The last key has no ease: nothing follows it",
                None,
            );
            return;
        }
        let shared = eased
            .iter()
            .all(|(_, e)| *e == eased[0].1)
            .then_some(eased[0].1);
        let refs: Vec<KeyRef> = eased.iter().map(|(k, _)| *k).collect();
        ui::labelled(ui, "Ease to next key", |ui| {
            self.key_ease_fields(ui, w, &refs, shared, cx.design_ms);
        });
    }

    /// The picked keys' *Time* and *Value*: what they share, *Mixed* where they
    /// differ, as the inspector shows several layers. An edit gives every key the
    /// value set. *Value* is a number while every key's has one unit and range, a
    /// colour field while every key is a colour, and *Shown · Hidden* while every
    /// key is a visibility.
    fn key_time_value(
        &mut self,
        ui: &mut egui::Ui,
        w: f32,
        keys: &[(KeyRef, Keyed<Track>)],
        design_ms: u32,
    ) {
        let half = (w - ui::CARD_COL_GAP) / 2.0;
        let refs: Vec<KeyRef> = keys.iter().map(|(k, _)| *k).collect();
        let first = refs[0];
        let time_mixed = refs.iter().any(|k| k.ms != first.ms);
        // Each key's value, with how its number is shown.
        let values: Vec<(Value, Property)> = keys
            .iter()
            .filter_map(|(k, t)| t.key_at(k.ms).map(|key| (key.value, t.property)))
            .collect();
        // Opacity shares scale's unit but not its range; visibility is a choice.
        let numbers: Option<Vec<f64>> = values
            .iter()
            .map(|(v, p)| match v {
                Value::Number(n)
                    if unit_of(*p) == unit_of(values[0].1)
                        && p.range() == values[0].1.range()
                        && !p.is_held() =>
                {
                    Some(*n)
                }
                _ => None,
            })
            .collect();
        let colours: Option<Vec<Color>> = values.iter().map(|(v, _)| v.color()).collect();
        let visible: Option<Vec<bool>> = values
            .iter()
            .map(|(v, p)| match (p, v) {
                (Property::Visible, Value::Number(n)) => Some(*n >= 0.5),
                _ => None,
            })
            .collect();
        // A key's time reads in what the timeline follows: ms over time, px of
        // the scroller's offset under a scroll, percent of the range in view.
        let t = self.motion_timeline().unwrap_or_default();
        let len = f64::from(t.length_ms.max(1));
        // Each is `a + ms × b`.
        let (unit, a, b) = match t.drive {
            mastik_core::motion::Drive::Time => ("ms", 0.0, 1.0),
            mastik_core::motion::Drive::Scroll { from, to, .. } => {
                ("px", from, (to - from).max(1.0) / len)
            }
            mastik_core::motion::Drive::View(_) => ("%", 0.0, 100.0 / len),
        };
        let ms_of = |shown: f64| (shown - a) / b;
        let was = (a + f64::from(first.ms) * b).round();
        // Both land on release, so a scrub holds its number until then.
        let (time_held, value_held) = (
            egui::Id::unique("motion-key-time"),
            egui::Id::unique("motion-key-value"),
        );
        let mut ms = motion::panel::scrub_held(ui, time_held, was);
        let mut out: Option<Result<Transaction, String>> = None;
        // Named as the timeline's drag and arrows name the same move.
        let moved = match refs.len() {
            1 => "Move key".to_string(),
            n => format!("Move {n} keys"),
        };
        let mut name = moved.as_str();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let rt = ui::value_field_suffixed(
                ui,
                egui::vec2(half, ui::CONTROL_H),
                Prefix::Label("Time"),
                Some(ui::Suffix {
                    text: unit,
                    clickable: false,
                    tooltip: "",
                }),
                &mut ms,
                match t.drive.is_time() {
                    true => Scrub::whole(5.0).range(0.0..=600_000.0),
                    false => Scrub::whole(1.0).range(-100_000.0..=100_000.0),
                },
                move |d| match time_mixed {
                    true => d.custom_formatter(|_, _| ui::MIXED_WORD.into()),
                    false => d.custom_formatter(ui::number(0)),
                },
            )
            .0
            .on_hover_text(match time_mixed {
                true => "When the keys sit on the timeline: a time moves every one there",
                false => "When the key sits on the timeline",
            });
            self.hold_scrub(ui, time_held, &rt, ms);
            // Compared in the unit shown, so a place that rounds back to
            // itself moves nothing.
            let to = ms_of(ms.round()).round().max(0.0) as u32;
            // Over *Mixed*, the first key's time typed still moves the others.
            let moves =
                (ms.round() != was && to != first.ms) || time_mixed && ui::typed_commit(&rt);
            if moves && !rt.dragged() && !rt.has_focus() {
                let shifted = motion::set_key_times(
                    &self.session.doc,
                    &self.session.resolved,
                    &refs,
                    to,
                    design_ms,
                );
                if let Ok((_, moved)) = &shifted {
                    self.session.motion.selected = moved.clone();
                }
                out = Some(shifted.map(|(tx, _)| tx));
            }
            match (&numbers, values.first()) {
                (Some(nums), Some((_, p))) => {
                    let (scale, unit, digits) = unit_of(*p);
                    let mixed = nums.iter().any(|n| (n - nums[0]).abs() > 1e-9);
                    let mut shown = motion::panel::scrub_held(ui, value_held, nums[0] * scale);
                    let rv = ui::value_field_suffixed(
                        ui,
                        egui::vec2(half, ui::CONTROL_H),
                        Prefix::Label("Value"),
                        Some(ui::Suffix {
                            text: unit,
                            clickable: false,
                            tooltip: "",
                        }),
                        &mut shown,
                        Scrub::fine(if digits == 0 { 1.0 } else { 0.5 }, digits as u32),
                        move |d| match mixed {
                            true => d.custom_formatter(|_, _| ui::MIXED_WORD.into()),
                            false => d.custom_formatter(ui::number(digits)),
                        },
                    )
                    .0
                    .on_hover_text(match p.neutral() {
                        Some(_) => "The key's offset from the design",
                        None => "The key's value",
                    });
                    self.hold_scrub(ui, value_held, &rv, shown);
                    let mut nv = shown / scale;
                    if let Some(r) = p.range() {
                        nv = nv.clamp(*r.start(), *r.end());
                    }
                    // Over *Mixed*, the first key's number typed is still an edit.
                    let typed = mixed && ui::typed_commit(&rv);
                    if ((nv - nums[0]).abs() > 1e-9 || typed) && !rv.dragged() && !rv.has_focus() {
                        out = Some(self.key_value_tx(&refs, Value::Number(nv), design_ms));
                        name = "Key value";
                    }
                }
                _ if colours.is_some() => {
                    let cs = colours.as_deref().unwrap_or_default();
                    if let Some(c) = self.key_colour_field(ui, half, first, cs) {
                        out = Some(self.key_value_tx(&refs, Value::Color(c), design_ms));
                        name = "Key value";
                    }
                }
                _ => {
                    if let Some(on) = visible.as_deref() {
                        let at = match on.iter().all(|s| *s == on[0]) {
                            true => usize::from(!on[0]),
                            false => usize::MAX,
                        };
                        let pick = ui::segmented_tipped(
                            ui,
                            half,
                            ui::SEGMENT_CELL_H,
                            2,
                            at,
                            |_| true,
                            |i| match i {
                                0 => "The layer is shown from this key until the next",
                                _ => "The layer is hidden from this key until the next",
                            },
                            |p, i, r, on| ui::segment_label(p, r, ["Shown", "Hidden"][i], on),
                        );
                        if let Some(i) = pick.filter(|i| *i != at) {
                            let v = Value::Number(if i == 0 { 1.0 } else { 0.0 });
                            out = Some(self.key_value_tx(&refs, v, design_ms));
                            name = "Key value";
                        }
                    }
                }
            }
        });
        match out {
            Some(Ok(tx)) => {
                self.session.name_step(name, icon::KEYFRAME);
                self.commit_edit(tx);
            }
            Some(Err(why)) => self.session.info(why),
            None => {}
        }
    }

    /// The picked colour keys' *Value*, `w` wide: their shared colour, or *Mixed*,
    /// typed as the inspector's hex is. A typed alpha sets the keys' alpha; a
    /// colour without one keeps the first key's. Answers the colour to give
    /// every key, on a committing defocus.
    fn key_colour_field(
        &mut self,
        ui: &mut egui::Ui,
        w: f32,
        first: KeyRef,
        colours: &[Color],
    ) -> Option<Color> {
        let c0 = *colours.first()?;
        let mixed = colours.iter().any(|c| *c != c0);
        let ctx = ui.ctx().clone();
        let mut text = match ui::Draft::live(&mut self.session.motion.colour_draft, &ctx, first) {
            Some(d) => d.text.clone(),
            None if mixed => ui::MIXED_WORD.to_string(),
            None => ui::hex_of(c0),
        };
        let ink = match mixed {
            true => egui::Color32::TRANSPARENT,
            false => ui::color_to_egui(c0),
        };
        let resp = ui::colour_text_field(ui, egui::vec2(w, ui::CONTROL_H), &mut text, ink)
            .on_hover_text("The key's colour: a hex, rgb(), hsl() or a colour's name");
        let typed = ui::Draft::follow(&mut self.session.motion.colour_draft, &resp, first, &text)?;
        match crate::colour_text::parse(&typed) {
            Some(_) if !mixed && crate::colour_text::matches(&typed, c0) => None,
            Some(t) => Some(t.color(c0.components[3])),
            None => {
                if let Some(why) = crate::colour_text::refusal(&typed) {
                    self.session.info(why);
                }
                None
            }
        }
    }

    /// The edit setting every key in `refs` to `v`, or why a key may not take it.
    pub(crate) fn key_value_tx(
        &self,
        refs: &[KeyRef],
        v: Value,
        design_ms: u32,
    ) -> Result<Transaction, String> {
        let mut nodes: Vec<NodeId> = refs.iter().map(|k| k.node).collect();
        nodes.sort();
        nodes.dedup();
        let mut ops = Vec::new();
        for id in nodes {
            let Some(n) = self.session.doc.get(id) else {
                continue;
            };
            let mut tracks = n.tracks().to_vec();
            for t in tracks.iter_mut() {
                let item = t.id;
                for key in t.value.keys.iter_mut() {
                    if refs.contains(&KeyRef {
                        node: id,
                        track: item,
                        ms: key.ms,
                    }) {
                        key.value = v;
                    }
                }
            }
            let side = motion::side_of(n, refs);
            ops.extend(
                motion::settled(
                    &self.session.doc,
                    &self.session.resolved,
                    id,
                    tracks,
                    design_ms,
                    side,
                )
                .map_err(|why| format!("That key cannot take this value: {why}"))?,
            );
        }
        Ok(Transaction(ops))
    }

    /// *Curve*, *Spring* or *Steps*, and the rows of the one picked, written to
    /// every key in `refs`. `shared` is their common ease, `None` when they differ.
    fn key_ease_fields(
        &mut self,
        ui: &mut egui::Ui,
        w: f32,
        refs: &[KeyRef],
        shared: Option<Ease>,
        design_ms: u32,
    ) {
        let kind = shared.map(|e| match e {
            Ease::Curve(_) => 0,
            Ease::Spring { .. } => 1,
            Ease::Steps { .. } => 2,
        });
        let mut next: Option<Ease> = None;
        let pick = ui::segmented_tipped(
            ui,
            w,
            ui::SEGMENT_CELL_H,
            KINDS.len(),
            kind.unwrap_or(usize::MAX),
            |_| true,
            |i| match i {
                0 => "An easing curve over the time to the next key",
                1 => "A spring, which takes as long as it takes to settle",
                _ => "Jumps in even steps: one step with Jump end holds until the next key",
            },
            |p, i, r, on| ui::segment_label(p, r, KINDS[i], on),
        );
        match pick.filter(|p| Some(*p) != kind) {
            Some(0) => next = Some(Ease::default()),
            Some(1) => {
                next = Some(match crate::panels::prototype::default_spring() {
                    Timing::Spring {
                        mass,
                        stiffness,
                        damping,
                    } => Ease::Spring {
                        mass,
                        stiffness,
                        damping,
                    },
                    _ => Ease::default(),
                })
            }
            Some(_) => {
                next = Some(Ease::Steps {
                    count: 1,
                    jump: Jump::End,
                })
            }
            None => {}
        }
        match shared {
            None => {
                ui::note_line(
                    ui,
                    icon::INFO,
                    theme::text::dim(),
                    "Mixed: pick a kind to give every key the same ease",
                    None,
                );
            }
            Some(Ease::Curve(curve)) => {
                let t = Timing::Ease { curve, ms: 0 };
                if let Some(Timing::Ease { curve, .. }) =
                    self.timing_fields(ui, "key-ease", t, w, true)
                {
                    next = Some(Ease::Curve(curve));
                }
            }
            Some(Ease::Spring {
                mass,
                stiffness,
                damping,
            }) => {
                let t = Timing::Spring {
                    mass,
                    stiffness,
                    damping,
                };
                if let Some(Timing::Spring {
                    mass,
                    stiffness,
                    damping,
                }) = self.timing_fields(ui, "key-ease", t, w, true)
                {
                    next = Some(Ease::Spring {
                        mass,
                        stiffness,
                        damping,
                    });
                }
                let settle = mastik_play::motion::settle_ms(&Ease::Spring {
                    mass,
                    stiffness,
                    damping,
                })
                .unwrap_or(0.0);
                ui::note_line(
                    ui,
                    icon::INFO,
                    theme::text::dim(),
                    &format!("Settles in {} ms · locked", settle.round()),
                    None,
                );
            }
            Some(Ease::Steps { count, jump }) => {
                let half = (w - ui::CARD_COL_GAP) / 2.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
                    let mut n = f64::from(count);
                    let rn = ui::value_field(
                        ui,
                        egui::vec2(half, ui::CONTROL_H),
                        Prefix::Label("Steps"),
                        &mut n,
                        Scrub::whole(0.2).range(1.0..=100.0),
                        |d| d.custom_formatter(ui::number(0)),
                    )
                    .on_hover_text("How many even jumps the value takes");
                    let c = n.round().clamp(1.0, 100.0) as u32;
                    if c != count && !rn.dragged() && !rn.has_focus() {
                        next = Some(Ease::Steps { count: c, jump });
                    }
                    let shown = JUMPS
                        .iter()
                        .find(|(j, _)| *j == jump)
                        .map_or("Jump end", |(_, l)| *l);
                    ui::fitted_combo(ui, "key-jump", half, ui::combo_text(shown), shown, |ui| {
                        ui::menu_rows(ui);
                        for (j, l) in JUMPS {
                            if ui.selectable_label(j == jump, l).clicked() && j != jump {
                                next = Some(Ease::Steps { count, jump: j });
                            }
                        }
                    })
                    .response
                    .on_hover_text("Where each step falls in its share of the segment");
                });
                // Read only: the steps are set in the fields above.
                let id = ui.scope_id().with("key-steps-graph");
                ui::ease_graph(ui, id, Ease::Steps { count, jump }, None, w);
            }
        }
        let Some(ease) = next.filter(Ease::is_usable) else {
            return;
        };
        let mut ops = Vec::new();
        let mut nodes: Vec<NodeId> = refs.iter().map(|k| k.node).collect();
        nodes.sort();
        nodes.dedup();
        for id in nodes {
            let Some(n) = self.session.doc.get(id) else {
                continue;
            };
            let mut tracks = n.tracks().to_vec();
            for t in tracks.iter_mut() {
                let item = t.id;
                for key in t.value.keys.iter_mut() {
                    if refs.contains(&KeyRef {
                        node: id,
                        track: item,
                        ms: key.ms,
                    }) {
                        key.ease = ease;
                    }
                }
            }
            match motion::settled(
                &self.session.doc,
                &self.session.resolved,
                id,
                tracks,
                design_ms,
                motion::side_of(n, refs),
            ) {
                Ok(settled) => ops.extend(settled),
                Err(why) => return self.session.info(format!("That ease cannot be set: {why}")),
            }
        }
        self.session.name_step("Change ease", icon::KEYFRAME);
        self.commit_edit(Transaction(ops));
    }
}

/// How a property's number is shown: its factor from the stored value, its unit
/// and its decimals.
fn unit_of(p: Property) -> (f64, &'static str, usize) {
    match p {
        Property::Rotation => (1.0, "°", 2),
        p if p.is_fraction() => (100.0, "%", 0),
        p if p.is_colour() => (1.0, "", 0),
        Property::Visible => (1.0, "", 0),
        _ => (1.0, "px", 2),
    }
}
