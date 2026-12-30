//! Stateless wgpu draw calls with a one-stage upload cache. Each set of
//! control values has an immutable binding, so two draws recorded into one
//! encoder before submit cannot observe one another's last slider position.
use super::*;
use std::sync::Weak;
use wgpu::{Buffer,Device,Queue};

const UNSUPPORTED:&str="当前图形设备不支持该尺寸的候选预览，请切换 CPU 合成";
pub(crate) const SOURCE:&str=include_str!("compose.wgsl");

struct Uploaded {
    key:Weak<stage::Data>,
    base:Buffer,
    samples:Buffer,
    params:Vec<u32>,
    group:wgpu::BindGroup,
}
pub struct Gpu {
    program:Option<wgpu::RenderPipeline>,
    cache:Option<Uploaded>,
}

fn send(device:&Device,queue:&Queue,bytes:&[u8])->Buffer{
    let buffer=device.create_buffer(&wgpu::BufferDescriptor{
        label:Some("Candidate preview data"),size:bytes.len() as u64,
        usage:wgpu::BufferUsages::STORAGE|wgpu::BufferUsages::COPY_DST,mapped_at_creation:false,
    });
    queue.write_buffer(&buffer,0,bytes);
    buffer
}
fn bind(device:&Device,queue:&Queue,p:&wgpu::RenderPipeline,base:&Buffer,samples:&Buffer,params:&[u32])->wgpu::BindGroup{
    let settings=send(device,queue,bytemuck::cast_slice(params));
    device.create_bind_group(&wgpu::BindGroupDescriptor{
        label:Some("Candidate preview and edge controls"),
        layout:&p.get_bind_group_layout(0),
        entries:&[
            wgpu::BindGroupEntry{binding:0,resource:base.as_entire_binding()},
            wgpu::BindGroupEntry{binding:1,resource:samples.as_entire_binding()},
            wgpu::BindGroupEntry{binding:2,resource:settings.as_entire_binding()},
        ],
    })
}
impl Gpu {
    pub fn new(device:&Device)->Self{
        let limits=device.limits();
        if limits.max_storage_buffers_per_shader_stage<3 || limits.max_bindings_per_bind_group<3{
            return Self{program:None,cache:None};
        }
        let shader=device.create_shader_module(wgpu::ShaderModuleDescriptor{
            label:Some("RGBA16 candidate fusion"),source:wgpu::ShaderSource::Wgsl(SOURCE.into())
        });
        let program=device.create_render_pipeline(&wgpu::RenderPipelineDescriptor{
            label:Some("RGBA16 candidate fusion"),layout:None,
            vertex:wgpu::VertexState{module:&shader,entry_point:Some("fullscreen"),buffers:&[],
                compilation_options:Default::default()},
            primitive:wgpu::PrimitiveState::default(),depth_stencil:None,multisample:Default::default(),
            fragment:Some(wgpu::FragmentState{
                module:&shader,entry_point:Some("preview"),compilation_options:Default::default(),
                targets:&[Some(wgpu::ColorTargetState{
                    format:wgpu::TextureFormat::Rgba8Unorm,blend:None,write_mask:wgpu::ColorWrites::ALL,
                })],
            }),
            multiview:None,cache:None,
        });
        Self{program:Some(program),cache:None}
    }
    pub fn trim(&mut self){self.cache=None;}
    pub fn supported(&self)->bool{self.program.is_some()}

    /// Encode into an Rgba8Unorm, sample_count=1, RENDER_ATTACHMENT view
    /// of exactly Stage::size. No submission, readback or device poll occurs.
    /// Use Stage::cpu on an unsupported device or oversized view.
    pub fn paint(&mut self,device:&Device,queue:&Queue,encoder:&mut wgpu::CommandEncoder,
        scene:&Scene,stage:&Stage,target:&wgpu::TextureView)->Result<()>{
        let p=self.program.as_ref().ok_or(UNSUPPORTED)?;
        let data=&stage.data;
        let max=device.limits();
        let largest=u64::from(max.max_storage_buffer_binding_size).min(max.max_buffer_size);
        let bytes=[data.base.len()*8,data.samples.len()*16,data.words*4];
        if bytes.iter().any(|&size|size as u64>largest)||
            stage.size().iter().any(|&n|n>max.max_texture_dimension_2d){
            return Err(UNSUPPORTED.into());
        }
        // Bound the source buffers and the transient upload copies separately
        // from the available CPU work space.
        let upload=bytes.into_iter().try_fold(0usize,|a,b|a.checked_add(b)).ok_or(BUDGET)?;
        left(data.budget,upload.saturating_mul(2))?;
        let params=stage.params(scene)?;
        let key=Arc::downgrade(data);
        if let Some(current)=&mut self.cache && current.key.ptr_eq(&key){
            if current.params!=params{
                current.group=bind(device,queue,p,&current.base,&current.samples,&params);
                current.params=params;
            }
        }else{
            self.cache=None;
            let base=send(device,queue,bytemuck::cast_slice(&data.base));
            let samples=send(device,queue,bytemuck::cast_slice(&data.samples));
            let group=bind(device,queue,p,&base,&samples,&params);
            self.cache=Some(Uploaded{key,base,samples,params,group});
        }
        let uploaded=self.cache.as_ref().ok_or(UNSUPPORTED)?;
        let mut pass=encoder.begin_render_pass(&wgpu::RenderPassDescriptor{
            label:Some("Composite candidates into egui preview"),
            color_attachments:&[Some(wgpu::RenderPassColorAttachment{
                view:target,resolve_target:None,ops:wgpu::Operations{
                    load:wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),store:wgpu::StoreOp::Store,
                }
            })],
            depth_stencil_attachment:None,timestamp_writes:None,occlusion_query_set:None,
        });
        pass.set_pipeline(p);
        pass.set_bind_group(0,&uploaded.group,&[]);
        pass.draw(0..3,0..1);
        Ok(())
    }
}
