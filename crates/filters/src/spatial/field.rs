//! Continuous blur fields combine spatial pins with a bounded velocity grid.
//! Motion is interpolated per path, then blended using inverse distance.
use super::*;
use super::art::ease;
use crate::{Gallery,Mode,Pin,Mask};
#[derive(Clone,Copy,Default)]
pub(super) struct Sample{
    pub radius:f64,pub depth:f64,pub amount:f64,pub stretch:[f64;3],
    pub motion:[f64;4],pub pivot:[f64;2],pub turn:f64,
}
struct Segment{
    p:[f64;2],unit:[f64;2],length:f64,a:[f64;2],b:[f64;2],curvature:f64,
}
struct Grid{step:f64,width:usize,values:Vec<[f32;4]>}
impl Grid{
    fn build(g:&Gallery,size:Coord,ctx:&Context)->Result<Option<Self>,String>{
        if !g.enabled.contains(&Mode::Path)||g.speed==0.{return Ok(None)}
        let [w,h]=size.map(f64::from);
        let speed=g.scale(size)*g.speed*0.01;
        let mut paths=Vec::new();let mut count=0;
        for path in g.path.iter().filter(|q|q.enabled){
            let samples=path.spline(w,h);
            let mut segments=Vec::new();
            for (i,pair) in samples.windows(2).enumerate(){
                let a=pair[0];let b=pair[1];
                let (dx,dy)=(b.x-a.x,b.y-a.y);
                let length=dx.hypot(dy);
                if length<1e-4{continue}
                let p=if a.corner||i==0{a}else{samples[i-1]};
                let q=if b.corner||i+2>=samples.len(){b}else{samples[i+2]};
                let (u,v)=(b.x-p.x,b.y-p.y);let (x,y)=(q.x-a.x,q.y-a.y);
                let curvature=(u*y-v*x)/((u.hypot(v)*x.hypot(y)).max(1e-5)*length);
                segments.push(Segment{p:[a.x,a.y],unit:[dx/length,dy/length],length,
                    a:[a.length*speed,a.bend*speed],b:[b.length*speed,b.bend*speed],curvature})
            }
            if !segments.is_empty(){count+=segments.len();paths.push(segments)}
        }
        if count==0{return Ok(None)}
        let budget=(15e6/count as f64).min(80000.);
        let step=(w*h/budget).sqrt().max(3.).max((w+h)/budget);
        let width=(w/step).ceil() as usize+1;let height=(h/step).ceil() as usize+1;
        let mut values=Vec::with_capacity(width*height);
        for j in 0..height{
            ctx.checkpoint()?;
            for i in 0..width{
                if i&127==127{ctx.checkpoint()?}
                let x=i as f64*step;let y=j as f64*step;
                let mut sum=[0.;4];let mut total=0.;
                for path in &paths{
                    let mut best=(f64::INFINITY,0.,&path[0]);
                    for s in path{
                        let u=x-s.p[0];let v=y-s.p[1];
                        let along=(u*s.unit[0]+v*s.unit[1]).clamp(0.,s.length);
                        let dist=(u-s.unit[0]*along).powi(2)+(v-s.unit[1]*along).powi(2);
                        if dist<best.0{best=(dist,along/s.length,s)}
                    }
                    let (d,t,s)=best;
                    let [velocity,bend]=[0,1].map(|k|s.a[k]+t*(s.b[k]-s.a[k]));
                    let bend=bend+(2.*s.curvature*velocity*velocity).clamp(-velocity,velocity);
                    let weight=1./(4.+d);
                    let [u,v]=s.unit;
                    sum[0]+=weight*velocity*u;sum[1]+=weight*velocity*v;
                    sum[2]-=weight*bend*v;sum[3]+=weight*bend*u;
                    total+=weight
                }
                values.push(sum.map(|q|(q/total) as f32))
            }
        }
        Ok(Some(Self{step,width,values}))
    }
    fn at(&self,x:f64,y:f64)->[f64;4]{
        let u=x/self.step;let v=y/self.step;
        let i=v as usize*self.width+u as usize;
        let a=u.fract();let b=v.fract();
        std::array::from_fn(|k|{
            let across=|j:usize|self.values[j][k] as f64*(1.-a)+self.values[j+1][k] as f64*a;
            across(i)*(1.-b)+across(i+self.width)*b
        })
    }
}
struct Fixed{
    pin:Pin,x:f64,y:f64,radius:f64,s:f64,c:f64,rx:f64,ry:f64,power:f64,
    pivot:[f64;2],short:f64
}
impl Fixed{
    fn make(p:Pin,size:Coord,scale:f64)->Self{
        let [w,h]=size.map(f64::from);
        let short=w.min(h);
        let (s,c)=p.angle.to_radians().sin_cos();
        Self{pin:p,x:p.x*w,y:p.y*h,radius:p.radius*scale,s,c,rx:1./(p.rx*short),ry:1./(p.ry*short),
            power:2.+p.corners*0.12,pivot:[p.pivot_x*w,p.pivot_y*h],short}
    }
    fn ellipse(&self,x:f64,y:f64)->f64{
        let u=(x*self.c+y*self.s)*self.rx;let v=(y*self.c-x*self.s)*self.ry;
        let d=if self.power==2.{u.hypot(v)}else{(u.abs().powf(self.power)+v.abs().powf(self.power)).powf(1./self.power)};
        if d>=1.{return 1.}
        let inner=if let Some(corners)=self.pin.inner_corners{
            let a=(v.atan2(u)*std::f64::consts::FRAC_2_PI+5.5).rem_euclid(4.);
            let i=a as usize;
            corners[i]+(corners[(i+1)%4]-corners[i])*ease(a.fract())
        }else{self.pin.inner};
        ease((d-inner)/(1.-inner))
    }
}
pub(super) struct Field<'a>{
    g:&'a Gallery,depth:Option<&'a Mask>,field:Vec<Fixed>,iris:Vec<Fixed>,tilt:Vec<Fixed>,spin:Vec<Fixed>,
    grid:Option<Grid>,pub max_radius:f64,pub max_angle:f64,pub max_motion:f64,
}
pub(super) fn limits(g:&Gallery,size:Coord)->[f64;3]{
    let scale=g.scale(size);
    if g.mode==Mode::Lens{return [g.lens.radius*scale,0.,0.]}
    let mut radius=0f64;let mut angle=0f64;let mut length=0f64;
    for &mode in &g.enabled{
        for p in g.pins(mode).iter().filter(|p|p.enabled){
            if mode==Mode::Spin{angle=angle.max(p.spin.to_radians())}else{radius=radius.max(p.radius*scale)}
        }
        if mode==Mode::Path{
            for p in g.path.iter().filter(|p|p.enabled).flat_map(|p|&p.points){
                length=length.max((p.length+p.bend.abs())*scale*g.speed*0.01)
            }
        }
    }
    [radius,angle,length]
}
impl<'a> Field<'a>{
    pub fn new(g:&'a Gallery,size:Coord,depth:Option<&'a Mask>,ctx:&Context)->Result<Self,String>{
        if g.needs_depth()&&depth.is_none(){return Err("镜头模糊缺少深度快照，请重新选择深度来源".into())}
        let make=|mode:Mode|g.pins(mode).iter().filter(|p|p.enabled&&g.enabled.contains(&mode))
            .map(|&p|Fixed::make(p,size,g.scale(size))).collect();
        let [max_radius,max_angle,max_motion]=limits(g,size);
        Ok(Self{g,depth:if g.needs_depth(){depth}else{None},field:make(Mode::Field),iris:make(Mode::Iris),
            tilt:make(Mode::Tilt),spin:make(Mode::Spin),grid:Grid::build(g,size,ctx)?,max_radius,max_angle,max_motion})
    }
    pub fn measure(&self,x:u32,y:u32)->f64{
        let Some(depth)=self.depth else{return 1.};
        let value=depth.value(x,y) as f64/MAX;
        if self.g.lens.invert{1.-value}else{value}
    }
    pub fn at(&self,x:u32,y:u32)->Sample{
        let mut out=Sample::default();
        if self.g.mode==Mode::Lens{
            out.depth=self.measure(x,y);
            let diff=if self.depth.is_some(){(out.depth-self.g.lens.focus/255.).abs()}else{1.};
            out.radius=diff*self.max_radius;
            if out.radius>0.{out.amount=diff}
            return out
        }
        let x=x as f64+0.5;let y=y as f64+0.5;
        for (pins,iris) in [(&self.field,false),(&self.iris,true)]{
            if pins.is_empty(){continue}
            let mut k=1f64;let mut total=0.;let mut value=0.;
            for p in pins{
                let dx=x-p.x;let dy=y-p.y;
                let falloff=1./(dx*dx+dy*dy+if iris{1.}else{1e-5});
                if iris{k=k.min(1.-(1.-p.ellipse(dx,dy))*p.pin.focus*0.01)}
                value+=falloff*p.radius;total+=falloff
            }
            out.radius=out.radius.hypot(k*value/total)
        }
        if !self.tilt.is_empty(){
            let mut nearest=f64::INFINITY;
            for p in &self.tilt{
                let height=((y-p.y)*p.c-(x-p.x)*p.s)/p.short;
                let transition=if height>=0.{ease((height-p.pin.lower)/p.pin.lower_fade)}
                    else{ease((-height-p.pin.upper)/p.pin.upper_fade)};
                let radius=p.radius*(1.-(1.-transition)*p.pin.focus*0.01);
                if radius<nearest{
                    nearest=radius;
                    let factor=if height>=0.||self.g.symmetric{self.g.distortion*0.01*transition}else{0.};
                    out.stretch=[p.c,p.s,factor];
                }
            }
            out.radius=out.radius.hypot(nearest)
        }
        if self.max_radius>0.{out.amount=out.radius/self.max_radius}
        if let Some(grid)=&self.grid{
            out.motion=grid.at(x,y);
            let [a,b,c,d]=out.motion;
            if self.max_motion>0.{out.amount=out.amount.max((a.hypot(b)+c.hypot(d))/self.max_motion)}
        }
        if self.max_angle>0.{
            let mut sum=0.;let mut angle=0.;let mut reach=0f64;
            for p in &self.spin{
                if p.pin.spin==0.{continue}
                let t=1.-p.ellipse(x-p.x,y-p.y);
                out.pivot[0]+=(x-p.pivot[0])*t;out.pivot[1]+=(y-p.pivot[1])*t;
                angle+=t*p.pin.spin.to_radians();sum+=t;reach=reach.max(t)
            }
            if sum>0.{
                out.pivot=out.pivot.map(|v|v/sum);out.turn=reach*angle/sum;
                out.amount=out.amount.max(out.turn/self.max_angle)
            }
        }
        out.amount=out.amount.min(1.);
        out
    }
}
