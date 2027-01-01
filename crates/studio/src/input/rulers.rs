use super::*;
use mousedraw_rulers::{Output,Viewport,Tool as Ruler};
use std::time::Instant;

impl Desk{
    pub(crate) fn ruler_intermediate(&mut self,point:InkPoint){
        if self.input.trace.is_some(){self.route_ruler_point(point,None);}
        else{self.paint.point(&mut self.editor,point);}
    }
    pub(super) fn start_ruler_trace(&mut self,down:InkPoint){
        self.input.trace=None;
        if self.drafting.following(){self.paint.constrain_preview();}
        if !self.tracing.active(){return;}
        let pixel=1./self.view.zoom;
        self.input.trace=if self.guide_locked()||self.drafting.following(){
            self.tracing.begin_auxiliary(down,pixel)
        }else{
            self.tracing.begin_ink(down,pixel)
        };
        if self.input.trace.is_some(){self.paint.constrain_preview();}
    }
    fn send_ruler(&mut self,event:Output,release:Option<Instant>){
        match event{
            Output::Point(p)=>self.paint.point(&mut self.editor,p),
            Output::Gap(p)=>self.paint.resume_segment(&mut self.editor,p),
            Output::Up(p)=>self.paint.release_at(&mut self.editor,p,release.unwrap_or_else(Instant::now)),
        }
    }
    pub(crate) fn flush_ruler_pending(&mut self){
        if let Some(trace)=self.input.trace.take(){
            trace.flush_pending(|event|self.send_ruler(event,None));
        }
    }
    pub(super) fn route_ruler_point(&mut self,point:InkPoint,release:Option<Instant>){
        let Some(mut trace)=self.input.trace.take()else{return;};
        let send=|event|self.send_ruler(event,release);
        if release.is_some(){
            trace.finish(point,send);
        }else{
            trace.push(point,send);
            self.input.last=Some(trace.last());
            self.input.trace=Some(trace);
        }
    }
    pub(super) fn ruler_finger_navigation(&self)->bool{
        self.tracing.active()&&self.tracing.settings().tool!=Ruler::Off&&self.input.ink_tool()
    }
    pub(super) fn grab_ruler(&mut self,p:Pointer,at:Pos2)->bool{
        if p.source==Source::Finger||!self.input.ink_tool()||
            self.tracing.awaiting_axis()&&!self.view.hit(at){return false;}
        let q=self.view.document(at);
        let view=self.ruler_viewport();
        if !self.tracing.begin_adjust([q.x,q.y],view){return false;}
        self.input.ruler_drag=Some((p.source,p.id));
        self.input.hover=None;
        self.input.trace=None;
        self.raw.events.push(egui::Event::PointerGone);
        self.timing.control();
        self.context.request_repaint();
        true
    }
    pub(super) fn move_ruler(&mut self,p:Pointer,at:Pos2){
        if self.input.ruler_drag!=Some((p.source,p.id)){return;}
        let q=self.view.document(at);
        match p.phase{
            Phase::Move=>{self.tracing.adjust([q.x,q.y]);}
            Phase::Up=>{
                self.tracing.end_adjust([q.x,q.y]);
                self.input.ruler_drag=None;
            }
            Phase::Cancel=>{self.cancel_ruler_drag();}
            _=>return,
        }
        self.timing.control();
        self.context.request_repaint();
    }
    pub(crate) fn cancel_ruler_drag(&mut self)->bool{
        if self.input.ruler_drag.take().is_none(){return false;}
        self.tracing.cancel_adjust();
        self.context.request_repaint();
        true
    }
    pub(crate) fn ruler_viewport(&self)->Viewport{
        let r=self.view.rect;
        let doc=|p|{let q=self.view.document(p);[q.x,q.y]};
        Viewport::new(doc(r.left_top()),doc(r.right_top()),doc(r.left_bottom()),[r.width(),r.height()])
    }
}

#[cfg(test)]
mod tests;
