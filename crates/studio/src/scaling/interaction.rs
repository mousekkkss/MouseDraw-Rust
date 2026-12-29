use super::*;

pub(super) enum Drag{
    Handle{at:Pos2,old:State,id:u8},
    Pan{at:Pos2,from:Vec2},
    Paint(Mark),
}
impl Session{
    pub(super) fn world(&self,p:Pos2)->Point{
        [(p.x-self.paper.left())as f64/self.paper.width()as f64*self.setup.size[0]as f64,
         (p.y-self.paper.top())as f64/self.paper.height()as f64*self.setup.size[1]as f64]
    }
    pub(super) fn screen_at(&self,[x,y]:Point)->Pos2{
        self.paper.left_top()+vec2(x as f32/self.setup.size[0]as f32*self.paper.width(),y as f32/self.setup.size[1]as f32*self.paper.height())
    }
    pub(super) fn area(&self,r:seams::Rect)->Rect{
        Rect::from_min_max(self.screen_at([r.x,r.y]),self.screen_at([r.x+r.w,r.y+r.h]))
    }
    pub(super) fn layout(&mut self,rect:Rect){
        self.screen=rect;
        let canvas=vec2(self.setup.size[0]as f32,self.setup.size[1]as f32);
        let focus=if self.focus{vec2(self.q.source.w as f32,self.q.source.h as f32)}else{canvas};
        let offset=if self.focus{vec2(self.q.source.x as f32,self.q.source.y as f32)}else{Vec2::ZERO};
        let zoom=((rect.width()-32.)/focus.x).min((rect.height()-32.)/focus.y).max(0.0001)*self.zoom;
        self.pan=self.pan.clamp(-(canvas*zoom),canvas*zoom);
        let min=rect.center()-(focus*0.5+offset)*zoom+self.pan;
        self.paper=Rect::from_min_size(min,canvas*zoom);
    }
    pub(super) fn magnify(&mut self,factor:f32,at:Pos2){
        let old=self.zoom;
        self.zoom=(self.zoom*factor).clamp(0.15,32.);
        self.pan+=(at-self.screen.center()-self.pan)*(1.-self.zoom/old);
    }
    fn dot(&self,p:Pos2,pressure:f32)->Dot{
        Dot{point:self.world(p).map(|n|n.clamp(-131072.,131072.)),
            pressure:if self.pressure&&pressure.is_finite()&&pressure>0.{pressure.clamp(0.025,1.)}else{1.}}
    }
    fn begin(&mut self,p:Pos2,pressure:f32,pan:bool,erase:bool){
        if self.drag.is_some()||!self.screen.contains(p)||!self.paper.is_positive(){return;}
        let tool=if pan{Tool::Pan}else if erase{Tool::Brush(Pen::Erase)}else{self.tool};
        self.drag=Some(match tool{
            Tool::Resize=>{
                let id=(0..9u8).filter(|&i|i!=4).filter_map(|i|{
                    let distance=self.screen_at(self.q.target.reference(i)).distance(p);
                    (distance<=12.).then_some((i,distance))
                }).min_by(|a,b|a.1.total_cmp(&b.1)).map(|(id,_)|id);
                if let Some(id)=id.or_else(||self.area(self.q.target).contains(p).then_some(4)){
                    Drag::Handle{at:p,old:self.q.clone(),id}
                }else{Drag::Pan{at:p,from:self.pan}}
            }
            Tool::Pan=>Drag::Pan{at:p,from:self.pan},
            Tool::Brush(pen)=>Drag::Paint(Mark{pen,size:self.size,opacity:self.opacity,points:vec![self.dot(p,pressure)]}),
        });
    }
    fn motion(&mut self,p:Pos2,pressure:f32,modifiers:egui::Modifiers,now:f64){
        let dot=self.dot(p,pressure);
        let scale=self.setup.size[0] as f64/self.paper.width()as f64;
        let Some(drag)=&mut self.drag else{return;};
        match drag{
            Drag::Pan{at,from}=>self.pan=*from+p.to_vec2()-at.to_vec2(),
            Drag::Paint(mark)=>{
                let last=mark.points[mark.points.len()-1];
                let gap=(dot.point[0]-last.point[0]).hypot(dot.point[1]-last.point[1]);
                if mark.points.len()<16_384&&gap>(mark.size as f64*0.01).clamp(0.1,2.){mark.points.push(dot);}
            }
            Drag::Handle{at,old,id}=>{
                let delta=p-*at;
                let previous=self.q.target;
                self.q.target=old.target;
                self.q.drag(*id,[delta.x as f64*scale,delta.y as f64*scale],modifiers.shift,modifiers.alt||self.centered,self.snap);
                if self.q.target!=previous{self.changed(now);}
            }
        }
    }
    fn end(&mut self,now:f64){
        self.pen=None;
        match self.drag.take(){
            Some(Drag::Handle{old,..})=>self.push(old,now),
            Some(Drag::Paint(mark))=>{
                let old=self.q.clone();
                if let Err(e)=self.q.guard.add(mark){self.error=e;}
                else{self.push(old,now);}
            }
            _=>{}
        }
    }
    pub(super) fn cancel_drag(&mut self){
        match self.drag.take(){
            Some(Drag::Pan{from,..})=>self.pan=from,
            Some(Drag::Handle{old,..})=>{self.q=old;self.changed(0.);}
            _=>{}
        }
        self.pen=None;
    }
    pub(super) fn interact(&mut self,ui:&Ui,response:&egui::Response,now:f64){
        if self.pen.is_some(){return;}
        let (p,start,down,released,pan,zoom,scroll,modifiers)=ui.input(|i|(
            i.pointer.interact_pos(),i.pointer.any_pressed(),i.pointer.any_down(),i.pointer.any_released(),
            i.key_down(Key::Space)||i.pointer.middle_down()||i.pointer.secondary_down(),
            i.zoom_delta(),i.smooth_scroll_delta.y,i.modifiers));
        if response.hovered()&&let Some(at)=p{
            self.hover=Some(at);
            if !down&&(zoom!=1.||scroll.abs()>0.01){
                let factor=if zoom!=1.{zoom}else{(scroll*0.003).exp()};
                self.magnify(factor.clamp(0.4,2.5),at);
            }
        }else if !down{self.hover=None;}
        if let Some(p)=p{
            if start&&response.contains_pointer(){self.begin(p,1.,pan,false);}
            if self.drag.is_some()&&(down||released){self.motion(p,1.,modifiers,now);}
        }
        if self.drag.is_some()&&!down{
            if released{self.end(now);}else{self.cancel_drag();}
        }
    }
}

impl Desk{
    /// Capture stylus pressure on the protection canvas only. Buttons, touch
    /// navigation and mouse gestures still use the normal egui event route.
    pub fn scale_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        let Some(s)=self.scaling.dialog.as_mut()else{return false;};
        if s.final_job.is_some(){return false;}
        if s.pen.is_some_and(|id|id!=p.id){return true;}
        if !matches!(p.source,Source::Pen|Source::Eraser)||!matches!(s.tool,Tool::Brush(_)){return false;}
        let captured=s.pen==Some(p.id);
        match p.phase{
            Phase::Down if s.drag.is_none()&&s.screen.contains(pos)&&s.paper.is_positive()=>{
                s.begin(pos,p.pressure,false,p.source==Source::Eraser);
                s.pen=Some(p.id);s.hover=Some(pos);
            }
            Phase::Move if captured=>{
                s.motion(pos,p.pressure,self.context.input(|i|i.modifiers),self.now);s.hover=Some(pos);
            }
            Phase::Up if captured=>{
                if p.pressure>0.{s.motion(pos,p.pressure,self.context.input(|i|i.modifiers),self.now);}
                s.end(self.now);
            }
            Phase::Cancel|Phase::Leave if captured=>{s.cancel_drag();s.hover=None;}
            _=>return false,
        }
        self.context.request_repaint();true
    }
}
