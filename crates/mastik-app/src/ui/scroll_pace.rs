//! How fast a list scrolls, for the hover that reaches past the list: a row
//! passing under a still pointer is not one the person pointed at.

use eframe::egui;

/// The scroll speed, in points per second, above which rows passing under a still
/// pointer are not taken as pointed at: about eleven 26pt rows a second, more than
/// can be told apart on the canvas. A lone wheel notch, 40pt eased over a tenth of
/// a second, stays under it at [`PACE_SECS`]' averaging, so stepping through a list
/// notch by notch still counts as pointing.
const HOVER_SCROLL_MAX: f32 = 300.0;

/// The time constant the speed is averaged over, in seconds. egui eases each wheel
/// notch in as a burst, so the speed of a single frame would cross the threshold and
/// back on every notch; much longer, and the hover returns late after a scroll stops.
const PACE_SECS: f32 = 0.15;

/// A list's vertical scroll speed, averaged over [`PACE_SECS`].
#[derive(Default)]
pub(crate) struct ScrollPace {
    /// The last frame's time and scroll offset.
    last: Option<(f64, f32)>,
    /// Points per second.
    speed: f32,
}

impl ScrollPace {
    /// Take this frame's scroll offset. Call it inside the scroll area, before its
    /// rows, with the offset they are drawn at.
    pub(crate) fn track(&mut self, ctx: &egui::Context, offset: f32) {
        self.step(ctx.input(|i| i.time), offset);
        // Nothing else asks for a frame once the scroll stops, and the hover would
        // stay hidden until the next event. egui draws two frames for each request,
        // so one follows the first slow frame: a card draws after the canvas, which
        // reads the card's hover a frame later.
        if self.fast() {
            ctx.request_repaint();
        }
    }

    /// [`Self::track`] for a list whose scroll area does not tell its offset, `ui`
    /// being the area's content: `above` is the height of the rows left out before
    /// the first one drawn (`ScrollArea::show_rows`), `0.0` where all are laid out.
    pub(crate) fn track_in(&mut self, ui: &egui::Ui, above: f32) {
        // Off by a constant from the true offset, which the speed does not see.
        self.track(ui.ctx(), above + ui.clip_rect().top() - ui.max_rect().top());
    }

    /// Whether the hovered row is one the person points at: the pointer moved this
    /// frame, or the list is still or scrolling slowly.
    pub(crate) fn points(&self, ctx: &egui::Context) -> bool {
        !self.fast() || super::pointer_moved(ctx)
    }

    fn fast(&self) -> bool {
        self.speed > HOVER_SCROLL_MAX
    }

    fn step(&mut self, time: f64, offset: f32) {
        let Some((then, was)) = self.last else {
            self.last = Some((time, offset));
            return;
        };
        let dt = (time - then) as f32;
        // A discarded pass runs again at the same time; its movement is counted by
        // the next frame, against the offset kept here.
        if dt <= 0.0 {
            return;
        }
        let now = (offset - was).abs() / dt;
        self.speed += (now - self.speed) * (1.0 - (-dt / PACE_SECS).exp());
        self.last = Some((time, offset));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Scroll `notches` wheel notches, `every` seconds apart, eased as egui eases
    /// them, at `hz` frames a second; answers whether each frame was fast.
    fn wheel(hz: f64, notches: usize, every: f64) -> Vec<bool> {
        let dt = 1.0 / hz;
        let (mut pace, mut offset, mut left, mut sent) = (ScrollPace::default(), 0.0, 0.0, 0);
        let ease = egui::emath::exponential_smooth_factor(0.90, 0.1, dt as f32);
        let frames = ((notches as f64 * every + 1.0) * hz) as usize;
        (0..frames)
            .map(|f| {
                let time = f as f64 * dt;
                while sent < notches && time >= sent as f64 * every {
                    left += 40.0;
                    sent += 1;
                }
                pace.step(time, offset);
                offset += ease * left;
                left -= ease * left;
                pace.fast()
            })
            .collect()
    }

    /// Slow notches never cross the threshold at any frame rate; a spun wheel does,
    /// without blinking between its notches, and is slow again soon after it stops.
    /// flip: `step` taking `now` as the speed, unaveraged → fails at "notch by notch".
    #[test]
    fn notches_are_slow_and_a_spun_wheel_is_fast() {
        for hz in [30.0, 60.0, 144.0] {
            assert!(
                !wheel(hz, 6, 0.3).contains(&true),
                "notch by notch at {hz} Hz"
            );
            let spun = wheel(hz, 30, 0.04);
            let stop = (30.0 * 0.04 * hz) as usize;
            let first = spun.iter().position(|f| *f).expect("a spun wheel is fast");
            assert!(first < stop / 2, "fast early at {hz} Hz");
            assert!(
                spun[first..stop].iter().all(|f| *f),
                "steady while spun at {hz} Hz"
            );
            assert!(
                !spun[stop + (0.5 * hz) as usize..].contains(&true),
                "slow again after the stop at {hz} Hz"
            );
        }
    }

    /// A second pass at the same time keeps the speed and loses no movement.
    /// flip: `step` storing the offset before its `dt` test → fails at "counted".
    #[test]
    fn a_repeated_pass_keeps_the_speed() {
        let mut pace = ScrollPace::default();
        pace.step(0.0, 0.0);
        pace.step(0.1, 100.0);
        let speed = pace.speed;
        pace.step(0.1, 300.0);
        assert_eq!(pace.speed, speed, "kept");
        pace.step(0.2, 300.0);
        assert!(pace.speed > speed, "counted");
    }

    /// A fast list keeps asking for frames after its last scroll until one past the
    /// first slow one, then lets the app idle.
    /// flip: `track` without its `request_repaint` → fails at "asks while fast".
    #[test]
    fn a_fast_list_asks_for_frames_until_it_is_slow() {
        let ctx = crate::theme::test_context();
        let mut pace = ScrollPace::default();
        let mut frame = |time: f64, offset: f32| {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let out = ctx.run_ui(input, |ui| pace.track(ui.ctx(), offset));
            let asked = out.viewport_output[&egui::ViewportId::ROOT].repaint_delay
                == std::time::Duration::ZERO;
            (pace.fast(), asked)
        };
        // egui asks for a few frames of its own at the start.
        for f in 0..10 {
            frame(f as f64 * 0.016, 0.0);
        }
        assert_eq!(frame(0.2, 0.0), (false, false), "idle before");
        assert_eq!(frame(0.216, 500.0), (true, true), "asks while fast");
        assert_eq!(frame(0.232, 500.0), (true, true), "and once stopped");
        let mut later = (1..100).map(|f| frame(0.232 + f as f64 * 0.016, 500.0));
        let first_slow = later.find(|(fast, _)| !fast);
        assert_eq!(first_slow, Some((false, true)), "one more once slow");
        assert_eq!(later.next(), Some((false, false)), "then idle");
    }
}
