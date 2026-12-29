//! Layer-style workbench. All previews target a private document snapshot.
//! Publications are revision-checked and enter history exactly once.
use crate::{desk::Desk,Event,Request,dock::chrome::{Chrome,cell,section}};
use egui::{Align,Align2,Color32 as C,Context,FontId,Key,Layout,Rect,Sense,Stroke,TextureHandle,Ui,Vec2,pos2,vec2};
use mousedraw_canvas::{self as canvas,Blend,Color,Document,Layer,Tiles,CLEAR,EDGE,SIDE,PIXELS,rgba8,mul};
use mousedraw_style::{self as fx,Step,Style,Kind};
use mousedraw_workset::{Priority,Ticket};
use lucide_icons::Icon;
use std::{collections::{BTreeSet,BTreeMap,VecDeque},sync::Arc,path::PathBuf};

mod files;
mod model;
mod stock;
mod preview;
mod jobs;
mod controls;
mod curves;
mod catalog;
mod dialog;
mod ramp;
mod chrome;
#[cfg(test)]mod tests;
use model::*;
use files::Format;
use jobs::{Intent,Task,Reply};
use preview::Preview;
use catalog::Catalog;
use controls::Controls;
use dialog::Tab;

struct Stamp{project:u64,revision:u64,layer:u64,mask:bool,content:canvas::tiles::TilesToken}
impl Stamp{
    fn new(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{project:d.projects.current.key,revision:d.editor.revision(),layer:doc.active,mask:doc.edit_mask,
            content:doc.active_layer().pixels.token()}
    }
    fn valid(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        d.projects.current.key==self.project&&d.editor.revision()==self.revision&&doc.active==self.layer
            &&self.mask==doc.edit_mask&&!d.editor.drawing()&&!d.gallery.open&&self.content.matches(&doc.active_layer().pixels)
    }
}
struct Panel{
    stamp:Option<Stamp>,history:History,group:bool,light_count:usize,
    library:bool,catalog:Catalog,preview:Preview,controls:Controls,
    tab:Tab,fold:bool,expanded:bool,drag:Option<(usize,usize)>,
    task:Option<Ticket<Reply>>,intent:Option<Intent>,writing:bool,
    notice:String,warning:String,closed:bool,
}
impl Panel{
    fn new(d:&Desk,library:bool)->Result<Self,String>{
        let doc=d.editor.doc();let layer=doc.active_layer();
        let mut target=if d.gallery.open||doc.ancestors(doc.active).any(|l|l.locked){Err("请选择可编辑的图层".into())}
            else{Draft::read(layer)};
        if !library&&let Err(message)=target{return Err(message)}
        let stamp=target.is_ok().then(||Stamp::new(d));
        let mut light_count=0;let mut link=true;
        if let Ok(draft)=&mut target{
            let own=uses_light(&draft.style);
            for l in doc.layers.iter().filter(|l|l.id!=doc.active&&!l.locked){
                let Ok(Some(s))=canvas::style::read(l)else{continue};
                if !uses_light(&s)||doc.ancestors(l.id).any(|p|p.locked){continue}
                if light_count==0&&!own{draft.style.angle=s.angle;draft.style.altitude=s.altitude;}
                link&=s.angle==draft.style.angle&&s.altitude==draft.style.altitude;
                light_count+=1;
            }
        }
        let history=History::new(Edit{draft:target.unwrap_or_default(),page:Page::Blend,link:link&&light_count>0});
        let mut result=Self{stamp,history,group:layer.group,light_count,library,catalog:Catalog::default(),
            preview:Preview::new(layer),controls:Controls::default(),tab:Tab::Options,fold:false,expanded:false,drag:None,
            task:None,intent:None,writing:false,notice:String::new(),warning:String::new(),closed:false};
        if !d.data.is_absolute(){result.catalog.loaded=true;result.catalog.read_only=true;}
        else if let Err(e)=result.submit(d,Task::Load){result.catalog.read_only=true;result.warning=e;}
        Ok(result)
    }
    fn blocked(&self)->bool{self.task.is_some()||self.intent.is_some()}
    fn changed(&mut self,d:&Desk,next:Edit,drag:Option<egui::Id>){
        let current=self.history.current.selected();
        if next.selected()!=current{self.controls.reset_focus();}
        if self.history.push(next,drag){
            self.warning.clear();
            if self.task.is_none(){self.notice.clear();}
            self.preview.schedule(d.now);
        }
    }
    fn travel(&mut self,forward:bool,d:&Desk){
        if self.history.travel(forward){
            self.controls.reset_focus();self.warning.clear();self.preview.schedule(d.now);
        }
    }
    fn close(&mut self){
        if self.intent.is_some()||self.writing{return}
        if let Some(t)=self.task.take(){t.cancel();}
        self.catalog.stop();self.preview.stop();self.closed=true;
    }
    fn escape(&mut self){
        if self.intent.is_some()||self.writing{return}
        if self.drag.take().is_some(){return}
        if self.catalog.dismiss(){return}
        if self.expanded{self.expanded=false;return}
        self.close()
    }
    fn reset_graphics(&mut self){
        self.catalog.reset_graphics();self.preview.reset_graphics();self.controls.reset_focus();
    }
}
#[derive(Default)]
pub(crate) struct Styles{panel:Option<Panel>}
impl Styles{
    pub fn modal(&self)->bool{self.panel.is_some()}
    pub fn busy(&self)->bool{
        self.panel.as_ref().is_some_and(|p|p.blocked()||p.catalog.busy()||!p.library&&p.preview.busy())
    }
    pub fn reset_graphics(&mut self){if let Some(p)=&mut self.panel{p.reset_graphics();}}
    #[cfg(test)]
    pub(crate) fn select_effect(&mut self,index:usize){
        if let Some(p)=&mut self.panel&&index<p.history.current.draft.style.items.len(){
            p.history.current.page=Page::Item(index);p.tab=Tab::Options;p.controls.reset_focus();
        }
    }
    #[cfg(test)]
    pub(crate) fn preview_ready(&self)->Result<bool,String>{
        let p=self.panel.as_ref().ok_or("未打开图层样式")?;
        if p.library{return Ok(!p.blocked()&&p.catalog.ready())}
        p.preview.ready()
    }
}
impl Desk{
    pub(crate) fn style_command(&mut self,code:u16)->bool{
        if code!=310{return false}
        self.open_styles(true)
    }
    pub(crate) fn layer_style(&mut self)->bool{self.open_styles(false)}
    fn open_styles(&mut self,library:bool)->bool{
        if self.styles.modal(){return true}
        self.finish_ink();
        if self.editor.drawing(){self.message="请等待画笔完成后再打开图层样式".into();return true}
        self.load_patterns();
        match Panel::new(self,library){
            Ok(panel)=>{self.styles.panel=Some(panel);self.message.clear();self.context.request_repaint();}
            Err(e)=>self.message=e,
        }
        true
    }
    pub(crate) fn style_cancel(&mut self)->bool{
        let Some(panel)=&mut self.styles.panel else{return false};
        panel.escape();
        if panel.closed{self.styles.panel=None;}
        true
    }
    pub(crate) fn tick_styles(&mut self){
        if let Some(mut p)=self.styles.panel.take(){p.tick(self);if !p.closed{self.styles.panel=Some(p)}}
    }
    pub(crate) fn style_window(&mut self,ctx:&Context){
        if let Some(mut p)=self.styles.panel.take(){p.window(self,ctx);if !p.closed{self.styles.panel=Some(p)}}
    }
    pub(crate) fn style_file(&mut self,event:&Event)->bool{
        let Some(mut p)=self.styles.panel.take()else{return false};
        let handled=p.file(self,event);
        if !p.closed{self.styles.panel=Some(p)}handled
    }
}
