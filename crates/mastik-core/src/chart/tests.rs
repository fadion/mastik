use super::*;

/// The numbers a cell parses as, and the text it does not.
#[test]
fn a_cell_parses_with_a_thousands_separator_and_not_a_decimal_comma() {
    for (cell, want) in [
        ("42", Some(42.0)),
        (" -3.5 ", Some(-3.5)),
        ("+7", Some(7.0)),
        ("1,234.5", Some(1234.5)),
        ("12,345,678", Some(12_345_678.0)),
        (".5", Some(0.5)),
        ("1,23", None),
        ("1234,567", None),
        ("3,5", None),
        ("1.", None),
        ("n/a", None),
        ("", None),
        ("-", None),
        ("inf", None),
        ("NaN", None),
        ("1e3", None),
    ] {
        assert_eq!(parse_number(cell), want, "{cell:?}");
    }
}

/// Every kind's sample table is a valid description that draws with nothing
/// left out, a Sankey's in three columns of nodes.
#[test]
fn every_sample_validates_and_draws_whole() {
    let size = kurbo::Size::new(480.0, 280.0);
    for kind in ChartKind::ALL {
        let chart = Chart::sample(kind);
        assert_eq!(chart.validate(), Ok(()), "{kind:?}");
        let got = generate(&chart, size, "Inter").expect("draws");
        assert!(got.left_out.is_empty(), "{kind:?}: {:?}", got.left_out);
        assert!(!got.parts.is_empty(), "{kind:?}");
    }
    let got = generate(&Chart::sample(ChartKind::Sankey), size, "Inter").unwrap();
    let mut lefts: Vec<i64> = got
        .parts
        .iter()
        .filter(|p| p.key.role == PartRole::SankeyNode)
        .map(|p| p.transform.translation().x.round() as i64)
        .collect();
    lefts.sort_unstable();
    lefts.dedup();
    assert_eq!(lefts.len(), 3, "node columns: {lefts:?}");
}

/// `chart` drawn at the size a new chart has.
fn draw(chart: &Chart) -> Generated {
    generate(chart, kurbo::Size::new(480.0, 280.0), "Inter").expect("draws")
}

fn part(g: &Generated, role: PartRole, series: u32, index: u32) -> Option<&Part> {
    g.parts.iter().find(|p| {
        p.key
            == PartKey {
                role,
                series,
                index,
            }
    })
}

fn all(g: &Generated, role: PartRole, series: u32) -> Vec<&Part> {
    g.parts
        .iter()
        .filter(|p| p.key.role == role && p.key.series == series)
        .collect()
}

/// A part's drawn box in its parent's space.
fn drawn_box(p: &Part) -> kurbo::Rect {
    let b = crate::geometry::local_bounds(&p.kind, None).expect("has a box");
    p.transform.transform_rect_bbox(b)
}

fn box_size(p: &Part) -> kurbo::Size {
    p.kind.box_size().expect("a box-sized part")
}

/// The Body grid's track counts, columns then rows.
fn tracks(g: &Generated) -> (usize, usize) {
    match &part(g, PartRole::Body, 0, 0).expect("a body").display {
        Some(crate::container::Display::Grid(grid)) => (grid.columns.len(), grid.rows.len()),
        other => panic!("the body is a grid: {other:?}"),
    }
}

/// A title takes a track of its own past its axis's labels: the value axis's
/// turned a quarter to read upwards, left of every tick label; the category
/// axis's flat under the category labels.
#[test]
fn an_axis_title_takes_a_track_of_its_own_past_its_labels() {
    let plain = Chart::sample(ChartKind::Column);
    let mut titled = plain.clone();
    titled.options.value_axis.title = "Revenue".into();
    titled.options.category_axis.title = "Month".into();
    let (a, b) = (draw(&plain), draw(&titled));
    assert_eq!(tracks(&a), (2, 2));
    assert_eq!(tracks(&b), (3, 3));
    assert!(part(&a, PartRole::AxisTitle, 0, 0).is_none());

    let vt = part(&b, PartRole::AxisTitle, 0, 0).expect("a value axis title");
    assert_eq!(
        vt.parent,
        Some(part(&b, PartRole::ValueAxis, 0, 0).unwrap().key)
    );
    let c = vt.transform.as_coeffs();
    assert!(
        c[0].abs() < 1e-9 && (c[1] + 1.0).abs() < 1e-9,
        "turned: {c:?}"
    );
    let title = drawn_box(vt);
    let labels = all(&b, PartRole::TickLabel, 0);
    assert!(!labels.is_empty());
    let first_label = labels
        .iter()
        .map(|p| drawn_box(p).x0)
        .fold(f64::INFINITY, f64::min);
    assert!(
        title.x0 > -0.5 && title.x1 <= first_label,
        "{title:?} vs {first_label}"
    );
    // The labels keep their gap from the plot.
    for (l, m) in labels.iter().zip(all(&a, PartRole::TickLabel, 0)) {
        assert_eq!(l.insets.right, m.insets.right);
    }

    let ct = part(&b, PartRole::AxisTitle, 1, 0).expect("a category axis title");
    assert_eq!(
        ct.parent,
        Some(part(&b, PartRole::CategoryAxis, 0, 0).unwrap().key)
    );
    assert_eq!(ct.transform.as_coeffs()[1], 0.0, "flat");
    let deepest = all(&b, PartRole::CategoryLabel, 0)
        .iter()
        .map(|p| drawn_box(p).y1)
        .fold(0.0, f64::max);
    assert!(drawn_box(ct).y0 >= deepest);
    // Both titles' tracks come out of the plot.
    let plot = |g: &Generated| box_size(part(g, PartRole::Plot, 0, 0).unwrap());
    assert!(plot(&b).width < plot(&a).width && plot(&b).height < plot(&a).height);
}

/// Tick marks are 4 px stubs out from the plot at every tick and every
/// category, pinned like the labels, which they push 4 px further out.
#[test]
fn tick_marks_stand_between_the_plot_and_the_labels() {
    let plain = Chart::sample(ChartKind::Column);
    let mut ticked = plain.clone();
    ticked.options.value_axis.ticks = true;
    ticked.options.category_axis.ticks = true;
    let (a, b) = (draw(&plain), draw(&ticked));
    assert!(all(&a, PartRole::Tick, 0).is_empty());

    let value = all(&b, PartRole::Tick, 0);
    assert_eq!(value.len(), all(&b, PartRole::TickLabel, 0).len());
    let axis_w = box_size(part(&b, PartRole::ValueAxis, 0, 0).unwrap()).width;
    for t in &value {
        assert_eq!(box_size(t), kurbo::Size::new(4.0, 1.0));
        assert_eq!(t.insets.right, Some(crate::container::LengthPct::Px(0.0)));
        assert!((drawn_box(t).x1 - axis_w).abs() < 1e-9, "against the plot");
    }
    let cats = all(&b, PartRole::Tick, 1);
    assert_eq!(cats.len(), 6);
    for t in &cats {
        assert_eq!(box_size(t), kurbo::Size::new(1.0, 4.0));
        assert_eq!(t.insets.top, Some(crate::container::LengthPct::Px(0.0)));
    }

    let gap = |g: &Generated| match all(g, PartRole::TickLabel, 0)[0].insets.right {
        Some(crate::container::LengthPct::Px(v)) => v,
        other => panic!("{other:?}"),
    };
    assert_eq!(gap(&b) - gap(&a), 4.0);
    let width = |g: &Generated| box_size(part(g, PartRole::ValueAxis, 0, 0).unwrap()).width;
    assert_eq!(width(&b) - width(&a), 4.0);
}

/// A label angle turns the labels of an axis beside the plot too: a column
/// chart's value labels and a bar chart's category labels stand upright inside
/// their axis's frame, a gap off the plot, and the frame narrows to fit them.
/// flip: `set_turn` answering 0 for `Upright` → fails at "turned".
#[test]
fn labels_beside_the_plot_turn_to_their_angle() {
    let quarter = |p: &Part| {
        let c = p.transform.as_coeffs();
        c[0].abs() < 1e-9 && (c[1] + 1.0).abs() < 1e-9
    };
    for (kind, axis, role) in [
        (ChartKind::Column, PartRole::ValueAxis, PartRole::TickLabel),
        (
            ChartKind::Bar,
            PartRole::CategoryAxis,
            PartRole::CategoryLabel,
        ),
    ] {
        let flat = Chart::sample(kind);
        let mut upright = flat.clone();
        upright.options.value_axis.angle = LabelAngle::Upright;
        upright.options.category_axis.angle = LabelAngle::Upright;
        let (a, b) = (draw(&flat), draw(&upright));
        let labels = all(&b, role, 0);
        assert!(!labels.is_empty(), "{kind:?}: the fixture has labels");
        assert!(labels.iter().all(|p| quarter(p)), "{kind:?}: turned");
        assert!(
            !all(&a, role, 0).iter().any(|p| quarter(p)),
            "{kind:?}: flat by default"
        );
        let width = |g: &Generated| box_size(part(g, axis, 0, 0).unwrap()).width;
        let w = width(&b);
        assert!(
            w < width(&a),
            "{kind:?}: the frame narrows, {w} vs {}",
            width(&a)
        );
        // Against the plot by the same gap, each one as far out as it reaches.
        let right = drawn_box(labels[0]).x1;
        assert!(
            right < w - 1.0,
            "{kind:?}: a gap off the plot, {right} in {w}"
        );
        for p in labels {
            let bx = drawn_box(p);
            assert!(
                bx.x0 >= -1e-6 && (bx.x1 - right).abs() < 1e-6,
                "{kind:?}: {bx:?} inside a {w} frame, its right edge at {right}"
            );
        }
    }
}

/// The value axis line runs along the plot's edge on the axis's side, off by
/// default; the category axis line is the baseline at zero, or the plot's edge
/// when zero is out of range, never outside the plot.
#[test]
fn axis_lines_sit_on_the_plot() {
    let mut c = Chart::sample(ChartKind::Column);
    assert!(part(&draw(&c), PartRole::AxisLine, 0, 0).is_none());
    c.options.value_axis.line = true;
    let g = draw(&c);
    let plot = box_size(part(&g, PartRole::Plot, 0, 0).unwrap());
    let line = drawn_box(part(&g, PartRole::AxisLine, 0, 0).expect("a value axis line"));
    assert_eq!(line, kurbo::Rect::new(-0.5, 0.0, 0.5, plot.height));
    c.options.value_axis.side = super::AxisSide::End;
    let g = draw(&c);
    let plot = box_size(part(&g, PartRole::Plot, 0, 0).unwrap());
    let line = drawn_box(part(&g, PartRole::AxisLine, 0, 0).unwrap());
    assert!((line.center().x - plot.width).abs() < 1e-9);

    // The sample scatter's Y runs 35 to 78, so zero is below the plot.
    let g = draw(&Chart::sample(ChartKind::Scatter));
    let plot = box_size(part(&g, PartRole::Plot, 0, 0).unwrap());
    let base = part(&g, PartRole::AxisLine, 1, 0).expect("a category axis line");
    assert_eq!(base.name, "Axis line");
    assert!((drawn_box(base).center().y - plot.height).abs() < 1e-9);
}

/// A dashed grid draws each gridline as a stroked line with a dash, pinned
/// across the plot; a solid one as a 1 px rect.
#[test]
fn a_dashed_grid_puts_its_dash_on_a_stroke() {
    let mut c = Chart::sample(ChartKind::Line);
    for p in all(&draw(&c), PartRole::Gridline, 0) {
        assert!(matches!(p.kind, crate::node::NodeKind::Rect { .. }));
    }
    c.options.value_axis.grid.dashed = true;
    let g = draw(&c);
    let lines = all(&g, PartRole::Gridline, 0);
    assert!(!lines.is_empty());
    for p in lines {
        assert!(
            matches!(p.kind, crate::node::NodeKind::Path { .. }),
            "{}",
            p.name
        );
        assert!(p.fills.is_empty());
        assert_eq!(p.strokes.len(), 1);
        assert!(!p.strokes[0].dashes.is_empty());
        assert_eq!(
            p.insets.left,
            Some(crate::container::LengthPct::Percent(0.0))
        );
        assert!(drawn_box(p).height() < 1e-9, "flat");
    }
}

/// A slice's corner radius rounds the wedge's corners and not the anchors along
/// its arcs, and the slice is pinned by the rounded outline's box.
#[test]
fn a_slice_rounds_its_corners_and_is_pinned_by_their_box() {
    let mut c = Chart::sample(ChartKind::Pie);
    c.options.slices.radius = 6.0;
    let corners = |g: &Generated| -> Vec<usize> {
        all(g, PartRole::Slice, 0)
            .iter()
            .map(|p| match &p.kind {
                crate::node::NodeKind::Path { corner_radii, .. } => {
                    corner_radii.iter().filter(|r| **r == 6.0).count()
                }
                _ => panic!("a wedge path"),
            })
            .collect()
    };
    let g = draw(&c);
    assert!(corners(&g).iter().all(|n| *n == 3), "{:?}", corners(&g));
    let frame = box_size(part(&g, PartRole::PieFrame, 0, 0).unwrap());
    // The first slice starts at twelve o'clock, where rounding moves its top.
    let first = all(&g, PartRole::Slice, 0)[0];
    let top = match first.insets.top {
        Some(crate::container::LengthPct::Percent(v)) => v / 100.0 * frame.height,
        other => panic!("{other:?}"),
    };
    assert!(top > 0.1, "pinned by the rounded box: {top}");
    assert!((top - drawn_box(first).y0).abs() < 1e-6);

    c.options.slices.donut = true;
    assert!(corners(&draw(&c)).iter().all(|n| *n == 4));
}

/// A series' own point shape wins over a scatter's `Points::shape`, and gives a
/// line's points their shape; without one a line's points are circles.
#[test]
fn a_series_point_shape_overrides_the_charts() {
    let style = |col: u32, point| SeriesStyle {
        column: ColumnId(col),
        fill: Some(crate::variable::BrushSource::Literal(crate::Brush::Solid(
            peniko::Color::BLACK,
        ))),
        visible: true,
        dash: Dash::Solid,
        point,
    };
    let is = |g: &Generated, series: u32, want: fn(&crate::node::NodeKind) -> bool| {
        let points = all(g, PartRole::Point, series);
        assert!(!points.is_empty());
        points.iter().all(|p| want(&p.kind))
    };
    let rect = |k: &crate::node::NodeKind| matches!(k, crate::node::NodeKind::Rect { .. });
    let ellipse = |k: &crate::node::NodeKind| matches!(k, crate::node::NodeKind::Ellipse { .. });
    let path = |k: &crate::node::NodeKind| matches!(k, crate::node::NodeKind::Path { .. });

    let mut line = Chart::sample(ChartKind::Line);
    line.options.lines.points = PointStyle::Filled;
    line.series = vec![style(1, Some(PointShape::Square))];
    let g = draw(&line);
    assert!(is(&g, 1, rect));
    assert!(is(&g, 2, ellipse));

    let mut scatter = Chart::sample(ChartKind::Scatter);
    scatter.options.points.shape = PointShape::Diamond;
    scatter.series = vec![style(2, Some(PointShape::Circle)), style(1, None)];
    let g = draw(&scatter);
    assert!(is(&g, 1, path));
    assert!(is(&g, 2, ellipse));
}

/// A *Gradient* flow is filled with a linear gradient across its ribbon, from
/// the colour a *Source* flow takes to the one a *Target* flow takes.
#[test]
fn a_gradient_flow_runs_from_its_source_colour_to_its_target_colour() {
    let with = |colour| {
        let mut c = Chart::sample(ChartKind::Sankey);
        c.options.flows.colour = colour;
        draw(&c)
    };
    let (source, target, gradient) = (
        with(FlowColour::Source),
        with(FlowColour::Target),
        with(FlowColour::Gradient),
    );
    let flows = all(&gradient, PartRole::Flow, 0);
    assert_eq!(flows.len(), 8);
    let solid = |p: &Part| match p.fills[0].brush.literal() {
        Some(crate::Brush::Solid(c)) => *c,
        other => panic!("{other:?}"),
    };
    for (i, f) in flows.iter().enumerate() {
        let Some(crate::Brush::Gradient(g)) = f.fills[0].brush.literal() else {
            panic!("{}: a gradient", f.name)
        };
        let peniko::GradientKind::Linear(l) = g.gradient.kind else {
            panic!("linear")
        };
        let b = drawn_box(f);
        assert!((l.start.x - b.x0).abs() < 1e-9 && (l.end.x - b.x1).abs() < 1e-9);
        let stops: Vec<peniko::Color> = g
            .gradient
            .stops
            .iter()
            .map(|s| s.color.to_alpha_color())
            .collect();
        let from = solid(all(&source, PartRole::Flow, 0)[i]);
        let to = solid(all(&target, PartRole::Flow, 0)[i]);
        assert_eq!(stops, vec![from, to]);
        assert_ne!(from, to, "a flow between two colours");
    }
}

/// An edit carried to another chart sets what changed and keeps what that chart
/// had of its own, including an option set back to its skipped default.
#[test]
fn an_options_edit_carries_only_what_changed() {
    let before = Options::default();
    let mut after = before.clone();
    after.bars.radius = 9.0;
    after.value_axis.format.prefix = "$".into();
    let mut onto = before.clone();
    onto.bars.group_gap = 50.0;
    onto.stroke.width = 3.0;
    let got = Options::carried(&before, &after, &onto);
    assert_eq!(got.bars.radius, 9.0);
    assert_eq!(got.value_axis.format.prefix, "$");
    assert_eq!(got.bars.group_gap, 50.0, "its own gap kept");
    assert_eq!(got.stroke.width, 3.0, "its own stroke kept");

    let mut stroked = before.clone();
    stroked.stroke.width = 2.0;
    let got = Options::carried(&stroked, &before, &onto);
    assert_eq!(got.stroke.width, 0.0, "turned off is carried");
}

/// *Largest first* draws a column chart's tallest first and keeps ties in
/// table order; a stacked chart orders by each stack's total.
/// flip: `drawn_order` sorting ascending under Descending → fails at "the
/// largest first".
#[test]
fn order_draws_the_largest_first() {
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.order = crate::chart::Order::Descending;
    let first = chart.mapping.series[0].0;
    let g = draw(&chart);
    let names: Vec<&str> = all(&g, PartRole::Bar, first)
        .iter()
        .map(|p| p.name.rsplit(" · ").next().unwrap())
        .collect();
    assert_eq!(names[0], "Jun", "the largest first");
    assert_eq!(names[5], "Jan");
    assert_eq!(
        category_order(&chart),
        Some(vec![5, 4, 3, 1, 2, 0]),
        "the order a reader maps through"
    );
}

/// A stacked chart with *Totals* writes each stack's net total past its end,
/// a 100% chart writes none.
/// flip: `bar_marks` skipping the totals → fails at "a total per stack".
#[test]
fn stacked_totals_sit_past_each_stack() {
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.stacking = Stacking::Stacked;
    chart.options.values.totals = true;
    let g = draw(&chart);
    let totals = all(&g, PartRole::Total, 0);
    assert_eq!(totals.len(), 6, "a total per stack");
    match &totals[0].kind {
        crate::node::NodeKind::Text { content, style, .. } => {
            assert_eq!(content, "84", "Jan's 42 + 30 + 12");
            assert!(style.weight > chart.options.text.weight, "a weight heavier");
        }
        other => panic!("a label: {other:?}"),
    }
    chart.options.bars.stacking = Stacking::Percent;
    assert!(
        all(&draw(&chart), PartRole::Total, 0).is_empty(),
        "none at 100%"
    );
}

/// A *Solid* mark stroke draws in the ground by default, so stacked segments
/// are kept apart; a set colour wins.
/// flip: `mark_paint` stroking Solid in the mark's colour → fails at "the ground".
#[test]
fn a_solid_stroke_separates_in_the_ground() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.stroke.width = 2.0;
    let g = draw(&chart);
    let bar = all(&g, PartRole::Bar, chart.mapping.series[0].0)[0];
    assert_eq!(
        bar.strokes[0].brush,
        solid(peniko::Color::WHITE),
        "the ground"
    );
    assert_eq!(bar.strokes[0].width, 2.0);
}

/// *Label line ends* names each line at its end in a track past the plot,
/// labels that would overlap pushed apart; the role's weight reaches them.
/// flip: both relaxation passes removed → fails at "apart". Either pass alone
/// separates two labels, so neither is pinned on its own.
#[test]
fn line_end_labels_sit_apart_past_the_plot() {
    let mut chart = Chart::sample(ChartKind::Line);
    // Two lines ending one unit apart.
    for r in &mut chart.table.rows {
        r[2] = r[1].clone();
    }
    chart.table.rows[5][2] = "67".into();
    chart.options.legend.line_ends = true;
    chart.options.text.legend.weight = Some(700);
    let g = draw(&chart);
    let ends: Vec<&Part> = g
        .parts
        .iter()
        .filter(|p| p.key.role == PartRole::EndLabel && p.key.index == 1)
        .collect();
    assert_eq!(ends.len(), 3);
    let plot = part(&g, PartRole::Plot, 0, 0).unwrap();
    for e in &ends {
        assert_eq!(
            e.parent.map(|k| (k.role, k.index)),
            Some((PartRole::EndLabel, 0))
        );
        if let crate::node::NodeKind::Text { style, .. } = &e.kind {
            assert_eq!(style.weight, 700);
        }
    }
    let mut boxes: Vec<kurbo::Rect> = ends.iter().map(|p| drawn_box(p)).collect();
    boxes.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    for w in boxes.windows(2) {
        assert!(w[1].y0 >= w[0].y1 - 0.5, "apart: {w:?}");
    }
    assert!(
        drawn_box(plot).width() < 480.0 - 32.0 - 40.0,
        "the plot gave way"
    );
}

/// A line-end label is in its series' colour, or under *Text* in the legend's ink.
/// flip: `axes` overriding an end label's fill whatever `end_ink` says → fails
/// at "the legend's ink".
#[test]
fn a_line_end_label_takes_the_ink_picked() {
    let mut chart = Chart::sample(ChartKind::Line);
    chart.options.legend.line_ends = true;
    let col = chart.mapping.series[0].0;
    let end = |g: &Generated| part(g, PartRole::EndLabel, col, 1).unwrap().fills.clone();
    let line = |g: &Generated| {
        part(g, PartRole::Line, col, 0).unwrap().strokes[0]
            .brush
            .clone()
    };
    let g = draw(&chart);
    assert_eq!(end(&g)[0].brush, line(&g), "the series' colour");
    chart.options.legend.end_ink = crate::chart::EndInk::Text;
    let g = draw(&chart);
    assert_ne!(end(&g)[0].brush, line(&g), "the legend's ink");
}

/// *Outline* draws every kind's marks as an inside stroke in their colour over
/// a tint of it, and *Clean* fills them solid with no stroke.
/// flip: `mark_paint` ignoring `Options::outline` → fails at "stroked".
#[test]
fn outlined_marks_are_stroked_over_a_tint() {
    let roles = [
        (ChartKind::Column, PartRole::Bar),
        (ChartKind::Pie, PartRole::Slice),
        (ChartKind::Scatter, PartRole::Point),
        (ChartKind::Sankey, PartRole::SankeyNode),
    ];
    for (kind, role) in roles {
        let mut chart = Chart::sample(kind);
        chart.options = Preset::Outline.apply(kind, &chart.options);
        assert_eq!(chart.validate(), Ok(()), "{kind:?}");
        let g = draw(&chart);
        let marks: Vec<&Part> = g.parts.iter().filter(|p| p.key.role == role).collect();
        assert!(!marks.is_empty(), "{kind:?}");
        for m in marks {
            let stroke = m.strokes.first().expect("stroked");
            assert_eq!(stroke.align, crate::node::StrokeAlign::Inside, "{kind:?}");
            let (Some(crate::Brush::Solid(ink)), Some(crate::Brush::Solid(tint))) =
                (stroke.brush.literal(), m.fills[0].brush.literal())
            else {
                panic!("{kind:?}: solid paints");
            };
            assert!((tint.components[3] - OUTLINE_TINT * ink.components[3]).abs() < 1e-4);
        }
        let clean = draw(&Chart::sample(kind));
        assert!(
            clean
                .parts
                .iter()
                .filter(|p| p.key.role == role)
                .all(|p| p.strokes.is_empty()),
            "{kind:?}: Clean fills solid"
        );
    }
}

/// A *Dark* chart draws its bars in the dark palette and its labels in the dark
/// ink; a hollow point is filled with the ground it is drawn on, whatever the
/// theme. flip: the generator reading the light palette → fails at "the dark
/// palette's first".
#[test]
fn a_dark_chart_draws_dark() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let night = chrome(true);
    let mut column = Chart::sample(ChartKind::Column);
    column.options.theme = crate::chart::Theme::Dark;
    let g = draw(&column);
    let [r, gr, b] = palette(column.options.palette, true)[0];
    let bar = all(&g, PartRole::Bar, column.mapping.series[0].0)[0];
    assert_eq!(
        bar.fills[0].brush,
        solid(peniko::Color::from_rgb8(r, gr, b)),
        "the dark palette's first"
    );
    let label = all(&g, PartRole::TickLabel, 0)[0];
    assert_eq!(label.fills[0].brush, solid(night.ink));
    let mut line = Chart::sample(ChartKind::Line);
    line.options.lines.points = PointStyle::Hollow;
    let cream = peniko::Color::from_rgb8(0xF4, 0xEE, 0xE2);
    let g = generate_on(
        &line,
        kurbo::Size::new(480.0, 280.0),
        "Inter",
        &crate::chart::Ground::plain(cream),
    )
    .unwrap();
    let point = g.parts.iter().find(|p| p.key.role == PartRole::Point);
    assert_eq!(
        point.expect("a hollow point").fills[0].brush,
        solid(cream),
        "the ground"
    );
}

/// *Auto* picks its theme by the ground's contrast and tints the gridlines
/// toward that ground; *Light* keeps the fixed greys on the same ground.
/// flip: `Chart::chrome` leaving the grid at the fixed grey under Auto →
/// fails at "a gridline tinted toward teal".
#[test]
fn auto_reads_the_ground_and_tints_toward_it() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let navy = peniko::Color::from_rgb8(0x15, 0x22, 0x3B);
    let on = |c: &Chart, g| {
        generate_on(
            c,
            kurbo::Size::new(480.0, 280.0),
            "Inter",
            &crate::chart::Ground::plain(g),
        )
        .unwrap()
    };
    let chart = Chart::sample(ChartKind::Column);
    let g = on(&chart, navy);
    let label = all(&g, PartRole::TickLabel, 0)[0];
    assert_eq!(label.fills[0].brush, solid(chrome(true).ink), "dark ink");
    let teal = peniko::Color::from_rgb8(0x0F, 0x6E, 0x6E);
    let g = on(&chart, teal);
    let line = all(&g, PartRole::Gridline, 0)[0];
    let want = crate::chart::mix(teal, chart.on(teal).chrome().ink, 0.12);
    assert_eq!(
        line.fills[0].brush,
        solid(want),
        "a gridline tinted toward teal"
    );
    let mut light = chart.clone();
    light.options.theme = crate::chart::Theme::Light;
    let g = on(&light, teal);
    let line = all(&g, PartRole::Gridline, 0)[0];
    assert_eq!(
        line.fills[0].brush,
        solid(chrome(false).grid),
        "Light keeps its grey"
    );
}

/// A label inside a bar takes the ground's colour on a dark bar and the ink on
/// a pale one; *Text* keeps the ink.
/// flip: `ink_inside` returning early → fails at "white on navy".
#[test]
fn an_inside_label_takes_the_ink_that_reads() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let mut chart = Chart::sample(ChartKind::Column);
    chart.mapping.series.truncate(1);
    chart.options.values.position = crate::chart::ValuePosition::Inside;
    let col = chart.mapping.series[0];
    let navy = solid(peniko::Color::from_rgb8(0x15, 0x22, 0x3B));
    let dark = crate::chart::with_series_fill(&chart, col, Some(navy));
    let label = |c: &Chart| {
        all(&draw(c), PartRole::ValueLabel, col.0)[0].fills[0]
            .brush
            .clone()
    };
    assert_eq!(label(&dark), solid(peniko::Color::WHITE), "white on navy");
    let yellow = solid(peniko::Color::from_rgb8(0xF5, 0xD3, 0x3F));
    let pale = crate::chart::with_series_fill(&chart, col, Some(yellow));
    assert_eq!(label(&pale), solid(chrome(false).ink), "ink on yellow");
    let mut text = dark.clone();
    text.options.values.inside_ink = crate::chart::InsideInk::Text;
    assert_eq!(label(&text), solid(chrome(false).ink), "Text keeps the ink");
}

/// An inside label is judged against the bar as drawn: its category's colour,
/// the below-zero colour, or an *Outline* mark's pale tint.
/// flip: `bar_marks` passing the series fill to `ink_inside` → fails at
/// "category"; `ink_inside` judging the brush untinted → fails at "outline".
#[test]
fn an_inside_label_reads_against_the_bar_as_drawn() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let navy = solid(peniko::Color::from_rgb8(0x15, 0x22, 0x3B));
    let yellow = solid(peniko::Color::from_rgb8(0xF5, 0xD3, 0x3F));
    let (white, ink) = (solid(peniko::Color::WHITE), solid(chrome(false).ink));
    let mut chart = Chart::sample(ChartKind::Column);
    chart.mapping.series.truncate(1);
    chart.options.values.position = crate::chart::ValuePosition::Inside;
    let col = chart.mapping.series[0];
    let label = |c: &Chart, i: u32| {
        part(&draw(c), PartRole::ValueLabel, col.0, i)
            .expect("a label")
            .fills[0]
            .brush
            .clone()
    };
    let dark = crate::chart::with_series_fill(&chart, col, Some(navy.clone()));
    assert_eq!(label(&dark, 0), white, "white on navy");

    // The first category's bar in yellow, over a navy series.
    let mut by_cat = dark.clone();
    by_cat.options.by_category = true;
    let g = draw(&by_cat);
    let bar = part(&g, PartRole::Bar, col.0, 0).expect("a bar");
    let first = bar.name.rsplit(" · ").next().unwrap().to_string();
    let pale_cat = crate::chart::with_node_fill(&by_cat, &first, Some(yellow.clone()));
    let g = draw(&pale_cat);
    let bar = part(&g, PartRole::Bar, col.0, 0).expect("a bar");
    assert_eq!(bar.fills[0].brush, yellow, "fixture: the bar is yellow");
    assert_eq!(label(&pale_cat, 0), ink, "category");

    // A navy below-zero bar under a yellow series.
    let mut loss = crate::chart::with_series_fill(&chart, col, Some(yellow.clone()));
    let at = loss.table.index_of(col).unwrap();
    loss.table.rows[0][at] = "-40".into();
    loss.options.below_zero = Some(navy.clone());
    assert_eq!(label(&loss, 0), white, "below zero");

    // An outlined navy bar is filled with a pale tint of navy.
    let mut outline = dark.clone();
    outline.options.stroke.width = 2.0;
    outline.options.stroke.style = crate::chart::StrokeStyle::Outline;
    assert_eq!(label(&outline, 0), ink, "outline");
}

/// The value axis's tick labels, lowest first.
fn tick_text(g: &Generated) -> Vec<String> {
    all(g, PartRole::TickLabel, 0)
        .iter()
        .map(|p| match &p.kind {
            crate::node::NodeKind::Text { content, .. } => content.clone(),
            other => panic!("a label: {other:?}"),
        })
        .collect()
}

/// A stack whose sum lands a rounding error past a tick tops its axis at that
/// tick: 100% stacked shares of 9, 18 and 1 add to just over 1, and 0.1 + 0.2
/// to just over 0.3.
/// flip: `scale::ticks` without its snap → fails at "0.3"; also `lines`
/// without its 100% clamp → fails at the area's "100%". The clamp alone is not
/// pinned: the snap covers these shares.
#[test]
fn a_stack_a_rounding_error_past_a_tick_ends_at_the_tick() {
    let one = |kind, values: [&str; 3]| {
        let mut c = Chart::sample(kind);
        let mut row = vec!["Jan".to_string()];
        row.extend(values.iter().map(|v| (*v).to_string()));
        c.table.rows = vec![row];
        c
    };
    // The fixture: the shares do add past 1.
    let (a, b, c) = (9.0f64 / 28.0, 18.0 / 28.0, 1.0 / 28.0);
    assert!(a + b + c > 1.0);
    for kind in [ChartKind::Column, ChartKind::Area] {
        let mut chart = one(kind, ["9", "18", "1"]);
        chart.options.bars.stacking = Stacking::Percent;
        chart.options.lines.area_stacking = Stacking::Percent;
        let ticks = tick_text(&draw(&chart));
        assert_eq!(
            ticks.last().map(String::as_str),
            Some("100%"),
            "{kind:?}: {ticks:?}"
        );
    }
    for kind in [ChartKind::Column, ChartKind::Area] {
        let mut chart = one(kind, ["0.1", "0.2", "0"]);
        chart.options.bars.stacking = Stacking::Stacked;
        chart.options.lines.area_stacking = Stacking::Stacked;
        let ticks = tick_text(&draw(&chart));
        assert_eq!(
            ticks.last().map(String::as_str),
            Some("0.3"),
            "{kind:?}: {ticks:?}"
        );
    }
}

/// A line or area chart with value labels and no points refuses past
/// `MAX_MARKS` values, as one with points does.
/// flip: `lines` counting only points → fails at "refused".
#[test]
fn line_value_labels_count_toward_the_mark_limit() {
    for kind in [ChartKind::Line, ChartKind::Area] {
        let mut c = Chart::sample(kind);
        c.mapping.series.truncate(1);
        c.table.rows = (0..=MAX_MARKS)
            .map(|i| vec![format!("R{i}"), "1".into(), "1".into(), "1".into()])
            .collect();
        c.options.lines.points = PointStyle::None;
        assert!(draw(&c).parts.len() > 1, "the fixture draws without labels");
        c.options.values.position = ValuePosition::Inside;
        match generate(&c, kurbo::Size::new(480.0, 280.0), "Inter") {
            Err(Refusal::TooManyMarks { count, what }) => {
                assert_eq!((count, what), (MAX_MARKS + 1, "value labels"), "{kind:?}");
            }
            Err(other) => panic!("{kind:?}: {other:?}"),
            Ok(g) => panic!("{kind:?}: not refused, {} parts", g.parts.len()),
        }
    }
}

/// A bubble chart says once which row it leaves out for want of a size,
/// grouped or not.
/// flip: `scatter_clouds` skipping a sizeless row silently when ungrouped →
/// fails at "ungrouped".
#[test]
fn a_bubble_with_no_size_is_left_out_and_said() {
    let mut c = Chart::sample(ChartKind::Scatter);
    c.table.columns.push(Column {
        id: ColumnId(3),
        name: "Size".into(),
    });
    for (i, r) in c.table.rows.iter_mut().enumerate() {
        r.push(if i == 2 { String::new() } else { "5".into() });
    }
    c.mapping.size = Some(ColumnId(3));
    let said = |g: &Generated| g.left_out.iter().filter(|s| *s == "Row 3: no size").count();
    assert_eq!(said(&draw(&c)), 1, "ungrouped: {:?}", draw(&c).left_out);
    c.table.columns.push(Column {
        id: ColumnId(4),
        name: "Group".into(),
    });
    for r in &mut c.table.rows {
        r.push("a".into());
    }
    c.mapping.group = Some(ColumnId(4));
    assert_eq!(said(&draw(&c)), 1, "grouped: {:?}", draw(&c).left_out);
}

/// A slice too thin to draw past the pad angle takes no label and no leader
/// line, inside or out.
/// flip: `pie` labelling every slice → fails at "no label".
#[test]
fn a_slice_too_thin_to_draw_takes_no_label() {
    let mut c = Chart::sample(ChartKind::Pie);
    c.table.rows[0][1] = "0.1".into();
    c.options.slices.pad_angle = 10.0;
    c.options.values.position = ValuePosition::Inside;
    for outside in [true, false] {
        c.options.values.pie_outside = outside;
        let g = draw(&c);
        assert!(part(&g, PartRole::Slice, 0, 0).is_none(), "the fixture");
        assert!(part(&g, PartRole::Slice, 0, 1).is_some(), "the fixture");
        assert!(part(&g, PartRole::ValueLabel, 0, 1).is_some());
        assert!(part(&g, PartRole::ValueLabel, 0, 0).is_none(), "no label");
        assert!(part(&g, PartRole::LeaderLine, 0, 0).is_none(), "no leader");
        assert!(g.left_out.iter().any(|n| n.contains("too thin")), "said");
    }
    // Eight equal slices at the widest pad leave nothing drawn, and say so.
    let rows: Vec<[String; 2]> = (0..8).map(|i| [format!("c{i}"), "1".into()]).collect();
    let rows: Vec<Vec<&str>> = rows
        .iter()
        .map(|r| vec![r[0].as_str(), r[1].as_str()])
        .collect();
    let rows: Vec<&[&str]> = rows.iter().map(Vec::as_slice).collect();
    let mut c = on_rows(ChartKind::Pie, &rows);
    c.options.slices.pad_angle = 45.0;
    let g = draw(&c);
    assert!(all(&g, PartRole::Slice, 0).is_empty(), "the fixture");
    assert_eq!(
        g.left_out.iter().filter(|n| n.contains("too thin")).count(),
        8
    );
}

/// A zero on top of a stack is not its end: the segment under it keeps the
/// outside label it has when the cell is empty.
/// flip: `bar_marks` counting a zero segment as covering → fails at "outside".
#[test]
fn a_zero_on_a_stack_does_not_take_its_outside_label() {
    let with_top = |cell: &str| {
        let mut c = Chart::sample(ChartKind::Column);
        c.options.bars.stacking = Stacking::Stacked;
        c.options.values.position = ValuePosition::Outside;
        c.table.rows[0][3] = cell.into();
        draw(&c)
    };
    let (zero, empty) = (with_top("0"), with_top(""));
    let costs = |g: &Generated| part(g, PartRole::ValueLabel, 2, 0).map(|p| p.transform);
    let bar = drawn_box(part(&empty, PartRole::Bar, 2, 0).unwrap());
    let label = part(&empty, PartRole::ValueLabel, 2, 0).expect("the fixture: a label");
    assert!(
        drawn_box(label).y1 <= bar.y0 + 1e-9,
        "the fixture: above the bar"
    );
    assert_eq!(costs(&zero), costs(&empty), "outside");
}

/// Every number `p` carries is finite: its transform, its geometry and its insets.
fn finite(p: &Part) -> bool {
    use crate::container::LengthPct;
    let inset = |l: Option<LengthPct>| match l {
        Some(LengthPct::Px(v) | LengthPct::Percent(v)) => v.is_finite(),
        None => true,
    };
    let geometry = match &p.kind {
        crate::node::NodeKind::Path {
            path, corner_radii, ..
        } => crate::node::path_is_finite(path) && corner_radii.iter().all(|v| v.is_finite()),
        crate::node::NodeKind::Rect {
            size, corner_radii, ..
        } => {
            let r = corner_radii;
            [
                size.width,
                size.height,
                r.top_left,
                r.top_right,
                r.bottom_right,
                r.bottom_left,
            ]
            .iter()
            .all(|v| v.is_finite())
        }
        k => k
            .box_size()
            .is_none_or(|s| s.width.is_finite() && s.height.is_finite()),
    };
    let i = &p.insets;
    geometry
        && p.transform.as_coeffs().iter().all(|v| v.is_finite())
        && [i.top, i.right, i.bottom, i.left].into_iter().all(inset)
}

/// A chart drawn smaller than its axes' labels, so its plot has no width or no
/// height, still writes only finite numbers, whatever its curve.
/// flip: `curve` taking a slope between points with no room between them →
/// fails at "Line Smooth".
#[test]
fn a_chart_with_no_room_for_its_plot_draws_finite_parts() {
    for kind in ChartKind::ALL {
        for curve in [Curve::Straight, Curve::Smooth, Curve::Step] {
            let mut c = Chart::sample(kind);
            c.options.lines.curve = curve;
            c.options.lines.points = PointStyle::Filled;
            c.options.values.position = ValuePosition::Inside;
            for (w, h) in [(1.0, 1.0), (30.0, 30.0), (50.0, 200.0), (200.0, 20.0)] {
                let g = generate(&c, kurbo::Size::new(w, h), "Inter").expect("draws");
                for p in &g.parts {
                    assert!(finite(p), "{kind:?} {curve:?} at {w}×{h}: {p:?}");
                }
            }
        }
    }
}

/// A table holding the largest column id still names a new column with an id
/// none holds, and a replaced table keeps its ids distinct.
/// flip: `next_column_id` adding one to the highest id unchecked → overflows
/// (debug) before "a free id".
#[test]
fn a_column_id_at_the_top_still_leaves_room() {
    let mut c = Chart::sample(ChartKind::Column);
    c.table.columns[3].id = ColumnId(u32::MAX);
    c.mapping.series = vec![ColumnId(1), ColumnId(2), ColumnId(u32::MAX)];
    assert_eq!(c.validate(), Ok(()), "the fixture");
    let free = c.table.next_column_id();
    assert!(c.table.index_of(free).is_none(), "a free id: {free:?}");
    let mut table = c.table.clone();
    for (i, name) in ["New", "Newer"].into_iter().enumerate() {
        table.columns.push(Column {
            id: ColumnId(i as u32),
            name: name.into(),
        });
        for r in &mut table.rows {
            r.push("1".into());
        }
    }
    let next = c.with_table(table);
    assert_eq!(next.validate(), Ok(()), "{:?}", next.table.columns);
}

/// Deleting a column takes it out of every mapping slot and the series styles,
/// and the chart still validates.
/// flip: `Mapping::retain` skipping the series list → fails at "series".
#[test]
fn deleting_a_mapped_column_drops_it_from_the_mapping() {
    let mut c = Chart::sample(ChartKind::Column);
    let gone = c.mapping.series[0];
    c.series.push(SeriesStyle {
        column: gone,
        fill: None,
        visible: true,
        dash: Default::default(),
        point: None,
    });
    let at = c.table.index_of(gone).expect("the fixture's series column");
    let next = c.without_column(at);
    assert!(!next.mapping.series.contains(&gone), "series");
    assert!(next.mapping.columns().all(|id| id != gone), "every slot");
    assert!(next.series.iter().all(|s| s.column != gone), "styles");
    assert!(next.table.index_of(gone).is_none(), "the table");
    assert_eq!(next.validate(), Ok(()));
}

/// `kind`'s sample chart on `rows`, each a category and then one cell per
/// series column.
fn on_rows(kind: ChartKind, rows: &[&[&str]]) -> Chart {
    let mut c = Chart::sample(kind);
    c.table.rows = rows
        .iter()
        .map(|r| {
            let mut row: Vec<String> = r.iter().map(|c| (*c).to_string()).collect();
            row.resize(c.table.columns.len(), String::new());
            row
        })
        .collect();
    c
}

/// A part's box in the chart frame's space, through its parents' transforms.
fn world_box(g: &Generated, p: &Part) -> kurbo::Rect {
    let mut b = drawn_box(p);
    let mut at = p.parent;
    while let Some(k) = at {
        let parent = g.parts.iter().find(|q| q.key == k).expect("a parent");
        b = parent.transform.transform_rect_bbox(b);
        at = parent.parent;
    }
    b
}

/// The path a part draws.
fn path_of(p: &Part) -> &kurbo::BezPath {
    match &p.kind {
        crate::node::NodeKind::Path { path, .. } => path,
        other => panic!("a path: {other:?}"),
    }
}

/// A stacked Smooth area's floor is the smoothed top of the series under it,
/// not chords across it.
/// flip: `curve` refusing a floor that runs right to left → fails at "smooth
/// floor".
#[test]
fn a_stacked_smooth_area_stands_on_the_curve_below() {
    let mut c = on_rows(
        ChartKind::Area,
        &[
            &["a", "1", "1"],
            &["b", "5", "1"],
            &["c", "1", "1"],
            &["d", "5", "1"],
        ],
    );
    c.mapping.series.truncate(2);
    c.options.lines.area_stacking = Stacking::Stacked;
    c.options.lines.curve = Curve::Smooth;
    let g = draw(&c);
    let upper = part(&g, PartRole::Area, 2, 0).expect("the upper area");
    let curves = path_of(upper)
        .elements()
        .iter()
        .filter(|e| matches!(e, kurbo::PathEl::CurveTo(..)))
        .count();
    // Three segments along its top, three back along its floor.
    assert_eq!(curves, 6, "smooth floor: {:?}", path_of(upper));
}

/// With *Connect gaps* on a stacked area, a gap stands on the series below:
/// the gapped series' line dips to that series' top there.
/// flip: `runs_of` skipping a stacked gap → fails at "on the stack".
#[test]
fn a_connected_gap_in_a_stack_stands_on_the_series_below() {
    let mut c = on_rows(
        ChartKind::Area,
        &[
            &["a", "1", "1", "1"],
            &["b", "5", "", "1"],
            &["c", "1", "1", "1"],
        ],
    );
    c.options.lines.area_stacking = Stacking::Stacked;
    c.options.lines.connect_gaps = true;
    let g = draw(&c);
    let line = |s| path_of(part(&g, PartRole::Line, s, 0).unwrap()).clone();
    let (a, b) = (line(1), line(2));
    let mid = |p: &kurbo::BezPath| {
        p.elements()
            .iter()
            .filter_map(|e| match e {
                kurbo::PathEl::MoveTo(q) | kurbo::PathEl::LineTo(q) => Some(*q),
                _ => None,
            })
            .nth(1)
            .expect("a middle point")
    };
    assert!(
        (mid(&a).y - mid(&b).y).abs() < 1e-9,
        "on the stack: A {:?}, B {:?}",
        mid(&a),
        mid(&b)
    );
    assert!(
        all(&g, PartRole::Point, 2).is_empty(),
        "a gap draws no point"
    );
}

/// A line value with no neighbour is drawn as a dot, not left as a bare move.
/// flip: `lines` drawing no dot for a one-point run → fails at "a dot".
#[test]
fn a_lone_line_value_draws_a_dot() {
    let mut c = on_rows(ChartKind::Line, &[&["a", "3"], &["b", ""], &["c", "5"]]);
    c.mapping.series.truncate(1);
    let g = draw(&c);
    let dots = all(&g, PartRole::Point, 1);
    assert_eq!(dots.len(), 2, "a dot for each lone value");
    let one = on_rows(ChartKind::Line, &[&["a", "3"]]);
    assert!(
        !all(&draw(&one), PartRole::Point, 1).is_empty(),
        "a dot for a one-row chart"
    );
}

/// *Group small slices* never folds every slice: two slices both under the
/// share draw as two slices, with no progress ring's track.
/// flip: `pie_slices` folding when every slice is small → fails at "no track".
#[test]
fn grouping_leaves_a_pie_a_pie() {
    let mut c = on_rows(ChartKind::Pie, &[&["a", "30"], &["b", "40"]]);
    c.options.slices.group_below = Some(60.0);
    let g = draw(&c);
    assert!(part(&g, PartRole::Track, 0, 0).is_none(), "no track");
    assert_eq!(all(&g, PartRole::Slice, 0).len(), 2);
    // One slice alone is a progress ring: its track, and its share as a percent.
    let mut one = on_rows(ChartKind::Pie, &[&["a", "40"]]);
    one.options.values.position = ValuePosition::Inside;
    one.options.values.pie = crate::chart::PieLabel::Percent;
    let ring = draw(&one);
    match &part(&ring, PartRole::ValueLabel, 0, 0)
        .expect("a label")
        .kind
    {
        crate::node::NodeKind::Text { content, .. } => assert_eq!(content, "40%", "of 100"),
        other => panic!("{other:?}"),
    }
    assert!(
        part(&ring, PartRole::Track, 0, 0).is_some(),
        "a ring's track"
    );
}

/// Each statistic reads what its axis draws: on stacked columns each stack's
/// total (10, 20, 30, 40), on a 100% chart each value's share of its
/// category's absolute total.
/// flip: `stat_of`'s Median taking `vs[n / 2]` on an even count → fails at "Median".
#[test]
fn every_statistic_reads_what_its_axis_draws() {
    use crate::chart::{At, Reference, Stat};
    let text = |g: &Generated, id: u32| match &part(g, PartRole::ReferenceLabel, 0, id)
        .expect("a label")
        .kind
    {
        crate::node::NodeKind::Text { content, .. } => content.clone(),
        other => panic!("{other:?}"),
    };
    let at = |id: u32, stat: Stat| Reference {
        id,
        at: At::Stat { stat, of: None },
        label: "{value}".into(),
        ..Reference::default()
    };
    let mut c = on_rows(
        ChartKind::Column,
        &[
            &["a", "6", "4"],
            &["b", "15", "5"],
            &["c", "32", "-2"],
            &["d", "30", "10"],
        ],
    );
    c.options.bars.stacking = Stacking::Stacked;
    c.options.value_axis.range = Some((0.0, 50.0));
    c.references = vec![
        at(1, Stat::Max),
        at(2, Stat::Min),
        at(3, Stat::Median),
        at(4, Stat::Average),
    ];
    let g = draw(&c);
    assert_eq!(text(&g, 1), "40", "Max");
    assert_eq!(text(&g, 2), "10", "Min");
    assert_eq!(text(&g, 3), "25", "Median");
    assert_eq!(text(&g, 4), "25", "Average");

    let mut p = on_rows(ChartKind::Column, &[&["a", "6", "-4"], &["b", "5", "5"]]);
    p.options.bars.stacking = Stacking::Percent;
    p.references = vec![at(1, Stat::Average)];
    let g = draw(&p);
    assert_eq!(text(&g, 1), "30%", "shares of the absolute totals");
}

/// Cells near `f64::MAX`, grouped or stacked, leave every part's geometry
/// finite: a cell past `MAX_AXIS_VALUE` is left out as not a number.
/// flip: `drawn_number` without its bound → fails at "finite".
#[test]
fn cells_near_the_float_limit_draw_finite_geometry() {
    let huge = format!("1{}", "0".repeat(308));
    let low = format!("-{huge}");
    for stacking in [Stacking::Apart, Stacking::Stacked] {
        let mut c = on_rows(
            ChartKind::Column,
            &[&["a", &huge, &huge], &["b", &low, "3"], &["c", "2", "4"]],
        );
        c.options.bars.stacking = stacking;
        let g = draw(&c);
        for p in &g.parts {
            let b = drawn_box(p);
            assert!(
                [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
                    && p.transform.as_coeffs().iter().all(|v| v.is_finite()),
                "{stacking:?}: {:?} finite",
                p.key
            );
        }
        assert!(
            g.left_out.iter().any(|n| n.contains("not a number")),
            "said"
        );
    }
}

/// A typed range a hundred-billionth wide is a range the chart keeps, and a
/// cell or reference far past it still draws finite geometry, on every kind.
/// flip: `typed_range_ok` with an absolute span floor → fails at "kept";
/// `Ticks::t` without its band → fails at "finite".
#[test]
fn a_thin_typed_range_keeps_far_values_finite() {
    let huge = format!("1{}", "0".repeat(300));
    for kind in [
        ChartKind::Column,
        ChartKind::Line,
        ChartKind::Area,
        ChartKind::Scatter,
        ChartKind::Waterfall,
    ] {
        let mut c = Chart::sample(kind);
        c.options.value_axis.range = Some((1e-11, 4e-11));
        if kind == ChartKind::Scatter {
            c.options.category_axis.range = Some((1e-11, 4e-11));
        }
        assert_eq!(c.validate(), Ok(()), "{kind:?}: kept");
        for cell in c.table.rows[0].iter_mut().skip(1) {
            cell.clone_from(&huge);
        }
        c.references = vec![super::Reference {
            id: 1,
            at: super::At::Value(1e300),
            ..Default::default()
        }];
        let g = draw(&c);
        for p in &g.parts {
            let b = drawn_box(p);
            assert!(
                [b.x0, b.y0, b.x1, b.y1].iter().all(|v| v.is_finite())
                    && p.transform.as_coeffs().iter().all(|v| v.is_finite()),
                "{kind:?}: {:?} finite",
                p.key
            );
        }
    }
}

/// A pie repeating a category draws both slices in the colour the card lists
/// for that name, its first slice's.
/// flip: `pie_slices` filling a repeat at its own place → fails at "the second a".
#[test]
fn a_repeated_slice_name_wears_its_first_slices_colour() {
    let c = on_rows(ChartKind::Pie, &[&["a", "10"], &["b", "5"], &["a", "3"]]);
    let listed = crate::chart::named_marks(&c).expect("a pie names its marks");
    assert_eq!(listed.len(), 2, "fixture: the card lists a once");
    let g = draw(&c);
    let slices = all(&g, PartRole::Slice, 0);
    assert_eq!(slices.len(), 3);
    let brush = |p: &Part| p.fills.first().map(|f| f.brush.clone());
    assert_eq!(brush(slices[0]), Some(listed[0].1.clone()));
    assert_eq!(brush(slices[2]), Some(listed[0].1.clone()), "the second a");
}

/// A pie on *From variables* draws its *Other* slice in the group's colour too.
/// flip: `pie_slices` taking *Other* from the built-in palette → fails at
/// "Other bound".
#[test]
fn a_pies_other_slice_takes_the_variable_palette() {
    let mut ids = crate::IdSource::new(2);
    let vars = [ids.mint_var(), ids.mint_var()];
    let mut c = on_rows(
        ChartKind::Pie,
        &[&["a", "50"], &["b", "40"], &["c", "2"], &["d", "1"]],
    );
    c.options.slices.group_below = Some(10.0);
    let c = with_variables(&c, &vars);
    let g = draw(&c);
    let other = g
        .parts
        .iter()
        .find(|p| p.key.role == PartRole::Slice && p.name.contains("Other"))
        .expect("the small slices fold into Other");
    assert!(
        other.fills.iter().any(|f| f.brush.var().is_some()),
        "Other bound"
    );
}

/// A bubble whose size is below zero is left out and said; a scatter's note
/// names the table's row even after a row with no X.
/// flip: `scatter_clouds` naming the row by its place among the kept ones →
/// fails at "Row 2"; drawing a negative size at its absolute value → fails at
/// "a negative size".
#[test]
fn a_scatters_notes_name_the_tables_rows() {
    let mut c = Chart::sample(ChartKind::Scatter);
    c.table.rows = [["", "5", "1"], ["abc", "7", "1"], ["3", "9", "1"]]
        .iter()
        .map(|r| r.iter().map(|c| (*c).to_string()).collect())
        .collect();
    c.mapping.series.truncate(1);
    let g = draw(&c);
    assert!(
        g.left_out
            .iter()
            .any(|n| n == "Row 2: “abc” is not a number"),
        "Row 2: {:?}",
        g.left_out
    );
    let mut b = Chart::sample(ChartKind::Scatter);
    b.mapping.series.truncate(1);
    b.mapping.size = Some(ColumnId(2));
    b.table.rows[1][2] = "-40".into();
    let g = draw(&b);
    assert!(
        g.left_out.iter().any(|n| n == "Row 2: a negative size"),
        "a negative size: {:?}",
        g.left_out
    );
    assert_eq!(all(&g, PartRole::Point, 1).len(), b.table.rows.len() - 1);
}

/// A Sankey with one crowded column still gives its nodes height: the gaps
/// give way.
/// flip: `sankey` keeping the set node gap however many nodes share a column
/// → fails at "taller than 0".
#[test]
fn a_crowded_sankey_column_keeps_its_nodes() {
    let mut c = Chart::sample(ChartKind::Sankey);
    let mut rows: Vec<Vec<String>> = (0..30)
        .map(|i| vec![format!("S{i}"), "Hub".into(), "10".into()])
        .collect();
    rows.push(vec!["Hub".into(), "End".into(), "300".into()]);
    c.table.rows = rows;
    let g = draw(&c);
    let nodes = all(&g, PartRole::SankeyNode, 0);
    assert!(!nodes.is_empty(), "the fixture draws nodes");
    for n in nodes {
        assert!(box_size(n).height > 0.0, "taller than 0: {}", n.name);
    }
}

/// A column chart past the mark limit in categories alone is refused, and a
/// line chart's category ticks are thinned with its labels.
/// flip: `bars` counting only bars → fails at "refused"; `category_labels`
/// marking every category → fails at "thinned".
#[test]
fn categories_count_toward_the_limits() {
    let rows: Vec<Vec<String>> = (0..3_000)
        .map(|i| vec![format!("c{i}"), "1".into()])
        .collect();
    let mut c = Chart::sample(ChartKind::Column);
    c.table.rows = rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.resize(4, String::new());
            r
        })
        .collect();
    c.mapping.series.clear();
    c.options.category_axis.ticks = true;
    assert!(
        matches!(
            generate(&c, kurbo::Size::new(480.0, 280.0), "Inter"),
            Err(Refusal::TooManyMarks {
                what: "categories",
                ..
            })
        ),
        "refused"
    );
    c.kind = ChartKind::Line;
    let g = draw(&c);
    let ticks = all(&g, PartRole::Tick, 1).len();
    let labels = all(&g, PartRole::CategoryLabel, 0).len();
    assert!(
        ticks <= labels.max(1),
        "thinned: {ticks} ticks, {labels} labels"
    );
}

/// A turned value label at the axis's end stays inside its axis frame, so it
/// is not drawn over the legend above the plot.
/// flip: `turned_label` centring every label on its tick → fails at "inside".
#[test]
fn a_turned_end_label_stays_inside_its_axis() {
    let mut c = Chart::sample(ChartKind::Column);
    for r in &mut c.table.rows {
        for cell in &mut r[1..] {
            let v: f64 = cell.parse().unwrap();
            *cell = format!("{}", v * 25_000.0);
        }
    }
    c.options.value_axis.angle = LabelAngle::Upright;
    let g = generate(&c, kurbo::Size::new(300.0, 200.0), "Inter").unwrap();
    let axis = world_box(&g, part(&g, PartRole::ValueAxis, 0, 0).unwrap());
    let labels = all(&g, PartRole::TickLabel, 0);
    assert!(!labels.is_empty(), "the fixture");
    for l in labels {
        let b = world_box(&g, l);
        assert!(
            b.y0 >= axis.y0 - 1e-6 && b.y1 <= axis.y1 + 1e-6,
            "inside: {} at {b:?}, the axis {axis:?}",
            l.name
        );
    }
}

/// An axis title longer than its axis is cut with an ellipsis to the axis's
/// length, so it stays inside the chart.
/// flip: `within` returning the title whole → fails at "inside the chart".
#[test]
fn a_long_axis_title_is_cut_to_its_axis() {
    let mut c = Chart::sample(ChartKind::Column);
    c.options.value_axis.title = "Revenue in thousands of dollars per month".into();
    let size = kurbo::Size::new(300.0, 160.0);
    let g = generate(&c, size, "Inter").unwrap();
    let t = part(&g, PartRole::AxisTitle, 0, 0).expect("a title");
    let b = world_box(&g, t);
    assert!(
        b.y0 >= -1e-6 && b.y1 <= size.height + 1e-6,
        "inside the chart: {b:?}"
    );
    match &t.kind {
        crate::node::NodeKind::Text { content, .. } => assert!(content.ends_with('…')),
        other => panic!("a text: {other:?}"),
    }
}

/// A pie's slices and a grouped scatter's groups draw the colours *From
/// variables* binds by name, and read back as bound.
/// flip: `pie_slices` taking the palette whatever is styled → fails at "the
/// slice draws the binding".
#[test]
fn named_marks_draw_their_bound_colours() {
    let mut ids = crate::IdSource::new(2);
    let vars = [ids.mint_var(), ids.mint_var()];
    let pie = with_variables(&Chart::sample(ChartKind::Pie), &vars);
    assert_eq!(bound_variables(&pie).map(|v| v.len()), Some(6));
    let g = draw(&pie);
    let slices = all(&g, PartRole::Slice, 0);
    assert!(!slices.is_empty());
    for s in slices {
        assert!(
            s.fills.iter().any(|f| f.brush.var().is_some()),
            "the slice draws the binding: {}",
            s.name
        );
    }
    let mut scatter = Chart::sample(ChartKind::Scatter);
    scatter.mapping.series.truncate(1);
    scatter.mapping.group = Some(ColumnId(2));
    let scatter = with_variables(&scatter, &vars);
    let g = draw(&scatter);
    let points = g
        .parts
        .iter()
        .filter(|p| p.key.role == PartRole::Point)
        .collect::<Vec<_>>();
    assert!(!points.is_empty());
    assert!(
        points
            .iter()
            .all(|p| p.fills.iter().any(|f| f.brush.var().is_some())),
        "the groups draw the binding"
    );
}

/// Generated keys stay apart whatever the column ids: a grouped scatter whose
/// Y column's id equals a group's still lights that group, and a *Below zero*
/// legend entry beside a series at `u32::MAX` keys its parts apart.
/// flip: `generate_on` naming a scatter's Y column among its series → fails
/// at "lit"; the below-zero entry keyed `u32::MAX` → fails at "distinct".
#[test]
fn generated_keys_never_meet_a_column_id() {
    use crate::chart::Highlighted;
    let mut scatter = Chart::sample(ChartKind::Scatter);
    scatter.mapping.series.truncate(1);
    scatter.mapping.group = Some(ColumnId(2));
    let y = scatter.mapping.series[0];
    let at = scatter.table.index_of(y).unwrap();
    let clash = ColumnId(crate::chart::MAX_COLUMNS as u32);
    scatter.table.columns[at].id = clash;
    scatter.mapping.series = vec![clash];
    assert_eq!(scatter.validate(), Ok(()), "the fixture");
    let g_at = scatter.table.index_of(ColumnId(2)).unwrap();
    let first = scatter.table.rows[0][g_at].clone();
    // By key: a lit series is drawn last.
    let points = |c: &Chart| -> Vec<crate::variable::BrushSource> {
        let mut ps: Vec<(PartKey, crate::variable::BrushSource)> = draw(c)
            .parts
            .iter()
            .filter(|p| p.key.role == PartRole::Point)
            .map(|p| (p.key, p.fills[0].brush.clone()))
            .collect();
        ps.sort_by_key(|(k, _)| *k);
        ps.into_iter().map(|(_, b)| b).collect()
    };
    let plain = points(&scatter);
    scatter.highlight.target = Highlighted::Series(vec![first]);
    let lit = points(&scatter);
    assert!(
        plain.iter().zip(&lit).any(|(a, b)| a != b),
        "lit: the highlight changes some point"
    );
    assert!(
        plain.iter().zip(&lit).any(|(a, b)| a == b),
        "the group keeps its colour"
    );

    let mut c = Chart::sample(ChartKind::Column);
    c.table.columns[3].id = ColumnId(u32::MAX);
    c.mapping.series = vec![ColumnId(1), ColumnId(2), ColumnId(u32::MAX)];
    c.table.rows[0][3] = "-5".into();
    c.options.below_zero = Some(crate::variable::BrushSource::Literal(crate::Brush::Solid(
        peniko::Color::from_rgb8(0xC0, 0x39, 0x2B),
    )));
    assert_eq!(c.validate(), Ok(()), "the fixture");
    let g = draw(&c);
    let mut keys: Vec<PartKey> = g.parts.iter().map(|p| p.key).collect();
    let n = keys.len();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), n, "distinct");
}

/// A table of the named columns, numbered by `ids`, with one row of `cells`.
fn set_table(columns: &[(u32, &str)], cells: &[&str]) -> Table {
    Table {
        columns: columns
            .iter()
            .map(|(id, name)| Column {
                id: ColumnId(*id),
                name: (*name).into(),
            })
            .collect(),
        rows: vec![cells.iter().map(|c| (*c).into()).collect()],
    }
}

/// A data set's id for these tests.
fn set_id(seq: u64) -> crate::list::DataSetId {
    crate::list::DataSetId(crate::NodeId { actor: 7, seq })
}

/// A chart moved between two sets keeps a column only under the same id and
/// name, else finds it by name: *Sales* at id 1 in one set lands on id 3 in
/// the other, whose id 1 is another number column.
/// flip: `Chart::reading`'s `onto` keeping a matching id whatever its name →
/// fails at "found by name".
#[test]
fn a_chart_moved_between_sets_follows_a_column_by_name() {
    let a = set_table(
        &[(0, "Month"), (1, "Sales"), (2, "Cost")],
        &["Jan", "4", "2"],
    );
    let b = set_table(
        &[(0, "Month"), (1, "Visits"), (2, "Cost"), (3, "Sales")],
        &["Jan", "90", "2", "4"],
    );
    let mut chart = Chart::sample(ChartKind::Column).reading(set_id(1), &a);
    chart.mapping.category = Some(ColumnId(0));
    chart.mapping.series = vec![ColumnId(1)];
    let moved = chart.reading(set_id(2), &b);
    assert_eq!(moved.mapping.series, [ColumnId(3)], "found by name");
    assert_eq!(
        moved.mapping.category,
        Some(ColumnId(0)),
        "same id and name"
    );
}

/// A reference at a statistic of one series follows that series onto a new
/// set by name, and falls back to every series shown when its column goes.
/// flip: `Chart::reading` carrying the references unmoved → fails at "follows
/// Sales"; `without_column` leaving them → fails at "every series".
#[test]
fn a_reference_statistic_follows_its_column() {
    use crate::chart::{At, Reference, Stat};
    let a = set_table(
        &[(0, "Month"), (1, "Sales"), (2, "Cost")],
        &["Jan", "4", "2"],
    );
    let b = set_table(
        &[(0, "Month"), (1, "Cost"), (2, "Sales")],
        &["Jan", "2", "4"],
    );
    let mut chart = Chart::sample(ChartKind::Column).reading(set_id(1), &a);
    chart.mapping.series = vec![ColumnId(1), ColumnId(2)];
    let stat = |of| At::Stat {
        stat: Stat::Average,
        of,
    };
    chart.references.push(Reference {
        id: 1,
        at: stat(Some(ColumnId(1))),
        ..Reference::default()
    });
    let moved = chart.reading(set_id(2), &b);
    assert_eq!(
        moved.references[0].at,
        stat(Some(ColumnId(2))),
        "follows Sales"
    );
    let at = moved.table.index_of(ColumnId(2)).unwrap();
    let cut = moved.without_column(at);
    assert_eq!(cut.references[0].at, stat(None), "every series");
}

/// On the set it reads, a chart whose mapping draws no series keeps it through
/// an edit of the set rather than having it guessed again.
/// flip: `Chart::reading` guessing whenever no series survives → fails at
/// "the person's mapping kept".
#[test]
fn an_edit_of_its_set_keeps_a_chart_with_no_series() {
    let t = set_table(
        &[(0, "Month"), (1, "Region"), (2, "Sales"), (3, "Cost")],
        &["Jan", "North", "4", "2"],
    );
    let mut chart = Chart::sample(ChartKind::Column).reading(set_id(1), &t);
    chart.mapping = Mapping {
        category: Some(ColumnId(1)),
        ..Mapping::default()
    };
    let mut edited = t.clone();
    edited.rows[0][2] = "5".into();
    let after = chart.reading(set_id(1), &edited);
    assert_eq!(after.mapping, chart.mapping, "the person's mapping kept");
    assert_eq!(after.table, edited);
    let moved = chart.reading(set_id(2), &edited);
    assert!(!moved.mapping.series.is_empty(), "guessed on another set");
}

/// A chart on a set with no number column draws nothing, and once an edit of
/// the set writes numbers, its mapping is guessed again.
/// flip: `Chart::reading` without the `offered` check → fails at "guessed once
/// numbers arrive".
#[test]
fn a_chart_whose_set_offered_nothing_guesses_once_numbers_arrive() {
    let blank = set_table(&[(0, "Month"), (1, "Sales")], &["Jan", ""]);
    let chart = Chart::sample(ChartKind::Column).reading(set_id(1), &blank);
    assert!(chart.mapping.series.is_empty(), "fixture: nothing to draw");
    let mut filled = blank.clone();
    filled.rows[0][1] = "5".into();
    let after = chart.reading(set_id(1), &filled);
    assert_eq!(
        after.mapping.series,
        vec![ColumnId(1)],
        "guessed once numbers arrive"
    );
}

/// A waterfall walks its steps from the running total, draws a named total
/// from zero, adds the final total, colours by step, and says when a total's
/// own cell disagrees with the walk.
/// flip: `walk` starting each step at zero → fails at "COGS starts at
/// Revenue's end".
#[test]
fn a_waterfall_walks_its_steps() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let mut chart = Chart::sample(ChartKind::Waterfall);
    let col = chart.mapping.series[0].0;
    let g = draw(&chart);
    let steps = all(&g, PartRole::Bar, col);
    assert_eq!(steps.len(), 7, "six rows and the final total");
    let named = |n: &str| {
        *steps
            .iter()
            .find(|p| p.name == format!("Step {n}"))
            .unwrap()
    };
    let (rev, cogs, gross) = (named("Revenue"), named("COGS"), named("Gross"));
    let top = |p: &Part| drawn_box(p).y0;
    let bottom = |p: &Part| drawn_box(p).y1;
    assert!((bottom(cogs) - top(rev)).abs() > 1.0, "COGS floats");
    assert!(
        (top(cogs) - top(rev)).abs() < 0.5,
        "COGS starts at Revenue's end"
    );
    assert!(
        (bottom(gross) - bottom(rev)).abs() < 0.5,
        "a total stands on zero"
    );
    let blue = crate::chart::Waterfall::starting(crate::chart::Step::Increase, false);
    let slate = crate::chart::Waterfall::starting(crate::chart::Step::Total, false);
    assert_eq!(rev.fills[0].brush, solid(blue));
    assert_eq!(gross.fills[0].brush, solid(slate));
    assert!(named("Net").name.ends_with("Net"));
    chart.table.rows[2][1] = "250".into();
    let g = draw(&chart);
    assert!(
        g.left_out
            .iter()
            .any(|l| l == "Gross: the table says 250, the steps sum to 240"),
        "{:?}",
        g.left_out
    );
}

/// A horizontal waterfall fades each step from its far end: a rising step is
/// full at its right end, a falling one at its left, and a total stands on
/// zero.
/// flip: the fade's `(true, true)` arm swapped → fails at "a rise full at its
/// right end"; `(true, false)` swapped → "a fall full at its left end".
#[test]
fn a_horizontal_waterfall_fades_from_each_steps_far_end() {
    let mut chart = Chart::sample(ChartKind::Waterfall);
    chart.options.waterfall.horizontal = true;
    chart.options.fade.on = true;
    let col = chart.mapping.series[0].0;
    let g = draw(&chart);
    let steps = all(&g, PartRole::Bar, col);
    let named = |n: &str| {
        *steps
            .iter()
            .find(|p| p.name == format!("Step {n}"))
            .unwrap()
    };
    let (rev, gross) = (drawn_box(named("Revenue")), drawn_box(named("Gross")));
    assert!((gross.x0 - rev.x0).abs() < 0.5, "a total stands on zero");
    // The fade's line, its first stop the full colour.
    let line = |n: &str| {
        let crate::variable::BrushSource::Literal(crate::Brush::Gradient(gb)) =
            &named(n).fills[0].brush
        else {
            panic!("a gradient: {:?}", named(n).fills[0].brush);
        };
        let peniko::GradientKind::Linear(line) = gb.gradient.kind else {
            panic!("a linear fade");
        };
        line
    };
    let rise = line("Revenue");
    assert!(
        rise.start.x > rise.end.x,
        "a rise full at its right end: {rise:?}"
    );
    let fall = line("COGS");
    assert!(
        fall.start.x < fall.end.x,
        "a fall full at its left end: {fall:?}"
    );
}

/// *Fade* fills a bar with a gradient from its colour at the top to the share
/// at the baseline, and a bound series draws flat and says so.
/// flip: `fade_last` returning early → fails at "a gradient".
#[test]
fn fade_runs_from_the_value_to_the_baseline() {
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.fade.on = true;
    chart.options.fade.to = 25.0;
    let col = chart.mapping.series[0];
    let g = draw(&chart);
    let bar = all(&g, PartRole::Bar, col.0)[0];
    let crate::variable::BrushSource::Literal(crate::Brush::Gradient(gb)) = &bar.fills[0].brush
    else {
        panic!("a gradient: {:?}", bar.fills[0].brush);
    };
    let stops = &gb.gradient.stops;
    let alpha = |i: usize| {
        stops[i]
            .color
            .to_alpha_color::<peniko::color::Srgb>()
            .components[3]
    };
    assert!((alpha(1) - 0.25 * alpha(0)).abs() < 1e-4, "to a quarter");
    let mut ids = crate::IdSource::new(1);
    let bound = crate::chart::with_variables(&chart, &[ids.mint_var()]);
    let g = draw(&bound);
    assert!(
        g.left_out
            .iter()
            .any(|l| l.starts_with("Fades need an unbound colour")),
        "said"
    );
}

/// A waterfall whose increase colour is bound draws its increases flat and says
/// so once, naming the step kind, however many increases it has.
/// flip: `waterfall` passing the step's own name to `fade_last` → fails at the
/// count.
#[test]
fn a_waterfalls_bound_step_colour_is_said_once() {
    let mut chart = Chart::sample(ChartKind::Waterfall);
    chart.options.fade.on = true;
    let mut ids = crate::IdSource::new(1);
    chart.options.waterfall.increase = Some(crate::variable::BrushSource::Bound {
        var: ids.mint_var(),
        alpha: 1.0,
    });
    let g = draw(&chart);
    let notes: Vec<&String> = g
        .left_out
        .iter()
        .filter(|l| l.starts_with("Fades need an unbound colour"))
        .collect();
    assert_eq!(
        notes,
        ["Fades need an unbound colour: Increase draws flat"],
        "{:?}",
        g.left_out
    );
}

/// A radar's value below the axis's start is said by its table row, counted as
/// a row with no category's note counts it.
/// flip: `radar` numbering by the category's place → fails at the assert.
#[test]
fn a_radar_names_a_low_value_by_its_table_row() {
    let mut chart = Chart::sample(ChartKind::Radar);
    let col = chart.mapping.series[0];
    let at = chart.table.index_of(col).unwrap();
    let name = chart.table.columns[at].name.clone();
    chart.table.rows[0][0] = String::new();
    chart.table.rows[2][at] = "2".into();
    chart.options.value_axis.range = Some((10.0, 1000.0));
    let g = draw(&chart);
    assert!(g.left_out.iter().any(|l| l == "Row 1: no category"));
    assert!(
        g.left_out
            .iter()
            .any(|l| *l == format!("{name}, row 3: below the axis's start")),
        "{:?}",
        g.left_out
    );
}

/// A radar value past a typed range's end is drawn on the outer ring and
/// said, as one below the start is.
/// flip: `radar` without its past-the-end arm → fails at "past the end".
#[test]
fn a_radar_names_a_value_past_the_axis_end() {
    let mut chart = Chart::sample(ChartKind::Radar);
    let col = chart.mapping.series[0];
    let at = chart.table.index_of(col).unwrap();
    let name = chart.table.columns[at].name.clone();
    chart.table.rows[2][at] = "400".into();
    chart.options.value_axis.range = Some((0.0, 1000.0));
    assert!(
        !draw(&chart)
            .left_out
            .iter()
            .any(|l| l.contains("past the axis's end")),
        "inside the range, nothing is said"
    );
    chart.options.value_axis.range = Some((0.0, 50.0));
    let g = draw(&chart);
    assert!(
        g.left_out
            .iter()
            .any(|l| *l == format!("{name}, row 3: past the axis's end")),
        "past the end: {:?}",
        g.left_out
    );
}

/// Under a typed value range narrower than the data, bars and waterfall
/// steps end at the plot's edge, lines and points draw in series frames that
/// clip there, and the card says so once; a range holding the data cuts and
/// says nothing.
/// flip: `bar_marks` without its clamp → fails at "inside the plot";
/// `axes` never setting `cut` → fails at "clips".
#[test]
fn marks_past_a_typed_range_stay_in_the_plot() {
    let said = "Values past the axis's range are cut at the plot's edge";
    let plot_of = |g: &Generated| {
        let s = box_size(part(g, PartRole::Plot, 0, 0).expect("a plot"));
        kurbo::Rect::from_origin_size(kurbo::Point::ZERO, s).inflate(1e-6, 1e-6)
    };
    for kind in [ChartKind::Column, ChartKind::Bar, ChartKind::Waterfall] {
        let mut chart = Chart::sample(kind);
        chart.options.value_axis.range = Some((-1e6, 1e6));
        let g = draw(&chart);
        assert!(!g.left_out.iter().any(|l| l == said), "{kind:?}: held");
        // The sample's values run well past 2 and stand on zero, under 1.
        chart.options.value_axis.range = Some((1.0, 2.0));
        let g = draw(&chart);
        let plot = plot_of(&g);
        let bars: Vec<&Part> = g
            .parts
            .iter()
            .filter(|p| p.key.role == PartRole::Bar)
            .collect();
        assert!(!bars.is_empty(), "{kind:?}: bars drawn");
        for b in bars {
            let r = drawn_box(b);
            assert!(
                plot.contains(r.origin()) && plot.contains(kurbo::Point::new(r.x1, r.y1)),
                "{kind:?}: {} inside the plot {plot:?}: {r:?}",
                b.name
            );
        }
        assert_eq!(
            g.left_out.iter().filter(|l| *l == said).count(),
            1,
            "{kind:?}: {:?}",
            g.left_out
        );
    }
    for kind in [ChartKind::Line, ChartKind::Area, ChartKind::Scatter] {
        let mut chart = Chart::sample(kind);
        let frames = |c: &Chart| -> Vec<bool> {
            draw(c)
                .parts
                .iter()
                .filter(|p| p.key.role == PartRole::Series && p.key.index == 0)
                .map(|p| p.clip)
                .collect()
        };
        chart.options.value_axis.range = Some((-1e6, 1e6));
        assert!(frames(&chart).iter().all(|c| !c), "{kind:?}: held");
        chart.options.value_axis.range = Some((1.0, 2.0));
        let clips = frames(&chart);
        assert!(
            !clips.is_empty() && clips.iter().all(|c| *c),
            "{kind:?}: clips"
        );
        assert!(draw(&chart).left_out.iter().any(|l| l == said));
    }
    let mut scatter = Chart::sample(ChartKind::Scatter);
    scatter.options.category_axis.range = Some((1.0, 2.0));
    assert!(
        draw(&scatter).left_out.iter().any(|l| l == said),
        "a typed X range cuts too"
    );
}

/// A radar draws a spoke per category, rings at the ticks and a closed shape
/// per series, in a square; fewer than three categories draw nothing and say
/// so. flip: `radar` skipping the series shapes → fails at "a shape".
#[test]
fn a_radar_draws_spokes_rings_and_shapes() {
    let mut chart = Chart::sample(ChartKind::Radar);
    chart.options.radar.filled = true;
    let g = draw(&chart);
    let spokes = all(&g, PartRole::Gridline, 1);
    assert_eq!(spokes.len(), 6, "a spoke a category");
    assert!(!all(&g, PartRole::Gridline, 0).is_empty(), "rings");
    let col = chart.mapping.series[0].0;
    assert!(part(&g, PartRole::Line, col, 0).is_some(), "a shape");
    assert!(part(&g, PartRole::Area, col, 0).is_some(), "filled");
    let frame = part(&g, PartRole::PieFrame, 0, 0).unwrap();
    let b = drawn_box(frame);
    assert!((b.width() - b.height()).abs() < 1e-6, "a square");
    chart.table.rows.truncate(2);
    let g = draw(&chart);
    assert!(part(&g, PartRole::Line, col, 0).is_none());
    assert!(
        g.left_out
            .iter()
            .any(|l| l == "A radar needs at least 3 categories")
    );
}

/// Lollipops draw a stem and a head in each bar's place, refuse stacking, and
/// connected join each band's heads.
/// flip: `bar_marks` ignoring the shape → fails at "a stem".
#[test]
fn lollipops_draw_stems_and_heads() {
    use crate::chart::BarShape;
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.shape = BarShape::Lollipops;
    let col = chart.mapping.series[0].0;
    let g = draw(&chart);
    assert!(part(&g, PartRole::Stem, col, 0).is_some(), "a stem");
    assert!(part(&g, PartRole::Head, col, 0).is_some(), "a head");
    chart.options.bars.connect = true;
    let g = draw(&chart);
    assert_eq!(
        g.parts
            .iter()
            .filter(|p| p.key.role == PartRole::Connector)
            .count(),
        6,
        "a line a band"
    );
    chart.options.bars.stacking = Stacking::Stacked;
    assert_eq!(
        chart.validate(),
        Err(crate::chart::ChartRule::LollipopsStack)
    );
}

/// A dumbbell's heads all sit on their band's centre, inside the plot.
/// flip: `bar_marks` giving a connected series its own slot → fails at "on the
/// first series' centre".
#[test]
fn a_dumbbell_centres_every_series_on_its_band() {
    use crate::chart::BarShape;
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.shape = BarShape::Lollipops;
    chart.options.bars.connect = true;
    assert!(chart.mapping.series.len() >= 2, "a sample with two series");
    let g = draw(&chart);
    let plot = box_size(part(&g, PartRole::Plot, 0, 0).unwrap());
    let first = chart.mapping.series[0].0;
    let bands = all(&g, PartRole::Bar, first).len();
    assert!(bands > 1, "the fixture draws several bands");
    for s in &chart.mapping.series[1..] {
        for c in 0..bands as u32 {
            let a = drawn_box(part(&g, PartRole::Bar, first, c).unwrap());
            let b = drawn_box(part(&g, PartRole::Bar, s.0, c).unwrap());
            assert!(
                (a.center().x - b.center().x).abs() < 1e-6,
                "on the first series' centre at band {c}"
            );
            assert!(b.x1 <= plot.width + 1e-6, "inside the plot at band {c}");
        }
    }
}

/// A highlight mutes every other bar, drops their value labels while
/// *Highlighted only* is on, and a name the table lacks highlights nothing.
/// flip: `apply_highlight` returning early → fails at "the others muted".
#[test]
fn a_highlight_mutes_the_others() {
    use crate::chart::Highlighted;
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.values.position = ValuePosition::Outside;
    chart.highlight.target = Highlighted::Categories(vec!["Apr".into()]);
    let g = draw(&chart);
    let first = chart.mapping.series[0].0;
    let bars = all(&g, PartRole::Bar, first);
    let muted = chart.muted();
    let apr = bars.iter().find(|p| p.name.ends_with("Apr")).unwrap();
    let jan = bars.iter().find(|p| p.name.ends_with("Jan")).unwrap();
    assert_ne!(
        apr.fills[0].brush, muted,
        "the highlighted bar keeps its colour"
    );
    assert_eq!(jan.fills[0].brush, muted, "the others muted");
    let labels = all(&g, PartRole::ValueLabel, first);
    assert_eq!(labels.len(), 1, "values on the highlighted only");
    chart.highlight.target = Highlighted::Categories(vec!["Nope".into()]);
    let g = draw(&chart);
    let jan = all(&g, PartRole::Bar, first)
        .into_iter()
        .find(|p| p.name.ends_with("Jan"))
        .unwrap();
    assert_ne!(jan.fills[0].brush, muted, "a stale name greys out nothing");
}

/// A highlighted line series moves over the muted ones with everything under
/// it, the others keeping their order, and no part is lost or doubled.
/// flip: `apply_highlight` putting the lit series first → fails at "over the
/// muted".
#[test]
fn a_lit_series_draws_over_the_muted_ones() {
    use crate::chart::Highlighted;
    let mut chart = Chart::sample(ChartKind::Line);
    chart.options.values.position = ValuePosition::Outside;
    let plain = draw(&chart);
    let names: Vec<String> = chart
        .mapping
        .series
        .iter()
        .map(|c| {
            chart.table.columns[chart.table.index_of(*c).unwrap()]
                .name
                .clone()
        })
        .collect();
    assert!(names.len() >= 3, "the fixture has three series");
    chart.highlight.target = Highlighted::Series(vec![names[0].clone()]);
    chart.highlight.values_only = false;
    let lit = draw(&chart);
    let keys = |g: &Generated| {
        let mut k: Vec<PartKey> = g.parts.iter().map(|p| p.key).collect();
        k.sort();
        k
    };
    assert_eq!(keys(&lit), keys(&plain), "the same parts");
    let frames = |g: &Generated| -> Vec<u32> {
        g.parts
            .iter()
            .filter(|p| p.key.role == PartRole::Series && p.key.index == 0)
            .map(|p| p.key.series)
            .collect()
    };
    let (before, after) = (frames(&plain), frames(&lit));
    let first = chart.mapping.series[0].0;
    let rest: Vec<u32> = before.iter().copied().filter(|s| *s != first).collect();
    assert_eq!(after, [rest, vec![first]].concat(), "over the muted");
    // Every part still follows its parent.
    for (i, p) in lit.parts.iter().enumerate() {
        if let Some(parent) = p.parent {
            assert!(
                lit.parts[..i].iter().any(|q| q.key == parent),
                "{:?} before its parent",
                p.key
            );
        }
    }
}

/// A waterfall's final total switched off stays off through a save and through
/// an edit carried to another chart of a selection.
/// flip: `Waterfall::final_total` skipped when `None` → fails at "read back off".
#[test]
fn a_final_total_switched_off_stays_off() {
    let on = Chart::sample(ChartKind::Waterfall).options;
    let mut off = on.clone();
    off.waterfall.final_total = None;
    let json = serde_json::to_string(&off).unwrap();
    let back: crate::chart::Options = serde_json::from_str(&json).unwrap();
    assert_eq!(back.waterfall.final_total, None, "read back off");
    let carried = crate::chart::Options::carried(&on, &off, &on);
    assert_eq!(carried.waterfall.final_total, None, "carried off");
    // A key the edit skips still goes back to its default.
    let mut ink = on.clone();
    ink.below_zero = Some(crate::variable::BrushSource::Literal(crate::Brush::Solid(
        peniko::Color::BLACK,
    )));
    let carried = crate::chart::Options::carried(&ink, &on, &ink);
    assert_eq!(carried.below_zero, None, "an unset colour carried");
}

/// A highlight on a waterfall lights the step it names though a blank row
/// before it is skipped, and the final total is a step it can name.
/// flip: `generate_on` naming a waterfall's marks by `data.categories` → fails
/// at "Tax lit".
#[test]
fn a_waterfall_highlight_counts_its_steps() {
    use crate::chart::Highlighted;
    let mut chart = Chart::sample(ChartKind::Waterfall);
    let other = chart
        .table
        .rows
        .iter()
        .position(|r| r[0] == "Other")
        .unwrap();
    chart.table.rows[other][1] = String::new();
    chart.highlight.target = Highlighted::Categories(vec!["Tax".into()]);
    let g = draw(&chart);
    let muted = chart.muted();
    let step = |name: &str| {
        g.parts
            .iter()
            .find(|p| p.key.role == PartRole::Bar && p.name == format!("Step {name}"))
            .unwrap_or_else(|| panic!("a step named {name}"))
    };
    assert_ne!(step("Tax").fills[0].brush, muted, "Tax lit");
    assert_eq!(step("Opex").fills[0].brush, muted, "Opex muted");
    let total = chart.options.waterfall.final_total.clone().unwrap();
    chart.highlight.target = Highlighted::Categories(vec![total.clone()]);
    let g = draw(&chart);
    let lit = g
        .parts
        .iter()
        .find(|p| p.key.role == PartRole::Bar && p.name == format!("Step {total}"))
        .unwrap();
    assert_ne!(lit.fills[0].brush, muted, "the final total lit");
}

/// A series highlight on a waterfall leaves its step-kind swatches as they are.
/// flip: `apply_highlight` reading a waterfall swatch as a series → fails at
/// "swatch unchanged".
#[test]
fn a_waterfall_series_highlight_leaves_its_swatches() {
    use crate::chart::Highlighted;
    let mut chart = Chart::sample(ChartKind::Waterfall);
    let plain = draw(&chart);
    let col = chart.mapping.series[0];
    let name = chart.table.column(col).unwrap().name.clone();
    chart.highlight.target = Highlighted::Series(vec![name]);
    let lit = draw(&chart);
    let swatches = |g: &Generated| -> Vec<Vec<crate::variable::BrushSource>> {
        g.parts
            .iter()
            .filter(|p| p.key.role == PartRole::LegendSwatch)
            .map(|p| p.fills.iter().map(|f| f.brush.clone()).collect())
            .collect()
    };
    assert_eq!(swatches(&plain).len(), 3, "three step swatches");
    assert_eq!(swatches(&lit), swatches(&plain), "swatch unchanged");
}

/// A lit radar or scatter series draws over the muted ones.
/// flip: `apply_highlight` moving only line and area series → fails at "drawn
/// last".
#[test]
fn a_lit_radar_or_scatter_series_draws_last() {
    use crate::chart::Highlighted;
    for kind in [ChartKind::Radar, ChartKind::Scatter] {
        let mut chart = Chart::sample(kind);
        chart.options.radar.filled = true;
        let first = chart.mapping.series[0];
        assert!(chart.mapping.series.len() >= 2, "{kind:?}: two series");
        let name = chart.table.column(first).unwrap().name.clone();
        chart.highlight.target = Highlighted::Series(vec![name]);
        let g = draw(&chart);
        let at = |s: u32| {
            g.parts
                .iter()
                .position(|p| {
                    p.key
                        == PartKey {
                            role: PartRole::Series,
                            series: s,
                            index: 0,
                        }
                })
                .unwrap_or_else(|| panic!("{kind:?}: series {s} drawn"))
        };
        let lit = at(first.0);
        for other in &chart.mapping.series[1..] {
            assert!(lit > at(other.0), "{kind:?}: drawn last");
        }
    }
}

/// A highlight on lollipops mutes the other stems and heads, which carry the
/// colour; the slot frame has none.
/// flip: `apply_highlight`'s `lit` leaving out `Head` → fails at "a head muted".
#[test]
fn a_lollipop_highlight_mutes_stems_and_heads() {
    use crate::chart::Highlighted;
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.shape = crate::chart::BarShape::Lollipops;
    chart.highlight.target = Highlighted::Categories(vec!["Apr".into()]);
    let g = draw(&chart);
    let muted = chart.muted();
    let first = chart.mapping.series[0].0;
    let jan = 0;
    let head = part(&g, PartRole::Head, first, jan).expect("a head");
    let stem = part(&g, PartRole::Stem, first, jan).expect("a stem");
    assert_eq!(head.fills[0].brush, muted, "a head muted");
    assert_eq!(stem.fills[0].brush, muted, "a stem muted");
    let apr = 3;
    let lit = part(&g, PartRole::Head, first, apr).expect("Apr's head");
    assert_ne!(lit.fills[0].brush, muted, "the highlighted head");
}

/// A one-series column chart coloured by category gives each bar its
/// category's colour and lists the categories in its legend.
/// flip: `by_category` answering false → fails at "a colour per bar".
#[test]
fn bars_coloured_by_category_differ() {
    let mut chart = Chart::sample(ChartKind::Column);
    chart.mapping.series.truncate(1);
    chart.options.by_category = true;
    let g = draw(&chart);
    let bars = all(&g, PartRole::Bar, chart.mapping.series[0].0);
    assert_ne!(
        bars[0].fills[0].brush, bars[1].fills[0].brush,
        "a colour per bar"
    );
    let swatches = g
        .parts
        .iter()
        .filter(|p| p.key.role == PartRole::LegendSwatch)
        .count();
    assert_eq!(swatches, 6, "the legend lists the categories");
}

/// *Colour below zero* draws a negative bar in its colour, and a line's run
/// below the baseline again inside a frame that clips there.
/// flip: `bar_fill` ignoring `below_zero` → fails at "the loss".
#[test]
fn below_zero_takes_its_own_colour() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let red = solid(peniko::Color::from_rgb8(0xC0, 0x39, 0x2B));
    let mut chart = Chart::sample(ChartKind::Column);
    chart.table.rows[2][3] = "-11".into();
    chart.options.below_zero = Some(red.clone());
    let profit = chart.mapping.series[2].0;
    let g = draw(&chart);
    let mar = all(&g, PartRole::Bar, profit)
        .into_iter()
        .find(|p| p.name.ends_with("Mar"))
        .unwrap();
    assert_eq!(mar.fills[0].brush, red, "the loss");
    chart.kind = ChartKind::Line;
    let g = draw(&chart);
    let frame = part(&g, PartRole::Series, profit, 1).expect("a clipped frame");
    assert!(frame.clip);
    let copy = part(&g, PartRole::Line, profit, 1).expect("the run again");
    assert_eq!(copy.strokes[0].brush, red);
}

/// A reference line at a typed value and at the average draws over the marks
/// with its label; one past a typed range is left out and said; a band draws
/// under the marks.
/// flip: `reference_lines` skipping the range check → fails at "said".
#[test]
fn references_draw_and_say_when_outside() {
    use crate::chart::{At, RefKind, Reference, Stat};
    let mut chart = Chart::sample(ChartKind::Column);
    chart.references = vec![
        Reference {
            id: 1,
            at: At::Value(50.0),
            label: "Target {value}".into(),
            ..Reference::default()
        },
        Reference {
            id: 2,
            at: At::Stat {
                stat: Stat::Average,
                of: None,
            },
            label: "Average".into(),
            ..Reference::default()
        },
        Reference {
            id: 3,
            kind: RefKind::Band,
            at: At::Value(20.0),
            to: At::Value(30.0),
            label: "Normal".into(),
            ..Reference::default()
        },
    ];
    let g = draw(&chart);
    assert!(part(&g, PartRole::Reference, 0, 1).is_some(), "the target");
    assert!(part(&g, PartRole::Reference, 0, 2).is_some(), "the average");
    assert!(part(&g, PartRole::Band, 0, 3).is_some(), "the band");
    match &part(&g, PartRole::ReferenceLabel, 0, 1).unwrap().kind {
        crate::node::NodeKind::Text { content, .. } => assert_eq!(content, "Target 50"),
        other => panic!("{other:?}"),
    }
    let plot = PartKey {
        role: PartRole::Plot,
        series: 0,
        index: 0,
    };
    let order: Vec<PartRole> = g
        .parts
        .iter()
        .filter(|p| p.parent == Some(plot))
        .map(|p| p.key.role)
        .collect();
    let at = |r| order.iter().position(|x| *x == r).unwrap();
    assert!(
        at(PartRole::References) < at(PartRole::Series),
        "bands under the marks"
    );
    chart.options.value_axis.range = Some((0.0, 40.0));
    let g = draw(&chart);
    assert!(part(&g, PartRole::Reference, 0, 1).is_none());
    assert!(
        g.left_out
            .iter()
            .any(|l| l.contains("outside the axis's range")),
        "said"
    );
}

/// A reference label that would cover another's takes the line's other side,
/// and with both sides taken it is left out and said.
/// flip: `reference_label` taking a side without checking the placed labels →
/// fails at "the second moves to the other side".
#[test]
fn reference_labels_move_off_each_other() {
    use crate::chart::{At, Reference};
    let at = |id, v| Reference {
        id,
        at: At::Value(v),
        label: format!("R{id}"),
        ..Reference::default()
    };
    let mut chart = Chart::sample(ChartKind::Column);
    chart.references = vec![at(1, 50.0), at(2, 50.5)];
    let g = draw(&chart);
    let label = |g: &Generated, id| drawn_box(part(g, PartRole::ReferenceLabel, 0, id).unwrap());
    let (a, b) = (label(&g, 1), label(&g, 2));
    assert!(
        a.intersect(b).area() <= 0.0,
        "the second moves to the other side: {a:?} {b:?}"
    );
    chart.references.push(at(3, 50.2));
    let g = draw(&chart);
    assert!(part(&g, PartRole::ReferenceLabel, 0, 3).is_none());
    assert!(
        g.left_out.iter().any(|l| l.starts_with("R3:")),
        "said: {:?}",
        g.left_out
    );
}

/// On a 100% chart a statistic reference reads the shares its axis draws, so an
/// average lands inside the axis rather than at the raw values.
/// flip: `stat_of` averaging raw values on `Percent` → fails at "drawn on a 100% chart".
#[test]
fn a_statistic_on_a_100_percent_chart_reads_shares() {
    use crate::chart::{At, Reference, Stat};
    let mut chart = Chart::sample(ChartKind::Column);
    chart.options.bars.stacking = Stacking::Percent;
    chart.references = vec![Reference {
        id: 1,
        at: At::Stat {
            stat: Stat::Average,
            of: Some(chart.mapping.series[0]),
        },
        ..Reference::default()
    }];
    let g = draw(&chart);
    assert!(
        part(&g, PartRole::Reference, 0, 1).is_some(),
        "drawn on a 100% chart: {:?}",
        g.left_out
    );
}

/// A band whose far end alone is typed widens Auto by that end, and says so to the
/// card's *Take into the range* switch; a line's far end is not read.
/// flip: `typed_values` reading `at` only → fails at "the band's typed far end".
#[test]
fn a_bands_typed_far_end_is_a_typed_value() {
    use crate::chart::{At, RefAxis, RefKind, Reference};
    let band = Reference {
        kind: RefKind::Band,
        axis: RefAxis::Value,
        at: At::AxisStart,
        to: At::Value(150.0),
        ..Reference::default()
    };
    assert_eq!(
        band.typed_values().collect::<Vec<_>>(),
        [150.0],
        "the band's typed far end"
    );
    let line = Reference {
        kind: RefKind::Line,
        ..band.clone()
    };
    assert_eq!(line.typed_values().count(), 0, "a line has no far end");
}

/// An area's below-zero copy draws exactly over the run it repaints: its frame
/// starts at the baseline, and the line and area copies sit where the
/// originals do once the frame's offset is taken back.
/// flip: the copies drawn without the frame's offset taken back → fails at
/// *"over the line"*.
#[test]
fn below_zero_copies_draw_over_the_run_they_repaint() {
    let solid = |c| crate::variable::BrushSource::Literal(crate::Brush::Solid(c));
    let mut chart = Chart::sample(ChartKind::Area);
    chart.table.rows[2][3] = "-11".into();
    chart.options.below_zero = Some(solid(peniko::Color::from_rgb8(0xC0, 0x39, 0x2B)));
    let profit = chart.mapping.series[2].0;
    let g = draw(&chart);
    let frame = part(&g, PartRole::Series, profit, 1).expect("a clipped frame");
    let series = part(&g, PartRole::Series, profit, 0).expect("the series frame");
    let top = frame.transform.translation().y;
    let height = box_size(series).height;
    assert_eq!(
        frame.insets.top,
        Some(crate::container::LengthPct::Percent(top / height * 100.0)),
        "pinned at the baseline's share"
    );
    let near = |a: kurbo::Rect, b: kurbo::Rect| {
        (a.x0 - b.x0).abs() < 1e-6
            && (a.y0 - b.y0).abs() < 1e-6
            && (a.x1 - b.x1).abs() < 1e-6
            && (a.y1 - b.y1).abs() < 1e-6
    };
    for (role, what) in [
        (PartRole::Line, "over the line"),
        (PartRole::Area, "over the area"),
    ] {
        let original = part(&g, role, profit, 0).expect("the original");
        let copy = part(&g, role, profit, 1).expect("the copy");
        assert!(
            near(world_box(&g, copy), world_box(&g, original)),
            "{what}: {:?} against {:?}",
            world_box(&g, copy),
            world_box(&g, original)
        );
    }
}

/// A legend at each side sits on that side of the body, and at the top or the
/// left it comes first among the parts, the order a reflowed layout reads.
/// flip: `generate_on` reading *Top* as not first → fails at *"above"*.
#[test]
fn a_legend_sits_on_its_side_of_the_body() {
    use crate::chart::LegendPosition as P;
    for at in [P::Top, P::Bottom, P::Left, P::Right] {
        let mut chart = Chart::sample(ChartKind::Column);
        chart.options.legend.position = at;
        let g = draw(&chart);
        let legend = part(&g, PartRole::Legend, 0, 0).expect("a legend");
        let body = part(&g, PartRole::Body, 0, 0).expect("a body");
        let (l, b) = (world_box(&g, legend), world_box(&g, body));
        let (side, holds) = match at {
            P::Top => ("above", l.y1 <= b.y0),
            P::Bottom => ("below", l.y0 >= b.y1),
            P::Left => ("left of", l.x1 <= b.x0),
            _ => ("right of", l.x0 >= b.x1),
        };
        assert!(holds, "{side} the body: {l:?} against {b:?}");
        let index = |k: PartKey| g.parts.iter().position(|p| p.key == k).unwrap();
        let first = index(legend.key) < index(body.key);
        assert_eq!(first, matches!(at, P::Top | P::Left), "{side}: its order");
    }
}

/// A Sankey's alignments place a fixture's nodes in the columns each rule
/// names: A→B→C→D with a source S→D and a short sink B→E. Every flow runs
/// left to right.
/// flip: *Right* reading depth for height → fails at *"Right"*.
#[test]
fn each_sankey_alignment_places_its_columns() {
    use crate::chart::FlowAlign as A;
    let rows: &[&[&str]] = &[
        &["A", "B", "10"],
        &["B", "C", "6"],
        &["C", "D", "6"],
        &["S", "D", "3"],
        &["B", "E", "4"],
    ];
    for (align, want) in [
        (A::Left, [0, 2]),
        (A::Right, [2, 3]),
        (A::Justify, [0, 3]),
        (A::Centre, [2, 2]),
    ] {
        let mut c = on_rows(ChartKind::Sankey, rows);
        c.options.flows.align = align;
        let g = draw(&c);
        let x = |name: &str| {
            let n = all(&g, PartRole::SankeyNode, 0)
                .into_iter()
                .find(|p| p.name == format!("Node · {name}"))
                .unwrap_or_else(|| panic!("node {name}"));
            world_box(&g, n).x0
        };
        let mut columns: Vec<f64> = ["A", "B", "C", "D"].iter().map(|n| x(n)).collect();
        columns.dedup_by(|a, b| (*a - *b).abs() < 1e-6);
        assert_eq!(columns.len(), 4, "{align:?}: A to D across four columns");
        let column = |name: &str| {
            columns
                .iter()
                .position(|c| (c - x(name)).abs() < 1e-6)
                .unwrap_or(usize::MAX)
        };
        assert_eq!([column("S"), column("E")], want, "{align:?}");
        for f in all(&g, PartRole::Flow, 0) {
            let b = world_box(&g, f);
            assert!(b.x1 > b.x0, "{align:?}: {} runs left to right", f.name);
        }
    }
}

/// A horizontal waterfall walks left to right: *COGS* starts at *Revenue*'s
/// right end and floats left of it, and each connector stands at the end of the
/// step before it, from that bar to the next.
/// flip: the connector's horizontal arm placed as the vertical one's → fails
/// at *"at Revenue's end"*.
#[test]
fn a_horizontal_waterfall_walks_across() {
    let mut chart = Chart::sample(ChartKind::Waterfall);
    chart.options.waterfall.horizontal = true;
    let col = chart.mapping.series[0].0;
    let g = draw(&chart);
    let steps = all(&g, PartRole::Bar, col);
    let named = |n: &str| {
        *steps
            .iter()
            .find(|p| p.name == format!("Step {n}"))
            .unwrap()
    };
    let (rev, cogs) = (
        world_box(&g, named("Revenue")),
        world_box(&g, named("COGS")),
    );
    assert!(
        (cogs.x1 - rev.x1).abs() < 0.5,
        "COGS starts at Revenue's end"
    );
    assert!(cogs.x0 > rev.x0 + 1.0, "COGS floats");
    assert!(cogs.y0 >= rev.y1, "the next step sits below");
    let connector = part(&g, PartRole::Connector, 0, 0).expect("a connector");
    let c = world_box(&g, connector);
    assert!((c.x0 - rev.x1).abs() < 0.5, "at Revenue's end: {c:?}");
    assert!(
        (c.y0 - rev.y1).abs() < 0.5 && (c.y1 - cogs.y0).abs() < 0.5,
        "from Revenue to COGS: {c:?}"
    );
}
