use std::sync::atomic::{AtomicUsize, Ordering};

use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources, CallbackTrait, Renderer, ScreenDescriptor};
use wgpu::{
    BindGroup, BindGroupLayout, Buffer, BufferUsages, CommandBuffer, CommandEncoder, Device, Queue,
    RenderPass, RenderPipeline, TextureFormat, TextureView,
};

use crate::geometry::{Path, Point, Segment};

const WGSL: &str = include_str!("preview.wgsl");
const MASK: TextureFormat = TextureFormat::R8Unorm;
const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
    wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct Params {
    bounds: [f32; 4],
    rgba: [f32; 4],
    style: [f32; 4],
    confirmed: [f32; 4],
    edges: [[f32; 4]; 4],
}

fn confirmed_cap(point: Option<Point>, ppp: f32) -> [f32; 4] {
    match point {
        Some(p) if p.valid() && p.radius > 0.0 && p.opacity > 0.0 => {
            [p.x * ppp, p.y * ppp, p.radius * ppp, p.opacity.min(1.0)]
        }
        _ => [0.0; 4],
    }
}

struct Pipelines {
    uniform: BindGroupLayout,
    texture: BindGroupLayout,
    direct: RenderPipeline,
    mask: RenderPipeline,
    cover: RenderPipeline,
    srgb: bool,
}

struct Resources {
    pipelines: Pipelines,
    slots: Vec<Slot>,
    used: usize,
}

/// Install on a single-sample egui renderer using the renderer's output format.
/// Recreate the resources when the wgpu device is replaced.
pub fn install(renderer: &mut Renderer, device: &Device, format: TextureFormat) {
    crate::dabs::install(renderer, device, format);
    let pipelines = Pipelines::new(device, format);
    renderer.callback_resources.insert(Resources {
        pipelines,
        slots: Vec::new(),
        used: 0,
    });
}

/// Free temporary buffers and coverage textures between frames, e.g. in
/// response to memory pressure. This does not discard the compiled pipelines.
pub fn trim(renderer: &mut Renderer) {
    crate::dabs::trim(renderer);
    if let Some(resources) = renderer.callback_resources.get_mut::<Resources>() {
        resources.slots.clear();
        resources.used = 0;
    }
}

impl Pipelines {
    fn new(device: &Device, format: TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Brush preview"),
            source: wgpu::ShaderSource::Wgsl(WGSL.into()),
        });
        let uniform = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Brush parameters"),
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
        let texture = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Brush coverage"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let vertex_buffers = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Segment>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRIBUTES,
        }];
        let make = |vertex: &str,
                    fragment: &str,
                    layouts: &[&BindGroupLayout],
                    output: TextureFormat,
                    blend: wgpu::BlendState| {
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
                    buffers: if vertex == "vs_sweep" {
                        &vertex_buffers
                    } else {
                        &[]
                    },
                    compilation_options: Default::default(),
                },
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                depth_stencil: None,
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fragment),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: output,
                        blend: Some(blend),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                multiview: None,
                cache: None,
            })
        };
        let over = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;
        let max = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Max,
        };
        let direct = make("vs_sweep", "fs_direct", &[&uniform], format, over);
        let mask = make(
            "vs_sweep",
            "fs_mask",
            &[&uniform],
            MASK,
            wgpu::BlendState {
                color: max,
                alpha: max,
            },
        );
        let cover = make("vs_cover", "fs_cover", &[&uniform, &texture], format, over);
        Self {
            uniform,
            texture,
            direct,
            mask,
            cover,
            srgb: format.is_srgb(),
        }
    }
}

struct Mask {
    size: [u32; 2],
    view: TextureView,
    bind: BindGroup,
}

impl Mask {
    fn new(device: &Device, layout: &BindGroupLayout, size: [u32; 2]) -> Self {
        let maximum = device.limits().max_texture_dimension_2d;
        let size = size.map(|dimension| dimension.next_multiple_of(64).min(maximum));
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Stroke-local coverage"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: MASK,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Active stroke coverage"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        Self { size, view, bind }
    }

    fn fits(&self, [width, height]: [u32; 2]) -> bool {
        // Avoid clearing a formerly large mask every time a small dab arrives.
        self.size[0] >= width
            && self.size[1] >= height
            && u64::from(self.size[0]) * u64::from(self.size[1])
                <= (4 * u64::from(width) * u64::from(height)).max(65_536)
    }
}

fn instances(device: &Device, bytes: u64) -> Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("Unconfirmed brush segments"),
        size: bytes
            .max(1024)
            .next_power_of_two()
            .min(device.limits().max_buffer_size),
        usage: BufferUsages::VERTEX | BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

// Distinct callbacks may be prepared before any are painted. Each gets its
// own buffers to prevent later queue writes from changing earlier strokes.
struct Slot {
    uniform: Buffer,
    bind: BindGroup,
    vertices: Buffer,
    mask: Option<Mask>,
}

impl Slot {
    fn new(device: &Device, layout: &BindGroupLayout, bytes: u64) -> Self {
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Brush preview parameters"),
            size: size_of::<Params>() as u64,
            usage: BufferUsages::UNIFORM | BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("Brush preview parameters"),
            layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            }],
        });
        Self {
            uniform,
            bind,
            vertices: instances(device, bytes),
            mask: None,
        }
    }

    fn mask_pass(
        &mut self,
        device: &Device,
        pipelines: &Pipelines,
        encoder: &mut CommandEncoder,
        size: [u32; 2],
        count: u32,
    ) {
        if self.mask.as_ref().is_none_or(|mask| !mask.fits(size)) {
            self.mask = Some(Mask::new(device, &pipelines.texture, size));
        }
        let mask = self.mask.as_ref().expect("mask prepared above");
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Stroke union"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &mask.view,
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
        pass.set_viewport(0.0, 0.0, size[0] as f32, size[1] as f32, 0.0, 1.0);
        pass.set_scissor_rect(0, 0, size[0], size[1]);
        pass.set_pipeline(&pipelines.mask);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.draw(0..4, 0..count);
    }
}

pub(crate) struct Stroke {
    #[cfg(feature="diagnostics")]
    evidence:Option<crate::diagnostics::Mark>,
    path: Path,
    color: [u8; 4],
    hardness: f32,
    confirmed: Option<Point>,
    slot: AtomicUsize,
}

impl Stroke {
    pub fn new(path: Path, color: [u8; 4], hardness: f32, confirmed: Option<Point>) -> Self {
        let hardness = if hardness.is_finite() {
            hardness.clamp(0.0, 1.0)
        } else {
            1.0
        };
        Self {
            path,
            #[cfg(feature="diagnostics")]
            evidence:crate::diagnostics::capture(),
            color,
            hardness,
            confirmed,
            slot: AtomicUsize::new(usize::MAX),
        }
    }
}

impl CallbackTrait for Stroke {
    fn prepare(
        &self,
        device: &Device,
        queue: &Queue,
        screen: &ScreenDescriptor,
        encoder: &mut CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        self.slot.store(usize::MAX, Ordering::Relaxed);
        let Some(state) = resources.get_mut::<Resources>() else {
            return Vec::new();
        };
        let ppp = screen.pixels_per_point;
        let viewport = PaintCallbackInfo {
            viewport: self.path.area,
            clip_rect: self.path.area,
            pixels_per_point: ppp,
            screen_size_px: screen.size_in_pixels,
        }
        .viewport_in_pixels();
        let size = [viewport.width_px as u32, viewport.height_px as u32];
        let instances: &[u8] = bytemuck::cast_slice(&self.path.segments);
        let bytes = instances.len() as u64;
        let limits = device.limits();
        if size.contains(&0)
            || size
                .into_iter()
                .any(|n| n > limits.max_texture_dimension_2d)
            || bytes > limits.max_buffer_size
        {
            return Vec::new();
        }
        let index = state.used;
        state.used += 1;
        let pipelines = &state.pipelines;
        if index == state.slots.len() {
            state
                .slots
                .push(Slot::new(device, &pipelines.uniform, bytes));
        }
        let slot = &mut state.slots[index];
        let params = Params {
            bounds: [
                viewport.left_px as f32,
                viewport.top_px as f32,
                size[0] as f32,
                size[1] as f32,
            ],
            rgba: self.color.map(|v| f32::from(v) / 255.0),
            style: [
                ppp,
                self.hardness,
                if pipelines.srgb { 1.0 } else { 0.0 },
                0.0,
            ],
            confirmed: confirmed_cap(self.confirmed, ppp),
            edges: self.path.clip.map(|[x, y, c, _]| {
                if x == 0.0 && y == 0.0 {
                    [0.0, 0.0, 1.0, 0.0]
                } else {
                    [x, y, c * ppp, 0.0]
                }
            }),
        };
        if slot.vertices.size() < bytes {
            slot.vertices = self::instances(device, bytes);
        }
        queue.write_buffer(&slot.uniform, 0, bytemuck::bytes_of(&params));
        queue.write_buffer(&slot.vertices, 0, instances);
        let count = self.path.segments.len() as u32;
        if count > 1 {
            slot.mask_pass(device, pipelines, encoder, size, count);
        } else if slot
            .mask
            .as_ref()
            .is_some_and(|mask| mask.size[0] * mask.size[1] > 1_048_576)
        {
            slot.mask = None;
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
        // egui finishes all prepare calls before the first finish_prepare.
        if let Some(state) = resources.get_mut::<Resources>()
            && state.used > 0
        {
            state.slots.truncate(state.used);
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
        let Some(state) = resources.get::<Resources>() else {
            return;
        };
        let Some(slot) = state.slots.get(self.slot.load(Ordering::Relaxed)) else {
            return;
        };
        if self.path.segments.len() == 1 {
            pass.set_pipeline(&state.pipelines.direct);
            pass.set_bind_group(0, &slot.bind, &[]);
            pass.set_vertex_buffer(0, slot.vertices.slice(..));
        } else if let Some(mask) = &slot.mask {
            pass.set_pipeline(&state.pipelines.cover);
            pass.set_bind_group(0, &slot.bind, &[]);
            pass.set_bind_group(1, &mask.bind, &[]);
        } else {
            return;
        }
        pass.draw(0..4, 0..1);
        #[cfg(feature="diagnostics")]
        if let Some(mark)=&self.evidence{mark.encoded();}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn confirmed_cap_uses_physical_coordinates_and_keeps_fractional_opacity() {
        let p = Point {
            x: 5.5,
            y: 4.0,
            radius: 3.25,
            opacity: 0.25,
        };
        assert_eq!(confirmed_cap(Some(p), 2.0), [11.0, 8.0, 6.5, 0.25]);
        assert_eq!(confirmed_cap(None, 2.0), [0.0; 4]);
        assert_eq!(
            confirmed_cap(Some(Point { y: f32::NAN, ..p }), 2.0),
            [0.0; 4]
        );
        // Reference compositing identity for soft, hard and fully opaque tips.
        for old in [0.0_f32, 0.125, 0.5, 0.97, 1.0] {
            for goal in [0.0_f32, 0.125, 0.5, 0.75, 1.0] {
                let extra = (goal - old).max(0.0) / (1.0 - old).max(1.0e-7);
                let union = extra + (1.0 - extra) * old;
                assert!((union - old.max(goal)).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn wgsl_and_host_layouts_are_valid() {
        let module = naga::front::wgsl::parse_str(WGSL)
            .unwrap_or_else(|err| panic!("{}", err.emit_to_string(WGSL)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
        assert_eq!(module.entry_points.len(), 5);
        assert_eq!(size_of::<Segment>(), 32);
        let params = module.types.iter().find_map(|(_, ty)| {
            if ty.name.as_deref() == Some("Params")
                && let naga::TypeInner::Struct { span, .. } = &ty.inner
            {
                Some(*span)
            } else {
                None
            }
        });
        assert_eq!(params, Some(size_of::<Params>() as u32));
    }
}
