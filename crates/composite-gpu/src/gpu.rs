use crate::{
    Stats,
    cache::{Job, OutputCache, SourceCache},
    scene::{MAX_PAGES, PAGE, RAW_CAPACITY, RAW_PER_PAGE, Scene},
};
use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources, CallbackTrait, Renderer, ScreenDescriptor};
use mousedraw_canvas::{Coord, EDGE};
use std::sync::atomic::Ordering;
use wgpu::{
    BindGroup, BindGroupLayout, Buffer, CommandBuffer, CommandEncoder, Device, Queue, RenderPass,
    RenderPipeline, Texture, TextureFormat, TextureUsages, TextureView,
};

mod coverage;

#[cfg(test)]
thread_local! {
    static FORCE_FULL: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static USE_RASTER: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static DIRECT_TILES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

const SHADER: &str = concat!(
    include_str!("blend.wgsl"),
    "\n",
    include_str!("composite.wgsl"),
    "\n",
    include_str!("groups.wgsl"),
    "\n",
    include_str!("present.wgsl")
);
const RGBA: TextureFormat = TextureFormat::Rgba16Uint;
const ATTRS: [wgpu::VertexAttribute; 3] = wgpu::vertex_attr_array![
    0=>Uint32x4,1=>Uint32x4,2=>Uint32x2
];

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Quad {
    stack: [u32; 4],
    place: [u32; 4],
    size: Coord,
}

#[derive(Clone, Copy, Pod, Zeroable)]
#[repr(C)]
struct Projection {
    origin_x: [f32; 4],
    y_scale: [f32; 4],
    shape: [u32; 4],
    paper: [f32; 4],
}

struct Programs {
    unproofed: TextureView,
    trilinear: wgpu::Sampler,
    blend: RenderPipeline,
    grouped: RenderPipeline,
    grouped_native: RenderPipeline,
    present: RenderPipeline,
    native: RenderPipeline,
    raster: RenderPipeline,
    reduce: RenderPipeline,
    scratch: BindGroupLayout,
    sources: BindGroupLayout,
    display: BindGroupLayout,
    srgb: bool,
}

struct State {
    programs: Programs,
    frames: Vec<Frame>,
    used: usize,
    prepared: bool,
}

/// Install the single-sample pipelines. No pages are allocated until a
/// visible layer is first submitted. No optional wgpu feature is required.
#[must_use]
pub fn install(renderer: &mut Renderer, device: &Device, format: TextureFormat) -> bool {
    let limits = device.limits();
    if limits.max_texture_array_layers < MAX_PAGES
        || limits.max_texture_dimension_2d < RAW_CAPACITY
        || limits.max_vertex_attributes < 3
        || limits.max_sampled_textures_per_shader_stage < 3
        || limits.max_texture_dimension_3d < crate::proof::SIDE as u32
        || limits.max_samplers_per_shader_stage == 0
    {
        return false;
    }
    renderer.callback_resources.insert(State {
        programs: Programs::new(device, format),
        frames: Vec::new(),
        used: 0,
        prepared: false,
    });
    true
}

/// Release all pages, upload tables and weak identities between frames.
pub fn trim(renderer: &mut Renderer) {
    if let Some(state) = renderer.callback_resources.get_mut::<State>() {
        state.frames.clear();
        state.prepared = false;
        state.used = 0;
    }
}

/// Returns counters for the most recently prepared canvas, if any.
pub fn stats(renderer: &Renderer) -> Option<Stats> {
    let state = renderer.callback_resources.get::<State>()?;
    state.frames.first().map(|frame| frame.stats)
}

/// Telemetry for the first canvas of a newly prepared submission. UI-only
/// frames do not prepare a canvas and must not repeat the last upload cost.
/// Calling this has no effect on the non-consuming diagnostic stats().
pub fn take_prepared(renderer: &mut Renderer) -> Option<Stats> {
    let state = renderer.callback_resources.get_mut::<State>()?;
    if !std::mem::take(&mut state.prepared) { return None; }
    state.frames.first().map(|f| f.stats)
}

fn texture_entry(
    binding: u32,
    dimension: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Uint,
            view_dimension: dimension,
            multisampled: false,
        },
        count: None,
    }
}

impl Programs {
    fn new(device: &Device, format: TextureFormat) -> Self {
        use wgpu::TextureViewDimension::{D2, D2Array};
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("Layer projection"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let sources = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("RGBA16 planes and stack descriptions"),
            entries: &[texture_entry(0, D2Array), texture_entry(1, D2)],
        });
        let scratch = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Unscaled projection input"),
            entries: &[texture_entry(5, D2)],
        });
        let display = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("Merged planes and tile addresses"),
            entries: &[
                texture_entry(2, D2Array),
                texture_entry(3, D2),
                wgpu::BindGroupLayoutEntry{
                    binding:6,
                    visibility:wgpu::ShaderStages::FRAGMENT,
                    ty:wgpu::BindingType::Texture{
                        sample_type:wgpu::TextureSampleType::Float{filterable:true},
                        view_dimension:wgpu::TextureViewDimension::D3,
                        multisampled:false,
                    },
                    count:None,
                },
                wgpu::BindGroupLayoutEntry{
                    binding:7,
                    visibility:wgpu::ShaderStages::FRAGMENT,
                    ty:wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count:None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: wgpu::BufferSize::new(size_of::<Projection>() as u64),
                    },
                    count: None,
                },
            ],
        });
        let quads = [wgpu::VertexBufferLayout {
            array_stride: size_of::<Quad>() as u64,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &ATTRS,
        }];
        let spans = [wgpu::VertexBufferLayout {
            array_stride: 4,
            step_mode: wgpu::VertexStepMode::Instance,
            attributes: &wgpu::vertex_attr_array![0=>Uint32],
        }];
        let make = |vs: &str, fs: &str, layout: &BindGroupLayout, target, draw_tiles| {
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(fs),
                bind_group_layouts: &[layout],
                push_constant_ranges: &[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(fs),
                layout: Some(&pipeline_layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(vs),
                    buffers: if draw_tiles { &quads } else { &spans },
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: target,
                        blend: if draw_tiles {
                            None
                        } else {
                            Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)
                        },
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive: wgpu::PrimitiveState {
                    topology: wgpu::PrimitiveTopology::TriangleStrip,
                    ..Default::default()
                },
                multisample: Default::default(),
                depth_stencil: None,
                multiview: None,
                cache: None,
            })
        };
        let blend = make("tile_vertex", "tile_fragment", &sources, RGBA, true);
        let native = make("native_vertex", "native_fragment", &sources, RGBA, true);
        let grouped = make("tile_vertex", "group_fragment", &sources, RGBA, true);
        let grouped_native = make("native_vertex", "group_fragment", &sources, RGBA, true);
        let reduce = make("reduce_vertex", "reduce_fragment", &scratch, RGBA, true);
        let present = make("show_vertex", "show_fragment", &display, format, false);
        Self {
            unproofed:lattice(device,1).create_view(&Default::default()),
            trilinear:device.create_sampler(&wgpu::SamplerDescriptor{
                label:Some("Interpolate display RGB"),
                min_filter:wgpu::FilterMode::Linear,
                mag_filter:wgpu::FilterMode::Linear,
                ..Default::default()
            }),
            blend,
            raster: make("tile_vertex", "raster_fragment", &sources, RGBA, true),
            grouped,
            grouped_native,
            native,
            reduce,
            scratch,
            present,
            sources,
            display,
            srgb: format.is_srgb(),
        }
    }
}

fn texture(
    device: &Device,
    name: &str,
    size: [u32; 3],
    format: TextureFormat,
    usage: TextureUsages,
) -> Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(name),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: size[2],
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | TextureUsages::COPY_DST | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}

fn write(
    queue: &Queue,
    texture: &Texture,
    origin: [u32; 3],
    size: Coord,
    stride: u32,
    bytes: &[u8],
) {
    let mut dest = texture.as_image_copy();
    dest.origin = wgpu::Origin3d {
        x: origin[0],
        y: origin[1],
        z: origin[2],
    };
    queue.write_texture(
        dest,
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(stride),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
    );
}

fn address(slot: u32, side: u32) -> [u32; 3] {
    let row = PAGE / side;
    [
        (slot % row) * side,
        ((slot / row) % row) * side,
        slot / (row * row),
    ]
}

struct Atlas {
    data: Texture,
    view: TextureView,
    outputs: Vec<TextureView>,
    pages: u32,
}

impl Atlas {
    fn new(device: &Device, pages: u32, output: bool) -> Self {
        let mut usage = TextureUsages::COPY_SRC;
        if output {
            usage |= TextureUsages::RENDER_ATTACHMENT;
        }
        let label = if output {
            "Merged document pages"
        } else {
            "Source document pages"
        };
        let data = texture(device, label, [PAGE, PAGE, pages], RGBA, usage);
        let view = data.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let mut outputs = Vec::new();
        if output {
            for page in 0..pages {
                outputs.push(data.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: page,
                    array_layer_count: Some(1),
                    ..Default::default()
                }));
            }
        }
        Self {
            data,
            view,
            outputs,
            pages,
        }
    }

    fn grow(&mut self, device: &Device, queue: &Queue, pages: u32) -> bool {
        if pages <= self.pages {
            return false;
        }
        let next = Self::new(device, pages, !self.outputs.is_empty());
        let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("Grow resident tile pages"),
        });
        encoder.copy_texture_to_texture(
            self.data.as_image_copy(),
            next.data.as_image_copy(),
            self.data.size(),
        );
        // Queue writes for the new batch must follow this migration. Reusing
        // the element indices preserves all surviving cache signatures.
        queue.submit([encoder.finish()]);
        *self = next;
        true
    }
}

fn bind_value(binding: u32, view: &TextureView) -> wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}

const LUT_BYTES:u64 = crate::proof::CELLS as u64 * 8;
fn lattice(device:&Device,n:u32)->Texture{
    device.create_texture(&wgpu::TextureDescriptor{
        label:Some("Display-only proof lattice"),
        size:wgpu::Extent3d{width:n,height:n,depth_or_array_layers:n},
        mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D3,
        format:TextureFormat::Rgba16Float,
        usage:TextureUsages::COPY_DST|TextureUsages::TEXTURE_BINDING,
        view_formats:&[],
    })
}

struct Frame {
    lut:Option<(crate::Lut,TextureView)>,
    scratch: Option<(TextureView, BindGroup)>,
    sources: Atlas,
    merged: Atlas,
    raw_cache: SourceCache,
    output_cache: OutputCache,
    uniform: Buffer,
    instances: Buffer,
    coverage: Option<coverage::Coverage>,
    quads: Vec<Quad>,
    parameters: Vec<[u32; 4]>,
    metadata: Texture,
    grid: Texture,
    source_bind: Option<BindGroup>,
    display_bind: Option<BindGroup>,
    stats: Stats,
}

impl Frame {
    fn new(device: &Device, raw: u32, output: u32) -> Self {
        let sources = Atlas::new(device, raw, false);
        let merged = Atlas::new(device, output, true);
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Canvas transform"),
            size: size_of::<Projection>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Dirty tile rectangles"),
            size: size_of::<Quad>() as u64 * u64::from(RAW_CAPACITY),
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let metadata = texture(
            device,
            "Layer parameters",
            [RAW_CAPACITY, 1, 1],
            TextureFormat::Rgba32Uint,
            TextureUsages::empty(),
        );
        let grid = texture(
            device,
            "Visible tile addresses",
            [PAGE, PAGE, 1],
            TextureFormat::R32Uint,
            TextureUsages::empty(),
        );
        Self {
            sources,
            merged,
            lut:None,
            uniform,
            instances,
            coverage: None,
            quads: Vec::new(),
            parameters: Vec::new(),
            metadata,
            grid,
            scratch: None,
            raw_cache: SourceCache::default(),
            output_cache: OutputCache::default(),
            source_bind: None,
            display_bind: None,
            stats: Stats::default(),
        }
    }

    // A completed output contains no source addresses. Keep its grid,
    // slot ownership and weak signatures together: update() still checks
    // each visible stack. A fresh source pool cannot perform a partial
    // upload against the old atlas. Explicit pressure trims bypass this.
    fn replace_sources(&mut self, device: &Device, raw: u32, overview: bool, lut: Option<&crate::Lut>) {
        debug_assert_eq!(self.merged.pages, 1);
        self.source_bind = None;
        self.raw_cache = SourceCache::default();
        self.sources.data.destroy();
        // Release anything not covered by the new budget before allocation.
        if !overview { self.scratch = None; }
        if let Some((prior, _)) = &self.lut
            && !lut.is_some_and(|next| std::sync::Arc::ptr_eq(prior, next))
        {
            self.display_bind = None;
            self.lut = None;
        }
        self.sources = Atlas::new(device, raw, false);
    }

    fn update_proof(&mut self,device:&Device,queue:&Queue,lut:Option<&crate::Lut>)->u32{
        let Some(table)=lut else{
            if self.lut.take().is_some(){self.display_bind=None;}
            return 0;
        };
        if self.lut.as_ref().is_some_and(|(last,_)| std::sync::Arc::ptr_eq(last,table)){return 0;}
        let n=crate::proof::SIDE as u32;
        let data:Vec<_>=table.iter().map(|p|p.map(|v|half::f16::from_f32(f32::from(v)/65535.).to_bits())).collect();
        let tex=lattice(device,n);
        queue.write_texture(tex.as_image_copy(),bytemuck::cast_slice(&data),
            wgpu::TexelCopyBufferLayout{offset:0,bytes_per_row:Some(n*8),rows_per_image:Some(n)},tex.size());
        self.lut=Some((table.clone(),tex.create_view(&Default::default())));
        self.display_bind=None;
        LUT_BYTES as u32
    }
    fn bindings(&mut self, programs: &Programs, device: &Device, overview: bool) {
        if overview && self.scratch.is_none() {
            let page = texture(
                device,
                "Overview staging page",
                [PAGE, PAGE, 1],
                RGBA,
                TextureUsages::RENDER_ATTACHMENT,
            );
            let view = page.create_view(&Default::default());
            let binding = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Native tile reduction"),
                layout: &programs.scratch,
                entries: &[bind_value(5, &view)],
            });
            self.scratch = Some((view, binding));
        }
        if !overview {
            self.scratch = None;
        }
        if self.source_bind.is_none() {
            let table = self.metadata.create_view(&Default::default());
            self.source_bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Source atlas"),
                layout: &programs.sources,
                entries: &[bind_value(0, &self.sources.view), bind_value(1, &table)],
            }));
        }
        if self.display_bind.is_none() {
            let grid = self.grid.create_view(&Default::default());
            self.display_bind = Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("Projection atlas"),
                layout: &programs.display,
                entries: &[
                    bind_value(2, &self.merged.view),
                    bind_value(3, &grid),
                    bind_value(6,self.lut.as_ref().map_or(&programs.unproofed,|(_,v)|v)),
                    wgpu::BindGroupEntry{binding:7,resource:wgpu::BindingResource::Sampler(&programs.trilinear)},
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: self.uniform.as_entire_binding(),
                    },
                ],
            }));
        }
    }

    fn update_grid(&self, queue: &Queue, width: u32, rows: std::ops::Range<u32>) {
        if !rows.is_empty() {
            let n = width as usize;
            let addresses = &self.output_cache.grid.cells;
            write(
                queue,
                &self.grid,
                [0, rows.start, 0],
                [width, rows.end - rows.start],
                width * 4,
                bytemuck::cast_slice(&addresses[rows.start as usize * n..rows.end as usize * n]),
            );
        }
    }

    fn batch(
        &mut self,
        programs: &Programs,
        queue: &Queue,
        encoder: &mut CommandEncoder,
        scene: &Scene,
        jobs: &mut [Job<'_>],
    ) {
        // Only an unadjusted normal raster over transparent black can
        // bypass the intermediate native page. Avoid splitting a mixed
        // batch for a few isolated outliers. A wholly eligible small
        // edit costs one draw and may take the direct path immediately.
        let enabled = raster_enabled(scene);
        let threshold = jobs.len().min(RAW_PER_PAGE as usize / 2);
        let separate = enabled
            && jobs.iter().filter(|j| raster_tile(j)).take(threshold).count() == threshold;
        let direct = |job: &Job<'_>| separate && raster_tile(job);
        let side = EDGE >> scene.level;
        // Preserve focus order across batches. Within one batch all
        // destination slots are disjoint, including partial rectangles.
        jobs.sort_by_key(|job| (address(job.slot, side)[2], job.stack.grouped, direct(job)));
        let capacity = self.sources.pages * RAW_PER_PAGE;
        let mut uploads = 0;
        let mut bytes = 0u64;
        let mut staging = Vec::new();
        let soft = self.raw_cache.prepare(jobs, capacity, |slot, tile, area| {
            let width = area.columns.len() as u32;
            let height = area.rows.len() as u32;
            let mut origin = address(slot, EDGE);
            origin[0] += area.columns.start;
            origin[1] += area.rows.start;
            let data = tile.rectangle(area.columns, area.rows, &mut staging);
            let pixels = bytemuck::cast_slice(data);
            write(queue, &self.sources.data, origin, [width, height], width * 8, pixels);
            bytes += pixels.len() as u64;
            uploads += 1;
        });
        let mut soft = soft.iter();
        self.stats.uploaded_tiles += uploads;
        self.stats.upload_bytes += bytes;
        self.stats.batches += 1;
        let block = 1 << scene.level;
        let instances = &mut self.quads;
        let records = &mut self.parameters;
        instances.clear();
        records.clear();
        for job in jobs.iter() {
            let start = records.len() as u32;
            for leaf in &job.stack.leaves {
                if leaf.inline {
                    records.push(leaf.inline_record());
                    continue;
                }
                let s = leaf.style;
                // The atlas holds at most 1024 sources. High halves carry
                // the independent vector plane without enlarging a record.
                let missing=u32::from(u16::MAX);
                let vector=leaf.vector.as_ref().map_or(missing,|t|self.raw_cache.slot(t));
                let mask = if leaf.soft.is_some() {
                    soft.next().expect("one projection per feathered leaf")
                } else {
                    &leaf.mask
                };
                records.push([
                    (if s.adjustment != 0 {
                        u32::from(s.adjustment)
                    } else {
                        leaf.color.as_ref().map_or(missing, |t| self.raw_cache.slot(t))
                    }) | (vector<<16),
                    mask
                        .as_ref()
                        .map_or(missing, |t| self.raw_cache.slot(t)) | (u32::from(s.vector_base)<<16),
                    s.mode | (u32::from(s.clipped) << 8) | (u32::from(s.opacity) << 16),
                    u32::from(s.default) | (u32::from(s.density) << 16),
                ]);
                if let Some(table) = &leaf.channels {
                    // Four source addresses, even when the atlas is fragmented.
                    records.push(table.each_ref().map(|page| self.raw_cache.slot(page)));
                }
            }
            let [cx, cy] = job.stack.coord;
            let [x, y, _] = address(job.slot, side);
            let (region, samples) = job.damage.region([cx, cy], scene.size, block);
            #[cfg(test)]
            let (region, samples) = if FORCE_FULL.get() {
                ((side << 16) | (side << 24), u64::from(EDGE * EDGE))
            } else { (region, samples) };
            self.stats.composited_pixels += samples;
            instances.push(Quad {
                stack: [cx * EDGE, cy * EDGE, start, records.len() as u32],
                place: [x, y, region, block],
                size: scene.size,
            });
        }
        let count = records.len() as u32;
        write(
            queue,
            &self.metadata,
            [0; 3],
            [count, 1],
            count * 16,
            bytemuck::cast_slice(records),
        );
        queue.write_buffer(&self.instances, 0, bytemuck::cast_slice(instances));

        // Consecutive output slots belonging to one page share a draw.
        let mut first = 0;
        while first < jobs.len() {
            let page = address(jobs[first].slot, side)[2];
            let grouped = jobs[first].stack.grouped;
            let mut end = first + 1;
            let simple = direct(&jobs[first]);
            let limit = if !simple && self.scratch.is_some() {
                jobs.len().min(first + RAW_PER_PAGE as usize)
            } else {
                jobs.len()
            };
            while end < limit
                && jobs[end].stack.grouped == grouped
                && direct(&jobs[end]) == simple
                && address(jobs[end].slot, side)[2] == page
            {
                end += 1;
            }
            let source = self.source_bind.as_ref().expect("prepared source atlas");
            let (pipeline, binding) = if simple {
                #[cfg(test)]
                DIRECT_TILES.set(DIRECT_TILES.get().saturating_add((end - first) as u32));
                (&programs.raster, source)
            } else if let Some((view, reduced)) = &self.scratch {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("Parallel native-resolution composition"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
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
                pass.set_pipeline(if grouped {
                    &programs.grouped_native
                } else {
                    &programs.native
                });
                pass.set_bind_group(0, source, &[]);
                pass.set_vertex_buffer(0, self.instances.slice(..));
                pass.draw(0..4, first as u32..end as u32);
                (&programs.reduce, reduced)
            } else if grouped {
                (&programs.grouped, source)
            } else {
                (&programs.blend, source)
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("Composite changed RGBA16 tiles"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.merged.outputs[page as usize],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, binding, &[]);
            pass.set_vertex_buffer(0, self.instances.slice(..));
            pass.draw(0..4, first as u32..end as u32);
            first = end;
        }
    }
}

const PAGE_BYTES: u64 = PAGE as u64 * PAGE as u64 * 8;
const BOOKKEEPING: u64 = PAGE as u64 * PAGE as u64 * 4
    + RAW_CAPACITY as u64 * (16 + size_of::<Quad>() as u64)
    + size_of::<Projection>() as u64;

// Every scheduled scene reserves the bookkeeping, the optional proof LUT
// and at least one source page (even if every background is inline). Count
// everything left as potential output. Larger input stacks and overview
// scratch are decided only by pages() after clipping, occlusion and LOD.
pub(crate) fn output_ceiling(budget: u64, proof: bool) -> u32 {
    let fixed = BOOKKEEPING + PAGE_BYTES + if proof { LUT_BYTES } else { 0 };
    (budget.saturating_sub(fixed) / PAGE_BYTES).min(u64::from(MAX_PAGES)) as u32
}

pub(crate) struct Allocation {
    raw: u32,
    output: u32,
    limit: u32,
    overview: bool,
}

pub(crate) fn pages(scene: &Scene) -> Option<Allocation> {
    // Keep common views resident. Large cold views stream through a
    // bounded source cache. One stack always fits in one batch, even
    // with a separate mask for each of the 512 allowed layers.
    let (largest,total) = scene.tiles.iter().fold((1u32,0u32),|(largest,total),job|{
        let cost=job.sources();
        (largest.max(cost),total+cost)
    });
    let input = total.min(256).max(largest);
    let per_side = PAGE / (EDGE >> scene.level);
    let outputs = (scene.tiles.len() as u32).div_ceil(per_side * per_side);
    if outputs > MAX_PAGES {
        return None;
    }
    let overview = scene.level >= 3 || (scene.grouped && scene.level > 0);
    let reserved=BOOKKEEPING + if scene.lut.is_some(){LUT_BYTES}else{0};
    let available = scene.budget.checked_sub(reserved)? / PAGE_BYTES;
    let limit =
        (available.min(u64::from(MAX_PAGES * 2 + 1)) as u32).checked_sub(u32::from(overview))?;
    let minimum = largest.div_ceil(RAW_PER_PAGE);
    if minimum + outputs > limit {
        return None;
    }
    let raw = input
        .div_ceil(RAW_PER_PAGE)
        .next_power_of_two()
        .min(limit - outputs);
    let output = outputs.next_power_of_two().min(limit - raw);
    Some(Allocation {
        raw,
        output,
        limit,
        overview,
    })
}

fn raster_enabled(scene: &Scene) -> bool {
    let enabled = (2..=4).contains(&scene.level);
    #[cfg(test)]
    let enabled = enabled && USE_RASTER.get();
    enabled
}

fn raster_tile(job: &Job<'_>) -> bool {
    let [leaf] = job.stack.leaves.as_slice() else { return false; };
    let s = leaf.style;
    !job.stack.grouped && s.mode == 0 && s.adjustment == 0 && !s.clipped
        && leaf.color.is_some() && leaf.channels.is_none()
}

impl CallbackTrait for Scene {
    fn prepare(
        &self,
        device: &Device,
        queue: &Queue,
        screen: &ScreenDescriptor,
        encoder: &mut CommandEncoder,
        resources: &mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        self.index.store(usize::MAX, Ordering::Relaxed);
        let Some(state) = resources.get_mut::<State>() else {
            return Vec::new();
        };
        let Some(Allocation {
            raw,
            output,
            limit,
            overview,
        }) = pages(self)
        else {
            return Vec::new();
        };
        state.prepared = true;
        let index = state.used;
        state.used += 1;
        if index == state.frames.len() {
            state.frames.push(Frame::new(device, raw, output));
        }
        let frame = &mut state.frames[index];
        let programs = &state.programs;
        // When the old and new atlases cannot coexist, drop the old sources
        // before allocating. A single unchanged output page needs no migration.
        let source_extra = if raw > frame.sources.pages { raw } else { 0 };
        let output_extra = if output > frame.merged.pages {
            output
        } else {
            0
        };
        let resident = frame.sources.pages + frame.merged.pages;
        if resident + source_extra + output_extra > limit {
            if output == 1 && frame.merged.pages == 1 {
                debug_assert!(raw + output <= limit && raw != frame.sources.pages);
                frame.replace_sources(device, raw, overview, self.lut.as_ref());
            } else {
                frame.sources.data.destroy();
                frame.merged.data.destroy();
                *frame = Frame::new(device, raw, output);
            }
        }
        if frame.sources.grow(device, queue, raw) {
            frame.source_bind = None;
        }
        if frame.merged.grow(device, queue, output) {
            frame.display_bind = None;
        }
        let uploaded_lut_bytes=frame.update_proof(device,queue,self.lut.as_ref());
        let side = EDGE >> self.level;
        let capacity = (PAGE / side) * (PAGE / side) * frame.merged.pages;
        let mut update = frame.output_cache.update(self, capacity);
        let visible = self.tiles.len() as u32;
        let dirty = update.dirty.len() as u32;
        // Keep the worst-case reservation in pages(). A wholly direct
        // batch never touches the native intermediate, even after it is
        // split across source uploads. Allocate it on the first overlap
        // and keep it warm while drawing within the same overview budget.
        let staging = overview && (frame.scratch.is_some() || (dirty != 0
            && (!raster_enabled(self) || !update.dirty.iter().all(raster_tile))));
        frame.bindings(programs, device, staging);
        let atlas_bytes =
            u64::from(frame.sources.pages + frame.merged.pages + u32::from(staging)) * PAGE_BYTES;
        frame.stats = Stats {
            visible_tiles: visible,
            composited_tiles: dirty,
            reused_tiles: visible - dirty,
            level: self.level,
            atlas_bytes,
            uploaded_lut_bytes,
            resident_bytes: atlas_bytes + BOOKKEEPING + if self.lut.is_some(){LUT_BYTES}else{0},
            first_dirty_tile: update.dirty.first().map(|j| j.stack.coord),
            ..Default::default()
        };
        frame.update_grid(queue, self.grid[0], update.rows);
        let ppp = screen.pixels_per_point;
        let origin = self.view.origin.to_vec2() * ppp;
        let x = self.view.dx * ppp;
        let y = self.view.dy * ppp;
        let mut flags = u8::from(programs.srgb) | (u8::from(self.lut.is_some()) << 1);
        let paper = if let Some(matte) = self.matte {
            flags |= 4;
            if !matte.touch && self.level <= 3 {
                flags |= 8;
            }
            let [r, g, b, _] = matte.backdrop(0, 0, 4);
            [f32::from(r) / 65535., f32::from(g) / 65535., f32::from(b) / 65535., matte.opacity()]
        } else {
            self.paper
        };
        let projection = Projection {
            origin_x: [origin.x, origin.y, x.x, x.y],
            y_scale: [
                y.x,
                y.y,
                x.length().min(y.length()),
                f32::from(flags),
            ],
            shape: [self.size[0], self.size[1], side, 1 << self.level],
            paper,
        };
        queue.write_buffer(&frame.uniform, 0, bytemuck::bytes_of(&projection));
        let max = frame.sources.pages * RAW_PER_PAGE;
        let mut pending = &mut update.dirty[..];
        while !pending.is_empty() {
            let mut budget = max;
            let mut records = RAW_CAPACITY;
            let mut n = 0;
            for job in pending.iter() {
                let cost = job.stack.sources();
                let entries=job.stack.cost();
                if cost > budget || entries > records || n == RAW_CAPACITY as usize {
                    break;
                }
                budget -= cost;
                records -= entries;
                n += 1;
            }
            debug_assert!(n > 0);
            let (batch, rest) = pending.split_at_mut(n);
            if rest.is_empty() {
                frame.batch(programs, queue, encoder, self, batch);
            } else {
                // Streaming is used only for a cold view larger than the
                // input atlas. Submit each page before reusing source slots,
                // without waiting on the CPU or reading pixels back.
                let mut worker = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("Stream visible layer batch"),
                });
                frame.batch(programs, queue, &mut worker, self, batch);
                queue.submit([worker.finish()]);
            }
            pending = rest;
        }
        frame.coverage = coverage::prepare(self, screen, &projection, queue, &frame.instances);
        self.index.store(index, Ordering::Relaxed);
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
            state.frames.truncate(state.used);
            state.used = 0;
        }
        Vec::new()
    }

    fn paint(
        &self,
        info: PaintCallbackInfo,
        pass: &mut RenderPass<'static>,
        resources: &CallbackResources,
    ) {
        let Some(state) = resources.get::<State>() else {
            return;
        };
        let Some(frame) = state.frames.get(self.index.load(Ordering::Relaxed)) else {
            return;
        };
        let Some(bind) = &frame.display_bind else {
            return;
        };
        pass.set_pipeline(&state.programs.present);
        pass.set_bind_group(0, bind, &[]);
        pass.set_vertex_buffer(0, frame.instances.slice(..));
        pass.draw(0..4, coverage::range(frame.coverage.as_ref(), info));
    }
}

#[cfg(test)]
mod offscreen;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impossible_output_skips_the_channel_job_but_a_pinch_or_budget_increase_can_draw() {
        use crate::{ChannelPages, ChannelSource, Navigation, Presentation, paint_frame};
        use egui::{Context, Pos2, Rect, pos2};
        use mousedraw_canvas::{Depth, Document, Layer, PIXELS, Tile, effect};
        use std::sync::Arc;

        struct Tables(usize, Arc<ChannelPages>);
        impl ChannelSource for Tables {
            fn pages(&mut self, _: &Layer) -> Option<Arc<ChannelPages>> {
                self.0 += 1;
                Some(self.1.clone())
            }
        }
        // Seventeen native tiles need two output pages, one at the next
        // level. The complete stack, including its adjustment, fits a batch.
        let mut doc = Document::new(17 * EDGE, EDGE, Depth::Sixteen).unwrap();
        let tile = Arc::new(Tile::from_pixels(vec![[19341; 4]; PIXELS]).unwrap());
        for x in 0..17 { doc.active_mut().pixels.set([x, 0], Some(tile.clone())); }
        let mut layer = Layer::empty(2, "adjustment");
        layer.metadata.insert(effect::OLD_ROW.into(), r#"{"adjustment":{"id":"bc","values":[-13,16]}}"#.into());
        doc.layers.push(layer);
        let mut tables = Tables(0, Arc::new(std::array::from_fn(|_| tile.clone())));
        let ctx = Context::default();
        let mut nav = Navigation::default();
        let r = Rect::from_min_max(Pos2::ZERO, pos2(doc.width as f32, doc.height as f32));
        let corners = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
        let exact = BOOKKEEPING + 3 * PAGE_BYTES;
        for (budget, moving, expected) in [(exact - 1, false, false), (exact - 1, true, true),
            (exact - 1, false, false), (exact, false, true)] {
            let before = tables.0;
            let output = ctx.run(egui::RawInput { screen_rect: Some(r), ..Default::default() }, |ctx| {
                let p = ctx.layer_painter(egui::LayerId::background());
                assert_eq!(paint_frame(&p, &doc, corners, budget, None, None, Presentation {
                    navigation: moving.then_some(&mut nav), channels: Some(&mut tables), matte: None,
                }), expected);
            });
            assert_eq!(tables.0 - before, usize::from(expected));
            let callbacks = output.shapes.iter().filter(|s| matches!(&s.shape, egui::Shape::Callback(_))).count();
            assert_eq!(callbacks, usize::from(expected));
        }
        assert_eq!(nav.last, Some(1));
    }

    #[test]
    fn layouts_and_wgsl_validate_without_optional_capabilities() {
        let module = naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&module)
        .unwrap();
        use naga::ShaderStage::{Fragment, Vertex};
        let mut actual: Vec<_> = module.entry_points.iter()
            .map(|ep| (ep.name.as_str(), ep.stage)).collect();
        actual.sort_unstable_by_key(|(name, _)| *name);
        assert_eq!(actual, [
            ("group_fragment", Fragment), ("native_fragment", Fragment), ("native_vertex", Vertex),
            ("raster_fragment", Fragment), ("reduce_fragment", Fragment), ("reduce_vertex", Vertex),
            ("show_fragment", Fragment), ("show_vertex", Vertex),
            ("tile_fragment", Fragment), ("tile_vertex", Vertex),
        ]);
        let size = module.types.iter().find_map(|(_, ty)| {
            if ty.name.as_deref() == Some("Projection")
                && let naga::TypeInner::Struct { span, .. } = &ty.inner
            {
                Some(*span)
            } else {
                None
            }
        });
        assert_eq!(size, Some(size_of::<Projection>() as u32));
        assert_eq!(size_of::<Quad>(), 40);
        assert_eq!(EDGE, 128);
        assert_eq!(PAGE, 512);
    }

    #[test]
    fn page_coordinates_never_overlap_when_the_reduction_changes() {
        for level in 0..=7 {
            let side = EDGE >> level;
            let width = PAGE / side;
            let slots = width * width;
            assert_eq!(address(0, side), [0; 3]);
            assert_eq!(address(slots - 1, side), [PAGE - side, PAGE - side, 0]);
            assert_eq!(address(slots, side), [0, 0, 1]);
        }
    }

    #[test]
    fn dissolve_integer_threshold_is_exact_even_at_boundary_values() {
        let m = 65535_u64;
        for n in 0..=65535_u32 {
            let boundary = n * 65534;
            for front in [
                boundary.saturating_sub(1),
                boundary,
                boundary + 1,
                65535 * 65535,
            ] {
                assert_eq!(
                    boundary < front,
                    u64::from(n) * m * m < u64::from(front) * 65536
                );
            }
        }
    }
}
