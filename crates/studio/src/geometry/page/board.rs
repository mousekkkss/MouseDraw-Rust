use super::*;
use frame::{angle,HANDLES};
use model::{from_center,MAX};
use egui::Modifiers;
use tx::scale;
mod lines;
mod sketch;

#[derive(PartialEq,Eq,Clone,Copy)]
enum Hit{Hand,Move,Draw,Line,Rotate,Handle(usize)}
pub(super) struct Drag{
    id:u64,device:Source,start:Pos2,last:Pos2,view:View,hit:Hit,pub m:Model,
}
pub(super) struct Pinch{
    first:u64,second:u64,a:Pos2,b:Pos2,
}
impl Pinch{
    fn step(&mut self,view:&mut View,id:u64,pos:Pos2){
        let mid=self.a.lerp(self.b,0.5);
        let before=self.b-self.a;
        if id==self.first{self.a=pos;}else if id==self.second{self.b=pos;}else{return;}
        let after=self.b-self.a;
        if before.length()<2.||after.length()<2.{return;}
        view.gesture(mid,self.a.lerp(self.b,0.5),after.length()/before.length(),after.angle()-before.angle());
    }
}
fn anchors(quad:Quad)->[Pt;8]{
    std::array::from_fn(|i|{
        let p=quad[i/2];if i%2==1{mix(p,quad[(i/2+1)%4],0.5)}else{p}
    })
}
fn inside(quad:Quad,p:Pt)->bool{
    let mut sides=[false;2];
    for i in 0..4{
        let [x,y]=sub(quad[(i+1)%4],quad[i]);
        let [dx,dy]=sub(p,quad[i]);
        let a=x*dy-y*dx;
        if a.abs()>1e-8{sides[usize::from(a>0.)]=true;}
    }
    sides!=[true,true]
}
fn magnet(mut p:Pt,size:Pt,dist:f64)->(Pt,bool){
    let mut did=false;
    for i in 0..2{
        let candidates=[0.,size[i]*0.5,size[i]];
        let mut best=dist;
        for z in candidates{
            let delta=(p[i]-z).abs();
            if delta<best{p[i]=z;best=delta;did=true;}
        }
    }
    (p,did)
}
impl Page{
    fn hit(&self,pos:Pos2,touch:bool,hand:bool)->Hit{
        let m=self.m;
        if hand||self.hand||m.kind==Kind::Trim{return Hit::Hand;}
        if let Some(sketch)=&self.sketch{
            if sketch.locked{return Hit::Hand;}
            if m.kind==Kind::Level{return if sketch.line{Hit::Line}else{Hit::Rotate};}
        }
        let p=pt(self.view.document(pos));
        let quad=m.crop_quad();
        let reach=if touch{19.}else{9.}/f64::from(self.view.zoom);
        if self.draw&&m.kind.frame(){return Hit::Draw;}
        if let Some(i)=frame::nearest(anchors(quad),p,reach){return Hit::Handle(i);}
        if self.sketch.is_some(){
            // Every edge remains draggable even with a toolbar over its
            // middle handle. Only the classic crop rotates from outside.
            let [l,t,r,b]=m.rect;
            if p[0]>=l&&p[0]<=r{
                if (p[1]-t).abs()<=reach{return Hit::Handle(1);}
                if (p[1]-b).abs()<=reach{return Hit::Handle(5);}
            }
            if p[1]>=t&&p[1]<=b{
                if (p[0]-r).abs()<=reach{return Hit::Handle(3);}
                if (p[0]-l).abs()<=reach{return Hit::Handle(7);}
            }
            return if m.kind==Kind::Crop&&inside(quad,p){Hit::Move}else{Hit::Hand};
        }
        if m.kind==Kind::Level{return Hit::Line;}
        if m.kind==Kind::Resize{return Hit::Hand;}
        if inside(quad,p){Hit::Move}
        else if m.kind==Kind::Crop{Hit::Rotate}else{Hit::Hand}
    }
    pub(super) fn pointer(&mut self,p:Pointer,pos:Pos2,mods:Modifiers,touch:bool,hand:bool)->bool{
        if self.drag.is_none()&&self.pinch.is_none()&&self.sketch.as_ref().is_some_and(|v|v.bar.contains(pos)){
            return false;
        }
        let up=p.phase==Phase::Up;
        let cancel=matches!(p.phase,Phase::Cancel|Phase::Leave);
        if let Some(g)=&mut self.pinch{
            if p.id!=g.first&&p.id!=g.second{return true;}
            if !cancel{g.step(&mut self.view,p.id,pos);}
            if up||cancel{
                let (id,at)=if g.first==p.id{(g.second,g.b)}else{(g.first,g.a)};
                self.pinch=None;
                self.drag=(!cancel).then_some(Drag{id,device:Source::Finger,start:at,last:at,view:self.view,hit:Hit::Hand,m:self.m});
            }
            return true;
        }
        if let Some(d)=&self.drag&&(p.id!=d.id||p.source!=d.device){
            if p.phase==Phase::Down&&d.device==Source::Finger&&p.source==Source::Finger{
                self.pinch=Some(Pinch{first:d.id,second:p.id,a:d.last,b:pos});
                self.m=d.m;self.drag=None;self.tip=None;
            }
            return true;
        }
        if cancel{self.interrupt();return true;}
        self.hover=self.view.rect.contains(pos).then_some(pos);
        if p.phase==Phase::Down{
            if self.hover.is_none(){return false;}
            self.finish_change();
            let hit=self.hit(pos,touch||p.source==Source::Finger,hand||p.buttons&6!=0);
            if let Hit::Handle(i)=hit{self.corner=i/2;}
            self.drag=Some(Drag{id:p.id,device:p.source,start:pos,last:pos,view:self.view,hit,m:self.m});
            return true;
        }
        let Some(d)=&mut self.drag else{return false;};
        if !matches!(p.phase,Phase::Move|Phase::Up){return true;}
        d.last=pos;
        let start=pt(d.view.document(d.start));
        let end=pt(d.view.document(pos));
        let hit=d.hit;
        let mut next=d.m;
        let mut delta=sub(end,start);
        let quad=next.crop_quad();
        let mut snap=false;
        let threshold=if self.snap&&!mods.ctrl{6./f64::from(d.view.zoom)}else{0.};
        let enough=pos.distance(d.start)>1.;
        if !enough&&hit!=Hit::Hand{
            self.m=d.m;
            self.tip=None;
            if up{self.drag=None;}
            return true;
        }
        match hit{
            Hit::Hand=>{
                self.view=d.view;self.view.gesture(d.start,pos,1.,0.);
            }
            Hit::Move=>{
                if mods.shift{if delta[0].abs()>delta[1].abs(){delta[1]=0.;}else{delta[0]=0.;}}
                let [l,t,r,b]=tx::bbox(quad);
                let mut nearest=[threshold;2];
                let mut fix=[0.;2];
                for v in [[l,t],[r,b],[(l+r)*0.5,(t+b)*0.5]]{
                    let p=add(v,delta);
                    let (a,_)=magnet(p,next.size,threshold);
                    for i in 0..2{
                        let diff=a[i]-p[i];
                        if diff!=0.&&diff.abs()<nearest[i]{nearest[i]=diff.abs();fix[i]=diff;snap=true;}
                    }
                }
                next.translate(add(delta,fix));
            }
            Hit::Handle(i)=>{
                let anchor=anchors(quad)[i];
                let (aligned,ok)=magnet(add(anchor,delta),next.size,threshold);
                snap=ok;
                let by=sub(aligned,anchor);
                if next.kind==Kind::Perspective{
                    for j in [i/2,(i/2+1)%4].into_iter().take(1+i%2){
                        next.quad[j]=next.bound(add(quad[j],by));
                    }
                    if !tx::convex(next.quad){next=self.m;}
                }else if self.sketch.is_some()&&next.kind==Kind::Crop{
                    next.crop_handle(i,by,mods.shift,mods.alt);
                }else{
                    next.resize_handle(i,by,mods.shift,mods.alt);
                    if next.kind==Kind::Resize{
                        let uv=HANDLES[i].map(|v|if mods.alt{0.5}else{1.-v});
                        let fixed=d.view.screen(frame::pos(frame::local(uv,d.m.rect)));
                        self.view=d.view;
                        self.view.size=vec2(next.rect[2] as f32,next.rect[3] as f32);
                        self.view.pan+=fixed-self.view.screen(frame::pos(frame::local(uv,next.rect)));
                    }
                }
            }
            Hit::Rotate|Hit::Line if enough&&self.sketch.is_some()&&next.kind==Kind::Level=>{
                next.level_drag(start,end,hit==Hit::Line,mods.shift,f64::from(d.view.zoom));
            }
            Hit::Rotate if enough=>{
                let c=center(next.rect);
                let a=(angle(sub(end,c))-angle(sub(start,c))).to_degrees();
                next.angle+=a;
                if mods.shift{next.angle=(next.angle/15.).round()*15.;}
                next.normalize();
            }
            Hit::Line if enough=>{
                let a=angle(delta).to_degrees();
                next.line=Some([start,end]);
                next.angle=a-(a/90.).round()*90.;
                if mods.shift{next.angle=(next.angle/5.).round()*5.;}
                next.normalize();
            }
            Hit::Draw if enough=>{
                let start=next.bound(start);
                let (end,ok)=magnet(next.bound(end),next.size,threshold);snap=ok;
                let mut delta=sub(end,start);
                let ratio=if mods.shift{1.}else{next.ratio_value()};
                if ratio>0.{
                    let [w,h]=delta.map(f64::abs);
                    if w>h*ratio{delta[1]=delta[1].signum()*w/ratio;}
                    else{delta[0]=delta[0].signum()*h*ratio;}
                }
                let c=if mods.alt{start}else{add(start,scale(delta,0.5))};
                let n=delta.map(|x|(x.abs()*if mods.alt{2.}else{1.}).clamp(1.,MAX));
                next.angle=0.;next.line=None;next.rect=from_center(c,n);
                if next.kind==Kind::Perspective{next.quad=rectangle(next.rect);}
                next.normalize();
            }
            _=>{}
        }
        self.m=next;
        if enough&&!matches!(hit,Hit::Hand){
            let [w,h]=self.m.result();
            self.tip=Some(if matches!(hit,Hit::Line|Hit::Rotate){format!("{:.2}°",self.m.angle)}
                else if snap{format!("吸附　{w} × {h} px")}else{format!("{w} × {h} px")});
        }
        if up{
            let old=d.m;
            self.drag=None;self.tip=None;
            self.remember(old);
            if hit==Hit::Draw{self.draw=false;}
            if hit==Hit::Line&&let Some(sketch)=&mut self.sketch{sketch.line=false;}
        }
        true
    }
    fn fit_to(&mut self,rect:Rect){
        let mut points=self.m.crop_quad().to_vec();
        if self.m.kind!=Kind::Resize{
            points.extend(rectangle([0.,0.,self.m.size[0],self.m.size[1]]));
        }
        let bounds=tx::bbox(points);
        let [w,h]=dimensions(bounds).map(|n|n as f32);
        let mut view=View::new(self.m.size.map(|n|n as u32));
        if self.m.kind==Kind::Resize{view.size=vec2(w,h);}
        view.rect=rect;view.fitted=false;
        view.zoom=((rect.width()-68.).max(22.)/w).min((rect.height()-76.).max(22.)/h).clamp(0.005,64.);
        view.pan=rect.center()-view.screen(pos(center(bounds)));
        self.view=view;self.fit=false;
    }
    pub(super) fn board(&mut self,d:&mut Desk,ui:&mut Ui,area:Rect,touch:bool){
        if !area.is_positive(){return;}
        if self.sketch.is_some(){self.sketch_board(d,ui,area,touch);return;}
        let dark=ui.visuals().dark_mode;
        let mut body=section(ui,"crop-board",area);
        let painter=body.painter_at(area);
        painter.rect_filled(area,0.,if dark{C::from_rgb(26,26,29)}else{C::from_rgb(189,189,192)});
        if self.fit||self.view.rect==Rect::NOTHING{self.fit_to(area);}
        if self.m.kind==Kind::Resize{
            self.view.size=vec2(self.m.rect[2] as f32,self.m.rect[3] as f32);
        }else{self.view.size=vec2(self.m.size[0] as f32,self.m.size[1] as f32);}
        self.view.rect=area;
        if let Some(p)=ui.input(|i|i.pointer.hover_pos()).filter(|&p|area.contains(p)){
            let delta=ui.input(|i|i.raw_scroll_delta.y.clamp(-250.,250.));
            if delta!=0.&&self.drag.is_none(){self.view.gesture(p,p,(delta*0.0016).exp(),0.);}
            let hit=self.drag.as_ref().map_or_else(||self.hit(p,touch,false),|d|d.hit);
            let cursor=match hit{
                Hit::Hand=>if self.drag.is_some(){CursorIcon::Grabbing}else{CursorIcon::Grab},
                Hit::Move=>CursorIcon::Move,
                Hit::Handle(0|4)=>CursorIcon::ResizeNwSe,
                Hit::Handle(2|6)=>CursorIcon::ResizeNeSw,
                Hit::Handle(1|5)=>CursorIcon::ResizeVertical,
                Hit::Handle(_)=>CursorIcon::ResizeHorizontal,
                _=>CursorIcon::Crosshair,
            };
            ui.ctx().set_cursor_icon(cursor);
        }
        let quad=self.m.crop_quad().map(|p|self.view.screen(pos(p)));
        if self.m.outside{
            let fill=self.m.fill(d.color,d.background).map(|p|{let [r,g,b,_]=canvas::rgba8(p);C::from_rgb(r,g,b)}).unwrap_or(C::from_gray(115));
            painter.add(egui::Shape::convex_polygon(quad.to_vec(),fill,Stroke::NONE));
        }
        let budget=if d.gpu_enabled&&d.resources.limits.accelerated{d.resources.active_budget(d.low_memory())}else{0};
        let doc=d.editor.doc();
        let lut=d.filters.display_lut(doc);
        let used=d.projection.draw(&body,doc,&self.view,budget,self.hover,lut.as_ref());
        if !used&&d.resources.gpu.is_some(){d.resources.trim_gpu=true;}
        let shape=self.m;
        if shape.kind!=Kind::Resize&&shape.shade>0.{
            lines::shade(&painter,quad,shape.shade);
        }
        if shape.kind.frame(){lines::composition(&painter,quad,shape.grid,shape.variant);}
        for i in 0..4{
            let line=[quad[i],quad[(i+1)%4]];
            painter.line_segment(line,Stroke::new(3.,C::from_black_alpha(140)));
            painter.line_segment(line,Stroke::new(1.2,C::WHITE));
        }
        if shape.kind!=Kind::Trim{
            let r=if touch{5.}else{4.};
            let active=self.drag.as_ref().map(|d|d.hit);
            for (i,v) in anchors(shape.crop_quad()).into_iter().enumerate(){
                let p=self.view.screen(pos(v));
                let selected=active==Some(Hit::Handle(i))||shape.kind==Kind::Perspective&&self.corner*2==i;
                overlay::node(&painter,p,r,selected,shape.kind==Kind::Perspective);
            }
        }
        if let Some(pair)=shape.line{
            let pair=pair.map(|p|self.view.screen(pos(p)));
            overlay::guide(&painter,pair,true);
            for p in pair{overlay::node(&painter,p,4.,true,true);}
        }
        if let Some(s)=&self.tip&&let Some(drag)=&self.drag{
            overlay::hint(&painter,drag.last+vec2(15.,18.),s);
        }
        if self.detection.is_some(){
            body.put(Rect::from_center_size(area.center(),Vec2::splat(26.)),egui::Spinner::new());
        }
    }
}
