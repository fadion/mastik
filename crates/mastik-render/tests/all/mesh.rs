//! A mesh gradient through the scene walk and both backends: its picture lands
//! on the paint's frame, its corners take their colours and its middle mixes.
//!
//! The GPU comparison is `#[ignore]` like the rest of the on-device suite. Run
//! with `cargo test -p mastik-render --release --test all mesh:: -- --ignored`.

use mastik_core::kurbo::{Affine, Rect, Size};
use mastik_core::mesh::MeshGradient;
use mastik_core::peniko::Color;
use mastik_core::{
    Brush, Document, Fill, IdSource, NodeKind, Operation, Resolved, Stroke, Transaction,
    item::keyed_by_position,
};
use mastik_render::{ImageStore, RenderOverrides, VelloCpuRenderer, VelloGpuRenderer, Viewport};

const W: u32 = 140;
const H: u32 = 120;

/// Red and blue across the top, lime and white across the bottom, mixed in sRGB
/// so the middle is the plain average.
fn corners() -> MeshGradient {
    let mut m = MeshGradient::grid(2, 2, |u, v| match (u > 0.5, v > 0.5) {
        (false, false) => Color::from_rgb8(255, 0, 0),
        (true, false) => Color::from_rgb8(0, 0, 255),
        (false, true) => Color::from_rgb8(0, 255, 0),
        (true, true) => Color::WHITE,
    });
    m.smooth = false;
    m
}

/// A 100 × 100 square at (20, 10) filled with `fill`, and stroked with it 8 px
/// wide when `stroked`.
fn square(fill: MeshGradient, stroked: bool) -> (Document, Resolved) {
    let mut ids = IdSource::new(0x3E5);
    let root = ids.mint();
    let mut doc = Document::new(root);
    let r = ids.mint();
    let mut ops = vec![
        Operation::CreateNode {
            id: r,
            parent: root,
            index: 0,
            kind: NodeKind::Rect {
                size: Size::new(100.0, 100.0),
                corner_radii: Default::default(),
                corner_smoothing: 0.0,
            },
            transform: Some(Affine::translate((20.0, 10.0))),
            name: None,
        },
        Operation::SetFills {
            id: r,
            fills: keyed_by_position([Fill {
                brush: Brush::Mesh(fill.clone()).into(),
                visible: !stroked,
            }]),
        },
    ];
    if stroked {
        ops.push(Operation::SetStrokes {
            id: r,
            strokes: keyed_by_position([Stroke {
                brush: Brush::Mesh(fill).into(),
                width: 8.0,
                ..Stroke::default()
            }]),
        });
    }
    doc.apply(&Transaction(ops)).unwrap();
    let res = Resolved::rebuild(&doc);
    (doc, res)
}

fn viewport() -> Viewport {
    Viewport {
        view: Rect::new(0.0, 0.0, f64::from(W), f64::from(H)),
        pixel_size: (W, H),
    }
}

fn cpu(doc: &Document, res: &Resolved) -> Vec<u8> {
    let (px, w, _) = VelloCpuRenderer::new().render_to_rgba(
        doc,
        res,
        &viewport(),
        &ImageStore::default(),
        doc.first_page(),
    );
    assert_eq!(w, W);
    px
}

fn at(px: &[u8], x: u32, y: u32) -> [u8; 4] {
    let i = ((y * W + x) * 4) as usize;
    [px[i], px[i + 1], px[i + 2], px[i + 3]]
}

fn near(a: [u8; 4], b: [u8; 4], tol: u8) -> bool {
    a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= tol)
}

/// The square's corners take the mesh's corner colours, its middle the mix of all
/// four, and nothing is drawn outside it.
/// flip: `scene::framing_of` answering `None` for a mesh → fails at the top-left
/// corner (the picture lands on the unit square at the page origin).
#[test]
fn a_mesh_fill_puts_its_corners_on_the_shapes_corners() {
    let (doc, res) = square(corners(), false);
    let px = cpu(&doc, &res);
    assert!(
        near(at(&px, 22, 12), [255, 0, 0, 255], 16),
        "top left {:?}",
        at(&px, 22, 12)
    );
    assert!(
        near(at(&px, 117, 12), [0, 0, 255, 255], 16),
        "top right {:?}",
        at(&px, 117, 12)
    );
    assert!(near(at(&px, 22, 107), [0, 255, 0, 255], 16), "bottom left");
    assert!(
        near(at(&px, 117, 107), [255, 255, 255, 255], 16),
        "bottom right"
    );
    let mid = at(&px, 70, 60);
    assert!(
        near(mid, [128, 128, 128, 255], 8),
        "the middle mixes: {mid:?}"
    );
    assert_eq!(at(&px, 5, 5)[3], 0, "nothing outside the square");
}

/// The mesh's opacity fades the whole picture.
/// flip: `mesh::to_backend` leaving the sampler's alpha at 1 → fails at the alpha.
#[test]
fn a_mesh_fades_by_its_opacity() {
    let mut m = corners();
    m.opacity = 0.5;
    let (doc, res) = square(m, false);
    let a = at(&cpu(&doc, &res), 70, 60)[3];
    assert!((120..=136).contains(&a), "half opaque: {a}");
}

/// A stroke with a mesh is the picture clipped to the stroke: its colour where
/// the stroke runs, nothing inside the square.
#[test]
fn a_mesh_stroke_draws_the_picture_along_the_stroke() {
    let (doc, res) = square(corners(), true);
    let px = cpu(&doc, &res);
    assert!(
        near(at(&px, 20, 12), [255, 0, 0, 255], 24),
        "{:?}",
        at(&px, 20, 12)
    );
    assert_eq!(at(&px, 70, 60)[3], 0, "the fill is hidden");
}

/// The GPU frame of `doc`, RGBA over white.
fn gpu_frame(doc: &Document, res: &Resolved) -> Option<Vec<u8>> {
    let instance = wgpu::Instance::default();
    let adapter =
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
    let (device, queue) =
        pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).ok()?;
    let mut renderer = VelloGpuRenderer::new(&device).expect("vello renderer");
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("mesh"),
        size: wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    renderer
        .render(
            &device,
            &queue,
            doc,
            res,
            &viewport(),
            &RenderOverrides::default(),
            &tex.create_view(&Default::default()),
            Color::WHITE,
            &ImageStore::default(),
            doc.first_page(),
        )
        .expect("render");
    let bpr = (W * 4).div_ceil(256) * 256;
    let buf = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(bpr * H),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = device.create_command_encoder(&Default::default());
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture: &tex,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buf,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bpr),
                rows_per_image: Some(H),
            },
        },
        wgpu::Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
    );
    queue.submit([enc.finish()]);
    let slice = buf.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        })
        .expect("poll");
    let data = slice.get_mapped_range().expect("mapped range");
    let mut out = Vec::with_capacity((W * H * 4) as usize);
    for y in 0..H {
        let row = (y * bpr) as usize;
        out.extend_from_slice(&data[row..row + (W * 4) as usize]);
    }
    Some(out)
}

/// The canvas draws the mesh as the export does, within a few levels inside the
/// square (the GPU frame is over white; the square is opaque).
#[test]
#[ignore = "on-device GPU"]
fn the_canvas_draws_a_mesh_as_the_export_does() {
    let (doc, res) = square(corners(), false);
    let cpu = cpu(&doc, &res);
    let Some(gpu) = gpu_frame(&doc, &res) else {
        eprintln!("no adapter; nothing to draw");
        return;
    };
    let mut worst = 0;
    for y in 14..106 {
        for x in 24..116 {
            let (c, g) = (at(&cpu, x, y), at(&gpu, x, y));
            worst = worst.max(
                c.iter()
                    .zip(g)
                    .take(3)
                    .map(|(p, q)| p.abs_diff(q))
                    .max()
                    .unwrap(),
            );
        }
    }
    assert!(worst <= 6, "the two backends differ by {worst}");
}
