//! Transition and timing fields: the transition kinds, sides, directions and
//! easings, the motion preview, and the spring presets the Key popover borrows.

use super::*;

pub(super) const TRANSITION_KINDS: [TransitionKind; 7] = [
    TransitionKind::Instant,
    TransitionKind::Dissolve,
    TransitionKind::SmartAnimate,
    TransitionKind::MoveIn,
    TransitionKind::MoveOut,
    TransitionKind::Push,
    TransitionKind::Slide,
];

/// A swipe's sides, as the transition's direction names them.
pub(super) const SIDES: [(Side, &str); 4] = [
    (Side::Left, "Left"),
    (Side::Right, "Right"),
    (Side::Up, "Up"),
    (Side::Down, "Down"),
];

pub(super) const DIRECTIONS: [(Direction, &str); 5] = [
    (Direction::None, "None"),
    (Direction::Left, "Left"),
    (Direction::Right, "Right"),
    (Direction::Up, "Up"),
    (Direction::Down, "Down"),
];

/// The CSS set, then the custom curve.
pub(super) const EASINGS: [(Easing, &str); 6] = [
    (Easing::Linear, "Linear"),
    (Easing::Ease, "Ease"),
    (Easing::EaseIn, "Ease in"),
    (Easing::EaseOut, "Ease out"),
    (Easing::EaseInOut, "Ease in and out"),
    (Easing::Cubic([0.22, 1.0, 0.36, 1.0]), "Custom curve"),
];

/// A timing's [`ui::ease_graph`], keyed by `salt`; answers the cubic a handle
/// drag let go of. For a key (`keys`) a curve has no duration of its own: its
/// segment lasts until the next key.
pub(super) fn motion_preview(
    ui: &mut egui::Ui,
    salt: impl std::hash::Hash + std::fmt::Debug,
    timing: Timing,
    w: f32,
    keys: bool,
) -> Option<Easing> {
    use mastik_core::motion::Ease;
    let (ease, ms) = match timing {
        Timing::Ease { curve, ms } => (Ease::Curve(curve), (!keys).then_some(f64::from(ms))),
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => (
            Ease::Spring {
                mass,
                stiffness,
                damping,
            },
            None,
        ),
    };
    ui::ease_graph(ui, preview_id(ui, salt), ease, ms, w)
}

/// The id [`motion_preview`] keys its graph by, so the rows above it can read a
/// drag it holds ([`ui::ease_graph_held`]).
pub(super) fn preview_id(ui: &egui::Ui, salt: impl std::hash::Hash + std::fmt::Debug) -> egui::Id {
    ui.scope_id().with(("motion-preview", salt))
}

/// The springs a timing offers by name, in the order the dropdown lists them.
/// *Quick* is the one a new spring takes, the drag settle's default too.
pub(super) const SPRING_PRESETS: [(&str, Timing); 4] = [
    ("Gentle", spring(1.0, 120.0, 20.0)),
    ("Quick", spring(1.0, 300.0, 30.0)),
    ("Bouncy", spring(1.0, 400.0, 12.0)),
    ("Slow", spring(1.0, 80.0, 18.0)),
];
pub(super) const DEFAULT_SPRING: usize = 1;

/// The spring a timing switched to *Spring* starts as, on a link or a key.
pub(crate) fn default_spring() -> Timing {
    SPRING_PRESETS[DEFAULT_SPRING].1
}

pub(super) const fn spring(mass: f64, stiffness: f64, damping: f64) -> Timing {
    Timing::Spring {
        mass,
        stiffness,
        damping,
    }
}

/// A timing's motion as the graph and the thumbnails evaluate it; a curve's
/// timing reads as its curve.
pub(super) fn spring_ease(t: Timing) -> mastik_core::motion::Ease {
    use mastik_core::motion::Ease;
    match t {
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => Ease::Spring {
            mass,
            stiffness,
            damping,
        },
        Timing::Ease { curve, .. } => Ease::Curve(curve),
    }
}

/// A spring's three numbers as the feel menu notes them: *1 / 300 / 30*.
pub(super) fn spring_numbers(t: Timing) -> String {
    match t {
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => format!(
            "{} / {} / {}",
            ui::number(2)(mass, 0..=2),
            ui::number(2)(stiffness, 0..=2),
            ui::number(2)(damping, 0..=2)
        ),
        Timing::Ease { .. } => String::new(),
    }
}

/// A spring's named feel, `None` for a custom one or a curve.
pub(super) fn spring_feel(t: Timing) -> Option<&'static str> {
    SPRING_PRESETS
        .iter()
        .find(|(_, p)| *p == t)
        .map(|(l, _)| *l)
}

/// Why an action of `family` takes no side, and why no timing, as the player runs
/// it under an animated kind (`smart` for smart animate); `None` where it does.
/// A state change morphs and a scroll goes to its target whatever the kind, and
/// an overlay opens at once under smart animate. The rows stay, disabled.
fn refused_rows(family: &pic::Family, smart: bool) -> (Option<&'static str>, Option<&'static str>) {
    match family {
        pic::Family::State => (Some("A state change morphs: it goes no way"), None),
        pic::Family::Scroll => (Some("A scroll goes to its target: it takes no side"), None),
        pic::Family::Overlay { .. } if smart => {
            let why = "An overlay opens at once under smart animate";
            (Some(why), Some(why))
        }
        _ => (None, None),
    }
}

impl MastikApp {
    /// A transition's rows: its kind, its direction (for the kinds that move one
    /// way), and its timing, a curve over a duration or a spring. Answers the
    /// transition changed: by a pick at once, by a number field once it lets go
    /// (held in [`ProtoState::scrub`] meanwhile).
    pub(super) fn transition_fields(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug + Copy,
        t: Transition,
        w: f32,
        picture: Option<&pic::ActionPicture>,
    ) -> Option<Transition> {
        let mut out = None;
        let mut kind_pick = None;
        // The tile plays on the graph's clock; instant has neither.
        if let Some(p) = picture.filter(|_| t.kind != TransitionKind::Instant) {
            action_tile(ui, Some(preview_id(ui, salt)), p, t, w);
        }
        let kind = transition_label(t.kind);
        let face = ui::fitted_combo(
            ui,
            ("kind", salt),
            w,
            ui::swatch_face_text(kind),
            kind,
            |ui| {
                ui::menu_rows(ui);
                for k in TRANSITION_KINDS {
                    let mark = move |p: &egui::Painter, r: egui::Rect, ink: egui::Color32| {
                        pic::paint_kind(p, r, k, ink);
                    };
                    let row = ui::MenuRow::new("", transition_label(k))
                        .mark(&mark)
                        .selected(k == t.kind);
                    if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && k != t.kind {
                        kind_pick = Some(k);
                    }
                }
            },
        )
        .response
        .on_hover_text("How the screen moves to the next");
        let worn = move |p: &egui::Painter, r: egui::Rect, ink: egui::Color32| {
            pic::paint_kind(p, r, t.kind, ink);
        };
        ui::face_mark(ui, face.rect, &worn);
        // A pick is answered, but every row below still draws from `t` this
        // frame, so the popover is never one frame short of its rows.
        if let Some(k) = kind_pick {
            // Smart animate starts with no side (its new layers fade); a move
            // always has one.
            let direction = match k {
                TransitionKind::SmartAnimate => Direction::None,
                _ if t.direction == Direction::None => Direction::Left,
                _ => t.direction,
            };
            out = Some(Transition {
                kind: k,
                direction,
                ..t
            });
        }
        if t.kind == TransitionKind::Instant {
            return out;
        }
        let smart = t.kind == TransitionKind::SmartAnimate;
        let (sideless, timeless) = picture.map_or((None, None), |p| refused_rows(&p.family, smart));
        // A dissolve goes no way, so it has no direction row.
        if t.kind.is_directional() || smart {
            // A move reads no side as left, and shows it so.
            let shown = match (t.direction, smart) {
                (Direction::None, false) => Direction::Left,
                (d, _) => d,
            };
            let cur = DIRECTIONS
                .iter()
                .position(|(d, _)| *d == shown)
                .unwrap_or(0);
            let pick = ui::segmented_tipped(
                ui,
                w,
                ui::SEGMENT_CELL_H,
                DIRECTIONS.len(),
                cur,
                |i| sideless.is_none() && (i != 0 || smart),
                |i| match (sideless, i, smart) {
                    (Some(why), ..) => why,
                    (None, 0, true) => "New layers fade in, gone ones fade out",
                    (None, 0, false) => "A move, push or slide needs a side",
                    (None, _, true) => "The side new layers enter from",
                    _ => "The side it moves toward",
                },
                |p, i, r, on| ui::segment_label(p, r, DIRECTIONS[i].1, on),
            );
            if let Some(i) = pick.filter(|i| *i != cur) {
                out = Some(Transition {
                    direction: DIRECTIONS[i].0,
                    ..t
                });
            }
        }
        let timed = ui::disable_unless_why(ui, timeless.is_none(), timeless.unwrap_or(""), |ui| {
            self.timing_fields(ui, salt, t.timing, w, false)
        });
        if let Some(timing) = timed.inner {
            out = Some(Transition { timing, ..t });
        }
        out
    }

    /// A timing's rows: *Curve* or *Spring*, then a curve over a duration or a
    /// spring's three numbers, then the motion preview. Answers as
    /// [`Self::transition_fields`] does.
    ///
    /// For a key (`keys`) the Key popover draws its own head, which adds *Steps*,
    /// and a curve has no duration: a segment lasts until the next key.
    pub(crate) fn timing_fields(
        &mut self,
        ui: &mut egui::Ui,
        salt: impl std::hash::Hash + std::fmt::Debug + Copy,
        t: Timing,
        w: f32,
        keys: bool,
    ) -> Option<Timing> {
        let h = ui::CONTROL_H;
        let mut out = None;
        let spring = matches!(t, Timing::Spring { .. });
        // The cubic a drag on the graph below holds, which the X and Y fields follow.
        let graph = preview_id(ui, salt);
        let dragged = ui::ease_graph_held(ui.ctx(), graph);
        // Held, it arms the scrub hold as a number field's scrub does
        // (`proto_hold`): egui drops the drag on `Escape` before the cancel
        // reads the key, which would otherwise close the popover.
        if dragged.is_some() && !self.gesture_cancelled {
            self.in_flight.held_scrub = Some(graph);
        } else if self.in_flight.held_scrub == Some(graph) {
            self.in_flight.held_scrub = None;
        }
        let pick = match keys {
            true => None,
            false => ui::segmented_tipped(
                ui,
                w,
                ui::SEGMENT_CELL_H,
                2,
                usize::from(spring),
                |_| true,
                |i| match i {
                    0 => "An easing curve over a duration",
                    _ => "A spring, which takes as long as it takes to settle",
                },
                |p, i, r, on| ui::segment_label(p, r, ["Curve", "Spring"][i], on),
            ),
        };
        match pick {
            Some(1) if !spring => out = Some(SPRING_PRESETS[DEFAULT_SPRING].1),
            Some(0) if spring => {
                out = Some(Timing::Ease {
                    curve: Easing::EaseOut,
                    ms: 300,
                });
            }
            _ => {}
        }
        // A number's write: the timing with that number in it.
        let mut numbers: Vec<(egui::Response, egui::Id, f64, Timing)> = Vec::new();
        match t {
            Timing::Ease { curve, ms } => {
                let mut curve_pick = None;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    let half = (w - COL) / 2.0;
                    let shown = easing_label(curve);
                    let face = ui::swatch_face_text(shown);
                    let combo_w = if keys { w } else { half };
                    let combo = ui::fitted_combo(ui, ("curve", salt), combo_w, face, shown, |ui| {
                        ui::menu_rows(ui);
                        let labels = EASINGS.iter().map(|(_, l)| *l);
                        ui.set_min_width(ui::menu_width(ui.ctx(), labels, true));
                        for (e, l) in EASINGS {
                            let on = shown == l;
                            // A custom curve's thumbnail is the one it holds.
                            let drawn = match (e, curve) {
                                (Easing::Cubic(_), Easing::Cubic(_)) => curve,
                                _ => e,
                            };
                            let thumb = |p: &egui::Painter, r: egui::Rect, ink: egui::Color32| {
                                ui::paint_ease_thumb(p, r, drawn, ink)
                            };
                            let row = ui::MenuRow::new("", l).mark(&thumb).selected(on);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && !on {
                                curve_pick = Some(e);
                            }
                        }
                    });
                    let worn = |p: &egui::Painter, r: egui::Rect, ink: egui::Color32| {
                        ui::paint_ease_thumb(p, r, curve, ink)
                    };
                    ui::face_mark(ui, combo.response.rect, &worn);
                    if keys {
                        return;
                    }
                    let rid = ui.scope_id().with(("ms", salt));
                    let mut v = self
                        .proto
                        .scrub
                        .filter(|(i, _)| *i == rid)
                        .map_or(f64::from(ms), |(_, v)| v);
                    let resp = ui::value_field_suffixed(
                        ui,
                        egui::vec2(half, h),
                        Prefix::Label("Duration"),
                        Some(ui::Suffix {
                            text: "ms",
                            clickable: false,
                            tooltip: "",
                        }),
                        &mut v,
                        Scrub::whole(5.0).range(0.0..=10_000.0),
                        |d| d.custom_formatter(ui::number(0)),
                    )
                    .0
                    .on_hover_text("How long it takes");
                    let ms2 = v.round().clamp(0.0, 10_000.0) as u32;
                    numbers.push((resp, rid, v, Timing::Ease { curve, ms: ms2 }));
                });
                if let Some(e) = curve_pick {
                    out = Some(Timing::Ease { curve: e, ms });
                }
                if let Easing::Cubic(c) = curve {
                    let c = dragged.unwrap_or(c);
                    // A handle to a row, X then Y: four to a row cut two-decimal
                    // numbers short.
                    for pair in [[(0, "X1"), (1, "Y1")], [(2, "X2"), (3, "Y2")]] {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = COL;
                            let q = (w - COL) / 2.0;
                            for (i, label) in pair {
                                let rid = ui.scope_id().with(("cubic", salt, i));
                                let mut v = self
                                    .proto
                                    .scrub
                                    .filter(|(x, _)| *x == rid)
                                    .map_or(c[i], |(_, v)| v);
                                let range = if i % 2 == 0 { 0.0..=1.0 } else { ui::CUBIC_Y };
                                let resp = ui::value_field(
                                    ui,
                                    egui::vec2(q, h),
                                    Prefix::Text(label),
                                    &mut v,
                                    Scrub::fine(0.01, 2).range(range),
                                    |d| d.custom_formatter(ui::number(2)),
                                )
                                .on_hover_text(
                                    "A handle of the cubic-bezier curve; both X stay within 0 to 1",
                                );
                                let mut c2 = c;
                                c2[i] = v;
                                numbers.push((
                                    resp,
                                    rid,
                                    v,
                                    Timing::Ease {
                                        curve: Easing::Cubic(c2),
                                        ms,
                                    },
                                ));
                            }
                        });
                    }
                }
            }
            Timing::Spring {
                mass,
                stiffness,
                damping,
            } => {
                // A named feel first; the numbers under it make a custom one.
                let shown = SPRING_PRESETS
                    .iter()
                    .find(|(_, p)| *p == t)
                    .map_or("Custom", |(l, _)| *l);
                let mut preset = None;
                let face = ui::fitted_combo(
                    ui,
                    ("spring-feel", salt),
                    w,
                    // *Custom* keeps the mark's room empty, so its word lines
                    // up with every pictured face's.
                    ui::swatch_face_text(shown),
                    shown,
                    |ui| {
                        ui::menu_rows(ui);
                        for (l, p) in SPRING_PRESETS {
                            let on = shown == l;
                            let thumb = move |pa: &egui::Painter, r: egui::Rect, ink| {
                                ui::paint_spring_thumb(pa, r, spring_ease(p), ink)
                            };
                            let numbers = spring_numbers(p);
                            let row = ui::MenuRow::new("", l)
                                .mark(&thumb)
                                .note(&numbers)
                                .selected(on);
                            if ui::menu_row(ui, row, ui::MENU_ROW_H).clicked() && !on {
                                preset = Some(p);
                            }
                        }
                    },
                )
                .response
                .on_hover_text("How the spring feels");
                // A custom spring wears no feel's picture: nothing is lit.
                if shown != "Custom" {
                    let worn = move |pa: &egui::Painter, r: egui::Rect, ink| {
                        ui::paint_spring_thumb(pa, r, spring_ease(t), ink)
                    };
                    ui::face_mark(ui, face.rect, &worn);
                }
                if let Some(p) = preset {
                    out = Some(p);
                }
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = COL;
                    let q = (w - 2.0 * COL) / 3.0;
                    let parts = [
                        ("M", mass, "Mass: how heavy what moves is"),
                        ("S", stiffness, "Stiffness: how hard the spring pulls"),
                        ("D", damping, "Damping: how fast it stops bouncing"),
                    ];
                    for (i, (label, x, tip)) in parts.into_iter().enumerate() {
                        let rid = ui.scope_id().with(("spring", salt, i));
                        let mut v = self
                            .proto
                            .scrub
                            .filter(|(y, _)| *y == rid)
                            .map_or(x, |(_, v)| v);
                        let resp = ui::value_field(
                            ui,
                            egui::vec2(q, h),
                            Prefix::Text(label),
                            &mut v,
                            Scrub::fine(if i == 0 { 0.05 } else { 1.0 }, 2).range(0.01..=10_000.0),
                            |d| d.custom_formatter(ui::number(2)),
                        )
                        .on_hover_text(tip);
                        let mut s = [mass, stiffness, damping];
                        s[i] = v.max(0.01);
                        numbers.push((
                            resp,
                            rid,
                            v,
                            Timing::Spring {
                                mass: s[0],
                                stiffness: s[1],
                                damping: s[2],
                            },
                        ));
                    }
                });
            }
        }
        // The timing a field holds while it is scrubbed or typed, so the preview
        // follows it before it commits; on the frame it commits, the one written,
        // or the preview shows the saved timing for a frame.
        let held = numbers
            .iter()
            .find(|(r, ..)| crate::ui::engaged(r))
            .map(|(.., next)| *next);
        for (resp, rid, v, next) in numbers {
            self.proto_hold(rid, v, &resp);
            let engaged = crate::ui::engaged(&resp);
            if next != t
                && !engaged
                && interacting(&resp)
                && !escaped(&resp)
                && !self.gesture_cancelled
            {
                out = Some(next);
            }
        }
        let shown = held.or(out).unwrap_or(t);
        // The timing shown, for the readout of a tile drawn above the graph.
        let graph = preview_id(ui, salt);
        ui.ctx()
            .data_mut(|d| d.insert_temp(graph.with("shown"), shown));
        // A handle dragged on a curve's graph writes a cubic, one step on release.
        let dropped = motion_preview(ui, salt, shown, w, keys);
        if let (Some(curve), Timing::Ease { ms, .. }) = (dropped, t)
            && !self.gesture_cancelled
        {
            out = Some(Timing::Ease { curve, ms });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows the player ignores are refused with a reason: a state change's
    /// and a scroll's side, and an overlay's side and timing under smart
    /// animate; a screen change takes both.
    /// flip: `refused_rows` without its overlay timing reason → fails at "an
    /// overlay's timing".
    #[test]
    fn rows_the_player_ignores_are_refused() {
        let overlay = pic::Family::Overlay {
            position: Default::default(),
            closing: false,
            swap: false,
        };
        let (side, timing) = refused_rows(&overlay, true);
        assert!(side.is_some(), "an overlay's side");
        assert!(timing.is_some(), "an overlay's timing");
        assert_eq!(refused_rows(&overlay, false), (None, None), "moved in");
        let (side, timing) = refused_rows(&pic::Family::State, true);
        assert!(
            side.is_some() && timing.is_none(),
            "a state change is timed"
        );
        let (side, timing) = refused_rows(&pic::Family::Scroll, false);
        assert!(side.is_some() && timing.is_none(), "a scroll is timed");
        assert_eq!(refused_rows(&pic::Family::Screen, true), (None, None));
    }
}
