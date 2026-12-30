//! Repeating existing layer pixels. During a drag the desk has a cheap
//! overlay; after the pointer rests the normal document renderer displays
//! an exact COW result. A committed edit owns a single history entry.
use crate::{Phase,Pointer,Source,View,desk::Desk,display::Projection,edits::{Target,Outcome}};
use egui::{Color32 as C,Context,Pos2,Rect,Ui,Stroke,TextureHandle,Vec2,pos2,vec2};
use mousedraw_canvas::Document;
use mousedraw_repeat::{self as repeat,Kind,Point,Spec};
use mousedraw_workset::{Priority,Ticket,Context as Worker};
use std::time::Duration;

mod interaction;
mod preview;
mod controls;
#[cfg(test)]mod tests;
use interaction::Drag;
use preview::Draft;

struct Opening{
    kind:Kind,target:Target,task:Ticket<(repeat::Source,Option<egui::ColorImage>)>,
    events:Vec<(Pointer,Pos2)>,accept:bool,
}
#[derive(Default)]
pub(crate) struct Repeat{
    opening:Option<Opening>,session:Option<Box<Session>>,
}
struct Session{
    target:Target,source:repeat::Source,spec:Spec,
    drag:Option<Drag>,fingers:Vec<(u64,Pos2)>,pan:Option<(Source,u64,Pos2)>,
    bar:Rect,field:Option<u8>,warning:String,
    draft:Draft,serial:u64,coarse:Option<(u64,Ticket<egui::ColorImage>)>,
    precise:Option<Ticket<(Document,bool)>>,result:Option<(Document,bool)>,projection:Projection,
    due:f64,save:Option<Ticket<repeat::Patch>>,
}
impl Session{
    fn new(start:Opening,source:repeat::Source,image:Option<egui::ColorImage>,d:&Desk)->Self{
        let spec=Spec::new(start.kind,&source);
        Self{
            target:start.target,source,spec,
            drag:None,fingers:Vec::new(),pan:None,bar:Rect::NOTHING,field:None,warning:String::new(),
            draft:Draft::new(image,&d.context),serial:1,coarse:None,
            precise:None,result:None,projection:Default::default(),due:d.now+0.1,save:None,
        }
    }
    fn changed(&mut self,now:f64){
        self.warning.clear();
        if let Some(t)=self.precise.take(){t.cancel();}
        self.result=None;
        self.projection=Default::default();
        self.serial=self.serial.wrapping_add(1);
        self.due=now+0.135;
    }
    fn cancel(&mut self){
        if let Some((_,t))=self.coarse.take(){t.cancel();}
        if let Some(t)=self.precise.take(){t.cancel();}
        if let Some(t)=self.save.take(){t.cancel();}
    }
    fn valid(&self,d:&Desk)->bool{self.target.matches(d)&&self.source.matches(d.editor.doc())}
    fn save_tile(&mut self,d:&Desk){
        if self.save.is_some()||self.spec.kind!=Kind::Tile{return;}
        if !self.valid(d){self.warning="图层已更改，请重新取样".into();return;}
        let doc=d.editor.doc().clone();
        let source=self.source.clone();let spec=self.spec.clone();
        let budget=(d.resources.limits.bytes()/4).min(192<<20);
        match d.resources.queue().and_then(|p|p.submit(Priority::Interactive,budget,move|ctx|{
            repeat::unit(&doc,&source,&spec,budget,ctx)
        })){
            Ok(t)=>self.save=Some(t),
            Err(e)=>self.warning=e,
        }
    }
    fn apply_save(&mut self,d:&mut Desk){
        if let Some(result)=self.save.as_mut().and_then(Ticket::try_take){
            self.save=None;
            let tile=match result{Ok(v)=>v,Err(e)=>{self.warning=e;return;}};
            let [width,height]=tile.size;
            let name=format!("拼贴 {width} × {height}");
            let pattern=crate::fills::Pattern{width,height,pixels:tile.pixels,name};
            let mut lib=std::mem::take(&mut d.patterns);
            let saved=lib.save_repeat(d,pattern);
            d.patterns=lib;
            match saved{Ok(())=>d.message="正在保存拼贴单元…".into(),Err(e)=>self.warning=e}
        }
    }
}
impl Repeat{
    pub(crate) fn active(&self)->bool{self.opening.is_some()||self.session.is_some()}
    pub(crate) fn captured(&self)->bool{
        self.session.as_ref().is_some_and(|s|s.drag.is_some()||!s.fingers.is_empty()||s.pan.is_some())
            ||self.opening.as_ref().is_some_and(|s|!s.events.is_empty())
    }
    pub(crate) fn reset_graphics(&mut self){
        if let Some(s)=&mut self.session{
            s.projection=Default::default();s.draft.clear();
        }
    }
    pub(crate) fn projection(&mut self,ui:&Ui,view:&View,budget:u64,hover:Option<Pos2>,
        lut:Option<&mousedraw_composite_gpu::Lut>)->Option<bool>{
        let s=self.session.as_mut()?;
        let (doc,_)=s.result.as_ref()?;
        Some(s.projection.draw(ui,doc,view,budget,hover,lut))
    }
}

impl Desk{
    pub(crate) fn repeat_command(&mut self,kind:u8){
        let kind=match kind{0=>Kind::Symmetry,1=>Kind::Path,2=>Kind::Stitch,3=>Kind::Tile,_=>return};
        if self.gallery.open||self.edits.modal()||!self.selection_finish()||!self.geometry_finish(){return;}
        self.finish_ink();
        if self.paint.busy()||self.editor.drawing(){self.message="请先完成当前笔画".into();return;}
        if let Err(e)=repeat::editable(self.editor.doc()){self.message=e;return;}
        self.repeat_cancel();
        if kind==Kind::Tile{self.load_patterns();}
        let doc=self.editor.doc().clone();
        let target=Target::new(self);
        let edge=self.max_texture.min(if self.android||self.low_memory(){768}else{1408})as u32;
        let budget=(self.resources.limits.bytes()/8).min(40<<20);
        let lut=self.filters.display_lut(&doc);
        let task=self.resources.queue().and_then(|p|p.submit(Priority::Interactive,budget,move|ctx|{
            let src=repeat::Source::read(&doc,ctx)?;
            let image=if matches!(kind,Kind::Symmetry|Kind::Path)&&preview::fast(&doc){
                Some(preview::motif(&doc,&src,edge,budget,ctx,lut.as_ref())?)
            }else{None};
            Ok((src,image))
        }));
        match task{
            Ok(task)=>{
                self.message.clear();
                self.repeat.opening=Some(Opening{kind,target,task,events:vec![],accept:false});
            }
            Err(e)=>self.message=e,
        }
        self.context.request_repaint();
    }
    pub(crate) fn repeat_cancel(&mut self)->bool{
        let active=self.repeat.active();
        if let Some(start)=self.repeat.opening.take(){start.task.cancel();}
        if let Some(mut s)=self.repeat.session.take(){s.cancel();}
        if active{self.context.request_repaint();}
        active
    }
    pub(crate) fn repeat_accept(&mut self)->bool{
        if let Some(start)=&mut self.repeat.opening{start.accept=true;return true;}
        let Some(mut s)=self.repeat.session.take()else{return false;};
        if !s.valid(self){s.cancel();self.message="重复来源已变化，请重新开始".into();return true;}
        if let Err(e)=s.spec.check(){
            s.warning=e;self.repeat.session=Some(s);self.context.request_repaint();return true;
        }
        if s.save.is_some(){
            s.warning="请稍候，正在准备图案单元".into();
            self.repeat.session=Some(s);return true;
        }
        s.cancel();
        let label=s.spec.kind.label();
        if let Some((doc,changed))=s.result.take(){
            if changed{
                match self.editor.edit(label,move|d|{*d=doc;Ok(())}){
                    Ok(())=>{self.message.clear();self.after_history();}
                    Err(e)=>self.message=e,
                }
            }else{self.message="没有新像素落在可编辑区域".into();}
        }else{
            let Session{source,spec,..}=*s;
            self.submit_edit(label,move|mut doc,budget,ctx|{
                if repeat::apply(&mut doc,&source,&spec,budget,ctx)?{Ok(Outcome::update(doc))}
                else{Ok(Outcome{message:"没有新像素落在可编辑区域".into(),..Default::default()})}
            });
        }
        self.context.request_repaint();
        true
    }
    pub(crate) fn repeat_interrupt(&mut self){
        if let Some(start)=&mut self.repeat.opening{start.events.clear();}
        if let Some(s)=&mut self.repeat.session{
            if let Some(drag)=s.drag.take(){s.spec=drag.old;s.changed(self.now);}
            s.pan=None;s.fingers.clear();
        }
    }
    pub(crate) fn tick_repeat(&mut self){
        if let Some(start)=&mut self.repeat.opening&&let Some(result)=start.task.try_take(){
            let Some(mut start)=self.repeat.opening.take()else{return;};
            if !start.target.matches(self){self.message="图层已变更，原图保持不变".into();return;}
            let (src,img)=match result{Ok(v)=>v,Err(e)=>{self.message=e;return;}};
            let events=std::mem::take(&mut start.events);
            let accept=start.accept;
            self.repeat.session=Some(Box::new(Session::new(start,src,img,self)));
            for (p,pt) in events{self.repeat_pointer(p,pt);}
            if accept{self.repeat_accept();return;}
        }
        if let Some(mut s)=self.repeat.session.take(){
            if !s.valid(self){
                s.cancel();self.message="重复来源已更改，已保留当前画布".into();return;
            }
            s.apply_save(self);
            s.schedule(self);
            self.repeat.session=Some(s);
        }
    }
}
