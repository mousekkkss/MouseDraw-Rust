use super::*;
use super::camera::Lens;
#[derive(Clone,Copy,Debug)]
enum Rail{
    Line(Point,Point,bool),Oval(Point,Point,Point),Bezier(Segment),Quad([Point;4],f64,f64),Lens(Lens),
}
#[derive(Clone,Copy,Debug)]
pub struct Track(Rail);
impl Track{
    pub(super) fn lens(l:Lens)->Self{Self(Rail::Lens(l))}
    fn line(a:Point,b:Point,extended:bool)->Option<Self>{
        ((b-a).norm()>1e-7).then_some(Self(Rail::Line(a,b,extended)))
    }
    fn quad(p:[Point;4])->Option<Self>{
        let [a,b,c,d]=p;
        let (x,y,z)=(b-c,d-c,a-b+c-d);
        let det=x.cross(y);if det.abs()<1e-8{return None;}
        let (g,h)=(z.cross(y)/det,x.cross(z)/det);
        if g<=-0.999999||h<=-0.999999||g+h<=-0.999999{return None;}
        Some(Self(Rail::Quad(p,g,h)))
    }
    fn looping(self)->bool{matches!(self.0,Rail::Oval(..)|Rail::Lens(_)|Rail::Quad(..))}
    pub fn at(self,t:f64)->Point{
        match self.0{
            Rail::Line(a,b,_)=>a.lerp(b,t),
            Rail::Oval(a,u,v)=>{
                let (sin,cos)=(t*TAU).sin_cos();
                a+u*cos+v*sin
            }
            Rail::Bezier(s)=>s.eval(t),
            Rail::Quad([a,b,_,d],g,h)=>{
                let (sin,cos)=(t*TAU).sin_cos();
                let (u,v)=((1.+cos)*0.5,(1.+sin)*0.5);
                (a+(b*(1.+g)-a)*u+(d*(1.+h)-a)*v)*(1./(1.+g*u+h*v))
            }
            Rail::Lens(l)=>l.at(t),
        }
    }
    pub fn nearest(self,p:Point,near:Option<f64>)->(Point,f64){
        if let Rail::Line(a,b,extended)=self.0{
            let v=b-a;let t=(p-a).dot(v)/v.dot(v);
            let t=if extended{t}else{t.clamp(0.,1.)};
            return (self.at(t),t);
        }
        let closed=self.looping();
        let score=|t:f64|{let d=self.at(t)-p;d.dot(d)};
        let mut best=(f64::INFINITY,0.);
        let steps=if near.is_some(){28}else{64};
        for i in 0..=steps{
            let t=i as f64/steps as f64;
            let d=score(t);
            if d<best.0{best=(d,t);}
        }
        let span=1./steps as f64;
        let (mut lo,mut hi)=(best.1-span,best.1+span);
        if !closed{lo=lo.max(0.);hi=hi.min(1.);}
        for _ in 0..26{
            let dt=(hi-lo)/3.;
            if score(lo+dt)<score(hi-dt){hi-=dt;}else{lo+=dt;}
        }
        let mut t=(lo+hi)*0.5;if score(t)>best.0{t=best.1;}
        if let Some(a)=near&&closed{t+=(a-t).round();}
        (self.at(t),t)
    }
}
impl Ruler{
    pub fn basic_track(&self)->Option<Track>{
        if !self.valid(){return None;}
        let p=&self.points;
        match self.kind{
            Kind::Line=>Track::line(p[0],p[1],self.extend),
            Kind::Ellipse|Kind::Concentric=>{
                let (u,v)=(p[1]-p[0],p[2]-p[0]);
                (u.cross(v).abs()>1e-7).then_some(Track(Rail::Oval(p[0],u,v)))
            }
            Kind::Curve|Kind::ParallelCurve|Kind::RadialCurve=>Some(Track(Rail::Bezier(Segment([p[0],p[1],p[2],p[3]])))),
            Kind::ProjectedEllipse=>Track::quad([p[0],p[1],p[2],p[3]]),
            _=>None,
        }
    }
    pub fn directions(&self,origin:Point)->[Option<Point>;3]{
        if !self.valid(){return [None;3];}
        let p=&self.points;
        let u=p[1]-p[0];
        let dirs=match self.kind{
            Kind::Perspective1=>[u,u.perp(),p[0]-origin],
            Kind::Perspective2=>[p[0]-origin,u.perp(),p[1]-origin],
            Kind::Perspective3=>[p[0]-origin,p[2]-origin,p[1]-origin],
            Kind::Isometric=>[u,p[2]-p[0],p[3]-p[0]],
            Kind::Grid=>[u,u.perp(),Point::ZERO],
            Kind::Radial=>[if (p[0]-origin).norm()<1e-6{u}else{p[0]-origin},Point::ZERO,Point::ZERO],
            _=>[u,Point::ZERO,Point::ZERO],
        };
        std::array::from_fn(|i|(self.axes[i]&&dirs[i].norm()>1e-7).then(||dirs[i].unit()))
    }
    pub(super) fn tracks(&self,origin:Point)->Vec<Track>{
        let p=&self.points;
        match self.kind{
            Kind::Concentric=>{
                let a=p[0];let (u,v)=(p[1]-a,p[2]-a);
                let det=u.cross(v);
                if det.abs()<1e-7{return vec![];}
                let delta=origin-a;
                let scale=delta.cross(v).hypot(u.cross(delta))/det.abs();
                vec![Track(Rail::Oval(a,u*scale,v*scale))]
            }
            Kind::ParallelCurve|Kind::RadialCurve=>{
                let mut controls=[p[0],p[1],p[2],p[3]];
                if self.kind==Kind::RadialCurve{
                    let r=(origin-p[0]).norm();
                    let mut previous=0.;let mut best=(f64::INFINITY,0.);
                    let segment=Segment(controls);
                    for j in 1..=64{
                        let t=j as f64/64.;
                        let dist=(segment.eval(t)-p[0]).norm();
                        if dist>previous&&r>=previous&&r<=dist{best=(0.,((j-1)as f64+(r-previous)/(dist-previous))/64.);break;}
                        if (dist-r).abs()<best.0{best=((dist-r).abs(),t);}
                        previous=dist;
                    }
                    let source=(segment.eval(best.1)-p[0]).unit();
                    let dest=(origin-p[0]).unit();
                    let (cos,sin)=(source.dot(dest),source.cross(dest));
                    for q in &mut controls{let v=*q-p[0];*q=p[0]+v*cos+v.perp()*sin;}
                }
                let nearest=Track(Rail::Bezier(Segment(controls))).nearest(origin,None).0;
                for q in &mut controls{*q=*q+(origin-nearest);}
                vec![Track(Rail::Bezier(Segment(controls)))]
            }
            Kind::Fisheye=>Lens::tracks(self,origin),
            _ if self.kind.class()==Class::Ordinary=>self.basic_track().into_iter().collect(),
            _=>self.directions(origin).into_iter().flatten().filter_map(|v|Track::line(origin,origin+v,true)).collect(),
        }
    }
    pub fn project_grid(&self,p:Point)->Option<Point>{
        if !self.valid(){return None;}
        let origin=self.grid_origin();
        let dirs=self.directions(origin);
        let step=self.spacing/self.divisions as f64;
        let mut nearest=None;
        let mut dist=f64::INFINITY;
        for (i,(a,b)) in [(0,1),(1,2),(0,2)].into_iter().enumerate(){
            if !self.planes[i]&&self.kind!=Kind::Grid{continue;}
            let (Some(u),Some(v))=(dirs[a],dirs[b])else{continue;};
            let den=u.cross(v);if den.abs()<1e-6{continue;}
            let t=p-origin;
            let uv=Point::new(t.cross(v)/den,u.cross(t)/den);
            let factor=|index:usize|{
                if !self.kind.perspective(){return 0.;}
                let point=match (self.kind,index){
                    (Kind::Perspective1,2)=>Some(self.points[0]),
                    (Kind::Perspective2|Kind::Perspective3,0)=>Some(self.points[0]),
                    (Kind::Perspective2|Kind::Perspective3,2)=>Some(self.points[1]),
                    (Kind::Perspective3,1)=>Some(self.points[2]),_=>None,
                };
                point.map_or(0.,|q|(q-origin).norm().max(0.001).recip())
            };
            let (fa,fb)=(factor(a),factor(b));
            let inverse=1.-uv.x*fa-uv.y*fb;
            if inverse.abs()<1e-8{continue;}
            let (x,y)=((uv.x/inverse/step).round()*step,(uv.y/inverse/step).round()*step);
            let den=1.+x*fa+y*fb;if den.abs()<1e-8{continue;}
            let candidate=origin+(u*x+v*y)*(1./den);
            if candidate.valid()&&(candidate-p).norm()<dist{dist=(candidate-p).norm();nearest=Some(candidate);}
        }
        nearest
    }
}

pub struct Constraint{
    tracks:Vec<Track>,start:Point,last:Point,t:f64,axis:Option<usize>,pixel:f64,reset:bool,
}
impl Constraint{
    pub fn start(&self)->Point{self.start}
    pub fn active(&self)->Option<Track>{self.axis.map(|i|self.tracks[i])}
    pub fn update(&mut self,p:Point,finish:bool,mut emit:impl FnMut(Point,f64))->Point{
        if !p.valid(){return self.last;}
        let motion=p-self.start;
        if self.axis.is_none(){
            if !finish&&motion.norm()<2.3*self.pixel{return self.start;}
            self.axis=self.tracks.iter().enumerate().map(|(i,t)|(i,(t.nearest(p,Some(0.)).0-p).norm()))
                .min_by(|a,b|a.1.total_cmp(&b.1)).map(|(i,_)|i);
        }
        let Some(track)=self.active()else{return p;};
        let (next,t)=track.nearest(p,Some(self.t));
        if !next.valid(){return self.last;}
        if !matches!(track.0,Rail::Line(..)){
            let (start,end)=(self.t,t);
            let mut stack=vec![(0.,1.,self.last,next,0u8)];
            while let Some((a,b,first,last,depth))=stack.pop(){
                let mid=(a+b)*0.5;
                let q=track.at(start+(end-start)*mid);
                if !q.valid(){continue;}
                let err=(q-first.lerp(last,0.5)).norm();
                if depth<6&&(err>self.pixel*0.22||(end-start).abs()*(b-a)>0.11){
                    stack.push((mid,b,q,last,depth+1));
                    stack.push((a,mid,first,q,depth+1));
                }else if b<1.{emit(last,b);}
            }
        }
        self.t=t;self.last=next;
        if self.reset&&self.tracks.len()>1&&motion.norm()<=1.25*self.pixel{self.axis=None;self.t=0.;}
        next
    }
}
impl Rulers{
    pub fn begin(&self,p:Point,pixel:f64,layer:&str)->Option<Constraint>{
        if !self.visible||!self.snap||!p.valid()||pixel<=0.||!pixel.is_finite(){return None;}
        let active=self.current();let mut best=None;
        let mut reach=self.radius*pixel;let mut fallback=None;
        for (i,r) in self.items.iter().enumerate().rev(){
            if !r.visible||!r.snap||!r.belongs_to(layer)||!r.valid(){continue;}
            match r.kind.class(){
                Class::Ordinary if self.ordinary=>{
                    let Some(track)=r.basic_track()else{continue;};
                    let (q,t)=track.nearest(p,None);
                    let gap=(q-p).norm();
                    if gap<=reach{
                        best=Some(Constraint{tracks:vec![track],start:q,last:q,t,axis:Some(0),pixel,reset:false});
                        reach=gap;
                    }
                }
                Class::Grid if self.grid=>if fallback.is_none()||active==Some(i){fallback=Some(r);},
                Class::Special if self.special=>if fallback.is_none()||active==Some(i){fallback=Some(r);},
                _=>{}
            }
        }
        if best.is_some(){return best;}
        let ruler=fallback?;
        let origin=if self.grid&&ruler.grid_snap{
            ruler.project_grid(p).filter(|q|(*q-p).norm()<=reach).unwrap_or(p)
        }else{p};
        let tracks=ruler.tracks(origin);
        if tracks.is_empty(){return None;}
        let single=tracks.len()==1;
        let t=if single{tracks[0].nearest(origin,None).1}else{0.};
        Some(Constraint{tracks,start:origin,last:origin,t,axis:single.then_some(0),pixel,reset:self.reset_direction})
    }
}
