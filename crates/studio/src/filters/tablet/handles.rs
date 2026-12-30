use super::*;

#[derive(Clone,Copy)]
pub(super) struct Drag{
    owner:(Source,u64),
    at:Pos2,
    kind:Target,
}
#[derive(Clone,Copy)]
enum Target{
    Point(usize),
    Chart(Vec2),
    Center(Vec2),
    Ring(bool),
    Tilt,
    Pan(Vec2),
}
fn center(v:&View,f:fx::Focus)->Pos2{
    v.screen(pos2(v.size.x*f.center[0]as f32,v.size.y*f.center[1]as f32))
}
fn local(v:&View,p:Pos2)->[f64;2]{
    let z=v.document(p);
    [(z.x/v.size.x).clamp(0.,1.)as f64,(z.y/v.size.y).clamp(0.,1.)as f64]
}
fn axis(v:&View,angle:f64)->Vec2{
    let dir=Vec2::angled(angle as f32);
    (v.screen((v.size*0.5+dir*80.).to_pos2())-v.screen((v.size*0.5).to_pos2())).normalized()
}
fn distance(f:fx::Focus,v:&View,point:Pos2)->f32{
    let a=point-center(v,f);
    if let Some(angle)=f.band{axis(v,angle).rot90().dot(a).abs()}else{a.length()}
}
fn extent(v:&View)->f32{(v.size.x.min(v.size.y)*v.zoom).max(1.)}
fn tilt_pos(v:&View,f:fx::Focus,angle:f64,l:Layout)->Pos2{
    center(v,f)+axis(v,angle)*(0.3*extent(v)).clamp(58.*l.scale,150.*l.scale)
}
fn normal_angle(d:Vec2)->f64{(d.y as f64).atan2(d.x as f64)}
fn focus_hit(f:fx::Focus,v:&View,l:Layout,pt:Pos2)->Option<Target>{
    let slop=20.*l.scale;
    let c=center(v,f);
    if c.distance(pt)<=slop{return Some(Target::Center(pt-c));}
    if let Some(a)=f.band&&pt.distance(tilt_pos(v,f,a,l))<=slop{return Some(Target::Tilt);}
    let r=distance(f,v,pt);
    let i=(r-f.inner as f32*extent(v)).abs();
    let o=(r-f.outer as f32*extent(v)).abs();
    if i.min(o)<=slop{return Some(Target::Ring(i<=o));}
    None
}
impl Panel{
    pub(super) fn process(&mut self,d:&Desk,ui:&Ui,step:&mut Step,v:&mut View,l:Layout){
        let (focused,wheel,hover,space,key)=ui.input(|i|{
            let z=i.key_pressed(egui::Key::Z);
            let y=i.key_pressed(egui::Key::Y);
            (i.focused,i.smooth_scroll_delta.y,i.pointer.hover_pos(),i.key_down(egui::Key::Space),
                (i.modifiers.command&&(z||y)).then_some(y||i.modifiers.shift))
        });
        if !focused{
            self.abort(step,v);return;
        }
        if self.drag.is_none()&&!ui.memory(|m|m.any_popup_open()){
            if let Some(redo)=key{self.history.step(step,redo);self.graph.point=None;}
            if wheel!=0.&&let Some(p)=hover.filter(|&p|!l.blocked(p)&&!(l.curve&&l.graph.contains(p))){
                v.gesture(p,p,(wheel*0.004).exp(),0.);v.constrain_touch();
            }
        }
        for &packet in &d.input.palette_packets{
            let p=pos2(packet.x,packet.y)/d.ppp.max(0.01);
            if packet.phase==Phase::Down&&ui.memory(|m|m.any_popup_open()){continue;}
            self.event(packet,p,v,l,step,space);
        }
        if self.drag.is_some()&&d.input.ui.is_none()&&d.input.palette_packets.is_empty(){self.abort(step,v);}
        if self.drag.is_none()&&ui.input(|i|!i.pointer.any_down()){self.history.finish(step);}
    }
    fn abort(&mut self,s:&mut Step,v:&mut View){
        if let Some(k)=self.drag.take(){
            match k.kind{
                Target::Chart(offset)=>self.graph.offset=offset,
                Target::Pan(pan)=>v.pan=pan,
                Target::Point(_)=>self.graph.point=None,
                _=>{}
            }
        }
        self.history.rollback(s);
    }
    pub(super) fn event(&mut self,e:Pointer,p:Pos2,v:&mut View,l:Layout,s:&mut Step,space:bool){
        if !p.is_finite(){self.abort(s,v);return;}
        if e.phase==Phase::Down{
            if self.drag.is_some()||l.blocked(p)||!v.rect.contains(p){return;}
            self.history.begin(s);
            let kind=if space||e.buttons&6!=0{Target::Pan(v.pan)}
                else if l.curve{
                    let r=l.graph;
                    if let Some(i)=self.graph.nearest(s,l,p){
                        self.graph.point=Some(i);Target::Point(i)
                    }else if r.contains(p){
                        match self.graph.insert(s,r,p){
                            Some(i)=>Target::Point(i),
                            None=>{self.history.rollback(s);return;}
                        }
                    }else if r.expand(21.*l.scale).contains(p){Target::Chart(self.graph.offset)}
                    else{Target::Pan(v.pan)}
                }else if let Some(f)=s.focus{
                    focus_hit(f,v,l,p).unwrap_or_else(||{
                        if e.source!=Source::Finger&&v.hit(p){Target::Center(Vec2::ZERO)}
                        else{Target::Pan(v.pan)}
                    })
                }else{Target::Pan(v.pan)};
            self.drag=Some(Drag{owner:(e.source,e.id),at:p,kind});
            if !matches!(kind,Target::Center(d)if d==Vec2::ZERO){return;}
        }
        let Some(drag)=self.drag else{return;};
        if drag.owner!=(e.source,e.id){return;}
        if matches!(e.phase,Phase::Cancel|Phase::Leave){self.abort(s,v);return;}
        if !matches!(e.phase,Phase::Move|Phase::Up|Phase::Down){return;}
        match drag.kind{
            Target::Chart(offset)=>{
                self.graph.offset=offset+(p-drag.at);
                self.graph.offset=Layout::new(l.screen,self,s).graph.center()-l.screen.center();
            }
            Target::Point(i)=>{
                if p!=drag.at||e.phase!=Phase::Up{self.graph.drag(s,l.graph,i,p);}
            }
            Target::Pan(pan)=>{
                if !v.locked{v.pan=pan+(p-drag.at);v.fitted=false;v.constrain_touch();}
            }
            kind=>if let Some(f)=s.focus.as_mut(){
                match kind{
                    Target::Center(delta)=>f.center=local(v,p-delta),
                    Target::Ring(inner)=>{
                        let radius=(distance(*f,v,p)/extent(v)).clamp(0.,8.)as f64;
                        let gap=(6.*l.scale/extent(v)).min(0.04)as f64;
                        if inner{f.inner=radius.min((f.outer-gap).max(0.));}
                        else{f.outer=radius.max(f.inner+gap).min(8.);}
                    }
                    Target::Tilt=>{
                        let a=v.document(p)-v.document(center(v,*f));
                        if a.length_sq()>0.01{f.band=Some(normal_angle(a));}
                    }
                    _=>{}
                }
                self.last_focus=*f;
            },
        }
        if e.phase==Phase::Up{self.drag=None;self.history.finish(s);}
    }
}
pub(super) fn rings(ui:&Ui,v:&View,l:Layout,f:fx::Focus){
    let mut paper=l.screen;
    paper.max.y=l.bar.top()-1.;
    let paint=ui.painter_at(paper);
    let c=center(v,f);
    let unit=extent(v);
    let scale=l.scale;
    let width=l.screen.size().length()+c.distance(l.screen.center())+3.;
    let clip_line=|start:Pos2,end:Pos2,stroke:Stroke|{paint.line_segment([start,end],stroke);};
    let handle=|pt:Pos2,r:f32|{
        paint.circle(pt,scale*r,C::from_white_alpha(221),Stroke::new(1.1*scale,C::from_black_alpha(170)));
    };
    for radius in [f.outer,f.inner]{
        let r=radius as f32*unit;
        if r<0.001{continue;}
        for (w,color) in [(2.6,C::from_white_alpha(194)),(0.95,C::from_black_alpha(177))]{
            let stroke=Stroke::new(w*scale,color);
            if let Some(a)=f.band{
                let e=axis(v,a);
                let n=e.rot90()*r;
                for q in [c-n,c+n]{clip_line(q-width*e,q+width*e,stroke);}
            }else if r<=width*1.5{paint.circle_stroke(c,r,stroke);}
        }
    }
    if let Some(angle)=f.band{
        let rot=tilt_pos(v,f,angle,l);
        clip_line(c,rot,Stroke::new(scale,C::from_gray(145)));handle(rot,5.);
    }
    handle(c,6.);
}
