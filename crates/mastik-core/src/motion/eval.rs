//! How motion moves through time: easing curves, cubic Béziers and springs for
//! transitions, and keyframe tracks evaluated at a time (`docs/design/motion.md`).
//!
//! Every answer is a closed function of the time since the motion started, never
//! a step integrated frame by frame, so a take replayed at another frame rate
//! reaches the same state at the same time. The canvas's playhead, the player,
//! the export's checks and core's own doors all evaluate tracks here, so they
//! agree; `mastik_play::motion` re-exports it.

use crate::Keyed;
use crate::motion::{Clock, Direction, Ease, Ends, Jump, Pose, Property, Repeat, Track, Value};
use crate::prototype::{Easing, Timing};
use peniko::Color;

/// A spring is settled once it stays within this of its target.
const SETTLED: f64 = 1e-3;
/// The longest a spring is let run, in seconds, however loosely it is damped.
const SPRING_CAP: f64 = 10.0;

/// Where a motion with `timing` is `ms` after it started: its progress from 0 to
/// 1 (a spring may overshoot), and whether it has finished.
pub fn progress(timing: &Timing, ms: f64) -> (f64, bool) {
    match *timing {
        Timing::Ease { curve, ms: length } => {
            if length == 0 || ms >= f64::from(length) {
                return (1.0, true);
            }
            (ease(curve, (ms / f64::from(length)).max(0.0)), false)
        }
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => {
            let s = Spring::new(mass, stiffness, damping);
            let t = ms.max(0.0) / 1000.0;
            if t >= s.settle {
                return (1.0, true);
            }
            (1.0 + s.offset(t), false)
        }
    }
}

/// How long a motion with `timing` runs, in milliseconds.
pub fn duration(timing: &Timing) -> f64 {
    match *timing {
        Timing::Ease { ms, .. } => f64::from(ms),
        Timing::Spring {
            mass,
            stiffness,
            damping,
        } => Spring::new(mass, stiffness, damping).settle * 1000.0,
    }
}

/// `curve` at `t` in 0..=1.
pub fn ease(curve: Easing, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    match curve {
        Easing::Linear => t,
        Easing::Ease => cubic_bezier([0.25, 0.1, 0.25, 1.0], t),
        Easing::EaseIn => cubic_bezier([0.42, 0.0, 1.0, 1.0], t),
        Easing::EaseOut => cubic_bezier([0.0, 0.0, 0.58, 1.0], t),
        Easing::EaseInOut => cubic_bezier([0.42, 0.0, 0.58, 1.0], t),
        Easing::Cubic(p) => cubic_bezier(p, t),
    }
}

/// CSS `cubic-bezier(x1, y1, x2, y2)` at `x`: the curve's parameter found for
/// `x` by Newton's method, falling back to bisection, then its `y`.
pub fn cubic_bezier([x1, y1, x2, y2]: [f64; 4], x: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let along = |p1: f64, p2: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    };
    let slope = |p1: f64, p2: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * p1 + 6.0 * u * t * (p2 - p1) + 3.0 * t * t * (1.0 - p2)
    };
    let mut t = x;
    for _ in 0..8 {
        let dx = along(x1, x2, t) - x;
        if dx.abs() < 1e-7 {
            return along(y1, y2, t);
        }
        let d = slope(x1, x2, t);
        if d.abs() < 1e-6 {
            break;
        }
        t -= dx / d;
    }
    let (mut lo, mut hi) = (0.0, 1.0);
    t = x;
    for _ in 0..60 {
        let at = along(x1, x2, t);
        if (at - x).abs() < 1e-7 {
            break;
        }
        if at < x {
            lo = t;
        } else {
            hi = t;
        }
        t = (lo + hi) / 2.0;
    }
    along(y1, y2, t)
}

/// CSS `steps(count, jump)` at `t` in 0..=1, as the CSS Easing spec computes it.
pub fn steps(count: u32, jump: Jump, t: f64) -> f64 {
    let n = f64::from(count.max(1));
    let mut step = (t * n).floor();
    if matches!(jump, Jump::Start | Jump::Both) {
        step += 1.0;
    }
    let jumps = match jump {
        Jump::Start | Jump::End => n,
        Jump::Both => n + 1.0,
        Jump::None => (n - 1.0).max(1.0),
    };
    if t >= 0.0 && step < 0.0 {
        step = 0.0;
    }
    step.min(jumps) / jumps
}

/// How far along a segment of `span` ms a key's `ease` is, `local` ms in. A
/// spring may overshoot, and is cut where the next key starts.
pub fn segment_progress(ease: &Ease, local: f64, span: f64) -> f64 {
    let t = match span > 0.0 {
        true => (local / span).clamp(0.0, 1.0),
        false => 1.0,
    };
    match *ease {
        Ease::Curve(curve) => self::ease(curve, t),
        Ease::Spring {
            mass,
            stiffness,
            damping,
        } => {
            progress(
                &Timing::Spring {
                    mass,
                    stiffness,
                    damping,
                },
                local.max(0.0),
            )
            .0
        }
        Ease::Steps { count, jump } => steps(count, jump, t),
    }
}

/// How long a spring ease takes to settle, in ms; `None` for any other ease,
/// whose segment is as long as the gap to the next key. A segment shorter than
/// this is cut at its next key.
pub fn settle_ms(ease: &Ease) -> Option<f64> {
    match *ease {
        Ease::Spring {
            mass,
            stiffness,
            damping,
        } => Some(duration(&Timing::Spring {
            mass,
            stiffness,
            damping,
        })),
        Ease::Curve(_) | Ease::Steps { .. } => None,
    }
}

/// `track`'s value `ms` into its timeline: the first key's before it, the last
/// key's after it, and between two keys the first one's ease. Colours mix in
/// sRGB, premultiplied, as smart animate's do, and never overshoot.
pub fn sample(track: &Track, ms: f64) -> Value {
    let keys = &track.keys;
    let Some(first) = keys.first() else {
        return Value::Number(track.property.neutral().unwrap_or(0.0));
    };
    if ms <= f64::from(first.ms) {
        return first.value;
    }
    let i = keys.partition_point(|k| f64::from(k.ms) <= ms);
    let Some(b) = keys.get(i) else {
        return keys[keys.len() - 1].value;
    };
    let a = &keys[i - 1];
    // A held property jumps at the next key, whatever ease the key carries.
    if track.property.is_held() {
        return a.value;
    }
    let local = ms - f64::from(a.ms);
    let p = segment_progress(&a.ease, local, f64::from(b.ms - a.ms));
    match (a.value, b.value) {
        (Value::Number(x), Value::Number(y)) => Value::Number(x + (y - x) * p),
        (Value::Color(x), Value::Color(y)) => {
            Value::Color(lerp_color(x, y, p.clamp(0.0, 1.0) as f32))
        }
        // `motion::check` refuses a track mixing the two; hold the earlier.
        _ => a.value,
    }
}

/// `a` to `b` at `t` in sRGB, premultiplied, so a clear end lends its alpha and
/// none of its colour.
pub fn lerp_color(a: Color, b: Color, t: f32) -> Color {
    let (x, y) = (a.components, b.components);
    let alpha = x[3] + (y[3] - x[3]) * t;
    if alpha <= 0.0 {
        return Color::new([x[0], x[1], x[2], 0.0]);
    }
    let rgb = |i: usize| (x[i] * x[3] + (y[i] * y[3] - x[i] * x[3]) * t) / alpha;
    Color::new([rgb(0), rgb(1), rgb(2), alpha])
}

/// Where a timeline stands, `elapsed` ms after it started under `clock`: a time
/// on it, or the stored design, which [`Ends`] shows outside the run. `elapsed`
/// is negative before the start (a transition still playing).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Design,
    Ms(f64),
}

/// What CSS's `animation-*` properties make of `elapsed` on a timeline of
/// `length_ms`: delay, speed, iterations, direction and fill mode.
pub fn timeline_at(clock: &Clock, length_ms: f64, elapsed: f64) -> At {
    let length = length_ms.max(0.0);
    let speed = if clock.speed.is_finite() && clock.speed > 0.0 {
        clock.speed
    } else {
        1.0
    };
    let delay = f64::from(clock.delay_ms);
    // Held is paused at its start, as CSS's `paused` is: the active time is the
    // negative delay, read through the direction and the ends below.
    let elapsed = match clock.repeat {
        Repeat::Hold => 0.0,
        _ => elapsed,
    };
    // One pass in real time, and the time `i` passes in.
    let pass = length / speed;
    let at = |i: f64, p: f64| {
        let forward = match clock.direction {
            Direction::Normal => true,
            Direction::Reverse => false,
            Direction::Alternate => i % 2.0 == 0.0,
            Direction::AlternateReverse => i % 2.0 != 0.0,
        };
        At::Ms(if forward { p } else { 1.0 - p } * length)
    };
    let passes = match clock.repeat {
        Repeat::Once | Repeat::Hold => 1.0,
        Repeat::Times(n) => f64::from(n.max(1)),
        Repeat::Forever => f64::INFINITY,
    };
    let active = elapsed - delay;
    if active < 0.0 {
        return match clock.ends {
            Ends::First | Ends::Both => at(0.0, 0.0),
            Ends::Design | Ends::Last => At::Design,
        };
    }
    if pass <= 0.0 {
        return at(passes.min(1.0) - 1.0, 1.0);
    }
    if active >= pass * passes {
        return match clock.ends {
            Ends::Last | Ends::Both => at(passes - 1.0, 1.0),
            Ends::Design | Ends::First => At::Design,
        };
    }
    let i = (active / pass).floor();
    at(i, (active - i * pass) / pass)
}

/// The pose `tracks` give a layer `ms` into the timeline they belong to: those
/// of the instance's parent when `by_parent`, its own (or its main's) otherwise.
/// A property with no track stays neutral.
pub fn pose(tracks: &[Keyed<Track>], by_parent: bool, ms: f64) -> Pose {
    let mut pose = Pose::default();
    for t in tracks.iter().filter(|t| t.by_parent == by_parent) {
        match (t.property, sample_in_range(t, ms)) {
            (Property::X, Value::Number(v)) => pose.offset.x = v,
            (Property::Y, Value::Number(v)) => pose.offset.y = v,
            (Property::Rotation, Value::Number(v)) => pose.rotation = v,
            (Property::ScaleX, Value::Number(v)) => pose.scale.x = v,
            (Property::ScaleY, Value::Number(v)) => pose.scale.y = v,
            (Property::Opacity, Value::Number(v)) => pose.opacity = Some(v),
            (p, v) => pose.values.push((p, v)),
        }
    }
    pose
}

/// `tracks` with the keys past a timeline's `length` (ms) left out, since they
/// never play; a track with none left goes. Every reader of a timeline poses
/// through this — the player, the canvas's playhead and the design-time settle —
/// so a key left past the end by a shortened timeline is drawn by none of them.
pub fn played(tracks: &[Keyed<Track>], length: f64) -> std::borrow::Cow<'_, [Keyed<Track>]> {
    let past = |t: &Keyed<Track>| t.keys.iter().any(|k| f64::from(k.ms) > length);
    if !tracks.iter().any(past) {
        return std::borrow::Cow::Borrowed(tracks);
    }
    let mut out = Vec::with_capacity(tracks.len());
    for t in tracks {
        let mut t = t.clone();
        t.value.keys.retain(|k| f64::from(k.ms) <= length);
        if !t.keys.is_empty() {
            out.push(t);
        }
    }
    std::borrow::Cow::Owned(out)
}

/// [`sample`], a number held within its property's range: a spring may
/// overshoot, and no field takes a value past its range.
pub fn sample_in_range(track: &Track, ms: f64) -> Value {
    match sample(track, ms) {
        Value::Number(v) => Value::Number(
            track
                .property
                .range()
                .map_or(v, |r| v.clamp(*r.start(), *r.end())),
        ),
        v => v,
    }
}

/// A damped spring pulling from 0 to 1, from rest.
#[derive(Clone, Copy, Debug)]
struct Spring {
    /// The undamped angular frequency, per second.
    w0: f64,
    /// The damping ratio: under 1 overshoots, 1 is critical, over 1 creeps.
    zeta: f64,
    /// When it settles, in seconds.
    settle: f64,
}

impl Spring {
    fn new(mass: f64, stiffness: f64, damping: f64) -> Self {
        let w0 = (stiffness / mass).sqrt();
        let zeta = damping / (2.0 * (stiffness * mass).sqrt());
        let mut s = Spring {
            w0,
            zeta,
            settle: SPRING_CAP,
        };
        // The last moment, sampled at 240 Hz, it is still away from the target.
        let step = 1.0 / 240.0;
        let samples = (SPRING_CAP / step) as usize;
        let away = |k: usize| s.offset(k as f64 * step).abs() >= SETTLED;
        let last = if zeta >= 1.0 - 1e-9 {
            // From rest a spring that does not overshoot only closes in, so
            // the samples still away come first: halve to the last of them.
            let (mut lo, mut hi) = (0, samples + 1);
            while lo < hi {
                let mid = (lo + hi) / 2;
                if away(mid) { lo = mid + 1 } else { hi = mid }
            }
            lo.checked_sub(1)
        } else {
            // Past where the envelope `a·e^(−ζω₀t)` is under the threshold no
            // sample is away, so the scan back starts there.
            let wd = w0 * (1.0 - zeta * zeta).sqrt();
            let a = (1.0 + (zeta * w0 / wd).powi(2)).sqrt();
            let quiet = (a / SETTLED).ln() / (zeta * w0);
            let from = match quiet.is_finite() && quiet >= 0.0 {
                true => ((quiet / step).ceil() as usize + 1).min(samples),
                false => samples,
            };
            (0..=from).rev().find(|k| away(*k))
        };
        s.settle = last.map_or(0.0, |k| ((k + 1) as f64 * step).min(SPRING_CAP));
        s
    }

    /// The distance from the target `t` seconds in; -1 at the start.
    fn offset(&self, t: f64) -> f64 {
        let (w0, z) = (self.w0, self.zeta);
        let x0 = -1.0;
        if (z - 1.0).abs() < 1e-9 {
            (-w0 * t).exp() * (x0 + w0 * x0 * t)
        } else if z < 1.0 {
            let wd = w0 * (1.0 - z * z).sqrt();
            (-z * w0 * t).exp() * (x0 * (wd * t).cos() + (z * w0 * x0) / wd * (wd * t).sin())
        } else {
            let root = (z * z - 1.0).sqrt();
            let (r1, r2) = (-w0 * (z - root), -w0 * (z + root));
            let c2 = -r1 * x0 / (r2 - r1);
            let c1 = x0 - c2;
            c1 * (r1 * t).exp() + c2 * (r2 * t).exp()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The CSS presets hit their published midpoints, and a custom curve is read
    /// by `x`, not by its parameter.
    ///
    /// flip: `cubic_bezier` answering `along(y1, y2, x)` (the parameter taken as
    /// `x`) → fails at "ease-in at one half".
    #[test]
    fn the_css_curves_read_by_x() {
        // `ease-in` at x = 0.5 is about 0.3153 in every browser.
        let y = ease(Easing::EaseIn, 0.5);
        assert!((y - 0.3153).abs() < 1e-3, "ease-in at one half: {y}");
        assert_eq!(ease(Easing::Linear, 0.25), 0.25);
        assert!(
            (ease(Easing::EaseInOut, 0.5) - 0.5).abs() < 1e-6,
            "symmetric"
        );
        assert_eq!(ease(Easing::Ease, 1.0), 1.0);
        let y = cubic_bezier([0.0, 0.0, 1.0, 1.0], 0.3);
        assert!((y - 0.3).abs() < 1e-6, "a straight cubic is linear: {y}");
    }

    /// An underdamped spring overshoots and settles; an overdamped one never
    /// passes its target; both finish.
    ///
    /// flip: `Spring::offset`'s underdamped arm without its sine term → fails at
    /// "starts at rest".
    #[test]
    fn springs_overshoot_when_underdamped_and_settle() {
        let bouncy = Timing::Spring {
            mass: 1.0,
            stiffness: 200.0,
            damping: 8.0,
        };
        let (start, _) = progress(&bouncy, 0.0);
        let (soon, _) = progress(&bouncy, 1.0);
        assert!(start.abs() < 1e-9, "begins at 0");
        assert!(soon < 1e-3, "starts at rest: {soon}");
        let peak = (0..1000)
            .map(|ms| progress(&bouncy, f64::from(ms)).0)
            .fold(0.0, f64::max);
        assert!(peak > 1.05, "overshoots: {peak}");
        let length = duration(&bouncy);
        assert_eq!(progress(&bouncy, length + 1.0), (1.0, true), "settles");
        assert!(length < 10_000.0, "within the cap: {length}");

        let heavy = Timing::Spring {
            mass: 1.0,
            stiffness: 100.0,
            damping: 40.0,
        };
        let peak = (0..5000)
            .map(|ms| progress(&heavy, f64::from(ms)).0)
            .fold(0.0, f64::max);
        assert!(peak <= 1.0, "never passes: {peak}");
        assert!(progress(&heavy, duration(&heavy) + 1.0).1, "finishes");
    }

    /// An eased motion is done at its length and not before.
    ///
    /// flip: `progress` answering done at `ms >= length / 2` → fails at "half way".
    #[test]
    fn an_eased_motion_ends_at_its_length() {
        let t = Timing::Ease {
            curve: Easing::Linear,
            ms: 200,
        };
        assert_eq!(progress(&t, 100.0), (0.5, false), "half way");
        assert_eq!(progress(&t, 200.0), (1.0, true));
        let none = Timing::Ease {
            curve: Easing::Linear,
            ms: 0,
        };
        assert_eq!(progress(&none, 0.0), (1.0, true), "instant");
    }

    /// A spring's settle time is the last 240 Hz sample still away from its
    /// target, the same as scanning every sample back from the cap, for loose,
    /// bouncy, critical and heavy springs.
    ///
    /// flip: `Spring::new`'s envelope without its sine term's amplitude (`a`
    /// at 1) → fails at the near-critical `1 100 18` spring's settle.
    #[test]
    fn a_springs_settle_is_found_without_scanning_every_sample() {
        for (mass, stiffness, damping) in [
            (1.0, 200.0, 8.0),
            (1.0, 100.0, 2.0),
            (1.0, 300.0, 1.0),
            (1.0, 100.0, 18.0),
            (1.0, 100.0, 19.5),
            (1.0, 100.0, 19.9),
            (2.0, 100.0, 28.284_271_247_461_9),
            (1.0, 100.0, 20.0),
            (1.0, 100.0, 40.0),
            (1.0, 400.0, 0.0),
        ] {
            let s = Spring::new(mass, stiffness, damping);
            let step = 1.0 / 240.0;
            let samples = (SPRING_CAP / step) as usize;
            let every = (0..=samples)
                .rev()
                .find(|k| s.offset(*k as f64 * step).abs() >= SETTLED)
                .map_or(0.0, |k| ((k + 1) as f64 * step).min(SPRING_CAP));
            assert_eq!(s.settle, every, "{mass} {stiffness} {damping}");
        }
    }

    use crate::ItemId;
    use crate::motion::Key;

    fn track(property: Property, keys: &[(u32, Value, Ease)]) -> Track {
        Track {
            property,
            keys: keys
                .iter()
                .map(|&(ms, value, ease)| Key { ms, value, ease })
                .collect(),
            by_parent: false,
        }
    }

    const LINEAR: Ease = Ease::Curve(Easing::Linear);

    /// Visibility holds until the next key whatever its key's ease says, and a
    /// bounded number a spring overshoots is held to its range in the pose.
    ///
    /// flip: `sample` without its held arm → fails at "still shown".
    #[test]
    fn visibility_holds_and_a_pose_keeps_numbers_in_range() {
        let t = track(
            Property::Visible,
            &[
                (0, Value::Number(1.0), LINEAR),
                (400, Value::Number(0.0), LINEAR),
            ],
        );
        assert_eq!(sample(&t, 399.0), Value::Number(1.0), "still shown");
        assert_eq!(sample(&t, 400.0), Value::Number(0.0));
        let spring = Ease::Spring {
            mass: 1.0,
            stiffness: 400.0,
            damping: 5.0,
        };
        let blur = crate::Keyed::new(
            ItemId::positional(0),
            track(
                Property::Radius,
                &[
                    (0, Value::Number(10.0), spring),
                    (500, Value::Number(0.0), LINEAR),
                ],
            ),
        );
        let lowest = (0..500)
            .map(|ms| pose(std::slice::from_ref(&blur), false, f64::from(ms)))
            .filter_map(|p| p.values.first().and_then(|(_, v)| v.number()))
            .fold(f64::INFINITY, f64::min);
        assert_eq!(lowest, 0.0, "the radius never goes below zero");
    }

    /// Before the first key and after the last the value holds; between, the
    /// earlier key's ease carries it.
    ///
    /// flip: `sample` easing with the later key's ease → fails at "the first
    /// key's ease".
    #[test]
    fn a_track_holds_outside_its_keys_and_eases_between() {
        let t = track(
            Property::X,
            &[
                (200, Value::Number(-80.0), LINEAR),
                (600, Value::Number(0.0), Ease::Curve(Easing::EaseIn)),
                (1000, Value::Number(40.0), LINEAR),
            ],
        );
        assert_eq!(sample(&t, 0.0), Value::Number(-80.0));
        assert_eq!(
            sample(&t, 400.0),
            Value::Number(-40.0),
            "the first key's ease"
        );
        assert_eq!(sample(&t, 600.0), Value::Number(0.0), "exactly at a key");
        let eased = sample(&t, 800.0).number().unwrap();
        assert!((eased - 40.0 * ease(Easing::EaseIn, 0.5)).abs() < 1e-9);
        assert_eq!(sample(&t, 5000.0), Value::Number(40.0));
    }

    /// `steps()` follows CSS: jump-end holds the start, jump-start the end, and
    /// jump-none reaches both ends.
    #[test]
    fn steps_jump_as_css_does() {
        assert_eq!(steps(4, Jump::End, 0.0), 0.0);
        assert_eq!(steps(4, Jump::End, 0.3), 0.25);
        assert_eq!(steps(4, Jump::End, 1.0), 1.0);
        assert_eq!(steps(4, Jump::Start, 0.0), 0.25);
        assert_eq!(steps(4, Jump::Start, 0.3), 0.5);
        assert_eq!(steps(3, Jump::None, 0.0), 0.0);
        assert_eq!(steps(3, Jump::None, 0.5), 0.5);
        assert_eq!(steps(3, Jump::None, 0.99), 1.0);
        assert_eq!(steps(1, Jump::Both, 0.0), 0.5);
        // Hold is steps(1, jump-end): the value waits for the next key.
        assert_eq!(steps(1, Jump::End, 0.99), 0.0);
    }

    /// A spring segment overshoots, and is cut where the next key starts.
    #[test]
    fn a_spring_overshoots_and_is_cut_at_the_next_key() {
        let spring = Ease::Spring {
            mass: 1.0,
            stiffness: 300.0,
            damping: 8.0,
        };
        let t = track(
            Property::Y,
            &[
                (0, Value::Number(0.0), spring),
                (150, Value::Number(100.0), LINEAR),
            ],
        );
        let peak = (1..150)
            .map(|ms| sample(&t, f64::from(ms)).number().unwrap())
            .fold(f64::MIN, f64::max);
        assert!(peak > 100.0, "overshoots: {peak}");
        assert!(
            settle_ms(&spring).unwrap() > 150.0,
            "would run past the key"
        );
        assert_eq!(sample(&t, 150.0), Value::Number(100.0), "cut at the key");
    }

    /// A colour mixes premultiplied, and a spring never pushes it past its ends.
    #[test]
    fn a_colour_mixes_premultiplied_and_never_overshoots() {
        let clear = Color::new([1.0, 0.0, 0.0, 0.0]);
        let t = track(
            Property::Fill(ItemId::positional(0)),
            &[
                (0, Value::Color(clear), LINEAR),
                (100, Value::Color(Color::WHITE), LINEAR),
            ],
        );
        let half = sample(&t, 50.0).color().unwrap();
        assert_eq!(
            half.components,
            [1.0, 1.0, 1.0, 0.5],
            "no red from the clear end"
        );
        let spring = track(
            Property::Fill(ItemId::positional(0)),
            &[
                (
                    0,
                    Value::Color(Color::BLACK),
                    Ease::Spring {
                        mass: 1.0,
                        stiffness: 300.0,
                        damping: 4.0,
                    },
                ),
                (2000, Value::Color(Color::WHITE), LINEAR),
            ],
        );
        for ms in 0..2000 {
            let c = sample(&spring, f64::from(ms)).color().unwrap();
            assert!(c.components.iter().all(|x| (0.0..=1.0).contains(x)), "{ms}");
        }
    }

    fn clock(repeat: Repeat, direction: Direction, ends: Ends) -> Clock {
        Clock {
            delay_ms: 0,
            repeat,
            direction,
            speed: 1.0,
            ends,
        }
    }

    /// Before the start a timeline shows its first key, after the end its last,
    /// unless its ends say design.
    ///
    /// flip: `timeline_at` answering `Design` before the start for `Both` →
    /// fails at "the first key before".
    #[test]
    fn the_ends_pick_the_first_key_the_last_or_the_design() {
        let both = clock(Repeat::Once, Direction::Normal, Ends::Both);
        assert_eq!(
            timeline_at(&both, 1000.0, -50.0),
            At::Ms(0.0),
            "the first key before"
        );
        assert_eq!(timeline_at(&both, 1000.0, 250.0), At::Ms(250.0));
        assert_eq!(
            timeline_at(&both, 1000.0, 1500.0),
            At::Ms(1000.0),
            "the last after"
        );
        let design = clock(Repeat::Once, Direction::Normal, Ends::Design);
        assert_eq!(timeline_at(&design, 1000.0, -50.0), At::Design);
        assert_eq!(timeline_at(&design, 1000.0, 1500.0), At::Design);
        let first = clock(Repeat::Once, Direction::Reverse, Ends::First);
        assert_eq!(
            timeline_at(&first, 1000.0, -1.0),
            At::Ms(1000.0),
            "reverse starts at the end"
        );
        assert_eq!(timeline_at(&first, 1000.0, 1500.0), At::Design);
        let last = clock(Repeat::Once, Direction::Normal, Ends::Last);
        assert_eq!(
            timeline_at(&last, 1000.0, -50.0),
            At::Design,
            "the design before"
        );
        assert_eq!(
            timeline_at(&last, 1000.0, 1500.0),
            At::Ms(1000.0),
            "the last key after"
        );
    }

    /// Back and forth, reversed: the first pass runs back, the second forward.
    #[test]
    fn alternate_reverse_runs_back_first() {
        let alt = clock(Repeat::Times(2), Direction::AlternateReverse, Ends::Both);
        assert_eq!(
            timeline_at(&alt, 1000.0, 250.0),
            At::Ms(750.0),
            "the first pass runs back"
        );
        assert_eq!(
            timeline_at(&alt, 1000.0, 1250.0),
            At::Ms(250.0),
            "the second runs forward"
        );
        assert_eq!(
            timeline_at(&alt, 1000.0, 5000.0),
            At::Ms(1000.0),
            "two passes end forward"
        );
    }

    /// Repeats, alternation, delay and speed follow CSS's arithmetic.
    #[test]
    fn repeat_direction_delay_and_speed_follow_css() {
        let alt = clock(Repeat::Times(3), Direction::Alternate, Ends::Both);
        assert_eq!(timeline_at(&alt, 1000.0, 250.0), At::Ms(250.0));
        assert_eq!(
            timeline_at(&alt, 1000.0, 1250.0),
            At::Ms(750.0),
            "the second pass runs back"
        );
        assert_eq!(timeline_at(&alt, 1000.0, 2250.0), At::Ms(250.0));
        assert_eq!(
            timeline_at(&alt, 1000.0, 9000.0),
            At::Ms(1000.0),
            "three passes end forward"
        );
        let forever = clock(Repeat::Forever, Direction::Normal, Ends::Both);
        assert_eq!(timeline_at(&forever, 1000.0, 123_400.0), At::Ms(400.0));
        let late = Clock {
            delay_ms: 270,
            speed: 2.0,
            ..clock(Repeat::Once, Direction::Normal, Ends::Both)
        };
        assert_eq!(
            timeline_at(&late, 800.0, 270.0 + 100.0),
            At::Ms(200.0),
            "twice as fast"
        );
        assert_eq!(
            timeline_at(&late, 800.0, 100.0),
            At::Ms(0.0),
            "still delayed"
        );
        // A negative delay starts part-way in.
        let early = Clock {
            delay_ms: -400,
            ..clock(Repeat::Once, Direction::Normal, Ends::Both)
        };
        assert_eq!(timeline_at(&early, 1000.0, 0.0), At::Ms(400.0));
        // Hold shows one frame, picked by the negative delay.
        let hold = Clock {
            delay_ms: -400,
            ..clock(Repeat::Hold, Direction::Normal, Ends::Both)
        };
        assert_eq!(timeline_at(&hold, 1000.0, 5000.0), At::Ms(400.0));
    }

    /// *Hold* is CSS's paused animation at its start: its active time the
    /// negative delay, run through the direction and the ends as any other.
    ///
    /// flip: `timeline_at` returning the delay's frame before the direction →
    /// fails at "reversed".
    #[test]
    fn hold_honours_the_direction_and_the_ends() {
        let back = Clock {
            delay_ms: -250,
            ..clock(Repeat::Hold, Direction::Reverse, Ends::Both)
        };
        assert_eq!(
            timeline_at(&back, 1000.0, 5000.0),
            At::Ms(750.0),
            "reversed"
        );
        let before = Clock {
            delay_ms: 100,
            ..clock(Repeat::Hold, Direction::Normal, Ends::Design)
        };
        assert_eq!(
            timeline_at(&before, 1000.0, 5000.0),
            At::Design,
            "not started"
        );
        let past = Clock {
            delay_ms: -1500,
            ..clock(Repeat::Hold, Direction::Reverse, Ends::Both)
        };
        assert_eq!(
            timeline_at(&past, 1000.0, 0.0),
            At::Ms(0.0),
            "reverse ends at 0"
        );
    }

    /// A layer's pose reads its own scope's tracks only, and clamps opacity.
    #[test]
    fn a_pose_reads_one_scope_and_clamps_opacity() {
        let mut parent = track(Property::X, &[(0, Value::Number(30.0), LINEAR)]);
        parent.by_parent = true;
        let own = vec![
            Keyed::new(ItemId::positional(0), parent),
            Keyed::new(
                ItemId::positional(1),
                track(Property::Rotation, &[(0, Value::Number(720.0), LINEAR)]),
            ),
            Keyed::new(
                ItemId::positional(2),
                track(Property::Opacity, &[(0, Value::Number(1.2), LINEAR)]),
            ),
        ];
        let main = pose(&own, false, 0.0);
        assert_eq!(main.offset.x, 0.0, "the parent's track is not the main's");
        assert_eq!(main.rotation, 720.0, "turns kept");
        assert_eq!(main.opacity, Some(1.0));
        assert_eq!(pose(&own, true, 0.0).offset.x, 30.0);
    }
}
