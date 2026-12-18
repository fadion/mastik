//! Where parts sit in their parents: the centring and covering insets, rules
//! and tick marks, and how tick labels, axis titles and value labels are placed
//! and turned.

use super::*;

/// Insets centring a box on (`x`, `y`) percent of its parent.
pub(super) fn centred(x: f64, y: f64) -> Insets {
    let mut i = centred_x(x);
    let v = centred_y(y);
    i.top = v.top;
    i.bottom = v.bottom;
    i.margin_auto.top = true;
    i.margin_auto.bottom = true;
    i
}

/// Insets of 0 on every side: a container covering its parent.
pub(super) fn fill_insets() -> Insets {
    Insets {
        left: px(0.0),
        right: px(0.0),
        top: px(0.0),
        bottom: px(0.0),
        margin_auto: AutoMargins::default(),
    }
}

/// Insets centring a box horizontally on `x` percent of its parent.
pub(super) fn centred_x(x: f64) -> Insets {
    Insets {
        left: pct(x),
        right: pct(100.0 - x),
        margin_auto: AutoMargins {
            left: true,
            right: true,
            ..AutoMargins::default()
        },
        ..Insets::default()
    }
}

/// Insets centring a box vertically on `y` percent of its parent.
pub(super) fn centred_y(y: f64) -> Insets {
    Insets {
        top: pct(y),
        bottom: pct(100.0 - y),
        margin_auto: AutoMargins {
            top: true,
            bottom: true,
            ..AutoMargins::default()
        },
        ..Insets::default()
    }
}

/// A 1 px rule across the plot at `share` along the value axis, and its insets.
pub(super) fn rule_at(horizontal: bool, share: f64, plot: Size, width: f64) -> (Rect, Insets) {
    let h = width / 2.0;
    if horizontal {
        let x = share * plot.width;
        let mut insets = centred_x(share * 100.0);
        insets.top = px(0.0);
        insets.bottom = px(0.0);
        (Rect::new(x - h, 0.0, x + h, plot.height), insets)
    } else {
        let y = (1.0 - share) * plot.height;
        let mut insets = centred_y((1.0 - share) * 100.0);
        insets.left = px(0.0);
        insets.right = px(0.0);
        (Rect::new(0.0, y - h, plot.width, y + h), insets)
    }
}

/// A tick mark in an axis frame `frame` big: a 1 px stub [`TICK_LEN`] long at
/// `along` (a share of the frame along its axis, from its left or top), across
/// the axis from the frame's start edge (left or top) or its end. Centred like a
/// tick label, so it keeps its size while its place follows the plot.
pub(super) fn tick_mark(
    stub_horizontal: bool,
    along: f64,
    from_start: bool,
    frame: Size,
    width: f64,
) -> (Rect, Insets) {
    let h = width / 2.0;
    if stub_horizontal {
        let y = along * frame.height;
        let x = if from_start {
            0.0
        } else {
            frame.width - TICK_LEN
        };
        let mut insets = centred_y(along * 100.0);
        if from_start {
            insets.left = px(0.0);
        } else {
            insets.right = px(0.0);
        }
        (Rect::new(x, y - h, x + TICK_LEN, y + h), insets)
    } else {
        let x = along * frame.width;
        let y = if from_start {
            0.0
        } else {
            frame.height - TICK_LEN
        };
        let mut insets = centred_x(along * 100.0);
        if from_start {
            insets.top = px(0.0);
        } else {
            insets.bottom = px(0.0);
        }
        (Rect::new(x - h, y, x + h, y + TICK_LEN), insets)
    }
}

/// A tick label's corner and insets in its axis frame `frame` big: its box `b`,
/// turned `turn` about its centre, centred at `centre` along the axis (along x
/// when `along_x`, else along y) and standing `gap` off the frame's edge across
/// it, the start edge (top or left) when `at_start`, else the far one. The
/// insets place the unturned box, which layout turns about its centre, so the
/// centre sits as far from the edge as the turned box reaches. A turned label
/// that would reach past either end of the axis is pinned inside that end
/// instead, so the last tick's label is not drawn over the legend.
pub(super) fn turned_label(
    b: Rect,
    turn: f64,
    along_x: bool,
    centre: f64,
    gap: f64,
    frame: Size,
    at_start: bool,
) -> (Point, Insets) {
    let (reach_x, reach_y) = turned_reach(b, turn);
    let (w, h) = (b.width(), b.height());
    let (along_len, along_reach, across_len, across_reach, along_size, across_size) = if along_x {
        (frame.width, reach_x, frame.height, reach_y, w, h)
    } else {
        (frame.height, reach_y, frame.width, reach_x, h, w)
    };
    // Across: as far out as the turned box reaches.
    let edge = gap + (across_reach - across_size) / 2.0;
    let across_at = if at_start {
        edge
    } else {
        across_len - gap - (across_reach + across_size) / 2.0
    };
    // Along: centred on its tick, or pinned inside an end it would pass.
    let half = along_reach / 2.0;
    // `Some(true)` pins it to the axis's start, `Some(false)` to its end.
    let pin = if turn == 0.0 {
        None
    } else if centre - half < 0.0 {
        Some(true)
    } else if centre + half > along_len {
        Some(false)
    } else {
        None
    };
    let inset = half - along_size / 2.0;
    let (along_at, mut insets) = match pin {
        Some(true) => {
            let mut i = Insets::default();
            if along_x {
                i.left = px(inset);
            } else {
                i.top = px(inset);
            }
            (inset, i)
        }
        Some(false) => {
            let mut i = Insets::default();
            if along_x {
                i.right = px(inset);
            } else {
                i.bottom = px(inset);
            }
            (along_len - half - along_size / 2.0, i)
        }
        None => {
            let share = centre / along_len.max(1e-9) * 100.0;
            (
                centre - along_size / 2.0,
                if along_x {
                    centred_x(share)
                } else {
                    centred_y(share)
                },
            )
        }
    };
    match (along_x, at_start) {
        (true, true) => insets.top = px(edge),
        (true, false) => insets.bottom = px(edge),
        (false, true) => insets.left = px(edge),
        (false, false) => insets.right = px(edge),
    }
    let corner = if along_x {
        Point::new(along_at, across_at)
    } else {
        Point::new(across_at, along_at)
    };
    (corner - b.origin().to_vec2(), insets)
}

/// `text` (its box `b` at `size`) cut to `length` with an ellipsis when it is
/// longer, and the box it then takes: an axis title runs no further than its
/// axis.
pub(super) fn within(
    text: &str,
    b: Rect,
    length: f64,
    measure: &Text,
    size: Role,
) -> (String, Rect) {
    if b.width() <= length {
        return (text.to_string(), b);
    }
    let chars: Vec<char> = text.chars().collect();
    let cut = |k: usize| -> String {
        let mut s: String = chars[..k].iter().collect::<String>().trim_end().to_string();
        s.push('…');
        s
    };
    // The most characters that fit with the ellipsis, by halving.
    let (mut lo, mut hi) = (0, chars.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if measure.measure(&cut(mid), size).width() <= length {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    let s = cut(lo);
    let b = measure.measure(&s, size);
    (s, b)
}

/// An axis title's corner, insets and turn in its axis frame `frame` big, at the
/// frame's start edge (left or top) or, `at_end`, its end, centred along it.
/// A side axis's title reads upwards, turned a quarter; its insets place the
/// unturned box, which layout turns about its centre.
pub(super) fn title_place(
    b: Rect,
    frame: Size,
    turned: bool,
    at_end: bool,
) -> (Point, Insets, f64) {
    if turned {
        let cx = if at_end {
            frame.width - b.height() / 2.0
        } else {
            b.height() / 2.0
        };
        let cy = frame.height / 2.0;
        let mut insets = centred_y(50.0);
        let reach = b.height() / 2.0 - b.width() / 2.0;
        if at_end {
            insets.right = px(reach);
        } else {
            insets.left = px(reach);
        }
        let at = Point::new(cx - b.width() / 2.0 - b.x0, cy - b.height() / 2.0 - b.y0);
        (at, insets, -std::f64::consts::FRAC_PI_2)
    } else {
        let top = if at_end {
            frame.height - b.height()
        } else {
            0.0
        };
        let mut insets = centred_x(50.0);
        if at_end {
            insets.bottom = px(0.0);
        } else {
            insets.top = px(0.0);
        }
        let at = Point::new(frame.width / 2.0 - b.width() / 2.0 - b.x0, top - b.y0);
        (at, insets, 0.0)
    }
}

/// Every `n`th label of a band `band` long that keeps labels `need` long apart.
pub(super) fn thin_every(need: f64, band: f64) -> usize {
    if band <= 0.0 {
        return 1;
    }
    ((need / band).ceil() as usize).max(1)
}

/// How far category labels turn and how many are kept, for columns: flat where
/// they fit; *Auto* turns them 45° and then thins them where they would touch.
pub(super) fn category_turn(
    angle: LabelAngle,
    boxes: &[Rect],
    band: f64,
    label_h: f64,
) -> (f64, usize) {
    let widest = boxes.iter().map(Rect::width).fold(0.0, f64::max);
    let room = band - 4.0;
    let slant = set_turn(LabelAngle::Slanted);
    match angle {
        LabelAngle::Flat => (0.0, thin_every(widest + 4.0, band)),
        LabelAngle::Slanted => (slant, thin_every(label_h * 1.5, band)),
        LabelAngle::Upright => (set_turn(angle), thin_every(label_h * 1.2, band)),
        LabelAngle::Auto if widest <= room => (0.0, 1),
        LabelAngle::Auto => (slant, thin_every(label_h * 1.5, band)),
    }
}

/// A tick label's turn at its set angle, for the axes [`category_turn`] does
/// not decide: *Auto* keeps them flat.
pub(super) fn set_turn(angle: LabelAngle) -> f64 {
    match angle {
        LabelAngle::Auto | LabelAngle::Flat => 0.0,
        LabelAngle::Slanted => -std::f64::consts::FRAC_PI_4,
        LabelAngle::Upright => -std::f64::consts::FRAC_PI_2,
    }
}

/// How far a label's box `b`, turned `turn` about its centre, reaches across
/// and down. Flat, it is exactly the box's width and height.
pub(super) fn turned_reach(b: Rect, turn: f64) -> (f64, f64) {
    let (s, c) = turn.sin_cos();
    (
        b.width() * c.abs() + b.height() * s.abs(),
        b.width() * s.abs() + b.height() * c.abs(),
    )
}

/// Where a value label sits on its bar `bar` (in the plot `plot`), its box `b`:
/// its corner and its insets, or `None` when it does not fit inside.
pub(super) fn value_place(
    at: ValuePosition,
    horizontal: bool,
    up: bool,
    bar: Rect,
    b: Rect,
    plot: Size,
) -> Option<(Point, Insets)> {
    let fits = b.width() + 2.0 <= bar.width() && b.height() + 2.0 <= bar.height();
    let share_x = |x: f64| x / plot.width.max(1e-9) * 100.0;
    let share_y = |y: f64| y / plot.height.max(1e-9) * 100.0;
    let c = bar.center();
    if horizontal {
        let y = c.y - b.height() / 2.0 - b.y0;
        let mut insets = centred_y(share_y(c.y));
        let x = match at {
            ValuePosition::Off => return None,
            ValuePosition::Inside if fits => c.x - b.width() / 2.0,
            ValuePosition::End if fits && up => bar.x1 - VALUE_GAP - b.width(),
            ValuePosition::End if fits => bar.x0 + VALUE_GAP,
            ValuePosition::Outside if up => bar.x1 + VALUE_GAP,
            ValuePosition::Outside => bar.x0 - VALUE_GAP - b.width(),
            _ => return None,
        };
        insets.left = pct(share_x(x));
        Some((Point::new(x - b.x0, y), insets))
    } else {
        let x = c.x - b.width() / 2.0 - b.x0;
        let mut insets = centred_x(share_x(c.x));
        let y = match at {
            ValuePosition::Off => return None,
            ValuePosition::Inside if fits => c.y - b.height() / 2.0,
            ValuePosition::End if fits && up => bar.y0 + VALUE_GAP,
            ValuePosition::End if fits => bar.y1 - VALUE_GAP - b.height(),
            ValuePosition::Outside if up => bar.y0 - VALUE_GAP - b.height(),
            ValuePosition::Outside => bar.y1 + VALUE_GAP,
            _ => return None,
        };
        insets.top = pct(share_y(y));
        Some((Point::new(x, y - b.y0), insets))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// On a horizontal bar a value at the end sits inside the bar's far end,
    /// right for a rise and left for a fall, and one outside sits past it.
    /// flip: the horizontal `End` arms swapped → fails at "a fall's end".
    #[test]
    fn a_horizontal_bars_value_sits_at_its_far_end() {
        let bar = Rect::new(100.0, 10.0, 200.0, 30.0);
        let label = Rect::new(0.0, 0.0, 20.0, 10.0);
        let plot = Size::new(400.0, 100.0);
        let left = |at, up| {
            value_place(at, true, up, bar, label, plot)
                .expect("placed")
                .0
                .x
        };
        assert_eq!(
            left(ValuePosition::End, true),
            200.0 - VALUE_GAP - 20.0,
            "a rise's end"
        );
        assert_eq!(
            left(ValuePosition::End, false),
            100.0 + VALUE_GAP,
            "a fall's end"
        );
        assert_eq!(
            left(ValuePosition::Outside, true),
            200.0 + VALUE_GAP,
            "past a rise"
        );
        assert_eq!(
            left(ValuePosition::Outside, false),
            100.0 - VALUE_GAP - 20.0,
            "past a fall"
        );
    }
}
