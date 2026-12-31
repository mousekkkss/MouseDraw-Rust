//! Non-destructive content-aware fill. The preview owns a bounded working
//! copy. Original coordinates and the full A16 selection are replayed only
//! when the display is accepted.
use super::*;
use jobs::{Job,Publication};
use mousedraw_filters::retouch::repair::{self,Repair,Output,Method};
use mousedraw_filters::icc::{self,Lut};
use mousedraw_canvas::{Selection,Depth,Color,rgba8,interpolate,tiles};
use std::sync::Arc;
mod worker;
mod ui;
#[cfg(test)]mod tests;

#[derive(Clone,Copy,PartialEq,Eq)]
enum Tool{Include,Exclude,Add,Erase,Hand}
impl Tool{
    fn title(self)->&'static str{match self{
        Self::Include=>"添加取样",Self::Exclude=>"排除取样",Self::Add=>"添加修复",Self::Erase=>"移除修复",Self::Hand=>"抓手",
    }}
    fn target(self)->bool{matches!(self,Self::Add|Self::Erase)}
    fn positive(self)->bool{matches!(self,Self::Include|Self::Add)}
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Area{Auto,Rectangle,Custom}
#[derive(Clone,Copy,PartialEq,Eq)]
enum View{Sample,Compare,Result}
#[derive(Clone,Debug)]
struct Mark{
    radius:f32,add:bool,target:bool,points:Vec<[f32;2]>,
}
#[derive(Clone,PartialEq)]
struct Options{
    settings:Repair,area:Area,margin:u32,
    show:bool,excluded:bool,overlay:[u8;3],opacity:u8,
}
impl Default for Options{
    fn default()->Self{
        Self{settings:Repair::default(),area:Area::Auto,margin:96,show:true,excluded:false,overlay:[23,186,131],opacity:42}
    }
}
#[derive(Clone,Default)]
struct Edit{
    o:Options,marks:Vec<Arc<Mark>>,
}
struct History{
    edit:Edit,undo:VecDeque<Edit>,redo:Vec<Edit>,recent:Option<f64>,
}
impl History{
    fn push(&mut self,next:Edit,time:Option<f64>){
        let merge=self.recent.zip(time).is_some_and(|(a,b)|b-a<0.42);
        let old=std::mem::replace(&mut self.edit,next);
        if !merge{
            if self.undo.len()>=72{self.undo.pop_front();}
            self.undo.push_back(old);
        }
        self.recent=time;self.redo.clear();
    }
    fn step(&mut self,redo:bool)->bool{
        self.recent=None;
        if redo{
            let Some(next)=self.redo.pop()else{return false};
            self.undo.push_back(std::mem::replace(&mut self.edit,next));
        }else{
            let Some(next)=self.undo.pop_back()else{return false};
            self.redo.push(std::mem::replace(&mut self.edit,next));
        }
        true
    }
}
#[derive(Clone)]
struct Cache{
    range:Range,ignore:bool,doc:Document,scale:[f32;2],
}
struct Preview{
    cache:Cache,original:egui::ColorImage,sampled:egui::ColorImage,result:Option<egui::ColorImage>,
    donors:usize,filled:usize,warning:String,
}
struct Images{original:TextureHandle,sample:TextureHandle,result:Option<TextureHandle>}
impl Images{
    fn set(&mut self,ctx:&Context,preview:Preview){
        self.original.set(preview.original,egui::TextureOptions::LINEAR);
        self.sample.set(preview.sampled,egui::TextureOptions::LINEAR);
        match (self.result.as_mut(),preview.result){
            (Some(v),Some(image))=>v.set(image,egui::TextureOptions::LINEAR),
            (None,Some(image))=>self.result=Some(ctx.load_texture("修复结果",image,egui::TextureOptions::LINEAR)),
            (_,None)=>self.result=None,
        }
    }
}
pub(super) struct Lab{
    stamp:Stamp,history:History,tool:Tool,diameter:f32,output:Output,
    view:View,settings:bool,before:bool,pan:egui::Vec2,zoom:f32,split:f32,
    draw:Option<Mark>,panning:bool,divider:bool,
    debounce:Option<f64>,ticket:Option<Ticket<Preview>>,writing:Option<Job>,
    cache:Option<Cache>,images:Option<Images>,warning:String,stats:[usize;2],valid:bool,
    closed:bool,
}
impl Lab{
    pub fn new(d:&Desk)->Self{
        let doc=d.editor.doc();
        let selected=doc.selection.is_some();
        Self{stamp:Stamp::new(d),history:History{edit:Edit::default(),undo:Default::default(),redo:vec![],recent:None},
            tool:if selected{Tool::Exclude}else{Tool::Add},diameter:(doc.width.min(doc.height)as f32*0.06).clamp(10.,130.),output:Output::New,
            view:if selected{View::Compare}else{View::Sample},settings:false,before:false,
            pan:egui::Vec2::ZERO,zoom:1.,split:0.5,draw:None,panning:false,divider:false,
            debounce:Some(0.),ticket:None,writing:None,cache:None,images:None,warning:String::new(),stats:[0;2],valid:false,closed:false}
    }
    pub fn busy(&self)->bool{self.debounce.is_some()||self.ticket.is_some()||self.writing.is_some()}
    pub fn reset(&mut self){self.images=None;self.schedule(0.);}
    pub fn cancel(&mut self){
        if let Some(t)=self.ticket.take(){t.cancel();}
        if let Some(t)=self.writing.take(){t.cancel();}
        self.closed=true;
    }
    fn schedule(&mut self,time:f64){
        self.valid=false;
        if let Some(task)=self.ticket.take(){task.cancel();}
        self.debounce=Some(time+0.1);self.warning.clear();
    }
    fn apply(&mut self,d:&Desk)->Result<(),String>{
        if !self.stamp.valid(d){return Err("画布已变化，请重新进入内容识别填充".into())}
        if self.busy()||!self.valid{return Err("请等待修复结果完成".into())}
        let edit=self.history.edit.clone();let output=self.output;
        self.writing=Some(Job::submit(d,"内容识别填充",move|doc,budget,ctx|{
            let (target,allowed)=worker::masks(&doc,&edit,[1.;2],budget,ctx)?;
            let bytes=budget.saturating_sub(target.bytes()+allowed.bytes());
            let o=Repair{method:Method::Content,output,..edit.o.settings};
            let result=repair::solve(&doc,o,&target,Some(&allowed),None,bytes,ctx)?;
            Ok(Publication::Content(result,output))
        })?);
        Ok(())
    }
    fn request(&mut self,d:&Desk)->Result<(),String>{
        let doc=d.editor.doc().clone();
        let edit=self.history.edit.clone();
        let cache=self.cache.clone();
        let side=if d.limit_previews(){320}else if d.android{512}else{736};
        let lut=d.filters.display_lut(&doc);
        let budget=jobs::budget(d).min(86<<20);
        self.ticket=Some(d.resources.queue()?.submit(Priority::Interactive,budget,move|ctx|{
            worker::preview(&doc,edit,cache,side,lut.as_ref(),budget,ctx)
        })?);
        Ok(())
    }
    fn poll(&mut self,d:&mut Desk){
        if !self.stamp.valid(d){self.cancel();d.message="画布已更改，内容识别填充已取消".into();return}
        if let Some(r)=self.writing.as_mut().and_then(|j|j.poll(d)){
            self.writing=None;
            match r{Ok(())=>{self.closed=true;d.message.clear();},Err(e)=>self.warning=e}
            return
        }
        if let Some(until)=self.debounce{
            if until<=d.now{
                self.debounce=None;
                if let Err(e)=self.request(d){self.warning=e}
            }else{d.context.request_repaint_after(std::time::Duration::from_secs_f64((until-d.now).min(0.12)));}
        }
        if let Some(r)=self.ticket.as_mut().and_then(Ticket::try_take){
            self.ticket=None;
            match r{
                Ok(mut p)=>{
                    self.stats=[p.donors,p.filled];self.warning=std::mem::take(&mut p.warning);
                    self.valid=p.result.is_some();
                    self.cache=Some(p.cache.clone());
                    if let Some(images)=&mut self.images{images.set(&d.context,p);}
                    else{
                        let load=|name:&str,i|d.context.load_texture(name,i,egui::TextureOptions::LINEAR);
                        self.images=Some(Images{original:load("修复前",p.original),sample:load("修复取样",p.sampled),result:p.result.map(|i|load("修复结果",i))});
                    }
                }
                Err(e)=>self.warning=e,
            }
            d.context.request_repaint();
        }
    }
}
impl Desk{
    pub(super) fn tick_lab(&mut self){
        if let Some(mut lab)=self.retouch.lab.take(){
            lab.poll(self);
            if !lab.closed{self.retouch.lab=Some(lab);}
        }
    }
    pub(super) fn repair_lab_window(&mut self,ctx:&Context){
        if let Some(mut lab)=self.retouch.lab.take(){
            lab.window(self,ctx);
            if !lab.closed{self.retouch.lab=Some(lab);}
        }
    }
}
#[cfg(test)]
impl Retouch{
    pub(crate) fn repair_preview_ready(&self)->Result<bool,String>{
        let Some(lab)=&self.lab else{return Err("内容识别填充未打开".into())};
        if lab.busy(){return Ok(false)}
        if lab.images.is_none(){return Err(lab.warning.clone())}
        Ok(true)
    }
}
