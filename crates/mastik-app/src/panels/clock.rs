//! The instance's *Motion* card: in Motion mode, the timelines of the main it
//! shows — each variant's, with how it is reached — and the clock it plays
//! them on (`docs/design/motion.md`). Each clock setting is one CSS
//! `animation-*` property; one the instance leaves unset plays as the timeline
//! says.

use crate::app::MastikApp;
use crate::motion::panel::seconds;
use crate::theme::{self, icon};
use crate::ui::{self, Prefix, Scrub};
use mastik_core::motion::{Direction, Drive, Ends, InstanceClock, Repeat, Start, Timeline};
use mastik_core::prototype::Action;
use mastik_core::variant::Interaction;
use mastik_core::{NodeId, Operation, Transaction, keying};

/// The repeats the card offers, in its order.
const REPEATS: [(Repeat, &str); 6] = [
    (Repeat::Once, "Once"),
    (Repeat::Times(2), "2 times"),
    (Repeat::Times(3), "3 times"),
    (Repeat::Times(5), "5 times"),
    (Repeat::Forever, "Forever"),
    (Repeat::Hold, "Hold"),
];

const DIRECTIONS: [(Direction, &str); 4] = [
    (Direction::Normal, "Forward"),
    (Direction::Reverse, "Reverse"),
    (Direction::Alternate, "Back and forth"),
    (Direction::AlternateReverse, "Back and forth, reversed"),
];

const STARTS: [(Start, &str); 2] = [
    (Start::AfterTransition, "After the transition"),
    (Start::WithTransition, "With the transition"),
];

/// *Before and after*, in [`Ends`]'s order on the segmented row.
const ENDS: [Ends; 4] = [Ends::Design, Ends::First, Ends::Last, Ends::Both];
const ENDS_WORDS: [&str; 4] = ["Design", "First key", "Last key", "Both"];

/// One timeline the instance may play: a variant main, or the plain main.
pub(crate) struct Played {
    pub main: NodeId,
    /// The main's name as drawn, masked in private mode (`private::layer`).
    pub name: String,
    /// How a variant is reached: *shown*, *hover*, *focus*, *press*, *change
    /// state*, or *not reached*.
    pub how: &'static str,
    /// Its length, `None` when nothing under it is keyed.
    pub length_ms: Option<u32>,
}

impl MastikApp {
    /// The *Motion* card over an instance root in Motion mode.
    pub(crate) fn clock_card(&mut self, ui: &mut egui::Ui, instance: NodeId) {
        let doc = &self.session.doc;
        let Some(shown) = mastik_core::component::main_of(doc, instance) else {
            return;
        };
        let clock = doc.get(instance).map(|n| *n.clock()).unwrap_or_default();
        let timeline = keying::timeline_of(doc, shown);
        let played = played_by(doc, shown);
        let action = ui::HeadAction {
            enabled: !clock.is_empty(),
            ..ui::HeadAction::new(
                icon::ARROW_COUNTER_CLOCKWISE,
                "Play as the timeline does: every setting back to its own",
            )
        };
        let mut next: Option<(InstanceClock, &'static str)> = None;
        let reset = self.panel(ui, super::Card::Motion, Some(action), |app, ui| {
            let w = ui.available_width();
            let doc = &app.session.doc;
            let set = mastik_core::variant::set_of(doc, shown).filter(|s| doc.get(*s).is_some());
            let set_name = crate::private::layer(doc, set.unwrap_or(shown)).into_owned();
            let head = match played.len() {
                1 => set_name,
                n => format!("{set_name} · {n} variants"),
            };
            ui.label(
                egui::RichText::new(head)
                    .size(ui::SMALL_PT)
                    .color(theme::text::muted()),
            );
            ui.label(ui::eyebrow("Timelines"));
            for p in &played {
                if app.timeline_row(ui, w, p, p.main == shown) {
                    app.select_main(p.main);
                }
            }
            // A timeline driven by the scroll has no clock: the fields stay,
            // dimmed, under the reason.
            let main_name = crate::private::layer(&app.session.doc, shown).into_owned();
            let no_clock = match timeline.drive {
                Drive::Time => None,
                Drive::Scroll { .. } => Some(format!(
                    "{main_name} plays with the scroll: each use runs it as its scroller moves, \
                     so there is no clock to set"
                )),
                Drive::View(_) => Some(format!(
                    "{main_name} plays in view: each use runs it as it scrolls past, so there is \
                     no clock to set"
                )),
            };
            if let Some(why) = &no_clock {
                ui::note_line(ui, icon::INFO, theme::text::muted(), why, None);
            }
            let fields = ui::disable_unless(ui, no_clock.is_none(), |ui| {
                app.clock_fields(ui, w, clock, &timeline)
            });
            next = fields.inner.filter(|_| no_clock.is_none());
        });
        if reset && !clock.is_empty() {
            next = Some((InstanceClock::default(), "Reset motion"));
        }
        if let Some((clock, step)) = next {
            self.session.name_step(step, icon::KEYFRAME);
            self.commit_edit(Transaction(vec![Operation::SetClock {
                id: instance,
                clock,
            }]));
        }
    }

    /// One row of the card's *Timelines*: the variant's name, then how it is
    /// reached and its length. Lit while the instance shows it. Answers a click.
    fn timeline_row(&self, ui: &mut egui::Ui, w: f32, p: &Played, lit: bool) -> bool {
        let length = p
            .length_ms
            .map_or_else(|| "none".to_owned(), |ms| seconds(f64::from(ms)));
        let note = format!("{} · {length}", p.how);
        let row = ui::MenuRow::new("", &p.name).note(&note).selected(lit);
        ui.allocate_ui(egui::vec2(w, ui::MENU_ROW_H), |ui| {
            ui::menu_row(ui, row, ui::MENU_ROW_H)
        })
        .inner
        .on_hover_text("Open this timeline in the panel")
        .clicked()
    }

    /// The clock's settings, each showing what plays — the instance's own or
    /// the timeline's — and answering the clock an edit asks for.
    fn clock_fields(
        &mut self,
        ui: &mut egui::Ui,
        w: f32,
        clock: InstanceClock,
        timeline: &Timeline,
    ) -> Option<(InstanceClock, &'static str)> {
        let plays = clock.over(timeline);
        let half = (w - ui::CARD_COL_GAP) / 2.0;
        let mut next = None;
        let start = clock.start_over(timeline);
        let word = |list: &[(Start, &'static str)], s| {
            list.iter().find(|(x, _)| *x == s).map_or("", |(_, l)| *l)
        };
        ui::labelled(ui, "Start", |ui| {
            let shown = word(&STARTS, start);
            ui::fitted_combo(ui, "clock-start", w, ui::combo_text(shown), shown, |ui| {
                ui::menu_rows(ui);
                for (s, l) in STARTS {
                    if ui.selectable_label(s == start, l).clicked() && s != start {
                        next = Some((
                            InstanceClock {
                                start: Some(s),
                                ..clock
                            },
                            "Change start",
                        ));
                    }
                }
            })
            .response
            .on_hover_text("When the timeline starts against the move that shows this variant");
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            let repeat = REPEATS
                .iter()
                .find(|(r, _)| *r == plays.repeat)
                .map(|(_, l)| (*l).to_owned())
                .unwrap_or_else(|| match plays.repeat {
                    Repeat::Times(n) => format!("{n} times"),
                    _ => String::new(),
                });
            ui::fitted_combo(
                ui,
                "clock-repeat",
                half,
                ui::combo_text(&repeat),
                &repeat,
                |ui| {
                    ui::menu_rows(ui);
                    for (r, l) in REPEATS {
                        if ui.selectable_label(r == plays.repeat, l).clicked() && r != plays.repeat
                        {
                            next = Some((
                                InstanceClock {
                                    repeat: Some(r),
                                    ..clock
                                },
                                "Change repeat",
                            ));
                        }
                    }
                },
            )
            .response
            .on_hover_text("How many times it plays; Hold shows the one frame its delay picks");
            let direction = DIRECTIONS
                .iter()
                .find(|(d, _)| *d == plays.direction)
                .map_or("", |(_, l)| *l);
            ui::fitted_combo(
                ui,
                "clock-direction",
                half,
                ui::combo_text(direction),
                direction,
                |ui| {
                    ui::menu_rows(ui);
                    for (d, l) in DIRECTIONS {
                        if ui.selectable_label(d == plays.direction, l).clicked()
                            && d != plays.direction
                        {
                            next = Some((
                                InstanceClock {
                                    direction: Some(d),
                                    ..clock
                                },
                                "Change direction",
                            ));
                        }
                    }
                },
            )
            .response
            .on_hover_text("Which way each pass runs");
        });
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = ui::CARD_COL_GAP;
            // Both land on release, so a scrub holds its number until then.
            let (delay_held, speed_held) = (
                egui::Id::unique("instance-clock-delay"),
                egui::Id::unique("instance-clock-speed"),
            );
            let mut delay =
                crate::motion::panel::scrub_held(ui, delay_held, f64::from(plays.delay_ms));
            let rd = ui::value_field_suffixed(
                ui,
                egui::vec2(half, ui::CONTROL_H),
                Prefix::Label("Delay"),
                Some(ui::Suffix {
                    text: "ms",
                    clickable: false,
                    tooltip: "",
                }),
                &mut delay,
                Scrub::whole(5.0).range(-600_000.0..=600_000.0),
                |d| d.custom_formatter(ui::number(0)),
            )
            .0
            .on_hover_text("How long it waits before it starts; below zero it starts part-way in");
            self.hold_scrub(ui, delay_held, &rd, delay);
            let d = delay.round() as i32;
            if d != plays.delay_ms && !rd.dragged() && !rd.has_focus() {
                next = Some((
                    InstanceClock {
                        delay_ms: Some(d),
                        ..clock
                    },
                    "Change delay",
                ));
            }
            let mut speed = crate::motion::panel::scrub_held(ui, speed_held, plays.speed);
            let rs = ui::value_field_suffixed(
                ui,
                egui::vec2(half, ui::CONTROL_H),
                Prefix::Label("Speed"),
                Some(ui::Suffix {
                    text: "×",
                    clickable: false,
                    tooltip: "",
                }),
                &mut speed,
                Scrub::fine(0.05, 2).range(
                    *mastik_core::motion::SPEED_RANGE.start()
                        ..=*mastik_core::motion::SPEED_RANGE.end(),
                ),
                |d| d.custom_formatter(ui::number(2)),
            )
            .0
            .on_hover_text("How fast it plays: 2× takes half the time");
            self.hold_scrub(ui, speed_held, &rs, speed);
            if (speed - plays.speed).abs() > 1e-9 && !rs.dragged() && !rs.has_focus() {
                next = Some((
                    InstanceClock {
                        speed: Some(speed.clamp(
                            *mastik_core::motion::SPEED_RANGE.start(),
                            *mastik_core::motion::SPEED_RANGE.end(),
                        )),
                        ..clock
                    },
                    "Change speed",
                ));
            }
        });
        ui::labelled(ui, "Before and after", |ui| {
            let at = ENDS.iter().position(|e| *e == plays.ends).unwrap_or(3);
            let pick = ui::segmented_words(
                ui,
                w,
                ui::SEGMENT_CELL_H,
                &ENDS_WORDS,
                at,
                |_| true,
                |i| match i {
                    0 => "The stored design before it starts and after it ends",
                    1 => "The first key while it waits, the design after",
                    2 => "The design while it waits, the last key after",
                    _ => "The first key while it waits and the last key after",
                },
            );
            if let Some(i) = pick.filter(|i| *i != at) {
                next = Some((
                    InstanceClock {
                        ends: Some(ENDS[i]),
                        ..clock
                    },
                    "Change before and after",
                ));
            }
        });
        next
    }
}

/// The timelines an instance showing `shown` may play: each variant of its
/// set, the default first, or the plain main alone.
pub(crate) fn played_by(doc: &mastik_core::Document, shown: NodeId) -> Vec<Played> {
    let set = mastik_core::variant::set_of(doc, shown);
    let mains: Vec<NodeId> = match set.and_then(|s| doc.get(s)) {
        Some(s) => s
            .children()
            .iter()
            .copied()
            .filter(|c| doc.get(*c).is_some_and(|n| n.component()))
            .collect(),
        None => vec![shown],
    };
    let default = set.and_then(|s| mastik_core::kit::default_variant(doc, s));
    let mut out: Vec<Played> = mains
        .into_iter()
        .filter_map(|main| {
            let n = doc.get(main)?;
            let keyed = crate::motion::members(doc, main)
                .iter()
                .any(|(id, _)| doc.get(*id).is_some_and(|x| !x.tracks().is_empty()));
            Some(Played {
                main,
                name: crate::private::layer(doc, n.id()).into_owned(),
                how: reached_by(doc, main, set.is_none() || default == Some(main)),
                length_ms: keyed.then(|| keying::timeline_of(doc, main).length_ms),
            })
        })
        .collect();
    out.sort_by_key(|p| p.how != "shown");
    out
}

/// How a variant is reached: shown by default, an interaction state its
/// values tie to, or a *Change state* that names it.
fn reached_by(doc: &mastik_core::Document, main: NodeId, default: bool) -> &'static str {
    if default {
        return "shown";
    }
    let state = mastik_core::variant::set_of(doc, main)
        .and_then(|s| doc.get(s))
        .and_then(|s| s.set())
        .and_then(|set| {
            let values = doc.get(main)?.variant();
            set.props
                .iter()
                .zip(values)
                .find_map(|(p, v)| p.states.get(v).copied())
        });
    match state {
        Some(Interaction::Hover) => "hover",
        Some(Interaction::FocusVisible) => "focus",
        Some(Interaction::Active) => "press",
        Some(Interaction::Disabled) => "disabled",
        None => {
            let named = doc.node_ids().into_iter().any(|id| {
                doc.get(id).is_some_and(|n| {
                    n.reactions().iter().any(|r| {
                        r.actions.iter().any(
                            |a| matches!(&a.value, Action::ChangeState { to, .. } if *to == main),
                        )
                    })
                })
            });
            match named {
                true => "change state",
                false => "not reached",
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::kurbo::Size;
    use mastik_core::prototype::{Reaction, Transition, Trigger};
    use mastik_core::variant::{VariantProp, VariantSet};
    use mastik_core::{Document, IdSource, Keyed, NodeKind};

    /// Each variant of a set says how it is reached, the default first: shown,
    /// a hover its value ties to, a *Change state* naming it, or not at all;
    /// none is keyed, so none has a length.
    /// flip: `played_by` without its sort → fails at "the default first";
    /// `reached_by` matching `ChangeState` by `instance` → fails at "change state".
    #[test]
    fn each_variant_says_how_it_is_reached_the_default_first() {
        let mut ids = IdSource::new(0xC10);
        let mut doc = Document::new(ids.mint());
        let page = doc.first_page();
        let [set, rest, hover, named, lost] = [(); 5].map(|_| ids.mint());
        let frame = |id, parent, index, y: f64, name: &str| Operation::CreateNode {
            id,
            parent,
            index,
            kind: NodeKind::Artboard {
                size: Size::new(80.0, 30.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(mastik_core::kurbo::Affine::translate((0.0, y))),
            name: Some(name.into()),
        };
        let values = ["Default", "Hovered", "Named", "Lost"];
        let mut prop = VariantProp::new("State", values.map(String::from).to_vec());
        prop.states.insert("Hovered".into(), Interaction::Hover);
        // The default, the top one, listed last, so only the sort puts it first.
        let mut ops = vec![frame(set, page, 0, 0.0, "Button")];
        for (i, v) in [lost, named, hover, rest].into_iter().enumerate() {
            ops.push(frame(v, set, i, 120.0 - 40.0 * i as f64, values[3 - i]));
            ops.push(Operation::SetComponent {
                id: v,
                component: true,
            });
        }
        ops.push(Operation::SetVariantSet {
            id: set,
            set: Some(VariantSet { props: vec![prop] }),
        });
        for (v, value) in [
            (rest, "Default"),
            (hover, "Hovered"),
            (named, "Named"),
            (lost, "Lost"),
        ] {
            ops.push(Operation::SetVariant {
                id: v,
                values: vec![value.into()],
            });
        }
        ops.push(Operation::SetReactions {
            id: rest,
            reactions: vec![Keyed::new(
                ids.mint_item(),
                Reaction {
                    trigger: Trigger::Click,
                    actions: vec![Keyed::new(
                        ids.mint_item(),
                        Action::ChangeState {
                            instance: rest,
                            to: named,
                            transition: Transition::default(),
                        },
                    )],
                },
            )],
        });
        doc.apply(&Transaction(ops)).expect("a set of four");
        assert_eq!(
            mastik_core::kit::default_variant(&doc, set),
            Some(rest),
            "the fixture's default"
        );
        let played = played_by(&doc, hover);
        let how: Vec<(NodeId, &str)> = played.iter().map(|p| (p.main, p.how)).collect();
        assert_eq!(how[0], (rest, "shown"), "the default first");
        for want in [
            (hover, "hover"),
            (named, "change state"),
            (lost, "not reached"),
        ] {
            assert!(how.contains(&want), "{want:?} in {how:?}");
        }
        assert!(played.iter().all(|p| p.length_ms.is_none()), "none keyed");
    }
}
