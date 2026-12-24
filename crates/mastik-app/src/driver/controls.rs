//! What a frame shows, read off what it painted: each control a pointer can
//! reach, named by the text or the icon drawn on it.

use crate::theme::icon;
use eframe::egui;
use egui::{Pos2, Rect, Shape};

/// How far below or beside its label a field may stand.
const NEAR: f32 = 220.0;

/// A run of painted text, the part of it on screen.
#[derive(Debug, Clone)]
pub(crate) struct Ink {
    pub(crate) rect: Rect,
    pub(crate) text: String,
}

/// A control the pointer can reach.
#[derive(Debug, Clone)]
pub(crate) struct Control {
    /// The runs of text on it, an icon's glyph spelled `icon:<name>`.
    parts: Vec<String>,
    pub(crate) rect: Rect,
    pub(crate) enabled: bool,
    /// Takes a drag too: a field, a slider, a row that can be moved.
    pub(crate) drags: bool,
    /// A point on it that a click lands on.
    pub(crate) at: Pos2,
}

impl Control {
    pub(crate) fn name(&self) -> String {
        self.parts.join(" ")
    }
}

pub(crate) struct Seen {
    /// Top to bottom, then left to right.
    pub(crate) controls: Vec<Control>,
    pub(crate) inks: Vec<Ink>,
}

fn walk(shape: &Shape, clip: Rect, out: &mut Vec<Ink>) {
    match shape {
        Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
        // A solid ground hides the text painted before it: a popup's, a modal's.
        Shape::Rect(r) if r.fill.is_opaque() => {
            let ground = r.rect.intersect(clip);
            out.retain(|i| !ground.contains_rect(i.rect));
        }
        Shape::Text(t) => {
            let rect = t.visual_bounding_rect().intersect(clip);
            let text = t.galley.text().trim();
            if rect.is_positive() && !text.is_empty() {
                out.push(Ink {
                    rect,
                    text: spelled(text),
                });
            }
        }
        _ => {}
    }
}

/// `text` with each icon's glyph as `icon:<name>`.
fn spelled(text: &str) -> String {
    let private = |c: char| ('\u{e000}'..='\u{f8ff}').contains(&c);
    let mut words: Vec<String> = vec![String::new()];
    for c in text.chars() {
        if private(c) {
            let name = icon::ALL
                .iter()
                .find(|(_, glyph)| glyph.chars().eq([c]))
                .map_or("unknown", |(name, _)| name);
            words.push(format!("icon:{name}"));
            words.push(String::new());
        } else {
            words.last_mut().expect("never empty").push(c);
        }
    }
    let words: Vec<&str> = words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .collect();
    words.join(" ")
}

impl Seen {
    pub(crate) fn read(ctx: &egui::Context, out: &egui::FullOutput) -> Self {
        let mut inks = Vec::new();
        for s in &out.shapes {
            walk(&s.shape, s.clip_rect, &mut inks);
        }
        // Context accessors never nest: read the widgets, then ask about each.
        let widgets: Vec<egui::WidgetRect> = ctx.viewport(|v| {
            let layers = v.this_pass.widgets.layers();
            layers.flat_map(|(_, ws)| ws.iter().copied()).collect()
        });
        let mut controls: Vec<Control> = Vec::new();
        for w in &widgets {
            if !(w.sense.senses_click() || w.sense.is_focusable()) {
                continue;
            }
            let rect = match ctx.layer_transform_to_global(w.layer_id) {
                Some(t) => t * w.interact_rect,
                None => w.interact_rect,
            };
            let at = rect.center();
            // Off its scroll area's view, or under a popup or a modal's backdrop.
            let reached = rect.is_positive() && ctx.layer_id_at(at) == Some(w.layer_id);
            if !reached || controls.iter().any(|c| c.rect == rect) {
                continue;
            }
            controls.push(Control {
                parts: Vec::new(),
                rect,
                enabled: w.enabled,
                drags: w.sense.senses_drag(),
                at,
            });
        }
        // Each run names the smallest control it is on: a row, not the panel.
        for ink in &inks {
            let at = ink.rect.center();
            let holder = controls
                .iter_mut()
                .filter(|c| c.rect.expand(0.5).contains(at))
                .min_by(|a, b| a.rect.area().total_cmp(&b.rect.area()));
            if let Some(c) = holder {
                c.parts.push(ink.text.clone());
            }
        }
        // By size too: egui keeps layers in no order, so a tie would fall either way.
        let place = |r: Rect| [r.min.y, r.min.x, r.width(), r.height()].map(|v| v.round() as i32);
        controls.sort_by_key(|c| place(c.rect));
        Self { controls, inks }
    }

    /// The controls that read `name` whole, else those with a run of text that does.
    pub(crate) fn named(&self, name: &str) -> Vec<Control> {
        let with = |test: &dyn Fn(&Control) -> bool| -> Vec<Control> {
            self.controls.iter().filter(|c| test(c)).cloned().collect()
        };
        let whole = with(&|c| c.name() == name);
        match whole.is_empty() {
            true => with(&|c| c.parts.iter().any(|p| p == name)),
            false => whole,
        }
    }

    /// The field the label `name` stands beside or over: the nearest control that
    /// takes a drag, on its line to the right or under it.
    pub(crate) fn field(&self, name: &str) -> Option<Control> {
        let mut best: Option<(f32, &Control)> = None;
        for label in self.inks.iter().filter(|i| i.text == name) {
            let at = label.rect.center();
            // Not what the label is on: itself when it scrubs its field's number,
            // or the canvas behind the panels.
            let fields = self.controls.iter();
            for c in fields.filter(|c| c.drags && !c.rect.contains(at)) {
                let beside = c.rect.y_range().contains(at.y) && c.rect.max.x > at.x;
                let under = c.rect.min.y >= at.y && c.rect.x_range().contains(at.x);
                let gap = c.rect.distance_to_pos(at);
                if (beside || under) && gap < NEAR && best.is_none_or(|(b, _)| gap < b) {
                    best = Some((gap, c));
                }
            }
        }
        best.map(|(_, c)| c.clone())
    }

    pub(crate) fn describe(&self) -> String {
        let line = |c: &Control| {
            let (r, name) = (c.rect, c.name());
            format!(
                "{:>5.0},{:<5.0} {:>4.0}x{:<4.0} {}{}{}",
                r.min.x,
                r.min.y,
                r.width(),
                r.height(),
                if name.is_empty() { "-" } else { &name },
                if c.enabled { "" } else { "  (disabled)" },
                if c.drags { "  (drags)" } else { "" },
            )
        };
        let lines: Vec<String> = self.controls.iter().map(line).collect();
        lines.join("\n")
    }
}
