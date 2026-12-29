use crate::{
    Stats,
    cache::{Job,OutputCache,SourceCache},
    scene::{Scene,MAX_PAGES,PAGE,RAW_CAPACITY,RAW_PER_PAGE},
};
use bytemuck::{Pod,Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources,CallbackTrait,Renderer,ScreenDescriptor};
use mousedraw_canvas::{Coord,EDGE,tiles};
use std::sync::atomic::Ordering;
use wgpu::{BindGroup,BindGroupLayout,Buffer,CommandBuffer,CommandEncoder,Device,Queue,
           RenderPass,RenderPipeline,Texture,TextureFormat,TextureUsages,TextureView};

const SHADER:&str=concat!(include_str!("blend.wgsl"),"\n",include_str!("composite.wgsl"),
                          "\n",include_str!("present.wgsl"));
const RGBA:TextureFormat=TextureFormat::Rgba16Uint;
const ATTRS:[wgpu::VertexAttribute;3]=wgpu::vertex_attr_array![
    0=>Uint32x4,1=>Uint32x4,2=>Uint32x2
];

#[derive(Clone,Copy,Pod,Zeroable)]
#[repr(C)]
struct Quad {
    stack:[u32;4],
    place:[u32;4],
    size:Coord,
}

#[derive(Clone,Copy,Pod,Zeroable)]
#[repr(C)]
struct Projection {
    origin_x:[f32;4],
    y_scale:[f32;4],
    shape:[u32;4],
    paper:[f32;4],
}

struct Programs {
    blend:RenderPipeline,
    present:RenderPipeline,
    sources:BindGroupLayout,
    display:BindGroupLayout,
    srgb:bool,
}

struct State {
    programs:Programs,
    frames:Vec<Frame>,
    used:usize,
}

/// Install the single-sample pipelines. No pages are allocated until a
/// visible layer is first submitted. No optional wgpu feature is required.
#[must_use]
pub fn install(renderer:&mut Renderer,device:&Device,format:TextureFormat)->bool {
    let limits=device.limits();
    if limits.max_texture_array_layers<MAX_PAGES || limits.max_texture_dimension_2d<RAW_CAPACITY
        || limits.max_vertex_attributes<3 || limits.max_sampled_textures_per_shader_stage<2 {
        return false;
    }
    renderer.callback_resources.insert(State {
        programs:Programs::new(device,format),frames:Vec::new(),used:0,
    });
    true
}

/// Release all pages, upload tables and weak identities between frames.
pub fn trim(renderer:&mut Renderer) {
    if let Some(state)=renderer.callback_resources.get_mut::<State>() {
        state.frames.clear();
        state.used=0;
    }
}

/// Returns counters for the most recently prepared canvas, if any.
pub fn stats(renderer:&Renderer)->Option<Stats> {
    let state=renderer.callback_resources.get::<State>()?;
    state.frames.first().map(|frame|frame.stats)
}

fn texture_entry(binding:u32,dimension:wgpu::TextureViewDimension)->wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,visibility:wgpu::ShaderStages::FRAGMENT,
        ty:wgpu::BindingType::Texture {
            sample_type:wgpu::TextureSampleType::Uint,view_dimension:dimension,multisampled:false,
        },
        count:None,
    }
}

impl Programs {
    fn new(device:&Device,format:TextureFormat)->Self {
        use wgpu::TextureViewDimension::{D2,D2Array};
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label:Some("Layer projection"),source:wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let sources=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label:Some("RGBA16 planes and stack descriptions"),
            entries:&[texture_entry(0,D2Array),texture_entry(1,D2)],
        });
        let display=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label:Some("Merged planes and tile addresses"),
            entries:&[
                texture_entry(2,D2Array),texture_entry(3,D2),
                wgpu::BindGroupLayoutEntry {
                    binding:4,visibility:wgpu::ShaderStages::FRAGMENT,
                    ty:wgpu::BindingType::Buffer {
                        ty:wgpu::BufferBindingType::Uniform,has_dynamic_offset:false,
                        min_binding_size:wgpu::BufferSize::new(size_of::<Projection>() as u64),
                    },count:None,
                }
            ],
        });
        let quads=[wgpu::VertexBufferLayout {
            array_stride:size_of::<Quad>() as u64,step_mode:wgpu::VertexStepMode::Instance,attributes:&ATTRS,
        }];
        let make=|vs:&str,fs:&str,layout:&BindGroupLayout,target,draw_tiles| {
            let pipeline_layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label:Some(fs),bind_group_layouts:&[layout],push_constant_ranges:&[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label:Some(fs),layout:Some(&pipeline_layout),
                vertex:wgpu::VertexState {
                    module:&shader,entry_point:Some(vs),
                    buffers:if draw_tiles {&quads}else{&[]},
                    compilation_options:Default::default(),
                },
                fragment:Some(wgpu::FragmentState {
                    module:&shader,entry_point:Some(fs),compilation_options:Default::default(),
                    targets:&[Some(wgpu::ColorTargetState {
                        format:target,
                        blend:if draw_tiles {None}else{Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING)},
                        write_mask:wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive:wgpu::PrimitiveState {
                    topology:wgpu::PrimitiveTopology::TriangleStrip,..Default::default()
                },
                multisample:Default::default(),depth_stencil:None,multiview:None,cache:None,
            })
        };
        let blend=make("tile_vertex","tile_fragment",&sources,RGBA,true);
        let present=make("show_vertex","show_fragment",&display,format,false);
        Self {blend,present,sources,display,srgb:format.is_srgb()}
    }
}

fn texture(
    device:&Device,name:&str,size:[u32;3],format:TextureFormat,usage:TextureUsages,
)->Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label:Some(name),size:wgpu::Extent3d {
            width:size[0],height:size[1],depth_or_array_layers:size[2],
        },
        mip_level_count:1,sample_count:1,dimension:wgpu::TextureDimension::D2,format,
        usage:usage|TextureUsages::COPY_DST|TextureUsages::TEXTURE_BINDING,view_formats:&[],
    })
}

fn write(
    queue:&Queue,texture:&Texture,origin:[u32;3],size:Coord,stride:u32,bytes:&[u8],
) {
    let mut dest=texture.as_image_copy();
    dest.origin=wgpu::Origin3d {x:origin[0],y:origin[1],z:origin[2]};
    queue.write_texture(dest,bytes,wgpu::TexelCopyBufferLayout {
        offset:0,bytes_per_row:Some(stride),rows_per_image:Some(size[1]),
    },wgpu::Extent3d {width:size[0],height:size[1],depth_or_array_layers:1});
}

fn address(slot:u32,side:u32)->[u32;3] {
    let row=PAGE/side;
    [(slot%row)*side,((slot/row)%row)*side,slot/(row*row)]
}

struct Atlas {
    data:Texture,
    view:TextureView,
    outputs:Vec<TextureView>,
    pages:u32,
}

impl Atlas {
    fn new(device:&Device,pages:u32,output:bool)->Self {
        let mut usage=TextureUsages::COPY_SRC;
        if output {usage|=TextureUsages::RENDER_ATTACHMENT;}
        let label=if output {"Merged document pages"}else{"Source document pages"};
        let data=texture(device,label,[PAGE,PAGE,pages],RGBA,usage);
        let view=data.create_view(&wgpu::TextureViewDescriptor {
            dimension:Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let mut outputs=Vec::new();
        if output {
            for page in 0..pages {
                outputs.push(data.create_view(&wgpu::TextureViewDescriptor {
                    dimension:Some(wgpu::TextureViewDimension::D2),
                    base_array_layer:page,array_layer_count:Some(1),..Default::default()
                }));
            }
        }
        Self {data,view,outputs,pages}
    }

    fn grow(&mut self,device:&Device,queue:&Queue,pages:u32)->bool {
        if pages<=self.pages {return false;}
        let next=Self::new(device,pages,!self.outputs.is_empty());
        let mut encoder=device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label:Some("Grow resident tile pages"),
        });
        encoder.copy_texture_to_texture(self.data.as_image_copy(),next.data.as_image_copy(),self.data.size());
        // Queue writes for the new batch must follow this migration. Reusing
        // the element indices preserves all surviving cache signatures.
        queue.submit([encoder.finish()]);
        *self=next;
        true
    }
}

fn bind_value(binding:u32,view:&TextureView)->wgpu::BindGroupEntry<'_> {
    wgpu::BindGroupEntry {binding,resource:wgpu::BindingResource::TextureView(view)}
}

struct Frame {
    sources:Atlas,
    merged:Atlas,
    raw_cache:SourceCache,
    output_cache:OutputCache,
    uniform:Buffer,
    instances:Buffer,
    metadata:Texture,
    grid:Texture,
    source_bind:Option<BindGroup>,
    display_bind:Option<BindGroup>,
    addresses:Vec<u32>,
    grid_size:Coord,
    stats:Stats,
}

impl Frame {
    fn new(device:&Device,raw:u32,output:u32)->Self {
        let sources=Atlas::new(device,raw,false);
        let merged=Atlas::new(device,output,true);
        let uniform=device.create_buffer(&wgpu::BufferDescriptor {
            label:Some("Canvas transform"),size:size_of::<Projection>() as u64,
            usage:wgpu::BufferUsages::UNIFORM|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false,
        });
        let instances=device.create_buffer(&wgpu::BufferDescriptor {
            label:Some("Dirty tile rectangles"),
            size:size_of::<Quad>() as u64*u64::from(RAW_CAPACITY),
            usage:wgpu::BufferUsages::VERTEX|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false,
        });
        let metadata=texture(device,"Layer parameters",[RAW_CAPACITY,1,1],
            TextureFormat::Rgba32Uint,TextureUsages::empty());
        let grid=texture(device,"Visible tile addresses",[PAGE,PAGE,1],
            TextureFormat::R32Uint,TextureUsages::empty());
        Self {
            sources,merged,uniform,instances,metadata,grid,
            raw_cache:SourceCache::default(),output_cache:OutputCache::default(),
            source_bind:None,display_bind:None,addresses:Vec::new(),grid_size:[0;2],stats:Stats::default(),
        }
    }

    fn bindings(&mut self,programs:&Programs,device:&Device) {
        if self.source_bind.is_none() {
            let table=self.metadata.create_view(&Default::default());
            self.source_bind=Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label:Some("Source atlas"),layout:&programs.sources,
                entries:&[bind_value(0,&self.sources.view),bind_value(1,&table)],
            }));
        }
        if self.display_bind.is_none() {
            let grid=self.grid.create_view(&Default::default());
            self.display_bind=Some(device.create_bind_group(&wgpu::BindGroupDescriptor {
                label:Some("Projection atlas"),layout:&programs.display,
                entries:&[
                    bind_value(2,&self.merged.view),bind_value(3,&grid),
                    wgpu::BindGroupEntry {binding:4,resource:self.uniform.as_entire_binding()},
                ],
            }));
        }
    }

    fn update_grid(&mut self,queue:&Queue,size:Coord,addresses:Vec<u32>) {
        let [width,height]=size;
        if self.grid_size!=size {
            write(queue,&self.grid,[0;3],size,width*4,bytemuck::cast_slice(&addresses));
        } else if addresses!=self.addresses {
            let mut top=height;
            let mut bottom=0;
            let n=width as usize;
            for (y,(new,old)) in addresses.chunks_exact(n).zip(self.addresses.chunks_exact(n)).enumerate() {
                if new!=old {top=top.min(y as u32);bottom=y as u32+1;}
            }
            write(queue,&self.grid,[0,top,0],[width,bottom-top],width*4,
                bytemuck::cast_slice(&addresses[top as usize*n..bottom as usize*n]));
        }
        self.addresses=addresses;
        self.grid_size=size;
    }

    fn batch(
        &mut self,programs:&Programs,queue:&Queue,encoder:&mut CommandEncoder,scene:&Scene,jobs:&[Job<'_>],
    ) {
        let capacity=self.sources.pages*RAW_PER_PAGE;
        let mut uploads=0;
        self.raw_cache.prepare(jobs,capacity,|slot,tile| {
            write(queue,&self.sources.data,address(slot,EDGE),[EDGE,EDGE],EDGE*8,
                bytemuck::cast_slice(tile.pixels()));
            uploads+=1;
        });
        self.stats.uploaded_tiles+=uploads;
        self.stats.upload_bytes+=u64::from(uploads)*tiles::BYTES as u64;
        self.stats.batches+=1;
        let block=1<<scene.level;
        let side=EDGE/block;
        let mut instances=Vec::with_capacity(jobs.len());
        let mut records:Vec<[u32;4]>=Vec::with_capacity(jobs.len());
        for job in jobs {
            let start=records.len() as u32;
            for leaf in &job.stack.leaves {
                let s=leaf.style;
                records.push([
                    self.raw_cache.slot(&leaf.color),
                    leaf.mask.as_ref().map_or(u32::MAX,|t|self.raw_cache.slot(t)),
                    s.mode | (u32::from(s.clipped)<<8) | (u32::from(s.opacity)<<16),
                    u32::from(s.default) | (u32::from(s.density)<<16),
                ]);
            }
            let [cx,cy]=job.stack.coord;
            let [x,y,_]=address(job.slot,side);
            instances.push(Quad {
                stack:[cx*EDGE,cy*EDGE,start,records.len() as u32],
                place:[x,y,side,block],
                size:scene.size,
            });
        }
        let count=records.len() as u32;
        write(queue,&self.metadata,[0;3],[count,1],count*16,bytemuck::cast_slice(&records));
        queue.write_buffer(&self.instances,0,bytemuck::cast_slice(&instances));

        // Consecutive output slots belonging to one page share a draw.
        let mut first=0;
        while first<jobs.len() {
            let page=address(jobs[first].slot,side)[2];
            let mut end=first+1;
            while end<jobs.len() && address(jobs[end].slot,side)[2]==page {end+=1;}
            let mut pass=encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label:Some("Composite changed RGBA16 tiles"),
                color_attachments:&[Some(wgpu::RenderPassColorAttachment {
                    view:&self.merged.outputs[page as usize],resolve_target:None,
                    ops:wgpu::Operations {
                        load:wgpu::LoadOp::Load,store:wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment:None,timestamp_writes:None,occlusion_query_set:None,
            });
            pass.set_pipeline(&programs.blend);
            pass.set_bind_group(0,self.source_bind.as_ref().expect("prepared source atlas"),&[]);
            pass.set_vertex_buffer(0,self.instances.slice(..));
            pass.draw(0..4,first as u32..end as u32);
            first=end;
        }
    }
}

fn pages(scene:&Scene)->[u32;2] {
    // Keep common views resident. Large cold views stream through a
    // bounded source cache. One stack always fits in one batch, even
    // with a separate mask for each of the 512 allowed layers.
    let largest=scene.tiles.iter().map(|job|job.cost()).max().unwrap_or(1);
    let total:u32=scene.tiles.iter().map(|job|job.cost()).sum();
    let input=total.min(256).max(largest);
    let per_side=PAGE/(EDGE>>scene.level);
    let outputs=(scene.tiles.len() as u32).div_ceil(per_side*per_side);
    [input.div_ceil(RAW_PER_PAGE).next_power_of_two(),outputs.next_power_of_two()]
}

impl CallbackTrait for Scene {
    fn prepare(
        &self,device:&Device,queue:&Queue,screen:&ScreenDescriptor,encoder:&mut CommandEncoder,
        resources:&mut CallbackResources,
    )->Vec<CommandBuffer> {
        self.index.store(usize::MAX,Ordering::Relaxed);
        let Some(state)=resources.get_mut::<State>() else {return Vec::new();};
        let index=state.used;
        state.used+=1;
        let [raw,output]=pages(self);
        if index==state.frames.len() {state.frames.push(Frame::new(device,raw,output));}
        let frame=&mut state.frames[index];
        let programs=&state.programs;
        if frame.sources.grow(device,queue,raw) {frame.source_bind=None;}
        if frame.merged.grow(device,queue,output) {frame.display_bind=None;}
        frame.bindings(programs,device);
        let side=EDGE>>self.level;
        let capacity=(PAGE/side)*(PAGE/side)*frame.merged.pages;
        let update=frame.output_cache.update(self,capacity);
        let visible=self.tiles.len() as u32;
        let dirty=update.dirty.len() as u32;
        frame.stats=Stats {
            visible_tiles:visible,composited_tiles:dirty,reused_tiles:visible-dirty,level:self.level,
            atlas_bytes:u64::from(frame.sources.pages+frame.merged.pages)*u64::from(PAGE*PAGE*8),
            ..Default::default()
        };
        frame.update_grid(queue,self.grid,update.addresses);
        let ppp=screen.pixels_per_point;
        let origin=self.view.origin.to_vec2()*ppp;
        let x=self.view.dx*ppp;
        let y=self.view.dy*ppp;
        let projection=Projection {
            origin_x:[origin.x,origin.y,x.x,x.y],
            y_scale:[y.x,y.y,x.length().min(y.length()),if programs.srgb {1.} else {0.}],
            shape:[self.size[0],self.size[1],side,1<<self.level],
            paper:self.paper,
        };
        queue.write_buffer(&frame.uniform,0,bytemuck::bytes_of(&projection));
        let max=frame.sources.pages*RAW_PER_PAGE;
        let mut pending=&update.dirty[..];
        while !pending.is_empty() {
            let mut budget=max;
            let mut n=0;
            for job in pending {
                let cost=job.stack.cost();
                if cost>budget {break;}
                budget-=cost;
                n+=1;
            }
            debug_assert!(n>0);
            let (batch,rest)=pending.split_at(n);
            if rest.is_empty() {
                frame.batch(programs,queue,encoder,self,batch);
            } else {
                // Streaming is used only for a cold view larger than the
                // input atlas. Submit each page before reusing source slots,
                // without waiting on the CPU or reading pixels back.
                let mut worker=device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label:Some("Stream visible layer batch"),
                });
                frame.batch(programs,queue,&mut worker,self,batch);
                queue.submit([worker.finish()]);
            }
            pending=rest;
        }
        self.index.store(index,Ordering::Relaxed);
        Vec::new()
    }

    fn finish_prepare(
        &self,_:&Device,_:&Queue,_:&mut CommandEncoder,resources:&mut CallbackResources,
    )->Vec<CommandBuffer> {
        if let Some(state)=resources.get_mut::<State>() && state.used>0 {
            state.frames.truncate(state.used);
            state.used=0;
        }
        Vec::new()
    }

    fn paint(&self,_:PaintCallbackInfo,pass:&mut RenderPass<'static>,resources:&CallbackResources) {
        let Some(state)=resources.get::<State>() else {return;};
        let Some(frame)=state.frames.get(self.index.load(Ordering::Relaxed)) else {return;};
        let Some(bind)=&frame.display_bind else {return;};
        pass.set_pipeline(&state.programs.present);
        pass.set_bind_group(0,bind,&[]);
        pass.draw(0..4,0..1);
    }
}

#[cfg(test)]
mod offscreen;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_and_wgsl_validate_without_optional_capabilities() {
        let module=naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e|panic!("{}",e.emit_to_string(SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),naga::valid::Capabilities::empty(),
        ).validate(&module).unwrap();
        assert_eq!(module.entry_points.len(),4);
        let size=module.types.iter().find_map(|(_,ty)| {
            if ty.name.as_deref()==Some("Projection")
                && let naga::TypeInner::Struct {span,..}=&ty.inner {Some(*span)} else {None}
        });
        assert_eq!(size,Some(size_of::<Projection>() as u32));
        assert_eq!(size_of::<Quad>(),40);
        assert_eq!(EDGE,128);
        assert_eq!(PAGE,512);
    }

    #[test]
    fn page_coordinates_never_overlap_when_the_reduction_changes() {
        for level in 0..=7 {
            let side=EDGE>>level;
            let width=PAGE/side;
            let slots=width*width;
            assert_eq!(address(0,side),[0;3]);
            assert_eq!(address(slots-1,side),[PAGE-side,PAGE-side,0]);
            assert_eq!(address(slots,side),[0,0,1]);
        }
    }

    #[test]
    fn dissolve_integer_threshold_is_exact_even_at_boundary_values() {
        let m=65535_u64;
        for n in 0..=65535_u32 {
            let boundary=n*65534;
            for front in [boundary.saturating_sub(1),boundary,boundary+1,65535*65535] {
                assert_eq!(boundary<front,u64::from(n)*m*m<u64::from(front)*65536);
            }
        }
    }
}
