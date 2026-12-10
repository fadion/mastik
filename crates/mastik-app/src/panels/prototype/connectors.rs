//! The canvas's prototype connectors: the links and their world-quad geometry,
//! painting connectors, knobs and flow chips, their hit tests, and dropping a
//! link on a frame.

use super::*;

/// What the canvas drew last frame in prototype mode, in screen space, for a
/// press this frame to aim at: the connectors, the link dots, the placed
/// overlay's ghost and the marks a drag can take.
#[derive(Default)]
pub(crate) struct ConnectorCache {
    /// The unselected layer wearing link dots, noted as the canvas draws so a
    /// press next frame aims at the dots it saw (`note_link_hover`).
    pub knob_hover: std::cell::Cell<Option<NodeId>>,
    /// The placed overlay's ghost: what a press aims at, and what keeps a click
    /// on it from closing the popover.
    pub ghost_rect: std::cell::Cell<Option<egui::Rect>>,
    /// Each connector, with the action it draws: what a click on one aims at.
    pub links_drawn: std::cell::RefCell<Vec<(ActionAt, Vec<egui::Pos2>)>>,
    /// The connector under the pointer, whose layer the hover outline rings
    /// (`link_hover`).
    pub link_hot: std::cell::Cell<Option<ActionAt>>,
    /// The marks a drag can take (snap points' ghosts, scroll triggers' lines),
    /// topmost last.
    pub marks_drawn: std::cell::RefCell<Vec<(ProtoMark, egui::Rect)>>,
}

/// The connectors of one action list of reaction `reaction` on `holder`; a
/// nested (`conditional`) list's are dotted.
pub(super) fn layer_links<'a>(
    doc: &Document,
    holder: NodeId,
    reaction: ItemId,
    list: impl IntoIterator<Item = &'a Keyed<Action>>,
    conditional: bool,
    out: &mut Vec<Link>,
) {
    for k in list {
        if let Action::Navigate { to: t, .. }
        | Action::OpenOverlay { overlay: t, .. }
        | Action::SwapOverlay { overlay: t, .. } = &k.value
        {
            let line = match k.value {
                _ if conditional => LinkLine::Dotted,
                Action::Navigate { .. } => LinkLine::Solid,
                _ => LinkLine::Dashed,
            };
            out.push(Link {
                from: holder,
                to: mastik_core::prototype::resolve_target(doc, holder, *t),
                line,
                at: ActionAt {
                    node: holder,
                    reaction,
                    action: k.id,
                },
            });
        }
        layer_links(doc, holder, reaction, k.value.nested(), true, out);
    }
}

/// One connector the canvas draws while prototype mode is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Link {
    pub from: NodeId,
    /// The target as the holder reads it; it may be gone.
    pub to: NodeId,
    pub line: LinkLine,
    /// The action it draws, which a click on it opens.
    pub at: ActionAt,
}

/// How a connector's line is drawn: what it says about when it is followed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum LinkLine {
    /// A navigate, always taken.
    Solid,
    /// An overlay opened or swapped over the screen.
    Dashed,
    /// Inside a conditional, taken only when its branch is: an overlay's too.
    Dotted,
}

/// Every connector on `page`: each navigate or overlay action of each layer.
pub(crate) fn links_on(doc: &Document, page: NodeId) -> Vec<Link> {
    let mut out = Vec::new();
    for id in descendants(doc, page) {
        links_from(doc, id, &mut out);
    }
    out
}

/// The connectors leaving layer `id` itself, pushed onto `out`.
pub(super) fn links_from(doc: &Document, id: NodeId, out: &mut Vec<Link>) {
    let Some(n) = doc.get(id) else { return };
    for r in n.reactions() {
        layer_links(doc, id, r.id, &r.actions, false, out);
    }
}

/// How far from a connector's line a press still takes it: wider than its ink,
/// so it need not be hit on the pixel.
pub(super) const LINK_PICK: f32 = LINK_W / 2.0 + 5.0;
/// A hovered connector's weight.
pub(super) const LINK_HOT_W: f32 = LINK_W + 1.5;

/// How far `p` is from the polyline `pts`.
pub(super) fn polyline_distance(pts: &[egui::Pos2], p: egui::Pos2) -> f32 {
    match pts {
        [] => f32::INFINITY,
        [a] => a.distance(p),
        _ => pts
            .windows(2)
            .map(|w| crate::canvas::distance_to_segment(p, w[0], w[1]))
            .fold(f32::INFINITY, f32::min),
    }
}

/// What a canvas link dot's drop commits: `reactions` on `id` with a click
/// navigating to `to`. A first click reaction that already navigates is
/// pointed at `to`, as a new link replaces the old; else the navigation joins
/// that reaction, or a new one. Answers the list, the action's place, and
/// whether it was retargeted rather than added.
pub(crate) fn with_link(
    doc: &Document,
    id: NodeId,
    to: NodeId,
    mint: &mut impl FnMut() -> ItemId,
) -> (Vec<Keyed<Reaction>>, ActionAt, bool) {
    let mut list = doc
        .get(id)
        .map(|n| n.reactions().to_vec())
        .unwrap_or_default();
    let at = |reaction, action| ActionAt {
        node: id,
        reaction,
        action,
    };
    if let Some(r) = list.iter_mut().find(|r| r.trigger == Trigger::Click) {
        let rid = r.id;
        let old = r.value.actions.iter_mut().find_map(|k| match &mut k.value {
            Action::Navigate { to: t, .. } => Some((k.id, t)),
            _ => None,
        });
        if let Some((aid, t)) = old {
            *t = to;
            return (list, at(rid, aid), true);
        }
        let aid = mint();
        r.value
            .actions
            .push(Keyed::new(aid, navigate_to(doc, id, to)));
        return (list, at(rid, aid), false);
    }
    let (rid, aid) = (mint(), mint());
    list.push(Keyed::new(
        rid,
        Reaction {
            trigger: Trigger::Click,
            actions: vec![Keyed::new(aid, navigate_to(doc, id, to))],
        },
    ));
    (list, at(rid, aid), false)
}

/// A new *Navigate to* `to` from `holder`, at its page's default transition.
pub(super) fn navigate_to(doc: &Document, holder: NodeId, to: NodeId) -> Action {
    Action::Navigate {
        to,
        transition: page_transition(doc, doc.page_of(holder)),
        keep_scroll: false,
    }
}

// --- the canvas ---------------------------------------------------------------

/// A link dot's radius at rest and under the pointer: a size up from a shape's
/// corner dots, so the two handles do not read as one.
pub(super) const KNOB_R: f32 = 5.0;
pub(super) const KNOB_HOT_R: f32 = 6.0;
/// How far after a frame's name tag the dot of a connector leaving from the
/// tag is centred.
pub(super) const TAG_DOT_GAP: f32 = 4.0;
/// How far from a link dot's centre a press still takes it. Wider than its ink
/// and tested before the box's handles, so the dot on an edge is easy to take
/// from the resize there.
pub(super) const KNOB_PICK: f32 = KNOB_R + 5.0;
/// A connector's weight, and its arrowhead's length and half-width.
pub(super) const LINK_W: f32 = 3.0;
pub(super) const HEAD_LEN: f32 = 12.0;
pub(super) const HEAD_HALF: f32 = 6.0;
/// How far a missing or off-page target's stub reaches from its layer.
pub(super) const STUB: f32 = 28.0;
/// The longest straight piece a connector's curve is drawn in, so it stays
/// smooth however far the canvas is zoomed in.
pub(super) const CURVE_STEP: f32 = 3.0;

/// The screen box of a quad.
pub(super) fn quad_box(q: [egui::Pos2; 4]) -> egui::Rect {
    egui::Rect::from_points(&q)
}

/// The link dots of a layer's screen quad: each edge's index, its middle, and
/// the outward direction a link leaves it by. A collapsed edge has none.
pub(super) fn knob_dots(q: [egui::Pos2; 4]) -> Vec<(usize, egui::Pos2, egui::Vec2)> {
    let centre = q.iter().fold(egui::Vec2::ZERO, |s, p| s + p.to_vec2()) / 4.0;
    (0..4)
        .filter_map(|i| {
            let mid = q[i] + (q[(i + 1) % 4] - q[i]) * 0.5;
            let away = mid.to_vec2() - centre;
            (away.length() > 0.5).then(|| (i, mid, away.normalized()))
        })
        .collect()
}

/// How close the pointer comes to an edge before that edge's link dot shows:
/// wide enough to see it coming, so a box does not wear four dots at once.
/// Never less than [`KNOB_PICK`], so a dot that takes a press is one drawn.
pub(super) const KNOB_REVEAL: f32 = 28.0;
const _: () = assert!(KNOB_REVEAL >= KNOB_PICK);

/// How far `p` is from edge `edge` of the quad `q`, as a segment.
pub(super) fn edge_distance(q: [egui::Pos2; 4], edge: usize, p: egui::Pos2) -> f32 {
    crate::canvas::distance_to_segment(p, q[edge], q[(edge + 1) % 4])
}

/// A layer's box in world space, its corners in the screen quad's order, so an
/// edge's index names the same edge in both. Which edge a connector takes is
/// decided here, in world space, so zooming never changes the answer.
pub(super) type WorldQuad = [mastik_core::kurbo::Point; 4];

pub(super) fn quad_centre(q: WorldQuad) -> mastik_core::kurbo::Point {
    q[0].midpoint(q[2])
}

pub(super) fn edge_mid(q: WorldQuad, edge: usize) -> mastik_core::kurbo::Point {
    q[edge].midpoint(q[(edge + 1) % 4])
}

/// The edge of `q` whose outward direction best matches `want(middle)`, the
/// way it should face from that edge's middle; none if every edge is collapsed.
pub(super) fn facing_edge(
    q: WorldQuad,
    want: impl Fn(mastik_core::kurbo::Point) -> mastik_core::kurbo::Vec2,
) -> Option<usize> {
    let c = quad_centre(q);
    (0..4)
        .filter_map(|i| {
            let mid = edge_mid(q, i);
            let out = mid - c;
            let w = want(mid);
            (out.hypot() > 1e-9).then(|| {
                let score = match w.hypot() > 1e-9 {
                    true => out.normalize().dot(w.normalize()),
                    false => 0.0,
                };
                (i, score)
            })
        })
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(i, _)| i)
}

/// The edges a connector leaves `from` by and enters `to` by: `from`'s edge
/// facing `to`'s centre, then `to`'s edge facing that edge's middle.
pub(super) fn connector_edges(from: WorldQuad, to: WorldQuad) -> Option<(usize, usize)> {
    let target = quad_centre(to);
    let a = facing_edge(from, |mid| target - mid)?;
    let start = edge_mid(from, a);
    let b = facing_edge(to, |mid| start - mid)?;
    Some((a, b))
}

/// The edge a link to nothing on this page leaves `from` by: the one facing out
/// of its frame (whose centre is `frame`) along the axis it is further off that
/// centre, the way off the screen. Without a frame, or at its middle, the right.
pub(super) fn stub_edge(
    from: WorldQuad,
    frame: Option<mastik_core::kurbo::Point>,
) -> Option<usize> {
    use mastik_core::kurbo::Vec2;
    let d = frame.map_or(Vec2::ZERO, |f| quad_centre(from) - f);
    let dir = match d.x.abs() >= d.y.abs() {
        true if d.x < 0.0 => Vec2::new(-1.0, 0.0),
        true => Vec2::new(1.0, 0.0),
        false if d.y < 0.0 => Vec2::new(0.0, -1.0),
        false => Vec2::new(0.0, 1.0),
    };
    facing_edge(from, |_| dir)
}

/// Edge `edge` of the screen quad `q`: its middle, and its outward direction
/// (rightward for a quad collapsed to a point).
pub(super) fn screen_edge(q: [egui::Pos2; 4], edge: usize) -> (egui::Pos2, egui::Vec2) {
    let centre = q[0] + (q[2] - q[0]) * 0.5;
    let mid = q[edge] + (q[(edge + 1) % 4] - q[edge]) * 0.5;
    let away = mid - centre;
    match away.length() > 1e-3 {
        true => (mid, away.normalized()),
        false => (mid, egui::Vec2::X),
    }
}

/// The cubic from `a`, leaving along `out_a`, to `b`, arriving against `out_b`
/// (the outward direction of the side it enters; zero for a free end), in
/// pieces no longer than [`CURVE_STEP`].
pub(super) fn curve(
    a: egui::Pos2,
    out_a: egui::Vec2,
    b: egui::Pos2,
    out_b: egui::Vec2,
) -> Vec<egui::Pos2> {
    let reach = ((b - a).length() * 0.4).max(24.0);
    cubic(a, a + out_a * reach, b + out_b * reach, b)
}

/// How far above the higher of the two frames a link going back crests.
pub(super) const BACK_RISE: f32 = 32.0;

/// A link going back, from `a` to the top edge's middle `b`, arched so its crest
/// is at `crest` (screen y, above both frames): up, across, and down into `b`.
pub(super) fn arch(a: egui::Pos2, b: egui::Pos2, crest: f32) -> Vec<egui::Pos2> {
    // A cubic's middle is (a + 3·c1 + 3·c2 + b) / 8: both controls at `y` put
    // its middle at the crest.
    let y = (8.0 * crest - a.y - b.y) / 6.0;
    cubic(a, egui::pos2(a.x, y), egui::pos2(b.x, y), b)
}

/// The cubic through `a` and `b` with controls `c1` and `c2`, in pieces no
/// longer than [`CURVE_STEP`].
pub(super) fn cubic(
    a: egui::Pos2,
    c1: egui::Pos2,
    c2: egui::Pos2,
    b: egui::Pos2,
) -> Vec<egui::Pos2> {
    let rough = (c1 - a).length() + (c2 - c1).length() + (b - c2).length();
    let n = ((rough / CURVE_STEP).ceil() as usize).clamp(8, 1024);
    (0..=n)
        .map(|i| {
            let t = i as f32 / n as f32;
            let u = 1.0 - t;
            let p = a.to_vec2() * (u * u * u)
                + c1.to_vec2() * (3.0 * u * u * t)
                + c2.to_vec2() * (3.0 * u * t * t)
                + b.to_vec2() * (t * t * t);
            p.to_pos2()
        })
        .collect()
}

/// Stroke `pts` as a connector `w` thick with an arrowhead on its last point. The
/// line stops at the head's base, so its weight never shows past the tip. A dashed
/// or dotted line is cut to `view` first: each dash is a shape of its own.
pub(super) fn paint_link(
    painter: &egui::Painter,
    view: egui::Rect,
    mut pts: Vec<egui::Pos2>,
    line: LinkLine,
    ink: egui::Color32,
    w: f32,
) {
    let Some(&tip) = pts.last() else { return };
    let (dir, keep) = match pts.iter().rposition(|p| p.distance(tip) >= HEAD_LEN) {
        Some(i) => ((tip - pts[i]).normalized(), i + 1),
        None => ((tip - pts[0]).normalized(), 0),
    };
    if dir.length() < 0.5 {
        return;
    }
    let base = tip - dir * HEAD_LEN;
    pts.truncate(keep);
    if !pts.is_empty() {
        pts.push(base);
        let stroke = egui::Stroke::new(w, ink);
        match line {
            LinkLine::Solid => {
                painter.add(egui::Shape::line(pts, stroke));
            }
            LinkLine::Dashed => {
                let (on, off) = ui::Dash::Axis.on_off();
                for run in MastikApp::polyline_in_view(&pts, view, on + off) {
                    ui::dashed_poly(painter, &run, stroke, ui::Dash::Axis);
                }
            }
            // Round dots the line's width across, a dash's length apart.
            LinkLine::Dotted => {
                for run in MastikApp::polyline_in_view(&pts, view, 6.0) {
                    painter.extend(egui::Shape::dotted_line(&run, ink, 6.0, w / 2.0));
                }
            }
        }
    }
    let side = egui::vec2(-dir.y, dir.x);
    painter.add(egui::Shape::convex_polygon(
        vec![tip, base + side * HEAD_HALF, base - side * HEAD_HALF],
        ink,
        egui::Stroke::NONE,
    ));
}

/// The gap a flow chip keeps above its frame.
pub(super) const FLOW_CHIP_GAP: f32 = 6.0;
/// How much of the badges' blue a chip other than the page's first flow's
/// keeps, so the flow Play opens stands out.
pub(super) const FLOW_CHIP_QUIET: f32 = 0.55;

impl MastikApp {
    /// The flow chips on the current page while prototype mode is on: each
    /// flow's name over its start frame's top-right corner, which plays it.
    /// Each chip's flow, rect and words; a frame starting several flows stacks
    /// them leftward.
    pub(crate) fn flow_chips(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
    ) -> Vec<(mastik_core::prototype::FlowRef, egui::Rect, String)> {
        if !self.prototype_mode() {
            return Vec::new();
        }
        let doc = &self.session.doc;
        let page = self.session.page;
        let Some(info) = doc.page(page) else {
            return Vec::new();
        };
        let mut out: Vec<(mastik_core::prototype::FlowRef, egui::Rect, String)> = Vec::new();
        for (i, f) in info.flows.iter().enumerate() {
            // A start moved to another page still has a quad; its chip would
            // float over this page's canvas.
            if doc.page_of(f.start) != Some(page) {
                continue;
            }
            let Some(frame) = self.selection_quad(f.start, rect, ppp).map(quad_box) else {
                continue;
            };
            let words = crate::private::flow(&f.name, i).into_owned();
            let size = ui::canvas_pill_glyph_size(ui.ctx(), icon::PLAY, &words);
            // Leftward of any chip this frame already wears.
            let right = out
                .iter()
                .filter(|(r, ..)| {
                    info.flows
                        .iter()
                        .any(|x| x.id == r.flow && x.start == f.start)
                })
                .map(|(_, c, _)| c.left() - 4.0)
                .fold(frame.right(), f32::min);
            let chip = egui::Rect::from_min_max(
                egui::pos2(right - size.x, frame.top() - FLOW_CHIP_GAP - size.y),
                egui::pos2(right, frame.top() - FLOW_CHIP_GAP),
            );
            let r = mastik_core::prototype::FlowRef { page, flow: f.id };
            out.push((r, chip, words));
        }
        out
    }

    /// The flow whose chip is at `screen`.
    pub(crate) fn flow_chip_at(
        &self,
        ui: &egui::Ui,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<mastik_core::prototype::FlowRef> {
        self.flow_chips(ui, rect, ppp)
            .into_iter()
            .find(|(_, c, _)| c.contains(screen))
            .map(|(r, ..)| r)
    }

    /// Draw the flow chips: the play glyph and the flow's name on a pill, lifted
    /// under the pointer as the crop's *Done* is. The page's first flow, which
    /// Play opens, wears the canvas badges' blue; the others a quieter
    /// [`FLOW_CHIP_QUIET`] of it.
    pub(super) fn draw_flow_chips(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        let hover = ui.ctx().pointer_hover_pos();
        let first = self
            .session
            .doc
            .page(self.session.page)
            .and_then(|p| p.flows.first().map(|f| f.id));
        for (r, chip, words) in self.flow_chips(ui, rect, ppp) {
            let lit = hover.is_some_and(|p| chip.contains(p));
            let ground = match Some(r.flow) == first {
                true => color::BADGE,
                false => color::BADGE.gamma_multiply(FLOW_CHIP_QUIET),
            };
            let hue = ui::pill_hue(ground, lit);
            ui::canvas_pill_glyph(painter, chip, icon::PLAY, &words, hue);
        }
    }

    /// The layers wearing link dots, while prototype mode is on and a
    /// selecting tool is in hand: the one selected layer, then the hovered one.
    pub(super) fn knob_layers(&self) -> Vec<NodeId> {
        if !self.prototype_mode() || !self.tool.selects() {
            return Vec::new();
        }
        let mut out: Vec<NodeId> = self.session.selection.single().into_iter().collect();
        if let Some(id) = self.proto.hits.knob_hover.get()
            && !out.contains(&id)
            && self.session.doc.get(id).is_some()
        {
            out.push(id);
        }
        out
    }

    /// The link dot at `screen`, the nearest within reach: its layer and the
    /// edge it sits on. Within reach of a dot is near its edge, so the dot
    /// answering is one drawn ([`KNOB_REVEAL`]).
    pub(crate) fn link_knob_at(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<(NodeId, usize)> {
        // A placed overlay's ghost lies over the page: a dot under it is not taken.
        if self.ghost_at(screen) {
            return None;
        }
        self.knob_layers().into_iter().find_map(|id| {
            knob_dots(self.selection_quad(id, rect, ppp)?)
                .into_iter()
                .map(|(edge, at, _)| (edge, at.distance(screen)))
                .filter(|(_, d)| *d <= KNOB_PICK)
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(edge, _)| (id, edge))
        })
    }

    /// Note which unselected layer wears link dots this frame: the one under
    /// the pointer, or the one that wore them last frame while the pointer is on
    /// one of its dots, which sit half outside it.
    pub(crate) fn note_link_hover(
        &self,
        ui: &egui::Ui,
        rect: egui::Rect,
        ppp: f32,
        resp: &egui::Response,
    ) {
        let live = self.prototype_mode() && self.tool.selects() && self.hover_chrome_live();
        let next = live
            .then(|| {
                let p = resp.hover_pos()?;
                let kept = self.proto.hits.knob_hover.get().filter(|id| {
                    !self.session.selection.contains(*id)
                        && self.selection_quad(*id, rect, ppp).is_some_and(|q| {
                            knob_dots(q)
                                .iter()
                                .any(|(_, at, _)| at.distance(p) <= KNOB_PICK)
                        })
                });
                kept.or_else(|| self.hover_target(ui, rect, ppp, resp))
            })
            .flatten();
        self.proto.hits.knob_hover.set(next);
    }

    /// The layer the hover outline rings in prototype mode: the one whose
    /// connector is under the pointer, which a click selects; else the one
    /// wearing link dots, while the pointer is on one of them outside it.
    pub(crate) fn link_hover(&self) -> Option<NodeId> {
        if !self.prototype_mode() {
            return None;
        }
        self.proto
            .hits
            .link_hot
            .get()
            .map(|a| a.node)
            .or_else(|| self.proto.hits.knob_hover.get())
    }

    /// Whether a connector under `screen` answers the pointer: with a selecting
    /// tool, no gesture under way, and no link dot or placed overlay's ghost
    /// there, which take a press first.
    pub(super) fn connector_live(&self, screen: egui::Pos2, rect: egui::Rect, ppp: f32) -> bool {
        self.tool.selects()
            && self.hover_chrome_live()
            && matches!(self.doc_now.drag, Drag::None)
            && self.link_knob_at(screen, rect, ppp).is_none()
            && !self.ghost_at(screen)
    }

    /// The action whose connector is at `screen`, the nearest within
    /// [`LINK_PICK`] of the connectors drawn last frame.
    pub(crate) fn connector_at(
        &self,
        screen: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> Option<ActionAt> {
        if !self.prototype_mode() || !self.connector_live(screen, rect, ppp) {
            return None;
        }
        self.proto
            .hits
            .links_drawn
            .borrow()
            .iter()
            .map(|(at, pts)| (*at, polyline_distance(pts, screen)))
            .filter(|(_, d)| *d <= LINK_PICK)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(at, _)| at)
    }

    /// A click on a connector: select the layer holding its action and open
    /// that action's popover, so it is edited where it lives.
    pub(crate) fn open_link(&mut self, at: ActionAt) {
        // A list's copy is never edited apart from its template: a connector a
        // row draws opens the template's action, which the rows share.
        let doc = &self.session.doc;
        let at = match mastik_core::list::copy_owner(doc, at.node) {
            None => at,
            Some(_) => match mastik_core::list::template_counterpart(doc, at.node).filter(|t| {
                doc.get(*t)
                    .is_some_and(|n| n.reactions().iter().any(|r| r.id == at.reaction))
            }) {
                Some(node) => ActionAt { node, ..at },
                None => {
                    self.session.info(mastik_core::list::COPY_WORDS);
                    return;
                }
            },
        };
        if self.session.selection.single() != Some(at.node) {
            self.session.selection.set(vec![at.node]);
        }
        self.popovers.action = Some(at);
        self.proto.opened_on_canvas = true;
        self.proto.block = Some((at.node, at.reaction));
    }

    /// Delete or Backspace while an action's popover is open: that action goes,
    /// as one *Remove action* step, rather than the layer holding it, which is
    /// what a click on its connector selected. Answers whether it took the key.
    pub(crate) fn remove_open_action(&mut self) -> bool {
        let Some(at) = self.popovers.action.filter(|_| self.prototype_mode()) else {
            return false;
        };
        let Some(mut reactions) = self
            .session
            .doc
            .get(at.node)
            .map(|n| n.reactions().to_vec())
        else {
            return false;
        };
        let Some(r) = reactions.iter_mut().find(|r| r.id == at.reaction) else {
            return false;
        };
        if !remove(&mut r.value.actions, at.action) {
            return false;
        }
        self.popovers.action = None;
        self.write_reactions(at.node, reactions, "Remove action", icon::INTERACTION);
        true
    }

    /// The interaction block of `node` picked on the canvas, while it still has it.
    pub(super) fn picked_block(&self, node: NodeId) -> Option<ItemId> {
        let (n, r) = self.proto.block.filter(|(n, _)| *n == node)?;
        let has = self
            .session
            .doc
            .get(n)
            .is_some_and(|x| x.reactions().iter().any(|k| k.id == r));
        has.then_some(r)
    }

    /// The connectors from each layer with a navigate or overlay action to its
    /// target, the selection's lit and the rest dim; a dangling one is a red
    /// stub with the warning glyph; each wears a dot where it leaves. Then the
    /// link dots near the pointer, and the link one pulls.
    pub(crate) fn draw_prototype_links(
        &self,
        ui: &egui::Ui,
        painter: &egui::Painter,
        rect: egui::Rect,
        ppp: f32,
    ) {
        if !self.prototype_mode() {
            self.proto.hits.ghost_rect.set(None);
            self.proto.hits.link_hot.set(None);
            self.proto.hits.links_drawn.borrow_mut().clear();
            self.proto.hits.marks_drawn.borrow_mut().clear();
            return;
        }
        self.draw_proto_marks(ui, painter, rect, ppp);
        self.draw_placing(ui, painter, rect, ppp);
        self.draw_flow_chips(ui, painter, rect, ppp);
        let doc = &self.session.doc;
        let page = self.session.page;
        // Each connector's action, ink, line and warning glyph, before any is
        // painted, so the hovered one can be drawn last and heavier.
        let mut drawn: Vec<(Link, egui::Color32, Vec<egui::Pos2>, Option<egui::Pos2>)> = Vec::new();
        for link in links_on(doc, page) {
            let Some(from) = self.selection_quad(link.from, rect, ppp) else {
                continue;
            };
            // A block picked in the card lights its own and dims the layer's others.
            let lit = self.session.selection.contains(link.from)
                && self
                    .picked_block(link.from)
                    .is_none_or(|b| b == link.at.reaction);
            // The selection's blue: full on the selection's own, softer on the rest.
            let blue = match lit {
                true => color::SELECT,
                false => color::SELECT_DIM,
            };
            let here = doc.get(link.to).is_some() && doc.page_of(link.to) == Some(page);
            let ends = here
                .then(|| self.world_quad(link.from).zip(self.world_quad(link.to)))
                .flatten()
                .and_then(|(a, b)| connector_edges(a, b))
                .zip(
                    here.then(|| self.selection_quad(link.to, rect, ppp))
                        .flatten(),
                );
            // A frame's own *After delay* leaves from its name tag.
            let strip = self
                .leaves_from_tag(&link)
                .then(|| self.frame_label(ui, link.from, rect, ppp))
                .flatten()
                .map(|(r, _)| egui::pos2(r.right() + TAG_DOT_GAP, r.center().y));
            let (ink, pts, warning) = match ends {
                Some(((ea, eb), to)) => match self.goes_back(&link, rect, ppp) {
                    // Back across the page: up from the layer's top edge, over
                    // the frames, down onto the target's.
                    Some(crest) => {
                        let a = strip.unwrap_or_else(|| screen_edge(from, 0).0);
                        (blue, arch(a, screen_edge(to, 0).0, crest), None)
                    }
                    None => {
                        let (a, out_a) = match strip {
                            Some(a) => (a, egui::Vec2::X),
                            None => screen_edge(from, ea),
                        };
                        let (b, out_b) = screen_edge(to, eb);
                        (blue, curve(a, out_a, b, out_b), None)
                    }
                },
                None => {
                    let frame = screen_of(doc, link.from)
                        .filter(|s| *s != link.from)
                        .and_then(|s| self.world_quad(s))
                        .map(quad_centre);
                    let edge = self
                        .world_quad(link.from)
                        .and_then(|q| stub_edge(q, frame))
                        // Edge 1 runs from the top-right corner down: the right.
                        .unwrap_or(1);
                    let (a, out) = screen_edge(from, edge);
                    let b = a + out * STUB;
                    let (ink, warning) = match doc.get(link.to) {
                        None => (color::error(), Some(b + out * 11.0)),
                        Some(_) => (blue, None),
                    };
                    (ink, vec![a, b], warning)
                }
            };
            drawn.push((link, ink, pts, warning));
        }
        let pointer = ui.ctx().pointer_latest_pos();
        let hot = canvas_pointer(ui)
            .filter(|p| self.connector_live(*p, rect, ppp))
            .and_then(|p| {
                drawn
                    .iter()
                    .enumerate()
                    .map(|(i, (_, _, pts, _))| (i, polyline_distance(pts, p)))
                    .filter(|(_, d)| *d <= LINK_PICK)
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(i, _)| i)
            });
        let order = (0..drawn.len()).filter(|i| Some(*i) != hot).chain(hot);
        for i in order {
            let (link, ink, pts, warning) = &drawn[i];
            let lit = Some(i) == hot;
            // Under the pointer: the selection's full blue, a step heavier.
            let (ink, w) = match lit {
                true if *ink != color::error() => (color::SELECT, LINK_HOT_W),
                true => (*ink, LINK_HOT_W),
                false => (*ink, LINK_W),
            };
            if let Some(at) = warning {
                painter.text(
                    *at,
                    egui::Align2::CENTER_CENTER,
                    icon::WARNING,
                    theme::icon_font(12.0),
                    ink,
                );
            }
            paint_link(painter, rect, pts.clone(), link.line, ink, w);
            // A dot where it leaves, so every connector has a starting point.
            if let Some(a) = pts.first() {
                painter.circle(*a, KNOB_R, color::POINT, egui::Stroke::new(1.5, ink));
            }
        }
        self.proto.hits.link_hot.set(hot.map(|i| drawn[i].0.at));
        *self.proto.hits.links_drawn.borrow_mut() = drawn
            .into_iter()
            .map(|(link, _, pts, _)| (link.at, pts))
            .collect();
        // The link being pulled, from the dot it left, and the screen it would land on.
        let pulled = match self.doc_now.drag {
            Drag::Link { from, edge } => Some((from, edge)),
            _ => None,
        };
        if let Some((from, edge)) = pulled
            && let Some(p) = pointer
            && let Some(q) = self.selection_quad(from, rect, ppp)
        {
            let (at, out) = screen_edge(q, edge);
            let (b, out_b, target) = self.pulled_end(from, edge, p, rect, ppp);
            if let Some(t) = target {
                painter.add(egui::Shape::closed_line(
                    t.to_vec(),
                    egui::Stroke::new(2.0, color::SELECT),
                ));
            }
            paint_link(
                painter,
                rect,
                curve(at, out, b, out_b),
                LinkLine::Solid,
                color::SELECT,
                LINK_W,
            );
        }
        // The dots near the pointer, filled where it would take one or one is
        // pulled, as a shape's dragged corner dot is.
        let hot =
            pulled.or_else(|| canvas_pointer(ui).and_then(|p| self.link_knob_at(p, rect, ppp)));
        for id in self.knob_layers() {
            let Some(q) = self.selection_quad(id, rect, ppp) else {
                continue;
            };
            for (edge, at, _) in knob_dots(q) {
                let near = pointer.is_some_and(|p| edge_distance(q, edge, p) <= KNOB_REVEAL);
                if hot == Some((id, edge)) {
                    crate::overlays::paint::paint_dot_handle(painter, at, KNOB_HOT_R, true);
                } else if near {
                    crate::overlays::paint::paint_dot_handle(painter, at, KNOB_R, false);
                }
            }
        }
    }

    /// How far past frame `id`'s name tag its connector's dot reaches: in
    /// prototype mode, while one of its own *After delay* links leaves from the
    /// tag; zero otherwise. What else hangs after the tag (an annotation's mark)
    /// starts beyond it.
    pub(crate) fn tag_dot_reach(&self, id: NodeId) -> f32 {
        if !self.prototype_mode() {
            return 0.0;
        }
        // Only the frame's own links can leave from its tag: no page walk.
        let mut own = Vec::new();
        links_from(&self.session.doc, id, &mut own);
        let from_tag = own.iter().any(|l| self.leaves_from_tag(l));
        match from_tag {
            // The dot's ring is 1.5 wide, half of it outside its radius.
            true => TAG_DOT_GAP + KNOB_R + 1.0,
            false => 0.0,
        }
    }

    /// Whether `link` is a top-level frame's own *After delay*, which leaves
    /// from the frame's name tag rather than an edge.
    pub(super) fn leaves_from_tag(&self, link: &Link) -> bool {
        let doc = &self.session.doc;
        let Some(n) = doc.get(link.from) else {
            return false;
        };
        n.parent() == Some(self.session.page)
            && is_frame(doc, link.from)
            && n.reactions()
                .iter()
                .any(|r| r.id == link.at.reaction && matches!(r.trigger, Trigger::After { .. }))
    }

    /// When `link` goes back across the page, to a frame whose middle lies left
    /// of the frame it leaves, the screen y its arch crests at: [`BACK_RISE`]
    /// above the higher of the two frames' tops.
    pub(super) fn goes_back(&self, link: &Link, rect: egui::Rect, ppp: f32) -> Option<f32> {
        let doc = &self.session.doc;
        let frame = screen_of(doc, link.from)?;
        let target = screen_of(doc, link.to).unwrap_or(link.to);
        if frame == target {
            return None;
        }
        let (fq, tq) = (self.world_quad(frame)?, self.world_quad(target)?);
        let left = fq.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        if quad_centre(tq).x >= left {
            return None;
        }
        let (fs, ts) = (
            self.selection_quad(frame, rect, ppp)?,
            self.selection_quad(link.to, rect, ppp)?,
        );
        let top = fs
            .iter()
            .chain(ts.iter())
            .map(|p| p.y)
            .fold(f32::INFINITY, f32::min);
        Some(top - BACK_RISE)
    }

    /// Where a link pulled from `from`'s `edge` ends with the pointer at `p`,
    /// and the direction it arrives against: over a screen it would land on,
    /// snapped to that screen's edge facing the pulled dot for as long as the
    /// pointer stays inside it (with the screen's quad, to ring); elsewhere,
    /// the pointer itself.
    pub(super) fn pulled_end(
        &self,
        from: NodeId,
        edge: usize,
        p: egui::Pos2,
        rect: egui::Rect,
        ppp: f32,
    ) -> (egui::Pos2, egui::Vec2, Option<[egui::Pos2; 4]>) {
        let world = self.to_world(p, rect, ppp);
        let snapped = self.link_target(from, world).and_then(|t| {
            let start = edge_mid(self.world_quad(from)?, edge);
            let e = facing_edge(self.world_quad(t)?, |mid| start - mid)?;
            Some((self.selection_quad(t, rect, ppp)?, e))
        });
        match snapped {
            Some((t, e)) => {
                let (b, out_b) = screen_edge(t, e);
                (b, out_b, Some(t))
            }
            None => (p, egui::Vec2::ZERO, None),
        }
    }

    /// `id`'s box in world space, through the preview so it tracks a gesture.
    pub(super) fn world_quad(&self, id: NodeId) -> Option<WorldQuad> {
        let local = self.session.preview_local_box(id)?;
        let world = self.session.preview_world_transform(id)?;
        Some(
            [
                // `local_quad`'s corners, in its order.
                (local.min_x(), local.min_y()),
                (local.max_x(), local.min_y()),
                (local.max_x(), local.max_y()),
                (local.min_x(), local.max_y()),
            ]
            .map(|(x, y)| world * mastik_core::kurbo::Point::new(x, y)),
        )
    }

    /// The screen a link from `from` dropped at `world` goes to: the top-level
    /// frame under it, unless that is the frame `from` is in.
    pub(super) fn link_target(
        &self,
        from: NodeId,
        world: mastik_core::kurbo::Point,
    ) -> Option<NodeId> {
        let doc = &self.session.doc;
        let under = self.frame_at_world(world)?;
        let screen = screen_of(doc, under)?;
        (screen_of(doc, from) != Some(screen) && screen != from).then_some(screen)
    }

    /// A link dot's drop: one *Navigate to* the screen under the pointer, with
    /// the page's default transition, as one step.
    pub(crate) fn drop_link(&mut self, from: NodeId, world: mastik_core::kurbo::Point) {
        let Some(to) = self.link_target(from, world) else {
            self.session
                .info("Drop the link on another frame to link to it");
            return;
        };
        let session = &mut self.session;
        let (list, at, moved) = with_link(&session.doc, from, to, &mut || session.ids.mint_item());
        let target = name(&self.session.doc, to);
        let label = if moved {
            "Change action"
        } else {
            "Add interaction"
        };
        self.write_reactions(from, list, label, icon::INTERACTION);
        // Open where it can be set further, and pick its block, as a click on
        // a connector does.
        if self.session.doc.get(from).is_some_and(|n| {
            n.reactions()
                .iter()
                .any(|r| r.id == at.reaction && find(&r.actions, at.action).is_some())
        }) {
            self.popovers.action = Some(at);
            self.proto.block = Some((from, at.reaction));
        }
        self.session.info(format!("Linked to “{target}”"));
    }
}
