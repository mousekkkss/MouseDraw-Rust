//! Crop tools temporarily reuse the dock, the canvas renderer and its
//! resident pages. The document and original viewport stay unchanged until
//! the complete high-resolution edit is ready to commit.
use super::*;
use crate::dock::chrome::{section,glyph};
use egui::{Sense,Key,Context,Painter,CursorIcon};
use frame::{pt,pos};
use widgets::{icon,color,sep};
use tx::{Pt,Quad,add,sub,mix,center,rectangle};
use std::time::Duration;
pub(crate) mod model;
mod board;
mod controls;
mod sketch;
#[cfg(test)]mod tests;
use model::{Kind,Model,dimensions};
use board::{Drag,Pinch};

pub(super) struct Page{
    target:Target,
    m:Model,
    view:View,
    fit:bool,
    past:Vec<Model>,future:Vec<Model>,change:Option<Model>,
    drag:Option<Drag>,pinch:Option<Pinch>,
    hand:bool,draw:bool,snap:bool,left:bool,inspector:bool,
    corner:usize,hover:Option<Pos2>,
    requested:Option<crop::Trim>,detection:Option<Ticket<[u32;4]>>,
    error:String,tip:Option<String>,pub confirm:bool,
    accept_source:bool,
    sketch:Option<sketch::Sketch>,
}

impl Desk{
    pub(super) fn open_page(&mut self,code:u16){
        self.geometry.page=Some(Box::new(Page::new(self,code)));
        self.message.clear();
    }
    pub(crate) fn page_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        if self.geometry.regions.open(){return self.regions_pointer(p,pos);}
        let Some(page)=&mut self.geometry.page else{return false;};
        if page.drag.is_none()&&page.pinch.is_none()&&(self.input.ui.is_some()||self.context.memory(|m|m.any_popup_open())){return false;}
        let captured=page.pointer(p,pos,self.raw.modifiers,self.android,self.input.space);
        if captured{self.context.request_repaint();}
        captured
    }
    pub(super) fn page_ui(&mut self,ctx:&Context){
        let Some(mut page)=self.geometry.page.take()else{return;};
        if !page.target.matches(self){self.message="原图已改变，取消裁剪预览".into();ctx.request_repaint();return;}
        if page.show(self,ctx){self.geometry.page=Some(page);}
        else{self.input.hover=None;ctx.request_repaint();}
    }
}

impl Page{
    fn new(d:&Desk,code:u16)->Self{
        let doc=d.editor.doc();
        let mut m=Model::new(Kind::get(code),doc);
        let sketch=(d.creative_active()&&matches!(code,60|62|64|268)).then(||sketch::Sketch::new(&mut m));
        let view=View::new(doc.dimensions());
        Self{target:Target::new(d),m,view,fit:true,past:vec![],future:vec![],change:None,drag:None,pinch:None,hand:false,draw:false,snap:true,
            left:d.controls.left_handed,inspector:d.size[0] as f32/d.ppp>=690.,corner:0,hover:None,
            requested:None,detection:None,error:String::new(),tip:None,confirm:false,accept_source:false,sketch}
    }
    fn remember(&mut self,old:Model){
        if self.m==old{return;}
        if self.past.len()>=128{self.past.remove(0);}
        self.past.push(old);self.future.clear();self.error.clear();
        if self.m.trim!=old.trim||self.m.kind!=old.kind{self.requested=None;self.detection=None;}
    }
    fn finish_change(&mut self){
        if let Some(old)=self.change.take(){self.remember(old);}
    }
    pub fn interrupt(&mut self){
        if let Some(old)=self.drag.take(){self.m=old.m;}
        self.pinch=None;self.tip=None;self.hover=None;
        self.finish_change();
    }
    pub fn history(&mut self,redo:bool){
        if self.drag.is_some(){self.interrupt();return;}
        self.finish_change();
        let (from,to)=if redo{(&mut self.future,&mut self.past)}else{(&mut self.past,&mut self.future)};
        if let Some(m)=from.pop(){
            to.push(std::mem::replace(&mut self.m,m));
            self.requested=None;self.detection=None;self.error.clear();self.tip=None;
        }
    }
    fn refresh_trim(&mut self,d:&Desk){
        if self.m.kind!=Kind::Trim{self.requested=None;self.detection=None;return;}
        let method=self.m.trim;
        if self.requested!=Some(method){
            self.requested=Some(method);
            self.detection=None;self.error.clear();
            let doc=d.editor.doc().clone();
            match d.resources.queue().and_then(|q|q.submit(Priority::Interactive,4<<20,move|ctx|
                method.detect(&doc,&Work::new(ctx,4<<20)))){
                Ok(job)=>self.detection=Some(job),
                Err(e)=>self.error=e,
            }
        }
        if let Some(job)=&mut self.detection{
            if let Some(result)=job.try_take(){
                self.detection=None;
                match result{
                    Ok(b)=>self.m.rect=b.map(f64::from),
                    Err(e)=>self.error=e,
                }
            }else{d.context.request_repaint_after(Duration::from_millis(20));}
        }
    }
    fn allowed(&self)->bool{
        let m=self.m;
        if m.kind==Kind::Trim&&(self.requested!=Some(m.trim)||self.detection.is_some()||!self.error.is_empty()){return false;}
        tx::convex(m.crop_quad())&&self.drag.is_none()
    }
    fn keys(&mut self,ctx:&Context){
        if ctx.wants_keyboard_input()||ctx.memory(|m|m.any_popup_open()){return;}
        let m=ctx.input(|i|i.modifiers);
        let key=|v|ctx.input(|i|i.key_pressed(v));
        if key(Key::Enter){self.confirm=true;}
        if m.command&&key(Key::Z){self.history(m.shift);}
        if m.command&&key(Key::Y){self.history(true);}
        if key(Key::Num0)&&m.command{self.fit=true;}
        if !m.command&&key(Key::O){self.m.grid=(self.m.grid+1)%model::GRIDS.len();}
        if self.sketch.is_some()&&self.m.kind==Kind::Level{return;}
        if self.m.kind.frame()||self.m.kind==Kind::Canvas{
            let delta=[i32::from(key(Key::ArrowRight))-i32::from(key(Key::ArrowLeft)),i32::from(key(Key::ArrowDown))-i32::from(key(Key::ArrowUp))];
            if delta!=[0;2]{
                let before=self.m;
                let d=delta.map(|v|f64::from(v)*if m.shift{10.}else{1.});
                if self.m.kind==Kind::Perspective{
                    self.m.quad[self.corner]=self.m.bound(add(self.m.quad[self.corner],d));
                }else{self.m.translate(d);}
                self.remember(before);
            }
        }
    }
    fn show(&mut self,d:&mut Desk,ctx:&Context)->bool{
        if self.sketch.is_some(){return self.sketch_page(d,ctx);}
        self.keys(ctx);
        self.refresh_trim(d);
        let before=self.m;
        let mut close=false;let mut history=None;
        let screen=ctx.screen_rect().size().max(vec2(228.,176.));
        let narrow=screen.x<655.||screen.y>screen.x*1.26;
        let touch=d.android||screen.x<780.;
        let action=egui::Modal::new("page-tools".into()).frame(egui::Frame::NONE).show(ctx,|ui|{
            let c=color(ui);
            let (outer,_)=ui.allocate_exact_size(screen,Sense::hover());
            ui.painter().rect_filled(outer,0.,c.sheet);
            let header_h=if touch{54.}else{48.};
            let header=Rect::from_min_size(outer.min,vec2(screen.x,header_h));
            let footer=Rect::from_min_max(outer.left_bottom()-vec2(0.,if touch{40.}else{34.}),outer.max);
            let content=Rect::from_min_max(header.left_bottom(),footer.right_top());
            let mut board=content;
            let mut panel=content;
            if self.inspector{
                if narrow{
                    panel.min.y=panel.bottom()-(content.height()*0.42).clamp(60.,410.);
                    board.max.y=panel.top()-1.;
                }else{
                    let width=(screen.x*0.256).clamp(286.,356.);
                    if self.left{panel.max.x=content.left()+width;board.min.x=panel.right()+1.;}
                    else{panel.min.x=content.right()-width;board.max.x=panel.left()-1.;}
                }
                ui.painter().rect_filled(panel,0.,c.sheet);
                self.settings(d,&mut section(ui,"page-panel",panel.shrink2(vec2(12.,8.))),touch);
            }
            self.header(d,&mut section(ui,"page-top",header.shrink2(vec2(8.,0.))),touch,&mut close,&mut history);
            self.board(d,ui,board,touch);
            self.footer(&mut section(ui,"page-bottom",footer.shrink2(vec2(8.,0.))),touch);
            for y in [header.bottom(),footer.top()]{ui.painter().hline(outer.x_range(),y,Stroke::new(1.,c.edge));}
        });
        if action.should_close()||close{return false;}
        if self.accept_source{d.edit_pixels("显示全部像素",crop::reveal);return false;}
        if self.m!=before&&self.drag.is_none(){
            self.change.get_or_insert(before);
            self.m.normalize();
            self.error.clear();
            ctx.request_repaint();
        }
        if !ctx.input(|i|i.pointer.any_down()){self.finish_change();}
        if let Some(redo)=history{self.history(redo);}
        if std::mem::take(&mut self.confirm)&&self.allowed(){
            let plan=self.m.plan(d.color,d.background);
            let label=self.m.kind.label();
            let action=d.action_frame(self.m,plan);
            d.edit_recorded(label,action,move|doc,w|plan.apply(doc,w));
            if !d.edits.busy(){self.error=d.message.clone();return true;}
            return false;
        }
        true
    }
}
