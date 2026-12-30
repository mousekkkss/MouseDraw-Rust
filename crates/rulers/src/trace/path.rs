use super::*;
use crate::geometry::Ring;

#[derive(Clone,Copy,Debug)]
enum Kind{
    Free{shift:V},
    Line,
    Ray{center:V,sense:f64},
    Arc{ring:Ring,radius:f64,sense:f64},
}

#[derive(Clone,Copy,Debug)]
pub(super) struct Path{
    pub mode:Mode,
    origin:V,
    axis:V,
    kind:Kind,
}
fn sign(t:f64)->f64{if t<0.{-1.}else{1.}}
fn wrap(t:f64)->f64{
    (t+std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)-std::f64::consts::PI
}
fn quantize(v:f64,step:f64)->f64{if step>0.{(v/step).round()*step}else{v}}

impl Path{
    pub fn choose(guide:Option<Guide>,hatch:Hatching,start:V,motion:V,pixel:f64)->Self{
        let line=|mode,axis:V|Self{mode,origin:start,axis:axis*sign(axis.dot(motion)),kind:Kind::Line};
        let forward=if motion.len()>1e-8{motion.unit()}else{V(1.,0.)};
        match guide{
            None=>match hatch.angle.filter(|_|hatch.enabled){
                Some(a)=>line(Mode::Parallel,V::polar(f64::from(a))),
                None=>Self{mode:Mode::Free,origin:start,axis:forward,kind:Kind::Free{shift:V::default()}},
            },
            Some(Guide::Line(l))=>{
                let u=l.delta().unit();
                let v=u.orthogonal();
                if u.dot(motion).abs()>=v.dot(motion).abs(){line(Mode::Parallel,u)}
                else{line(Mode::Perpendicular,v)}
            }
            Some(Guide::Ellipse(e))=>{
                let ring=e.ring();
                let r=start-ring.center;
                if r.len()<=pixel*0.02{
                    return Self{mode:Mode::Radial,origin:start,axis:forward,
                        kind:Kind::Ray{center:ring.center,sense:1.}};
                }
                let radial=r.unit();
                let local=ring.local(start);
                let tangent=ring.tangent(local.angle()).unit();
                // On a flattened ellipse, an actual radius and a normal to
                // the ellipse differ. Compare the two real path directions.
                if radial.dot(motion).abs()>tangent.dot(motion).abs(){
                    let sense=sign(radial.dot(motion));
                    Self{mode:Mode::Radial,origin:start,axis:radial*sense,
                        kind:Kind::Ray{center:ring.center,sense}}
                }else{
                    let sense=sign(tangent.dot(motion));
                    Self{mode:Mode::Arc,origin:start,axis:tangent*sense,
                        kind:Kind::Arc{ring,radius:local.len(),sense}}
                }
            }
        }
    }
    pub fn advance(self,a:V,b:V)->f64{
        match self.kind{
            Kind::Arc{ring,radius,sense}=>{
                let a=ring.local(a);
                let b=ring.local(b);
                if a.len()<1e-8||b.len()<1e-8{return 0.;}
                let t=a.angle();
                let turn=wrap(b.angle()-t);
                turn*radius*ring.tangent(t+turn*0.5).len()*sense
            }
            _=>(b-a).dot(self.axis),
        }
    }

    /// Freeze a fresh anchor at the turning point, never at the packet
    /// where the small forward-motion threshold was finally crossed.
    pub fn restart(&mut self,start:V,at:V,spacing:f64){
        match self.kind{
            Kind::Line|Kind::Free{..}=>{
                let normal=self.axis.orthogonal();
                let offset=(at-start).dot(normal);
                let shift=normal*(quantize(offset,spacing)-offset);
                self.origin=at+shift;
                if let Kind::Free{..}=self.kind{self.kind=Kind::Free{shift};}
            }
            Kind::Ray{center,sense}=>{
                let initial=start-center;
                let d=at-center;
                if d.len()<=1e-8{return;}
                let unit=if spacing>0.&&initial.len()>1e-8{
                    let step=spacing/initial.len();
                    let t=initial.angle();
                    V::polar(t+quantize(wrap(d.angle()-t),step))
                }else{d.unit()};
                self.axis=unit*sense;
                self.origin=center;
            }
            Kind::Arc{ring,radius,sense}=>{
                let original=ring.local(start).len();
                let target=ring.local(at).len();
                let r=original+quantize(target-original,spacing);
                let r=if r>1e-6{r}else{radius};
                self.kind=Kind::Arc{ring,radius:r,sense};
            }
        }
    }

    pub fn project(self,raw:V,last:V)->V{
        match self.kind{
            Kind::Free{shift}=>raw+shift,
            Kind::Line|Kind::Ray{..}=>self.origin+self.axis*((raw-self.origin).dot(self.axis)),
            Kind::Arc{ring,radius,..}=>{
                let local=ring.local(raw);
                if local.len()<1e-8{return last;}
                ring.at(local.angle(),radius)
            }
        }
    }

    /// Add points only where a straight chord would visibly cut the curve.
    /// For p(t)=c+(a cos t,b sin t), |p''| <= a. The interpolation error is
    /// at most a*dt²/8. Limit extreme out-of-view packets independently.
    pub fn intermediate(self,from:V,to:V,pixel:f64,mut send:impl FnMut(V,f64)){
        let Kind::Arc{ring,radius,..}=self.kind else{return;};
        let p=ring.local(from).angle();
        let turn=wrap(ring.local(to).angle()-p);
        let tolerance=(pixel*0.18).clamp(0.005,0.25);
        let count=(turn.abs()*(radius/(8.*tolerance)).sqrt()).ceil().clamp(1.,1024.)as u32;
        for i in 1..count{
            let t=f64::from(i)/f64::from(count);
            send(ring.at(p+turn*t,radius),t);
        }
    }
}
