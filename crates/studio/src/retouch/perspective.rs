//! Perspective-plane editor. Gesture updates mutate an isolated scene. Only
//! an accepted, revision-matched worker result can publish document state.
use super::*;
use mousedraw_filters::{perspective as vp,icc};
use vp::{Point,Plane,Scene,Book,Trace,Item,Ink,Texture,Paste,Area,Fit,Format,Settings,Healing,CORNERS};
use mousedraw_canvas::{Coord,rgba8,rgba16};
use std::sync::Arc;
use egui::{Key,Vec2,Align,Align2,FontId,Layout,Sense};
use crate::dock::chrome::{Chrome,cell,section,label};
use crate::retouch::healing::pick;
mod workspace;
mod file;
mod motion;
mod board;
mod controls;
mod dialog;
#[cfg(test)]mod tests;
use motion::Gesture;
use workspace::{Task,Work};

#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum Tool{Define,Edit,Select,Paste,Paint,Erase,Clone,Measure,Hand}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum Page{Face,Paste,Brush,Measure,Output}
#[derive(Clone,Copy,PartialEq,Eq,Debug)]
enum SourceChoice{Clipboard,Selection,Merged,Layer(u64),Marquee,Pattern,Copied}
#[derive(Clone,Copy,PartialEq,Eq)]
enum Constraint{Free,Length,Angle}
impl Tool{
    fn ink(self)->bool{matches!(self,Self::Paint|Self::Erase|Self::Clone)}
    fn page(self)->Page{match self{
        Self::Define|Self::Edit|Self::Hand=>Page::Face,Self::Select|Self::Paste=>Page::Paste,
        Self::Measure=>Page::Measure,_=>Page::Brush,
    }}
}
#[derive(Clone,Default)]
struct Edit{
    scene:Scene,selected:Option<usize>,gauge:Option<usize>,area:Option<(String,Area)>,
}
impl Edit{
    fn plane(&self)->Result<&Plane,String>{self.scene.book.current().ok_or_else(||"请先创建或选择一个平面".into())}
    fn editable(&self)->Result<&Plane,String>{let p=self.plane()?;p.editable()?;Ok(p)}
    fn choose(&mut self,id:String){
        self.scene.book.active=id.clone();
        self.gauge=self.scene.book.current().and_then(|p|p.gauges.len().checked_sub(1));
        self.selected=self.scene.art.iter().rposition(|a|a.plane==id&&matches!(&a.item,Item::Paste(_)));
    }
    fn activate(&mut self){self.choose(self.scene.book.active.clone())}
    fn show_area(&self)->Option<Area>{self.area.as_ref().filter(|(key,_)|*key==self.scene.book.active).map(|v|v.1)}
    fn source(&self)->Result<vp::Input,String>{
        let (key,area)=self.area.as_ref().ok_or("请先使用平面选框")?;
        let plane=self.scene.book.items.iter().find(|p|p.id==*key).ok_or("原选框平面已移除")?;
        Ok(vp::Input::Surface(Box::new(plane.clone()),*area))
    }
    fn add_stamp(&mut self,texture:Texture,fit:Fit)->Result<(),String>{
        let p=self.editable()?;
        let paste=Paste::new(p,texture,fit);
        let id=p.id.clone();
        self.selected=Some(self.scene.push(id,Item::Paste(Box::new(paste)))?);Ok(())
    }
    fn delete(&mut self,page:Page)->Result<(),String>{
        let p=self.editable()?;
        match page{
            Page::Paste=>{
                if let Some(i)=self.selected.filter(|i|*i<self.scene.art.len()){
                    self.scene.art.remove(i);self.activate();
                }else{self.area=None;}
            }
            Page::Measure=>{
                let i=self.gauge.filter(|&i|i<p.gauges.len()).ok_or("请选择测量线")?;
                let plane=self.scene.book.current_mut().ok_or("请选择平面")?;
                Arc::make_mut(&mut plane.gauges).remove(i);
                self.gauge=plane.gauges.len().checked_sub(1);
            }
            _=>{
                if self.show_area().is_some(){self.area=None}
                self.scene.remove_plane();self.activate();
            }
        }
        Ok(())
    }
}
#[derive(Default)]
struct History{
    edit:Edit,undo:VecDeque<Edit>,redo:Vec<Edit>,recent:Option<(u8,f64)>,
}
impl History{
    fn push(&mut self,next:Edit,time:Option<(u8,f64)>){
        let merge=self.recent.zip(time).is_some_and(|((i,a),(j,b))|i==j&&b>=a&&b-a<0.38);
        let before=std::mem::replace(&mut self.edit,next);
        if !merge{
            if self.undo.len()>=60{self.undo.pop_front();}
            self.undo.push_back(before);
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
struct CloneSource{
    face:String,from:Point,to:Option<Point>,texture:Texture,
}
struct Pen{
    size:f32,opacity:f32,hardness:f32,color:[u8;3],current:bool,pressure:bool,aligned:bool,
    sampling:bool,source:Option<CloneSource>,heal:Healing,stylus_only:bool,
}
impl Pen{
    fn brush(&self,d:&Desk)->Brush{
        let mut b=if self.current{d.brushes[0].clone()}else{Brush::default()};
        b.size=self.size;b.opacity=self.opacity*0.01;b.hardness=self.hardness*0.01;
        b.pressure_size=self.pressure;b
    }
}
pub(super) struct Panel{
    stamp:Stamp,size:Coord,history:History,tool:Tool,page:Page,pen:Pen,
    snap:bool,hidden:bool,fit:Fit,source:SourceChoice,trim:bool,copied:Option<Texture>,
    corner:usize,pending:Vec<Point>,constraint:Constraint,known:f64,
    settings:Settings,ruler:bool,format:Format,side:u32,
    backdrop:Option<vp::Backdrop>,original:Option<TextureHandle>,preview:Option<TextureHandle>,ticket:Option<Ticket<(egui::ColorImage,bool,vp::Backdrop)>>,debounce:Option<f64>,
    task:Option<Ticket<Work>>,intent:bool,warning:String,notice:String,pub(super) closed:bool,
    pan:Vec2,zoom:f32,scale:f32,gesture:Option<Gesture>,frame:Option<u64>,
}
impl Panel{
    pub(super) fn new(d:&Desk)->Result<Self,String>{
        let doc=d.editor.doc();let book=Book::load(doc)?;
        let mut history=History::default();history.edit.scene.book=book;
        history.edit.activate();
        let current=&d.brushes[0];
        let source=if d.edits.clipboard().is_some(){SourceChoice::Clipboard}else if doc.selection.is_some(){SourceChoice::Selection}
            else if doc.active_layer().group{SourceChoice::Merged}else{SourceChoice::Layer(doc.active)};
        let tool=if history.edit.scene.book.items.is_empty(){Tool::Define}else{Tool::Edit};
        let pen=Pen{size:current.size.clamp(0.2,1600.),opacity:current.opacity*100.,hardness:current.hardness*100.,
            color:d.color,current:false,pressure:current.pressure_size,aligned:true,sampling:false,source:None,heal:Healing::Off,stylus_only:false};
        Ok(Self{stamp:Stamp::new(d),size:doc.dimensions(),history,tool,page:Page::Face,pen,
            snap:false,hidden:false,fit:Fit::Contain,source,trim:true,copied:None,corner:0,pending:vec![],constraint:Constraint::Free,known:100.,
            settings:Settings{mobile:d.android,..Default::default()},ruler:false,format:Format::Png,side:2048,
            backdrop:None,original:None,preview:None,ticket:None,debounce:Some(0.),task:None,intent:false,warning:String::new(),notice:String::new(),closed:false,
            pan:Vec2::ZERO,zoom:1.,scale:1.,gesture:None,frame:None})
    }
    fn blocked(&self)->bool{self.task.is_some()||self.intent}
    pub(super) fn busy(&self)->bool{self.debounce.is_some()||self.ticket.is_some()||self.blocked()}
    pub(super) fn reset(&mut self){self.original=None;self.preview=None;self.schedule(0.);}
    pub(super) fn cancel(&mut self){
        if let Some(t)=self.ticket.take(){t.cancel();}
        if let Some(t)=self.task.take(){t.cancel();}
        self.intent=false;self.closed=true;
    }
    fn select(&mut self,tool:Tool){
        self.tool=tool;self.gesture=None;self.warning.clear();self.notice.clear();
        if tool!=Tool::Hand{self.page=tool.page()}
        if tool!=Tool::Define{self.pending.clear()}
        if tool!=Tool::Clone{self.pen.sampling=false}
    }
    fn set_page(&mut self,page:Page){
        if page!=Page::Output&&(self.tool.page()!=page||self.tool==Tool::Hand){
            self.select(match page{
                Page::Face=>if self.history.edit.scene.book.items.is_empty(){Tool::Define}else{Tool::Edit},
                Page::Paste=>Tool::Paste,Page::Brush=>Tool::Paint,Page::Measure=>Tool::Measure,Page::Output=>unreachable!(),
            })
        }
        self.page=page;
    }
    fn change(&mut self,next:Edit,merge:Option<u8>,d:&Desk){
        let old=&self.history.edit.scene;
        let moved=old.book.active!=next.scene.book.active;
        let render=!next.scene.art.is_empty()||!old.art.is_empty();
        self.history.push(next,merge.map(|i|(i,d.now)));
        if moved{self.corner=0;}
        self.warning.clear();self.notice.clear();
        if render{self.schedule(d.now)}
    }
    fn edit(&mut self,d:&Desk,f:impl FnOnce(&mut Edit)->Result<(),String>){
        let mut next=self.history.edit.clone();
        match f(&mut next){Ok(())=>self.change(next,None,d),Err(e)=>self.warning=e}
    }
    fn step(&mut self,d:&Desk,redo:bool){
        if self.gesture.take().is_some(){return}
        if !redo&&self.pending.pop().is_some(){return}
        if self.history.step(redo){self.warning.clear();self.schedule(d.now);}
    }
    fn delete(&mut self,d:&Desk){
        if self.pending.pop().is_some(){return}
        let page=self.page;
        self.edit(d,move|v|v.delete(page));
        if self.history.edit.scene.book.items.is_empty(){self.select(Tool::Define)}
    }
}
impl Desk{
    pub(super) fn tick_planes(&mut self){
        if let Some(mut panel)=self.retouch.plane.take(){
            panel.poll(self);
            if !panel.closed{self.retouch.plane=Some(panel)}
        }
    }
    pub(super) fn plane_window(&mut self,ctx:&Context){
        if let Some(mut panel)=self.retouch.plane.take(){
            panel.window(self,ctx);
            if !panel.closed{self.retouch.plane=Some(panel)}
        }
    }
}
impl Retouch{
    pub fn paints_planes(&self)->bool{self.plane.is_some()}
    #[cfg(test)]
    pub(crate) fn perspective_preview_ready(&self)->Result<bool,String>{
        let Some(p)=&self.plane else{return Err("消失点未打开".into())};
        if p.busy(){return Ok(false)}
        if p.preview.is_none()||!p.warning.is_empty(){return Err(p.warning.clone())}
        Ok(true)
    }
}
