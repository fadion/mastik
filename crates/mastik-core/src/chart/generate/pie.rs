//! Pie and donut charts: the slices, their wedges and their labels.

use super::*;

/// The name a pie's folded small slices go by.
const OTHER: &str = "Other";

/// A pie's slices: the first series' values by category, a negative left out
/// and said, a zero left out, sorted if asked, and those under *Group small
/// slices*' share folded into *Other* while at least one slice stays out of
/// it. Colours run through the palette by category.
pub(super) fn pie_slices(chart: &Chart, data: &mut Data) -> Vec<Slice> {
    let o = &chart.options.slices;
    let colours = palette(chart.options.palette, chart.drawn_dark());
    let Some(s) = data.series.first() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut left = Vec::new();
    for (c, v) in s.values.iter().enumerate() {
        let Some(v) = v else { continue };
        if *v < 0.0 {
            left.push(format!(
                "{}, {}: a pie cannot draw a negative value",
                s.name, data.categories[c]
            ));
            continue;
        }
        if *v == 0.0 {
            continue;
        }
        let name = data.categories[c].clone();
        // A repeated name takes its first slice's place, the one the card lists.
        let place = out
            .iter()
            .find(|s: &&Slice| s.name == name)
            .map_or(c, |s| s.index as usize);
        out.push(Slice {
            index: c as u32,
            fill: named_fill(chart, &name).unwrap_or_else(|| place_fill(chart, place)),
            name,
            value: *v,
        });
    }
    data.left_out.extend(left);
    // Stable, so ties keep table order.
    match o.order {
        super::Order::Table => {}
        super::Order::Descending => out.sort_by(|a, b| b.value.total_cmp(&a.value)),
        super::Order::Ascending => out.sort_by(|a, b| a.value.total_cmp(&b.value)),
    }
    if let Some(below) = o.group_below {
        let total: f64 = out.iter().map(|s| s.value).sum();
        let small = |s: &Slice| total > 0.0 && s.value / total * 100.0 < below;
        let folded: f64 = out.iter().filter(|s| small(s)).map(|s| s.value).sum();
        let n_small = out.iter().filter(|s| small(s)).count();
        // Folding every slice would leave one, which draws as a progress ring.
        if n_small > 1 && n_small < out.len() {
            out.retain(|s| !small(s));
            // The last colour of the palette the slices draw from.
            let fill = match chart.options.palette_group.last() {
                Some(f) => f.clone(),
                None => rgb(*colours.last().expect("a palette has colours")),
            };
            out.push(Slice {
                index: super::MAX_ROWS as u32,
                name: OTHER.into(),
                value: folded,
                fill,
            });
        }
    }
    out
}

/// A pie or a donut: its slices in a square frame centred in the body, each a
/// wedge path pinned by its own box, and their labels inside or outside with a
/// leader line.
pub(super) fn pie(
    chart: &Chart,
    slices: &[Slice],
    body: Size,
    body_at: Point,
    row: bool,
    out: &mut Out,
) -> Result<(), Refusal> {
    let o = &chart.options;
    let so = &o.slices;
    let body_key = key(PartRole::Body, 0, 0);
    out.frame(
        body_key,
        None,
        "Body",
        Rect::from_origin_size(body_at, body),
        None,
        body_item(row),
    );
    let side = body.width.min(body.height).max(0.0);
    let frame = Rect::from_center_size(
        Rect::from_origin_size(Point::ZERO, body).center(),
        (side, side),
    );
    let pie_key = key(PartRole::PieFrame, 0, 0);
    // Centred at its own size: the pie keeps round as the body resizes.
    out.frame_pinned(
        pie_key,
        Some(body_key),
        "Pie",
        frame,
        None,
        LayoutItem::default(),
        centred(50.0, 50.0),
    );
    let outside = o.values.position != ValuePosition::Off && o.values.pie_outside;
    let centre = Point::new(side / 2.0, side / 2.0);
    // Room for labels outside: the widest, and a leader line's length.
    let labels: Vec<String> = slices.iter().map(|s| pie_label(chart, s, slices)).collect();
    let widest = labels
        .iter()
        .map(|l| out.text.measure(l, Role::Value).width())
        .fold(0.0, f64::max);
    let r = if outside {
        (side / 2.0 - widest - LEADER).max(side / 4.0)
    } else {
        side / 2.0
    };
    let hole = if so.donut {
        r * (so.hole / 100.0).clamp(0.0, 0.95)
    } else {
        0.0
    };
    // One slice of at most 100 is a progress ring: its share of 100, over a
    // track of what is left.
    let ring = slices.len() == 1 && slices[0].value <= 100.0;
    let total: f64 = if ring {
        100.0
    } else {
        slices.iter().map(|s| s.value).sum()
    };
    let series_key = key(PartRole::Series, 0, 0);
    out.frame_pinned(
        series_key,
        Some(pie_key),
        "Slices",
        Rect::from_origin_size(Point::ZERO, Size::new(side, side)),
        None,
        LayoutItem::default(),
        fill_insets(),
    );
    let pad = so.pad_angle.to_radians();
    let mut a = so.start_angle.to_radians() - std::f64::consts::FRAC_PI_2;
    if ring {
        out.path(
            key(PartRole::Track, 0, 0),
            series_key,
            "Track".into(),
            wedge(centre, r, hole, a, a + std::f64::consts::TAU),
            Size::new(side, side),
            fill(set(&o.value_axis.grid.colour)),
            Vec::new(),
            1.0,
        );
    }
    let mut mids = Vec::new();
    for (s, text) in slices.iter().zip(&labels) {
        let sweep = if total > 0.0 {
            s.value / total * std::f64::consts::TAU
        } else {
            0.0
        };
        let (a0, a1) = if slices.len() > 1 {
            (a + pad / 2.0, a + sweep - pad / 2.0)
        } else {
            (a, a + sweep)
        };
        let mid = a + sweep / 2.0;
        a += sweep;
        // A slice too thin to draw past its padding takes no label either, and
        // is said; a lone slice (a ring at nothing) keeps its own.
        if a1 <= a0 {
            if slices.len() == 1 {
                mids.push((mid, s, text));
            } else {
                out.left_out
                    .push(format!("{}: too thin to draw past the slice gap", s.name));
            }
            continue;
        }
        mids.push((mid, s, text));
        let (path, corners) = wedge_corners(centre, r, hole, a0, a1);
        let radii = if so.radius > 0.0 {
            let mut radii = vec![0.0; corners.iter().max().map_or(0, |m| m + 1)];
            for i in corners {
                radii[i] = so.radius;
            }
            radii
        } else {
            Vec::new()
        };
        let (fills, strokes) = mark_paint(o, &s.fill, &out.ground);
        out.path_rounded(
            key(PartRole::Slice, 0, s.index),
            series_key,
            format!("Slice · {}", s.name),
            (path, radii),
            Size::new(side, side),
            fills,
            strokes,
            1.0,
        );
    }

    if o.values.position != ValuePosition::Off {
        let values_key = key(PartRole::Values, 0, 0);
        out.frame_pinned(
            values_key,
            Some(pie_key),
            "Values",
            Rect::from_origin_size(Point::ZERO, Size::new(side, side)),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (mid, s, text) in mids {
            let b = out.text.measure(text, Role::Value);
            let dir = kurbo::Vec2::new(mid.cos(), mid.sin());
            let at = if outside {
                let from = centre + dir * r;
                let to = centre + dir * (r + LEADER * 0.6);
                let mut lead = kurbo::BezPath::new();
                lead.move_to(from);
                lead.line_to(to);
                out.path(
                    key(PartRole::LeaderLine, 0, s.index),
                    values_key,
                    format!("Leader · {}", s.name),
                    lead,
                    Size::new(side, side),
                    Vec::new(),
                    vec![line_stroke(set(&o.text.ink), 1.0, super::Dash::Solid)],
                    1.0,
                );
                // Beside the leader's end, on the side it points to.
                let end = centre + dir * (r + LEADER * 0.75);
                let x = if dir.x >= 0.0 {
                    end.x
                } else {
                    end.x - b.width()
                };
                Point::new(x, end.y - b.height() / 2.0)
            } else {
                // At the middle of the ring, or two thirds out on a pie.
                let at_r = if hole > 0.0 {
                    (r + hole) / 2.0
                } else {
                    r * 0.62
                };
                let p = centre + dir * at_r;
                Point::new(p.x - b.width() / 2.0, p.y - b.height() / 2.0)
            };
            let bx = Rect::from_origin_size(at, b.size());
            out.label(
                key(PartRole::ValueLabel, 0, s.index),
                values_key,
                format!("Value {text}"),
                text,
                Role::Value,
                Point::new(at.x - b.x0, at.y - b.y0),
                centred(
                    bx.center().x / side.max(1e-9) * 100.0,
                    bx.center().y / side.max(1e-9) * 100.0,
                ),
                0.0,
            );
            if !outside {
                out.ink_inside(o, &s.fill);
            }
        }
    }
    Ok(())
}

/// The room a pie's outside labels leave for their leader lines.
const LEADER: f64 = 16.0;

/// What a slice's label says: its value, its share or its category.
fn pie_label(chart: &Chart, s: &Slice, slices: &[Slice]) -> String {
    let f = &chart.options.values.format;
    match chart.options.values.pie {
        super::PieLabel::Category => s.name.clone(),
        super::PieLabel::Percent => {
            // A progress ring's share is of 100, as it is drawn.
            let total: f64 = match slices {
                [one] if one.value <= 100.0 => 100.0,
                _ => slices.iter().map(|s| s.value).sum(),
            };
            let mut f = f.clone();
            f.percent = true;
            scale::format(s.value / total.max(1e-12), &f, 0)
        }
        super::PieLabel::Value => scale::format(s.value, f, scale::decimals_of(s.value).min(3)),
    }
}

/// A ring's wedge from `a0` to `a1` (radians, clockwise from three o'clock on
/// screen) between radii `inner` and `outer` about `c`; a pie's when `inner` is 0.
fn wedge(c: Point, outer: f64, inner: f64, a0: f64, a1: f64) -> kurbo::BezPath {
    wedge_corners(c, outer, inner, a0, a1).0
}

/// [`wedge`], and the anchors where its edges meet at an angle (in
/// `geometry::anchor_runs`' order, which counts one anchor per element after the
/// move): the ones a slice's corner radius rounds. A whole ring has none.
fn wedge_corners(
    c: Point,
    outer: f64,
    inner: f64,
    a0: f64,
    a1: f64,
) -> (kurbo::BezPath, Vec<usize>) {
    let mut p = kurbo::BezPath::new();
    let on = |r: f64, a: f64| c + kurbo::Vec2::new(a.cos(), a.sin()) * r;
    let arc = |p: &mut kurbo::BezPath, r: f64, from: f64, to: f64| {
        let a = kurbo::Arc::new(c, (r, r), from, to - from, 0.0);
        a.to_cubic_beziers(0.01, |p1, p2, p3| p.curve_to(p1, p2, p3));
    };
    let whole = a1 - a0 >= std::f64::consts::TAU - 1e-9;
    let last = |p: &kurbo::BezPath| p.elements().len() - 1;
    let mut corners = vec![0];
    p.move_to(on(outer, a0));
    arc(&mut p, outer, a0, a1);
    corners.push(last(&p));
    if inner > 0.0 {
        p.line_to(on(inner, a1));
        corners.push(last(&p));
        arc(&mut p, inner, a1, a0);
        corners.push(last(&p));
    } else if !whole {
        p.line_to(c);
        corners.push(last(&p));
    }
    p.close_path();
    if whole {
        corners.clear();
    }
    (p, corners)
}
