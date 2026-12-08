//! Viewport camera: pure screen<->world math for pan/zoom (§9.2).
//!
//! The camera is expressed in DEVICE PIXELS (matching the Vello render target),
//! so the app multiplies egui point coordinates by `pixels_per_point` before
//! calling in. The camera's functions are pure and unit-tested; the egui glue in
//! `app.rs` only feeds them events. Below them, the wheel and pinch readers turn
//! this frame's input into the pan and zoom the canvas, minimap and present mode apply.

use eframe::egui;
use mastik_core::kurbo::{Point, Rect, Vec2};
use mastik_render::Viewport;

/// Camera over the infinite canvas: what world point sits at the canvas center,
/// and how many device pixels one world unit occupies.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera {
    pub center: Point,
    pub zoom: f64,
}

impl Default for Camera {
    fn default() -> Self {
        // Centered over a default 800x600 artboard placed at the origin.
        Self {
            center: Point::new(400.0, 300.0),
            zoom: 1.0,
        }
    }
}

/// The closest and furthest the camera may sit, and the only statement of it
/// **inside this crate** (§15 D689).
///
/// ⚠️ **`pub(crate)` because they were private and the range was therefore
/// spelled twice.** `Camera::zoom` is a `pub` field, so [`Camera::zoom_by`] was
/// never the only writer: `MastikApp::zoom_to` — *Zoom to fit* and *Fit
/// selection* — wrote `zoom.clamp(0.02, 256.0)` with the same two numbers as
/// bare literals, because there was nothing to name. Changing a bound here moved
/// every wheel, chord and menu zoom and left the fit paths on the old one, with
/// every gate green. Assert against these rather than against `256.0`, or a test
/// pins the literal instead of the rule.
///
/// ⚠️ **There is a third reader of the number and `pub(crate)` cannot reach
/// it.** §15 D402 and D403 cost GPU work against *"the app's own `MAX_ZOOM` is
/// 256"*, and the test that exercises that lives in `mastik-render`; `mastik-app`
/// declares only `[[bin]] name = "mastik"` and has **no lib target**, so no other
/// crate can name this constant at any visibility. D689 closed the two
/// statements inside this crate and deliberately does not claim to have closed
/// that one — moving the range into `mastik-core` is what would, and that is a
/// larger question than the duplication was.
pub(crate) const MIN_ZOOM: f64 = 0.02;
pub(crate) const MAX_ZOOM: f64 = 256.0;

impl Camera {
    /// The world-space rectangle visible in a canvas of `pixel_size` device px.
    ///
    /// Its corner is moved by under half a pixel so that the world's origin lands
    /// on a whole device pixel: a pan then moves the whole drawing by whole pixels,
    /// which lets the canvas move its last frame instead of drawing a new one. The
    /// center stays exact, so the rounding never accumulates.
    pub fn viewport(&self, pixel_size: (u32, u32)) -> Viewport {
        let w = pixel_size.0 as f64 / self.zoom;
        let h = pixel_size.1 as f64 / self.zoom;
        let corner = |c: f64, span: f64| ((c - span / 2.0) * self.zoom).round() / self.zoom;
        let (x0, y0) = (corner(self.center.x, w), corner(self.center.y, h));
        Viewport {
            view: Rect::new(x0, y0, x0 + w, y0 + h),
            pixel_size,
        }
    }

    /// Map a canvas-local pixel offset (from the canvas top-left) to world space.
    pub fn screen_to_world(&self, screen_px: Vec2, pixel_size: (u32, u32)) -> Point {
        let view = self.viewport(pixel_size).view;
        Point::new(
            view.min_x() + screen_px.x / self.zoom,
            view.min_y() + screen_px.y / self.zoom,
        )
    }

    /// Map a world point to a canvas-local pixel offset.
    pub fn world_to_screen(&self, world: Point, pixel_size: (u32, u32)) -> Vec2 {
        let view = self.viewport(pixel_size).view;
        Vec2::new(
            (world.x - view.min_x()) * self.zoom,
            (world.y - view.min_y()) * self.zoom,
        )
    }

    /// Pan by a device-pixel delta (content follows the cursor).
    pub fn pan_pixels(&mut self, delta_px: Vec2) {
        self.center -= delta_px / self.zoom;
    }

    /// Put the camera at `zoom`, clamped into [`MIN_ZOOM`]`..=`[`MAX_ZOOM`].
    ///
    /// **The one place the range is enforced** (§15 D689). Every writer that is
    /// not setting a known-good constant goes through here, so the bounds have a
    /// single implementation rather than one per caller. It does not close the
    /// `pub` field — a caller can still assign `zoom` directly, and
    /// `Action::ZoomReset` deliberately does, writing `1.0` — but it means a
    /// caller with a *computed* zoom has somewhere to put it that is named after
    /// the rule.
    pub fn set_zoom(&mut self, zoom: f64) {
        self.zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
    }

    /// Zoom by `factor`, keeping the world point under `anchor_px` where it is on
    /// screen to within a device pixel ([`Self::viewport`] rounds its corner).
    pub fn zoom_by(&mut self, factor: f64, anchor_px: Vec2, pixel_size: (u32, u32)) {
        let before = self.screen_to_world(anchor_px, pixel_size);
        self.set_zoom(self.zoom * factor);
        let after = self.screen_to_world(anchor_px, pixel_size);
        self.center += before - after;
    }
}

/// This frame's wheel travel in points, as `(pan, zoom)`: `Ctrl` or `Alt` zooms,
/// `Shift` pans sideways, a plain wheel pans. `page` is what one page of a
/// page-unit wheel is worth. Shared by the canvas and present mode.
///
/// `wheel.zooms` swaps a mouse wheel's plain and `Ctrl`/`Alt` meanings
/// ([`is_mouse_wheel`]); a touchpad's two-finger scroll and pinch keep theirs.
/// `wheel.invert` turns a mouse wheel's zoom around, and a touchpad's pinch never.
pub(crate) fn wheel_travel(ctx: &egui::Context, page: f32, wheel: Wheel) -> (egui::Vec2, f32) {
    let (mut pan, mut zoom) = (egui::Vec2::ZERO, 0.0_f32);
    for (d, modifiers, mouse) in wheel_events(ctx, page) {
        // `x + y` when modified: the platform may have swapped the axis.
        // `Alt` aliases `Ctrl` (`docs/shortcuts.md` §9).
        let zoom_key = modifiers.command || modifiers.alt;
        let turn = if mouse && wheel.invert { -1.0 } else { 1.0 };
        if wheel.zooms && mouse && !modifiers.shift {
            if zoom_key {
                pan.y += d.x + d.y;
            } else {
                zoom += turn * (d.x + d.y);
            }
        } else if zoom_key {
            zoom += turn * (d.x + d.y);
        } else if modifiers.shift {
            pan.x += d.x + d.y;
        } else {
            pan += d;
        }
    }
    (pan, zoom)
}

/// This frame's wheel travel in points, all of it as zoom, on any axis and with any
/// modifier: the minimap's wheel, which has nothing to pan. `invert` turns a
/// mouse wheel's around, as in [`wheel_travel`].
pub(crate) fn wheel_zoom_only(ctx: &egui::Context, page: f32, invert: bool) -> f32 {
    wheel_events(ctx, page)
        .into_iter()
        .map(|(d, _, mouse)| {
            if mouse && invert {
                -(d.x + d.y)
            } else {
                d.x + d.y
            }
        })
        .sum()
}

/// What the wheel does under the Settings modal's *Canvas* switches: whether a
/// mouse wheel zooms rather than pans, and whether its zoom is turned around.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Wheel {
    pub zooms: bool,
    pub invert: bool,
}

impl From<&crate::prefs::CanvasPrefs> for Wheel {
    fn from(c: &crate::prefs::CanvasPrefs) -> Self {
        Self {
            zooms: c.wheel_zooms,
            invert: c.invert_zoom,
        }
    }
}

/// This frame's wheel events in points, each with its modifiers and whether it
/// came from a mouse wheel ([`is_mouse_wheel`]). `page` is what one page of a
/// page-unit wheel is worth.
fn wheel_events(ctx: &egui::Context, page: f32) -> Vec<(egui::Vec2, egui::Modifiers, bool)> {
    // Read before taking the input lock — `Context::options` takes its own.
    let per_line = ctx.options(|o| o.input_options.line_scroll_speed).max(1.0);
    ctx.input(|i| {
        i.events
            .iter()
            .filter_map(|ev| match ev {
                egui::Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                    ..
                } => {
                    let d = match unit {
                        egui::MouseWheelUnit::Point => *delta,
                        egui::MouseWheelUnit::Line => *delta * per_line,
                        egui::MouseWheelUnit::Page => *delta * page,
                    };
                    Some((d, *modifiers, is_mouse_wheel(*unit, *delta)))
                }
                _ => None,
            })
            .collect()
    })
}

/// Whether a wheel event came from a mouse's notched wheel rather than a touchpad:
/// a page delta, or a line delta of whole lines. Not the line unit alone: on
/// Windows every wheel message, a precision touchpad's scroll and pinch included,
/// arrives in lines, but a touchpad's come in fractions of one and a notch is one.
/// A free-spinning wheel's fractional lines read as a touchpad and pan.
pub(crate) fn is_mouse_wheel(unit: egui::MouseWheelUnit, delta: egui::Vec2) -> bool {
    match unit {
        egui::MouseWheelUnit::Point => false,
        egui::MouseWheelUnit::Page => true,
        egui::MouseWheelUnit::Line => {
            delta != egui::Vec2::ZERO && delta.x.fract() == 0.0 && delta.y.fract() == 0.0
        }
    }
}

#[cfg(test)]
mod wheel_tests {
    use eframe::egui;

    fn wheel(unit: egui::MouseWheelUnit, y: f32, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::MouseWheel {
            unit,
            delta: egui::vec2(0.0, y),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers,
        }
    }

    fn travel(ev: egui::Event, wheel_zooms: bool) -> (egui::Vec2, f32) {
        travel_with(
            ev,
            super::Wheel {
                zooms: wheel_zooms,
                invert: false,
            },
        )
    }

    fn travel_with(ev: egui::Event, wheel: super::Wheel) -> (egui::Vec2, f32) {
        let ctx = crate::theme::test_context();
        let mut out = (egui::Vec2::ZERO, 0.0);
        let input = egui::RawInput {
            events: vec![ev],
            ..Default::default()
        };
        let _ = ctx.run_ui(input, |ui| {
            out = super::wheel_travel(ui.ctx(), 100.0, wheel);
        });
        out
    }

    /// *Invert zoom direction* turns a mouse wheel's zoom around, plain under
    /// wheel-zoom and with `Ctrl` under scroll-to-pan, and leaves a touchpad's
    /// pinch (fractional `Ctrl` lines) and its pan alone.
    ///
    /// flip: `wheel_travel` turning every event rather than a mouse wheel's →
    /// fails at "a pinch keeps its direction".
    #[test]
    fn invert_zoom_turns_a_mouse_wheels_zoom_only() {
        use egui::{Modifiers as M, MouseWheelUnit as U};
        let inv = |zooms| super::Wheel {
            zooms,
            invert: true,
        };
        let (_, plain) = travel(wheel(U::Line, 1.0, M::NONE), true);
        let (_, turned) = travel_with(wheel(U::Line, 1.0, M::NONE), inv(true));
        assert!(
            plain > 0.0 && turned == -plain,
            "a notch zooms the other way"
        );
        let (_, turned) = travel_with(wheel(U::Line, 1.0, M::COMMAND), inv(false));
        assert!(turned < 0.0, "Ctrl+notch under scroll-to-pan too");
        let (_, pinch) = travel_with(wheel(U::Line, 0.3, M::COMMAND), inv(false));
        assert!(pinch > 0.0, "a pinch keeps its direction");
        let (pan, zoom) = travel_with(wheel(U::Line, 1.0, M::NONE), inv(false));
        assert!(
            zoom == 0.0 && pan.y > 0.0,
            "and a plain notch still pans the same way"
        );
    }

    /// With the preference on, a notch zooms and `Ctrl`+notch pans; a touchpad's
    /// fractional lines and points pan, and its pinch (`Ctrl`, fractional) zooms.
    ///
    /// flip: `is_mouse_wheel` answering true for every line delta → fails at "a touchpad's fractional lines pan"
    #[test]
    fn the_wheel_zoom_preference_swaps_a_mouse_wheel_only() {
        use egui::{Modifiers as M, MouseWheelUnit as U};
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::NONE), false);
        assert!(zoom == 0.0 && pan.y != 0.0, "off: a notch pans");
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::NONE), true);
        assert!(zoom > 0.0 && pan == egui::Vec2::ZERO, "on: a notch zooms");
        let (pan, zoom) = travel(wheel(U::Line, -2.0, M::COMMAND), true);
        assert!(zoom == 0.0 && pan.y < 0.0, "on: Ctrl+notch pans");
        let (pan, zoom) = travel(wheel(U::Line, 0.25, M::NONE), true);
        assert!(
            zoom == 0.0 && pan.y > 0.0,
            "a touchpad's fractional lines pan"
        );
        let (pan, zoom) = travel(wheel(U::Point, 12.0, M::NONE), true);
        assert!(zoom == 0.0 && pan.y > 0.0, "points pan");
        let (_, zoom) = travel(wheel(U::Line, 0.3, M::COMMAND), true);
        assert!(zoom > 0.0, "a Windows pinch still zooms");
        let (pan, zoom) = travel(wheel(U::Line, 1.0, M::SHIFT), true);
        assert!(
            zoom == 0.0 && pan.x != 0.0,
            "Shift+notch still pans sideways"
        );
    }
}

/// The zoom factor for `zoom` points of [`wheel_travel`]: a 40pt wheel notch is
/// about 7%, a third of egui's `scroll_zoom_speed`, so 100% to 30% takes ~18
/// notches. Clamped: a trackpad can deliver a whole gesture in one frame.
pub(crate) fn wheel_zoom_factor(zoom: f32) -> f64 {
    (f64::from(zoom) / 600.0).exp().clamp(0.2, 5.0)
}

/// This frame's pinch as a zoom factor, `1.0` with none. macOS sends a trackpad
/// pinch as a gesture, which egui hands on as `Event::Zoom`; a Windows trackpad
/// sends `Ctrl`+wheel, which [`wheel_travel`] reads; a touchscreen sends touches,
/// which egui measures in `multi_touch`. Not `InputState::zoom_delta`, which
/// folds in the `Ctrl`+wheel and would count it twice. Clamped as
/// [`wheel_zoom_factor`] is.
pub(crate) fn pinch_zoom(ctx: &egui::Context) -> f64 {
    ctx.input(|i| {
        let touch = i.multi_touch().map_or(1.0, |t| f64::from(t.zoom_delta));
        let gesture = i
            .events
            .iter()
            .filter_map(|ev| match ev {
                egui::Event::Zoom(f) => Some(f64::from(*f)),
                _ => None,
            })
            .product::<f64>();
        (gesture * touch).clamp(0.2, 5.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PX: (u32, u32) = (800, 600);

    fn approx(a: Point, b: Point) {
        assert!(
            (a.x - b.x).abs() < 1e-6 && (a.y - b.y).abs() < 1e-6,
            "{a:?} vs {b:?}"
        );
    }

    #[test]
    fn screen_world_round_trips() {
        let cam = Camera::default();
        let p = Vec2::new(123.0, 456.0);
        let world = cam.screen_to_world(p, PX);
        let back = cam.world_to_screen(world, PX);
        assert!((back.x - p.x).abs() < 1e-6 && (back.y - p.y).abs() < 1e-6);
    }

    #[test]
    fn center_maps_to_canvas_middle() {
        let cam = Camera::default();
        let mid = cam.world_to_screen(cam.center, PX);
        assert!((mid.x - 400.0).abs() < 1e-6 && (mid.y - 300.0).abs() < 1e-6);
    }

    #[test]
    fn zoom_keeps_anchor_world_point_fixed() {
        let mut cam = Camera::default();
        let anchor = Vec2::new(200.0, 150.0);
        let world_before = cam.screen_to_world(anchor, PX);
        cam.zoom_by(2.5, anchor, PX);
        let world_after = cam.screen_to_world(anchor, PX);
        approx(world_before, world_after);
        assert!((cam.zoom - 2.5).abs() < 1e-9);
    }

    #[test]
    fn zoom_is_clamped() {
        let mut cam = Camera::default();
        for _ in 0..100 {
            cam.zoom_by(0.5, Vec2::new(0.0, 0.0), PX);
        }
        assert!(cam.zoom >= MIN_ZOOM);
        for _ in 0..100 {
            cam.zoom_by(2.0, Vec2::new(0.0, 0.0), PX);
        }
        assert!(cam.zoom <= MAX_ZOOM);
    }

    #[test]
    fn pan_shifts_world_under_a_fixed_screen_point() {
        let mut cam = Camera::default();
        let screen = Vec2::new(400.0, 300.0);
        let before = cam.screen_to_world(screen, PX);
        cam.pan_pixels(Vec2::new(100.0, 0.0)); // drag content right by 100px
        let after = cam.screen_to_world(screen, PX);
        // The world point under that screen position moved left by 100px/zoom.
        assert!((after.x - (before.x - 100.0)).abs() < 1e-6);
    }
}
