//! Synthetic input only. No system stylus or wall-clock claims.
use super::*;
use egui::{Color32, Pos2, Rect, pos2, vec2};

fn pen(opacity: f32) -> StrokeSpec {
    StrokeSpec {
        brush: Brush {
            size: 13.,
            opacity,
            stabilization: 0.,
            ..Brush::studio_default(Tool::Brush)
        },
        tool: Tool::Brush,
        color: [1234, 7812, 18871, 65535],
        seed: 83,
    }
}
fn sample(i: u64) -> InkPoint {
    InkPoint::new(
        9.5 + 4.7 * i as f32,
        16.5 + ((i as f32) * 0.3).sin() * 4.,
        0.86,
        i * 4167,
    )
}
#[test]
fn lead_requires_an_opaque_unmasked_hard_pen() {
    let mut doc = Document::new(128, 32, Depth::Eight).unwrap();
    let permits = |s: &StrokeSpec, d: &Document| DisplayInk::new(s, d, sample(0)).predict;
    assert!(permits(&pen(1.), &doc));
    for opacity in [0.35, 0.79, 0.99, 0.999999] {
        let feedback = DisplayInk::new(&pen(opacity), &doc, sample(0));
        assert!(!feedback.predict && !feedback.preview && feedback.sampler.is_none());
    }
    let mut s = pen(1.);
    s.brush.pressure_opacity = true;
    assert!(!permits(&s, &doc));
    s = pen(1.);
    s.brush.flow = 0.96;
    assert!(!permits(&s, &doc));
    s = pen(1.);
    s.brush.hardness = 0.8;
    assert!(!permits(&s, &doc));
    s = pen(1.);
    s.brush.texture = mousedraw_ink::Texture::new(2, 2, vec![123, 999, 1024, 26204]);
    assert!(!permits(&s, &doc));
    doc.active_mut().opacity = 65534;
    assert!(!permits(&pen(1.), &doc));
    doc.active_mut().opacity = 65535;
    doc.active_mut().alpha_lock = true;
    assert!(!permits(&pen(1.), &doc));
}
#[test]
fn semi_transparent_worker_and_fallback_keep_thin_edges_and_lift() {
    for depth in [Depth::Eight, Depth::Sixteen] {
        for opacity in [0.35, 0.79, 0.99, 1.] {
            let doc = Document::new(128, 32, depth).unwrap();
            let mut direct = Editor::new(doc.clone());
            direct.begin(pen(opacity));
            for i in 0..=21 {
                direct.push(sample(i));
            }
            direct.end_at(sample(22));
            for inline in [false, true] {
                let mut showing = Editor::new(doc.clone());
                let mut paint = Paint::default();
                let mut clock = Timing::default();
                if inline {
                    paint.disconnect();
                }
                assert!(paint.start(&mut showing, pen(opacity), sample(0)));
                for i in 1..=21 {
                    paint.point(&mut showing, sample(i));
                    if i % 3 != 0 {
                        paint.poll(&mut showing, &mut clock);
                    }
                }
                paint.release_at(&mut showing, sample(22), Instant::now());
                paint.finish_all(&mut showing, &mut clock);
                assert_eq!(paint.committed, 1);
                for y in 0..32 {
                    assert_eq!(
                        showing.doc().current_plane().row(0, y, 128),
                        direct.doc().current_plane().row(0, y, 128)
                    );
                }
            }
        }
    }
}

#[test]
#[ignore = "requires the CI Vulkan adapter"]
fn offscreen_no_second_tip_on_partially_covered_pixels() {
    use wgpu::*;
    const COUNT: u32 = 22;
    const W: u32 = 256;
    const H: u32 = 32 * COUNT;
    let mut gpu = pollster::block_on(crate::gpu::Gpu::offscreen()).unwrap();
    let texture = gpu.device.create_texture(&TextureDescriptor {
        label: Some("stroke fence"),
        size: Extent3d {
            width: W,
            height: H,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let view = texture.create_view(&Default::default());
    let ctx = egui::Context::default();
    let bounds = Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32));
    let mut checked = 0;
    for depth in [Depth::Eight, Depth::Sixteen] {
        for opacity in [0.35, 0.79, 0.99, 1.] {
            let mut handles = Vec::new();
            let out = ctx.run(
                egui::RawInput {
                    screen_rect: Some(bounds),
                    ..Default::default()
                },
                |ctx| {
                    let mut editor = Editor::new(Document::new(128, 32, depth).unwrap());
                    let mut paint = Paint::default();
                    paint.disconnect();
                    let mut timing = Timing::default();
                    assert!(paint.start(&mut editor, pen(opacity), sample(0)));
                    let canvas = ctx.layer_painter(egui::LayerId::background());
                    for i in 0..COUNT {
                        // The accepted tile prefix is exactly one input behind. The last
                        // line instead shows a pause, with nothing waiting for the writer.
                        paint.poll(&mut editor, &mut timing);
                        if i + 1 < COUNT {
                            paint.point(&mut editor, sample(u64::from(i) + 1));
                        }
                        let mut img = egui::ColorImage::new([128, 32], Color32::WHITE);
                        for y in 0..32 {
                            for x in 0..128 {
                                let p = rgba8(mousedraw_canvas::sample(editor.doc(), x, y, true));
                                img[(x as usize, y as usize)] = Color32::from_rgb(p[0], p[1], p[2]);
                            }
                        }
                        let h = ctx.load_texture(
                            format!("prefix-{i}"),
                            img,
                            egui::TextureOptions::NEAREST,
                        );
                        let r = Rect::from_min_size(pos2(0., (i * 32) as f32), vec2(128., 32.));
                        let test = r.translate(vec2(128., 0.));
                        for at in [r, test] {
                            canvas.image(
                                h.id(),
                                at,
                                Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)),
                                Color32::WHITE,
                            );
                        }
                        handles.push(h);
                        let mut target = View::new([128, 32]);
                        target.fitted = false;
                        target.layout(test);
                        paint.paint(
                            &canvas.with_clip_rect(test),
                            &target,
                            editor.doc(),
                            true,
                            120.,
                            None,
                        );
                    }
                },
            );
            gpu.draw(&ctx, out, &view, [W, H]);
            let buffer = gpu.device.create_buffer(&BufferDescriptor {
                label: None,
                size: (W * H * 4) as u64,
                usage: BufferUsages::COPY_DST | BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(W * 4),
                        rows_per_image: Some(H),
                    },
                },
                texture.size(),
            );
            gpu.queue.submit([encoder.finish()]);
            let (tx, rx) = std::sync::mpsc::channel();
            buffer
                .slice(..)
                .map_async(MapMode::Read, move |ok| tx.send(ok).unwrap());
            gpu.device.poll(Maintain::Wait);
            rx.recv().unwrap().unwrap();
            let bytes = buffer.slice(..).get_mapped_range();
            let mut changed = 0;
            for block in bytes.chunks_exact((W * 4 * 32) as usize) {
                if block
                    .chunks_exact((W * 4) as usize)
                    .any(|row| row[..512] != row[512..])
                {
                    changed += 1;
                }
            }
            if opacity == 1. {
                assert!(changed >= 20, "opaque lead missing");
            } else {
                checked += COUNT;
                assert_eq!(changed, 0, "{depth:?} opacity {opacity}");
            }
            println!("synthetic RGBA {depth:?} opacity {opacity}, differences {changed}/{COUNT}");
        }
    }
    assert_eq!(checked, 132);
}
