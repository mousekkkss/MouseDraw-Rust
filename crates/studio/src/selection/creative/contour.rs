//! Editable controls for tablet polygon, path and circle selection. Handle
//! drags never rewrite the previous mask. Re-fitting an oval always combines
//! against its original substrate, avoiding repeated resampling and halos.
use super::*;
use crate::drafting::geometry::{Draft,Knot};
use egui::emath::Rot2;

#[derive(Clone,Copy,Debug,PartialEq)]
pub(super) struct Oval{
    pub(super) center:Pos2,
    pub(super) radii:Vec2,
    pub(super) angle:f32,
}
impl Oval{
    fn at(self,local:Vec2)->Pos2{self.center+Rot2::from_angle(self.angle)*local}
    fn handle(self,n:usize,pixel:f32)->Pos2{
        self.at(match n{
            1=>vec2(self.radii.x,0.),
            2=>vec2(0.,self.radii.y),
            3=>vec2(0.,-self.radii.y-34.*pixel),
            _=>Vec2::ZERO,
        })
    }
    fn edit(mut self,n:usize,delta:Vec2,pixel:f32)->Self{
        let local=Rot2::from_angle(-self.angle)*delta;
        match n{
            0=>self.center+=delta,
            1=>self.radii.x=(self.radii.x+local.x).max(pixel),
            2=>self.radii.y=(self.radii.y+local.y).max(pixel),
            _=>{
                let ray=self.handle(3,pixel)+delta-self.center;
                if ray.length()>pixel{self.angle=ray.angle()+std::f32::consts::FRAC_PI_2;}
            }
        }
        self
    }
    fn points(self,tol:f32)->Vec<Pos2>{
        let n=((std::f32::consts::PI*(self.radii.x.max(self.radii.y)/(2.*tol)).sqrt()).ceil()as usize)
            .clamp(24,8192).next_multiple_of(4);
        (0..n).map(|i|self.at(Vec2::angled(std::f32::consts::TAU*i as f32/n as f32)*self.radii)).collect()
    }
    pub(super) fn shape(self)->mask::Shape{
        if self.angle.abs()<1e-6||(self.radii.x-self.radii.y).abs()<1e-6{
            mask::Shape::Ellipse{a:array(self.center-self.radii),b:array(self.center+self.radii)}
        }else{mask::Shape::Polygon(self.points(0.04).into_iter().map(array).collect())}
    }
}
fn array(q:Pos2)->Point{[q.x,q.y]}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
enum Handle{New,Oval(usize),Node(usize),Curve(usize),Arm(usize,bool),Close}
#[derive(Clone,Copy)]
struct Knob{kind:Handle,anchor:Pos2,at:Pos2}

fn arrange(v:&View,raw:Vec<(Handle,Pos2)>)->Vec<Knob>{
    let tray=bar::panel(v.rect).0.expand(16.);
    let bounds=v.rect.shrink(14.);
    let mut result:Vec<Knob>=Vec::with_capacity(raw.len());
    for (kind,anchor) in raw{
        let mut at=anchor;
        if bounds.is_positive()&&(matches!(kind,Handle::Close|Handle::Oval(_))||v.rect.contains(anchor)){
            at=bounds.clamp(anchor);
            if tray.contains(at){
                at.y=(tray.top()-1.).max(bounds.top());
                // Try nearby positions while retaining the original anchor.
                // A short leader keeps a relocated node discoverable.
                for n in 0..17{
                    let dx=((n+1)/2)as f32*if n%2==0{23.}else{-23.};
                    let q=bounds.clamp(at+vec2(dx,0.));
                    if result.iter().rev().take(32).all(|v|v.at.distance_sq(q)>20.*20.){at=q;break;}
                }
            }
        }
        result.push(Knob{kind,anchor,at});
    }
    result
}
struct Capture{
    p:Pointer,
    first:Pos2,
    kind:Handle,
    old:Draft,
    oval:Option<Oval>,
    moved:bool,
    mode:Mode,
}
enum Pending{
    Oval{old:Option<Oval>,base:Mask,mode:Mode},
    Path,
}
#[derive(Default)]
pub(super) struct Sketch{
    pub(super) path:Draft,
    pub(super) oval:Option<Oval>,
    pub(super) base:Mask,
    pub(super) mode:Mode,
    past:VecDeque<Draft>,
    future:Vec<Draft>,
    capture:Option<Capture>,
    pending:Option<Pending>,
}
impl Sketch{
    pub(super) fn drawing(&self)->bool{!self.path.nodes.is_empty()}
    pub(super) fn captured(&self)->bool{self.capture.is_some()}
    pub(super) fn cancel(&mut self){
        if let Some(g)=self.capture.take(){self.path=g.old;self.oval=g.oval;}
    }
    pub(super) fn complete(&mut self,success:bool){
        match self.pending.take(){
            Some(Pending::Oval{old,base,mode})=>{
                if success{self.base=base;self.mode=mode;}else{self.oval=old;}
            }
            Some(Pending::Path) if success=>*self=Self::default(),
            _=>{}
        }
    }
    pub(super) fn stored(&mut self){
        if self.pending.is_none(){*self=Self::default();}
    }
    pub(super) fn step(&mut self,redo:bool)->bool{
        if self.capture.is_some(){self.cancel();return true;}
        if redo{
            if let Some(d)=self.future.pop(){
                self.past.push_back(std::mem::replace(&mut self.path,d));return true;
            }
        }else if let Some(d)=self.past.pop_back(){
            self.future.push(std::mem::replace(&mut self.path,d));return true;
        }
        if self.drawing(){return true;}
        *self=Self::default();
        false
    }
    fn handles(&self,v:&View,tool:u8)->Vec<Knob>{
        let mut result=Vec::new();
        if let Some(oval)=self.oval{
            for n in 0..4{result.push((Handle::Oval(n),v.screen(oval.handle(n,1./v.zoom))));}
        }
        let nodes=&self.path.nodes;
        for (i,p) in nodes.iter().enumerate(){
            result.push((Handle::Node(i),v.screen(p.at)));
            if tool!=5{continue;}
            let arm=self.path.tangent(i);
            if arm.length()*v.zoom>13.{
                if i>0{result.push((Handle::Arm(i,false),v.screen(p.at-arm)));}
                if i+1<nodes.len(){result.push((Handle::Arm(i,true),v.screen(p.at+arm)));}
            }
            if i+1<nodes.len(){
                let span=self.path.span(i);
                if span.a.distance(span.b)*v.zoom>=29.{
                    let q=if p.rise.abs()<0.0001{span.mid()+(arm-self.path.tangent(i+1))*0.375}else{span.mid()};
                    result.push((Handle::Curve(i),v.screen(q)));
                }
            }
        }
        if nodes.len()>=3&&v.rect.width()>32.&&v.rect.height()>32.{
            let origin=v.screen(nodes[0].at);
            let bounds=v.rect.shrink(15.);
            let at=(0..8).map(|i|bounds.clamp(origin+Vec2::angled((i as f32-3.)*std::f32::consts::FRAC_PI_4)*35.))
                .find(|p|result.iter().all(|(_,q)|q.distance_sq(*p)>25.*25.))
                .unwrap_or_else(||bounds.clamp(origin+vec2(0.,-34.)));
            result.push((Handle::Close,at));
        }
        arrange(v,result)
    }
    fn start(&mut self,v:&View,tool:u8,p:Pointer,pos:Pos2,mode:Mode)->Result<bool,&'static str>{
        let first=v.document(pos);
        let kind=self.handles(v,tool).into_iter()
            .filter(|k|k.at.distance_sq(pos)<14.*14.)
            .min_by(|a,b|a.at.distance_sq(pos).total_cmp(&b.at.distance_sq(pos)))
            .map_or(Handle::New,|k|k.kind);
        if kind==Handle::New&&!v.hit(pos){return Ok(false);}
        let old=self.path.clone();
        let oval=self.oval;
        if kind==Handle::New{
            if tool==6{
                self.oval=Some(Oval{center:first,radii:Vec2::ZERO,angle:0.});
            }else{
                if self.path.nodes.len()>=512{return Err("已达到路径节点上限");}
                if self.path.nodes.is_empty(){self.mode=mode;}
                self.path.nodes.push(Knot::new(first));
            }
        }
        self.capture=Some(Capture{p,first,kind,old,oval,moved:false,mode});
        Ok(true)
    }
    fn draw(&self,v:&View,tool:u8,p:&egui::Painter){
        let blue=C::from_rgb(80,168,255);
        let stroke=Stroke::new(1.45,blue);
        let gray=Stroke::new(1.1,C::from_white_alpha(200));
        if let Some(o)=self.oval{
            p.add(egui::Shape::closed_line(o.points((0.35/v.zoom).max(0.02)).into_iter()
                .map(|q|v.screen(q)).collect(),stroke));
            for (a,b) in [(0,1),(2,3)]{
                p.line_segment([a,b].map(|i|v.screen(o.handle(i,1./v.zoom))),gray);
            }
        }
        if self.path.nodes.len()>=2{
            let mut pts:Vec<_>=self.path.points(0.2/v.zoom).into_iter().map(|q|v.screen(q)).collect();
            if self.pending.is_some(){pts.push(pts[0]);}
            p.add(egui::Shape::line(pts,stroke));
        }
        for Knob{kind,anchor,at:q} in self.handles(v,tool){
            if q!=anchor{p.line_segment([anchor,q],gray);}
            if let Handle::Arm(i,_)=kind{p.line_segment([v.screen(self.path.nodes[i].at),q],gray);}
            let dark=Stroke::new(1.4,C::from_black_alpha(180));
            match kind{
                Handle::Close=>{
                    p.circle(q,11.,C::WHITE,dark);
                    p.add(egui::Shape::line(vec![q+vec2(-5.,-1.),q+vec2(-1.,3.),q+vec2(5.,-4.)],
                        Stroke::new(1.9,C::from_gray(34))));
                }
                Handle::Node(i) if !self.path.nodes[i].smooth=>{
                    let r=Rect::from_center_size(q,Vec2::splat(10.));
                    p.rect_filled(r,1.,C::WHITE);
                    p.rect_stroke(r,1.,dark,egui::StrokeKind::Inside);
                }
                Handle::Curve(_)|Handle::Arm(..)=>{p.circle(q,4.,blue,gray);}
                Handle::Oval(3)=>{
                    p.circle(q,10.,C::WHITE,dark);
                    let shape=(0..16).map(|i|q+Vec2::angled(i as f32*0.33)*5.).collect();
                    p.add(egui::Shape::line(shape,Stroke::new(1.35,C::from_gray(44))));
                    p.line_segment([q+vec2(1.,-4.8),q+vec2(-2.,-2.)],dark);
                }
                _=>{p.circle(q,6.5,C::WHITE,dark);}
            }
        }
    }
}

enum Outcome{None,Close,Oval{old:Option<Oval>,mode:Mode,reuse:bool}}

#[cfg(test)]
#[test]
fn a_relocated_radius_control_only_applies_the_drag_delta(){
    let mut view=View::new([768,480]);
    view.layout(Rect::from_min_size(Pos2::ZERO,vec2(768.,480.)));
    view.zoom=1.;
    let mut sketch=Sketch::default();
    let oval=Oval{center:pos2(350.,296.),radii:vec2(156.,100.),angle:0.};
    sketch.oval=Some(oval);
    let knob=sketch.handles(&view,6).into_iter().find(|k|k.kind==Handle::Oval(2)).unwrap();
    assert!(knob.at.y<350.&&knob.anchor.y>350.);
    let pen=Pointer{id:7,source:Device::Pen,phase:Phase::Down,x:knob.at.x,y:knob.at.y,
        pressure:0.64,tilt_x:0.,tilt_y:0.,azimuth:0.,time_us:999,buttons:1};
    assert_eq!(sketch.start(&view,6,pen,knob.at,Mode::Add),Ok(true));
    sketch.motion(Pointer{phase:Phase::Up,..pen},knob.at-vec2(0.,17.),&view,6);
    assert_eq!(sketch.oval.unwrap().radii,vec2(156.,83.));
}
impl Sketch{
    fn motion(&mut self,p:Pointer,pos:Pos2,v:&View,tool:u8)->Outcome{
        let Some(mut g)=self.capture.take()else{return Outcome::None;};
        if p.phase==Phase::Cancel||!pos.is_finite(){self.path=g.old;self.oval=g.oval;return Outcome::None;}
        if !matches!(p.phase,Phase::Move|Phase::Up){self.capture=Some(g);return Outcome::None;}
        let delta=v.document(pos)-g.first;
        g.moved|=delta.length()*v.zoom>3.;
        if g.moved{
            match g.kind{
                Handle::New if tool==6=>{
                    self.oval=Some(Oval{center:g.first,radii:Vec2::splat(delta.length()),angle:delta.angle()});
                }
                Handle::New=>{
                    let node=self.path.nodes.last_mut().unwrap();
                    if tool==5{node.smooth=true;node.handle=Some(delta);}else{node.at=g.first+delta;}
                }
                Handle::Oval(n)=>self.oval=g.oval.map(|o|o.edit(n,delta,1./v.zoom)),
                Handle::Node(i)=>self.path.nodes[i].at=g.old.nodes[i].at+delta,
                Handle::Curve(i)=>{
                    let b=g.old.span(i);
                    let extent=2.*b.a.distance(b.b);
                    self.path.nodes[i].rise=b.drag(2,delta).rise.clamp(-extent,extent);
                }
                Handle::Arm(i,plus)=>{
                    self.path.nodes[i].handle=Some(g.old.tangent(i)+if plus{delta}else{-delta});
                }
                Handle::Close=>{}
            }
        }
        if p.phase==Phase::Move{self.capture=Some(g);return Outcome::None;}
        if tool==6{
            if !g.moved||self.oval.is_none_or(|o|o.radii.x.min(o.radii.y)*v.zoom<0.5){
                self.oval=g.oval;return Outcome::None;
            }
            return Outcome::Oval{old:g.oval,mode:g.mode,reuse:g.kind!=Handle::New};
        }
        if !g.moved&&self.path.nodes.len()>=3&&matches!(g.kind,Handle::Close|Handle::Node(0)){
            return Outcome::Close;
        }
        if !g.moved&&tool==5{
            match g.kind{
                Handle::Node(i)=>{
                    let node=&mut self.path.nodes[i];
                    node.smooth=!node.smooth;node.handle=None;
                }
                Handle::Curve(i)=>self.path.nodes[i].rise=0.,
                _=>{}
            }
        }
        if self.path!=g.old{
            self.future.clear();
            if self.past.len()==32{self.past.pop_front();}
            self.past.push_back(g.old);
        }
        Outcome::None
    }
}

impl Desk{
    pub(in crate::selection) fn creative_contour(&self,painter:&egui::Painter){
        if let Some(s)=&self.selections.creative{s.sketch.draw(&self.view,s.tool,painter);}
    }
    pub(in crate::selection) fn creative_contour_pointer(&mut self,p:Pointer,pos:Pos2)->bool{
        let busy=self.selections.busy();
        let Some(s)=self.selections.creative.as_mut()else{return false;};
        if let Some(grab)=&s.sketch.capture{
            if (grab.p.source,grab.p.id)!=(p.source,p.id){
                if grab.p.source==Device::Finger&&p.phase==Phase::Down{
                    let start=grab.p;
                    let at=self.view.screen(grab.first);
                    s.sketch.cancel();
                    if p.source==Device::Finger{
                        self.gesture(start,at);self.gesture(p,pos);return true;
                    }
                    return false;
                }
                return true;
            }
            let outcome=s.sketch.motion(p,pos,&self.view,s.tool);
            self.context.request_repaint();
            match outcome{
                Outcome::Close=>self.close_creative_path(),
                Outcome::Oval{old,mode,reuse}=>{
                    let o=s.sketch.oval.unwrap();
                    let (base,mode)=if reuse{(s.sketch.base.clone(),s.sketch.mode)}else{(s.current.clone(),mode)};
                    s.sketch.pending=Some(Pending::Oval{old,base:base.clone(),mode});
                    self.submit_contour(o.shape(),base,mode);
                }
                Outcome::None=>{}
            }
            return true;
        }
        if !matches!(s.tool,4..=6)||p.phase!=Phase::Down{return false;}
        if busy{self.message="正在处理选区…".into();return true;}
        let m=self.raw.modifiers;
        let mode=match (m.shift,m.alt){
            (true,true)=>Mode::Intersect,(true,false)=>Mode::Add,(false,true)=>Mode::Subtract,
            _=>self.selections.options.mode,
        };
        if s.current.is_none()&&matches!(mode,Mode::Subtract|Mode::Intersect){
            self.message="请先建立选区".into();return true;
        }
        match s.sketch.start(&self.view,s.tool,p,pos,mode){
            Ok(true)=>{
                self.input.hover=None;
                self.raw.events.push(egui::Event::PointerGone);
                self.timing.control();
                self.context.request_repaint();
                true
            }
            Ok(false)=>false,
            Err(e)=>{self.message=e.into();true}
        }
    }
    pub(in crate::selection) fn close_creative_path(&mut self){
        let Some(s)=self.selections.creative.as_mut()else{return;};
        if s.sketch.pending.is_some(){return;}
        if s.sketch.path.nodes.len()<3{self.message="路径至少需要三个节点".into();return;}
        let mut draft=s.sketch.path.clone();
        draft.closed=true;
        let shape=mask::Shape::Polygon(draft.points(0.08).into_iter().map(array).collect());
        let base=s.current.clone();
        let mode=s.sketch.mode;
        s.sketch.pending=Some(Pending::Path);
        self.submit_contour(shape,base,mode);
    }
    fn submit_contour(&mut self,shape:mask::Shape,base:Mask,mode:Mode){
        let options=self.selections.options.clone();
        self.select_job("选区轮廓",move|d,_,w|{
            let mut drawn=mask::rasterize(d.dimensions(),&shape,options.aa,w)?;
            if options.feather>0.{
                drawn=mask::modify(&drawn,Modify::Feather,options.feather,false,Corner::Sharp,w.reserve(drawn.bytes())?)?;
            }
            let merged=mask::combine(base.as_ref(),&drawn,mode,w.reserve(drawn.bytes())?)?;
            Ok(Answer::Selection(Some(merged)))
        });
        if !self.selections.busy(){self.creative_polled(false);}
    }
}
