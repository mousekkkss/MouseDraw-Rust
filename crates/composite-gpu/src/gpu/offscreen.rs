//! Synthetic, read-back verification of both the presentation target and
//! the unquantized-to-8-bit integer atlas. No saved projects or presets.
use super::*;
use crate::paint;
mod flat;
mod levels;
mod navigation;
mod presentation;
mod spans;
use std::sync::Arc;
use egui::{Context, Pos2, Rect, pos2};
use mousedraw_canvas::{Blend, Color, Depth, Document, Layer, Tiles, flatten_tile, tiles};

const WIDTH: u32 = 256;
const HEIGHT: u32 = 128;
const SCREEN_BYTES: u64 = (WIDTH * HEIGHT * 4) as u64;
const FORMAT: TextureFormat = TextureFormat::Rgba8Unorm;
const VIEW: [Pos2; 4] = [
    pos2(0., 0.),
    pos2(256., 0.),
    pos2(256., 128.),
    pos2(0., 128.),
];

struct Capture {
    screen: Vec<[u8; 4]>,
    words: Vec<Color>,
    stats: Stats,
}

impl Capture {
    fn at(&self, x: usize, y: usize) -> [u8; 4] {
        self.screen[y * WIDTH as usize + x]
    }
}

struct Gpu {
    curve: Option<Arc<crate::ChannelPages>>,
    proof:Option<crate::Lut>,
    matte:Option<crate::LayerMatte>,
    ctx: Context,
    device: Device,
    queue: Queue,
    renderer: Renderer,
    output: Texture,
}

impl Gpu {
    async fn new() -> Self {
        let instance = wgpu::Instance::new(&wgpu::InstanceDescriptor {
            backends: if std::env::var_os("MD_VALIDATE_DX12").is_some() {
                wgpu::Backends::DX12
            } else { wgpu::Backends::VULKAN | wgpu::Backends::DX12 },
            ..Default::default()
        });
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .expect("test requires a Vulkan or DX12 adapter");
        let info = adapter.get_info();
        eprintln!("projection {:?} {:?}", info.backend, info.device_type);
        let (device, queue) = adapter
            .request_device(
                &wgpu::DeviceDescriptor {
                    label: Some("Layer projection verification"),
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
        assert!(install(&mut renderer, &device, FORMAT));
        let output = texture(
            &device,
            "Test view",
            [WIDTH, HEIGHT, 1],
            FORMAT,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        Self {
            curve: None,
            proof:None,
            matte:None,
            ctx: Context::default(),
            device,
            queue,
            renderer,
            output,
        }
    }

    fn draw(&mut self, doc: &Document, corners: [Pos2; 4], clip: Rect) -> Capture {
        self.draw_budgeted(doc, corners, clip, u64::MAX, None)
    }

    fn draw_budgeted(
        &mut self,
        doc: &Document,
        corners: [Pos2; 4],
        clip: Rect,
        budget: u64,
        focus: Option<Pos2>,
    ) -> Capture {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(VIEW[0], VIEW[2])),
            ..Default::default()
        };
        let frame = self.ctx.run(raw, |ctx| {
            let p = ctx
                .layer_painter(egui::LayerId::background())
                .with_clip_rect(clip);
            let ok = if let Some(curve) = self.curve.clone() {
                let mut provider = TestChannelSource(curve);
                crate::paint_frame(&p, doc, corners, budget, focus, self.proof.clone(),
                    crate::Presentation { channels: Some(&mut provider), ..Default::default() })
            } else if let Some(matte)=self.matte {
                matte.paint(&p,doc,corners,budget,self.proof.clone(),None)
            } else if self.proof.is_some(){
                crate::paint_proof(&p,doc,corners,budget,focus,self.proof.clone())
            }else if budget == u64::MAX {
                paint(&p, doc, corners)
            } else {
                crate::paint_budgeted(&p, doc, corners, budget, focus)
            };
            assert!(ok);
        });
        let desc = ScreenDescriptor {
            size_in_pixels: [WIDTH, HEIGHT],
            pixels_per_point: frame.pixels_per_point,
        };
        let jobs = self.ctx.tessellate(frame.shapes, frame.pixels_per_point);
        assert_eq!(
            jobs.iter()
                .filter(|j| matches!(&j.primitive, egui::epaint::Primitive::Callback(_)))
                .count(),
            1
        );
        for (id, change) in frame.textures_delta.set {
            self.renderer
                .update_texture(&self.device, &self.queue, id, &change);
        }
        let view = self.output.create_view(&Default::default());
        let read = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("RGBA8 and two RGBA16 readbacks"),
            size: SCREEN_BYTES + 2 * tiles::BYTES as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        let before =
            self.renderer
                .update_buffers(&self.device, &self.queue, &mut encoder, &jobs, &desc);
        {
            let pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Layer projection readback"),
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
            self.renderer
                .render(&mut pass.forget_lifetime(), &jobs, &desc);
        }
        let target = |offset, bytes_per_row| wgpu::TexelCopyBufferInfo {
            buffer: &read,
            layout: wgpu::TexelCopyBufferLayout {
                offset,
                bytes_per_row: Some(bytes_per_row),
                rows_per_image: Some(HEIGHT),
            },
        };
        encoder.copy_texture_to_buffer(
            self.output.as_image_copy(),
            target(0, WIDTH * 4),
            self.output.size(),
        );
        let stats = stats(&self.renderer).unwrap();
        let prepared = super::take_prepared(&mut self.renderer);
        assert_eq!(prepared, Some(stats));
        assert!(super::take_prepared(&mut self.renderer).is_none());
        assert_eq!(super::stats(&self.renderer), Some(stats));
        if stats.level == 0 {
            let resident = &self
                .renderer
                .callback_resources
                .get::<State>()
                .unwrap()
                .frames[0];
            for (i, &slot) in resident.output_cache.grid.cells.iter().take(2).enumerate() {
                if slot == 0 {
                    continue;
                }
                let [x, y, z] = address(slot - 1, EDGE);
                let mut copy = resident.merged.data.as_image_copy();
                copy.origin = wgpu::Origin3d { x, y, z };
                let offset = SCREEN_BYTES + i as u64 * tiles::BYTES as u64;
                encoder.copy_texture_to_buffer(
                    copy,
                    target(offset, EDGE * 8),
                    wgpu::Extent3d {
                        width: EDGE,
                        height: EDGE,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        self.queue
            .submit(before.into_iter().chain([encoder.finish()]));
        let (tx, rx) = std::sync::mpsc::channel();
        read.slice(..)
            .map_async(wgpu::MapMode::Read, move |result| tx.send(result).unwrap());
        self.device.poll(wgpu::Maintain::Wait);
        rx.recv().unwrap().unwrap();
        let mapped = read.slice(..).get_mapped_range();
        let (screen, words) = mapped.split_at(SCREEN_BYTES as usize);
        Capture {
            screen: bytemuck::cast_slice(screen).to_vec(),
            words: bytemuck::cast_slice(words).to_vec(),
            stats,
        }
    }
}

fn stack() -> Document {
    let mut doc = Document::new(WIDTH, HEIGHT, Depth::Sixteen).unwrap();
    doc.paper = None;
    let mut layer = Layer::empty(2, "masked");
    layer.clip = true;
    layer.fill_opacity = 59837;
    layer.opacity = 48881;
    layer.mask_default = 30415;
    layer.mask_density = 39528;
    let mut mask = Tiles::default();
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let r = (x * 191 + y * 43) % 44000 + 7000;
            let b = (y * 173 + x * 29) % 41000 + 15000;
            let a = if (x + y) % 17 == 0 {
                0
            } else {
                34819 + (x * 7 + y * 11) as u16
            };
            doc.active_mut().pixels.row_mut(x, y, WIDTH)[0] = [r as u16, 35001, b as u16, a];
            layer.pixels.row_mut(x, y, WIDTH)[0] = [19327, 53855, 13161, 54033];
            if x < EDGE {
                mask.row_mut(x, y, WIDTH)[0] = [0, 0, 0, ((x * 251 + y * 107) % 65536) as u16];
            }
        }
    }
    layer.mask = Some(mask);
    doc.layers.push(layer);
    doc.active = 2;
    doc
}

fn check_words(actual: &Capture, doc: &Document, mode: Blend) {
    for cx in 0..2 {
        let expected = flatten_tile(doc, [cx, 0], false);
        let start = cx as usize * tiles::PIXELS;
        for (i, &reference) in expected.iter().enumerate() {
            let x = (cx * EDGE) as usize + i % tiles::SIDE;
            let y = i / tiles::SIDE;
            let value = actual.words[start + i];
            for channel in 0..4 {
                let tolerance = if mode == Blend::Dissolve { 0 } else { 2 };
                assert!(
                    value[channel].abs_diff(reference[channel]) <= tolerance,
                    "{mode:?} RGBA16({x},{y}) GPU {value:?}, CPU {reference:?}"
                );
            }
            let display = actual.at(x, y);
            let [r, g, b, a] = reference;
            let visible = [r, g, b, 65535]
                .map(|v| (f64::from(v) * f64::from(a) / (65535. * 257.)).round() as u8);
            for channel in 0..4 {
                assert!(
                    display[channel].abs_diff(visible[channel]) <= 1,
                    "{mode:?} display({x},{y}) GPU {display:?}, CPU {visible:?}"
                );
            }
        }
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn layer_matte_fades_empty_and_partial_areas_once_without_touching_the_atlas(){
    let mut gpu=pollster::block_on(Gpu::new());
    let mut doc=Document::new(WIDTH,HEIGHT,Depth::Sixteen).unwrap();
    doc.paper=Some([65535,0,0,65535]);
    doc.active_mut().pixels.row_mut(5,5,WIDTH)[0]=[0,65535,0,32768];
    let original=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    gpu.matte=Some(crate::LayerMatte{fade:100,touch:false});
    let desktop=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    assert_eq!(desktop.stats.composited_tiles,0);
    assert_eq!(desktop.words,original.words);
    assert_eq!(desktop.at(130,5),[243,243,244,255]);
    assert_eq!(desktop.at(139,5),[235,235,238,255]);
    let [r,g,b,a]=desktop.at(5,5);
    assert!(r.abs_diff(122)<=1 && g.abs_diff(249)<=1 && b.abs_diff(122)<=1 && a==255);
    gpu.matte=Some(crate::LayerMatte{fade:68,touch:true});
    let touch=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    assert_eq!(touch.words,original.words);
    assert_eq!(touch.stats.uploaded_tiles,0);
    for x in [70,130,139,237]{
        for (a,b) in touch.at(x,5).into_iter().zip([163,163,164,173]){
            assert!(a.abs_diff(b)<=1);
        }
    }
    gpu.matte=None;
    let restored=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    assert_eq!(restored.screen,original.screen);
    assert_eq!(restored.stats.composited_tiles,0);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn color_proof_only_changes_the_screen_and_keeps_resident_tiles(){
    let mut gpu=pollster::block_on(Gpu::new());
    let mut doc=stack();
    let lut:crate::Lut=(0..crate::proof::CELLS).map(|i|{
        let [r,g,b]=[i%33,i/33%33,i/(33*33)].map(|n| ((n*65535+16)/32)as u16);
        [b,65535-r,g,65535]
    }).collect::<Vec<_>>().into();
    for paper in [None,Some([9525,63012,904,65535])]{
        doc.paper=paper;
        let plain=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
        gpu.proof=Some(lut.clone());
        let transformed=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
        assert_eq!(transformed.stats.uploaded_lut_bytes,LUT_BYTES as u32);
        assert_eq!(transformed.stats.resident_bytes,plain.stats.resident_bytes+LUT_BYTES);
        assert_eq!(transformed.stats.composited_tiles,0);
        assert_eq!(transformed.words,plain.words);
        for x in [23,64,127,128,184,221]{
            let y=23;
            let p=mousedraw_canvas::sample(&doc,x,y,true);
            assert_ne!(p[3],0);
            let [r,g,b,a]=crate::proof(p,&lut);
            let expected=[r,g,b,65535].map(|c|(f64::from(c)*f64::from(a)/(65535.*257.)).round() as u8);
            let actual=transformed.at(x as usize,y as usize);
            assert!(actual.into_iter().zip(expected).all(|(a,b)|a.abs_diff(b)<=1),"{paper:?} {x} {actual:?} {expected:?}");
        }
        let again=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
        assert_eq!(again.stats.uploaded_lut_bytes,0);
        assert_eq!(again.screen,transformed.screen);
        gpu.proof=None;
        let disabled=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
        assert_eq!(disabled.screen,plain.screen);
        assert_eq!(disabled.stats.resident_bytes,plain.stats.resident_bytes);
        assert_eq!(disabled.stats.uploaded_tiles,0);
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn compare_all_modes_masks_and_clipping_before_and_after_display_quantization() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    assert_eq!(Blend::ALL.len(), 27);
    for (index, &mode) in Blend::ALL.iter().enumerate() {
        doc.active_mut().blend = mode;
        let frame = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        check_words(&frame, &doc, mode);
        assert_eq!(frame.stats.visible_tiles, 2);
        assert_eq!(frame.stats.composited_tiles, 2);
        assert_eq!(frame.stats.uploaded_tiles, if index == 0 { 5 } else { 0 });
    }
    let same = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(same.stats.reused_tiles, 2);
    assert_eq!(same.stats.batches, 0);
    assert_eq!(same.stats.upload_bytes, 0);
    let saved = doc.active_layer().pixels.clone();
    doc.active_mut().pixels.row_mut(128, 41, WIDTH)[0] = [60000, 1, 5555, 54033];
    let edit = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(edit.stats.composited_tiles, 1);
    eprintln!("gpu_upload kind=color bytes={}", edit.stats.upload_bytes);
    assert_eq!(edit.stats.upload_bytes, 8);
    assert_ne!(saved.tile([1, 0]).unwrap().row(41)[0], [60000, 1, 5555, 54033]);
    check_words(&edit, &doc, doc.active_layer().blend);
    let before_mask = doc.active_layer().mask.clone().unwrap();
    doc.active_mut()
        .mask
        .as_mut()
        .unwrap()
        .row_mut(127, 45, WIDTH)[0][3] = 65535;
    let mask = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(mask.stats.composited_tiles, 1);
    assert_eq!(mask.stats.uploaded_tiles, 1);
    eprintln!("gpu_upload kind=mask bytes={}", mask.stats.upload_bytes);
    assert_eq!(mask.stats.upload_bytes, 8);
    drop(before_mask);
    check_words(&mask, &doc, doc.active_layer().blend);
    trim(&mut gpu.renderer);
    assert!(stats(&gpu.renderer).is_none());
    let rebuilt = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(rebuilt.stats.uploaded_tiles, 5);
    assert_eq!(rebuilt.screen, mask.screen);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn independent_vector_and_raster_masks_match_cpu_and_upload_only_changed_pages(){
    let mut gpu=pollster::block_on(Gpu::new());
    let mut doc=stack();
    let mut coverage=mousedraw_canvas::Selection::new(doc.dimensions(),27501);
    for y in 0..HEIGHT{
        for (x,v) in coverage.row_mut(0,y).iter_mut().enumerate(){*v=(x as u32*199+y*211) as u16;}
    }
    mousedraw_canvas::vector_mask::set(&mut doc,2,Some(&coverage)).unwrap();
    for mode in [Blend::Normal,Blend::Multiply,Blend::Dissolve]{
        doc.active_mut().blend=mode;
        let out=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
        check_words(&out,&doc,mode);
    }
    let entry=mousedraw_canvas::vector_mask::key(2);
    let before_vector = doc.planes[&entry].clone();
    doc.planes.get_mut(&entry).unwrap().row_mut(25,25,WIDTH)[0][3]=0;
    let changed=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    check_words(&changed,&doc,doc.active_layer().blend);
    assert_eq!(changed.stats.uploaded_tiles,1);
    assert_eq!(changed.stats.composited_tiles,1);
    assert_eq!(changed.stats.reused_tiles,1);
    eprintln!("gpu_upload kind=vector bytes={}", changed.stats.upload_bytes);
    assert_eq!(changed.stats.upload_bytes, 8);
    drop(before_vector);
    mousedraw_canvas::vector_mask::set(&mut doc,2,None).unwrap();
    let off=gpu.draw(&doc,VIEW,Rect::EVERYTHING);
    check_words(&off,&doc,doc.active_layer().blend);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn fractional_edges_resolve_changed_neighbours_and_downsampling_preserves_a_hairline() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = Document::new(WIDTH, HEIGHT, Depth::Sixteen).unwrap();
    doc.paper = None;
    for y in 0..HEIGHT {
        doc.active_mut()
            .pixels
            .row_mut(0, y, WIDTH)
            .fill([65535, 0, 0, 65535]);
        doc.active_mut()
            .pixels
            .row_mut(128, y, WIDTH)
            .fill([0, 0, 65535, 65535]);
    }
    let shifted = VIEW.map(|p| p + egui::vec2(0.5, 0.));
    let initial = gpu.draw(&doc, shifted, Rect::EVERYTHING);
    let edge = initial.at(128, 40);
    assert!(edge[0].abs_diff(128) <= 1 && edge[2].abs_diff(128) <= 1 && edge[3] == 255);
    doc.active_mut().pixels.row_mut(128, 40, WIDTH)[0] = [0, 65535, 0, 65535];
    let changed = gpu.draw(&doc, shifted, Rect::EVERYTHING);
    assert_eq!(changed.stats.reused_tiles, 1);
    let edge = changed.at(128, 40);
    assert!(edge[0].abs_diff(128) <= 1 && edge[1].abs_diff(128) <= 1 && edge[2] == 0);

    let rotated = [
        pos2(64., 128.),
        pos2(64., 0.),
        pos2(128., 0.),
        pos2(128., 128.),
    ];
    let clip = Rect::from_min_max(pos2(77., 7.), pos2(120., 125.));
    let frame = gpu.draw(&doc, rotated, clip);
    assert_eq!(frame.stats.level, 1);
    assert_eq!(frame.stats.uploaded_tiles, 0);
    assert_eq!(frame.at(90, 32), [0, 0, 255, 255]);
    assert_eq!(frame.at(90, 96), [255, 0, 0, 255]);
    assert_eq!(frame.at(75, 32), [0; 4]);
    let mut doc = Document::new(WIDTH, HEIGHT, Depth::Sixteen).unwrap();
    doc.paper = None;
    for y in 0..HEIGHT {
        doc.active_mut().pixels.row_mut(128, y, WIDTH)[0] = [65535, 0, 0, 65535];
    }
    let overview = VIEW.map(|p| pos2(p.x * 0.25, p.y * 0.25));
    let frame = gpu.draw(&doc, overview, Rect::EVERYTHING);
    assert_eq!(frame.stats.level, 2);
    assert_eq!(frame.at(32, 4), [64, 0, 0, 64]);
    assert_eq!(frame.at(31, 4), [0; 4]);
    assert_eq!(frame.at(33, 4), [0; 4]);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn atlas_growth_and_streamed_batches_preserve_distant_coordinates() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = Document::new(17 * EDGE, EDGE, Depth::Sixteen).unwrap();
    doc.paper = None;
    for tile in 0..17 {
        let value = (tile + 1) as u16 * 10 * 257;
        for y in 0..EDGE {
            doc.active_mut()
                .pixels
                .row_mut(tile * EDGE, y, 17 * EDGE)
                .fill([value, 0, 0, 65535]);
        }
    }
    let view = [pos2(0., 0.), pos2(136., 0.), pos2(136., 8.), pos2(0., 8.)];
    let clip = Rect::from_min_max(Pos2::ZERO, pos2(60., 8.));
    let small = gpu.draw(&doc, view, clip);
    assert_eq!(small.stats.visible_tiles, 8);
    let full = gpu.draw(&doc, view, Rect::EVERYTHING);
    assert_eq!(full.stats.visible_tiles, 17);
    assert_eq!(full.stats.reused_tiles, 8);
    assert_eq!(full.stats.uploaded_tiles, 9);
    let mut copy = doc.active_layer().clone();
    for i in 0..16 {
        copy.id = 2 + i;
        doc.layers.push(copy.clone());
    }
    // Opaque copies of the same pixels leave the cached output valid.
    // Require a genuine stack of translucent layers for the streaming test.
    let covered = gpu.draw(&doc, view, Rect::EVERYTHING);
    assert_eq!(covered.stats.batches, 0);
    assert_eq!(covered.stats.uploaded_tiles, 0);
    assert_eq!(covered.screen, full.screen);
    for layer in &mut doc.layers[1..] {
        layer.opacity = 32768;
    }
    let many = gpu.draw(&doc, view, Rect::EVERYTHING);
    assert!(many.stats.batches > 1);
    assert_eq!(many.stats.uploaded_tiles, 0);
    for i in 0..17 {
        assert_eq!(many.at(8 * i + 4, 4), [(i as u8 + 1) * 10, 0, 0, 255]);
    }
    // A smaller budget cannot retain the former input atlas. The resolved
    // page still fits, along with two input pages and one scratch page.
    let limit = BOOKKEEPING + 4 * PAGE_BYTES;
    let resized = gpu.draw_budgeted(&doc, view, Rect::EVERYTHING, limit, Some(pos2(131., 4.)));
    assert!(resized.stats.resident_bytes <= limit);
    assert_eq!((resized.stats.reused_tiles, resized.stats.upload_bytes), (17, 0));
    assert_eq!(resized.stats.first_dirty_tile, None);
    assert_eq!(resized.screen, many.screen);
    // A real trim still drops the entire frame. Force a cold projection
    // and check the original priority and streaming behaviour.
    trim(&mut gpu.renderer);
    assert!(stats(&gpu.renderer).is_none());
    let focused = gpu.draw_budgeted(&doc, view, Rect::EVERYTHING, limit, Some(pos2(131., 4.)));
    assert!(focused.stats.resident_bytes <= limit);
    assert_eq!(focused.stats.composited_tiles, 17);
    assert!(focused.stats.batches > 1);
    assert_eq!(focused.stats.first_dirty_tile, Some([16, 0]));
    assert_eq!(focused.screen, many.screen);
    let warm = gpu.draw_budgeted(&doc, view, Rect::EVERYTHING, limit, Some(pos2(35., 2.)));
    assert_eq!(warm.stats.batches, 0);
    assert_eq!(warm.screen, many.screen);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn packed_paint_streams_only_changed_rows_at_each_small_device_budget() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = Document::new(WIDTH, HEIGHT, Depth::Sixteen).unwrap();
    doc.paper = None;
    for x in 0..2 {
        let tile = mousedraw_canvas::Tile::from_pixels(vec![[17737, 9472, 81, 65535]; tiles::PIXELS]).unwrap();
        doc.active_mut().pixels.set([x, 0], Some(Arc::new(tile.compact_rows().unwrap())));
    }
    let first = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&first, &doc, Blend::Normal);
    for (row, cap) in [(0, 64), (17, 48), (73, 32), (96, 24), (125, 16)] {
        let previous = doc.active_layer().pixels.clone();
        let paint = &mut doc.active_mut().pixels;
        paint.row_mut(8, row, WIDTH)[0] = [33980, 46, 22, 65535];
        paint.row_mut(81, row + 2, WIDTH)[0] = [53008, 61122, 21, 65535];
        let page = Arc::new(paint.tile([0, 0]).unwrap().compact_rows().unwrap());
        paint.set([0, 0], Some(page.clone()));
        let limit = cap << 20;
        let changed = gpu.draw_budgeted(&doc, VIEW, Rect::EVERYTHING, limit, None);
        assert!(changed.stats.resident_bytes <= limit);
        eprintln!("gpu_upload kind=two cap={cap} bytes={}", changed.stats.upload_bytes);
        assert_eq!(changed.stats.upload_bytes, 3 * 74 * 8);
        assert_eq!(changed.stats.reused_tiles, 1);
        check_words(&changed, &doc, Blend::Normal);
        assert!(page.buffer_bytes() < tiles::BYTES / 8);
        let warm = gpu.draw_budgeted(&doc, VIEW, Rect::EVERYTHING, limit, None);
        assert_eq!(warm.stats.upload_bytes, 0);
        assert_eq!(warm.screen, changed.screen);
        assert_eq!(previous.pixel(8, row), [17737, 9472, 81, 65535]);
    }
}

#[test]
fn insufficient_budget_falls_back_without_submitting_a_partial_canvas() {
    let ctx = Context::default();
    let doc = stack();
    let small = VIEW.map(|p| pos2(p.x / 8., p.y / 8.));
    let output = ctx.run(egui::RawInput::default(), |ctx| {
        let p = ctx.layer_painter(egui::LayerId::background());
        assert!(!crate::paint_budgeted(&p, &doc, VIEW, 0, None));
        let budget = BOOKKEEPING + 2 * PAGE_BYTES;
        assert!(!crate::paint_budgeted(&p, &doc, small, budget, None));
        assert!(crate::paint_budgeted(&p, &doc, VIEW, budget, None));
    });
    assert_eq!(
        output
            .shapes
            .iter()
            .filter(|s| matches!(&s.shape, egui::Shape::Callback(_)))
            .count(),
        1
    );
}

fn check_half(native: &Capture, overview: &Capture, x: usize, y: usize) {
    let reduced = overview.at(x, y);
    for c in 0..4 {
        let sum: u16 = [(0, 0), (1, 0), (0, 1), (1, 1)]
            .into_iter()
            .map(|(dx, dy)| u16::from(native.at(x * 2 + dx, y * 2 + dy)[c]))
            .sum();
        assert!(reduced[c].abs_diff(((sum + 2) / 4) as u8) <= 1);
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn nested_groups_isolation_pass_through_and_clip_mattes_follow_the_cpu() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    doc.active_mut().parent = Some(4);
    doc.active_mut().clip = false;
    doc.active_mut().blend = Blend::Multiply;
    let mut outer = Layer::empty(3, "outer");
    outer.group = true;
    outer.passthrough = true;
    let mut inner = outer.clone();
    inner.id = 4;
    inner.parent = Some(3);
    let mut child = doc.layers[0].clone();
    child.id = 5;
    child.parent = Some(4);
    child.clip = true;
    child.fill_opacity = 42500;
    child.blend = Blend::Screen;
    doc.layers.extend([outer, inner, child]);
    let direct = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&direct, &doc, Blend::Normal);

    // The same textures participate in a masked isolated subgroup,
    // an inherited backdrop with partial opacity, and a clip inside.
    doc.layers[2].opacity = 45812;
    doc.layers[3].passthrough = false;
    doc.layers[3].blend = Blend::Overlay;
    doc.layers[3].mask = doc.layers[1].mask.clone();
    doc.layers[3].mask_default = 52473;
    doc.layers[3].mask_density = 53324;
    let isolated = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&isolated, &doc, Blend::Normal);
    assert_eq!(isolated.stats.uploaded_tiles, 0);
    assert_ne!(direct.screen, isolated.screen);
    doc.layers[3].mask.as_mut().unwrap().row_mut(121, 30, WIDTH)[0][3] = 257;
    let edit = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&edit, &doc, Blend::Normal);
    assert_eq!(edit.stats.composited_tiles, 1);
    assert_eq!(edit.stats.uploaded_tiles, 1);

    // A clipped sibling must see only the group's isolated alpha.
    let mut sibling = doc.layers[1].clone();
    sibling.id = 6;
    sibling.parent = None;
    sibling.mask = None;
    sibling.clip = true;
    sibling.blend = Blend::Normal;
    doc.layers.push(sibling);
    let clipped = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&clipped, &doc, Blend::Normal);
    let half = VIEW.map(|p| pos2(p.x * 0.5, p.y * 0.5));
    let overview = gpu.draw(&doc, half, Rect::EVERYTHING);
    assert_eq!(overview.stats.level, 1);
    for x in [15, 63, 64, 110] {
        check_half(&clipped, &overview, x, 42);
    }
    // When the group is itself clipped, its sibling keeps the same
    // original root base. Switching group semantics invalidates both tiles.
    doc.layers[2].clip = true;
    let grouped_clip = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&grouped_clip, &doc, Blend::Normal);
    assert_ne!(grouped_clip.screen, clipped.screen);

    // Only the left tile retains a group. The right tile's clipped
    // inner child has no base and must never inherit the root layer.
    doc.layers[1].pixels.set([1, 0], None);
    let sparse = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&sparse, &doc, Blend::Normal);
    assert_eq!(sparse.stats.composited_tiles, 1);
    let half_sparse = gpu.draw(&doc, half, Rect::EVERYTHING);
    assert_eq!(half_sparse.stats.composited_tiles, 2);
    for x in [30, 90] {
        check_half(&sparse, &half_sparse, x, 17);
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn fractional_feather_updates_both_sides_of_a_tile_boundary_and_reuses_a_still_frame() {
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    let raw = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    doc.active_mut().set_mask_feather(2.25).unwrap();
    let feathered = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&feathered, &doc, Blend::Normal);
    assert_ne!(raw.words, feathered.words);
    mousedraw_canvas::feather::trim();
    let still = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(still.stats.uploaded_tiles, 0);
    assert_eq!(still.stats.composited_tiles, 0);
    assert_eq!(still.words, feathered.words);
    for y in 32..66 {
        doc.active_mut().mask.as_mut().unwrap().row_mut(126, y, WIDTH)[..2]
            .fill([0, 0, 0, 65535]);
    }
    let changed = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&changed, &doc, Blend::Normal);
    for block in 0..2 {
        let region = block * tiles::PIXELS..(block + 1) * tiles::PIXELS;
        assert_ne!(changed.words[region.clone()], feathered.words[region]);
    }
    doc.active_mut().set_mask_feather(0.).unwrap();
    let cleared = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    check_words(&cleared, &doc, Blend::Normal);
    assert_ne!(cleared.words, changed.words);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn adjustment_words_and_coverage_stay_exact_across_reuse_edits_and_masks() {
    use mousedraw_canvas::effect::OLD_ROW;
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    let mut v = mousedraw_canvas::Selection::new(doc.dimensions(), 51239);
    for y in 0..HEIGHT {
        for (x, a) in v.row_mut(0, y).iter_mut().enumerate() {
            *a = (x as u32 * 307 + y * 573) as u16;
        }
    }
    mousedraw_canvas::vector_mask::set(&mut doc, 2, Some(&v)).unwrap();
    doc.active_mut().set_mask_feather(2.25).unwrap();
    let expect = |frame: &Capture, doc: &Document| {
        check_words(frame, doc, Blend::Normal);
        for cx in 0..2 {
            let gold = flatten_tile(doc, [cx, 0], false);
            let start = cx as usize * tiles::PIXELS;
            for (i, word) in gold.iter().enumerate() {
                assert_eq!(frame.words[start + i], *word, "RGBA16 at tile {cx}, word {i}");
            }
        }
    };
    for count in [1, 2, 3, 6, 127, 255] {
        let desc = if count == 1 {
            r#"{"adjustment":{"id":"invert","values":[]}}"#.to_owned()
        } else {
            format!(r#"{{"adjustment":{{"id":"poster","values":[{count}]}}}}"#)
        };
        doc.active_mut().metadata.insert(OLD_ROW.into(), desc.into());
        doc.active_mut().set_mask_feather(2.25).unwrap();
        let capture = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        expect(&capture, &doc);
        assert_eq!(capture.stats.composited_tiles, 2);
        let repeat = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        assert_eq!(repeat.stats.upload_bytes, 0);
        assert_eq!(repeat.stats.reused_tiles, 2);
        assert_eq!(capture.words, repeat.words);
    }
    // The editor can move between layers. A change below the adjustment
    // must refresh only the corresponding output, even at low coverage.
    doc.layers[0].pixels.row_mut(128, 45, WIDTH)[0] = [13, 62001, 598, 61111];
    let updated = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
    assert_eq!(updated.stats.composited_tiles, 1);
    assert_eq!(updated.stats.uploaded_tiles, 1);
    expect(&updated, &doc);
    // A non-clipped adjustment is also the base of a new clipping chain.
    doc.active_mut().clip = false;
    let mut clipped = Layer::empty(3, "clipped");
    clipped.pixels = doc.layers[0].pixels.clone();
    clipped.clip = true;
    clipped.opacity = 52367;
    doc.layers.push(clipped);
    for mode in [Blend::Normal, Blend::Multiply, Blend::Screen] {
        doc.layers[1].blend = mode;
        check_words(&gpu.draw(&doc, VIEW, Rect::EVERYTHING), &doc, mode);
    }
    let mut group = Layer::empty(4, "folder");
    group.group = true;
    group.opacity = 50789;
    for layer in &mut doc.layers { layer.parent = Some(4); }
    doc.layers.push(group);
    check_words(&gpu.draw(&doc, VIEW, Rect::EVERYTHING), &doc, Blend::Normal);
}

struct TestChannelSource(Arc<crate::ChannelPages>);
impl crate::ChannelSource for TestChannelSource {
    fn rgba_pages(&mut self, _: &Layer) -> Option<Arc<crate::ChannelPages>> {
        Some(self.0.clone())
    }
    fn pages(&mut self, _: &Layer) -> Option<Arc<crate::ChannelPages>> {
        Some(self.0.clone())
    }
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn channel_table_reads_all_four_pages_and_never_treats_addresses_as_paint() {
    use mousedraw_canvas::{Tile, effect};
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    let pages = |l: &Layer| {
        let p = effect::compiled(l).unwrap();
        Arc::new(std::array::from_fn(|page| {
            let words = (0..tiles::PIXELS).map(|i| {
                let n = (page * tiles::PIXELS + i) as u16;
                p.apply([n, n, n, 65535], 0, 0)
            }).collect();
            Arc::new(Tile::from_pixels(words).unwrap())
        }))
    };
    for y in 0..HEIGHT {
        for x in 0..WIDTH {
            let i = (y * WIDTH + x) as u16;
            doc.layers[0].pixels.row_mut(x, y, WIDTH)[0] = [
                i, !i, i.rotate_left(7), if i % 17 == 0 { 0 } else { i | 1 },
            ];
        }
    }
    for recipe in [
        r#"{"adjustment":{"id":"bc","values":[-13,16]}}"#,
        r#"{"adjustment":{"id":"expose","values":[0.65,-0.001,1.18]}}"#,
    ] {
        doc.active_mut().metadata.insert(effect::OLD_ROW.into(), recipe.into());
        gpu.curve = Some(pages(doc.active_layer()));
        let capture = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        check_words(&capture, &doc, Blend::Normal);
        for cx in 0..2 {
            let gold = flatten_tile(&doc, [cx, 0], false);
            let first = cx as usize * tiles::PIXELS;
            for (i, pixel) in gold.iter().enumerate() {
                assert_eq!(capture.words[first + i], *pixel, "page {cx} pixel {i}");
            }
        }
        assert!(capture.stats.uploaded_tiles >= 4);
        let still = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        assert_eq!(still.stats.upload_bytes, 0);
        assert_eq!(still.stats.composited_tiles, 0);
    }
    // A normal clipped layer after the two-record adjustment exercises the
    // addressing even for the transparent pixels that skip that adjustment.
    let mut paint = Layer::empty(3, "ink");
    paint.clip = true;
    paint.pixels = doc.layers[1].pixels.clone();
    doc.layers.push(paint);
    check_words(&gpu.draw(&doc, VIEW, Rect::EVERYTHING), &doc, Blend::Normal);
    for l in &mut doc.layers { l.parent = Some(4); }
    let mut group = Layer::empty(4, "isolate");
    group.group = true;
    group.opacity = 42671;
    doc.layers.push(group);
    check_words(&gpu.draw(&doc, VIEW, Rect::EVERYTHING), &doc, Blend::Normal);
}

#[test]
#[ignore = "requires a Vulkan or DX12 adapter"]
fn four_channel_curves_are_exact_and_masking_returns_to_cpu() {
    use mousedraw_canvas::{Tile, effect};
    let mut gpu = pollster::block_on(Gpu::new());
    let mut doc = stack();
    let mut l = Layer::empty(2, "RGBA");
    let identity = r#"[{"input":0,"output":0},{"input":255,"output":255}]"#;
    let json = format!(r#"{{"adjustment":{{"id":"curves","curves":[{identity},{identity},{identity},{identity}]}}}}"#);
    l.metadata.insert(effect::OLD_ROW.into(), json.into());
    let mut a = (*effect::compiled(&l).unwrap().settings).clone();
    a.alpha_curve = a.curves[0].clone();
    a.alpha_curve[0].output = 477;
    a.alpha_curve[1].output = 39017;
    a.curves[2][0].output = 2111;
    effect::set_adjustment(&mut l, &a).unwrap();
    let program = effect::compiled(&l).unwrap();
    gpu.curve = Some(Arc::new(std::array::from_fn(|page| {
        let words = (0..tiles::PIXELS).map(|i| {
            let n = (page * tiles::PIXELS + i) as u16;
            program.apply([n, n, n, n.max(1)], 0, 0)
        }).collect();
        Arc::new(Tile::from_pixels(words).unwrap())
    })));
    doc.layers[1] = l;
    for offset in [0, 32768] {
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                let n = (offset + y * WIDTH + x) as u16;
                doc.layers[0].pixels.row_mut(x, y, WIDTH)[0] = [n, !n, n.rotate_left(5), n];
            }
        }
        let capture = gpu.draw(&doc, VIEW, Rect::EVERYTHING);
        for cx in 0..2 {
            let gold = flatten_tile(&doc, [cx, 0], false);
            let first = cx as usize * tiles::PIXELS;
            for (i, pixel) in gold.iter().enumerate() {
                assert_eq!(capture.words[first+i], *pixel, "alpha page {cx} pixel {i}");
            }
        }
    }
    let mut provider = TestChannelSource(gpu.curve.clone().unwrap());
    doc.active_mut().mask = Some(Tiles::default());
    assert!(Scene::plan_with_channels(&doc, VIEW, Rect::EVERYTHING, 1., false, Some(&mut provider)).is_err());
}
