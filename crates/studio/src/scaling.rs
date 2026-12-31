//! Interactive content-aware scale. All analysis and full-size sampling are
//! worker jobs. The dialog owns edits until a checked result is published.
use crate::{Desk,Phase,Pointer,Source,edits::Target,widgets};
use egui::{Color32 as C,Context,Key,Pos2,Rect,Ui,Vec2,pos2,vec2};
use mousedraw_canvas::Document;
use mousedraw_edits::{geometry::Kernel,seams::{self,Dot,Guard,Mark,Pen,Point,Quality,Scope,Setup,State}};
use mousedraw_workset::{Priority,Ticket};
use std::{sync::{Arc,atomic::{AtomicU32,Ordering}},time::Duration};
mod interaction;
mod panel;
mod preview;
#[cfg(test)]mod tests;
use interaction::Drag;
use preview::Images;
type Result<T>=std::result::Result<T,String>;
const MIB:usize=1<<20;

#[derive(Default)]
pub struct Scaling{
    opening:Option<(Target,Ticket<Setup>)>,
    dialog:Option<Box<Session>>,
}
impl Scaling{
    pub fn modal(&self)->bool{self.opening.is_some()||self.dialog.is_some()}
    pub fn busy(&self)->bool{self.opening.is_some()||self.dialog.as_ref().is_some_and(|s|s.final_job.is_some()||s.preview.is_some())}
    pub fn reset_graphics(&mut self){
        if let Some(s)=&mut self.dialog{
            s.images=None;s.drag=None;s.pen=None;s.at=Some(0.);
        }
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Tab{Size,Protect,Output}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Tool{Resize,Brush(Pen),Pan}
struct Session{
    target:Target,setup:Setup,q:State,
    undo:Vec<State>,redo:Vec<State>,before:Option<State>,tab:Tab,tool:Tool,
    percent:bool,snap:bool,centered:bool,
    pressure:bool,size:f32,opacity:f32,overlay:f32,grid:bool,compare:bool,focus:bool,
    zoom:f32,pan:Vec2,screen:Rect,paper:Rect,drag:Option<Drag>,pen:Option<u64>,hover:Option<Pos2>,
    images:Option<Images>,at:Option<f64>,preview:Option<Ticket<preview::Buffers>>,
    final_job:Option<Ticket<Document>>,progress:Arc<AtomicU32>,error:String,
    #[cfg(test)] bounds:[Rect;10],
}
impl Session{
    fn new(target:Target,setup:Setup)->Self{
        let q=setup.start();
        let size=(setup.size[0].max(setup.size[1])as f32*0.055).round().clamp(3.,4096.);
        Self{target,setup,q,undo:vec![],redo:vec![],before:None,tab:Tab::Size,tool:Tool::Resize,
            #[cfg(test)] bounds:[Rect::NOTHING;10],
            percent:true,snap:true,centered:false,pressure:true,size,opacity:1.,overlay:0.61,
            grid:false,compare:false,focus:false,zoom:1.,pan:Vec2::ZERO,screen:Rect::NOTHING,paper:Rect::NOTHING,
            drag:None,pen:None,hover:None,images:None,at:Some(0.),preview:None,final_job:None,
            progress:Arc::new(AtomicU32::new(0)),error:String::new()}
    }
    fn changed(&mut self,now:f64){
        self.preview=None;
        self.at=Some(now+0.095);
        self.error.clear();
    }
    fn push(&mut self,old:State,now:f64){
        if old==self.q{return;}
        if self.undo.len()>=80{self.undo.remove(0);}
        self.undo.push(old);
        self.redo.clear();self.changed(now);
    }
    fn swap(&mut self,redo:bool,now:f64){
        if self.final_job.is_some(){return;}
        self.cancel_drag();
        let (from,to)=if redo{(&mut self.redo,&mut self.undo)}else{(&mut self.undo,&mut self.redo)};
        if let Some(next)=from.pop(){to.push(std::mem::replace(&mut self.q,next));self.changed(now);}
    }
    fn launch_preview(&mut self,d:&Desk)->Result<()>{
        if !self.target.matches(d){return Err("原图已改变，预览未更新".into());}
        let bytes=(d.resources.limits.bytes()/3).min(72*MIB);
        let doc=d.editor.doc().clone();
        let setup=self.setup.clone();
        let q=self.q.clone();
        let side=if d.limit_previews(){440}else if d.android{680}else{930};
        self.preview=Some(d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            let mut w=mousedraw_edits::Work::new(ctx,bytes);
            let frame=seams::preview(&doc,&setup,&q,side,&mut w)?;
            w.reserve(frame.base.len()+frame.result.len()+frame.overlay.len())?;
            preview::Buffers::decode(frame,ctx)
        })?);
        Ok(())
    }
    fn apply(&mut self,d:&Desk)->Result<()>{
        if self.drag.is_some(){return Err("请先结束当前拖动".into());}
        if !self.target.matches(d){return Err("工程、图层或选区已改变，请重新打开".into());}
        self.q.check(&self.setup)?;
        self.preview=None;self.at=None;
        self.progress.store(0,Ordering::Relaxed);
        let setup=self.setup.clone();let q=self.q.clone();
        let bytes=d.resources.limits.bytes()/if d.low_memory(){4}else{2};
        let progress=self.progress.clone();
        let mut doc=d.editor.doc().clone();
        self.final_job=Some(d.resources.queue()?.submit(Priority::Interactive,bytes,move|ctx|{
            let mut w=mousedraw_edits::Work::new(ctx,bytes);
            seams::apply(&mut doc,&setup,&q,&mut w,|pct|progress.store((pct*1000.)as u32,Ordering::Relaxed))?;
            ctx.checkpoint()?;Ok(doc)
        })?);
        self.error.clear();Ok(())
    }
    fn tick(&mut self,d:&mut Desk)->Result<bool>{
        if !self.target.matches(d){return Err("工程或选中区域已变化，已取消内容识别缩放".into());}
        if let Some(job)=&mut self.final_job{
            if let Some(result)=job.try_take(){
                self.final_job=None;
                match result{
                    Ok(after)=>{
                        let name=if self.q.changed(){if self.q.copy{"内容识别缩放副本"}else{"内容识别缩放"}}else{"保存缩放保护通道"};
                        let action=d.action_scaling(name,&self.q,&self.setup);
                        d.editor.edit(name,|before|{*before=after;Ok(())})?;
                        d.action_committed(action);
                        d.after_history();d.message=format!("已完成{name}");return Ok(true);
                    }
                    Err(e)=>self.error=e,
                }
            }else{d.context.request_repaint_after(Duration::from_millis(80));}
            return Ok(false);
        }
        if let Some(result)=self.preview.as_mut().and_then(Ticket::try_take){
            self.preview=None;
            match result{
                Ok(frame)=>{self.images=Some(Images::upload(&d.context,frame));self.error.clear();}
                Err(e)=>self.error=e,
            }
        }
        if let Some(at)=self.at{
            if at<=d.now{
                self.at=None;
                if let Err(e)=self.launch_preview(d){self.error=e;}
            }else{d.context.request_repaint_after(Duration::from_secs_f64((at-d.now).min(0.1)));}
        }
        Ok(false)
    }
}
impl Desk{
    pub fn scale_command(&mut self)->bool{
        if self.scaling.modal(){return true;}
        if self.gallery.open||self.edits.modal()||self.filters.modal()||self.paint.busy()||self.editor.drawing(){
            self.message="请先结束当前编辑".into();return true;
        }
        if !self.selection_finish(){return true;}
        if self.selected_layers().len()!=1{self.message="请选择单个图层后缩放".into();return true;}
        let doc=self.editor.doc().clone();
        let budget=(self.resources.limits.bytes()/4).min(16*MIB);
        match self.resources.queue().and_then(|pool|pool.submit(Priority::Interactive,budget,move|ctx|{
            seams::inspect(&doc,&mousedraw_edits::Work::new(ctx,budget))
        })){
            Ok(task)=>self.scaling.opening=Some((Target::new(self),task)),
            Err(e)=>self.message=e,
        }
        self.context.request_repaint();true
    }
    pub fn scale_history(&mut self,redo:bool)->bool{
        if let Some(dialog)=&mut self.scaling.dialog{dialog.swap(redo,self.now);self.context.request_repaint();}
        self.scaling.modal()
    }
    pub fn scale_cancel(&mut self)->bool{
        if self.scaling.opening.take().is_some(){return true;}
        if let Some(s)=&mut self.scaling.dialog{
            if s.final_job.take().is_some(){
                s.error="已取消计算，原图未改变".into();
            }else if s.drag.is_some(){s.cancel_drag();}
            else{self.scaling.dialog=None;}
            self.context.request_repaint();
            return true;
        }
        false
    }
    pub fn tick_scaling(&mut self){
        if let Some((_,task))=&mut self.scaling.opening&&let Some(result)=task.try_take(){
            let (target,_)=self.scaling.opening.take().unwrap();
            match result{
                Ok(setup) if target.matches(self)=>self.scaling.dialog=Some(Box::new(Session::new(target,setup))),
                Ok(_)=>self.message="图层已切换，请重新打开内容识别缩放".into(),
                Err(e)=>self.message=e,
            }
        }
        if let Some(mut s)=self.scaling.dialog.take(){
            match s.tick(self){
                Ok(true)=>{},
                Ok(false)=>self.scaling.dialog=Some(s),
                Err(e)=>self.message=e,
            }
        }
    }
    pub fn scale_ui(&mut self,ctx:&Context){
        if self.scaling.opening.is_some(){
            let m=egui::Modal::new("opening-content-scale".into()).show(ctx,|ui|{
                ui.horizontal(|ui|{ui.spinner();ui.label("正在读取缩放区域");ui.button("取消").clicked()}).inner
            });
            if m.inner||m.should_close(){self.scale_cancel();}
            return;
        }
        let Some(mut s)=self.scaling.dialog.take()else{return;};
        let command=s.show(self,ctx);
        self.scaling.dialog=Some(s);
        if command==Some(false){self.scale_cancel();}
    }
}
#[cfg(test)]
impl Scaling{
    pub fn preview_ready(&self)->Result<bool>{
        if self.opening.is_some(){return Ok(false);}
        let s=self.dialog.as_ref().ok_or("内容识别缩放对话框未打开")?;
        if !s.error.is_empty(){return Err(s.error.clone());}
        Ok(s.images.is_some()&&s.preview.is_none()&&s.at.is_none())
    }
}
