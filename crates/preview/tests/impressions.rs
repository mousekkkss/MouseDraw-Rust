//! Real Vulkan/DX12 test. Inputs are analytic marks and synthetic planes.
use egui::{Context, Painter, Pos2, Rect, pos2};
use egui_wgpu::{Renderer, ScreenDescriptor};
use mousedraw_canvas::{Brush, Depth, Document, Editor, InkPoint, StrokeSpec, Tool};
use mousedraw_ink::{DualMode, DualTip, Texture, TipSequence, TipShape};
use mousedraw_preview::{install, paint_dabs, trim};

const N: u32 = 64;
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
const VIEW: [Pos2; 4] = [pos2(0., 0.), pos2(64., 0.), pos2(64., 64.), pos2(0., 64.)];

struct TestGpu {
    ctx: Context,
    device: wgpu::Device,
    queue: wgpu::Queue,
    renderer: Renderer,
    texture: wgpu::Texture,
}

impl TestGpu {
    async fn new() -> Self {
        let dx12 = std::env::var_os("MD_VALIDATE_DX12").is_some();
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: if dx12 { wgpu::Backends::DX12 }
                else { wgpu::Backends::VULKAN | wgpu::Backends::DX12 },
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .expect("test requires a Vulkan or DX12 adapter");
        if dx12 {
            let info = adapter.get_info();
            assert_eq!(info.backend, wgpu::Backend::Dx12);
            eprintln!("Preview checks on DX12, device class {:?}", info.device_type);
        }
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("Preview verification"),
                    required_features: wgpu::Features::empty(),
                    required_limits: wgpu::Limits::downlevel_defaults()
                        .using_resolution(adapter.limits()),
                    memory_hints: wgpu::MemoryHints::MemoryUsage,
                },
                None,
            )
            .await
            .unwrap();
        let mut renderer = Renderer::new(&device, FORMAT, None, 1, false);
        install(&mut renderer, &device, FORMAT);
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Test output"),
            size: wgpu::Extent3d {
                width: N,
                height: N,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Self {
            ctx: Context::default(),
            device,
            queue,
            renderer,
            texture,
        }
    }

    fn draw(&mut self, paint: impl Fn(&Painter)) -> Vec<[u8; 4]> {
        let start = std::time::Instant::now();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(VIEW[0], VIEW[2])),
            ..Default::default()
        };
        let frame = self.ctx.run(raw, |ctx| {
            paint(&ctx.layer_painter(egui::LayerId::background()))
        });
        let screen = ScreenDescriptor {
            size_in_pixels: [N, N],
            pixels_per_point: frame.pixels_per_point,
        };
        let jobs = self.ctx.tessellate(frame.shapes, frame.pixels_per_point);
        for (id, change) in frame.textures_delta.set {
            self.renderer
                .update_texture(&self.device, &self.queue, id, &change);
        }
        let view = self.texture.create_view(&Default::default());
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(4 * N * N),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let early =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &screen);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Read preview over transparent black"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.renderer
                .render(&mut pass.forget_lifetime(), &jobs, &screen);
        }
        encoder.copy_texture_to_buffer(
            self.texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * N),
                    rows_per_image: Some(N),
                },
            },
            self.texture.size(),
        );
        self.queue
            .submit(early.into_iter().chain([encoder.finish()]));
        let (tx, rx) = std::sync::mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| tx.send(result).unwrap());
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let bytes = buffer.slice(..).get_mapped_range();
        let elapsed = start.elapsed();
        if let Some(path) = std::env::var_os("MD_TEST_FRAMES") {
            use std::io::Write;
            let mut dump = std::fs::OpenOptions::new().create(true).append(true).open(path).unwrap();
            dump.write_all(&bytes).unwrap();
            eprintln!("readback_us {}", elapsed.as_micros());
        }
        bytemuck::cast_slice(&bytes[..]).to_vec()
    }
}

fn blank() -> Document {
    let mut doc = Document::new(N, N, Depth::Sixteen).unwrap();
    doc.paper = None;
    doc
}

fn spec(brush: Brush) -> StrokeSpec {
    StrokeSpec {
        brush: brush.normalized(),
        tool: Tool::Brush,
        color: [65535, 257 * 36, 257 * 117, 65535],
        seed: 0x921a_33f0_8765_4421,
    }
}

// Compare associated display values against the live, unquantized tile.
// The authority uses integer 16-bit compositing; the overlay uses float16.
fn compare(gpu: &mut TestGpu, brush: Brush) {
    compare_spec(gpu,spec(brush),Depth::Sixteen,[false;2]);
}

fn compare_spec(gpu: &mut TestGpu, spec: StrokeSpec, depth: Depth, mirror: [bool;2]) {
    let mut doc = blank();
    doc.depth = depth;
    let mut editor = Editor::new(doc);
    assert!(editor.begin(spec.clone()));
    let p = InkPoint::new(31.5, 34.5, 0.77, 1000);
    let dabs = editor.push(p);
    assert_eq!(dabs.len(), 1);
    assert_eq!(dabs[0].mirror,mirror);
    if mirror != [false;2] || spec.brush.controls.pigment_jitter != [0.; 2] {
        assert!(editor.doc().stored_tiles() > 0);
        editor.cancel();
        assert_eq!(editor.doc().stored_tiles(),0);
        assert!(editor.begin(spec.clone()));
        assert_eq!(editor.push(p),dabs);
    }
    let bytes = gpu.draw(|p| paint_dabs(p, &spec, editor.doc(), VIEW, &[], &dabs, &[]));
    let mut painted = 0;
    for y in 0..N {
        for x in 0..N {
            let [r, g, b, a] = editor.doc().active_layer().pixels.pixel(x, y);
            let expected = [r, g, b, 65535]
                .map(|v| (f64::from(v) * f64::from(a) / (65535. * 257.)).round() as u8);
            let actual = bytes[(y * N + x) as usize];
            if a != 0 {
                painted += 1;
            }
            for i in 0..4 {
                assert!(
                    expected[i].abs_diff(actual[i]) <= 3,
                    "{:?} at ({x},{y}) expected {expected:?}, observed {actual:?}",
                    spec.brush.shape
                );
            }
        }
    }
    assert!(painted > 8);
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn sampled_brush_heads_follow_canonical_ink_and_do_not_reapply_visible_flow() {
    let mut gpu = pollster::block_on(TestGpu::new());
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut authored = Brush { size: 28., opacity: 0.79, hardness: 0.68, flow: 0.58,
            pressure_size: false, size_jitter: 0.19, scatter: 0.2, ratio: 0.67,
            angle_jitter: 0.42, hue_jitter: 0.38, ..Brush::studio_default(Tool::Brush) };
        authored.controls.match_sampler_random = true;
        let brush = authored.for_precision(depth == Depth::Sixteen);
        assert_eq!(brush.classic_random, depth == Depth::Eight);
        compare_spec(&mut gpu, spec(brush), depth, [false; 2]);
    }
    let base = Brush {
        size: 35.,
        ratio: 0.62,
        angle: 0.48,
        hardness: 0.72,
        pressure_opacity: true,
        opacity: 0.72,
        flow: 0.79,
        head_depth: 0.24,
        ..Default::default()
    };
    for shape in [
        TipShape::Round,
        TipShape::Rectangle,
        TipShape::Diamond,
        TipShape::Pixel,
    ] {
        compare(
            &mut gpu,
            Brush {
                shape,
                ..base.clone()
            },
        );
    }
    let alpha = Texture::new(3, 2, vec![30000, 65535, 6000, 5000, 21000, 65535]).unwrap();
    let color = Texture::colored(
        2,
        2,
        vec![
            [65535, 0, 0, 65535],
            [0, 65535, 0, 0],
            [0, 0, 65535, 23679],
            [20000; 4],
        ],
    )
    .unwrap();
    // Seed 0x5ac2991f starts the shape stream at 2. Both axis
    // rolls after the size draw are below half on the first impression.
    for depth in [Depth::Eight, Depth::Sixteen] {
        for per_tip in [false, true] {
            let mut b = Brush {
                color_per_tip: per_tip, saturation_jitter: 0.17, value_jitter: 0.09,
                tip: Some(alpha.clone()), ..base.clone()
            };
            b.controls.pigment_jitter = [0.12,0.23];
            let mut s = spec(b);
            s.color = [32768,16384,16384,65535];
            s.seed = u64::from(0x5443_8b03_u32.wrapping_neg() ^ 1);
            compare_spec(&mut gpu,s,depth,[false;2]);
        }
        for axes in [[true,false],[false,true],[true,true]] {
            for tip in [alpha.clone(),color.clone()] {
                let mut b = Brush {
                    tip: Some(tip), size: 27., angle: 0.58, pressure_size: false,
                    contact: mousedraw_ink::Contact::Legacy,
                    dual: Some(DualTip { tip: Some(alpha.clone()), strength: 0.3,
                        angle: 0.29, ..Default::default() }),
                    ..base.clone()
                };
                b.controls.mirror_jitter = axes;
                let mut s = spec(b);
                s.seed = 0x5ac2_991f;
                compare_spec(&mut gpu,s,depth,axes);
            }
        }
    }
    // A source response is applied before reduction. Generated Pixel
    // contact stays axis-aligned, a real sample keeps its authored angle.
    // Both must agree with the worker before and after enabling the curve.
    for mapped in [false, true] {
        for tip in [None, Some(alpha.clone()), Some(color.clone())] {
            let mut b = Brush {
                shape: TipShape::Pixel, tip, angle: 1.2, size: 29.22, ratio: 0.75,
                pressure_size: false, ..base.clone()
            };
            if mapped {
                b.controls.head_profile = mousedraw_ink::Curve(vec![[0., 0.25], [1., 0.75]]);
            }
            compare(&mut gpu, b);
        }
    }
    compare(
        &mut gpu,
        Brush {
            tip: Some(alpha.clone()),
            texture: Some(alpha.clone()),
            texture_scale: 1.32,
            texture_angle: 1.07,
            texture_strength: 0.8,
            grain: 0.45,
            ..base.clone()
        },
    );
    compare(
        &mut gpu,
        Brush {
            tip: Some(color.clone()),
            dual: Some(DualTip {
                shape: TipShape::Diamond,
                tip: Some(alpha.clone()),
                angle: 0.1,
                mode: DualMode::Hard,
                offset_x: 0.1,
                strength: 0.68,
                ..Default::default()
            }),
            ..base.clone()
        },
    );

    // The second callback sees one already visible impression. Replaying
    // that cap and the continuation must match drawing both at once.
    let doc = blank();
    let spec = spec(Brush {
        pressure_size: false,
        hardness: 1.,
        flow: 0.65,
        opacity: 0.48,
        shape: TipShape::Rectangle,
        ratio: 0.6,
        angle: 0.7,
        sequence: Some(TipSequence {
            tips: vec![alpha, color],
            ..Default::default()
        }),
        ..base
    });
    let mut editor = Editor::new(doc.clone());
    assert!(editor.begin(spec.clone()));
    let first = editor.push(InkPoint::new(28.5, 31.5, 1., 1000))[0];
    let next = mousedraw_ink::Dab { x: 39.5, ..first };
    let one = gpu.draw(|p| paint_dabs(p, &spec, &doc, VIEW, &[], &[first, next], &[]));
    let two = gpu.draw(|p| {
        paint_dabs(p, &spec, &doc, VIEW, &[], &[first], &[]);
        paint_dabs(p, &spec, &doc, VIEW, &[first], &[next], &[]);
    });
    assert!(one.iter().any(|p| p[3] > 50));
    assert!(
        one.iter()
            .zip(&two)
            .all(|(a, b)| (0..4).all(|c| a[c].abs_diff(b[c]) <= 2))
    );

    // Reflect the paper and vary sequence, crop, flow and prediction.
    trim(&mut gpu.renderer);
    let next = mousedraw_ink::Dab {
        tip_index: 1,
        x: 1.5,
        y: 32.,
        ..first
    };
    let corners = [pos2(54., 4.), pos2(22., 4.), pos2(22., 36.), pos2(54., 36.)];
    let reflected = gpu.draw(|p| paint_dabs(p, &spec, &doc, corners, &[], &[next], &[]));
    let prediction = gpu.draw(|p| paint_dabs(p, &spec, &doc, corners, &[], &[], &[next]));
    let alpha_sum = |pixels: &[[u8; 4]]| pixels.iter().map(|p| u32::from(p[3])).sum::<u32>();
    assert!(alpha_sum(&prediction) > 0 && alpha_sum(&prediction) < alpha_sum(&reflected));
    for (i, p) in reflected.iter().enumerate() {
        if p[3] != 0 {
            let x = i % 64;
            let y = i / 64;
            assert!((22..54).contains(&x) && (4..36).contains(&y));
        }
    }
}

fn pigment(pixel: [u8; 4]) -> [u16; 4] {
    pixel.map(|v| u16::from(v) * 257)
}

fn stack(top: [u8; 4], bottom: [u8; 4]) -> Document {
    let mut doc = blank();
    doc.layers.push(mousedraw_canvas::Layer::empty(2, "test"));
    doc.active = 2;
    for y in 0..N {
        doc.layers[0].pixels.row_mut(0, y, N).fill(pigment(bottom));
        doc.layers[1].pixels.row_mut(0, y, N).fill(pigment(top));
    }
    doc
}

fn first_mark(spec: &StrokeSpec, p: Pos2) -> mousedraw_ink::Dab {
    let mut dabs = Vec::new();
    mousedraw_ink::PreviewSampler::new(
        spec.brush.clone(),
        spec.tool,
        spec.color,
        spec.seed,
        [N, N],
    )
    .push_into(InkPoint::new(p.x, p.y, 1., 1000), &mut dabs);
    dabs[0]
}

#[test]
#[ignore = "requires the CI Vulkan adapter"]
fn twenty_nine_ink_modes_match_the_authoritative_deposit() {
    use egui::Color32;
    use mousedraw_ink::PaintMode;
    let mut gpu = pollster::block_on(TestGpu::new());
    let upper = [102, 150, 204, 255];
    let lower = [38, 81, 162, 255];
    let doc = stack(upper, lower);
    let all = Rect::from_min_max(Pos2::ZERO, pos2(64., 64.));
    for mode in PaintMode::all() {
        let stroke = spec(Brush {
            size: 20.,
            paint_mode: mode,
            opacity: 0.58,
            ..Brush::studio_default(Tool::Brush)
        });
        let mark = first_mark(&stroke, pos2(31.5, 25.5));
        let actual = gpu.draw(|p| {
            p.rect_filled(all, 0., Color32::from_rgb(upper[0], upper[1], upper[2]));
            mousedraw_preview::paint_liquid(p, &stroke, &doc, VIEW, &[], &[mark], &[]);
        });
        let mut truth = Editor::new(doc.clone());
        assert!(truth.begin(stroke));
        truth.push(InkPoint::new(31.5, 25.5, 1., 1000));
        truth.end();
        let expected =
            mousedraw_canvas::rgba8(mousedraw_canvas::sample(truth.doc(), 31, 25, false));
        let pixel = actual[25 * 64 + 31];
        for c in 0..4 {
            assert!(
                pixel[c].abs_diff(expected[c]) <= 2,
                "{mode:?} {pixel:?} {expected:?}"
            );
        }
        assert_eq!(actual[2], upper);
    }
    for depth in [Depth::Eight,Depth::Sixteen] {
        compare_pigment_strength(&mut gpu,depth);
    }
}

fn compare_pigment_strength(gpu:&mut TestGpu,depth:Depth) {
    use mousedraw_ink::{blend::Blend,Pigment};
    let mut doc = stack([102,150,204,143],[38,81,162,255]);
    doc.depth = depth;
    doc.layers[1].alpha_lock = depth == Depth::Eight;
    let base=mousedraw_canvas::rgba8(mousedraw_canvas::sample(&doc,31,25,false));
    let all=Rect::from_min_max(VIEW[0],VIEW[2]);
    for &mode in &Blend::ALL[2..] {
        let mut b=Brush { size:20.,opacity:0.58,..Brush::studio_default(Tool::Brush) };
        b.controls.pigment = Some(Pigment {mode,strength:0.375,suggestion:None});
        let s=spec(b.for_precision(depth==Depth::Sixteen));
        let mark=first_mark(&s,pos2(31.5,25.5));
        let actual = gpu.draw(|p| {
            p.rect_filled(all,0.,egui::Color32::from_rgb(base[0],base[1],base[2]));
            mousedraw_preview::paint_dabs(p,&s,&doc,VIEW,&[],&[mark],&[]);
        });
        let mut truth=Editor::new(doc.clone());
        assert!(truth.begin(s));
        truth.push(InkPoint::new(31.5,25.5,1.,1000));
        truth.end();
        let expected=mousedraw_canvas::rgba8(mousedraw_canvas::sample(truth.doc(),31,25,false));
        let pixel=actual[25*64+31];
        for c in 0..4 {
            assert!(pixel[c].abs_diff(expected[c])<=2,"{depth:?} / {mode:?}: {pixel:?} {expected:?}");
        }
        assert_eq!(actual[2],base);
    }
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn translucent_material_and_low_flow_obey_the_peak_after_partial_confirmation() {
    use mousedraw_ink::{Contact,Paper};
    let mut gpu=pollster::block_on(TestGpu::new());
    let b=Brush {
        size:48.,spacing:0.125,hardness:0.34,opacity:0.79,
        pressure_size:false,pressure_opacity:true,flow:0.35,
        flat_deposit:true,contact:Contact::Fine,
        texture:Texture::new(2,2,vec![65535,18752,1021,35431]),
        texture_strength:1.,texture_scale:0.1,texture_angle:0.37,
        paper:Some(Paper{depth:0.62,stretch:1.3}),..Brush::default()
    };
    compare(&mut gpu,b.clone());
    let mut spec=spec(b);
    spec.color=[65535;4];
    let doc=blank();
    let mut editor=Editor::new(doc.clone());
    assert!(editor.begin(spec.clone()));
    let mut marks=Vec::new();
    for (i,(x,p)) in [(25.5,0.5),(31.5,1.),(37.5,0.33),(31.5,0.8),(25.5,0.1)].into_iter().enumerate() {
        marks.extend(editor.push(InkPoint::new(x,28.5,p,1+i as u64*882)));
    }
    assert_eq!(marks.len(),5);
    for split in [0,1,3,4] {
        let (confirmed,pending)=marks.split_at(split);
        let frame=gpu.draw(|p|{
            paint_dabs(p,&spec,&doc,VIEW,&[],confirmed,&[]);
            paint_dabs(p,&spec,&doc,VIEW,confirmed,pending,&[]);
        });
        for y in 0..N { for x in 0..N {
            let alpha=editor.doc().active_layer().pixels.pixel(x,y)[3];
            let expected=((u32::from(alpha)+128)/257) as u8;
            let pixel=frame[(y*N+x) as usize];
            assert!(pixel.iter().all(|v|v.abs_diff(expected)<=2),
                "material at ({x},{y}) split {split} expected {expected}, observed {pixel:?}");
        }}
    }
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn dynamic_opacity_accumulates_only_the_peak_across_an_acknowledgement() {
    use mousedraw_ink::{Driver, InputSource};
    let mut gpu = pollster::block_on(TestGpu::new());
    let mut brush = Brush {
        size: 20.,
        pressure_size: false,
        hardness: 1.,
        spacing: 0.125,
        flow: 0.5,
        ..Brush::default()
    };
    brush.controls.opacity.push(Driver {
        source: InputSource::Pressure,
        ..Driver::default()
    });
    let path = [
        InkPoint::new(30.5, 20.5, 0.25, 0),
        InkPoint::new(33., 20.5, 0.75, 4000),
        InkPoint::new(35.5, 20.5, 0.125, 8000),
    ];
    let mut stroke = spec(brush);
    stroke.color = [65535; 4];
    let doc = blank();
    let mut editor = Editor::new(doc.clone());
    assert!(editor.begin(stroke.clone()));
    let mut marks = vec![];
    for p in path { marks.extend(editor.push(p)); }
    assert_eq!(marks.len(), 3);
    assert_eq!(editor.doc().active_layer().pixels.pixel(32, 20)[3], 43008);
    for split in [0, 1, 2] {
        let (confirmed, pending) = marks.split_at(split);
        let frame = gpu.draw(|p| {
            paint_dabs(p, &stroke, &doc, VIEW, &[], confirmed, &[]);
            paint_dabs(p, &stroke, &doc, VIEW, confirmed, pending, &[]);
        });
        for y in 0..N {
            for x in 0..N {
                let alpha = editor.doc().active_layer().pixels.pixel(x, y)[3];
                let expected = ((u32::from(alpha) + 128) / 257) as u8;
                let pixel = frame[(y * N + x) as usize];
                assert!(pixel.iter().all(|v| v.abs_diff(expected) <= 2),
                    "at {x},{y} split {split} preview {pixel:?}, expected {expected}");
            }
        }
    }
    stroke.tool = Tool::Eraser;
    let doc = stack([255; 4], [0, 0, 0, 255]);
    let mut eraser = Editor::new(doc.clone());
    assert!(eraser.begin(stroke.clone()));
    let mut marks = vec![];
    for p in path { marks.extend(eraser.push(p)); }
    let frame = gpu.draw(|p| {
        p.rect_filled(Rect::from_min_max(VIEW[0], VIEW[2]), 0., egui::Color32::WHITE);
        mousedraw_preview::paint_liquid(p, &stroke, &doc, VIEW, &[], &marks, &[]);
    });
    let expected = mousedraw_canvas::rgba8(mousedraw_canvas::sample(eraser.doc(), 32, 20, false));
    let actual = frame[20 * 64 + 32];
    for k in 0..4 { assert!(actual[k].abs_diff(expected[k]) <= 2, "{actual:?}, {expected:?}"); }
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn directional_eraser_corrects_the_first_footprint_and_hands_off_79_percent_once() {
    use egui::{Color32,ColorImage,TextureOptions};
    use mousedraw_ink::{Contact,Dab,PreviewSampler};
    use mousedraw_preview::paint_liquid_with_baseline;
    let mut gpu=pollster::block_on(TestGpu::new());
    let viewport=Rect::from_min_max(VIEW[0],VIEW[2]);
    let down=InkPoint::new(20.5,15.5,0.91,1000);
    let turn=InkPoint::new(20.5,35.5,0.72,1250);
    let back=InkPoint::new(20.5,15.5,0.19,1500);
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut base=stack([255,0,0,255],[0,255,0,255]);
        base.depth=depth;
        let mut stroke=spec(Brush {
            size:20.,ratio:0.2,spacing:1.,pressure_size:false,hardness:1.,
            opacity:0.79,follow_direction:true,contact:Contact::Legacy,..Default::default()
        }.at_contact(Tool::Eraser,depth==Depth::Sixteen));
        stroke.tool=Tool::Eraser;
        let display=|gpu:&mut TestGpu,doc:&Document,expected:&Document,
            done:&[Dab],pending:&[Dab],phase:&str| {
            let rgb=|source:&Document,x,y|mousedraw_canvas::rgba8(
                mousedraw_canvas::sample(source,x,y,false));
            let mut image=ColorImage::new([N as usize;2],Color32::BLACK);
            for y in 0..N {
                for x in 0..N {
                    let [r,g,b,_]=rgb(doc,x,y);
                    image[(x as usize,y as usize)]=Color32::from_rgb(r,g,b);
                }
            }
            let texture=gpu.ctx.load_texture("directional eraser",image,TextureOptions::NEAREST);
            let frame=gpu.draw(|p| {
                p.image(texture.id(),viewport,Rect::from_min_max(Pos2::ZERO,pos2(1.,1.)),Color32::WHITE);
                paint_liquid_with_baseline(p,&stroke,doc,VIEW,done,pending,&[],
                    &base.active_layer().pixels);
            });
            let limit=if pending.is_empty(){0}else{2};
            for y in 0..N {
                for x in 0..N {
                    let pixels=frame[(y*N+x) as usize];
                    let wanted=rgb(expected,x,y);
                    for k in 0..4 {
                        assert!(pixels[k].abs_diff(wanted[k])<=limit,
                            "79% {depth:?} {phase} at {x},{y}: {pixels:?} vs {wanted:?}");
                    }
                }
            }
        };
        for lift_only in [false,true] {
            let mut truth=Editor::new(base.clone());
            assert!(truth.begin(stroke.clone()));
            let mut sampler=PreviewSampler::new(stroke.brush.clone(),stroke.tool,stroke.color,stroke.seed,[N,N]);
            let mut marks=Vec::new();
            truth.push(down);
            sampler.push_into(down,&mut marks);
            display(&mut gpu,&base,truth.doc(),&[],&marks,"down");
            assert_eq!(sampler.orient_opening(down,turn,lift_only,&mut marks),Some(true));
            if lift_only {
                assert!(truth.end_at(turn));
                assert!(sampler.try_finish_into(Some(turn),&mut marks,1536));
                display(&mut gpu,&base,truth.doc(),&[],&marks,"turn on release");
            } else {
                truth.push(turn);
                assert!(sampler.try_push_into(turn,&mut marks,1536));
                display(&mut gpu,&base,truth.doc(),&[],&marks,"turn");
                let ack=truth.doc().clone();
                let split=marks.len();
                assert_eq!(split,2);
                assert!(truth.end_at(back));
                assert!(sampler.try_finish_into(Some(back),&mut marks,1536));
                assert_eq!(marks.len(),3);
                display(&mut gpu,&ack,truth.doc(),&marks[..split],&marks[split..],"return");
            }
            let plane=truth.doc().current_plane();
            assert_eq!(plane.pixel(28,15),pigment([255,0,0,255]));
            assert_eq!(mousedraw_canvas::rgba8(plane.pixel(20,8))[3],54);
            display(&mut gpu,truth.doc(),truth.doc(),&marks,&[],"committed");
        }
    }
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn soft_smudge_groups_match_the_word_renderer_across_the_entire_drag() {
    use egui::Color32;
    use mousedraw_ink::PreviewSampler;
    let mut gpu = pollster::block_on(TestGpu::new());
    let mut doc = stack([0, 255, 0, 255], [0, 255, 0, 255]);
    for y in 0..N {
        doc.active_mut().pixels.row_mut(0, y, N)[..32].fill(pigment([255, 0, 0, 255]));
    }
    let base = spec(Brush {
        size: 32.,
        hardness: 0.5,
        spacing: 1. / 32.,
        pressure_size: false,
        ..Brush::studio_default(Tool::Smudge)
    });
    for (depth,neutral) in [(Depth::Sixteen,false),(Depth::Eight,true),(Depth::Sixteen,true)] {
    doc.depth=depth;
    for flow in [1., 0.375, 0.] {
    let mut source=base.clone();
    source.tool=Tool::Smudge;
    source.brush.set_smudge_flow(flow);
    if neutral {
        source.brush.wetness=0.8;
        source.brush.hue_jitter=0.6;
        source.brush.controls.match_sampler_random=true;
        source.brush.controls.neutral_smudge=true;
    }
    let mut spec=source.clone();
    if neutral {
        spec.brush=spec.brush.at_contact(spec.tool,depth==Depth::Sixteen);
        assert!(!spec.brush.uses_liquid());
        assert_eq!(spec.brush.classic_random,depth==Depth::Eight);
    }
    let mut line = PreviewSampler::new(spec.brush.clone(), spec.tool, spec.color, spec.seed, [N, N]);
    let mut truth = Editor::new(doc.clone());
    assert!(truth.begin(source));
    let mut contacts = Vec::new();
    for p in [
        InkPoint::new(31.5, 32.5, 1., 1000),
        InkPoint::new(34.5, 32.5, 1., 9000),
    ] {
        truth.push(p);
        line.push_into(p, &mut contacts);
    }
    let up = InkPoint::new(35.75, 31.25, 1., 13000);
    truth.end_at(up);
    line.finish_at_into(up, &mut contacts);
    assert_eq!(contacts.iter().filter(|d| d.pickup.is_some()).count(), if flow == 0. {0} else {2});
    let bytes = gpu.draw(|p| {
        p.rect_filled(Rect::from_min_max(VIEW[0], VIEW[2]), 0., Color32::GREEN);
        p.rect_filled(Rect::from_min_max(Pos2::ZERO, pos2(32., 64.)), 0., Color32::RED);
        mousedraw_preview::paint_liquid(p, &spec, &doc, VIEW, &contacts[..1], &contacts[1..], &[]);
    });
    for y in 9..55 {
        for x in 10..56 {
            let drawn = bytes[(y * N + x) as usize];
            let expected = mousedraw_canvas::rgba8(truth.doc().active_layer().pixels.pixel(x, y));
            for k in 0..4 {
                assert!(drawn[k].abs_diff(expected[k]) <= 2,
                    "{depth:?} neutral={neutral} flow={flow} at {x},{y} preview {drawn:?} vs words {expected:?}");
            }
        }
    }
    }
    }
}

// Geometry and dynamic tint from PreviewSampler precede the display pickup.
// Compare the sampled overlay with real commits on each side of the split.
fn compare_contact_wash(gpu: &mut TestGpu,depth:Depth) {
    use mousedraw_ink::{Contact,PreviewSampler};
    let mut doc = stack([255,0,0,255],[0,255,0,255]);
    doc.depth = depth;
    let mut b = Brush {
        size:16., hardness:1., pressure_size:false, spacing:1.,
        wetness:0.5, pickup_blur:1., sample_lower:true,
        hue_shift:0.41,hue_jitter:0.63, contact:Contact::Legacy,
        ..Default::default()
    };
    b.controls.contact_wash = true;
    let s = spec(b.for_precision(depth == Depth::Sixteen));
    let mut geometry = PreviewSampler::new(s.brush.clone(),Tool::Brush,s.color,s.seed,doc.dimensions());
    let mut real = Editor::new(doc.clone());
    assert!(real.begin(s.clone()));
    let mut raw = vec![];
    let start = InkPoint::new(18.5,28.5,1.,1000);
    let next = InkPoint::new(34.5,28.5,1.,9000);
    let first = real.push(start);
    real.cancel();
    assert!(real.doc().active_layer().pixels.same(&doc.active_layer().pixels));
    assert!(real.begin(s.clone()));
    assert_eq!(real.push(start),first);
    geometry.push_into(start,&mut raw);
    assert_eq!(raw.len(),1);
    assert_ne!(raw[0].color,s.color);
    let partial = real.doc().clone();
    real.push(next);
    geometry.push_into(next,&mut raw);
    assert_eq!(raw.len(),2);
    real.end();
    for (split,current) in [(0,&doc),(1,&partial)] {
        let image = gpu.draw(|p| {
            p.rect_filled(Rect::from_min_max(VIEW[0],VIEW[2]),0.,egui::Color32::RED);
            mousedraw_preview::paint_liquid_with_baseline(
                p,&s,current,VIEW,&raw[..split],&raw[split..],&[],&doc.active_layer().pixels,
            );
        });
        for &x in &[18_u32,34][split..] {
            let expected=mousedraw_canvas::rgba8(mousedraw_canvas::sample(real.doc(),x,28,false));
            let shown=image[(28*N+x) as usize];
            assert!(shown.iter().zip(expected).all(|(a,b)|a.abs_diff(b)<=2),
                "wet contact {depth:?} split {split} x {x} expected {expected:?}, saw {shown:?}");
        }
    }
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn erase_and_drag_use_confirmed_layers_without_rectangle_or_color_leaks() {
    use egui::Color32;
    use mousedraw_ink::Dab;
    use mousedraw_preview::paint_liquid;
    let mut gpu = pollster::block_on(TestGpu::new());
    for depth in [Depth::Eight,Depth::Sixteen] {
        compare_contact_wash(&mut gpu,depth);
    }
    let red = [255, 0, 0, 255];
    let green = [0, 255, 0, 255];
    let hidden = [255, 0, 255, 0];
    let all = Rect::from_min_max(VIEW[0], VIEW[2]);
    let brush = Brush {
        size: 20.,
        pressure_size: false,
        flow: 1.,
        pressure_opacity: false,
        hardness: 1.,
        drag: 0.5,
        smudge_strength: 1.,
        sample_lower: true,
        ..Default::default()
    };
    let mut eraser = spec(Brush {
        opacity: 0.5,
        ..brush.clone()
    });
    eraser.tool = Tool::Eraser;
    eraser.color = [0; 4]; // foreground colour does not control an eraser
    assert!(eraser.brush.continuous(eraser.tool));
    let mut doc = stack(red, green);
    let snapshot = doc.active_layer().pixels.clone();
    let a = first_mark(&eraser, pos2(8.5, 32.5));
    let b = Dab {
        x: 55.5,
        radius: 5.,
        ..a
    };
    let bytes = gpu.draw(|p| {
        p.rect_filled(all, 0., Color32::RED);
        paint_liquid(p, &eraser, &doc, VIEW, &[], &[a], &[]);
        paint_liquid(p, &eraser, &doc, VIEW, &[a], &[b], &[]);
    });
    for x in [8, 15, 32, 44, 55] {
        let pixel = bytes[32 * 64 + x];
        assert!(
            pixel[0].abs_diff(128) <= 2 && pixel[1].abs_diff(128) <= 2 && pixel[2] == 0,
            "continuous overlap at {x}: {pixel:?}"
        );
    }
    assert_eq!(bytes[18 * 64 + 32], red);
    assert!(snapshot.same(&doc.active_layer().pixels));

    // A full-opacity lower layer is still subject to its vector mask.
    // A half erasure should reveal blue paper on the left and green
    // pigment on the right, with no green flash before the worker seals.
    for depth in [Depth::Eight,Depth::Sixteen] {
        let mut masked=doc.clone();
        masked.depth=depth;
        masked.paper=Some(pigment([0,0,255,255]));
        let shape=mousedraw_canvas::Selection::rectangle(masked.dimensions(),[32,0],[N,N]);
        mousedraw_canvas::vector_mask::set(&mut masked,1,Some(&shape)).unwrap();
        let mut truth=Editor::new(masked.clone());
        assert!(truth.begin(eraser.clone()));
        truth.push(InkPoint::new(8.5,32.5,1.,1000));
        truth.push(InkPoint::new(55.5,32.5,1.,10000));
        let bytes=gpu.draw(|p| {
            p.rect_filled(all,0.,Color32::RED);
            paint_liquid(p,&eraser,&masked,VIEW,&[],&[a,b],&[]);
        });
        for x in [16,31,32,44,51] {
            let expected=mousedraw_canvas::rgba8(mousedraw_canvas::sample(truth.doc(),x,32,true));
            let shown=bytes[(32*N+x) as usize];
            assert!(shown.iter().zip(expected).all(|(a,b)|a.abs_diff(b)<=2),
                "masked backdrop {depth:?} x {x}: {shown:?} vs {expected:?}");
        }
    }

    // Mirror and rotate the paper, zoom out and clip halfway down the stroke.
    let corners = [pos2(16., 0.), pos2(16., 32.), pos2(48., 32.), pos2(48., 0.)];
    let bytes = gpu.draw(|p| {
        p.rect_filled(all, 0., Color32::RED);
        let clipped = p.with_clip_rect(Rect::from_min_max(pos2(30., 10.), pos2(35., 20.)));
        paint_liquid(&clipped, &eraser, &doc, corners, &[], &[a, b], &[]);
    });
    assert!(bytes[16 * 64 + 32][1].abs_diff(128) <= 2);
    assert_eq!(bytes[21 * 64 + 32], red);
    assert_eq!(bytes[16 * 64 + 29], red);
    doc.active_mut().alpha_lock = true;
    let bytes = gpu.draw(|p| paint_liquid(p, &eraser, &doc, VIEW, &[], &[a, b], &[]));
    assert!(bytes.iter().all(|p| *p == [0; 4]));

    // Partially transparent, partially filled top layer above an opaque one.
    let mut translucent = stack([255, 0, 0, 128], green);
    translucent.active_mut().fill_opacity = 32768;
    eraser.brush.opacity = 1.;
    eraser.brush.hardness = 0.8;
    let mark = first_mark(&eraser, pos2(30.5, 30.5));
    let bytes = gpu.draw(|p| {
        p.rect_filled(all, 0., Color32::from_rgb(64, 191, 0));
        paint_liquid(p, &eraser, &translucent, VIEW, &[], &[mark], &[]);
    });
    assert!(bytes[30 * 64 + 30][0] <= 1 && bytes[30 * 64 + 30][1] >= 254);
    assert_eq!(bytes[20 * 64 + 20], [64, 191, 0, 255]);

    // A second drag must pick up the first drag's result. The hidden RGB in
    // the active layer must never become visible or tint the source.
    let mut doc = stack(hidden, green);
    for y in 0..N {
        doc.layers[0].pixels.row_mut(0, y, N)[..12].fill(pigment(red));
    }
    let snapshot = doc.active_layer().pixels.clone();
    let mut smudge = spec(brush.clone());
    smudge.tool = Tool::Smudge;
    let a = first_mark(&smudge, pos2(11.5, 32.5));
    let b = Dab { x: 15.5, ..a };
    let c = Dab { x: 19.5, ..a };
    let drag = |gpu: &mut TestGpu, smudge: &StrokeSpec, doc: &Document| {
        gpu.draw(|p| {
            p.rect_filled(all, 0., Color32::GREEN);
            p.rect_filled(
                Rect::from_min_max(Pos2::ZERO, pos2(12., 64.)),
                0.,
                Color32::RED,
            );
            paint_liquid(p, smudge, doc, VIEW, &[a], &[b, c], &[]);
        })
    };
    let bytes = drag(&mut gpu, &smudge, &doc);
    // Two source pickups at the legacy maximum strength retain 0.83² of
    // the original red. The substrate remains fully opaque on screen.
    let transported = bytes[32 * 64 + 19];
    assert!(transported[0].abs_diff(176) <= 1 && transported[1].abs_diff(79) <= 1,
        "unexpected pigment after two pickups {transported:?}");
    assert_eq!(&transported[2..], &[0, 255]);
    assert_eq!(bytes[32 * 64 + 24], green);
    assert_eq!(bytes[18 * 64 + 15], green);
    assert!(bytes.iter().all(|p| p[2] == 0));
    assert!(snapshot.same(&doc.active_layer().pixels));
    smudge.brush.sample_lower = false;
    assert_eq!(drag(&mut gpu, &smudge, &doc)[32 * 64 + 15], green);
    smudge.brush.sample_lower = true;
    doc.active_mut().alpha_lock = true;
    assert_eq!(drag(&mut gpu, &smudge, &doc)[32 * 64 + 15], green);

    // Wet pigment comes from the foreground plane only. The lower layer
    // is used for display, and an alpha lock preserves empty neighbours.
    let mut doc = stack(hidden, green);
    doc.active_mut().pixels.row_mut(25, 25, N)[0] = pigment(red);
    let wet = spec(Brush {
        wetness: 1.,
        pickup_blur: 0.,
        ..brush
    });
    let dab = first_mark(&wet, pos2(25.5, 25.5));
    let wet_pixel = |gpu: &mut TestGpu, doc: &Document| {
        gpu.draw(|p| {
            p.rect_filled(all, 0., Color32::GREEN);
            paint_liquid(p, &wet, doc, VIEW, &[], &[dab], &[]);
        })[25 * 64 + 29]
    };
    assert_eq!(wet_pixel(&mut gpu, &doc), red);
    let baseline = doc.active_layer().pixels.clone();
    doc.active_mut().pixels.row_mut(25, 25, N)[0] = pigment([0, 0, 255, 255]);
    let anchored = gpu.draw(|p| {
        p.rect_filled(all, 0., Color32::GREEN);
        mousedraw_preview::paint_liquid_with_baseline(
            p,
            &wet,
            &doc,
            VIEW,
            &[],
            &[dab],
            &[],
            &baseline,
        );
    });
    assert_eq!(anchored[25 * 64 + 29], red);
    doc.active_mut().alpha_lock = true;
    assert_eq!(wet_pixel(&mut gpu, &doc), green);
}

#[test]
#[ignore = "requires a GPU or the CI Vulkan software adapter"]
fn ready_sheet_and_reused_preview_buffers_match_new_frames_after_every_handoff() {
    use mousedraw_ink::PaperRecipe;
    let mut gpu = pollster::block_on(TestGpu::new());
    for depth in [Depth::Eight, Depth::Sixteen] {
        for opacity in [0.35, 0.79, 0.99, 1.] {
            let mut brush = Brush {
                size: 30., pressure_size: false, hardness: 0.74, flow: 0.36,
                texture: Texture::new(3, 2, vec![19365, 911, 35013, 51155, 47321, 65372]),
                texture_strength: 0.92, texture_scale: 0.13, texture_angle: 0.63,
                opacity, spacing: 0.15, ..Brush::default()
            };
            brush.controls.paper_recipe = Some(PaperRecipe {
                brightness: 0.05, contrast: 0.16, ..Default::default()
            });
            let s = spec(brush);
            s.brush.clone().warm_materials(|| true);
            compare_spec(&mut gpu, s.clone(), depth, [false; 2]);
            let mut doc = blank();
            doc.depth = depth;
            let mut editor = Editor::new(doc.clone());
            assert!(editor.begin(s.clone()));
            let mut marks = Vec::new();
            for (i, x) in [22.5, 31.5, 40.5, 31.5, 22.5].into_iter().enumerate() {
                marks.extend(editor.push(InkPoint::new(x, 28.5, 0.92, 1+i as u64*900)));
            }
            assert!(marks.len() >= 3);
            let mut flat = s.clone();
            assert!(flat.brush.attach_fixed_recipe());
            // At this scale both repeats are clamped to 256 * 0.6 pixels.
            flat.brush.controls.paper_recipe = None;
            flat.brush.texture_scale = 0.6;
            assert_eq!(s.brush.paper_projection(flat.brush.texture.as_ref().unwrap()).0,
                flat.brush.paper_projection(flat.brush.texture.as_ref().unwrap()).0);
            for count in [1, 2, marks.len(), marks.len(), 2, 1] {
                let current = &marks[..count];
                mousedraw_preview::set_material_budget(&mut gpu.renderer, None, false);
                let reference = gpu.draw(|p| paint_dabs(p, &flat, &doc, VIEW, &[], current, &[]));
                // Force the active tip and paper to exceed the idle budget.
                mousedraw_preview::set_material_budget(&mut gpu.renderer, Some(1), true);
                let prepared = gpu.draw(|p| paint_dabs(p, &s, &doc, VIEW, &[], current, &[]));
                assert_eq!(prepared, reference, "depth {depth:?}, opacity {opacity}, count {count}");
                let again = gpu.draw(|p| paint_dabs(p, &s, &doc, VIEW, &[], current, &[]));
                assert_eq!(again, reference);
                mousedraw_preview::set_material_budget(&mut gpu.renderer, Some(1), false);
                let after = gpu.draw(|p| paint_dabs(p, &s, &doc, VIEW, &[], current, &[]));
                assert_eq!(after, reference);
            }
        }
    }
    check_striped_tip(&mut gpu);
}

fn check_striped_tip(gpu: &mut TestGpu) {
    // At 769 pixels wide, a 512 KiB RGBA16 scratch buffer holds 85 rows.
    // Compare both edges and all three joins, including the short last upload.
    let (w, h) = (769u32, 321u32);
    let colors = (0..w * h)
        .map(|k| {
            let v = k as u16;
            let alpha = if k % 23 == 0 { 0 } else { 0x993f };
            [v.rotate_left(5), !v, v.wrapping_mul(4349), alpha]
        })
        .collect();
    let s = spec(Brush {
        size: w as f32,
        pressure_size: false,
        tip: Some(Texture::colored(w, h, colors).unwrap()),
        ..Brush::default()
    });
    let doc = blank();
    let mut mark = first_mark(&s, pos2(31.5, 31.5));
    mark.radius = w as f32 * 0.5;
    mark.ratio = 1.;
    mark.angle = 0.;
    let draw = |gpu: &mut TestGpu, budget| {
        trim(&mut gpu.renderer);
        mousedraw_preview::set_material_budget(&mut gpu.renderer, budget, true);
        [0, 85, 170, 255, 320].map(|row| {
            let y = 32. + h as f32 * 0.5 - row as f32;
            let dab = mousedraw_ink::Dab { y, ..mark };
            let frame = gpu.draw(|p| paint_dabs(p, &s, &doc, VIEW, &[], &[dab], &[]));
            assert!(frame.iter().any(|pixel| pixel[3] != 0));
            frame
        })
    };
    let full = draw(gpu, None);
    let striped = draw(gpu, Some(1));
    assert_eq!(striped, full);
}
