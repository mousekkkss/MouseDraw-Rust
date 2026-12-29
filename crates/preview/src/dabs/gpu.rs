use super::{Feedback, Instance, Run, planes::Cache};
use bytemuck::{Pod, Zeroable};
use egui::PaintCallbackInfo;
use egui_wgpu::{CallbackResources, CallbackTrait, Renderer, ScreenDescriptor};
use std::sync::atomic::Ordering;
use std::ops::Range;
use wgpu::{
    BindGroup, BindGroupLayout, Buffer, BufferUsages, CommandBuffer, CommandEncoder,
    Device, Queue, RenderPass, RenderPipeline, TextureFormat, TextureView,
};

const SHADER:&str=include_str!("impressions.wgsl");
const DEPOSIT:TextureFormat=TextureFormat::Rgba16Float;
const ATTRIBUTES:[wgpu::VertexAttribute;6]=wgpu::vertex_attr_array![
    0=>Float32x4, 1=>Float32x4, 2=>Float32x4,
    3=>Float32x4, 4=>Float32x4, 5=>Float32x4
];

#[repr(C)]
#[derive(Clone,Copy,Pod,Zeroable)]
struct Params {
    viewport:[f32;4],
    basis:[f32;4],
    document:[f32;4],
    style:[f32;4],
    pattern:[f32;4],
    flags:[u32;4],
    mask:[f32;4],
}

struct Programs {
    uniform:BindGroupLayout,
    material:BindGroupLayout,
    samples:BindGroupLayout,
    deposit:RenderPipeline,
    present:RenderPipeline,
    srgb:bool,
}

struct State {
    programs:Programs,
    cache:Cache,
    slots:Vec<Slot>,
    used:usize,
}

pub(crate) fn install(renderer:&mut Renderer,device:&Device,format:TextureFormat) {
    renderer.callback_resources.insert(State {
        programs:Programs::new(device,format),
        slots:Vec::new(),cache:Cache::default(),used:0,
    });
}

pub(crate) fn trim(renderer:&mut Renderer) {
    if let Some(state)=renderer.callback_resources.get_mut::<State>() {
        state.cache=Cache::default();
        state.slots.clear();
        state.used=0;
    }
}

impl Programs {
    fn new(device:&Device,format:TextureFormat) -> Self {
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label:Some("Sampled brush heads"), source:wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let uniform=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label:Some("Document transform and brush limits"),
            entries:&[wgpu::BindGroupLayoutEntry {
                binding:0,visibility:wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty:wgpu::BindingType::Buffer {
                    ty:wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset:false,
                    min_binding_size:wgpu::BufferSize::new(size_of::<Params>() as u64),
                },
                count:None,
            }],
        });
        let textures=|bindings:Range<u32>,sample_type| {
            let entries:Vec<_>=bindings.map(|binding|wgpu::BindGroupLayoutEntry {
                binding,visibility:wgpu::ShaderStages::FRAGMENT,
                ty:wgpu::BindingType::Texture {
                    sample_type,view_dimension:wgpu::TextureViewDimension::D2,multisampled:false,
                },
                count:None,
            }).collect();
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label:Some("Brush image inputs"),entries:&entries,
            })
        };
        let material=textures(0..3,wgpu::TextureSampleType::Uint);
        let samples=textures(3..5,wgpu::TextureSampleType::Float {filterable:false});
        let attributes=[wgpu::VertexBufferLayout {
            array_stride:size_of::<Instance>() as u64,
            step_mode:wgpu::VertexStepMode::Instance,attributes:&ATTRIBUTES,
        }];
        let pipeline=|vertex:&str,fragment:&str,texture_layout:&BindGroupLayout,output,instances| {
            let layout=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label:Some(fragment),bind_group_layouts:&[&uniform,texture_layout],push_constant_ranges:&[],
            });
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label:Some(fragment),layout:Some(&layout),
                vertex:wgpu::VertexState {
                    module:&shader,entry_point:Some(vertex),compilation_options:Default::default(),
                    buffers:if instances {&attributes} else {&[]},
                },
                fragment:Some(wgpu::FragmentState {
                    module:&shader,entry_point:Some(fragment),compilation_options:Default::default(),
                    targets:&[Some(wgpu::ColorTargetState {
                        format:output,
                        blend:Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
                        write_mask:wgpu::ColorWrites::ALL,
                    })],
                }),
                primitive:wgpu::PrimitiveState {
                    topology:wgpu::PrimitiveTopology::TriangleStrip,..Default::default()
                },
                depth_stencil:None,multisample:Default::default(),multiview:None,cache:None,
            })
        };
        let deposit=pipeline("vs_dab","fs_dab",&material,DEPOSIT,true);
        let present=pipeline("vs_present","fs_present",&samples,format,false);
        Self {uniform,material,samples,deposit,present,srgb:format.is_srgb()}
    }
}

fn extent([w,h]:[u32;2]) -> [u32;2] {
    // A huge queued stroke uses a bounded preview. The worker still writes
    // every full-resolution document pixel. Small crops remain 1:1.
    const PIXELS:f64=2_097_152.;
    let ratio=(PIXELS/(f64::from(w)*f64::from(h))).sqrt().min(1.);
    [w,h].map(|v|(f64::from(v)*ratio).floor().max(1.) as u32)
}

struct Deposit {
    allocated:[u32;2],
    pending:TextureView,
    confirmed:Option<TextureView>,
    bind:BindGroup,
}

impl Deposit {
    fn new(device:&Device,layout:&BindGroupLayout,size:[u32;2],history:bool) -> Self {
        let max=device.limits().max_texture_dimension_2d;
        let allocated=size.map(|v|v.next_multiple_of(32).min(max));
        let create=||device.create_texture(&wgpu::TextureDescriptor {
            label:Some("Flow deposit"),
            size:wgpu::Extent3d {
                width:allocated[0],height:allocated[1],depth_or_array_layers:1,
            },
            mip_level_count:1,sample_count:1,
            dimension:wgpu::TextureDimension::D2,
            format:DEPOSIT,
            usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats:&[],
        }).create_view(&Default::default());
        let pending=create();
        let confirmed=history.then(create);
        let bind=device.create_bind_group(&wgpu::BindGroupDescriptor {
            label:Some("Visible and pending deposits"),layout,
            entries:&[
                wgpu::BindGroupEntry {
                    binding:3,resource:wgpu::BindingResource::TextureView(&pending),
                },
                wgpu::BindGroupEntry {
                    binding:4,resource:wgpu::BindingResource::TextureView(confirmed.as_ref().unwrap_or(&pending)),
                },
            ],
        });
        Self { allocated,pending,confirmed,bind }
    }

    fn fits(&self,[w,h]:[u32;2],history:bool) -> bool {
        let [a,b]=self.allocated;
        w<=a && h<=b && (a*b)<=(w*h*4).max(16384) && (!history || self.confirmed.is_some())
    }
}

fn instances(device:&Device,bytes:u64)->Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label:Some("Dab instances"),
        size:bytes.max(1024).next_power_of_two().min(device.limits().max_buffer_size),
        usage:BufferUsages::VERTEX|BufferUsages::COPY_DST,mapped_at_creation:false,
    })
}

struct Slot {
    uniform:Buffer,
    bind:BindGroup,
    vertices:Buffer,
    paint:Deposit,
}

impl Slot {
    fn new(device:&Device,programs:&Programs,bytes:u64,size:[u32;2],history:bool) -> Self {
        let uniform=device.create_buffer(&wgpu::BufferDescriptor {
            label:Some("Dab transform"),
            size:size_of::<Params>() as u64,
            usage:BufferUsages::UNIFORM|BufferUsages::COPY_DST,mapped_at_creation:false,
        });
        let bind=device.create_bind_group(&wgpu::BindGroupDescriptor {
            label:Some("Dab transform"),layout:&programs.uniform,
            entries:&[wgpu::BindGroupEntry {binding:0,resource:uniform.as_entire_binding()}],
        });
        let paint=Deposit::new(device,&programs.samples,size,history);
        Self {uniform,bind,vertices:instances(device,bytes),paint}
    }

    #[allow(clippy::too_many_arguments)]
    fn render(&self,encoder:&mut CommandEncoder,programs:&Programs,target:&TextureView,size:[u32;2],
              groups:&[BindGroup],runs:&[Run],range:Range<u32>) {
        let mut pass=encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label:Some("Accumulate impression flow"),
            color_attachments:&[Some(wgpu::RenderPassColorAttachment {
                view:target, resolve_target:None,
                ops:wgpu::Operations {
                    load:wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store:wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment:None,occlusion_query_set:None,timestamp_writes:None,
        });
        pass.set_viewport(0.,0.,size[0] as f32,size[1] as f32,0.,1.);
        pass.set_scissor_rect(0,0,size[0],size[1]);
        pass.set_pipeline(&programs.deposit);
        pass.set_bind_group(0,&self.bind,&[]);
        pass.set_vertex_buffer(0,self.vertices.slice(..));
        for run in runs {
            let start=run.range.start.max(range.start);
            let end=run.range.end.min(range.end);
            if start>=end {continue;}
            pass.set_bind_group(1,&groups[run.material],&[]);
            pass.draw(0..4,start..end);
        }
    }
}

impl CallbackTrait for Feedback {
    fn prepare(
        &self,device:&Device,queue:&Queue,screen:&ScreenDescriptor,encoder:&mut CommandEncoder,
        resources:&mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        self.slot.store(usize::MAX,Ordering::Relaxed);
        let Some(state)=resources.get_mut::<State>() else {return Vec::new();};
        let ppp=screen.pixels_per_point;
        let vp=PaintCallbackInfo {
            viewport:self.area,clip_rect:self.area,pixels_per_point:ppp,screen_size_px:screen.size_in_pixels,
        }.viewport_in_pixels();
        let dimensions=[vp.width_px as u32,vp.height_px as u32];
        let bytes:&[u8]=bytemuck::cast_slice(&self.batch.instances);
        let len=bytes.len() as u64;
        let count=self.batch.instances.len() as u32;
        let history=count>self.split;
        let limits=device.limits();
        if len>limits.max_buffer_size || dimensions.contains(&0)
            || dimensions.iter().any(|&v|v>limits.max_texture_dimension_2d) {
            return Vec::new();
        }
        let size=extent(dimensions);
        let programs=&state.programs;
        let index=state.used;
        if index==0 {state.cache.begin_frame();}
        state.used+=1;
        if index==state.slots.len() {
            state.slots.push(Slot::new(device,programs,len,size,history));
        }
        let slot=&mut state.slots[index];
        if slot.vertices.size()<len { slot.vertices=instances(device,len); }
        if !slot.paint.fits(size,history) {
            slot.paint=Deposit::new(device,&programs.samples,size,history);
        }
        let left=vp.left_px as f32;
        let top=vp.top_px as f32;
        let x=self.map.x*ppp;
        let y=self.map.y*ppp;
        let params=Params {
            viewport:[left,top,dimensions[0] as f32,dimensions[1] as f32],
            basis:[x.x,x.y,y.x,y.y],
            document:[self.map.origin.x*ppp-left,self.map.origin.y*ppp-top,self.map.size.x,self.map.size.y],
            style:[self.map.step,self.cap,self.dual,self.grain],
            pattern:self.paper,
            flags:[self.seed,self.dual_mode,u32::from(programs.srgb),u32::from(history)],
            mask:[size[0] as f32,size[1] as f32,x.length().min(y.length()),0.],
        };
        queue.write_buffer(&slot.uniform,0,bytemuck::bytes_of(&params));
        queue.write_buffer(&slot.vertices,0,bytes);
        let groups:Vec<_>=self.batch.materials.iter().map(|material| {
            state.cache.bind(device,queue,&programs.material,material)
        }).collect();
        slot.render(encoder,programs,&slot.paint.pending,size,&groups,&self.batch.runs,0..self.split);
        if history && let Some(view)=&slot.paint.confirmed {
            slot.render(encoder,programs,view,size,&groups,&self.batch.runs,self.split..count);
        }
        self.slot.store(index,Ordering::Relaxed);
        Vec::new()
    }

    fn finish_prepare(
        &self,_:&Device,_:&Queue,_:&mut CommandEncoder,resources:&mut CallbackResources,
    ) -> Vec<CommandBuffer> {
        if let Some(state)=resources.get_mut::<State>() && state.used>0 {
            state.slots.truncate(state.used);
            state.cache.end_frame();
            state.used=0;
        }
        Vec::new()
    }

    fn paint(&self,_:PaintCallbackInfo,pass:&mut RenderPass<'static>,resources:&CallbackResources) {
        let Some(state)=resources.get::<State>() else {return;};
        let Some(slot)=state.slots.get(self.slot.load(Ordering::Relaxed)) else {return;};
        pass.set_pipeline(&state.programs.present);
        pass.set_bind_group(0,&slot.bind,&[]);
        pass.set_bind_group(1,&slot.paint.bind,&[]);
        pass.draw(0..4,0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn impressions_validate_and_uniform_layout_matches_wgsl() {
        let module=naga::front::wgsl::parse_str(SHADER)
            .unwrap_or_else(|e|panic!("{}",e.emit_to_string(SHADER)));
        naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),naga::valid::Capabilities::empty(),
        ).validate(&module).unwrap();
        let span=module.types.iter().find_map(|(_,ty)| {
            if ty.name.as_deref()==Some("Params")
                && let naga::TypeInner::Struct {span,..}=&ty.inner {
                Some(*span)
            } else {None}
        });
        assert_eq!(span,Some(size_of::<Params>() as u32));
        assert_eq!(size_of::<Instance>(),96);
        assert_eq!(module.entry_points.len(),4);
    }

    #[test]
    fn cost_is_bounded_for_fullscreen_pending_strokes() {
        assert_eq!(extent([128,96]),[128,96]);
        let [w,h]=extent([7680,4320]);
        assert!(w*h<=2_097_152);
    }
}
