use super::*;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Handle{Center,Turn,Draw,Start,End,Move,Rect,Corner(usize),Step(usize)}
pub(super) struct Drag{
    pub old:Spec,owner:(Source,u64),kind:Handle,start:Point,last:Pos2,
}
fn doc(p:Pos2)->Point{[p.x as f64,p.y as f64]}
fn pos(p:Point)->Pos2{pos2(p[0]as f32,p[1]as f32)}
fn shift(p:Point,d:Point)->Point{[p[0]+d[0],p[1]+d[1]]}
fn corners([x,y,r,b]:repeat::Rect)->[Point;4]{
    [[x,y],[r,y],[r,b],[x,b]].map(|p|p.map(f64::from))
}
fn center([x,y,r,b]:repeat::Rect)->Point{[(x+r)as f64*0.5,(y+b)as f64*0.5]}
fn rectangle(a:Point,b:Point,size:[u32;2])->repeat::Rect{
    let low=|k:usize|a[k].min(b[k]).floor().clamp(0.,size[k]as f64-1.)as i32;
    let high=|k:usize|a[k].max(b[k]).ceil().clamp((low(k)+1)as f64,size[k]as f64)as i32;
    [low(0),low(1),high(0),high(1)]
}
fn handles(s:&Spec,v:&View)->Vec<(Handle,Pos2)>{
    let screen=|p|v.screen(pos(p));
    let mut list=vec![];
    match s.kind{
        Kind::Symmetry=>{
            let a=s.direction;
            let r=(v.rect.width().min(v.rect.height())*0.22).clamp(62.,136.)as f64/v.zoom as f64;
            list.push((Handle::Center,screen(s.center)));
            list.push((Handle::Turn,screen(shift(s.center,[a.cos()*r,a.sin()*r]))));
        }
        Kind::Path if s.path.len()>1=>{
            list.push((Handle::Start,screen(s.path[0])));
            list.push((Handle::End,screen(s.path[s.path.len()-1])));
            if s.path.len()>2{list.push((Handle::Move,screen(s.path[s.path.len()/2])));}
        }
        Kind::Tile|Kind::Stitch=>if let Some(r)=s.rectangle{
            let p=center(r);
            list.push((Handle::Move,screen(p)));
            if s.kind==Kind::Stitch{
                for k in 0..2{
                    let mut a=p;
                    a[k]+=(s.spacing[k]as f32*v.zoom).clamp(42.,160.)as f64/v.zoom as f64;
                    list.push((Handle::Step(k),screen(a)));
                }
            }
            for (i,u) in corners(r).into_iter().enumerate(){list.push((Handle::Corner(i),screen(u)));}
        },
        _=>{}
    }
    list
}
impl Session{
    fn pointer(&mut self,d:&mut Desk,p:Pointer,pt:Pos2)->bool{
        let owner=(p.source,p.id);
        let up=matches!(p.phase,Phase::Up|Phase::Cancel);
        if p.source==Source::Finger&&p.phase==Phase::Down
            &&self.drag.as_ref().is_some_and(|drag|drag.owner.0==Source::Finger&&drag.owner!=owner)
            &&let Some(first)=self.drag.take(){
            self.spec=first.old;
            self.fingers=vec![(first.owner.1,first.last),(p.id,pt)];
            self.changed(d.now);d.context.request_repaint();return true;
        }
        if let Some(drag)=&mut self.drag&&drag.owner==owner{
            if p.phase==Phase::Cancel{
                self.spec=drag.old.clone();self.drag=None;self.changed(d.now);
            }else if matches!(p.phase,Phase::Move|Phase::Up){
                drag.last=pt;
                let to=doc(d.view.document(pt)).map(|x|x.clamp(-131072.,131072.));
                let offset=[to[0]-drag.start[0],to[1]-drag.start[1]];
                let tiny=pos(drag.start).distance(pos(to))*d.view.zoom<1.5;
                match drag.kind{
                    Handle::Center=>self.spec.center=to,
                    Handle::Turn=>self.spec.direction=(to[1]-self.spec.center[1]).atan2(to[0]-self.spec.center[0]),
                    Handle::Draw if up&&tiny&&self.spec.path.len()<=1=>{
                        self.spec.path=drag.old.path.clone();
                    }
                    Handle::Draw=>{
                        if self.spec.path.last().is_none_or(|&a|pos(a).distance(pos(to))*d.view.zoom>=1.2||up&&a!=to){
                            if self.spec.path.len()==8192{
                                self.spec.path=self.spec.path.iter().step_by(2).copied().collect();
                            }
                            self.spec.path.push(to);
                        }
                    }
                    Handle::Start|Handle::End|Handle::Move if self.spec.kind==Kind::Path=>{
                        let n=(self.spec.path.len()-1).max(1)as f64;
                        for (i,(q,&old)) in self.spec.path.iter_mut().zip(&drag.old.path).enumerate(){
                            let t=i as f64/n;
                            let f=match drag.kind{Handle::Start=>1.-t,Handle::End=>t,_=>1.};
                            *q=shift(old,offset.map(|v|v*f));
                        }
                    }
                    Handle::Rect if tiny=>self.spec.rectangle=drag.old.rectangle,
                    Handle::Rect=>self.spec.rectangle=Some(rectangle(drag.start,to,self.source.size)),
                    Handle::Corner(i)=>if let Some(r)=drag.old.rectangle{
                        let point=shift(corners(r)[i],offset.map(f64::round));
                        self.spec.rectangle=Some(rectangle(corners(r)[(i+2)%4],point,self.source.size));
                    }
                    Handle::Move=>if let Some([l,t,r,b])=drag.old.rectangle{
                        let x=(offset[0].round()as i32).clamp(-l,self.source.size[0]as i32-r);
                        let y=(offset[1].round()as i32).clamp(-t,self.source.size[1]as i32-b);
                        self.spec.rectangle=Some([l+x,t+y,r+x,b+y]);
                    }
                    Handle::Step(k)=>{
                        self.spec.spacing[k]=(drag.old.spacing[k]as f64+offset[k]).round().clamp(1.,131072.)as u32;
                    }
                    _=>{}
                }
                if up{self.drag=None;}
                self.changed(d.now);
            }
            d.context.request_repaint();return true;
        }
        if let Some((source,id,last))=self.pan&&(source,id)==owner{
            if p.phase==Phase::Move{d.view.gesture(last,pt,1.,0.);self.pan=Some((source,id,pt));}
            if up{self.pan=None;}
            d.context.request_repaint();return true;
        }
        if p.source==Source::Finger&&let Some(i)=self.fingers.iter().position(|(id,_)|*id==p.id){
            if up{self.fingers.remove(i);}
            else if p.phase==Phase::Move{
                let last=self.fingers[i].1;
                if self.fingers.len()==2{
                    let other=self.fingers[1-i].1;
                    let a=last-other;let b=pt-other;
                    let factor=b.length().max(5.)/a.length().max(5.);
                    d.view.gesture(other+a*0.5,other+b*0.5,factor,b.angle()-a.angle());
                }else{d.view.gesture(last,pt,1.,0.);}
                d.view.constrain_touch();
                self.fingers[i].1=pt;
            }
            d.context.request_repaint();return true;
        }
        if d.input.ui.is_some()||self.bar.contains(pt){return false;}
        if p.phase!=Phase::Down{return self.drag.is_some()||!self.fingers.is_empty();}
        if !d.view.rect.contains(pt){return false;}
        if self.drag.is_some()||self.pan.is_some(){return true;}
        if d.input.space||p.buttons&4!=0{
            self.pan=Some((p.source,p.id,pt));return true;
        }
        let finger=p.source==Source::Finger;
        let hit=handles(&self.spec,&d.view).into_iter()
            .filter(|(_,pt2)|pt2.distance(pt)<if finger{21.}else{13.})
            .min_by(|a,b|a.1.distance(pt).total_cmp(&b.1.distance(pt))).map(|p|p.0);
        if finger&&(!self.fingers.is_empty()||hit.is_none()&&!d.finger_paint){
            if self.fingers.len()<2{self.fingers.push((p.id,pt));}
            return true;
        }
        let start=doc(d.view.document(pt)).map(|n|n.clamp(-131072.,131072.));
        let kind=hit.unwrap_or(match self.spec.kind{
            Kind::Symmetry=>Handle::Center,Kind::Path=>Handle::Draw,_=>Handle::Rect,
        });
        self.drag=Some(Drag{owner,kind,start,old:self.spec.clone(),last:pt});
        match kind{
            Handle::Draw=>{self.spec.path.clear();self.spec.path.push(start);}
            Handle::Center=>self.spec.center=start,
            _=>{}
        }
        self.changed(d.now);
        d.context.request_repaint();true
    }
}

impl Desk{
    pub(crate) fn repeat_pointer(&mut self,p:Pointer,pt:Pos2)->bool{
        if let Some(s)=&mut self.repeat.opening{
            if self.input.ui.is_some(){return false;}
            if !matches!(p.phase,Phase::Hover|Phase::Leave)&&
                (!s.events.is_empty()||p.phase==Phase::Down&&self.view.rect.contains(pt)){
                // A high-rate stylus can finish a complete gesture before
                // a large layer has been scanned. Preserve every phase
                // transition, even a release beyond the viewport.
                if s.events.len()>=2048{
                    let mut keep=false;
                    s.events.retain(|(e,_)|{
                        if e.phase==Phase::Move{keep=!keep;keep}else{true}
                    });
                    if s.events.len()>=2048{s.events.clear();}
                }
                s.events.push((p,pt));
            }
            return true;
        }
        if !self.repeat.captured()&&self.input.ui.is_some(){return false;}
        let Some(mut s)=self.repeat.session.take()else{return false;};
        let handled=s.pointer(self,p,pt);
        self.repeat.session=Some(s);
        handled
    }
    pub(crate) fn repeat_overlay(&self,ui:&Ui){
        let Some(s)=&self.repeat.session else{return;};
        let view=&self.view;
        let painter=ui.painter().with_clip_rect(view.rect);
        if s.result.is_none()&&s.spec.ready(){s.draft.paint(&painter,view,&s.spec,&s.source);}
        let on=|p|view.screen(pos(p));
        let stroke=|a:Pos2,b:Pos2|{
            painter.line_segment([a,b],Stroke::new(2.6,C::from_black_alpha(136)));
            painter.line_segment([a,b],Stroke::new(1.,C::from_white_alpha(226)));
        };
        let list=handles(&s.spec,view);
        match s.spec.kind{
            Kind::Symmetry=>{
                let center=on(s.spec.center);
                let length=view.rect.size().length()*0.64;
                let delta=std::f64::consts::TAU*s.spec.sector as f64/(100.*s.spec.planes as f64);
                for i in 0..s.spec.planes{
                    let a=s.spec.direction+delta*f64::from(i);
                    let tip=on(shift(s.spec.center,[a.cos(),a.sin()]));
                    let to=center+(tip-center).normalized()*length;
                    painter.line_segment([center,to],Stroke::new(1.,C::from_rgba_unmultiplied(55,156,246,153)));
                }
                if let Some((_,point))=list.get(1){stroke(center,*point);}
            }
            Kind::Path=>{
                let stride=(s.spec.path.len()/1600).max(1);
                let line=s.spec.path.iter().copied().step_by(stride).map(on).collect::<Vec<_>>();
                if line.len()>=2{
                    painter.add(egui::Shape::line(line.clone(),Stroke::new(3.,C::from_black_alpha(122))));
                    painter.add(egui::Shape::line(line,Stroke::new(1.2,C::WHITE)));
                }
                if let Ok(nodes)=repeat::paths(&s.spec.path,s.spec.copies){
                    for p in nodes{painter.circle_filled(on(p),2.,C::from_rgb(69,167,241));}
                }
            }
            _=>if let Some(frame)=s.spec.rectangle{
                let pts=corners(frame).map(on);
                for i in 0..4{stroke(pts[i],pts[(i+1)%4]);}
                for &(kind,p) in &list{
                    if let Handle::Step(k)=kind{
                        stroke(on(center(frame)),p);
                        let label=format!("{} px",s.spec.spacing[k]);
                        let at=p+vec2(0.,15.);
                        let rect=Rect::from_center_size(at,vec2(65.,17.));
                        painter.rect_filled(rect,3.,C::from_black_alpha(181));
                        painter.text(at,egui::Align2::CENTER_CENTER,label,egui::FontId::proportional(11.),C::WHITE);
                    }
                }
            }
        }
        for (handle,at) in list{
            let radius=if matches!(handle,Handle::Center|Handle::Move){7.}else{5.};
            painter.circle(at,radius+1.,C::from_rgb(42,148,233),Stroke::new(2.,C::from_black_alpha(120)));
            painter.circle_stroke(at,radius,Stroke::new(1.6,C::WHITE));
            if handle==Handle::Center{painter.circle_filled(at,2.,C::WHITE);}
        }
    }
}
