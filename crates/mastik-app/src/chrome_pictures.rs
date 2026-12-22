//! A few settled surfaces of the chrome held to approved pictures
//! (`tests/chrome/`), for what `control_audit` cannot see: a wrong glyph, a
//! crooked row, a clipped label.
//!
//! Drawn by egui's own renderer on Windows' software adapter (WARP), so the
//! pictures do not depend on the machine's GPU. The artwork is not in them: a
//! headless app has no device to draw it with.
//!
//! A trial, so ignored by default: `cargo test -p mastik-app --bin mastik --
//! chrome_pictures --ignored`. A failure leaves `<name>.new.png` and
//! `<name>.diff.png` beside the approved picture; `UPDATE_SNAPSHOTS=1` approves
//! what is drawn.

use crate::app::MastikApp;
use crate::control_audit::{SCREEN, settle, with_a_chart, with_a_rect};
use crate::theme::color::Theme;
use eframe::egui_wgpu::{RenderState, RendererOptions};
use eframe::{egui, wgpu};
use egui::{Pos2, Rect, TexturesDelta, pos2, vec2};
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
use egui_kittest::{SnapshotOptions, TestRenderer as _, try_image_snapshot_options};
use std::sync::{Arc, Mutex};

/// Takes each frame's texture updates for the renderer. Installed before
/// `theme::install`, whose `DropTextures` clears what is left.
struct KeepTextures(Arc<Mutex<TexturesDelta>>);

impl egui::Plugin for KeepTextures {
    fn debug_name(&self) -> &'static str {
        "KeepTextures"
    }

    fn output_hook(&mut self, _ctx: &egui::Context, output: &mut egui::FullOutput) {
        let delta = std::mem::take(&mut output.textures_delta);
        self.0.lock().unwrap().append(delta);
    }
}

struct Surface {
    name: &'static str,
    app: fn(&egui::Context) -> MastikApp,
    open: fn(&egui::Context, &mut MastikApp),
    /// The part of the screen the picture keeps, close round the surface so a
    /// change elsewhere leaves it alone.
    crop: Rect,
}

fn surfaces() -> [Surface; 5] {
    let inspector = MastikApp::inspector_column(Rect::from_min_size(Pos2::ZERO, SCREEN));
    [
        Surface {
            name: "panes",
            app: with_a_rect,
            open: |_, _| {},
            crop: Rect::from_min_size(Pos2::ZERO, vec2(420.0, 620.0)),
        },
        Surface {
            name: "rect-inspector",
            app: with_a_rect,
            open: |_, _| {},
            crop: inspector.with_max_y(1220.0),
        },
        Surface {
            name: "chart-inspector",
            app: with_a_chart,
            open: |_, a| a.close_chart_data(),
            crop: inspector,
        },
        Surface {
            name: "stroke-popover",
            app: with_a_rect,
            open: |_, a| a.popovers.stroke_menu = Some(0),
            crop: Rect::from_min_size(pos2(730.0, 1010.0), vec2(290.0, 580.0)),
        },
        Surface {
            name: "batch-rename",
            app: with_a_rect,
            open: |c, a| a.open_batch_rename(c, None),
            crop: Rect::from_min_size(pos2(390.0, 590.0), vec2(590.0, 460.0)),
        },
    ]
}

fn draw(state: RenderState, theme: Theme, s: &Surface) -> image::RgbaImage {
    let ctx = egui::Context::default();
    let textures = Arc::new(Mutex::new(TexturesDelta::default()));
    ctx.add_plugin(KeepTextures(textures.clone()));
    crate::theme::install(&ctx);
    crate::theme::apply(&ctx, theme);
    let mut app = (s.app)(&ctx);
    settle(&ctx, &mut app);
    (s.open)(&ctx, &mut app);
    let out = settle(&ctx, &mut app);
    let mut renderer = WgpuTestRenderer::from_render_state(state);
    renderer.handle_delta(&mut textures.lock().unwrap());
    let mut picture = renderer.render(&ctx, &out).expect("the frame renders");
    // What nothing painted shows the colour the window is cleared to.
    let clear = eframe::App::clear_color(&app, &ctx.global_style().visuals);
    for p in picture.pixels_mut() {
        let left = 1.0 - f32::from(p.0[3]) / 255.0;
        for (c, under) in p.0.iter_mut().zip(clear) {
            *c = (f32::from(*c) + under * 255.0 * left).round() as u8;
        }
        p.0[3] = 255;
    }
    let (x, y) = (s.crop.min.x as u32, s.crop.min.y as u32);
    let (w, h) = (s.crop.width() as u32, s.crop.height() as u32);
    image::imageops::crop_imm(&picture, x, y, w, h).to_image()
}

/// Each surface draws as its approved picture, in both themes.
/// flip: a fold head's word a point to the right → fails at "panes"; the
/// *Rotation* field wearing `icon::ANGLE` → at "rect-inspector"; `divider` at
/// alpha 27 → at "panes".
#[test]
#[ignore = "a trial: the pictures are approved on one machine's WARP"]
fn the_chrome_draws_as_approved() {
    let run = || {
        let mut faults = Vec::new();
        for (theme, word) in [(Theme::Dark, "dark"), (Theme::Light, "light")] {
            for s in surfaces() {
                // A renderer takes a fresh state only.
                let state = create_render_state(default_wgpu_setup(), RendererOptions::PREDICTABLE);
                let info = state.adapter.get_info();
                assert_eq!(info.device_type, wgpu::DeviceType::Cpu, "WARP: {info:?}");
                let picture = draw(state, theme, &s);
                let options = SnapshotOptions::new()
                    .output_path(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/chrome"));
                let name = format!("{}-{word}", s.name);
                if let Err(e) = try_image_snapshot_options(&picture, name, &options) {
                    faults.push(e.to_string());
                }
            }
        }
        assert!(faults.is_empty(), "{}", faults.join("\n"));
    };
    // A debug build gives each fixture's app a slot past the test thread's stack.
    let thread = std::thread::Builder::new().stack_size(64 << 20);
    if let Err(panic) = thread.spawn(run).expect("a thread").join() {
        std::panic::resume_unwind(panic);
    }
}
