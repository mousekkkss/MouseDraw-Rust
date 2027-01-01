//! Sparse 8K viewport replay. Complete every submission before the next
//! frame, without timing the separate correctness readbacks. No surface
//! acquisition, driver timestamp features, external files or brush input.
use super::*;
use crate::Navigation;
use egui::vec2;
use std::time::Instant;

mod motion;

const WIDTH_PX: u32 = 1280;
const HEIGHT_PX: u32 = 960;
const SIZE: u32 = 8192;
const EDIT: Coord = [35, 32];
const FAR: f32 = 0.09375;
const NEAR: f32 = 0.171875;

fn sparse() -> Document {
    let mut doc = Document::new(SIZE, SIZE, Depth::Sixteen).unwrap();
    let mut layers = Vec::with_capacity(128);
    let columns = SIZE / EDGE;
    // One overlapping cluster and one distributed page per underlay.
    // Use nonconstant, partially transparent full-precision sources.
    for k in 2..128u32 {
        let mut layer = Layer::empty(u64::from(k + 1), "Underlay");
        if k % 7 == 1 { layer.blend = Blend::Multiply; }
        layer.opacity = 49722;
        layer.clip = k % 8 == 6;
        if k % 5 == 2 {
            layer.mask = Some(Tiles::default());
            layer.mask_enabled = true;
            layer.mask_default = u16::MAX;
        }
        for [tx, ty] in [
            [columns / 2 + k % 5 - 2, columns / 2 + k / 5 % 5 - 2],
            [(k * 31 + 17) % columns, (k * 7 + 11) % columns],
        ] {
            for row in 0..EDGE {
                let y = ty * EDGE + row;
                let out = layer.pixels.row_mut(tx * EDGE, y, SIZE);
                for (x, p) in out.iter_mut().enumerate() {
                    let v = (x as u32 * 379 + row * 811 + k * 199) as u16;
                    *p = [v, !v, v.rotate_left(5), 13003 + v / 2];
                }
                if let Some(mask) = &mut layer.mask {
                    let out = mask.row_mut(tx * EDGE, y, SIZE);
                    for (x, p) in out.iter_mut().enumerate() {
                        *p = [0, 0, 0, ((x as u32 + 3 * row + k) * 313) as u16];
                    }
                }
            }
        }
        layers.push(layer);
    }
    layers.push(Layer::empty(2, "Foreground"));
    layers.append(&mut doc.layers);
    doc.layers = layers;
    for (i, layer) in doc.layers[126..].iter_mut().enumerate() {
        let x = (EDIT[0] - 1 + i as u32) * EDGE;
        for j in 0..72 {
            let row = layer.pixels.row_mut(x, EDIT[1] * EDGE + 22 + j, SIZE);
            let offset = 13 + j as usize / 3;
            row[offset..offset + 45].fill([3751, 13107, 47431, 49973]);
        }
    }
    assert_eq!(doc.layers.len(), 128);
    doc
}

fn frame(gpu: &mut Gpu, nav: &mut Navigation, doc: &Document, label: &str,
         zoom: f32, angle: f32) -> Stats {
    let sample = measure(gpu, zoom, angle, |p, corners| {
        nav.paint(p, doc, corners, 64 << 20, None, None)
    });
    sample.log("gpu_navigation", label);
    sample.stats
}

struct Sample {
    stats: Stats,
    area: u32,
    plan_us: u128,
    encode_us: u128,
    submit_us: u128,
    wait_us: u128,
    submit_to_done_us: u128,
    encode_to_done_us: u128,
}

impl Sample {
    fn log(&self, prefix: &str, label: &str) {
        let s = self.stats;
        eprintln!(
            "{prefix} frame={label} level={} callback_area={} visible={} rebuilt={} \
             samples={} reused={} uploads={} bytes={} batches={} atlas={} plan_us={} encode_us={} \
             submit_us={} wait_us={} submit_to_done_us={} encode_to_done_us={}",
            s.level, self.area, s.visible_tiles, s.composited_tiles, s.composited_pixels, s.reused_tiles,
            s.uploaded_tiles, s.upload_bytes, s.batches, s.atlas_bytes, self.plan_us,
            self.encode_us, self.submit_us, self.wait_us, self.submit_to_done_us, self.encode_to_done_us,
        );
    }
}

fn measure(gpu: &mut Gpu, zoom: f32, angle: f32,
           mut paint: impl FnMut(&egui::Painter, [Pos2; 4]) -> bool) -> Sample {
    let screen = Rect::from_min_size(Pos2::ZERO, vec2(WIDTH_PX as f32, HEIGHT_PX as f32));
    let (sin, cos) = angle.sin_cos();
    let dx = vec2(cos, sin) * (SIZE as f32 * zoom);
    let dy = vec2(-dx.y, dx.x);
    let origin = screen.center() - (dx + dy) * 0.5;
    let corners = [origin, origin + dx, origin + dx + dy, origin + dy];
    let start = Instant::now();
    let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
    let output = gpu.ctx.run(raw, |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background()).with_clip_rect(screen);
        assert!(paint(&p, corners));
    });
    let desc = ScreenDescriptor {
        size_in_pixels: [WIDTH_PX, HEIGHT_PX],
        pixels_per_point: output.pixels_per_point,
    };
    let jobs = gpu.ctx.tessellate(output.shapes, desc.pixels_per_point);
    let area = jobs.iter().find_map(|j| match &j.primitive {
        egui::epaint::Primitive::Callback(cb) => Some(cb.rect.area().round() as u32),
        _ => None,
    }).unwrap();
    for (id, change) in output.textures_delta.set {
        gpu.renderer.update_texture(&gpu.device, &gpu.queue, id, &change);
    }
    let encode = Instant::now();
    let view = gpu.output.create_view(&Default::default());
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    // update_buffers may itself submit batches when the source atlas fills.
    let before = gpu.renderer.update_buffers(&gpu.device, &gpu.queue, &mut encoder, &jobs, &desc);
    {
        let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Sparse viewport replay"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            occlusion_query_set: None,
            timestamp_writes: None,
        });
        gpu.renderer.render(&mut pass.forget_lifetime(), &jobs, &desc);
    }
    let commands = encoder.finish();
    let submit = Instant::now();
    gpu.queue.submit(before.into_iter().chain([commands]));
    let wait = Instant::now();
    gpu.device.poll(wgpu::Maintain::Wait);
    let done = Instant::now();
    Sample {
        stats: take_prepared(&mut gpu.renderer).expect("missing projection"),
        area,
        plan_us: (encode - start).as_micros(),
        encode_us: (submit - encode).as_micros(),
        submit_us: (wait - submit).as_micros(),
        wait_us: (done - wait).as_micros(),
        submit_to_done_us: (done - submit).as_micros(),
        encode_to_done_us: (done - encode).as_micros(),
    }
}

fn read_screen(gpu: &Gpu) -> Vec<u8> {
    read_texture(gpu, &gpu.output, 4)
}

fn read_texture(gpu: &Gpu, source: &Texture, bytes_per_pixel: u32) -> Vec<u8> {
    let size = source.size();
    let stride = size.width * bytes_per_pixel;
    assert_eq!(stride % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
    let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Untimed projection readback"),
        size: u64::from(stride) * u64::from(size.height) * u64::from(size.depth_or_array_layers),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    encoder.copy_texture_to_buffer(
        source.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(stride),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    read.slice(..).map_async(wgpu::MapMode::Read, move |result| tx.send(result).unwrap());
    gpu.device.poll(wgpu::Maintain::Wait);
    rx.recv().unwrap().unwrap();
    read.slice(..).get_mapped_range().to_vec()
}

#[test]
#[ignore = "requires Vulkan or DX12, synchronizes the queue per frame"]
fn sparse_navigation_frames() {
    let mut gpu = pollster::block_on(Gpu::new());
    gpu.output = texture(&gpu.device, "Large offscreen view", [WIDTH_PX, HEIGHT_PX, 1],
                         FORMAT, TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC);
    let mut doc = sparse();
    let mut nav = Navigation::default();
    let cold = frame(&mut gpu, &mut nav, &doc, "cold", FAR, 0.);
    assert_eq!(cold.level, 3);
    assert_eq!(cold.composited_tiles, cold.visible_tiles);
    let initial = read_screen(&gpu);
    let painted = initial.chunks_exact(4).filter(|p| p[3] != 0).count();
    assert!(painted > 0 && painted < (WIDTH_PX * HEIGHT_PX / 10) as usize);
    eprintln!("gpu_navigation nonzero_alpha={painted}");
    for angle in [0., 0.08, -0.13, 0.19, -0.2, 0.11, 0.] {
        let warm = frame(&mut gpu, &mut nav, &doc, "warm_rotate", FAR, angle);
        assert_eq!(warm.visible_tiles, cold.visible_tiles);
        assert_eq!((warm.composited_tiles, warm.upload_bytes), (0, 0));
    }
    assert!(initial == read_screen(&gpu), "warm rotation did not restore the image");

    // Prime one foreground slot, then make an edit inside a single 8x8
    // reduction cell, once with its old pixels alive and once without.
    for (label, word) in [("prime", 32771), ("held", 65003), ("released", 417)] {
        let old = (label == "held").then(|| doc.current_plane().tile(EDIT).unwrap().clone());
        for y in 56..59 {
            let row = doc.active_mut().pixels.row_mut(EDIT[0] * EDGE, EDIT[1] * EDGE + y, SIZE);
            row[40..44].fill([word, 529, 317, 64031]);
        }
        let edited = frame(&mut gpu, &mut nav, &doc, label, FAR, 0.);
        assert_eq!(edited.composited_tiles, 1);
        if old.is_some() {
            assert_eq!((edited.upload_bytes, edited.composited_pixels), (4 * 3 * 8, 8 * 8));
        }
    }
    let after = read_screen(&gpu);
    assert!(after != initial, "foreground change was lost");
    let boundary = frame(&mut gpu, &mut nav, &doc, "hysteresis", 0.136, 0.09);
    assert_eq!(boundary.level, cold.level);
    for _ in 0..2 {
        assert_eq!(frame(&mut gpu, &mut nav, &doc, "zoom_in", NEAR, 0.17).level, 2);
        frame(&mut gpu, &mut nav, &doc, "rotate_near", NEAR, -0.09);
        assert_eq!(frame(&mut gpu, &mut nav, &doc, "zoom_out", FAR, 0.).level, 3);
        assert!(after == read_screen(&gpu), "zoom round trip changed the image");
    }
    trim(&mut gpu.renderer);
    frame(&mut gpu, &mut nav, &doc, "fresh", FAR, 0.);
    assert!(after == read_screen(&gpu), "cached projection differs from a fresh frame");
}
