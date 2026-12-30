use super::*;
use std::f64::consts::TAU;

fn snap(v:f64)->f64{
    if (v-v.round()).abs()<1e-9{v.round()}else{v}
}
#[derive(Clone,Copy,Debug)]
pub struct Stamp{
    forward:[f64;6],back:[f64;6],
    pub scale:f64,region:Rect,
}
fn affine([a,b,c,d,tx,ty]:[f64;6],[x,y]:Point)->Point{
    [a*x+c*y+tx,b*x+d*y+ty]
}
impl Stamp{
    fn new(pivot:Point,to:Point,angle:f64,scale:f64,reflected:bool)->Option<Self>{
        if scale<0.001{return None;}
        let (s,c)=angle.sin_cos();
        let (a,b)=(snap(c*scale),snap(s*scale));
        let (c,d)=if reflected{(b,-a)}else{(-b,a)};
        let [x,y]=pivot;
        let (tx,ty)=(snap(to[0]-a*x-c*y),snap(to[1]-b*x-d*y));
        let forward=[a,b,c,d,tx,ty];
        if forward==[1.,0.,0.,1.,0.,0.]{return None;}
        let det=a*d-b*c;
        let back=[d/det,-b/det,-c/det,a/det,(c*ty-d*tx)/det,(b*tx-a*ty)/det].map(snap);
        Some(Self{forward,back,scale,region:[0;4]})
    }
    pub(crate) fn region(self)->Rect{self.region}
    pub fn map(self,p:Point)->Point{affine(self.forward,p)}
    pub(crate) fn inverse(self,p:Point)->Point{affine(self.back,p)}
    pub(crate) fn quadrature(self)->u32{
        if self.scale>=0.999{1}else if self.scale>=0.45{2}else{4}
    }
    pub(crate) fn cover(self,[x,y,r,b]:Rect)->Rect{
        let mut l=f64::INFINITY;let mut t=l;
        let mut right=f64::NEG_INFINITY;let mut bottom=right;
        for corner in [[x,y],[x,b],[r,y],[r,b]]{
            let [u,v]=self.map(corner.map(f64::from));
            l=l.min(u);t=t.min(v);right=right.max(u);bottom=bottom.max(v);
        }
        let guard=(self.scale*std::f64::consts::FRAC_1_SQRT_2).ceil()as i32;
        [l.floor()as i32-guard,t.floor()as i32-guard,right.ceil()as i32+guard,bottom.ceil()as i32+guard]
    }
}
fn distance(a:Point,b:Point)->f64{(a[0]-b[0]).hypot(a[1]-b[1])}

/// Sample by cumulative path length, independent of the tablet packet
/// frequency. Repeated stationary packets have zero contribution.
pub fn paths(points:&[Point],copies:u16)->Result<Vec<Point>>{
    if points.len()<2||points.len()>8192||!(1..=256).contains(&copies)
        ||points.iter().flatten().any(|x|!x.is_finite()||x.abs()>262144.){return Err(INVALID.into());}
    let length=points.windows(2).map(|p|distance(p[0],p[1])).sum::<f64>();
    if length<1e-6{return Err("路径太短，请重新拖动".into());}
    let mut samples=Vec::with_capacity(copies as usize);
    let mut start=0.;
    let mut i=1;
    for j in 0..copies{
        let t=if copies==1{0.5}else{f64::from(j)/f64::from(copies-1)};
        let target=t*length;
        loop{
            let a=points[i-1];let b=points[i];let span=distance(a,b);
            if (span>0.&&start+span>=target)||i+1==points.len(){
                let u=if span>0.{((target-start)/span).clamp(0.,1.)}else{1.};
                samples.push([a[0]+u*(b[0]-a[0]),a[1]+u*(b[1]-a[1])]);
                break;
            }
            start+=span;i+=1;
        }
    }
    Ok(samples)
}

/// Returns additional instances only. The original remains in the layer
/// and is never composited over itself for an identity transform.
pub fn placements(src:&Source,s:&Spec)->Result<Vec<Stamp>>{
    s.check()?;
    let mut stamps=Vec::new();
    match s.kind{
        Kind::Symmetry=>{
            let step=TAU*f64::from(s.sector)/(100.*f64::from(s.planes));
            for i in 0..s.planes{
                let theta=f64::from(i)*step;
                if i!=0{
                    stamps.extend(Stamp::new(s.center,s.center,s.direction+theta,1.,false));
                }
                if s.reflect{
                    let axis=2.*s.direction+theta;
                    stamps.extend(Stamp::new(s.center,s.center,axis,1.,true));
                }
            }
        }
        Kind::Path=>{
            let p=paths(&s.path,s.copies)?;
            for (i,to) in p.into_iter().enumerate(){
                let u=if s.copies==1{1.}else{i as f64/f64::from(s.copies-1)};
                let scale=1.+f64::from(s.size)*u*0.01;
                let angle=f64::from(s.angle).to_radians()*u;
                stamps.extend(Stamp::new(src.midpoint(),to,angle,scale,false));
            }
        }
        _=>return Err(INVALID.into()),
    }
    for copy in &mut stamps{copy.region=copy.cover(src.bounds);}
    Ok(stamps)
}
