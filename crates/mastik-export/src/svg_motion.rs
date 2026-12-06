//! An animated SVG (`ExportSpec::motion`): the timelines a file's layers are
//! keyed on, played by CSS inside it, so it moves wherever it is shown,
//! `<img>` included, with no script.
//!
//! The keyframes, the clock and the reduced-motion wrap are code export's
//! (`code::motion`); this module only places them. Each keyed layer's
//! markup is wrapped in a `<g>` of its own class, which runs its animations and
//! carries its pose: the offsets, turn and scale as a CSS `transform` about its
//! pivot, as `motion::compose` orders them, then its opacity and visibility.
//! The animated custom properties are registered to inherit, so the paints
//! inside the group read their colour, width and trim from it; a gradient's
//! stops, which sit in `<defs>`, wear the class themselves. Outside an
//! animation every property holds its design value, so at rest, and under
//! reduced motion, the file draws the still picture.

use crate::code::css;
use crate::code::dom::Element;
use crate::code::motion::{self as cm, Anim, Motion, Reads};
use crate::svg::fmt;
use mastik_core::SvgStrokes as ExportStrokes;
use mastik_core::kurbo::{Affine, Point};
use mastik_core::motion::{Property, Timeline, Track};
use mastik_core::{Brush, Document, Keyed, Node, NodeId, Resolved, component};
use std::collections::HashMap;

/// What an animated file writes beyond the still one.
#[derive(Default)]
pub(crate) struct Plan {
    layers: HashMap<NodeId, Layer>,
    /// The `<style>` body: the registrations, the animations under the
    /// reduced-motion wrap, and the keyframes.
    pub css: String,
    /// Each keyed property the file holds still, as `Layer: property`.
    pub left_out: Vec<String>,
    /// The strokes whose trim a track keys, written as a dash pattern.
    pub trims: Vec<(NodeId, usize)>,
}

/// One keyed layer's part in the file.
pub(crate) struct Layer {
    /// Its group's class, which names its rule and its keyframes.
    class: String,
    /// The offset, turn and scale variables its transform reads, per property,
    /// the timeline around a root keyed by both owners first.
    moves: Vec<(Property, &'static str)>,
    /// Its opacity as designed and the variables multiplying to it, when a
    /// track keys it: its markup is then drawn opaque, the group carrying it.
    opacity: Option<(f32, Vec<&'static str>)>,
    /// Whether it is shown at its design time, when a track keys visibility.
    visible: Option<bool>,
    /// The variable each keyed paint slot (`fill-0`, `stroke-1`) reads.
    paints: Vec<(String, &'static str)>,
    /// The stroke whose keyed width it reads, by index among its strokes.
    width: Option<(usize, &'static str)>,
    /// The gradient stops whose colour it keys: fill slot, stop, variable.
    stops: Vec<(String, usize, &'static str)>,
    /// The variable each keyed fill reads, named once over both owners'
    /// tracks so two fills never share one.
    fill_names: Vec<(mastik_core::ItemId, &'static str)>,
    /// Each absolute variable's design value, set on the group.
    values: Vec<(&'static str, String)>,
    /// The point in its own space it turns and scales about.
    pivot: Point,
}

/// The layers under `origins` a timeline plays, and why any keyed property
/// is left out. `strokes` is the spec's: an outlined stroke has no width.
pub(crate) fn plan(
    doc: &Document,
    res: &Resolved,
    origins: &[NodeId],
    current_color: bool,
    strokes: ExportStrokes,
) -> Plan {
    let mut out = Plan::default();
    let ids = mastik_core::build::subtree_nodes(doc, origins);
    let mut elements: Vec<Element> = Vec::new();
    for id in &ids {
        let Some(node) = doc.get(*id) else { continue };
        if node.tracks().is_empty() {
            continue;
        }
        let shown = shown_main(doc, *id);
        let scope = cm::scope(doc, node, shown);
        let name = node.name().to_string();
        let Some(screen) = scope.screen else {
            for t in node.tracks() {
                out.hold(&name, t.property);
            }
            continue;
        };
        let both = !scope.own.is_empty();
        let mut layer = Layer {
            class: format!("m{}", id.to_wire().replace(':', "_")),
            moves: Vec::new(),
            opacity: None,
            visible: None,
            paints: Vec::new(),
            width: None,
            stops: Vec::new(),
            fill_names: {
                let all: Vec<_> = scope.tracks.iter().chain(&scope.own).copied().collect();
                cm::fill_props(node, &all)
            },
            values: Vec::new(),
            pivot: mastik_core::geometry::pivot_point(
                node.pivot(),
                mastik_core::query::local_box(doc, res, *id)
                    .unwrap_or(mastik_core::kurbo::Rect::ZERO),
            ),
        };
        let owner = scope.main.unwrap_or(screen);
        let timeline = timeline_of(doc, owner);
        // An instance's inside plays its main on the instance's clock.
        let clock = match screen == owner {
            true => timeline.clock(),
            false => doc
                .get(screen)
                .map_or_else(|| timeline.clock(), |r| r.clock().over(&timeline)),
        };
        let held = clock.repeat == mastik_core::motion::Repeat::Hold;
        let late = match scope.main {
            Some(_) => cm::stagger_ms(doc, screen, held),
            None if component::instance_root(doc, *id) == Some(*id) => {
                cm::stagger_ms(doc, *id, false)
            }
            None => 0,
        };
        let mut around = Motion {
            length_ms: timeline.length_ms,
            clock: delayed(clock, late),
            anims: Vec::new(),
            reads: Reads::Fixed,
            wait_ms: 0,
            switch: None,
            beside: None,
            follows: Default::default(),
            layout: false,
        };
        let ctx = Ctx {
            doc,
            res,
            ids: &ids,
            node,
            current_color,
            strokes,
            shown,
        };
        around.anims = layer.anims(&ctx, &scope.tracks, &timeline, both, false, &mut out);
        let motion = match scope.own_main.filter(|_| both) {
            Some(main) => {
                let own = timeline_of(doc, main);
                let c = node.clock().over(&own);
                let held = c.repeat == mastik_core::motion::Repeat::Hold;
                Motion {
                    length_ms: own.length_ms,
                    clock: delayed(c, cm::stagger_ms(doc, *id, held)),
                    anims: layer.anims(&ctx, &scope.own, &own, false, true, &mut out),
                    reads: Reads::Fixed,
                    wait_ms: 0,
                    switch: None,
                    beside: (!around.anims.is_empty()).then(|| Box::new(around)),
                    follows: Default::default(),
                    layout: false,
                }
            }
            None => around,
        };
        if motion.anims.is_empty() && motion.beside.is_none() {
            continue;
        }
        // Two owners' opacities multiply; the design rides on the one around.
        if let Some((design, vars)) = &layer.opacity {
            let d = fmt(f64::from(*design));
            match vars.as_slice() {
                [only] => layer.values.push((only, d)),
                [first, rest @ ..] => {
                    layer.values.push((first, d));
                    for v in rest {
                        layer.values.push((v, "1".into()));
                    }
                }
                [] => {}
            }
        }
        let mut el = Element::new("g", layer.class.clone());
        el.motion = Some(Box::new(motion));
        elements.push(el);
        out.layers.insert(*id, layer);
    }
    out.css = cm::sheet(&elements, true, true);
    out
}

/// What [`Layer::anims`] reads besides the tracks.
struct Ctx<'a> {
    doc: &'a Document,
    res: &'a Resolved,
    ids: &'a [NodeId],
    node: &'a Node,
    current_color: bool,
    strokes: ExportStrokes,
    shown: Option<NodeId>,
}

impl Plan {
    /// The part the layer `id` plays, if a timeline moves it.
    pub(crate) fn layer(&self, id: NodeId) -> Option<&Layer> {
        self.layers.get(&id)
    }

    /// Whether anything in the file moves.
    pub(crate) fn moves(&self) -> bool {
        !self.layers.is_empty()
    }

    fn hold(&mut self, name: &str, property: Property) {
        let line = format!("{name}: {}", cm::property_word(property));
        if !self.left_out.contains(&line) {
            self.left_out.push(line);
        }
    }
}

impl Layer {
    /// One owner's `tracks` as animations over `timeline`, through the `--p-*`
    /// properties when `around` (the timeline around a root keyed by both
    /// owners), and what each reads recorded on the layer. `main_side` marks
    /// such a root's own tracks, on its main's timeline.
    fn anims(
        &mut self,
        ctx: &Ctx,
        tracks: &[&Keyed<Track>],
        timeline: &Timeline,
        around: bool,
        main_side: bool,
        out: &mut Plan,
    ) -> Vec<Anim> {
        let (doc, node) = (ctx.doc, ctx.node);
        let name = node.name().to_string();
        // A picture has no scroll: a timeline following one holds the design.
        if !timeline.drive.is_time() {
            for t in tracks {
                out.hold(&name, t.property);
            }
            return Vec::new();
        }
        let paint = node.paint();
        let first_stroke = paint
            .strokes
            .iter()
            .position(|s| s.visible && s.width > 0.0);
        // A stroke the file writes as filled ink has no width or dash to animate.
        let kind = ctx.res.used_kind_of(node);
        let outlined = |i: usize| {
            paint.strokes[i].two_caps() || paint.strokes[i].drawn_profile(kind).is_some()
        };
        let fill_names = self.fill_names.clone();
        let mut anims = Vec::new();
        for t in tracks {
            let property = t.property;
            let var: Option<&'static str> = match property {
                p if p.combines() => {
                    let v = match around {
                        true => cm::parent_property(p),
                        false => cm::custom_property(p),
                    };
                    if let Some(v) = v {
                        match p {
                            Property::Opacity => {
                                let design = doc.drawn_opacity(node.id());
                                self.opacity
                                    .get_or_insert_with(|| (design, Vec::new()))
                                    .1
                                    .push(v);
                            }
                            _ => {
                                self.moves.push((p, v));
                                // The variables inherit: outside its run the
                                // layer reads its own neutral, never a keyed
                                // ancestor's live offset.
                                let neutral =
                                    mastik_core::motion::Value::Number(p.neutral().unwrap_or(0.0));
                                self.values.push((v, cm::css_value(p, neutral)));
                            }
                        }
                    }
                    v
                }
                Property::Visible => {
                    // Hidden at the design where an ancestor folded in hides it.
                    let (_, folded, apart) = visibility_within(ctx, t, main_side);
                    if let Some(a) = apart.and_then(|a| doc.get(a)) {
                        let line = format!(
                            "{name}: visibility, shown while “{}” around it is hidden, \
                             which plays on another clock",
                            a.name()
                        );
                        if !out.left_out.contains(&line) {
                            out.left_out.push(line);
                        }
                    }
                    let shown = doc.shown(node.id()) && folded.iter().all(|n| doc.shown(*n));
                    self.visible = Some(shown);
                    let design = match shown {
                        true => "visible",
                        false => "hidden",
                    };
                    self.values.push(("--m-vis", design.into()));
                    Some("--m-vis")
                }
                Property::Fill(item) if !ctx.current_color => {
                    let at = paint.fills.iter().position(|f| f.id == item);
                    let solid = at.and_then(|i| match paint.fills[i].brush.drawn() {
                        Brush::Solid(c) if paint.fills[i].visible => Some((i, *c)),
                        _ => None,
                    });
                    let named = fill_names.iter().find(|(i, _)| *i == item);
                    match (solid, named) {
                        (Some((i, c)), Some((_, v))) => {
                            self.paints.push((format!("fill-{i}"), v));
                            self.values.push((v, css::color(c, 1.0)));
                            Some(*v)
                        }
                        _ => None,
                    }
                }
                Property::StrokeColor(item) if !ctx.current_color => {
                    let i = first_stroke.filter(|i| paint.strokes[*i].id == item);
                    match i.map(|i| (i, paint.strokes[i].brush.drawn())) {
                        Some((i, Brush::Solid(c))) => {
                            self.paints
                                .push((format!("stroke-{i}"), "--m-stroke-color"));
                            self.values.push(("--m-stroke-color", css::color(*c, 1.0)));
                            Some("--m-stroke-color")
                        }
                        _ => None,
                    }
                }
                Property::StrokeWidth(item) if ctx.strokes == ExportStrokes::Keep => {
                    let first = first_stroke.filter(|i| paint.strokes[*i].id == item);
                    match first.filter(|i| !outlined(*i)) {
                        Some(i) => {
                            self.width = Some((i, "--m-stroke-width"));
                            self.values
                                .push(("--m-stroke-width", css::px(paint.strokes[i].width)));
                            Some("--m-stroke-width")
                        }
                        None => None,
                    }
                }
                Property::TrimStart(item) | Property::TrimEnd(item)
                    if ctx.strokes == ExportStrokes::Keep =>
                {
                    // Code export's rule for a trim written as a dash pattern.
                    let first = first_stroke.filter(|i| paint.strokes[*i].id == item);
                    let writable = cm::trim_blocker(ctx.res, node, item).is_none();
                    match first.filter(|i| writable && !outlined(*i)) {
                        Some(i) => {
                            if !out.trims.contains(&(node.id(), i)) {
                                out.trims.push((node.id(), i));
                            }
                            // Both ends' designs, whichever is keyed: a
                            // registered end never falls back to the dash's.
                            let s = &paint.strokes[i];
                            for (v, design) in [
                                ("--m-trim-start", s.trim.start),
                                ("--m-trim-end", s.trim.end),
                            ] {
                                if !self.values.iter().any(|(n, _)| *n == v) {
                                    self.values.push((v, fmt(design)));
                                }
                            }
                            Some(match property {
                                Property::TrimStart(_) => "--m-trim-start",
                                _ => "--m-trim-end",
                            })
                        }
                        None => None,
                    }
                }
                Property::StopColor { fill, stop } => {
                    let at = paint.fills.iter().position(|f| f.id == fill);
                    let ramp = at.and_then(|i| match paint.fills[i].brush.drawn() {
                        Brush::Gradient(g) if paint.fills[i].visible => Some((i, g)),
                        _ => None,
                    });
                    match ramp {
                        Some((i, g)) if stop_drawn(g, usize::from(stop)) => {
                            // Numbered across both owners' calls, as the fills are.
                            match STOP_PROPS.get(self.stops.len()) {
                                Some(v) => {
                                    let c = g.gradient.stops[usize::from(stop)]
                                        .color
                                        .to_alpha_color::<mastik_core::peniko::color::Srgb>();
                                    self.stops.push((format!("fill-{i}"), usize::from(stop), v));
                                    self.values.push((v, css::color(c, 1.0)));
                                    Some(*v)
                                }
                                None => None,
                            }
                        }
                        _ => None,
                    }
                }
                _ => None,
            };
            let Some(var) = var else {
                out.hold(&name, property);
                continue;
            };
            // A visibility track is hidden too wherever an ancestor's hides it.
            let folded = match property {
                Property::Visible => visibility_within(ctx, t, main_side).0,
                _ => None,
            };
            let track = folded.as_ref().unwrap_or(&t.value);
            let mut notes = Vec::new();
            let frames = cm::keyframes(track, var, timeline.length_ms, &mut notes);
            anims.push(Anim {
                suffix: cm::suffix(var),
                property: var,
                frames,
            });
        }
        anims
    }

    /// The group that wraps the layer's markup, opened, in a parent space
    /// `outer` maps into the file's, the layer's own transform `local`. Its
    /// keyed opacity goes elsewhere when `blended`, onto the blend wrapper
    /// ([`Self::opacity`]).
    pub(crate) fn open(&self, outer: Affine, local: Affine, blended: bool) -> String {
        let mut style: Vec<String> = Vec::new();
        if let Some(t) = self.transform(outer, local) {
            style.push("transform-box:view-box".into());
            style.push("transform-origin:0 0".into());
            style.push(format!("transform:{t}"));
        }
        let mut attrs = String::new();
        if let Some((s, a)) = self.opacity().filter(|_| !blended) {
            style.push(s);
            attrs.push_str(&a);
        }
        if let Some(shown) = self.visible {
            style.push("visibility:var(--m-vis)".into());
            if !shown {
                attrs.push_str(r#" visibility="hidden""#);
            }
        }
        for (v, value) in &self.values {
            style.push(format!("{v}:{value}"));
        }
        format!(
            r#"<g class="{}"{attrs} style="{}">"#,
            self.class,
            style.join(";")
        )
    }

    /// The CSS transform of the pose in the group's space: the layer's offsets,
    /// then its turn and its scale along its own axes about its pivot, as
    /// `motion::compose` lays them over the design; `None` when nothing moves it.
    fn transform(&self, outer: Affine, local: Affine) -> Option<String> {
        if self.moves.is_empty() {
            return None;
        }
        let vars = |p: Property| -> Vec<&str> {
            self.moves
                .iter()
                .filter(|(q, _)| *q == p)
                .map(|(_, v)| *v)
                .collect()
        };
        let sum = |vs: Vec<&str>, unit: &str| match vs.as_slice() {
            [] => format!("0{unit}"),
            [one] => format!("var({one})"),
            many => format!(
                "calc({})",
                many.iter()
                    .map(|v| format!("var({v})"))
                    .collect::<Vec<_>>()
                    .join(" + ")
            ),
        };
        let mut parts: Vec<String> = Vec::new();
        let plain_outer = outer == Affine::IDENTITY;
        if !plain_outer {
            parts.push(matrix(outer));
        }
        let (x, y) = (vars(Property::X), vars(Property::Y));
        if !x.is_empty() || !y.is_empty() {
            parts.push(format!("translate({}, {})", sum(x, "px"), sum(y, "px")));
        }
        let r = vars(Property::Rotation);
        let (sx, sy) = (vars(Property::ScaleX), vars(Property::ScaleY));
        if !r.is_empty() || !sx.is_empty() || !sy.is_empty() {
            let at = local * self.pivot;
            parts.push(format!("translate({}px, {}px)", exact(at.x), exact(at.y)));
            if !r.is_empty() {
                parts.push(format!("rotate({})", sum(r, "deg")));
            }
            if !sx.is_empty() || !sy.is_empty() {
                let degrees = mastik_core::build::Orientation::of(local)
                    .angle
                    .to_degrees();
                let turned = exact(degrees) != "0";
                if turned {
                    parts.push(format!("rotate({}deg)", exact(degrees)));
                }
                parts.push(format!("scale({}, {})", product(&sx), product(&sy)));
                if turned {
                    parts.push(format!("rotate({}deg)", exact(-degrees)));
                }
            }
            parts.push(format!("translate({}px, {}px)", exact(-at.x), exact(-at.y)));
        }
        if !plain_outer {
            parts.push(matrix(outer.inverse()));
        }
        Some(parts.join(" "))
    }

    /// Whether a track keys the layer's opacity, which its markup then leaves
    /// to the group.
    pub(crate) fn keys_opacity(&self) -> bool {
        self.opacity.is_some()
    }

    /// The keyed opacity as a style declaration and its design as an
    /// attribute (empty at 1). A blended layer wears it on its blend wrapper:
    /// an SVG group below opacity 1 is isolated, so on the motion group outside
    /// it the blend would mix with nothing.
    pub(crate) fn opacity(&self) -> Option<(String, String)> {
        let (design, vars) = self.opacity.as_ref()?;
        let attr = match *design < 1.0 {
            true => format!(r#" opacity="{}""#, fmt(f64::from(*design))),
            false => String::new(),
        };
        Some((format!("opacity:{}", product(vars)), attr))
    }

    /// Whether the layer is written hidden, a track showing it later.
    pub(crate) fn hidden(&self) -> bool {
        self.visible == Some(false)
    }

    /// The declarations a paint in `slot` (`fill-0`, `stroke-1`) written as
    /// `attr` takes from its variable, the alpha riding the colour.
    pub(crate) fn paint_style(&self, attr: &str, slot: &str) -> Option<String> {
        let (_, v) = self.paints.iter().find(|(s, _)| s == slot)?;
        Some(format!("{attr}:var({v});{attr}-opacity:1"))
    }

    /// The width declaration stroke `index`, written `factor` times its own
    /// width, takes from its variable.
    pub(crate) fn width_style(&self, index: usize, factor: f64) -> Option<String> {
        let (i, v) = self.width?;
        (i == index).then(|| match fmt(factor).as_str() {
            "1" => format!("stroke-width:var({v})"),
            f => format!("stroke-width:calc(var({v}) * {f})"),
        })
    }

    /// The class and style stop `stop` of the gradient in fill `slot` wears,
    /// when a track keys its colour: the class runs the layer's animations on
    /// the stop, which sits in `<defs>`, outside the group.
    pub(crate) fn stop_attrs(&self, slot: &str, stop: usize) -> Option<String> {
        let (_, _, v) = self
            .stops
            .iter()
            .find(|(s, at, _)| s == slot && *at == stop)?;
        let design = self
            .values
            .iter()
            .find(|(n, _)| n == v)
            .map(|(_, d)| d.as_str())
            .unwrap_or("transparent");
        Some(format!(
            r#" class="{}" style="{v}:{design};stop-color:var({v});stop-opacity:1""#,
            self.class
        ))
    }
}

/// The custom properties stop colour tracks animate, as code export names them.
const STOP_PROPS: [&str; 8] = [
    "--m-stop-color",
    "--m-stop-color-2",
    "--m-stop-color-3",
    "--m-stop-color-4",
    "--m-stop-color-5",
    "--m-stop-color-6",
    "--m-stop-color-7",
    "--m-stop-color-8",
];

/// Whether stop `stop` of `g` is written as its own `<stop>`: a ramp mixed
/// in sRGB, which the file writes stop for stop, and no sweep, which is
/// written as wedges.
fn stop_drawn(g: &mastik_core::GradientBrush, stop: usize) -> bool {
    let mut ramp = g.gradient.clone();
    mastik_core::image::mix_in_srgb(&mut ramp);
    stop < g.gradient.stops.len()
        && ramp.stops.len() == g.gradient.stops.len()
        && !matches!(g.gradient.kind, mastik_core::peniko::GradientKind::Sweep(_))
}

/// `vars` multiplied, each a factor.
fn product(vars: &[&str]) -> String {
    match vars {
        [] => "1".into(),
        [one] => format!("var({one})"),
        many => format!(
            "calc({})",
            many.iter()
                .map(|v| format!("var({v})"))
                .collect::<Vec<_>>()
                .join(" * ")
        ),
    }
}

fn matrix(a: Affine) -> String {
    let c = crate::svg::fmt_matrix(a);
    format!(
        "matrix({}, {}, {}, {}, {}, {})",
        c[0], c[1], c[2], c[3], c[4], c[5]
    )
}

/// A transform's number at four places whatever the file's precision: the
/// pivot and the design turn are undone again inside the same transform, so
/// rounding them would leave the pose off its pivot.
fn exact(v: f64) -> String {
    crate::svg::fmt_places(v, 4)
}

/// `clock` started `late_ms` later.
fn delayed(mut clock: mastik_core::motion::Clock, late_ms: i64) -> mastik_core::motion::Clock {
    clock.delay_ms = (i64::from(clock.delay_ms) + late_ms)
        .clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    clock
}

/// The timeline `owner` holds, or a new one's settings.
fn timeline_of(doc: &Document, owner: NodeId) -> Timeline {
    doc.get(owner)
        .and_then(Node::timeline)
        .copied()
        .filter(|t| t.check().is_ok())
        .unwrap_or_default()
}

/// The main the layer `id` sits in, itself included, whose timeline plays
/// when the file is drawn from inside it.
fn shown_main(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut at = Some(id);
    while let Some(n) = at.and_then(|a| doc.get(a)) {
        if n.component() {
            return Some(n.id());
        }
        at = n.parent();
    }
    None
}

/// `own`, the layer's visibility track, folded with those of its ancestors in
/// the file on the same timeline, since a group's `visibility` would show
/// through a hidden ancestor's; `None` with none folded. Also the ancestors
/// folded in, whose design hides the layer's too, and the first ancestor
/// keying visibility on another clock, which the file cannot fold. A root's
/// `main_side` track plays on its own clock, which no ancestor shares.
fn visibility_within(
    ctx: &Ctx,
    own: &Keyed<Track>,
    main_side: bool,
) -> (Option<Track>, Vec<NodeId>, Option<NodeId>) {
    let doc = ctx.doc;
    let scope = cm::scope(doc, ctx.node, ctx.shown);
    let late = mastik_core::list::stagger_of(doc, ctx.node.id());
    let mut folded: Vec<&Track> = vec![&own.value];
    let mut nodes = Vec::new();
    let mut apart = None;
    let mut at = ctx.node.parent().filter(|p| ctx.ids.contains(p));
    while let Some(n) = at.and_then(|a| doc.get(a)) {
        if n.tracks().iter().any(|t| t.property == Property::Visible) {
            let theirs = cm::scope(doc, n, ctx.shown);
            // The instance root whose clock the layer plays on keys that clock
            // on its main's side, the stagger already on it; what the root
            // takes from the timeline around it plays apart.
            let clock_root = scope.screen == Some(n.id());
            let beside = clock_root && theirs.screen != Some(n.id());
            let same = !main_side
                && (clock_root
                    || (theirs.screen == scope.screen
                        && theirs.main == scope.main
                        && mastik_core::list::stagger_of(doc, n.id()) == late));
            let tracks = if beside { &theirs.own } else { &theirs.tracks };
            if beside
                && theirs
                    .tracks
                    .iter()
                    .any(|t| t.property == Property::Visible)
            {
                apart.get_or_insert(n.id());
            }
            match tracks.iter().find(|t| t.property == Property::Visible) {
                Some(t) if same => {
                    folded.push(&t.value);
                    nodes.push(n.id());
                }
                _ => {
                    apart.get_or_insert(n.id());
                }
            }
        }
        at = n.parent().filter(|p| ctx.ids.contains(p));
    }
    (
        (folded.len() > 1).then(|| cm::all_shown(&folded)),
        nodes,
        apart,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use mastik_core::kurbo::Vec2;
    use mastik_core::motion::{Pose, compose};

    /// One CSS number, its unit dropped: degrees turn into radians.
    fn number(s: &str) -> f64 {
        let s = s.trim();
        if let Some(inner) = s.strip_prefix("calc(").and_then(|r| r.strip_suffix(')')) {
            if inner.contains(" * ") {
                return inner.split(" * ").map(number).product();
            }
            return inner.split(" + ").map(number).sum();
        }
        match s.strip_suffix("deg") {
            Some(d) => d.parse::<f64>().unwrap().to_radians(),
            None => s.trim_end_matches("px").parse().unwrap(),
        }
    }

    /// The matrix a CSS transform list draws, read left to right.
    fn evaluate(css: &str) -> Affine {
        let mut m = Affine::IDENTITY;
        let mut rest = css.trim();
        while !rest.is_empty() {
            let open = rest.find('(').unwrap();
            let name = &rest[..open];
            let mut depth = 0;
            let mut close = open;
            for (i, ch) in rest[open..].char_indices() {
                match ch {
                    '(' => depth += 1,
                    ')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = open + i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let args: Vec<f64> = split_args(&rest[open + 1..close])
                .iter()
                .map(|a| number(a))
                .collect();
            m *= match name {
                "translate" => Affine::translate((args[0], args[1])),
                "rotate" => Affine::rotate(args[0]),
                "scale" => Affine::scale_non_uniform(args[0], args[1]),
                "matrix" => Affine::new([args[0], args[1], args[2], args[3], args[4], args[5]]),
                other => panic!("unexpected {other}"),
            };
            rest = rest[close + 1..].trim();
        }
        m
    }

    /// `s` split at its top-level commas.
    fn split_args(s: &str) -> Vec<String> {
        let (mut out, mut cur, mut depth) = (Vec::new(), String::new(), 0);
        for ch in s.chars() {
            match ch {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth == 0 => {
                    out.push(std::mem::take(&mut cur));
                    continue;
                }
                _ => {}
            }
            cur.push(ch);
        }
        out.push(cur);
        out
    }

    fn layer(moves: Vec<(Property, &'static str)>, pivot: Point) -> Layer {
        Layer {
            class: "m1".into(),
            moves,
            opacity: None,
            visible: None,
            paints: Vec::new(),
            width: None,
            stops: Vec::new(),
            fill_names: Vec::new(),
            values: Vec::new(),
            pivot,
        }
    }

    fn close(a: Affine, b: Affine) -> bool {
        a.as_coeffs()
            .iter()
            .zip(b.as_coeffs())
            .all(|(x, y)| (x - y).abs() < 1e-3)
    }

    /// The group's transform, its variables at a pose, laid over the element's
    /// own placement, is `motion::compose`'s: offsets in the parent's space,
    /// the turn and the scale along the layer's own axes about its pivot, a
    /// skewed, flipped layer under a turned parent included.
    /// flip: `Layer::transform` without the design turn around its `scale` →
    /// fails at the assertion.
    #[test]
    fn the_group_transform_is_the_composed_pose() {
        let local = Affine::translate((120.0, 64.0))
            * Affine::rotate(0.4)
            * mastik_core::build::skew_x(0.3)
            * Affine::FLIP_X;
        let outer = Affine::translate((-30.0, 12.0)) * Affine::rotate(-0.25);
        let pivot = Point::new(15.0, 8.0);
        let pose = Pose {
            offset: Vec2::new(7.0, -3.0),
            rotation: 385.0,
            scale: Vec2::new(1.5, 0.8),
            ..Pose::default()
        };
        let l = layer(
            vec![
                (Property::X, "--m-x"),
                (Property::Y, "--m-y"),
                (Property::Rotation, "--m-r"),
                (Property::ScaleX, "--m-sx"),
                (Property::ScaleY, "--m-sy"),
            ],
            pivot,
        );
        let css = l
            .transform(outer, local)
            .unwrap()
            .replace("var(--m-x)", "7px")
            .replace("var(--m-y)", "-3px")
            .replace("var(--m-r)", "385deg")
            .replace("var(--m-sx)", "1.5")
            .replace("var(--m-sy)", "0.8");
        let drawn = evaluate(&css) * outer * local;
        let want = outer * compose(local, pivot, &pose);
        assert!(close(drawn, want), "{css}");
    }

    /// Two owners' offsets add and their scales multiply in one group, as
    /// `Pose::combine` composes them.
    #[test]
    fn two_owners_add_and_multiply() {
        let local = Affine::translate((10.0, 20.0)) * Affine::rotate(0.7);
        let pivot = Point::new(4.0, 2.0);
        let l = layer(
            vec![
                (Property::X, "--p-x"),
                (Property::X, "--m-x"),
                (Property::ScaleX, "--p-sx"),
                (Property::ScaleX, "--m-sx"),
            ],
            pivot,
        );
        let css = l
            .transform(Affine::IDENTITY, local)
            .unwrap()
            .replace("var(--p-x)", "5px")
            .replace("var(--m-x)", "2px")
            .replace("var(--p-sx)", "2")
            .replace("var(--m-sx)", "1.5");
        let a = Pose {
            offset: Vec2::new(5.0, 0.0),
            scale: Vec2::new(2.0, 1.0),
            ..Pose::default()
        };
        let b = Pose {
            offset: Vec2::new(2.0, 0.0),
            scale: Vec2::new(1.5, 1.0),
            ..Pose::default()
        };
        let want = compose(local, pivot, &a.combine(&b));
        assert!(close(evaluate(&css) * local, want), "{css}");
    }
}
