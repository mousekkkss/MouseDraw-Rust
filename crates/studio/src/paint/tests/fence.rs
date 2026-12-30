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
fn styled_or_feathered_backdrops_do_not_trigger_foreground_composition() {
    use mousedraw_canvas::{Layer,Selection,style,vector_mask};
    use mousedraw_style::{Kind,Style};
    let mut doc=Document::new(128,32,Depth::Sixteen).unwrap();
    doc.layers.push(Layer::empty(2,"top"));
    doc.active=2;
    let mut s=pen(1.);
    s.tool=Tool::Eraser;
    let shows=|d:&Document| DisplayInk::new(&s,d,sample(0)).preview;
    let shape=Selection::rectangle(doc.dimensions(),[32,0],[90,30]);
    assert!(shows(&doc));
    vector_mask::set(&mut doc,1,Some(&shape)).unwrap();
    assert!(shows(&doc));
    vector_mask::set(&mut doc,2,Some(&shape)).unwrap();
    assert!(!shows(&doc));
    vector_mask::set(&mut doc,2,None).unwrap();
    let mut appearance=Style::default();
    appearance.add(Kind::Stroke).unwrap();
    style::write(&mut doc.layers[0],&appearance).unwrap();
    doc.layers[0].fill_opacity=0;
    assert!(!shows(&doc));
    doc.layers[0].visible=false;
    assert!(shows(&doc));
    doc.layers[0].visible=true;
    doc.layers[0].fill_opacity=u16::MAX;
    style::set(&mut doc.layers[0],None).unwrap();
    doc.layers[0].mask=Some(Tiles::default());
    assert!(shows(&doc));
    doc.layers[0].set_mask_feather(9.).unwrap();
    assert!(!shows(&doc));
    doc.layers[0].mask_enabled=false;
    assert!(shows(&doc));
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

fn read_pixels(gpu: &crate::gpu::Gpu, texture: &wgpu::Texture) -> Vec<u8> {
    use wgpu::*;
    let size = texture.size();
    let row = 4 * size.width;
    assert_eq!(row % COPY_BYTES_PER_ROW_ALIGNMENT, 0);
    let buffer = gpu.device.create_buffer(&BufferDescriptor {
        label: None,
        size: u64::from(row) * u64::from(size.height),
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
                bytes_per_row: Some(row),
                rows_per_image: Some(size.height),
            },
        },
        size,
    );
    gpu.queue.submit([encoder.finish()]);
    let (tx, rx) = std::sync::mpsc::channel();
    buffer.slice(..).map_async(MapMode::Read, move |ok| tx.send(ok).unwrap());
    gpu.device.poll(Maintain::Wait);
    rx.recv().unwrap().unwrap();
    buffer.slice(..).get_mapped_range().to_vec()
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
            let bytes = read_pixels(&gpu, &texture);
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

fn transfer_pen() -> StrokeSpec {
    use mousedraw_ink::{Driver, InputSource};
    let mut spec = pen(0.79);
    spec.brush.spacing = 0.0625;
    spec.brush.flow = 0.5;
    spec.brush.pressure_size = false;
    spec.brush.controls.opacity.push(Driver {
        source: InputSource::Pressure,
        ..Driver::default()
    });
    spec.brush.controls.flow.push(Driver {
        source: InputSource::Speed,
        minimum: 0.625,
        ..Driver::default()
    });
    spec
}

fn flat_soft_pen()->StrokeSpec {
    let mut spec=pen(0.79);
    let b=&mut spec.brush;
    b.size=74.;
    b.hardness=0.57;
    b.spacing=0.01;
    b.flow=0.041;
    b.pressure_size=false;
    b.pressure_opacity=true;
    b.flat_deposit=true;
    spec
}

#[test]
fn advanced_transfer_needs_ordered_history_and_compatible_paint() {
    let doc = Document::new(128, 32, Depth::Sixteen).unwrap();
    let visible = |s: &StrokeSpec| DisplayInk::new(s, &doc, sample(0)).preview;
    let mut spec = transfer_pen();
    assert!(visible(&spec));
    spec.brush.taper_end = 8.;
    assert!(!visible(&spec));
    spec = transfer_pen();
    spec.brush.hue_jitter = 0.05;
    assert!(!visible(&spec));
    spec = transfer_pen();
    spec.brush.wetness = 0.35;
    assert!(!visible(&spec));
    for tool in [Tool::Brush, Tool::Eraser] {
        let spec = StrokeSpec { tool, ..transfer_pen() };
        let mut line = DisplayInk::new(&spec, &doc, sample(0));
        assert!(line.preview && line.full_prefix && !line.predict);
        for i in 1..40 {
            let x = if i % 2 == 1 { 112.25 } else { 10.25 };
            line.point(InkPoint::new(x, 16.25, 0.5, i * 4000));
            if !line.preview { break; }
            line.trim(line.ends.len());
            assert_eq!(line.history(&line.dabs).len(), line.dabs.len());
            assert_eq!(line.discarded, 0);
        }
        assert!(!line.preview && line.sampler.is_none() && line.dabs.is_empty());
    }
}

#[test]
#[ignore = "requires the CI Vulkan adapter"]
fn offscreen_advanced_transfer_matches_the_document_before_and_after_ack() {
    use wgpu::*;
    const W: u32 = 256;
    const H: u32 = 32 * 6;
    let mut gpu = pollster::block_on(crate::gpu::Gpu::offscreen()).unwrap();
    let texture = gpu.device.create_texture(&TextureDescriptor {
        label: Some("live transfer and reference pixels"),
        size: Extent3d { width: W, height: H, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: TextureDimension::D2,
        format: TextureFormat::Rgba8Unorm,
        usage: TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        view_formats: &[],
    });
    let ctx = egui::Context::default();
    for active in [transfer_pen(),flat_soft_pen()] {
    let at = |x: f32, pressure: f32, n: u64| InkPoint::new(x, 16.25, pressure, n * 8000);
    for depth in [Depth::Eight, Depth::Sixteen] {
        let mut handles = Vec::new();
        let out = ctx.run(egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(W as f32, H as f32))),
            ..Default::default()
        }, |ctx| {
            let mut showing = Editor::new(Document::new(128, 32, depth).unwrap());
            let mut direct = Editor::new(showing.doc().clone());
            let mut paint = Paint::default();
            // Manual poll boundaries give deterministic control of the visible
            // prefix without sleeps or scheduling assumptions.
            paint.disconnect();
            let mut timing = Timing::default();
            let mut frame = |slot: usize, paint: &Paint, visible: &Editor, expected: &Editor| {
                let rect = Rect::from_min_size(pos2(0., 32. * slot as f32), vec2(128., 32.));
                let test = rect.translate(vec2(128., 0.));
                let canvas = ctx.layer_painter(egui::LayerId::background());
                for (r, src) in [(rect, expected), (test, visible)] {
                    let mut image = egui::ColorImage::new([128, 32], Color32::WHITE);
                    let mut row = [[0; 4]; 128];
                    for y in 0..32 {
                        mousedraw_canvas::sample_span(src.doc(), 0, y, true, &mut row);
                        for (x, word) in row.iter().enumerate() {
                            let [r, g, b, _] = rgba8(*word);
                            image[(x, y as usize)] = Color32::from_rgb(r, g, b);
                        }
                    }
                    let h = ctx.load_texture("transfer pixels", image, egui::TextureOptions::NEAREST);
                    canvas.image(h.id(), r, Rect::from_min_max(Pos2::ZERO, pos2(1., 1.)), Color32::WHITE);
                    handles.push(h);
                }
                let mut view = View::new([128, 32]);
                view.fitted = false;
                view.layout(test);
                paint.paint(&canvas.with_clip_rect(test), &view, visible.doc(), true, 120., None);
            };
            let first = at(14.25, 1., 0);
            assert!(paint.start(&mut showing, active.clone(), first));
            assert!(direct.begin(active.clone()));
            direct.push(first);
            frame(0, &paint, &showing, &direct);
            paint.poll(&mut showing, &mut timing);
            let next = at(48.25, 1., 1);
            paint.point(&mut showing, next);
            direct.push(next);
            frame(1, &paint, &showing, &direct);
            paint.poll(&mut showing, &mut timing);
            frame(2, &paint, &showing, &direct);
            for p in [at(112.25, 0.25, 2), at(60.25, 0.25, 3)] {
                paint.point(&mut showing, p);
                direct.push(p);
            }
            paint.poll(&mut showing, &mut timing);
            let trail = &paint.trails[0];
            assert!(trail.display.confirmed(trail.ack) > 128);
            // Revisit the strong first segment with low pressure. A suffix
            // alone would darken pixels that had already reached their cap.
            let back = at(21.25, 0.25, 4);
            paint.point(&mut showing, back);
            direct.push(back);
            frame(3, &paint, &showing, &direct);
            paint.poll(&mut showing, &mut timing);
            let up = at(9.25, 0.5, 5);
            paint.release_at(&mut showing, up, Instant::now());
            assert!(direct.end_at(up));
            frame(4, &paint, &showing, &direct);
            paint.poll(&mut showing, &mut timing);
            assert!(!paint.busy());
            frame(5, &paint, &showing, &direct);
            for y in 0..32 {
                assert_eq!(showing.doc().current_plane().row(0, y, 128),
                    direct.doc().current_plane().row(0, y, 128));
            }
        });
        gpu.draw(&ctx, out, &texture.create_view(&Default::default()), [W, H]);
        let pixels = read_pixels(&gpu, &texture);
        for (y, row) in pixels.chunks_exact((W * 4) as usize).enumerate() {
            let phase = y / 32;
            // Pause and final display have no preview. Require byte identity.
            let tolerance = if matches!(phase, 2 | 5) { 0 } else { 2 };
            for (x, (&a, &b)) in row[..512].iter().zip(&row[512..]).enumerate() {
                assert!(a.abs_diff(b) <= tolerance,
                    "{}px 79% {depth:?} phase {phase}, ({}, {}) channel {} expected {a}, saw {b}",
                    active.brush.size,x / 4, y % 32, x % 4);
            }
        }
    }
    }
}

#[test]
fn path_brush_feedback_cancel_and_lift_match_single_editor_even_after_worker_loss() {
    use mousedraw_ink::Texture;
    let path = [
        InkPoint::new(4.25,3.5,0.3,0),
        InkPoint::new(154.5,5.75,0.92,5200),
        InkPoint::new(149.5,40.,0.85,11300),
        InkPoint::new(8.,42.,0.37,18000),
        InkPoint::new(4.5,3.5,0.,21000),
    ];
    for depth in [Depth::Eight,Depth::Sixteen] {
        for ribbon in [false,true] {
            let doc = Document::new(160,48,depth).unwrap();
            let mut spec = pen(0.79);
            spec.brush.flow = 0.41;
            if ribbon {
                spec.brush.controls.ribbon = Some(Default::default());
                spec.brush.tip = Some(Texture::new(2,2,vec![3001,50555,42421,65535]).unwrap());
            } else { spec.brush.controls.closed_fill = true; }
            let mut target = Editor::new(doc.clone());
            assert!(target.begin(spec.clone()));
            for &p in &path[..4] { target.push(p); }
            assert!(target.end_at(path[4]));
            for mode in 0..3 {
                let mut e = Editor::new(doc.clone());
                let mut paint = Paint::default();
                let mut clock = Timing::default();
                if mode == 1 { paint.disconnect(); }
                for cancel in [true,false] {
                    assert!(paint.start(&mut e,spec.clone(),path[0]));
                    assert!(!paint.trails[0].display.preview);
                    for &p in &path[1..4] {
                        paint.point(&mut e,p);
                        paint.poll(&mut e,&mut clock);
                    }
                    if cancel {
                        paint.cancel(&mut e);
                        paint.finish_all(&mut e,&mut clock);
                        assert_eq!(e.doc().stored_tiles(),0);
                        assert!(!e.undo());
                    } else {
                        if mode == 2 { paint.disconnect(); }
                        paint.release_at(&mut e,path[4],Instant::now());
                        paint.finish_all(&mut e,&mut clock);
                        assert_eq!(paint.committed,1);
                        for y in 0..48 { for x in 0..160 {
                            assert_eq!(e.doc().current_plane().pixel(x,y),
                                target.doc().current_plane().pixel(x,y),"{x} {y} {depth:?} {mode} {ribbon}");
                        }}
                        assert!(e.undo());
                        assert_eq!(e.doc().stored_tiles(),0);
                        assert!(e.redo());
                        assert!(e.doc().stored_tiles()>0);
                    }
                }
            }
        }
    }
}
