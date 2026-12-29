//! Bidirectional projective mapping. Pixel coordinates refer to pixel
//! boundaries, with sample centres at half-integers. Plane space is [0,1]².
use super::*;
use std::ops::{Add,Sub,Mul};
#[derive(Default,Debug,Clone,Copy,Serialize,Deserialize,PartialEq)]
pub struct Point{pub x:f64,pub y:f64}
impl Point{
    pub const fn new(x:f64,y:f64)->Self{Self{x,y}}
    pub fn len(self)->f64{self.x.hypot(self.y)}
    pub fn finite(self)->bool{self.x.abs()<=1e7&&self.y.abs()<=1e7}
    pub fn inside(self)->bool{(-1e-8..=1.00000001).contains(&self.x)&&(-1e-8..=1.00000001).contains(&self.y)}
    pub fn clamp(self)->Self{Self::new(self.x.clamp(0.,1.),self.y.clamp(0.,1.))}
    pub fn dot(self,b:Self)->f64{self.x*b.x+self.y*b.y}
    pub fn cross(self,b:Self)->f64{self.x*b.y-self.y*b.x}
    pub fn rotate(self,degrees:f64)->Self{let (s,c)=degrees.to_radians().sin_cos();Self::new(self.x*c-self.y*s,self.x*s+self.y*c)}
    pub fn normalized(self)->Self{self*(1./self.len().max(1e-12))}
}
impl Add for Point{type Output=Self;fn add(self,r:Self)->Self{Self::new(self.x+r.x,self.y+r.y)}}
impl Sub for Point{type Output=Self;fn sub(self,r:Self)->Self{Self::new(self.x-r.x,self.y-r.y)}}
impl Mul<f64> for Point{type Output=Self;fn mul(self,v:f64)->Self{Self::new(self.x*v,self.y*v)}}
pub const CORNERS:[Point;4]=[Point::new(0.,0.),Point::new(1.,0.),Point::new(1.,1.),Point::new(0.,1.)];

type Matrix=[f64;9];
fn project(m:&Matrix,p:Point)->Option<Point>{
    let z=m[6]*p.x+m[7]*p.y+m[8];
    if z<1e-10{return None}
    let q=Point::new((m[0]*p.x+m[1]*p.y+m[2])/z,(m[3]*p.x+m[4]*p.y+m[5])/z);
    q.finite().then_some(q)
}
#[derive(Clone,Copy,Debug)]
pub struct Transform{
    forward:Matrix,back:Matrix,
    pub bounds:[Point;2],pub signed_area:f64,
}
impl Transform{
    pub fn new(points:[Point;4])->Result<Self,String>{
        if !points.iter().all(|p|p.finite()){return Err("平面的角点必须在有效坐标范围内".into())}
        let mut min=points[0];let mut max=min;
        for p in points{min.x=min.x.min(p.x);min.y=min.y.min(p.y);max.x=max.x.max(p.x);max.y=max.y.max(p.y);}
        let span=(max.x-min.x).max(max.y-min.y);
        let [a,b,c,d]=points;
        let signed_area=(c-a).cross(d-b)*0.5;
        if span<0.025||signed_area.abs()<0.001f64.max(span*span*1e-7){
            return Err("平面交叉或过窄，请按边界顺序调整四角".into())
        }
        for i in 0..4{
            let edge=points[(i+1)%4]-points[i];
            let turn=edge.cross(points[(i+2)%4]-points[(i+1)%4])*signed_area.signum();
            if edge.len()<0.01||turn<span*span*1e-8{return Err("平面发生折叠，或有三个角点接近共线".into())}
        }
        let x=b-c;let y=d-c;let w=a+c-b-d;
        let g=w.cross(y)/x.cross(y);let h=x.cross(w)/x.cross(y);
        if [1.+g,1.+h,1.+g+h].iter().any(|v|!(1e-5..=1e5).contains(v)){
            return Err("透视压缩过强，无法显示整个平面".into())
        }
        let u=b*(1.+g)-a;let v=d*(1.+h)-a;
        let forward=[u.x,v.x,a.x,u.y,v.y,a.y,g,h,1.];
        let [i,j,k,l,m,n,o,p,_]=forward;
        let adj=[m-n*p,k*p-j,j*n-k*m,n*o-l,i-k*o,k*l-i*n,l*p-m*o,j*o-i*p,i*m-j*l];
        let det=i*adj[0]+j*adj[3]+k*adj[6];
        let back=adj.map(|a|a/det);
        let map=Self{forward,back,bounds:[min,max],signed_area};
        if !back.iter().all(|n|n.is_finite())||points.iter().enumerate().any(|(i,p)|{
            map.inverse(*p).is_none_or(|uv|(uv-CORNERS[i]).len()>1e-5)
        }){return Err("透视变换不稳定，请增大角点之间的距离".into())}
        Ok(map)
    }
    pub fn map(&self,uv:Point)->Option<Point>{project(&self.forward,uv)}
    pub fn inverse(&self,p:Point)->Option<Point>{project(&self.back,p)}
    pub fn hit(&self,p:Point)->Option<Point>{self.inverse(p).filter(|v|v.inside()).map(Point::clamp)}
    pub fn vanishing(&self,axis:usize)->Option<Point>{
        let k=axis%2;
        let z=self.forward[k+6];
        let p=Point::new(self.forward[k]/z,self.forward[k+3]/z);
        (z.abs()>1e-10&&p.finite()).then_some(p)
    }
    fn camera(&self,size:Coord)->Camera{
        let c=Point::new(size[0]as f64,size[1]as f64)*0.5;
        let [a,b,_,d,e,_,g,h,_]=self.forward;
        let u=Point::new(a,d)-c*g;let v=Point::new(b,e)-c*h;
        let estimate=(-u.dot(v)/(g*h)).sqrt();
        let span=size[0].max(size[1])as f64;
        let focal=if (span*0.07..=span*35.).contains(&estimate){estimate}else{span*0.85};
        let corners=CORNERS.map(|p|{
            let z=g*p.x+h*p.y+1.;
            let q=(self.map(p).unwrap_or_default()-c)*(z/focal);
            V(q.x,q.y,z)
        });
        Camera{corners,center:c,focal}
    }
    pub fn physical_ratio(&self,size:Coord)->Result<f64,String>{
        let [a,b,_,d]=self.camera(size).corners;
        let ratio=b.minus(a).len()/d.minus(a).len();
        if !(1e-4..=1e4).contains(&ratio){return Err("透视比例过大，无法估计长宽比".into())}
        Ok(ratio)
    }
}
#[derive(Clone,Copy)]
struct V(f64,f64,f64);
impl V{
    fn minus(self,b:Self)->Self{Self(self.0-b.0,self.1-b.1,self.2-b.2)}
    fn scale(self,s:f64)->Self{Self(self.0*s,self.1*s,self.2*s)}
    fn dot(self,b:Self)->f64{self.0*b.0+self.1*b.1+self.2*b.2}
    fn cross(self,b:Self)->Self{Self(self.1*b.2-self.2*b.1,self.2*b.0-self.0*b.2,self.0*b.1-self.1*b.0)}
    fn len(self)->f64{self.dot(self).sqrt()}
    fn unit(self)->Self{self.scale(1./self.len().max(1e-12))}
}
struct Camera{corners:[V;4],center:Point,focal:f64}
impl Camera{fn project(&self,v:V)->Point{self.center+Point::new(v.0,v.1)*(self.focal/v.2)}}

impl Plane{
    pub fn transform(&self)->Result<Transform,String>{Transform::new(self.points)}
    pub fn edge(&self,i:usize)->f64{if i%2==0{self.width}else{self.height}}
    pub fn metric(&self,uv:Point)->Point{Point::new(uv.x*self.width,uv.y*self.height)}
    pub fn uv(&self,p:Point)->Point{Point::new(p.x/self.width,p.y/self.height)}
    pub fn snap(&self,p:Point)->Point{
        let v=self.metric(p);
        let grid=|x:f64|(x/self.grid).round()*self.grid;
        self.uv(Point::new(grid(v.x),grid(v.y))).clamp()
    }
    pub fn aspect(&mut self,size:Coord)->Result<(),String>{
        let ratio=self.transform()?.physical_ratio(size)?;
        let area=self.width*self.height;
        let (w,h)=((area*ratio).sqrt(),(area/ratio).sqrt());
        if ![w,h].into_iter().all(|x|(0.01..=1e6).contains(&x)){return Err("估计的尺寸超出范围".into())}
        self.width=w;self.height=h;Ok(())
    }
    pub fn folded(&self,size:Coord,edge:usize,angle:f64,depth:f64)->Result<[Point;4],String>{
        if edge>=4||!(-178.0..=178.).contains(&angle)||!(0.01..=1e6).contains(&depth){return Err("邻接平面参数无效".into())}
        let camera=self.transform()?.camera(size);
        let start=camera.corners[edge];let end=camera.corners[(edge+1)%4];
        let tangent=end.minus(start);
        let vector=start.minus(camera.corners[(edge+3)%4]);
        let axis=tangent.unit();
        let outward=vector.minus(axis.scale(axis.dot(vector))).unit();
        let (s,c)=angle.to_radians().sin_cos();
        let shift=outward.scale(c).minus(axis.cross(outward).scale(-s)).scale(depth*tangent.len()/self.edge(edge));
        if shift.2<=-0.985*start.2.min(end.2){return Err("折面进入相机背面，请调小深度或折角".into())}
        let next=[self.points[(edge+1)%4],self.points[edge],camera.project(start.minus(shift.scale(-1.))),camera.project(end.minus(shift.scale(-1.)))];
        Transform::new(next)?;Ok(next)
    }
    /// Edge handles move along the two neighbouring projective edges.
    pub fn moved_edge(&self,i:usize,delta:Point)->Result<[Point;4],String>{
        let mut q=self.points;
        let i=i%4;let j=(i+1)%4;
        let a=q[i];let b=q[j];let tangent=b-a;
        for (index,other) in [(i,(i+3)%4),(j,(i+2)%4)]{
            let line=q[index]-q[other];
            let t=delta.cross(tangent)/line.cross(tangent);
            q[index]=q[index]+line*t;
        }
        Transform::new(q)?;Ok(q)
    }
}
