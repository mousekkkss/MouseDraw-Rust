//! Reuse packed planes for slider edits. A new crop or candidate builds on a
//! worker. A GPU frame is resolved before egui samples it in the same command
//! buffer. CPU fallback is revision-checked and never blocks drawing.
use super::*;
use egui::{TextureHandle,TextureId};
use std::sync::atomic::{AtomicBool,Ordering};

struct SourceFrame{
    scene:fusion::Scene,
    stage:fusion::Stage,
    epoch:u64,
    serial:u64,
    size:[u32;2],
    styles:Vec<(String,fusion::Blend,bool)>,
}
impl SourceFrame{
    fn sync(&mut self,board:&Board,compare:Option<f32>)->bool{
        let mut changed=self.stage.view().compare!=compare;
        if changed{self.stage.set_compare(compare);}
        for f in &board.boxes{
            if let Some((_,prev,protected))=self.styles.iter_mut().find(|(k,_,_)|k==&f.id){
                let next=fusion::Blend::read(board,f);
                if *prev!=next&&self.scene.set_blend(&f.id,next).is_ok(){*prev=next;changed=true;}
                let flag=f.lock_area.as_ref().is_some_and(|m|m.enabled);
                if *protected!=flag&&self.scene.set_protected(&f.id,flag).is_ok(){*protected=flag;changed=true;}
            }
        }
        if changed{self.serial=self.serial.wrapping_add(1);}
        changed
    }
    fn id(&self)->(u64,u64){(self.epoch,self.serial)}
}

struct CpuFrame{texture:TextureHandle,id:(u64,u64),area:Area}
type CpuJob=((u64,u64),[u32;2],Area,Ticket<Vec<u8>>);
#[derive(Default)]
pub(super) struct SceneView{
    source:Option<SourceFrame>,
    pending:Option<(u64,Ticket<SourceFrame>)>,
    decode:Option<CpuJob>,
    cpu:Option<CpuFrame>,
    native:Option<(TextureId,[u32;2])>,
    failed:Arc<AtomicBool>,
    blocked:Option<u64>,
    pub compare:bool,
    pub split:f32,
    pub error:String,
    pub adjusting:bool,
}
fn styles(b:&Board)->Vec<(String,fusion::Blend,bool)>{
    b.boxes.iter().filter(|f|f.enabled&&f.current().is_some()).map(|f|
        (f.id.clone(),fusion::Blend::read(b,f),f.lock_area.as_ref().is_some_and(|m|m.enabled))).collect()
}
impl SceneView{
    pub fn release(&mut self){
        self.pending=None;self.cpu=None;self.decode=None;self.source=None;
        self.native=None;self.failed=Arc::default();self.blocked=None;self.error.clear();
    }
    #[cfg(test)]
    pub fn present(&self)->bool{self.source.is_some()&&(self.native.is_some()||self.cpu.is_some())}
    pub fn loading(&self)->bool{self.pending.is_some()||self.decode.is_some()}
    pub fn compare(&mut self){
        self.compare=!self.compare;
        if self.split<=0.||self.split>=1.{self.split=0.5;}
    }
    pub fn begin(&mut self,d:&Desk,b:&Book)->Result<()>{
        let Some(board)=&b.project.board else{self.release();return Ok(());};
        if self.pending.as_ref().is_some_and(|(id,_)|*id==b.source_epoch)||self.blocked==Some(b.source_epoch)
            ||self.source.as_ref().is_some_and(|s|s.epoch==b.source_epoch){return Ok(());}
        self.pending=None;self.blocked=None;self.error.clear();
        let epoch=b.source_epoch;
        let depth=d.editor.doc().depth;
        let board=board.clone();
        if self.source.as_ref().is_some_and(|s|s.size!=board.size){self.release();}
        let max=work_limit(d);
        let gpu=d.resources.active_budget(d.low_memory())as usize;
        let side=(if d.android{1664}else{2560}).min(d.max_texture as u32);
        let task=d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|{
            let scene=fusion::Scene::prepare(&board,None,depth,max,ctx)?;
            let room=max.saturating_sub(scene.bytes());
            let mut limit=side;
            let stage=loop{
                let view=fusion::View::fit(board.size,limit);
                match scene.stage(view,room.min(gpu.saturating_mul(2)).max(room.min(6*MIB)),ctx){
                    Ok(s) if limit<=320||s.bytes().saturating_mul(2)<=room.min(gpu.saturating_mul(2))=>break s,
                    Err(e)if limit<=320=>return Err(e),
                    _=>{ctx.checkpoint()?;limit=(limit*3/4).max(320);}
                }
            };
            Ok(SourceFrame{scene,stage,epoch,serial:1,size:board.size,styles:styles(&board)})
        })?;
        self.pending=Some((epoch,task));Ok(())
    }
    fn gpu(&self,d:&Desk)->bool{
        d.gpu_enabled&&d.resources.limits.accelerated&&!d.low_memory()&&!self.failed.load(Ordering::Relaxed)
    }
    pub fn tick(&mut self,d:&Desk,b:&mut Book)->Result<()>{
        if b.project.board.is_none(){self.release();return Ok(());}
        self.begin(d,b)?;
        if let Some((_,job))=&mut self.pending&&let Some(result)=job.try_take(){
            let (epoch,_)=self.pending.take().unwrap();
            if b.source_epoch==epoch{
                match result{
                    Ok(frame)=>{
                        self.decode=None;
                        self.source=Some(frame);self.error.clear();self.blocked=None;
                        d.context.request_repaint();
                    }
                    Err(e)=>{self.error=e;self.blocked=Some(epoch);}
                }
            }
        }
        self.live(d,b)
    }
    pub fn live(&mut self,d:&Desk,b:&Book)->Result<()>{
        let use_gpu=self.gpu(d);
        let Some(frame)=&mut self.source else{return Ok(());};
        if frame.epoch==b.source_epoch{frame.sync(b.board()?,self.compare.then_some(self.split));}
        if use_gpu&&self.native.is_some_and(|(_,size)|size==frame.stage.size()){
            self.decode=None;return Ok(());
        }
        if let Some((_,_,_,task))=&mut self.decode&&let Some(r)=task.try_take(){
            let (id,size,area,_)=self.decode.take().unwrap();
            if id.0==frame.epoch{
                let bytes=r?;
                let img=egui::ColorImage::from_rgba_premultiplied(size.map(|v|v as usize),&bytes);
                let tex=d.context.load_texture("refine-board",img,egui::TextureOptions::LINEAR);
                self.cpu=Some(CpuFrame{texture:tex,id,area});
            }
        }
        if self.decode.is_none()&&self.cpu.as_ref().is_none_or(|c|c.id!=frame.id()){
            if use_gpu{
                // The render thread registers the target on the next frame.
                // Headless tests and unsupported adapters use the CPU path.
                d.context.request_repaint();
            }
            let stage=frame.stage.clone();let scene=frame.scene.clone();
            let max=(work_limit(d)/3).min(96*MIB);
            let size=stage.size();let area=stage.view().area;
            let task=d.resources.queue()?.submit(Priority::Interactive,max,move|ctx|stage.cpu(&scene,max,ctx))?;
            self.decode=Some((frame.id(),size,area,task));
        }
        Ok(())
    }
    pub fn draw(&self,d:&Desk,ui:&Ui,view:&View){
        let Some(frame)=&self.source else{return;};
        if self.gpu(d)&&let Some((id,size))=self.native&&size==frame.stage.size(){
            previews::paint(ui,id,view,frame.stage.view().area);
        }else if let Some(cpu)=&self.cpu{
            previews::paint(ui,cpu.texture.id(),view,cpu.area);
        }
    }
    pub fn source(&self)->Option<&Plane>{self.source.as_ref().map(|s|s.scene.base())}
}

struct TargetTexture{
    view:wgpu::TextureView,
    size:[u32;2],
    id:TextureId,
    painted:Option<(u64,u64)>,
    session:Arc<AtomicBool>,
}
struct Pending{
    scene:fusion::Scene,stage:fusion::Stage,id:(u64,u64),
}
#[derive(Default)]
pub(crate) struct Device{
    target:Option<TargetTexture>,
    engine:Option<fusion::Gpu>,
    queue:Option<Pending>,
}
impl Device{
    pub fn trim(&mut self,r:&mut egui_wgpu::Renderer){
        self.queue=None;
        if let Some(t)=self.target.take(){r.free_texture(&t.id);}
        if let Some(e)=self.engine.as_mut(){e.trim();}
    }
    pub fn register(&mut self,device:&wgpu::Device,r:&mut egui_wgpu::Renderer,d:&mut Desk){
        let enabled=d.ai.full()&&d.gpu_enabled&&d.resources.limits.accelerated&&!d.low_memory();
        let Some(room)=d.ai.room.as_deref_mut()else{self.trim(r);return;};
        let s=&mut room.scene;
        s.native=None;
        if !enabled||s.failed.load(Ordering::Acquire){self.trim(r);return;}
        let Some(frame)=&s.source else{self.trim(r);return;};
        let size=frame.stage.size();
        if self.target.as_ref().is_some_and(|t|!Arc::ptr_eq(&t.session,&s.failed)||size!=t.size){self.trim(r);}
        if self.target.is_none(){
            let engine=self.engine.get_or_insert_with(||fusion::Gpu::new(device));
            if !engine.supported(){s.failed.store(true,Ordering::Release);return;}
            let texture=device.create_texture(&wgpu::TextureDescriptor{
                label:Some("candidate-composite"),
                size:wgpu::Extent3d{width:size[0],height:size[1],depth_or_array_layers:1},
                format:wgpu::TextureFormat::Rgba8Unorm,
                dimension:wgpu::TextureDimension::D2,mip_level_count:1,sample_count:1,
                usage:wgpu::TextureUsages::RENDER_ATTACHMENT|wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats:&[],
            });
            let view=texture.create_view(&Default::default());
            let id=r.register_native_texture(device,&view,wgpu::FilterMode::Linear);
            self.target=Some(TargetTexture{view,id,size,painted:None,session:s.failed.clone()});
        }
        if let Some(t)=&self.target{s.native=Some((t.id,size));}
    }
    pub fn stage(&mut self,d:&Desk){
        self.queue=None;
        let Some(target)=&self.target else{return;};
        let Some(room)=d.ai.room.as_deref()else{return;};
        let s=&room.scene;
        if !Arc::ptr_eq(&s.failed,&target.session){return;}
        if let Some(frame)=&s.source&&frame.stage.size()==target.size&&Some(frame.id())!=target.painted{
            self.queue=Some(Pending{scene:frame.scene.clone(),stage:frame.stage.clone(),id:frame.id()});
        }
    }
    pub fn paint(&mut self,device:&wgpu::Device,queue:&wgpu::Queue,encoder:&mut wgpu::CommandEncoder,ctx:&Context){
        let Some(p)=self.queue.take()else{return;};
        if let (Some(t),Some(engine))=(&mut self.target,&mut self.engine){
            if engine.paint(device,queue,encoder,&p.scene,&p.stage,&t.view).is_ok(){
                t.painted=Some(p.id);
            }else{
                t.session.store(true,Ordering::Release);
                ctx.request_repaint();
            }
        }
    }
}
