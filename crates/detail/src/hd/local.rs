//! An explicitly selected weights file owns an independent compute device.
//! No shared drawing queue, process-global adapter or model cache.
use super::*;
use half::f16;
use std::sync::{
    Arc,Mutex,MutexGuard,
    atomic::{AtomicBool,Ordering},
    mpsc::{self,Receiver,TryRecvError},
};
use std::time::{Duration,Instant};
use wgpu::util::DeviceExt;

const UNAVAILABLE:&str="没有可用的独立 GPU 计算设备";
const DEVICE:&str="高清计算设备已断开或不支持此模型";
const OOM:&str="本机模型超出可用显存或工作额度";
const TIMEOUT:&str="本机高清计算超时";
const BAD_VALUES:&str="本机模型返回了异常数值";
const UNIFORM:u32=256;
const COUNT:u32=96;
const SLOTS:u32=512;
const BASE:u32=128;
const RESULT:u32=256;

/// Clones share only this explicitly opened session. Dropping the last
/// instance releases weights, device and queue. No filename is retained.
#[derive(Clone)]
pub struct Local(Arc<Session>);
struct Session{
    device:wgpu::Device,queue:wgpu::Queue,
    weights:wgpu::Buffer,layers:Vec<model::Conv>,gain:f32,
    lost:Arc<AtomicBool>,gate:Mutex<()>,
}
impl Local{
    /// Background thread only. Budget includes the supplied model bytes.
    pub fn open(bytes:&[u8],budget:usize,ctx:&Context)->Result<Self>{
        let weights=model::parse(bytes,budget,ctx)?;
        ctx.checkpoint()?;
        Self::device(weights,false,ctx)
    }
    fn device(weights:model::Weights,allow_cpu:bool,ctx:&Context)->Result<Self>{
        let instance=wgpu::Instance::default();
        let adapter=pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions{
            power_preference:wgpu::PowerPreference::HighPerformance,..Default::default()
        })).ok_or(UNAVAILABLE)?;
        if adapter.get_info().device_type==wgpu::DeviceType::Cpu&&!allow_cpu{
            return Err(UNAVAILABLE.into());
        }
        ctx.checkpoint()?;
        let limits=wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        if limits.min_uniform_buffer_offset_alignment>UNIFORM
            ||weights.values.len()*16>limits.max_storage_buffer_binding_size as usize{
            return Err(UNAVAILABLE.into());
        }
        let (device,queue)=pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor{
            label:Some("Local illustration inference"),
            required_features:wgpu::Features::empty(),required_limits:limits,
            memory_hints:wgpu::MemoryHints::MemoryUsage,
        },None)).map_err(|_|UNAVAILABLE)?;
        let lost=Arc::new(AtomicBool::new(false));
        let mark=lost.clone();
        device.set_device_lost_callback(move|_,_|mark.store(true,Ordering::Release));
        let mark=lost.clone();
        device.on_uncaptured_error(Box::new(move|_|mark.store(true,Ordering::Release)));
        ctx.checkpoint()?;
        let buffer=scoped(&device,||device.create_buffer_init(&wgpu::util::BufferInitDescriptor{
            label:Some("Local illustration weights"),
            contents:bytemuck::cast_slice(&weights.values),
            usage:wgpu::BufferUsages::STORAGE,
        }))?;
        ctx.checkpoint()?;
        let result=Self(Arc::new(Session{device,queue,weights:buffer,layers:weights.layers,
            gain:weights.gain,lost,gate:Mutex::new(())}));
        result.0.ready()?;
        Ok(result)
    }
    pub fn label(&self)->&'static str{"用户指定的本机 ONNX · GPU"}
    /// Persistent allocations attributable to the model, with room for
    /// runtime bookkeeping. Transient tile allocations have a separate cap.
    pub fn bytes(&self)->usize{self.0.weights.size()as usize+(2<<20)}
    pub(super) fn fits(&self,area:usize,precision:Precision,room:usize)->bool{
        let scratch=area*SLOTS as usize*stride(precision);
        let limits=self.0.device.limits();
        scratch<=limits.max_storage_buffer_binding_size as usize&&scratch as u64<=limits.max_buffer_size
            &&scratch.saturating_add(1024*area).saturating_add(2<<20)<=room
    }
    pub(super) fn runner(&self,area:usize,precision:Precision)->Result<Runner<'_>>{
        let session=&*self.0;
        let lock=session.gate.try_lock().map_err(|_|"本机模型正用于另一项处理")?;
        session.ready()?;
        let device=&session.device;
        let (pipeline,layout)=scoped(device,||pipeline(device,precision))?;
        let limits=area*stride(precision);
        let (work,read,params)=scoped(device,||{
            use wgpu::BufferUsages as U;
            let make=|size:usize,usage|device.create_buffer(&wgpu::BufferDescriptor{
                label:None,size:size as u64,usage,mapped_at_creation:false,
            });
            (make(limits*SLOTS as usize,U::STORAGE|U::COPY_SRC|U::COPY_DST),
             make(limits*16,U::COPY_DST|U::MAP_READ),
             make((UNIFORM*COUNT)as usize,U::UNIFORM|U::COPY_DST))
        })?;
        let bindings=scoped(device,||device.create_bind_group(&wgpu::BindGroupDescriptor{
            label:None,layout:&layout,entries:&[
                wgpu::BindGroupEntry{binding:0,resource:work.as_entire_binding()},
                wgpu::BindGroupEntry{binding:1,resource:session.weights.as_entire_binding()},
                wgpu::BindGroupEntry{binding:2,resource:wgpu::BindingResource::Buffer(wgpu::BufferBinding{
                    buffer:&params,offset:0,size:wgpu::BufferSize::new(64),
                })},
            ]
        }))?;
        session.ready()?;
        Ok(Runner{session,_lock:lock,pipeline,bindings,work,params,read,precision,area})
    }
}
impl Session{
    fn ready(&self)->Result<()>{
        if self.lost.load(Ordering::Acquire){Err(DEVICE.into())}else{Ok(())}
    }
    fn wait(&self,rx:Receiver<bool>,ctx:&Context)->Result<()>{
        let start=Instant::now();
        loop{
            ctx.checkpoint()?;
            self.ready()?;
            self.device.poll(wgpu::Maintain::Poll);
            match rx.try_recv(){
                Ok(true)=>return self.ready(),
                Ok(false)|Err(TryRecvError::Disconnected)=>return Err(DEVICE.into()),
                Err(TryRecvError::Empty)=>{},
            }
            if start.elapsed()>Duration::from_secs(15){
                self.lost.store(true,Ordering::Release);return Err(TIMEOUT.into());
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

fn scoped<T>(d:&wgpu::Device,f:impl FnOnce()->T)->Result<T>{
    d.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    d.push_error_scope(wgpu::ErrorFilter::Validation);
    let value=f();
    let invalid=pollster::block_on(d.pop_error_scope()).is_some();
    let oom=pollster::block_on(d.pop_error_scope()).is_some();
    if oom{return Err(OOM.into());}
    if invalid{return Err(DEVICE.into());}
    Ok(value)
}
fn stride(precision:Precision)->usize{if precision==Precision::Fast{8}else{16}}
fn shader(precision:Precision)->String{
    let storage=match precision{
        Precision::Fast=>r#"
alias Cell = vec2u;
fn expand(v: Cell) -> vec4f { return vec4f(unpack2x16float(v.x), unpack2x16float(v.y)); }
fn compact(v: vec4f) -> Cell { return vec2u(pack2x16float(v.xy), pack2x16float(v.zw)); }
"#,
        Precision::Exact=>r#"
alias Cell = vec4f;
fn expand(v: Cell) -> vec4f { return v; }
fn compact(v: vec4f) -> Cell { return v; }
"#,
    };
    [storage,include_str!("network.wgsl")].concat()
}
fn pipeline(device:&wgpu::Device,precision:Precision)->(wgpu::ComputePipeline,wgpu::BindGroupLayout){
    let module=device.create_shader_module(wgpu::ShaderModuleDescriptor{
        label:None,source:wgpu::ShaderSource::Wgsl(shader(precision).into()),
    });
    let slot=|binding,ty|wgpu::BindGroupLayoutEntry{
        binding,visibility:wgpu::ShaderStages::COMPUTE,
        ty:wgpu::BindingType::Buffer{ty,has_dynamic_offset:binding==2,
            min_binding_size:wgpu::BufferSize::new(if binding==2{64}else{16})},
        count:None,
    };
    use wgpu::BufferBindingType as Binding;
    let layout=device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor{
        label:None,entries:&[
            slot(0,Binding::Storage{read_only:false}),
            slot(1,Binding::Storage{read_only:true}),
            slot(2,Binding::Uniform),
        ],
    });
    let plan=device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor{
        label:None,bind_group_layouts:&[&layout],push_constant_ranges:&[],
    });
    let kernel=device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor{
        label:None,layout:Some(&plan),module:&module,entry_point:Some("convolve"),
        compilation_options:Default::default(),cache:None,
    });
    (kernel,layout)
}

struct Schedule{
    uniforms:Vec<[u32;64]>,
}
impl Schedule{
    fn new([w,h]:[u32;2],layers:&[model::Conv],gain:f32)->Self{
        let n=w*h;
        let mut uniforms=Vec::with_capacity(COUNT as usize);
        let mut add=|src:u32,dst:u32,scale:u32,up:u32,mode:u32|{
            let c=layers[uniforms.len()];
            let mut p=[0u32;64];
            p[..13].copy_from_slice(&[w*scale,h*scale,src*n,dst*n,
                c.inputs,c.outputs,c.kernel,c.bias,mode,up,64*n,80*n,gain.to_bits()]);
            uniforms.push(p);
        };
        let (mut a,mut b)=(0,RESULT);
        add(BASE,a,1,0,0);
        for branch in 0..18{
            // Each convolution reads the concatenation so far. The last
            // one needs a separate bank for 64 residual channels.
            for k in 0..4{add(a,a+16+8*k,1,0,1);}
            add(a,b,1,0,if branch%3==2{3}else{2});
            std::mem::swap(&mut a,&mut b);
        }
        add(a,b,1,0,4);
        add(b,a,2,1,1);
        add(a,b,4,1,1);
        add(b,a,4,0,1);
        add(a,b,4,0,5);
        debug_assert_eq!(b,RESULT);
        debug_assert_eq!(uniforms.len(),COUNT as usize);
        Self{uniforms}
    }
}

pub(super) struct Runner<'a>{
    session:&'a Session,_lock:MutexGuard<'a,()>,pipeline:wgpu::ComputePipeline,
    bindings:wgpu::BindGroup,work:wgpu::Buffer,params:wgpu::Buffer,read:wgpu::Buffer,
    precision:Precision,area:usize,
}
impl Runner<'_>{
    pub(super) fn infer(
        &self,image:&[Rgba],size:[u32;2],ctx:&Context,mut progress:impl FnMut(f32),
    )->Result<Vec<Rgba>>{
        ctx.checkpoint()?;
        let n=(size[0]*size[1])as usize;
        if n==0||n!=image.len()||n>self.area{return Err(BAD.into());}
        let session=self.session;
        session.ready()?;
        let queue=&session.queue;
        let schedule=Schedule::new(size,&session.layers,session.gain);
        let unit=n*stride(self.precision);
        let offset=BASE as u64*unit as u64;
        queue.write_buffer(&self.params,0,bytemuck::cast_slice(&schedule.uniforms));
        if self.precision==Precision::Fast{
            let mut data=buffer(n,[0u16;4])?;
            for (p,&src) in data.iter_mut().zip(image){
                *p=src.map(|v|f16::from_f32(v).to_bits());
            }
            queue.write_buffer(&self.work,offset,bytemuck::cast_slice(&data));
        }else{
            queue.write_buffer(&self.work,offset,bytemuck::cast_slice(image));
        }
        // Short submissions keep cancellation responsive and limit the
        // outstanding work competing with interactive drawing.
        let count=schedule.uniforms.len();
        let mut start=0;
        let bytes=(unit*16)as u64;
        while start<count{
            ctx.checkpoint()?;
            let end=if start>=93{start+1}else{(start+12).min(93)};
            let mut encoder=session.device.create_command_encoder(&Default::default());
            {
                let mut pass=encoder.begin_compute_pass(&wgpu::ComputePassDescriptor{
                    label:None,timestamp_writes:None,
                });
                pass.set_pipeline(&self.pipeline);
                for (i,p) in schedule.uniforms[start..end].iter().enumerate(){
                    pass.set_bind_group(0,&self.bindings,&[(start+i)as u32*UNIFORM]);
                    pass.dispatch_workgroups(p[5].div_ceil(8),p[0].div_ceil(32),p[1]);
                }
            }
            if end==count{
                encoder.copy_buffer_to_buffer(&self.work,RESULT as u64*unit as u64,&self.read,0,bytes);
            }
            queue.submit([encoder.finish()]);
            let (tx,rx)=mpsc::sync_channel(1);
            if end==count{
                self.read.slice(..bytes).map_async(wgpu::MapMode::Read,move|status|{let _=tx.send(status.is_ok());});
            }else{
                queue.on_submitted_work_done(move||{let _=tx.send(true);});
            }
            session.wait(rx,ctx)?;
            progress(end as f32/count as f32);
            start=end;
        }
        let data=self.read.slice(..bytes).get_mapped_range();
        let result=read_image(&data,n*16,self.precision,ctx);
        drop(data);
        self.read.unmap();
        result
    }
}
fn read_image(data:&[u8],count:usize,precision:Precision,ctx:&Context)->Result<Vec<Rgba>>{
    let mut output=buffer(count,[0.;4])?;
    if data.len()!=count*stride(precision){return Err(DEVICE.into());}
    for (idx,(p,chunk)) in output.iter_mut().zip(data.chunks_exact(stride(precision))).enumerate(){
        if idx%8192==0{ctx.checkpoint()?;}
        *p=match precision{
            Precision::Fast=>bytemuck::pod_read_unaligned::<[u16;4]>(chunk).map(|v|f16::from_bits(v).to_f32()),
            Precision::Exact=>bytemuck::pod_read_unaligned::<Rgba>(chunk),
        };
        if p[3]!=1.||p[..3].iter().any(|v|!v.is_finite()||v.abs()>32.){return Err(BAD_VALUES.into());}
        *p=p.map(unit);
    }
    Ok(output)
}

#[cfg(test)]
mod tests;
