//! C102 and C103 share the exact pattern selected by stamp and fill tools.
//! Only COW image handles and a small texture cache live on the UI thread.
use crate::{desk::Desk,Event,Request,fills::Pattern,widgets::icon,dock::chrome::{Chrome,cell,section}};
use egui::{Align,Align2,Color32 as C,Context,FontId,Layout,Rect,Sense,Stroke,TextureHandle,Ui,Vec2,pos2,vec2};
use lucide_icons::Icon;
use mousedraw_canvas::{self as canvas,Color,Document,Tiles,EDGE,SIDE};
use mousedraw_workset::{Context as Worker,Priority,Ticket};
use std::{collections::{BTreeSet,BTreeMap},path::{Path,PathBuf},sync::Arc};

mod stock;
mod store;
mod capture;
mod files;
mod jobs;
mod define;
mod browser;
mod dialog;
#[cfg(test)]mod tests;
pub(crate) use stock::builtins;
use store::{Store,HOME};
use define::Define;
use browser::Browser;
use capture::Definition;
use files::Format;
use jobs::{After,Intent,Reply,Task};

struct Stamp{
    project:u64,revision:u64,id:u64,mask:bool,pixels:canvas::tiles::TilesToken,
    selection:Option<canvas::SelectionToken>,
}
impl Stamp{
    fn new(d:&Desk)->Self{
        let doc=d.editor.doc();
        Self{project:d.projects.current.key,revision:d.editor.revision(),id:doc.active,mask:doc.edit_mask,
            pixels:doc.active_layer().pixels.token(),selection:doc.selection.as_ref().map(canvas::Selection::token)}
    }
    fn valid(&self,d:&Desk)->bool{
        let doc=d.editor.doc();
        self.project==d.projects.current.key&&self.revision==d.editor.revision()&&self.id==doc.active
            &&self.mask==doc.edit_mask&&!d.editor.drawing()&&!d.gallery.open&&self.pixels.matches(&doc.active_layer().pixels)
            &&match (&self.selection,&doc.selection){(Some(a),Some(b))=>a.matches(b),(None,None)=>true,_=>false}
    }
}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Use{Select,Stamp,Layer}
enum Act{
    None,Close,Open,Export(Format,Vec<Pattern>),Task(Task),
    Choose(u64,Pattern,Use),
}
enum Panel{Define(Box<Define>),Browser(Box<Browser>)}
#[derive(Default)]
pub(crate) struct Patterns{
    quick:browser::Quick,
    store:Store,loading:Option<Ticket<Store>>,loaded:bool,read_only:bool,
    panel:Option<Panel>,task:Option<Ticket<Reply>>,writing:bool,
    intent:Option<Intent>,notice:String,warning:String,
}
impl Patterns{
    pub fn list(&self)->&[Pattern]{&self.store.tiles}
    pub fn modal(&self)->bool{self.panel.is_some()}
    fn blocked(&self)->bool{self.task.is_some()||self.intent.is_some()||self.loading.is_some()}
    pub fn busy(&self)->bool{
        self.blocked()||match &self.panel{
            Some(Panel::Define(d))=>d.busy(),Some(Panel::Browser(b))=>b.busy(),None=>false,
        }
    }
    pub fn reset_graphics(&mut self){
        self.quick.reset();
        match &mut self.panel{
            Some(Panel::Define(d))=>d.reset_graphics(),Some(Panel::Browser(b))=>b.reset_graphics(),None=>{}
        }
    }
    #[cfg(test)]
    pub(crate) fn preview_ready(&self)->Result<bool,String>{
        if self.blocked(){return Ok(false)}
        match &self.panel{
            Some(Panel::Define(d))=>d.ready(),
            Some(Panel::Browser(b))=>b.ready(),
            None=>Err("尚未打开图案面板".into()),
        }
    }
    #[cfg(test)]
    pub(crate) fn quick_ready(&self)->Result<bool,String>{self.quick.ready()}
    fn stop(&mut self){
        if let Some(t)=self.task.take(){t.cancel()}
        match self.panel.take(){
            Some(Panel::Define(mut d))=>d.stop(),
            Some(Panel::Browser(mut b))=>b.stop(),
            None=>{}
        }
        self.intent=None;self.writing=false;self.notice.clear();self.warning.clear();
    }
    fn back(&mut self){
        if self.writing||self.intent.is_some(){return}
        if let Some(t)=self.task.take(){t.cancel();self.notice.clear();return}
        if let Some(Panel::Browser(b))=&mut self.panel&&b.back(){
            self.warning.clear();self.notice.clear();return
        }
        self.stop();
    }
    fn set_error(&mut self,message:String){self.notice.clear();self.warning=message;}
}

impl Desk{
    pub(crate) fn load_patterns(&mut self){
        if self.patterns.loaded||self.patterns.loading.is_some(){return}
        let path=self.data.clone();
        if !path.is_absolute(){self.patterns.loaded=true;self.patterns.read_only=true;return}
        let budget=jobs::budget(self);
        let task=self.resources.queue().and_then(|q|q.submit(Priority::Background,budget,move|ctx|Store::load(&path,budget,ctx)));
        match task{
            Ok(t)=>self.patterns.loading=Some(t),
            Err(e)=>{self.patterns.read_only=true;self.patterns.loaded=true;self.patterns.set_error(e);}
        }
    }
    pub(crate) fn pattern_command(&mut self,code:u16)->bool{
        if !matches!(code,102|103){return false}
        if self.patterns.modal(){return true}
        if code==102{
            if !self.selection_finish(){return true}
            self.finish_ink();
            if self.editor.drawing(){self.message="请先完成当前笔画".into();return true}
        }
        self.load_patterns();
        let panel=if code==102{Panel::Define(Box::new(Define::new(self)))}
            else{Panel::Browser(Box::new(Browser::new(&self.patterns.store,self.current_pattern())))};
        self.patterns.panel=Some(panel);self.context.request_repaint();true
    }
    pub(crate) fn pattern_cancel(&mut self)->bool{
        if !self.patterns.modal(){return false}
        self.patterns.back();true
    }
    fn apply_pattern(&mut self,p:Pattern,mode:Use){
        let title=p.name.clone();
        self.fills.set_pattern(p);
        if !self.gradient.modal()&&!self.gallery.open{
            match mode{
                Use::Layer=>{self.gradient_command(101);}
                Use::Stamp=>{self.retouch_command(346);}
                Use::Select=>self.message=format!("已设为当前图案「{title}」"),
            }
        }
        self.context.request_repaint();
    }
    pub(crate) fn tick_patterns(&mut self){
        if !self.patterns.busy()&&!self.patterns.modal(){return}
        let mut state=std::mem::take(&mut self.patterns);
        let accepted=state.tick(self);self.patterns=state;
        if let Some((p,mode))=accepted{self.apply_pattern(p,mode);}
    }
    pub(crate) fn pattern_window(&mut self,ctx:&Context){
        if !self.patterns.modal(){return}
        let mut state=std::mem::take(&mut self.patterns);
        let act=state.draw(self,ctx);
        let immediate=state.accept(self,act);
        self.patterns=state;
        if let Some((p,mode))=immediate{self.apply_pattern(p,mode);}
    }
    pub(crate) fn pattern_file(&mut self,event:&Event)->bool{
        let mut state=std::mem::take(&mut self.patterns);
        let handled=state.file(self,event);self.patterns=state;handled
    }
}
