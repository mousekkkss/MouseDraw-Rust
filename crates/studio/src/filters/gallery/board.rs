//! Vector overlays in normalized document coordinates. Hit testing uses
//! screen distances, including after panning or zooming the preview.
use super::*;
use egui::{Pos2,Vec2,Painter,Shape};
use std::f32::consts::{FRAC_PI_2,TAU};
#[derive(Clone,Copy)]
enum Handle{
    Center,Ring,AxisX,AxisY,Inner,Tilt{top:bool,feather:bool},Rotation,Pivot,Node(usize),Velocity(usize)
}
#[derive(Clone,Copy)]
pub(super) struct Drag{
    mode:Mode,handle:Handle,initial:Pos2,snap:Pos2,
}
struct Marker{position:Pos2,pin:usize,handle:Handle}
fn position(r:Rect,x:f64,y:f64)->Pos2{r.min+vec2(x as f32*r.width(),y as f32*r.height())}
fn normalized(r:Rect,p:Pos2)->[f64;2]{
    let v=p-r.min;
    [(v.x/r.width()) as f64,(v.y/r.height()) as f64].map(|n|n.clamp(-128.,128.))
}
fn angle(p:Pin)->(Vec2,Vec2){
    let (s,c)=(p.angle as f32).to_radians().sin_cos();(vec2(c,s),vec2(-s,c))
}
fn marker(p:&Painter,at:Pos2,active:bool,accent:C){
    p.circle_filled(at,if active{6.5}else{4.5},if active{accent}else{C::WHITE});
    p.circle_stroke(at,if active{6.5}else{4.5},Stroke::new(1.5,if active{C::WHITE}else{C::BLACK}));
}
fn path_axis(path:&MotionPath,k:usize,w:f32,h:f32)->Vec2{
    let a=path.points[k.saturating_sub(1)];let b=path.points[(k+1).min(path.points.len()-1)];
    let delta=vec2((b.x-a.x) as f32*w,(b.y-a.y) as f32*h);
    if delta.length_sq()>1e-7{delta.normalized()}else{vec2(1.,0.)}
}
fn geometry(p:&Painter,r:Rect,g:&Gallery,pin:usize,node:usize,accent:C)->Vec<Marker>{
    let mut targets=Vec::new();
    let size=r.width().min(r.height());
    let line=Stroke::new(1.5,C::WHITE);
    let screen=r.width()/g.width as f32;
    if g.mode==Mode::Path{
        for (i,path) in g.path.iter().enumerate(){
            let points:Vec<_>=path.spline(r.width() as f64,r.height() as f64).into_iter()
                .map(|z|r.min+vec2(z.x as f32,z.y as f32)).collect();
            p.add(Shape::line(points.clone(),Stroke::new(4.,C::from_black_alpha(130))));
            p.add(Shape::line(points,Stroke::new(1.8,if path.enabled{C::WHITE}else{C::GRAY})));
            for (k,point) in path.points.iter().enumerate(){
                let pos=position(r,point.x,point.y);
                let active=pin==i&&node==k;
                if active{
                    let dir=path_axis(path,k,r.width(),r.height());
                    let normal=vec2(-dir.y,dir.x);
                    let speed=point.length as f32*screen;
                    let bend=point.bend as f32*screen;
                    let end=pos+dir*(speed+17.)+normal*bend;
                    p.arrow(pos,end-pos,Stroke::new(2.,accent));
                    marker(p,end,false,accent);
                    targets.push(Marker{position:end,pin:i,handle:Handle::Velocity(k)})
                }
                marker(p,pos,active,accent);
                targets.push(Marker{position:pos,pin:i,handle:Handle::Node(k)})
            }
        }
        return targets
    }
    for (i,&q) in g.pins(g.mode).iter().enumerate(){
        let center=position(r,q.x,q.y);
        let active=i==pin;
        let (u,v)=angle(q);
        let mut handle=|pos:Pos2,h:Handle|{
            targets.push(Marker{position:pos,pin:i,handle:h});
            marker(p,pos,false,accent);
        };
        if active&&matches!(g.mode,Mode::Iris|Mode::Spin){
            let rx=size*q.rx as f32;let ry=size*q.ry as f32;
            let exponent=2./(2.+q.corners as f32*0.12);
            let power=|x:f32|x.abs().powf(exponent).copysign(x);
            let mut outer=Vec::new();
            for k in 0..=96{
                let (dy,dx)=(k as f32*TAU/96.).sin_cos();
                outer.push(center+u*(power(dx)*rx)+v*(power(dy)*ry))
            }
            let inner:Vec<_>=outer.iter().map(|&at|center+(at-center)*q.inner as f32).collect();
            p.add(Shape::line(outer.clone(),Stroke::new(3.,C::from_black_alpha(115))));
            p.add(Shape::line(outer,line));
            for segment in inner.chunks(4){if segment.len()>1{p.add(Shape::line(segment.to_vec(),line));}}
            let top=center-v*ry;
            let rotation=top-v*24.;
            p.line_segment([top,rotation],line);
            handle(rotation,Handle::Rotation);
            handle(center+u*rx,Handle::AxisX);
            handle(top,Handle::AxisY);
            handle(center-u*(rx*q.inner as f32),Handle::Inner);
            if g.mode==Mode::Spin{
                let pivot=position(r,q.pivot_x,q.pivot_y);
                p.line_segment([center,pivot],Stroke::new(1.,accent));
                if center.distance(pivot)>10.{handle(pivot,Handle::Pivot)}
            }
        }
        if active&&g.mode==Mode::Tilt{
            let long=r.size().length();
            for top in [true,false]{
                let direction=if top{-v}else{v};
                let (width,fade)=if top{(q.upper,q.upper_fade)}else{(q.lower,q.lower_fade)};
                for feather in [false,true]{
                    let width=width+if feather{fade}else{0.};
                    let pos=center+direction*(size*width as f32);
                    if !feather{p.line_segment([pos-u*long,pos+u*long],line);}
                    else{
                        let step=(long/100.).max(7.);
                        for i in -50..=50{
                            let a=pos+u*(i as f32*step*2.);
                            p.line_segment([a,a+u*step],line);
                        }
                    }
                    handle(pos,Handle::Tilt{top,feather})
                }
            }
            let edge=center+u*63.;p.line_segment([center,edge],line);
            handle(edge,Handle::Rotation)
        }
        if active{
            let fraction=if g.mode==Mode::Spin{q.spin/360.}else{(q.radius/1000.).sqrt()};
            p.circle_stroke(center,22.,Stroke::new(6.,C::from_black_alpha(160)));
            let arc:Vec<_>=(0..=64).map(|j|{
                let (s,c)=(TAU*(fraction as f32)*j as f32/64.-FRAC_PI_2).sin_cos();
                center+vec2(c,s)*22.
            }).collect();
            p.add(Shape::line(arc,Stroke::new(2.,C::WHITE)));
            for j in 0..24{
                let (s,c)=(TAU*j as f32/24.).sin_cos();
                targets.push(Marker{position:center+vec2(c,s)*22.,pin:i,handle:Handle::Ring});
            }
        }
        targets.push(Marker{position:center,pin:i,handle:Handle::Center});
        marker(p,center,active,if q.enabled{accent}else{C::GRAY})
    }
    targets
}
fn apply(g:&mut Gallery,index:usize,r:Rect,drag:Drag,at:Pos2){
    let actual=drag.snap+(at-drag.initial);
    let [x,y]=normalized(r,actual);
    if g.mode==Mode::Path{
        let scale=r.width()/g.width as f32;
        let Some(path)=g.path.get_mut(index)else{return};
        match drag.handle{
            Handle::Node(k)=>if let Some(v)=path.points.get_mut(k){v.x=x;v.y=y},
            Handle::Velocity(k) if k<path.points.len()=>{
                let dir=path_axis(path,k,r.width(),r.height());
                let v=&mut path.points[k];
                let delta=actual-position(r,v.x,v.y);
                v.length=((delta.dot(dir)-17.)/scale).clamp(0.,2000.) as f64;
                v.bend=(delta.dot(vec2(-dir.y,dir.x))/scale).clamp(-2000.,2000.) as f64;
            }
            _=>()
        }
        return
    }
    let mode=g.mode;
    let Some(p)=g.pins_mut(mode).and_then(|v|v.get_mut(index))else{return};
    let center=position(r,p.x,p.y);
    let (u,v)=angle(*p);
    let delta=actual-center;
    let span=r.width().min(r.height()) as f64;
    let du=delta.dot(u) as f64/span;let dv=delta.dot(v) as f64/span;
    match drag.handle{
        Handle::Center=>{
            p.pivot_x=(p.pivot_x+x-p.x).clamp(-128.,128.);
            p.pivot_y=(p.pivot_y+y-p.y).clamp(-128.,128.);
            p.x=x;p.y=y;
        }
        Handle::Pivot=>{p.pivot_x=x;p.pivot_y=y}
        Handle::AxisX=>p.rx=du.abs().clamp(0.00002,128.),
        Handle::AxisY=>p.ry=dv.abs().clamp(0.00002,128.),
        Handle::Rotation=>{
            let base=if mode==Mode::Tilt{0.}else{FRAC_PI_2};
            p.angle=(delta.y.atan2(delta.x)+base).to_degrees() as f64;
        }
        Handle::Inner=>p.inner=(du.abs()/p.rx).clamp(0.001,0.999),
        Handle::Tilt{top,feather}=>{
            let offset=if top{-dv}else{dv};
            let (width,soft)=if top{(&mut p.upper,&mut p.upper_fade)}else{(&mut p.lower,&mut p.lower_fade)};
            if feather{*soft=(offset-*width).clamp(0.00002,128.)}else{*width=offset.clamp(0.,128.)}
        }
        Handle::Ring=>{
            let d=at-center;
            let t=((d.y.atan2(d.x)+FRAC_PI_2).rem_euclid(TAU)/TAU) as f64;
            if mode==Mode::Spin{p.spin=360.*t}else{p.radius=1000.*t*t}
        }
        _=>()
    }
}
impl Panel{
    pub(super) fn board(&mut self,ui:&Ui,area:Rect,r:Rect,hit:egui::Response,g:&mut Gallery,step:&Step,pan:bool){
        let mods=ui.input(|i|i.modifiers);
        if pan||self.hide||ui.input(|i|i.key_down(egui::Key::H)){self.drag=None;return}
        if g.mode==Mode::Lens{
            if hit.clicked()&&let Some(p)=hit.interact_pointer_pos()&&r.contains(p)&&let Some(depth)=&step.depth{
                let [u,v]=normalized(r,p);
                let x=((u*g.width as f64) as u32).min(g.width-1);
                let y=((v*g.height as f64) as u32).min(g.height-1);
                let n=depth.value(x,y);
                let value=if g.lens.invert{65535-n}else{n};
                g.lens.focus=value as f64/257.;
                self.view=View::Result
            }
            return
        }
        let accent=Chrome::from_visuals(ui.visuals()).accent;
        let painter=ui.painter().with_clip_rect(area.intersect(ui.clip_rect()));
        let marks=geometry(&painter,r,g,self.pin,self.node,accent);
        if let Some(at)=hit.interact_pointer_pos(){
            let down=hit.drag_started()||hit.clicked();
            if down{
                let origin=ui.input(|i|i.pointer.press_origin()).unwrap_or(at);
                let chosen=marks.iter().filter(|m|m.position.distance(origin)<=11.)
                    .min_by(|a,b|a.position.distance_sq(origin).total_cmp(&b.position.distance_sq(origin)));
                if let Some(target)=chosen{
                    self.pin=target.pin;
                    if let Handle::Node(i)|Handle::Velocity(i)=target.handle{self.node=i}
                    if mods.command&&mods.alt&&hit.drag_started(){self.duplicate(g,0.)}
                    let handle=if mods.alt&&!mods.command&&g.mode==Mode::Spin&&matches!(target.handle,Handle::Center){Handle::Pivot}else{target.handle};
                    if hit.drag_started(){
                        self.drag=Some(Drag{mode:g.mode,handle,initial:origin,snap:target.position});
                    }else if matches!(handle,Handle::Ring){
                        let mode=g.mode;
                        apply(g,self.pin,r,Drag{mode,handle,initial:at,snap:at},at)
                    }else if crate::widgets::double(&hit)&&let Handle::Node(k)=handle&&let Some(point)=g.path.get_mut(self.pin).and_then(|v|v.points.get_mut(k)){
                        point.corner=!point.corner;
                    }
                }else if r.contains(origin){
                    let coord=normalized(r,origin);
                    if g.mode==Mode::Path{
                        let mut near=None;
                        for (i,path) in g.path.iter().enumerate(){
                            for (k,pair) in path.points.windows(2).enumerate(){
                                let a=position(r,pair[0].x,pair[0].y);
                                let b=position(r,pair[1].x,pair[1].y);
                                let dir=b-a;
                                let proj=(origin-a).dot(dir)/dir.length_sq().max(1e-6);
                                if origin.distance(a+dir*proj.clamp(0.,1.))<10.{near=Some((i,k))}
                            }
                        }
                        if let Some((i,k))=near{
                            self.pin=i;
                            if crate::widgets::double(&hit)||mods.shift{self.insert(&mut g.path[i],k,Some(coord))}
                            return
                        }
                    }
                    if g.mode==Mode::Path&&g.path.len()>=fx::MAX_PATHS||g.mode!=Mode::Path&&g.pins(g.mode).len()>=fx::MAX_PINS{return}
                    self.add(g,coord);
                    if hit.drag_started(){
                        let handle=if g.mode==Mode::Path{
                            if let Some(path)=g.path.get_mut(self.pin){
                                path.points[0]=MotionNode::at(coord);self.node=1
                            }
                            Handle::Node(1)
                        }else{Handle::Center};
                        self.drag=Some(Drag{mode:g.mode,handle,initial:origin,snap:origin})
                    }
                }
            }
            if let Some(drag)=self.drag&&drag.mode==g.mode&&(hit.dragged()||hit.drag_stopped()){
                apply(g,self.pin,r,drag,at)
            }
        }
        if !ui.input(|i|i.pointer.any_down()){self.drag=None}
        if !ui.ctx().wants_keyboard_input()&&ui.input(|i|i.key_pressed(egui::Key::Delete)||i.key_pressed(egui::Key::Backspace)){
            self.remove(g,true)
        }
    }
}
