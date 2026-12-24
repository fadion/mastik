//! A headless app's frames as pictures, by egui's own offscreen renderer.
//!
//! The driver draws on the machine's GPU, so the canvas shows its artwork through
//! the renderer the window uses. A picture held to an approved one
//! (`chrome_pictures`) is drawn on WARP, Windows' software adapter, which is the
//! same everywhere but crashes under the canvas's renderer.

use crate::canvas::CanvasRenderer;
use eframe::egui_wgpu::{RenderState, RendererOptions, WgpuSetup};
use eframe::{egui, wgpu};
use egui::TexturesDelta;
use egui_kittest::TestRenderer as _;
use egui_kittest::wgpu::{WgpuTestRenderer, create_render_state, default_wgpu_setup};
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

pub(crate) struct Pictures {
    textures: Arc<Mutex<TexturesDelta>>,
    renderer: WgpuTestRenderer,
    device: wgpu::Device,
}

/// egui refuses to drop updates nothing took, and the last frames' may be left.
impl Drop for Pictures {
    fn drop(&mut self) {
        self.textures.lock().unwrap().clear();
    }
}

impl Pictures {
    /// A renderer for `ctx`, which must not have the theme yet, on `state`, which
    /// must not have drawn anything.
    pub(crate) fn on(ctx: &egui::Context, state: RenderState) -> Self {
        let textures = Arc::new(Mutex::new(TexturesDelta::default()));
        ctx.add_plugin(KeepTextures(textures.clone()));
        Self {
            textures,
            device: state.device.clone(),
            renderer: WgpuTestRenderer::from_render_state(state),
        }
    }

    /// A renderer for `ctx` on the machine's GPU, and a canvas on the same device;
    /// on a machine with a software adapter alone, a canvas that draws nothing.
    pub(crate) fn with_canvas(ctx: &egui::Context) -> (Self, CanvasRenderer) {
        let mut setup = default_wgpu_setup();
        if let WgpuSetup::CreateNew(new) = &mut setup {
            new.native_adapter_selector = Some(Arc::new(|adapters, _| {
                let rank = |a: &&wgpu::Adapter| match a.get_info().device_type {
                    wgpu::DeviceType::DiscreteGpu => 0,
                    wgpu::DeviceType::IntegratedGpu => 1,
                    wgpu::DeviceType::Cpu => 3,
                    _ => 2,
                };
                let best = adapters.iter().min_by_key(rank);
                best.cloned().ok_or_else(|| "no adapter".to_owned())
            }));
        }
        let state = create_render_state(setup, RendererOptions::PREDICTABLE);
        let pictures = Self::on(ctx, state.clone());
        let canvas = match state.adapter.get_info().device_type {
            wgpu::DeviceType::Cpu => CanvasRenderer::headless(),
            _ => CanvasRenderer::new(state),
        };
        (pictures, canvas)
    }

    /// The frame `out` of `ctx`, what nothing painted showing `clear`, the colour
    /// the window is cleared to.
    pub(crate) fn draw(
        &mut self,
        ctx: &egui::Context,
        out: &egui::FullOutput,
        clear: [f32; 4],
    ) -> image::RgbaImage {
        // The renderer gives its read-back a few seconds, and the artwork's work
        // is queued before it.
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the canvas has drawn");
        self.renderer
            .handle_delta(&mut self.textures.lock().unwrap());
        let mut picture = self.renderer.render(ctx, out).expect("the frame renders");
        for p in picture.pixels_mut() {
            let left = 1.0 - f32::from(p.0[3]) / 255.0;
            for (c, under) in p.0.iter_mut().zip(clear) {
                *c = (f32::from(*c) + under * 255.0 * left).round() as u8;
            }
            p.0[3] = 255;
        }
        picture
    }
}

impl super::Driver {
    /// The window as the last frame drew it.
    pub(crate) fn picture(&mut self) -> image::RgbaImage {
        let clear = eframe::App::clear_color(&self.app, &self.ctx.global_style().visuals);
        let pictures = self.pictures.as_mut().expect("a driver with pictures");
        pictures.draw(&self.ctx, &self.out, clear)
    }
}
