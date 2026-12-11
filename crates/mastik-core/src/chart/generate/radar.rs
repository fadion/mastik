//! The radar chart.

use super::*;

/// A radar: a square centred in the body as a pie's is, a spoke per category
/// clockwise from the start angle, rings at the value axis's ticks, each series
/// a closed shape through its values (painted at the area opacity when
/// filled), and the category labels outside the outer ring, anchored by angle.
/// Fewer than 3 or more than 36 categories draw nothing and say why.
pub(super) fn radar(
    chart: &Chart,
    data: &Data,
    body: Size,
    body_at: Point,
    row: bool,
    out: &mut Out,
) -> Result<(), Refusal> {
    use std::f64::consts::{FRAC_PI_2, TAU};
    let o = &chart.options;
    let ro = &o.radar;
    let l = &o.lines;
    let body_key = key(PartRole::Body, 0, 0);
    out.frame(
        body_key,
        None,
        "Body",
        Rect::from_origin_size(body_at, body),
        None,
        body_item(row),
    );
    let n = data.categories.len();
    if n < *super::RADAR_SPOKES.start() {
        out.left_out.push(format!(
            "A radar needs at least {} categories",
            super::RADAR_SPOKES.start()
        ));
        return Ok(());
    }
    if n > *super::RADAR_SPOKES.end() {
        out.left_out.push(format!(
            "Too many spokes: {n}, at most {}",
            super::RADAR_SPOKES.end()
        ));
        return Ok(());
    }
    let marks: usize = data.series.len() * n;
    if marks > super::MAX_MARKS {
        return Err(Refusal::TooManyMarks {
            count: marks,
            what: "points",
        });
    }
    let side = body.width.min(body.height).max(0.0);
    let frame = Rect::from_center_size(
        Rect::from_origin_size(Point::ZERO, body).center(),
        (side, side),
    );
    let radar_key = key(PartRole::PieFrame, 0, 0);
    // Centred at its own size, so it stays regular as the body resizes.
    out.frame_pinned(
        radar_key,
        Some(body_key),
        "Radar",
        frame,
        None,
        LayoutItem::default(),
        centred(50.0, 50.0),
    );
    let sq = Size::new(side, side);
    let centre = Point::new(side / 2.0, side / 2.0);
    // The square shrinks until the longest label fits around the outer ring.
    let ca = &o.category_axis;
    let labels_on = ca.show && ca.labels;
    let reach = if labels_on {
        data.categories
            .iter()
            .map(|c| {
                let b = out.text.measure(c, Role::Tick);
                b.width().max(b.height())
            })
            .fold(0.0, f64::max)
            + AXIS_GAP
    } else {
        0.0
    };
    let r = (side / 2.0 - reach).max(side / 4.0);
    let angle = |c: usize| ro.start_angle.to_radians() - FRAC_PI_2 + c as f64 * TAU / n as f64;
    let at = |c: usize, k: f64| {
        let a = angle(c);
        Point::new(centre.x + k * a.cos(), centre.y + k * a.sin())
    };
    // The value axis from the centre out, holding zero unless a range is typed.
    let va = &o.value_axis;
    let (lo, hi) = data
        .series
        .iter()
        .flat_map(|s| s.values.iter().flatten().copied())
        .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), v| {
            (lo.min(v), hi.max(v))
        });
    let (lo, hi) = if lo.is_finite() { (lo, hi) } else { (0.0, 1.0) };
    let mut axis = va.clone();
    axis.start_at_zero = true;
    let label_h = out.text.measure("0", Role::Tick).height();
    let t = ticks_for(&axis, lo, hi, r, label_h);
    out.extents[0] = Some((t.min, t.max));
    let radius = |v: f64| t.t(v).clamp(0.0, 1.0) * r;

    // The grid: rings at the ticks, spokes out to each category.
    let grid_key = key(PartRole::Grid, 0, 0);
    out.frame_pinned(
        grid_key,
        Some(radar_key),
        "Grid",
        Rect::from_origin_size(Point::ZERO, sq),
        None,
        LayoutItem::default(),
        fill_insets(),
    );
    let ring_stroke = |g: &super::Gridlines| {
        let mut s = line_stroke(set(&g.colour), g.width, super::Dash::Solid);
        if g.dashed {
            s.dashes = GRID_DASH.iter().map(|d| d * g.width).collect();
            s.cap = kurbo::Cap::Butt;
        }
        s
    };
    if va.show && va.grid.show {
        for (i, v) in t.values.iter().enumerate() {
            let k = radius(*v);
            if k <= 0.0 {
                continue;
            }
            let p = match ro.grid {
                super::RadarGrid::Circle => kurbo::Circle::new(centre, k).to_path(0.1),
                super::RadarGrid::Polygon => {
                    let mut p = kurbo::BezPath::new();
                    p.move_to(at(0, k));
                    for c in 1..n {
                        p.line_to(at(c, k));
                    }
                    p.close_path();
                    p
                }
            };
            out.path(
                key(PartRole::Gridline, 0, i as u32),
                grid_key,
                format!("Ring {}", scale::format(*v, &va.format, t.decimals())),
                p,
                sq,
                Vec::new(),
                vec![ring_stroke(&va.grid)],
                1.0,
            );
        }
    }
    // The spokes are the category gridlines, by the radar's own switch.
    if ro.spokes {
        for (c, name) in data.categories.iter().enumerate() {
            let mut p = kurbo::BezPath::new();
            p.move_to(centre);
            p.line_to(at(c, r));
            out.path(
                key(PartRole::Gridline, 1, c as u32),
                grid_key,
                format!("Spoke {name}"),
                p,
                sq,
                Vec::new(),
                vec![ring_stroke(&ca.grid)],
                1.0,
            );
        }
    }

    // Each series a closed shape through its values, joined across a gap.
    let rows = read_rows(chart);
    for s in &data.series {
        let series_key = key(PartRole::Series, s.column.0, 0);
        out.frame_pinned(
            series_key,
            Some(radar_key),
            &format!("Series {}", s.name),
            Rect::from_origin_size(Point::ZERO, sq),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        let pts: Vec<(usize, Point)> = (0..n)
            .filter_map(|c| {
                let v = s.values[c]?;
                let row = || rows.get(c).map_or(c, |r| *r) + 1;
                if v < t.min {
                    out.left_out
                        .push(format!("{}, row {}: below the axis's start", s.name, row()));
                } else if v > t.max {
                    out.left_out
                        .push(format!("{}, row {}: past the axis's end", s.name, row()));
                }
                Some((c, at(c, radius(v))))
            })
            .collect();
        if pts.len() < 2 {
            continue;
        }
        let mut p = kurbo::BezPath::new();
        p.move_to(pts[0].1);
        for (_, q) in &pts[1..] {
            p.line_to(*q);
        }
        p.close_path();
        if ro.filled {
            out.path(
                key(PartRole::Area, s.column.0, 0),
                series_key,
                format!("Area · {}", s.name),
                p.clone(),
                sq,
                fill(s.fill.clone()),
                Vec::new(),
                l.area_opacity as f32,
            );
        }
        let dash = chart
            .series
            .iter()
            .find(|st| st.column == s.column)
            .map_or(super::Dash::Solid, |st| st.dash);
        out.path(
            key(PartRole::Line, s.column.0, 0),
            series_key,
            format!("Line · {}", s.name),
            p,
            sq,
            Vec::new(),
            vec![line_stroke(s.fill.clone(), l.width, dash)],
            1.0,
        );
        if l.points != super::PointStyle::None {
            for (c, q) in &pts {
                let bx = Rect::from_center_size(*q, (l.point_size, l.point_size));
                let (fills, strokes) = if l.points == super::PointStyle::Hollow {
                    (
                        fill(out.ground.clone()),
                        vec![line_stroke(
                            s.fill.clone(),
                            l.width.min(l.point_size / 3.0),
                            super::Dash::Solid,
                        )],
                    )
                } else {
                    mark_paint(o, &s.fill, &out.ground)
                };
                let shape = chart
                    .series
                    .iter()
                    .find(|st| st.column == s.column)
                    .and_then(|st| st.point)
                    .unwrap_or_default();
                out.parts.push(Part {
                    key: key(PartRole::Point, s.column.0, *c as u32),
                    parent: Some(series_key),
                    name: format!("{} · {}", s.name, data.categories[*c]),
                    kind: point_kind(shape, bx.size()),
                    transform: Affine::translate(bx.origin().to_vec2()),
                    fills,
                    strokes,
                    opacity: 1.0,
                    insets: centred(q.x / side.max(1e-9) * 100.0, q.y / side.max(1e-9) * 100.0),
                    display: None,
                    item: LayoutItem::default(),
                    clip: false,
                });
            }
        }
    }

    // Category labels outside the outer ring, anchored by angle: start on
    // the right, end on the left, centred at the top and bottom.
    if labels_on {
        let ck = key(PartRole::CategoryAxis, 0, 0);
        out.frame_pinned(
            ck,
            Some(radar_key),
            "Category labels",
            Rect::from_origin_size(Point::ZERO, sq),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (c, name) in data.categories.iter().enumerate() {
            let b = out.text.measure(name, Role::Tick);
            let a = angle(c);
            let p = at(c, r + AXIS_GAP);
            let x = if a.cos() > 0.3 {
                p.x
            } else if a.cos() < -0.3 {
                p.x - b.width()
            } else {
                p.x - b.width() / 2.0
            };
            let y = if a.sin() > 0.3 {
                p.y
            } else if a.sin() < -0.3 {
                p.y - b.height()
            } else {
                p.y - b.height() / 2.0
            };
            let lb = Rect::from_origin_size(Point::new(x, y), b.size());
            out.label(
                key(PartRole::CategoryLabel, 0, c as u32),
                ck,
                format!("Category {name}"),
                name,
                Role::Tick,
                Point::new(x - b.x0, y - b.y0),
                centred(
                    lb.center().x / side.max(1e-9) * 100.0,
                    lb.center().y / side.max(1e-9) * 100.0,
                ),
                0.0,
            );
        }
    }
    // Ring labels up the first spoke.
    if va.show && va.labels {
        let vk = key(PartRole::ValueAxis, 0, 0);
        out.frame_pinned(
            vk,
            Some(radar_key),
            "Value axis",
            Rect::from_origin_size(Point::ZERO, sq),
            None,
            LayoutItem::default(),
            fill_insets(),
        );
        for (i, v) in t.values.iter().enumerate() {
            let s = scale::format(*v, &va.format, t.decimals());
            let b = out.text.measure(&s, Role::Tick);
            let p = at(0, radius(*v));
            let (x, y) = (p.x + VALUE_GAP, p.y - b.height() / 2.0);
            let lb = Rect::from_origin_size(Point::new(x, y), b.size());
            out.label(
                key(PartRole::TickLabel, 0, i as u32),
                vk,
                format!("Tick {s}"),
                &s,
                Role::Tick,
                Point::new(x - b.x0, y - b.y0),
                centred(
                    lb.center().x / side.max(1e-9) * 100.0,
                    lb.center().y / side.max(1e-9) * 100.0,
                ),
                0.0,
            );
        }
    }
    Ok(())
}
