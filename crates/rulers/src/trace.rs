use super::*;
use crate::geometry::V;
mod path;
use path::Path;

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode{Free,Parallel,Perpendicular,Arc,Radial}

#[derive(Clone,Copy,Debug,PartialEq)]
pub enum Output{
    Point(InkPoint),
    /// Resume ink here. Neither connect to the previous pen position nor
    /// advance spacing, texture distance or spray time by the intervening gap.
    Gap(InkPoint),
    /// A real release. During a return path this is the last accepted pen
    /// position with its original clock, avoiding a terminal airbrush blot.
    Up(InkPoint),
}
impl Output{
    pub fn point(self)->InkPoint{match self{Self::Point(p)|Self::Gap(p)|Self::Up(p)=>p}}
}

fn valid(p:InkPoint)->bool{
    V::from(p).valid()&&p.pressure.is_finite()&&p.tilt_x.is_finite()&&p.tilt_y.is_finite()
        &&p.azimuth.is_finite()
}
fn moved(raw:InkPoint,v:V)->InkPoint{
    InkPoint{x:v.0 as f32,y:v.1 as f32,..raw}
}
fn between(a:InkPoint,b:InkPoint,p:V,t:f64)->InkPoint{
    let scalar=|x:f32,y:f32|(f64::from(x)+(f64::from(y)-f64::from(x))*t)as f32;
    let delta=(f64::from(b.azimuth)-f64::from(a.azimuth)+std::f64::consts::PI)
        .rem_euclid(std::f64::consts::TAU)-std::f64::consts::PI;
    let dt=(b.time_us.saturating_sub(a.time_us)as f64*t).round()as u64;
    InkPoint{x:p.0 as f32,y:p.1 as f32,pressure:scalar(a.pressure,b.pressure),
        tilt_x:scalar(a.tilt_x,b.tilt_x),tilt_y:scalar(a.tilt_y,b.tilt_y),
        azimuth:(f64::from(a.azimuth)+delta*t)as f32,time_us:a.time_us.saturating_add(dt)}
}

const MAX_WAIT:usize=96;
#[derive(Clone,Debug,Default)]
struct Gate{
    travel:f64,
    returning:Option<InkPoint>,
    pending:Vec<InkPoint>,
    held:bool,
}
impl Gate{
    fn allow(&mut self,delta:f64,raw:InkPoint,threshold:f64,up:bool)->bool{
        self.travel+=delta;
        if self.returning.is_some(){
            if self.travel<=0.{
                self.returning=Some(raw);
                self.travel=0.;
                self.pending.clear();
            }else if self.travel>=threshold||self.pending.len()>=MAX_WAIT{
                self.held=false;
                self.travel=0.;
                return true;
            }else if !up{
                self.pending.push(raw);
            }
            return false;
        }
        if self.travel>=-1e-7{
            self.travel=0.;
            self.held=false;
            return true;
        }
        self.held=true;
        if self.travel<=-threshold{
            self.returning=Some(raw);
            self.travel=0.;
        }
        false
    }
}

/// One physical contact. The ruler, view scale and hatch controls are frozen
/// at pen-down. Straight motion has no curve tessellation. Short undecided
/// runs retain the original packets, including same-position pressure changes.
#[derive(Clone,Debug)]
pub struct Trace{
    guide:Option<Guide>,
    hatch:Hatching,
    lazy:Lazy,
    pointer:Point,
    pixel:f64,
    start:InkPoint,
    raw:InkPoint,
    last:InkPoint,
    path:Option<Path>,
    pending:Vec<InkPoint>,
    gate:Gate,
    distance:f64,
    gaps:usize,
}
impl Trace{
    pub(super) fn new(guide:Option<Guide>,hatch:Hatching,lazy:Lazy,raw:InkPoint,pixel:f32)->Option<Self>{
        if !valid(raw)||!pixel.is_finite()||pixel<=0.{return None;}
        let pixel=f64::from(pixel).clamp(1e-6,1e5);
        let path=(guide.is_none()&&!hatch.enabled).then(||Path::choose(None,hatch,raw.into(),V(1.,0.),pixel));
        Some(Self{guide,hatch,lazy,pointer:[raw.x,raw.y],pixel,
            start:raw,raw,last:raw,path,pending:Vec::new(),gate:Gate::default(),distance:0.,gaps:0})
    }
    pub fn start(&self)->InkPoint{self.start}
    pub fn last(&self)->InkPoint{self.last}
    pub fn latest_pressure(&self)->f32{self.pending.last().copied().unwrap_or(self.raw).pressure}
    pub fn mode(&self)->Option<Mode>{self.path.map(|p|p.mode)}
    pub fn paused(&self)->bool{self.gate.held||!self.pending.is_empty()}
    pub fn gaps(&self)->usize{self.gaps}
    pub fn distance(&self)->f64{self.distance}
    pub fn cursor(&self)->Option<Cursor>{
        self.lazy.enabled.then(||Cursor{pointer:self.pointer,tip:[self.last.x,self.last.y],
            radius:(f64::from(self.lazy.radius)*self.pixel)as f32,rubber_band:self.lazy.rubber_band})
    }
    /// Only alter the position for a display-only guide point. This consumes
    /// neither a pressure packet nor a pending decision.
    pub fn hint(&self,at:Point)->Point{
        let Some(path)=self.path else{return at;};
        let last=V::from(self.last);
        let v=path.project(at.into(),last);
        if v.valid(){v.point()}else{last.point()}
    }
    pub fn push(&mut self,raw:InkPoint,mut emit:impl FnMut(Output)){
        if valid(raw){self.update(raw,false,&mut emit);}
    }
    pub fn finish(mut self,raw:InkPoint,mut emit:impl FnMut(Output)){
        let raw=if valid(raw){raw}else{self.pending.last().copied().unwrap_or(self.raw)};
        self.update(raw,true,&mut emit);
    }
    /// A lifecycle interruption has no measured lift. Resolve only the
    /// original direction samples. A held return in the hatching gate must
    /// stay dry, and neither the lazy pen nor the spray gets an extra tick.
    pub fn flush_pending(mut self,mut emit:impl FnMut(Output)){
        if let Some(&last)=self.pending.last(){
            self.resolve(V::from(last)-V::from(self.start),&mut emit);
        }
    }
    fn resolve(&mut self,mut delta:V,emit:&mut impl FnMut(Output)){
        let start=V::from(self.start);
        // A short tap or a turn before the decision threshold should still
        // choose its strongest initial displacement, not its return vector.
        for &p in &self.pending{
            let v=V::from(p)-start;
            if v.len()>delta.len(){delta=v;}
        }
        self.path=Some(Path::choose(self.guide,self.hatch,start,delta,self.pixel));
        for p in std::mem::take(&mut self.pending){self.report(p,false,emit);}
    }
    fn update(&mut self,raw:InkPoint,up:bool,emit:&mut impl FnMut(Output)){
        self.pointer=[raw.x,raw.y];
        if self.path.is_none(){
            let delta=V::from(raw)-V::from(self.start);
            if !up&&self.pending.is_empty()&&delta.len()==0.{
                self.last=raw;
                self.raw=raw;
                emit(Output::Point(raw));
                return;
            }
            // Avoid holding an entire slow, high-frequency pressure ramp
            // to decide a direction. A fast gesture gets 1.5 logical points,
            // a slow one up to 10 ms of its original samples.
            let elapsed=raw.time_us.saturating_sub(self.start.time_us);
            if !up&&delta.len()<self.pixel*1.5&&elapsed<10_000&&self.pending.len()<MAX_WAIT{
                self.pending.push(raw);
                return;
            }
            self.resolve(delta,emit);
        }
        self.report(raw,up,emit);
    }

    fn report(&mut self,raw:InkPoint,up:bool,emit:&mut impl FnMut(Output)){
        let mut path=self.path.unwrap();
        let previous=std::mem::replace(&mut self.raw,raw);
        if self.hatch.enabled{
            let travel=path.advance(previous.into(),raw.into());
            if !self.gate.allow(travel,raw,self.pixel*0.8,up){
                if up{emit(Output::Up(self.last));}
                return;
            }
            if let Some(turn)=self.gate.returning.take(){
                path.restart(self.start.into(),turn.into(),self.hatch.spacing.into());
                self.path=Some(path);
                let start=path.project(turn.into(),self.last.into());
                if !start.valid(){
                    self.gate.pending.clear();
                    self.gate.returning=Some(raw);
                    self.gate.held=true;
                    if up{emit(Output::Up(self.last));}
                    return;
                }
                self.last=moved(turn,start);
                self.gaps+=1;
                emit(Output::Gap(self.last));
                let mut saved=std::mem::take(&mut self.gate.pending);
                for p in saved.drain(..){self.accept(path,p,false,emit);}
                self.gate.pending=saved;
            }
        }
        self.accept(path,raw,up,emit);
    }
    fn accept(&mut self,path:Path,raw:InkPoint,up:bool,emit:&mut impl FnMut(Output)){
        let last=self.last;
        let target=path.project(raw.into(),last.into());
        let tip=self.lazy.follow(last,target,raw.time_us,self.pixel,up);
        let end=if self.lazy.enabled&&path.mode==Mode::Arc{
            path.project(tip,last.into())
        }else{tip};
        if !end.valid(){
            if up{emit(Output::Up(last));}
            return;
        }
        path.intermediate(last.into(),end,self.pixel,|at,t|{
            if at.valid(){self.send(between(last,raw,at,t),false,emit);}
        });
        self.send(moved(raw,end),up,emit);
    }
    fn send(&mut self,p:InkPoint,up:bool,emit:&mut impl FnMut(Output)){
        self.distance+=(V::from(p)-V::from(self.last)).len();
        self.last=p;
        emit(if up{Output::Up(p)}else{Output::Point(p)});
    }
}
