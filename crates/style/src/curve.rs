//! Monotone piecewise cubic interpolation with per-node corner handles.
use super::*;
pub fn evaluate(key:Contour,knots:Option<&[Knot]>,x:f64)->f64{
    let x=unit(x);
    let Some(nodes)=knots.filter(|v|v.len()>=2)else{return match key{
        Contour::Linear=>x,Contour::Smooth=>x*x*(3.-2.*x),Contour::Cone=>2.*x.min(1.-x),
        Contour::Ring=>(2.*std::f64::consts::PI*x).sin().powi(2),
        Contour::Steps=>(x*4.).round()*0.25,Contour::Half=>(x*(2.-x)).sqrt(),
        Contour::Shallow=>x.sqrt(),Contour::Deep=>x*x,
    }};
    let i=nodes.partition_point(|q|q.x<=x).saturating_sub(1).min(nodes.len()-2);
    let a=nodes[i];let b=nodes[i+1];
    let width=(b.x-a.x).max(1./65536.);
    let t=unit((x-a.x)/width);
    let slope=|n:usize|(nodes[n+1].y-nodes[n].y)/(nodes[n+1].x-nodes[n].x).max(1./65536.);
    let tangent=|n:usize|{
        if !nodes[n].curved||n==0||n==nodes.len()-1{return slope(i)}
        let (left,right)=(slope(n-1),slope(n));
        if left*right<=0.{0.}else{2.*left*right/(left+right)}
    };
    let s=t*t*(3.-2.*t);
    unit(a.y+(b.y-a.y)*s+width*t*(1.-t)*((1.-t)*tangent(i)-t*tangent(i+1)))
}
pub(super) struct Curve{values:Box<[f32]>,smooth:bool}
impl Curve{
    pub fn new(key:Contour,knots:Option<&[Knot]>,smooth:bool)->Self{
        let n=if smooth{1024}else{15};
        let values=(0..=n).map(|i|evaluate(key,knots,i as f64/n as f64)as f32).collect();
        Self{values,smooth}
    }
    pub fn at(&self,x:f64)->f64{
        let n=self.values.len()-1;let u=unit(x)*n as f64;
        if !self.smooth{return self.values[u.round()as usize]as f64}
        let i=(u as usize).min(n-1);
        let a=self.values[i]as f64;let b=self.values[i+1]as f64;
        a+(b-a)*(u-i as f64)
    }
}
