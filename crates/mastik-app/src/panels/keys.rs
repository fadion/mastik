//! The Key card: in Motion mode, the keys picked in the timeline — their time,
//! their value and the ease to the next key (`docs/design/motion.md`).
//!
//! The ease is the Prototype card's timing rows (`timing_fields`), with *Steps*
//! added, which keys alone offer. Several keys picked show what they share and
//! *Mixed* for the rest; an edit gives every one of them the value set.

use crate::app::MastikApp;
use crate::motion::{self, KeyRef, panel::seconds};
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use mastik_core::motion::{Ease, Jump, Property, Track, Value};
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
    /// The Key card, over the layer's own cards while keys are picked.
    pub(crate) fn key_card(&mut self, ui: &mut egui::Ui) {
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
        let Some(cx) = motion::Ctx::of(doc, &self.session.motion) else {
            return;
        };
        self.panel(ui, "Key", None, |app, ui| {
            let w = ui.available_width();
            let (first, track) = &keys[0];
            let doc = &app.session.doc;
            let layer = doc
                .get(first.node)
                .map(|n| n.name().to_string())
                .unwrap_or_default();
            let next = track.keys.iter().find(|k| k.ms > first.ms).map(|k| k.ms);
            let head = match (keys.len(), next) {
                (1, Some(n)) => format!(
                    "{layer} {} · {} → {}",
                    motion::property_name(doc, first.node, track.property),
                    seconds(f64::from(first.ms)),
                    seconds(f64::from(n))
                ),
                (1, None) => format!(
                    "{layer} {} · {}",
                    motion::property_name(doc, first.node, track.property),
                    seconds(f64::from(first.ms))
                ),
                (n, _) => format!("{n} keys"),
            };
            ui.label(
                egui::RichText::new(head)
                    .size(ui::SMALL_PT)
                    .color(theme::text::muted()),
            );
            app.key_time_value(ui, w, &keys, cx.design_ms);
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
                    theme::text::muted(),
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
                app.key_ease_fields(ui, w, &refs, shared, cx.design_ms);
            });
        });
    }

    /// The picked keys' *Time* and *Value*: what they share, *Mixed* where they
    /// differ, as the inspector shows several layers. An edit gives every key the
    /// value set. *Value* is offered only while every key's number has one unit;
    /// one colour key shows its hex read-only.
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
        let numbers: Option<Vec<f64>> = values
            .iter()
            .map(|(v, p)| match v {
                // Opacity shares scale's unit but not its range.
                Value::Number(n)
                    if unit_of(*p) == unit_of(values[0].1)
                        && (*p == Property::Opacity) == (values[0].1 == Property::Opacity) =>
                {
                    Some(*n)
                }
                _ => None,
            })
            .collect();
        let mut ms = f64::from(first.ms);
        let mut out: Option<Transaction> = None;
        let mut name = if refs.len() == 1 {
            "Move key"
        } else {
            "Move keys"
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let rt = ui::value_field_suffixed(
                ui,
                egui::vec2(half, ui::CONTROL_H),
                Prefix::Label("Time"),
                Some(ui::Suffix {
                    text: "ms",
                    clickable: false,
                    tooltip: "",
                }),
                &mut ms,
                Scrub::whole(5.0).range(0.0..=600_000.0),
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
            let to = ms.round().max(0.0) as u32;
            if to != first.ms && !rt.dragged() && !rt.has_focus() {
                let (tx, moved) = motion::set_key_times(
                    &self.session.doc,
                    &self.session.resolved,
                    &refs,
                    to,
                    design_ms,
                );
                out = Some(tx);
                self.session.motion.selected = moved;
            }
            match (&numbers, values.first()) {
                (Some(nums), Some((_, p))) => {
                    let (scale, unit, digits) = unit_of(*p);
                    let mixed = nums.iter().any(|n| (n - nums[0]).abs() > 1e-9);
                    let mut shown = nums[0] * scale;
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
                    let mut nv = shown / scale;
                    if *p == Property::Opacity {
                        nv = nv.clamp(0.0, 1.0);
                    }
                    if (nv - nums[0]).abs() > 1e-9 && !rv.dragged() && !rv.has_focus() {
                        out = Some(self.key_value_tx(&refs, Value::Number(nv), design_ms));
                        name = "Key value";
                    }
                }
                (None, Some((Value::Color(c), _))) if refs.len() == 1 => {
                    ui.label(
                        egui::RichText::new(ui::hex_of(*c))
                            .size(ui::CONTROL_PT)
                            .monospace()
                            .color(theme::text::strong()),
                    )
                    .on_hover_text(
                        "A colour key takes the fill's colour: edit the fill at this time",
                    );
                }
                _ => {}
            }
        });
        if let Some(tx) = out {
            self.session.name_step(name, icon::KEYFRAME);
            self.commit_edit(tx);
        }
    }

    /// The edit setting every key in `refs` to `v`.
    fn key_value_tx(&self, refs: &[KeyRef], v: Value, design_ms: u32) -> Transaction {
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
            ops.extend(motion::settle_node(
                &self.session.doc,
                &self.session.resolved,
                id,
                tracks,
                design_ms,
                motion::side_of(n, refs),
            ));
        }
        Transaction(ops)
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
                    theme::text::muted(),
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
                    icon::LOCK_SIMPLE,
                    theme::text::muted(),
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
                let id = ui.id().with("key-steps-graph");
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
            ops.extend(motion::settle_node(
                &self.session.doc,
                &self.session.resolved,
                id,
                tracks,
                design_ms,
                motion::side_of(n, refs),
            ));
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
        Property::ScaleX | Property::ScaleY | Property::Opacity => (100.0, "%", 0),
        Property::Fill(_) | Property::StrokeColor(_) | Property::ShadowColor(_) => (1.0, "", 0),
        Property::Visible => (1.0, "", 0),
        _ => (1.0, "px", 2),
    }
}
