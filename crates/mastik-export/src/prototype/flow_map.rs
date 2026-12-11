//! The flow map: a PDF of each flow's frames with their connectors, and every
//! interaction written out in words, for review and sign-off.
//!
//! Each flow on each page, in order, takes a map page and then as many pages of
//! words as its interactions need. The map is the flow's frames on its page as
//! they sit on the canvas, drawn by the PDF export's own path ([`crate::pdf`]),
//! with an arrow from each layer that moves the screen to the frame it shows
//! and a numbered badge for each reaction at its layer's corner, stepped right
//! past any badge it would cover; the words pages list the same numbers. A frame the flow reaches on another page is named, not drawn.

use std::fmt::Write as _;

use krilla_svg::SurfaceExt;
use mastik_core::kurbo::{Point, Rect};
use mastik_core::peniko::{Blob, FontData};
use mastik_core::prototype::{
    Action, Direction, Easing, FlowRef, OverlayPosition, OverlaySettings, Reaction, Timing,
    Transition, TransitionKind, Trigger, VarChange,
};
use mastik_core::{Document, ExportText, Keyed, NodeId, NodeKind, Resolved, build::subtree_nodes};

use crate::svg::escape_xml as escape;

/// A words page's size, in points: A4.
const PAGE: (f64, f64) = (595.0, 842.0);
/// A words page's margin, in points.
const MARGIN: f64 = 48.0;
/// The words' size and line height, in points.
const TEXT_PT: f64 = 10.0;
const LINE_PT: f64 = 14.0;
/// How many columns a words line holds before it wraps: Inter at [`TEXT_PT`]
/// averages under 5.5 points a character across the page's width, and a wide
/// character takes two ([`columns`]).
const WRAP: usize = 88;
/// The connectors' and badges' colour.
const INK: &str = "#1f6fff";

/// One reaction written out: its number on the map, the frame and layer that
/// hold it, and its words.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub number: usize,
    pub frame: NodeId,
    pub layer: NodeId,
    pub text: String,
}

/// One flow as the map draws it: its frames in the order the flow reaches them,
/// starting frame first, and its reactions written out.
#[derive(Debug, Clone, PartialEq)]
pub struct FlowPlan {
    pub page: NodeId,
    pub name: String,
    pub frames: Vec<NodeId>,
    pub written: Vec<Written>,
}

/// Every flow of `doc`, page by page, each with the frames it reaches and its
/// reactions written out.
pub fn plans(doc: &Document) -> Vec<FlowPlan> {
    plans_of(doc, &[])
}

/// [`plans`] for the flows `only` names, in the document's order; every flow
/// when it names none.
pub fn plans_of(doc: &Document, only: &[FlowRef]) -> Vec<FlowPlan> {
    let mut out = Vec::new();
    for page in doc.pages() {
        for flow in &page.flows {
            let r = FlowRef {
                page: page.id,
                flow: flow.id,
            };
            if !only.is_empty() && !only.contains(&r) {
                continue;
            }
            let frames = reached(doc, flow.value.start);
            let mut written = Vec::new();
            for &frame in &frames {
                for layer in subtree_nodes(doc, &[frame]) {
                    let Some(n) = doc.get(layer) else { continue };
                    for r in n.reactions() {
                        written.push(Written {
                            number: written.len() + 1,
                            frame,
                            layer,
                            text: describe(doc, layer, &r.value),
                        });
                    }
                }
            }
            out.push(FlowPlan {
                page: page.id,
                name: flow.value.name.clone(),
                frames,
                written,
            });
        }
    }
    out
}

/// The flow map of `doc` as one PDF, with what it could not draw exactly, or
/// `None` when it has no flow or the converter refuses a page.
pub fn flow_map(doc: &Document, res: &Resolved) -> Option<crate::pdf::Export> {
    flow_map_of(doc, res, &[])
}

/// [`flow_map`] of the flows `only` names; every flow when it names none.
pub fn flow_map_of(doc: &Document, res: &Resolved, only: &[FlowRef]) -> Option<crate::pdf::Export> {
    let plans = plans_of(doc, only);
    if plans.is_empty() {
        return None;
    }
    let inter: Vec<FontData> = mastik_core::text::bundled_inter()
        .iter()
        .map(|b| FontData::new(Blob::from(b.to_vec()), 0))
        .collect();
    let mut faces = Faces::new(inter[0].clone(), res);
    let mut approximated: Vec<String> = Vec::new();
    let mut document = krilla::Document::new();
    let mut outline = krilla::outline::Outline::new();
    let mut index = 0;
    for plan in &plans {
        let here = on_its_page(doc, plan);
        let mut svgs = Vec::new();
        // A flow with nothing on its page, its start gone or every frame on
        // another, has only its words: flows may dangle, and play skips them.
        if let Some(extent) = crate::extent(res, &here) {
            let map = map_svg(doc, res, plan, &here, extent, &mut faces)?;
            svgs.push((map, plan.frames.clone()));
        }
        for words in words_pages(doc, plan, &mut faces) {
            svgs.push((words, Vec::new()));
        }
        for (i, (svg, frames)) in svgs.iter().enumerate() {
            let shown = crate::pdf::shown_nodes(doc, frames);
            let mut fonts = crate::pdf::fonts_used(res, &shown);
            fonts.extend(inter.iter().cloned());
            fonts.extend(faces.used());
            let missed = std::sync::Mutex::new(Vec::new());
            let tree = crate::pdf::page_tree(svg, fonts, &missed)?;
            for (family, drawn_in) in missed.into_inner().unwrap_or_default() {
                let note = format!("{family}, which is not available, drawn in {drawn_in}");
                if !approximated.contains(&note) {
                    approximated.push(note);
                }
            }
            let size = krilla::geom::Size::from_wh(tree.size().width(), tree.size().height())?;
            let mut page = document.start_page_with(krilla::page::PageSettings::new(size));
            let mut surface = page.surface();
            surface.draw_svg(
                &tree,
                size,
                krilla_svg::SvgSettings {
                    embed_text: true,
                    filter_scale: crate::pdf::FILTER_SCALE,
                },
            );
            surface.finish();
            page.finish();
            if i == 0 {
                outline.push_child(krilla::outline::OutlineNode::new(
                    plan.name.clone(),
                    krilla::destination::XyzDestination::new(
                        index,
                        krilla::geom::Point::from_xy(0.0, 0.0),
                    ),
                ));
            }
            index += 1;
        }
    }
    document.set_outline(outline);
    if let Some(note) = faces.missing_note() {
        approximated.push(note);
    }
    let pdf = document.finish().ok()?;
    Some(crate::pdf::Export { pdf, approximated })
}

/// The faces the map's own words are set in: Inter, and for a character it
/// lacks the first face that has it of those the document's text drew in and
/// this thread's engine holds, the script fallbacks the app loaded among them.
/// usvg's own glyph fallback stays within a run's family, so a run Inter lacks
/// names the face that has it, as the PDF export's runs do.
struct Faces {
    inter: FontData,
    others: Vec<FontData>,
    /// Each character's face among `others`, `None` for Inter or for none.
    picked: std::collections::HashMap<char, Option<usize>>,
    used: std::collections::BTreeSet<usize>,
    /// The characters no face has, in the order met.
    missing: Vec<char>,
}

impl Faces {
    fn new(inter: FontData, res: &Resolved) -> Self {
        let mut seen = std::collections::HashSet::new();
        let others = res
            .text_fonts()
            .into_iter()
            .chain(mastik_core::text::registered_font_data())
            .filter(|f| !mastik_core::text::is_bundled(f) && seen.insert((f.data.id(), f.index)))
            .collect();
        Self {
            inter,
            others,
            picked: Default::default(),
            used: Default::default(),
            missing: Vec::new(),
        }
    }

    fn covers(font: &FontData, c: char) -> bool {
        mastik_core::text::face_covers(font.data.data(), font.index, c)
    }

    /// The face among `others` that draws `c`; `None` for Inter, and for a
    /// character no face has, which is noted.
    fn face_of(&mut self, c: char) -> Option<usize> {
        if let Some(i) = self.picked.get(&c) {
            return *i;
        }
        let i = match Self::covers(&self.inter, c) {
            true => None,
            false => {
                let i = self.others.iter().position(|f| Self::covers(f, c));
                match i {
                    Some(i) => {
                        self.used.insert(i);
                    }
                    None => self.missing.push(c),
                }
                i
            }
        };
        self.picked.insert(c, i);
        i
    }

    /// `text` as SVG text content, escaped, each run Inter lacks in a
    /// `<tspan>` naming the face that has it. A space stays in the run it is
    /// in; every other character Inter has goes back to Inter.
    fn markup(&mut self, text: &str) -> String {
        let mut out = String::new();
        let mut run = String::new();
        let mut face: Option<usize> = None;
        let flush =
            |out: &mut String, run: &mut String, face: Option<usize>, others: &[FontData]| {
                if run.is_empty() {
                    return;
                }
                match face {
                    None => out.push_str(&escape(run)),
                    Some(i) => {
                        let alias = crate::svg::face_alias((others[i].data.id(), others[i].index));
                        let _ = write!(
                            out,
                            "<tspan font-family=\"{alias}\">{}</tspan>",
                            escape(run)
                        );
                    }
                }
                run.clear();
            };
        for c in text.chars() {
            let want = match c.is_whitespace() || c.is_control() {
                true => face,
                false => self.face_of(c),
            };
            if want != face {
                flush(&mut out, &mut run, face, &self.others);
                face = want;
            }
            run.push(c);
        }
        flush(&mut out, &mut run, face, &self.others);
        out
    }

    /// The faces the words drew in besides Inter.
    fn used(&self) -> impl Iterator<Item = FontData> + '_ {
        self.used.iter().map(|i| self.others[*i].clone())
    }

    /// The export's note for the characters no face had, if any.
    fn missing_note(&self) -> Option<String> {
        const SHOWN: usize = 12;
        if self.missing.is_empty() {
            return None;
        }
        let mut list: String = self.missing.iter().take(SHOWN).collect();
        if self.missing.len() > SHOWN {
            list.push('…');
        }
        Some(format!(
            "the characters {list} in the map's words, which no font here has, drawn as missing glyphs"
        ))
    }
}

/// The frames a flow starting at `start` reaches, in the order met: every frame
/// a layer of a reached frame navigates to or opens as an overlay, breadth
/// first.
pub fn reached(doc: &Document, start: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    if is_frame(doc, start) {
        out.push(start);
    }
    let mut i = 0;
    while i < out.len() {
        let frame = out[i];
        i += 1;
        for (_, _, to) in moves(doc, frame) {
            if is_frame(doc, to) && !out.contains(&to) {
                out.push(to);
            }
        }
    }
    out
}

/// Every move out of `frame`: the layer holding it, whether it opens an
/// overlay, and the frame it shows, read as the holder reads its targets.
fn moves(doc: &Document, frame: NodeId) -> Vec<(NodeId, bool, NodeId)> {
    let mut out = Vec::new();
    for layer in subtree_nodes(doc, &[frame]) {
        let Some(n) = doc.get(layer) else { continue };
        for r in n.reactions() {
            each(&r.value.actions, &mut |a| {
                let (to, overlay) = match a {
                    Action::Navigate { to, .. } => (*to, false),
                    Action::OpenOverlay { overlay, .. } | Action::SwapOverlay { overlay, .. } => {
                        (*overlay, true)
                    }
                    _ => return,
                };
                let to = mastik_core::prototype::resolve_target(doc, layer, to);
                out.push((layer, overlay, to));
            });
        }
    }
    out
}

/// `f` on every action of `list` and those nested in it.
fn each(list: &[Keyed<Action>], f: &mut dyn FnMut(&Action)) {
    mastik_core::prototype::each_action(list, &mut |a| f(a));
}

fn is_frame(doc: &Document, id: NodeId) -> bool {
    doc.get(id)
        .is_some_and(|n| matches!(n.kind(), NodeKind::Artboard { .. }))
}

// ── Words ───────────────────────────────────────────────────────────────────

/// `reaction` on `holder` in words: its trigger, then each action in order.
pub fn describe(doc: &Document, holder: NodeId, reaction: &Reaction) -> String {
    let actions = actions_words(doc, holder, &reaction.actions);
    format!("{}: {}", trigger_words(doc, &reaction.trigger), actions)
}

fn trigger_words(doc: &Document, t: &Trigger) -> String {
    match t {
        Trigger::Click => "On click".into(),
        Trigger::HoverEnter => "On hover".into(),
        Trigger::HoverWhile => "While hovering".into(),
        Trigger::HoverLeave => "On leave".into(),
        Trigger::DoubleClick => "On double click".into(),
        Trigger::Press => "On press".into(),
        Trigger::PressWhile => "While pressing".into(),
        Trigger::LongPress { .. } => "On long press".into(),
        Trigger::Drag => "On drag".into(),
        Trigger::Swipe { side } => format!("On swipe {}", side_word(*side)),
        Trigger::Drop { .. } => "On drop".into(),
        Trigger::ScrollPast { frame, at, .. } => {
            let name = doc.get(*frame).map_or("a missing frame", |n| n.name());
            format!("When {name} scrolls past {at}")
        }
        // The Prototype card's words; the map leaves out only what it cannot
        // show, a drop's point and a scroll's direction.
        Trigger::Key { key, shift } => match shift {
            true => format!("Key Shift+{key}"),
            false => format!("Key {key}"),
        },
        Trigger::After { ms } => format!("After {}", mastik_core::prototype::duration_words(*ms)),
        Trigger::VariableChanges { var } => format!("When {} changes", var_name(doc, *var)),
        Trigger::FrameOpens => "When the frame opens".into(),
        Trigger::TableChanges { table } => format!("When {} changes", table_name(doc, *table)),
    }
}

fn table_name(doc: &Document, t: mastik_core::list::DataSetId) -> String {
    match doc.data_set(t) {
        Some(d) => format!("“{}”", d.name),
        None => "a missing table".into(),
    }
}

/// A row action's cells in words: *(Qty to 1, Line to {Price})*; nothing when
/// it writes none.
fn cells_words(
    doc: &Document,
    t: mastik_core::list::DataSetId,
    cells: &[mastik_core::prototype::CellWrite],
) -> String {
    if cells.is_empty() {
        return String::new();
    }
    let table = doc.data_set(t).map(|d| &d.table);
    let words: Vec<String> = cells
        .iter()
        .map(|c| {
            let col = table
                .and_then(|t| t.column(c.column))
                .map_or("a missing column", |c| c.name.as_str());
            let value = mastik_core::prototype::expr_shown(doc, &c.to, Some(t));
            format!("{col} to {value}")
        })
        .collect();
    format!(" ({})", words.join(", "))
}

/// The row an *Edit row* or *Delete row* acts on, in words, with its table.
fn row_words(
    doc: &Document,
    t: mastik_core::list::DataSetId,
    which: &mastik_core::prototype::WhichRow,
) -> String {
    use mastik_core::prototype::WhichRow;
    let name = table_name(doc, t);
    match which {
        WhichRow::This => format!("this row of {name}"),
        WhichRow::Opened => format!("the opened row of {name}"),
        WhichRow::FirstWhere { when } => format!(
            "the first row of {name} where {}",
            mastik_core::prototype::expr_shown(doc, when, Some(t))
        ),
    }
}

fn side_word(side: mastik_core::prototype::Side) -> &'static str {
    side.word()
}

fn actions_words(doc: &Document, holder: NodeId, list: &[Keyed<Action>]) -> String {
    if list.is_empty() {
        return "nothing".into();
    }
    list.iter()
        .map(|k| action_words(doc, holder, &k.value))
        .collect::<Vec<_>>()
        .join("; then ")
}

fn action_words(doc: &Document, holder: NodeId, a: &Action) -> String {
    let layer = |id: NodeId| {
        let id = mastik_core::prototype::resolve_target(doc, holder, id);
        layer_name(doc, holder, id)
    };
    match a {
        Action::Navigate { to, transition, .. } => {
            format!("go to {}{}", layer(*to), transition_words(transition))
        }
        Action::Back => "go back".into(),
        Action::OpenOverlay {
            overlay,
            settings,
            transition,
        } => format!(
            "open {} as an overlay{}{}",
            layer(*overlay),
            overlay_words(settings),
            transition_words(transition)
        ),
        Action::CloseOverlay { transition } => {
            format!("close the overlay{}", transition_words(transition))
        }
        Action::SwapOverlay {
            overlay,
            settings,
            transition,
        } => format!(
            "swap the overlay for {}{}{}",
            layer(*overlay),
            overlay_words(settings),
            transition_words(transition)
        ),
        Action::ScrollTo {
            layer: l,
            transition,
        } => {
            format!("scroll to {}{}", layer(*l), transition_words(transition))
        }
        Action::ChangeState {
            instance,
            to,
            transition,
        } => format!(
            "change {} to {}{}",
            layer(*instance),
            quoted(doc.get(*to).map(|n| n.name())),
            transition_words(transition)
        ),
        Action::SetVariable { var, change } => {
            let name = var_name(doc, *var);
            match change {
                VarChange::Set { to } => format!("set {name} to {}", expr_words(doc, to)),
                VarChange::Increment { by } if *by < 0.0 => {
                    format!("decrease {name} by {}", number(-by))
                }
                VarChange::Increment { by } => format!("increase {name} by {}", number(*by)),
                VarChange::Toggle => format!("toggle {name}"),
            }
        }
        Action::Conditional {
            branches,
            otherwise,
        } => {
            let mut out = String::new();
            for (i, b) in branches.iter().enumerate() {
                let head = if i == 0 { "if" } else { "; else if" };
                let _ = write!(
                    out,
                    "{head} {}, {}",
                    expr_words(doc, &b.when),
                    actions_words(doc, holder, &b.actions)
                );
            }
            if !otherwise.is_empty() {
                let _ = write!(
                    out,
                    "; otherwise, {}",
                    actions_words(doc, holder, otherwise)
                );
            }
            out
        }
        Action::SetMode { mode, scope } => {
            let words = mode_names(doc, *mode);
            let here = match scope {
                mastik_core::prototype::ModeScope::Everywhere => "",
                mastik_core::prototype::ModeScope::Screen => " on this screen",
            };
            match words {
                Some((c, m)) => format!("set {c} to {}{here}", quoted(Some(&m))),
                None => "set a missing mode".into(),
            }
        }
        Action::OpenUrl { url } => format!("open {url}"),
        Action::RunScript { script } => format!(
            "run the script {}",
            quoted(
                doc.scripts()
                    .iter()
                    .find(|s| s.id == *script)
                    .map(|s| s.name.as_str())
            )
        ),
        Action::AddRow { table, at, cells } => {
            let place = match at {
                mastik_core::prototype::RowEnd::End => "to",
                mastik_core::prototype::RowEnd::Start => "at the start of",
            };
            format!(
                "add a row {place} {}{}",
                table_name(doc, *table),
                cells_words(doc, *table, cells)
            )
        }
        Action::EditRow { table, row, cells } => format!(
            "edit {}{}",
            row_words(doc, *table, row),
            cells_words(doc, *table, cells)
        ),
        Action::DeleteRow { table, row } => format!("delete {}", row_words(doc, *table, row)),
    }
}

/// Mode `mode` by its collection's name (a kit's name for a kit's mode) and
/// its own; `None` when it is gone.
pub fn mode_names(doc: &Document, mode: mastik_core::variable::ModeId) -> Option<(String, String)> {
    let t = doc.variables();
    t.collection_of_mode(mode)
        .and_then(|c| {
            let m = c.modes.iter().find(|m| m.id == mode)?;
            Some((c.name.clone(), m.name.clone()))
        })
        .or_else(|| {
            let (kit, m) = t.kit_mode_of(mode)?;
            Some((kit.to_owned(), m.name.clone()))
        })
}

/// Where an overlay shows and what a click outside it does, each said only
/// where it is not the default: centred, no backdrop, closing.
fn overlay_words(s: &OverlaySettings) -> String {
    let mut out = String::new();
    let at = match s.position {
        OverlayPosition::Centre => None,
        OverlayPosition::TopLeft => Some("at the top left".to_owned()),
        OverlayPosition::TopCentre => Some("at the top centre".to_owned()),
        OverlayPosition::TopRight => Some("at the top right".to_owned()),
        OverlayPosition::BottomLeft => Some("at the bottom left".to_owned()),
        OverlayPosition::BottomCentre => Some("at the bottom centre".to_owned()),
        OverlayPosition::BottomRight => Some("at the bottom right".to_owned()),
        OverlayPosition::Manual { x, y } => Some(format!(
            "at {}, {} from the layer opening it",
            number(x),
            number(y)
        )),
    };
    if let Some(at) = at {
        let _ = write!(out, " {at}");
    }
    if let Some(c) = s.backdrop {
        let [r, g, b, a] = c.to_rgba8().to_u8_array();
        let _ = write!(out, " over a #{r:02x}{g:02x}{b:02x}{a:02x} backdrop");
    }
    if !s.close_outside {
        out.push_str(", kept open by a click outside");
    }
    out
}

/// How a move animates, as a parenthesis after it; *(instantly)* for *Instant*.
fn transition_words(t: &Transition) -> String {
    let kind = match t.kind {
        TransitionKind::Instant => return " (instantly)".into(),
        TransitionKind::Dissolve => "dissolve",
        TransitionKind::MoveIn => "move in",
        TransitionKind::MoveOut => "move out",
        TransitionKind::Push => "push",
        TransitionKind::Slide => "slide",
        TransitionKind::SmartAnimate => "smart animate",
    };
    let direction = match (t.kind.is_directional() || t.kind == TransitionKind::SmartAnimate)
        .then_some(t.direction)
    {
        Some(Direction::Left) => " left",
        Some(Direction::Right) => " right",
        Some(Direction::Up) => " up",
        Some(Direction::Down) => " down",
        Some(Direction::None) | None => "",
    };
    let timing = match t.timing {
        Timing::Ease { curve, ms } => {
            let curve = match curve {
                Easing::Linear => "linear".to_owned(),
                Easing::Ease => "ease".to_owned(),
                Easing::EaseIn => "ease in".to_owned(),
                Easing::EaseOut => "ease out".to_owned(),
                Easing::EaseInOut => "ease in and out".to_owned(),
                Easing::Cubic([a, b, c, d]) => format!(
                    "cubic-bezier({}, {}, {}, {})",
                    number(a),
                    number(b),
                    number(c),
                    number(d)
                ),
            };
            format!("{ms} ms {curve}")
        }
        Timing::Spring { .. } => "a spring".into(),
    };
    format!(" ({kind}{direction}, {timing})")
}

/// An expression as its field shows it: each variable and table read by name.
fn expr_words(doc: &Document, e: &mastik_core::prototype::Expr) -> String {
    mastik_core::prototype::expr_shown(doc, e, None)
}

fn var_name(doc: &Document, v: mastik_core::VarId) -> String {
    quoted(doc.variables().get(v).map(|x| x.name.as_str()))
}

/// A layer by its name in quotes, with its page where that is not the page of
/// `holder`; a missing one said so.
fn layer_name(doc: &Document, holder: NodeId, id: NodeId) -> String {
    let name = quoted(doc.get(id).map(|n| n.name()));
    let (here, there) = (doc.page_of(holder), doc.page_of(id));
    match there.filter(|p| Some(*p) != here).and_then(|p| doc.get(p)) {
        Some(page) => format!("{name} on the page {}", quoted(Some(page.name()))),
        None => name,
    }
}

fn quoted(name: Option<&str>) -> String {
    match name {
        Some(n) => format!("“{n}”"),
        None => "a missing layer".into(),
    }
}

/// A number written whole or with at most three decimals.
fn number(n: f64) -> String {
    let s = format!("{n:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_owned()
}

// ── Pages ───────────────────────────────────────────────────────────────────

/// The frames of `plan` on its own page, which its map page draws.
fn on_its_page(doc: &Document, plan: &FlowPlan) -> Vec<NodeId> {
    plan.frames
        .iter()
        .copied()
        .filter(|f| doc.page_of(*f) == Some(plan.page))
        .collect()
}

/// The map page of `plan` as SVG: `here`, its frames on its page, as the PDF
/// export draws them, framed on their `extent` with a margin and a title band,
/// with the connectors and badges over them, its words set in `faces`.
fn map_svg(
    doc: &Document,
    res: &Resolved,
    plan: &FlowPlan,
    here: &[NodeId],
    extent: Rect,
    faces: &mut Faces,
) -> Option<String> {
    let side = extent.width().max(extent.height());
    let margin = (side * 0.04).max(40.0);
    let unit = (side / 600.0).max(1.0);
    let view = Rect::new(
        extent.x0 - margin,
        extent.y0 - margin * 2.0,
        extent.x1 + margin,
        extent.y1 + margin,
    );
    let svg = crate::svg::svg_linking(
        doc,
        res,
        here,
        Default::default(),
        ExportText::Live,
        Some(view),
        true,
    )
    .svg;
    let mut over = String::new();
    let _ = write!(
        over,
        "<defs><marker id=\"flow-map-arrow\" viewBox=\"0 0 10 10\" refX=\"9\" refY=\"5\" \
         markerWidth=\"6\" markerHeight=\"6\" orient=\"auto-start-reverse\">\
         <path d=\"M0 0L10 5L0 10z\" fill=\"{INK}\"/></marker></defs>"
    );
    let _ = write!(
        over,
        "<text x=\"{}\" y=\"{}\" font-family=\"Inter\" font-size=\"{}\" font-weight=\"600\" \
         fill=\"#111111\">{}</text>",
        view.x0 + margin,
        view.y0 + margin * 1.1,
        margin * 0.5,
        faces.markup(&plan.name)
    );
    let rect = |id: NodeId| layer_rect(res, doc, id);
    // Each frame outlined and named above, as the canvas names it.
    for &frame in here {
        let Some(r) = rect(frame) else { continue };
        let name = doc.get(frame).map_or("", |n| n.name());
        let _ = write!(
            over,
            "<rect x=\"{}\" y=\"{}\" width=\"{}\" height=\"{}\" fill=\"none\" stroke=\"#c8c8c8\" \
             stroke-width=\"{unit}\"/><text x=\"{}\" y=\"{}\" font-family=\"Inter\" \
             font-size=\"{}\" fill=\"#555555\">{}</text>",
            r.x0,
            r.y0,
            r.width(),
            r.height(),
            r.x0,
            r.y0 - unit * 6.0,
            unit * 12.0,
            faces.markup(name)
        );
    }
    for &frame in here {
        for (layer, overlay, to) in moves(doc, frame) {
            let (Some(from), Some(target)) = (rect(layer), rect(to)) else {
                continue;
            };
            if doc.page_of(to) != Some(plan.page) {
                continue;
            }
            let end = nearest(target, from.center());
            let start = nearest(from, end);
            let dash = match overlay {
                true => format!(" stroke-dasharray=\"{} {}\"", unit * 6.0, unit * 4.0),
                false => String::new(),
            };
            let _ = write!(
                over,
                "<path d=\"M{} {}L{} {}\" fill=\"none\" stroke=\"{INK}\" stroke-width=\"{}\"{dash} \
                 marker-end=\"url(#flow-map-arrow)\"/>",
                start.x,
                start.y,
                end.x,
                end.y,
                unit * 2.0
            );
        }
    }
    let radius = unit * 9.0;
    let mut placed: Vec<Point> = Vec::new();
    for w in &plan.written {
        if !here.contains(&w.frame) {
            continue;
        }
        let Some(r) = rect(w.layer) else { continue };
        // A badge that would cover an earlier one, a second reaction on the
        // layer or a layer at its frame's corner, steps right past it.
        let mut at = Point::new(r.x0, r.y0);
        while placed.iter().any(|p| p.distance(at) < radius * 2.0) {
            at.x += radius * 2.2;
        }
        placed.push(at);
        let (x, y) = (at.x, at.y);
        let _ = write!(
            over,
            "<circle cx=\"{x}\" cy=\"{y}\" r=\"{radius}\" fill=\"{INK}\"/>\
             <text x=\"{x}\" y=\"{}\" font-family=\"Inter\" font-size=\"{}\" font-weight=\"600\" \
             text-anchor=\"middle\" fill=\"#ffffff\">{}</text>",
            y + radius * 0.4,
            radius * 1.1,
            w.number
        );
    }
    let at = svg.rfind("</svg>")?;
    Some(format!("{}{over}{}", &svg[..at], &svg[at..]))
}

/// The box `id` takes in world space: its own box for a layer with one, else
/// its bounds.
fn layer_rect(res: &Resolved, doc: &Document, id: NodeId) -> Option<Rect> {
    match res.used_kind(doc, id)?.box_size() {
        Some(size) => Some(
            res.world_transform(id)?
                .transform_rect_bbox(Rect::from_origin_size(Point::ZERO, size)),
        ),
        None => res.world_bounds(id),
    }
}

/// The point of `r` nearest `p`: `p` itself inside it, else on its edge.
fn nearest(r: Rect, p: Point) -> Point {
    Point::new(p.x.clamp(r.x0, r.x1), p.y.clamp(r.y0, r.y1))
}

/// The words pages of `plan` as SVG, each an A4 page of lines: the frames in
/// order, each with its numbered reactions, wrapped to the page, set in
/// `faces`.
fn words_pages(doc: &Document, plan: &FlowPlan, faces: &mut Faces) -> Vec<String> {
    let mut lines: Vec<(bool, String)> = vec![(true, plan.name.clone())];
    if plan.frames.is_empty() {
        lines.push((false, "Its start frame is missing.".into()));
    }
    for &frame in &plan.frames {
        let name = doc.get(frame).map_or("", |n| n.name());
        let mut head = name.to_owned();
        if doc.page_of(frame) != Some(plan.page)
            && let Some(page) = doc.page_of(frame).and_then(|p| doc.get(p))
        {
            let _ = write!(head, " (on the page {})", quoted(Some(page.name())));
        }
        lines.push((false, String::new()));
        lines.push((true, head));
        let mut any = false;
        for w in plan.written.iter().filter(|w| w.frame == frame) {
            any = true;
            let who = doc.get(w.layer).map_or("", |n| n.name());
            let text = format!("{}. {who} — {}", w.number, w.text);
            for (i, part) in wrap(&text, WRAP).into_iter().enumerate() {
                let indent = if i == 0 { "" } else { "    " };
                lines.push((false, format!("{indent}{part}")));
            }
        }
        if !any {
            lines.push((false, "No interactions.".into()));
        }
    }
    let per_page = ((PAGE.1 - MARGIN * 2.0) / LINE_PT).floor() as usize;
    lines
        .chunks(per_page.max(1))
        .map(|chunk| {
            let mut svg = format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{w}\" height=\"{h}\" \
                 viewBox=\"0 0 {w} {h}\"><rect width=\"{w}\" height=\"{h}\" fill=\"#ffffff\"/>",
                w = PAGE.0,
                h = PAGE.1
            );
            for (i, (bold, text)) in chunk.iter().enumerate() {
                let weight = if *bold { 600 } else { 400 };
                let _ = write!(
                    svg,
                    "<text x=\"{MARGIN}\" y=\"{}\" font-family=\"Inter\" font-size=\"{TEXT_PT}\" \
                     font-weight=\"{weight}\" fill=\"#111111\" xml:space=\"preserve\">{}</text>",
                    MARGIN + LINE_PT * (i as f64 + 1.0),
                    faces.markup(text)
                );
            }
            svg.push_str("</svg>");
            svg
        })
        .collect()
}

/// `text` broken at spaces into lines of at most `width` characters; a word
/// longer than that is a line of its own.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let cols = |s: &str| s.chars().map(columns).sum::<usize>();
    let mut out = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        if !line.is_empty() && cols(&line) + 1 + cols(word) > width {
            out.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        // A word wider than a line (a name with no spaces, as CJK writes) is
        // broken where it reaches the edge.
        for c in word.chars() {
            if cols(&line) + columns(c) > width && !line.is_empty() {
                out.push(std::mem::take(&mut line));
            }
            line.push(c);
        }
    }
    out.push(line);
    out
}

/// How many of [`WRAP`]'s columns `c` takes: two for an East Asian wide
/// character, which the fallback face draws a full em wide, else one.
fn columns(c: char) -> usize {
    let wide = matches!(
        u32::from(c),
        0x1100..=0x115F
            | 0x2E80..=0x303E
            | 0x3041..=0x33FF
            | 0x3400..=0x4DBF
            | 0x4E00..=0x9FFF
            | 0xA000..=0xA4CF
            | 0xAC00..=0xD7A3
            | 0xF900..=0xFAFF
            | 0xFE30..=0xFE4F
            | 0xFF00..=0xFF60
            | 0xFFE0..=0xFFE6
            | 0x20000..=0x3FFFD
    );
    1 + usize::from(wide)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line breaks at the last space that fits, and a word wider than a line
    /// breaks at its edge.
    #[test]
    fn words_wrap_at_spaces() {
        assert_eq!(wrap("aa bb cc", 5), vec!["aa bb", "cc"]);
        assert_eq!(wrap("aaaaaaa b", 3), vec!["aaa", "aaa", "a b"]);
    }

    /// An East Asian wide character takes two columns, so a line of CJK names
    /// breaks at half the characters a Latin one holds, and a long name with no
    /// spaces is broken rather than run off the page.
    /// flip: `columns` answering 1 for every character → fails at the first
    /// line's width.
    #[test]
    fn wide_characters_take_two_columns() {
        let lines = wrap("添加到购物车按钮 x", 10);
        assert_eq!(lines, vec!["添加到购物", "车按钮 x"]);
        for line in wrap(&"购".repeat(100), WRAP) {
            assert!(line.chars().map(columns).sum::<usize>() <= WRAP, "{line}");
        }
    }

    /// Every badge centre the map page draws.
    fn badges(svg: &str) -> Vec<(f64, f64)> {
        svg.split("<circle cx=\"")
            .skip(1)
            .filter_map(|s| {
                let (x, rest) = s.split_once('"')?;
                let y = rest.strip_prefix(" cy=\"")?.split('"').next()?;
                Some((x.parse().ok()?, y.parse().ok()?))
            })
            .collect()
    }

    /// Two reactions on one layer, and one on the frame whose corner that
    /// layer shares, are three badges that do not cover one another.
    ///
    /// flip: `map_svg` drawing each badge at its layer's corner → fails at
    /// "apart".
    #[test]
    fn badges_on_one_corner_stand_apart() {
        use mastik_core::kurbo::{Affine, RoundedRectRadii, Size};
        use mastik_core::{IdSource, Operation, Transaction};
        let mut ids = IdSource::new(0xBA);
        let page = ids.mint();
        let mut doc = Document::new(page);
        let (frame, button) = (ids.mint(), ids.mint());
        let mut reaction = |trigger| {
            Keyed::new(
                ids.mint_item(),
                Reaction {
                    trigger,
                    actions: vec![Keyed::new(ids.mint_item(), Action::Back)],
                },
            )
        };
        let (hover, click, opens) = (
            reaction(Trigger::HoverWhile),
            reaction(Trigger::Click),
            reaction(Trigger::FrameOpens),
        );
        let flow = Keyed::new(
            ids.mint_item(),
            mastik_core::prototype::Flow {
                name: "Buy".into(),
                start: frame,
                modes: Vec::new(),
                values: vec![],
            },
        );
        let create = |id, parent, kind, name: &str| Operation::CreateNode {
            id,
            parent,
            index: 0,
            kind,
            transform: Some(Affine::IDENTITY),
            name: Some(name.into()),
        };
        doc.apply(&Transaction(vec![
            create(
                frame,
                page,
                NodeKind::Artboard {
                    size: Size::new(200.0, 300.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                "Home",
            ),
            create(
                button,
                frame,
                NodeKind::Rect {
                    size: Size::new(200.0, 40.0),
                    corner_radii: RoundedRectRadii::default(),
                    corner_smoothing: 0.0,
                },
                "Buy",
            ),
            Operation::SetReactions {
                id: frame,
                reactions: vec![opens],
            },
            Operation::SetReactions {
                id: button,
                reactions: vec![hover, click],
            },
            Operation::SetFlows {
                id: page,
                flows: vec![flow],
            },
        ]))
        .expect("the frame");
        let res = Resolved::rebuild(&doc);
        let plan = plans(&doc).remove(0);
        let layers: Vec<NodeId> = plan.written.iter().map(|w| w.layer).collect();
        assert_eq!(
            layers,
            vec![frame, button, button],
            "the fixture's reactions"
        );
        let here = [frame];
        let extent = crate::extent(&res, &here).expect("an extent");
        let inter = mastik_core::text::bundled_inter()[0].to_vec();
        let mut faces = Faces::new(FontData::new(Blob::from(inter), 0), &res);
        let svg = map_svg(&doc, &res, &plan, &here, extent, &mut faces).expect("a map");
        let at = badges(&svg);
        assert_eq!(at.len(), 3, "a badge a reaction: {at:?}");
        for (i, a) in at.iter().enumerate() {
            for b in &at[i + 1..] {
                let d = (a.0 - b.0).hypot(a.1 - b.1);
                assert!(d >= 18.0, "apart: {at:?}");
            }
        }
    }
}
