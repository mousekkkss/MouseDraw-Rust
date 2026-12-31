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
fn forecast_catches_up_only_on_fresh_steady_motion_and_does_not_drift() {
    let doc = Document::new(192, 64, Depth::Sixteen).unwrap();
    let now = Instant::now();
    for (x, y, us, age, extra) in [
        (32., 20., 12_000, 4_000, 4_000),
        (32., 20., 12_000, 1_000, 1_000),
        (32., 20., 12_000, 13_000, 0),
        (36., 20., 16_000, 5_000, 4_000), // different intervals, same velocity
        (44.667, 20., 24_667, 4_000, 4_000), // 60 Hz input interval
        (28., 24., 12_000, 4_000, 0),     // corner
        (26., 20., 12_000, 4_000, 0),     // reversal
        (29., 20., 12_000, 4_000, 0),     // braking
        (32., 20., 32_000, 4_000, 0),     // gap
    ] {
        let mut line = DisplayInk::new(&pen(1.), &doc, InkPoint::new(24.,20.,0.8,4000));
        line.point(InkPoint::new(28.,20.,0.8,8000));
        line.point(InkPoint::new(x,y,0.8,us));
        let before = line.dabs.clone();
        let expires = now + PREDICTION_LIFETIME;
        line.expires = Some(expires);
        let mut expected = Vec::new();
        let sampler = line.sampler.as_ref().unwrap();
        sampler.predict_into(4166 + extra, &mut expected);
        if extra != 0 {
            let mut plain = Vec::new();
            sampler.predict_into(4166, &mut plain);
            assert_ne!(expected, plain);
        }
        for at in [now + Duration::from_micros(age), now + Duration::from_millis(15)] {
            let mut shown = Vec::new();
            let until = line.predict_until(at, 120., &mut shown);
            assert_eq!(until, (!expected.is_empty()).then_some(expires));
            assert_eq!(shown, expected);
        }
        assert_eq!(line.dabs, before);
        assert_eq!(line.predict_until(expires, 120., &mut Vec::new()), None);
        line.point(InkPoint::new(38.,20.,0.8,us+4000));
        assert_eq!(line.first_preview.get(), None);
    }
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

fn turning_eraser()->StrokeSpec {
    StrokeSpec {
        tool:Tool::Eraser,
        brush:Brush{
            size:20., ratio:0.2, spacing:1., hardness:1., opacity:0.79,
            pressure_size:false, follow_direction:true,..Default::default()
        },
        ..pen(0.79)
    }
}

#[test]
fn eraser_orientation_changes_once_and_never_overlays_the_uncorrected_worker_tap() {
    use mousedraw_ink::Sampling;
    let doc=Document::new(128,32,Depth::Sixteen).unwrap();
    let down=InkPoint::new(21.5,8.5,0.7,1000);
    let pressure=InkPoint::new(21.5,8.5,0.8,1500);
    let turn=InkPoint::new(21.5,28.5,1.,2000);
    for lift in [false,true] {
        let mut line=DisplayInk::new(&turning_eraser(),&doc,down);
        assert!(line.ready(0) && line.opening.is_some());
        assert_eq!(line.dabs[0].angle,0.);
        line.point(pressure);
        assert_eq!(line.dabs.len(),1);
        assert!(line.ready(1));
        if lift {line.seal(Some(turn));}else{line.point(turn);}
        assert_eq!(line.turn_ack,3);
        assert!(line.opening.is_none() && line.ready(0));
        assert!(line.dabs.len()==2 && line.dabs.iter().all(|d|d.angle.sin()>0.999));
        line.trim(1);
        assert!(!line.ready(1) && !line.ready(2));
        line.trim(3);
        assert!(line.ready(3));
        assert_eq!(line.turn_ack,0);
    }
    for (kind,angle) in [(Sampling::Classic,None),(Sampling::Native,Some(0.3))] {
        let mut preset=turning_eraser();
        preset.brush.sampling=kind;
        preset.brush.fixed_angle=angle;
        let mut line=DisplayInk::new(&preset,&doc,down);
        assert!(line.preview && line.opening.is_none());
        let initial=line.dabs[0];
        line.point(turn);
        assert_eq!(line.dabs[0],initial);
        assert!(line.ready(1));
    }
    let mut timed=turning_eraser();
    timed.brush.airbrush_hz=20.;
    let mut line=DisplayInk::new(&timed,&doc,down);
    line.point(InkPoint{time_us:101000,..pressure});
    assert!(line.preview && line.dabs.len()==3);
    line.point(InkPoint{time_us:105000,..turn});
    assert!(!line.preview && line.dabs.is_empty());
}

#[test]
fn disconnected_eraser_never_reorients_an_isolated_down_group() {
    let mut editor=Editor::new(Document::new(128,32,Depth::Eight).unwrap());
    let mut paint=Paint::default();
    paint.disconnect();
    let down=InkPoint::new(21.5,8.5,1.,1000);
    assert!(paint.start(&mut editor,turning_eraser(),down));
    paint.resume_segment(&mut editor,InkPoint::new(88.5,8.5,1.,2400));
    paint.point(&mut editor,InkPoint::new(88.5,28.5,1.,3700));
    let line=&paint.trails[0].display;
    assert!(line.preview && line.ready(1) && line.opening.is_none());
    assert_eq!(line.dabs.len(),2);
    assert_eq!(line.dabs[0].angle,0.);
    assert!(line.dabs[1].break_before && line.dabs[1].angle.sin()>0.999);
    paint.cancel(&mut editor);
    assert!(!paint.busy());
}

fn particle_eraser(opacity:f32) -> StrokeSpec {
    StrokeSpec {
        brush: Brush {
            size:4.5, hardness:0.6, opacity, flow:0.51,
            scatter:0.16, spacing:0.005, count:12, stabilization:0.,
            pressure_size:true,
            ..Brush::studio_default(Tool::Eraser)
        },
        tool: Tool::Eraser,
        ..pen(opacity)
    }
}

#[test]
fn long_strokes_retire_preview_boundaries_without_losing_absolute_acknowledgements() {
    let doc = Document::new(8192, 32, Depth::Sixteen).unwrap();
    let mut line = DisplayInk::new(&pen(1.), &doc, sample(0));
    let mut expected = vec![line.dabs.len()];
    for i in 1..8192 {
        let p = InkPoint::new((i / 2) as f32 + 0.5, 16., 0.75, i * 4167);
        line.point(p);
        expected.push(line.discarded + line.dabs.len());
        let ack = (i as usize).saturating_sub(27);
        if ack != 0 && i % 11 == 0 {
            line.trim(ack);
            assert_eq!(line.confirmed(ack) + line.discarded, expected[ack-1]);
            assert_eq!(line.confirmed(ack+1) + line.discarded, expected[ack]);
            assert!(line.ends.len() <= 512 + 28);
        }
    }
    assert!(line.first_sample > 7000 && line.discarded > 0);
    line.trim(expected.len());
    assert_eq!(line.confirmed(expected.len()), line.dabs.len());
}

#[test]
fn long_jump_keeps_only_complete_unconfirmed_groups_and_never_a_partial_opacity_history() {
    let doc=Document::new(8192,32,Depth::Sixteen).unwrap();
    let mut regular=DisplayInk::new(&pen(1.),&doc,sample(0));
    assert!(regular.preview && regular.predict);
    assert_eq!(regular.budget,0);
    let far=InkPoint::new(4012.5,16.5,0.78,12000);
    regular.point(far);
    assert!(regular.preview && !regular.frozen);
    for up_only in [false,true] {
        for opacity in [1.,0.79] {
            let mut line=DisplayInk::new(&particle_eraser(opacity),&doc,sample(0));
            assert!(line.preview && !line.predict);
            assert_eq!(line.full_prefix,opacity<1.);
            assert_eq!(line.budget,if opacity==1. {STAMP_LIMIT}else{PREFIX_LIMIT});
            line.point(sample(1));
            let prefix=line.dabs.clone();
            let ends=line.ends.clone();
            if up_only {line.seal(Some(far));} else {line.point(far);}
            assert!(line.sampler.is_none());
            if opacity<1. {
                assert!(!line.preview && line.dabs.is_empty() && line.ends.is_empty());
            } else {
                assert!(line.frozen && line.preview);
                line.point(sample(4));
                assert_eq!(line.dabs,prefix);
                assert_eq!(line.ends,ends);
                assert_eq!(line.confirmed(usize::MAX),prefix.len());
                assert!(line.confirmed(1)>0 && line.confirmed(1)<prefix.len());
                line.trim(1);
                assert!(line.frozen);
                line.trim(usize::MAX);
                assert!(!line.preview && line.dabs.is_empty());
            }
        }
    }
}

#[test]
fn suspended_particle_feedback_preserves_every_movement_and_the_lift_in_one_undo() {
    let equal=|a:&Document,b:&Document| {
        for y in 0..32 {
            for x in [0,128] {
                assert_eq!(a.current_plane().row(x,y,256),b.current_plane().row(x,y,256),
                    "tile row {x},{y}");
            }
        }
    };
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut doc=Document::new(256,32,depth).unwrap();
        for y in 0..32 {
            for x in [0,128] {
                doc.active_mut().pixels.row_mut(x,y,256).fill([771,4626,27756,65535]);
            }
        }
        for up_only in [false,true] {
            let pen=particle_eraser(1.);
            let down=InkPoint::new(8.5,16.5,0.72,1000);
            let far=InkPoint::new(232.5,13.5,0.49,4000);
            let back=InkPoint::new(158.5,21.5,0.68,7000);
            let up=if up_only {far}else{InkPoint::new(190.5,24.5,0.2,10000)};
            let mut direct=Editor::new(doc.clone());
            assert!(direct.begin(pen.clone()));
            direct.push(down);
            if !up_only {direct.push(far);direct.push(back);}
            assert!(direct.end_at(up));
            for inline in [false,true] {
                let mut shown=Editor::new(doc.clone());
                let mut paint=Paint::default();
                if inline {paint.disconnect();}
                assert!(paint.start(&mut shown,pen.clone(),down));
                if !up_only {paint.point(&mut shown,far);paint.point(&mut shown,back);}
                paint.release_at(&mut shown,up,Instant::now());
                let t=paint.trails.back().unwrap();
                assert!(t.display.frozen && t.display.sampler.is_none());
                assert_eq!(t.points.len(),if up_only{1}else{3});
                assert_eq!(t.up,Some(up));
                paint.finish_all(&mut shown,&mut Timing::default());
                assert_eq!(paint.committed,1);
                equal(shown.doc(),direct.doc());
                assert!(shown.undo());
                equal(shown.doc(),&doc);
                assert!(!shown.undo());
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
