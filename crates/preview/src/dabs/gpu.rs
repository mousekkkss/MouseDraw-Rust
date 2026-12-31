use super::surface::{Backdrop, CONTINUOUS, DRAG, MAX_DISCS};
use super::{Feedback, Instance, Run, planes::Cache};
use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources, CallbackTrait, Renderer, ScreenDescriptor};
use std::ops::Range;
use std::sync::atomic::Ordering;
use wgpu::{
    BindGroup, BindGroupLayout, Buffer, BufferUsages, CommandBuffer, CommandEncoder, Device, Queue,
    RenderPass, RenderPipeline, TextureFormat, TextureView,
};

const SHADER: &str = concat!(
    include_str!("../../../composite-gpu/src/blend.wgsl"),
    "\n",
    include_str!("impressions.wgsl"),
    "\n",
    include_str!("liquid.wgsl")
);
const DEPOSIT: TextureFormat = TextureFormat::Rgba16Float;
const LIMIT: TextureFormat = TextureFormat::R16Float;
const ATTRIBUTES: [wgpu::VertexAttribute; 7] = wgpu::vertex_attr_array![
    0=>Float32x4, 1=>Float32x4, 2=>Float32x4,
    3=>Float32x4, 4=>Float32x4, 5=>Float32x4, 6=>Float32x4
];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    viewport: [f32; 4],
    basis: [f32; 4],
    document: [f32; 4],
    style: [f32; 4],
    pattern: [f32; 4],
    flags: [u32; 4],
    mask: [f32; 4],
    crop: [f32; 4],
    base: [f32; 4],
    effect: [u32; 4],
    reduction: [u32; 4],
}

struct Programs {
    uniform: BindGroupLayout,
    material: BindGroupLayout,
    samples: BindGroupLayout,
    backdrop: BindGroupLayout,
    deposit: RenderPipeline,
    envelope: RenderPipeline,
    peak: RenderPipeline,
    drag: RenderPipeline,
    liquid: RenderPipeline,
    present: RenderPipeline,
    srgb: bool,
}

struct State {
    programs: Programs,
    cache: Cache,
    slots: Vec<Slot>,
    used: usize,
}

pub(crate) fn install(renderer: &mut Renderer, device: &Device, format: TextureFormat) {
    renderer.callback_resources.insert(State {
        programs: Programs::new(device, format),
        slots: Vec::new(),
        cache: Cache::default(),
        used: 0,
    });
}

pub(crate) fn trim(renderer: &mut Renderer) {
    if let Some(state) = renderer.callback_resources.get_mut::<State>() {
        state.cache = Cache::default();
        state.slots.clear();
        state.used = 0;
    }
}

/// Bound the inactive GPU material cache between frames. This does not
/// resample an active tip or change the preview or document pixels.
pub fn set_material_budget(renderer: &mut Renderer, bytes: Option<usize>, painting: bool) {
    if let Some(state) = renderer.callback_resources.get_mut::<State>() {
        state.cache.set_budget(bytes, painting);
    }
}

impl Programs {
    fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Sampled brush heads"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Document transform and brush limits"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: wgpu::BufferSize::new(size_of::<Params>() as u64),
                },
                count: None,
            }],
        });
        let textures = |bindings: Range<u32>, floats: u32| {
            let entries: Vec<_> = bindings
                .map(|binding| wgpu::BindGroupLayoutEntry {
                    binding,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: if binding < floats {
                            wgpu::TextureSampleType::Uint
                        } else {
                            wgpu::TextureSampleType::Float { filterable: false }
                        },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                })
                .collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("Brush image inputs"),
                entries: &entries,
            })
        };
        let material = textures(0..3, 3);
        let samples = textures(3..7, 3);
        let backdrop = textures(0..5, 3);
        let attributes = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Instance>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        }];
        let pipeline = |vertex: &str,
                        fragment: &str,
                        layouts: &[&BindGroupLayout],
                        output,
                        instances,
                        blend| {
            let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(fragment),
                bind_group_layouts: layouts,
                push_constant_ranges: &[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fragment),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vertex),
                    compilation_options: Default::default(),
                    buffers: if instances { &attributes } else { &[] },
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: output,
                        blend,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
        };
        let over = Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING);
        let maximum = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let union = Some(wgpu::BlendState {
            color: maximum,
            alpha: maximum,
        });
        let deposit = pipeline(
            "vs_dab",
            "fs_dab",
            &[&uniform, &material],
            DEPOSIT,
            true,
            over,
        );
        let envelope = pipeline(
            "vs_dab",
            "fs_dab",
            &[&uniform, &material],
            DEPOSIT,
            true,
            union,
        );
        let peak = pipeline(
            "vs_dab",
            "fs_peak",
            &[&uniform, &material],
            LIMIT,
            true,
            union,
        );
        let present = pipeline(
            "vs_present",
            "fs_present",
            &[&uniform, &samples],
            format,
            false,
            over,
        );
        let drag = pipeline(
            "vs_dab",
            "fs_drag",
            &[&uniform, &material, &backdrop],
            DEPOSIT,
            true,
            None,
        );
        let liquid = pipeline(
            "vs_present",
            "fs_liquid",
            &[&uniform, &samples, &backdrop],
            format,
            false,
            over,
        );
        Self {
            uniform,
            material,
            samples,
            backdrop,
            deposit,
            present,
            envelope,
            peak,
            drag,
            liquid,
            srgb: format.is_srgb(),
        }
    }
}

fn extent([w, h]: [u32; 2]) -> [u32; 2] {
    // A huge queued stroke uses a bounded preview. The worker still writes
    // every full-resolution document pixel. Small crops remain 1:1.
    const PIXELS: f64 = 2_097_152.;
    let ratio = (PIXELS / (f64::from(w) * f64::from(h))).sqrt().min(1.);
    [w, h].map(|v| (f64::from(v) * ratio).floor().max(1.) as u32)
}

struct Deposit {
    allocated: [u32; 2],
    texture: wgpu::Texture,
    pending: TextureView,
    confirmed: Option<TextureView>,
    peak: Option<TextureView>,
    prior_peak: Option<TextureView>,
    bind: BindGroup,
}

impl Deposit {
    fn new(device: &Device, layout: &BindGroupLayout, size: [u32; 2], history: bool, dynamic: bool) -> Self {
        let max = device.limits().max_texture_dimension_2d;
        let allocated = size.map(|v| v.next_multiple_of(32).min(max));
        let create = |format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Flow deposit"),
                size: wgpu::Extent3d {
                    width: allocated[0],
                    height: allocated[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            })
        };
        let texture = create(DEPOSIT);
        let pending = texture.create_view(&Default::default());
        let confirmed = history.then(|| create(DEPOSIT).create_view(&Default::default()));
        let peak = dynamic.then(|| create(LIMIT).create_view(&Default::default()));
        let prior_peak = (history && dynamic).then(|| create(LIMIT).create_view(&Default::default()));
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Visible and pending deposits"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&pending),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(
                        confirmed.as_ref().unwrap_or(&pending),
                    ),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(peak.as_ref().unwrap_or(&pending)),
                },
                wgpu::BindGroupEntry {
                    binding: 6,
                    resource: wgpu::BindingResource::TextureView(prior_peak.as_ref().unwrap_or(&pending)),
                },
            ],
        });
        Self {
            allocated,
            texture,
            pending,
            confirmed,
            peak,
            prior_peak,
            bind,
        }
    }

    fn fits(&self, [w, h]: [u32; 2], history: bool, dynamic: bool) -> bool {
        let [a, b] = self.allocated;
        w <= a
            && h <= b
            && (a * b) <= (w * h * 4).max(16384)
            && (!history || self.confirmed.is_some())
            && (!dynamic || (self.peak.is_some() && (!history || self.prior_peak.is_some())))
    }
}

struct Source {
    allocated: [u32; 2],
    active: wgpu::Texture,
    lower: wgpu::Texture,
    origin: Option<wgpu::Texture>,
    previous: wgpu::Texture,
    previous_view: TextureView,
    discs: wgpu::Texture,
    bind: BindGroup,
}

impl Source {
    fn new(device: &Device, layout: &BindGroupLayout, s: &Backdrop) -> Self {
        let allocated = [s.crop[2], s.crop[3]].map(|n| n.next_multiple_of(32));
        let create = |format, attachment| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some("Read-only ink crop"),
                size: wgpu::Extent3d {
                    width: allocated[0],
                    height: allocated[1],
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_DST
                    | attachment,
                view_formats: &[],
            })
        };
        let active = create(TextureFormat::Rgba16Uint, wgpu::TextureUsages::empty());
        let lower = create(TextureFormat::Rgba16Uint, wgpu::TextureUsages::empty());
        let origin=(!s.origin.is_empty()).then(||create(TextureFormat::Rgba16Uint,wgpu::TextureUsages::empty()));
        let origin_view=origin.as_ref().map(|tex|tex.create_view(&Default::default()));
        let previous = create(DEPOSIT, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let active_view = active.create_view(&Default::default());
        let lower_view = lower.create_view(&Default::default());
        let previous_view = previous.create_view(&Default::default());
        // Unfiltered float texels work even on adapters without storage
        // buffers in the fragment stage. At most 16 KiB per active preview.
        let discs = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Soft smudge contacts"),
            size: wgpu::Extent3d {
                width: MAX_DISCS as u32, height: 1, depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TextureFormat::Rgba32Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let disc_view = discs.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Active, lower and previous drag"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&active_view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&lower_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(origin_view.as_ref().unwrap_or(&active_view)),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&previous_view),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&disc_view),
                },
            ],
        });
        Self {
            allocated,
            active,
            lower,
            origin,
            previous,
            previous_view,
            discs,
            bind,
        }
    }

    fn fits(&self, s: &Backdrop) -> bool {
        let [_, _, w, h] = s.crop;
        let [a, b] = self.allocated;
        a >= w && b >= h && (a * b) <= (4 * w * h).max(16384)
            && (s.origin.is_empty() || self.origin.is_some())
    }

    fn upload(&self, queue: &Queue, s: &Backdrop, discs: &[[f32; 4]]) {
        if !discs.is_empty() {
            queue.write_texture(
                self.discs.as_image_copy(),
                bytemuck::cast_slice(discs),
                wgpu::TexelCopyBufferLayout::default(),
                wgpu::Extent3d {
                    width: discs.len() as u32, height: 1, depth_or_array_layers: 1,
                },
            );
        }
        let [_, _, width, height] = s.crop;
        for (texture, data) in [(&self.active, &s.active), (&self.lower, &s.below)]
            .into_iter().chain(self.origin.as_ref().map(|tex|(tex,&s.origin))) {
            if data.is_empty() {
                continue;
            }
            queue.write_texture(
                texture.as_image_copy(),
                bytemuck::cast_slice(data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(width * 8),
                    rows_per_image: Some(height),
                },
                wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
            );
        }
    }
}

fn instances(device: &Device, bytes: u64) -> Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Dab instances"),
        size: bytes
            .max(1024)
            .next_power_of_two()
            .min(device.limits().max_buffer_size),
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

// Tiny exact shadows, scoped to a single GPU allocation. The pending prefix
// often stays identical while a busy painting worker catches up. A changed
// transform can also reuse the same instance stream. No hashes or retained
// pixel planes. Oversized streams invalidate the shadow before writing.
#[derive(Default)]
struct Upload {
    sent: Vec<u8>,
}

impl Upload {
    fn update(&mut self, bytes: &[u8]) -> Option<usize> {
        if bytes.len() > 32 * 1024 {
            self.sent.clear();
            return Some(0);
        }
        if self.sent == bytes { return None; }
        let offset = if !self.sent.is_empty() && bytes.starts_with(&self.sent) {
            self.sent.len()
        } else { 0 };
        self.sent.truncate(offset);
        self.sent.extend_from_slice(&bytes[offset..]);
        Some(offset)
    }
}

struct Slot {
    params_sent: Upload,
    vertices_sent: Upload,
    uniform: Buffer,
    bind: BindGroup,
    vertices: Buffer,
    paint: Deposit,
    source: Option<Source>,
}

impl Slot {
    fn new(
        device: &Device,
        programs: &Programs,
        bytes: u64,
        size: [u32; 2],
        history: bool,
        dynamic: bool,
    ) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Dab transform"),
            size: size_of::<Params>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Dab transform"),
            layout: &programs.uniform,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        let paint = Deposit::new(device, &programs.samples, size, history, dynamic);
        Self {
            uniform,
            bind,
            params_sent: Upload::default(),
            vertices_sent: Upload::default(),
            vertices: instances(device, bytes),
            paint,
            source: None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render(
        &self,
        encoder: &mut CommandEncoder,
        program: &RenderPipeline,
        target: &TextureView,
        size: [u32; 2],
        groups: &[BindGroup],
        runs: &[Run],
        range: Range<u32>,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Accumulate impression flow"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: target,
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
        pass.set_viewport(0., 0., size[0] as f32, size[1] as f32, 0., 1.);
        pass.set_scissor_rect(0, 0, size[0], size[1]);
        pass.set_pipeline(program);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        for run in runs {
            let start = run.range.start.max(range.start);
            let end = run.range.end.min(range.end);
            if start >= end {
                continue;
            }
            pass.set_bind_group(1, &groups[run.material], &[]);
            pass.draw(0..4, start..end);
        }
    }
}

impl Slot {
    fn drag(
        &self,
        encoder: &mut CommandEncoder,
        program: &RenderPipeline,
        groups: &[BindGroup],
        feedback: &Feedback,
        s: &Backdrop,
    ) {
        let Some(source) = &self.source else {
            return;
        };
        let [_, _, w, h] = s.crop;
        // Both buffers are signed changes, so their initial value is zero.
        // Use render-pass clears rather than requiring CLEAR_TEXTURE.
        for view in [&source.previous_view, &self.paint.pending] {
            let _clear = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Reset smudge delta"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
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
        }
        for run in &feedback.batch.runs {
            for index in run.range.clone() {
                let mark = &feedback.batch.instances[index as usize];
                let [x, y, width, height] = s.copy_rect(mark, feedback.map.step);
                if width == 0 || height == 0 {
                    continue;
                }
                {
                    let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: Some("Transport active pigment"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: &self.paint.pending,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Load,
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        depth_stencil_attachment: None,
                        occlusion_query_set: None,
                        timestamp_writes: None,
                    });
                    pass.set_viewport(0., 0., w as f32, h as f32, 0., 1.);
                    pass.set_scissor_rect(x, y, width, height);
                    pass.set_pipeline(program);
                    pass.set_bind_group(0, &self.bind, &[]);
                    pass.set_bind_group(1, &groups[run.material], &[]);
                    pass.set_bind_group(2, &source.bind, &[]);
                    pass.set_vertex_buffer(0, self.vertices.slice(..));
                    pass.draw(0..4, index..index + 1);
                }
                if index + 1 < feedback.split {
                    let origin = wgpu::Origin3d { x, y, z: 0 };
                    let mut src = self.paint.texture.as_image_copy();
                    let mut dst = source.previous.as_image_copy();
                    src.origin = origin;
                    dst.origin = origin;
                    encoder.copy_texture_to_texture(
                        src,
                        dst,
                        wgpu::Extent3d {
                            width,
                            height,
                            depth_or_array_layers: 1,
                        },
                    );
                }
            }
        }
    }
}

impl CallbackTrait for Feedback {
    fn prepare(
        &self,
        device: &Device,
        queue: &Queue,
        screen: &ScreenDescriptor,
        encoder: &mut CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        self.slot.store(usize::MAX, Ordering::Relaxed);
        let Some(state) = resources.get_mut::<State>() else {
            return Vec::new();
        };
        let ppp = screen.pixels_per_point;
        let vp = PaintCallbackInfo {
            viewport: self.area,
            clip_rect: self.area,
            pixels_per_point: ppp,
            screen_size_px: screen.size_in_pixels,
        }
        .viewport_in_pixels();
        let dimensions = [vp.width_px as u32, vp.height_px as u32];
        let bytes: &[u8] = bytemuck::cast_slice(&self.batch.instances);
        let len = bytes.len() as u64;
        let count = self.batch.instances.len() as u32;
        let history = count > self.split;
        let limits = device.limits();
        if len > limits.max_buffer_size
            || dimensions.contains(&0)
            || dimensions
                .iter()
                .any(|&v| v > limits.max_texture_dimension_2d)
        {
            return Vec::new();
        }
        let substrate = self.substrate.as_ref();
        let size = match substrate {
            Some(s) => [s.crop[2], s.crop[3]],
            _ => extent(dimensions),
        };
        let programs = &state.programs;
        let index = state.used;
        if index == 0 {
            state.cache.begin_frame();
        }
        state.used += 1;
        if index == state.slots.len() {
            state
                .slots
                .push(Slot::new(device, programs, len, size, history, self.dynamic));
        }
        let slot = &mut state.slots[index];
        if slot.vertices.size() < len {
            slot.vertices = instances(device, len);
            slot.vertices_sent.sent.clear();
        }
        if !slot.paint.fits(size, history, self.dynamic) {
            slot.paint = Deposit::new(device, &programs.samples, size, history, self.dynamic);
        }
        let left = vp.left_px as f32;
        let top = vp.top_px as f32;
        let x = self.map.x * ppp;
        let y = self.map.y * ppp;
        let params = Params {
            viewport: [left, top, dimensions[0] as f32, dimensions[1] as f32],
            basis: [x.x, x.y, y.x, y.y],
            document: [
                self.map.origin.x * ppp - left,
                self.map.origin.y * ppp - top,
                self.map.size.x,
                self.map.size.y,
            ],
            style: [substrate.map_or(self.map.step, |s| s.stride as f32), self.cap, self.dual, self.grain],
            pattern: self.paper,
            flags: [
                self.seed,
                self.dual_mode,
                u32::from(programs.srgb),
                u32::from(history),
            ],
            mask: [
                size[0] as f32,
                size[1] as f32,
                x.length().min(y.length()),
                if self.dynamic { 1. } else { 0. },
            ],
            crop: substrate.map_or([0.; 4], |s| s.crop.map(|v| v as f32)),
            base: substrate.map_or([0.; 4], |s| s.base),
            effect: substrate.map_or([0,0,0,self.contact_flags],
                |s| [s.mode, s.bits, s.stride,self.contact_flags]),
            reduction: [self.map.block, 0, 0, 0],
        };
        let header = bytemuck::bytes_of(&params);
        if slot.params_sent.update(header).is_some() {
            queue.write_buffer(&slot.uniform, 0, header);
        }
        if let Some(offset) = slot.vertices_sent.update(bytes) {
            queue.write_buffer(&slot.vertices, offset as u64, &bytes[offset..]);
        }
        let groups: Vec<_> = self
            .batch
            .materials
            .iter()
            .map(|material| {
                state
                    .cache
                    .bind(device, queue, &programs.material, material)
            })
            .collect();
        if let Some(s) = substrate {
            if slot.source.as_ref().is_none_or(|gpu| !gpu.fits(s)) {
                slot.source = Some(Source::new(device, &programs.backdrop, s));
            }
            if let Some(source) = &slot.source {
                source.upload(queue, s, &self.batch.discs);
            }
        }
        if let Some(s) = substrate.filter(|s| s.mode == DRAG) {
            slot.drag(encoder, &programs.drag, &groups, self, s);
        } else {
            let program = if substrate.is_some_and(|s| s.mode == CONTINUOUS) {
                &programs.envelope
            } else {
                &programs.deposit
            };
            slot.render(
                encoder,
                program,
                &slot.paint.pending,
                size,
                &groups,
                &self.batch.runs,
                0..self.split,
            );
            if history && let Some(view) = &slot.paint.confirmed {
                slot.render(
                    encoder,
                    program,
                    view,
                    size,
                    &groups,
                    &self.batch.runs,
                    self.split..count,
                );
            }
            if self.dynamic {
                if let Some(view) = &slot.paint.peak {
                    slot.render(encoder, &programs.peak, view, size, &groups, &self.batch.runs, 0..self.split);
                }
                if history && let Some(view) = &slot.paint.prior_peak {
                    slot.render(encoder, &programs.peak, view, size, &groups, &self.batch.runs, self.split..count);
                }
            }
        }
        self.slot.store(index, Ordering::Relaxed);
        Vec::new()
    }

    fn finish_prepare(
        &self,
        _: &Device,
        _: &Queue,
        _: &mut CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        if let Some(state) = resources.get_mut::<State>()
            && state.used > 0
        {
            state.slots.truncate(state.used);
            state.cache.end_frame();
            state.used = 0;
        }
        Vec::new()
    }

    fn paint(
        &self,
        _: PaintCallbackInfo,
        pass: &mut RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(state) = resources.get::<State>() else {
            return;
        };
        let Some(slot) = state.slots.get(self.slot.load(Ordering::Relaxed)) else {
            return;
        };
        if self.substrate.is_some() {
            let Some(source) = &slot.source else {
                return;
            };
            pass.set_pipeline(&state.programs.liquid);
            pass.set_bind_group(2, &source.bind, &[]);
        } else {
            pass.set_pipeline(&state.programs.present);
        }
        pass.set_bind_group(0, &slot.bind, &[]);
        pass.set_bind_group(1, &slot.paint.bind, &[]);
        pass.draw(0..4, 0..1);
        #[cfg(feature="diagnostics")]
        if let Some(mark)=&self.evidence{mark.encoded();}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_frame_skips_unchanged_bytes_and_dab_growth_only_writes_the_suffix() {
        let mut shadow = Upload::default();
        let mut gpu = Vec::new();
        for (count, value, expected) in [
            (5, 1, Some(0)), (5, 1, None), (7, 1, Some(560)), (5, 1, Some(0)),
            (8, 2, Some(0)), (700, 2, Some(0)), (8, 2, Some(0)), (8, 2, None),
        ] {
            let next = vec![value; count * size_of::<Instance>()];
            let offset = shadow.update(&next);
            assert_eq!(offset, expected);
            if let Some(start) = offset {
                gpu.resize(next.len(), 0);
                gpu[start..].copy_from_slice(&next[start..]);
            }
            assert_eq!(gpu, next);
            assert!(shadow.sent.len() <= 32 * 1024);
        }
    }

    #[test]
    fn impressions_validate_and_uniform_layout_matches_wgsl() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
        let span = module.types.iter().find_map(|(_, ty)| {
            if ty.name.as_deref() == Some("Params")
                && let naga::TypeInner::Struct { span, .. } = &ty.inner
            {
                Some(*span)
            } else {
                None
            }
        });
        assert_eq!(span, Some(size_of::<Params>() as u32));
        assert_eq!(size_of::<Instance>(), 112);
        assert_eq!(module.entry_points.len(), 7);
    }

    #[test]
    fn cost_is_bounded_for_fullscreen_pending_strokes() {
        assert_eq!(extent([128, 96]), [128, 96]);
        let [w, h] = extent([7680, 4320]);
        assert!(w * h <= 2_097_152);
    }
}
