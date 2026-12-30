//! A local, editable construction over a drawing. A stamp creates a normal
//! brush transaction. The handles, editable geometry and their small undo
//! stack are private to the current document and do not enter its image.
use crate::{Phase,Pointer,Source,View,desk::Desk};
use egui::{Align2,Color32 as C,FontId,Pos2,Rect,Stroke,Ui,Vec2,pos2,vec2};
use mousedraw_canvas::{InkPoint,StrokeSpec,Tool};
use std::collections::{BTreeMap,VecDeque};

pub(crate) mod geometry;
mod track;
mod draw;
mod input;
mod stamp;
use geometry::{Block,Bow,Draft,Knot,Ring,MAX_NODES};

#[derive(Clone,Copy,Debug,PartialEq,Eq,PartialOrd,Ord,Hash)]
pub enum Shape{Pen,Rectangle,Arc,Line,Circle,Path}

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Control{
    New,Node(usize),Handle(usize,bool),Block(usize),Bow(usize),Ring(usize),Curve(usize),Move,
    Close,Lock,Stamp,Done,Undo,Redo,
}
#[derive(Clone,Copy)]
struct Grip{
    kind:Control,
    anchor:Pos2,
    at:Pos2,
}
struct Grab{
    source:Source,id:u64,kind:Control,start:Pos2,
    before:Draft,dragged:bool,
}
#[derive(Default)]
struct Sheet{
    draft:Draft,
    past:VecDeque<Draft>,
    future:Vec<Draft>,
    stamped:Option<Draft>,
}
impl Sheet{
    fn already_stamped(&self)->bool{
        self.stamped.as_ref().is_some_and(|s|s.same_outline(&self.draft))
    }
    fn replace(&mut self,draft:Draft){
        if draft==self.draft{return;}
        if self.past.len()==32{self.past.pop_front();}
        self.past.push_back(std::mem::replace(&mut self.draft,draft));
        self.future.clear();
    }
    fn step(&mut self,redo:bool)->bool{
        if redo{
            let Some(value)=self.future.pop()else{return false;};
            self.past.push_back(std::mem::replace(&mut self.draft,value));
        }else{
            let Some(value)=self.past.pop_back()else{return false;};
            self.future.push(std::mem::replace(&mut self.draft,value));
        }
        true
    }
}
type Owner=(u64,[u32;2],Shape);

#[derive(Default)]
pub struct Drafting{
    shape:Option<Shape>,
    owner:Option<Owner>,
    other:BTreeMap<Owner,Sheet>,
    sheet:Sheet,
    grab:Option<Grab>,
    follow:Option<track::Track>,
    cache:Option<stamp::Preview>,
}
impl Drafting{
    pub(crate) fn unstamped(&self, project: u64) -> bool {
        self.owner.is_some_and(|(key, _, kind)| key == project && kind != Shape::Pen)
            && (self.grab.is_some()
                || self.sheet.draft.anchor().is_some() && !self.sheet.already_stamped())
    }
    pub fn shape(&self)->Option<Shape>{self.shape}
    pub fn captured(&self)->bool{self.grab.is_some()}
    pub(crate) fn following(&self)->bool{self.follow.is_some()}
    pub(crate) fn pen_locked(&self)->bool{self.shape==Some(Shape::Pen)&&self.sheet.draft.locked}
    fn switch(&mut self,key:u64,size:[u32;2]){
        let owner=self.shape.map(|s|(key,size,s));
        if owner==self.owner{return;}
        self.abort();
        self.follow=None;
        self.cache=None;
        if let Some(previous)=self.owner{
            self.other.insert(previous,std::mem::take(&mut self.sheet));
        }
        self.owner=owner;
        self.sheet=owner.and_then(|o|self.other.remove(&o)).unwrap_or_default();
        if self.other.len()>24{self.other.pop_first();}
    }
    fn abort(&mut self)->bool{
        let Some(g)=self.grab.take()else{return false;};
        self.sheet.draft=g.before;
        true
    }
}
impl Desk{
    fn drafting_sync(&mut self){
        self.drafting.switch(self.projects.current.key,self.editor.doc().dimensions());
    }
    pub(crate) fn drafting_select(&mut self,shape:Option<Shape>){
        if self.input.contact.is_some(){return;}
        self.drafting_interrupt();
        self.drafting.shape=shape;
        self.drafting_sync();
        self.context.request_repaint();
    }
    pub(crate) fn drafting_interrupt(&mut self){
        self.drafting.follow=None;
        self.drafting.abort();
    }
    pub(crate) fn drafting_cancel(&mut self)->bool{
        if self.drafting.abort(){self.context.request_repaint();return true;}
        if self.input.contact.is_some()||self.drafting.shape.is_none(){return false;}
        self.drafting_select(None);
        true
    }
    /// Undo and redo of control positions leave document history unchanged.
    pub(crate) fn drafting_step(&mut self,redo:bool)->bool{
        if self.drafting.shape.is_none()||self.input.contact.is_some()||self.drafting.captured(){return false;}
        self.drafting_sync();
        let changed=self.drafting.sheet.step(redo);
        if changed{self.context.request_repaint();}
        changed
    }
    pub(crate) fn drafting_overlay(&mut self,ui:&mut Ui){
        let Some(mode)=self.drafting.shape else{return;};
        if !self.input.ink_tool(){return;}
        self.drafting_sync();
        let locked=self.drafting.sheet.draft.locked;
        let path=self.drafting.sheet.draft.points(0.18);
        let clip=ui.clip_rect().intersect(self.view.rect);
        if !clip.is_positive(){return;}
        let p=ui.painter().with_clip_rect(clip);
        if path.is_empty(){
            let hint=match mode{Shape::Pen=>"轻点添加角点，按住拖动添加平滑点",
                Shape::Rectangle=>"拖动两个对角确定矩形",Shape::Arc=>"先拖出弦，再拖动中点调节弧度",
                Shape::Line=>"拖出线段，移动端点或中心调整",Shape::Circle=>"从圆心向外拖动，调整半径",
                Shape::Path=>"轻点添加节点，拖动手柄调整弧度，盖印保留副本"};
            let at=clip.center_top()+vec2(0.,56.);
            let text=p.layout_no_wrap(hint.to_owned(),FontId::proportional(13.),C::WHITE);
            let size=text.size();
            p.rect_filled(Rect::from_center_size(at,size+vec2(24.,14.)),9.,C::from_black_alpha(180));
            p.galley(at-size*0.5,text,C::WHITE);
        }else if path.len()>1{
            if mode!=Shape::Pen&&!self.drafting.sheet.already_stamped(){
                self.drafting_preview(&p,&path);
            }
            let alpha=if locked{if self.input.contact.is_some(){39}else{82}}else{196};
            let points:Vec<_>=path.into_iter().map(|q|self.view.screen(q)).collect();
            let line=C::from_rgba_unmultiplied(92,174,255,alpha);
            p.add(egui::Shape::line(points,Stroke::new(1.25,line)));
        }
        if self.input.contact.is_none(){
            self.drafting.draw(&p,&self.view,mode);
        }
    }
}

#[cfg(test)]
mod tests;
