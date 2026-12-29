use super::*;

#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Projection{#[default] Equidistant,Equisolid,Stereo}
impl Projection{
    fn forward(self,angle:f64)->f64{
        match self{Self::Equidistant=>angle,Self::Equisolid=>(angle*0.5).sin(),Self::Stereo=>(angle*0.5).tan()}
    }
    fn inverse(self,length:f64)->f64{
        match self{Self::Equidistant=>length,Self::Equisolid=>length.clamp(0.,1.).asin()*2.,Self::Stereo=>length.atan()*2.}
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
#[serde(default,rename_all="camelCase")]
pub struct Camera{
    pub yaw:f64,pub pitch:f64,pub roll:f64,pub fov:f64,pub projection:Projection,pub shift_x:f64,pub shift_y:f64,
    #[serde(flatten)]pub extra:Extras,
}
impl Default for Camera{
    fn default()->Self{
        Self{yaw:24.,pitch:10.,roll:0.,fov:192.,projection:Projection::Equidistant,shift_x:0.,shift_y:0.,extra:Extras::new()}
    }
}
#[derive(Clone,Copy,Debug)]
pub(super) struct Ray(f64,f64,f64);
impl Ray{
    fn dot(self,b:Self)->f64{self.0*b.0+self.1*b.1+self.2*b.2}
    fn add(self,b:Self)->Self{Self(self.0+b.0,self.1+b.1,self.2+b.2)}
    fn scale(self,s:f64)->Self{Self(self.0*s,self.1*s,self.2*s)}
    fn unit(self)->Option<Self>{
        let n=self.dot(self).sqrt();(n>1e-8).then(||self.scale(1./n))
    }
}
impl Camera{
    pub fn valid(&self)->bool{
        self.yaw.abs()<=180.&&self.pitch.abs()<=89.&&self.roll.abs()<=180.&&
            (8.0..=312.).contains(&self.fov)&&self.shift_x.abs()<=500.&&self.shift_y.abs()<=500.
    }
    fn axes(&self)->[Ray;3]{
        let (sy,cy)=self.yaw.to_radians().sin_cos();let(sp,cp)=self.pitch.to_radians().sin_cos();
        let (sr,cr)=self.roll.to_radians().sin_cos();
        let rotate=|x,y,z|Ray(x*cr-y*sr,x*sr+y*cr,z);
        [rotate(cy,sy*sp,-sy*cp),rotate(0.,cp,sp),rotate(sy,-cy*sp,cy*cp)]
    }
    /// Reposition vanishing points of a rectilinear camera. Two-point
    /// perspective keeps the vertical direction at infinity.
    pub fn apply(&self,r:&mut Ruler,size:[u32;2])->Result<()>{
        if !self.valid()||!r.valid(){return Err(BAD.into());}
        if r.kind==Kind::Fisheye{r.camera=Some(self.clone());return Ok(());}
        if !r.kind.perspective()||self.fov>=179.{return Err("请使用小于 179° 的线性透视视角".into());}
        let [w,h]=size.map(f64::from);
        let origin=Point::new(w*(0.5+self.shift_x*0.01),h*(0.5+self.shift_y*0.01));
        let mut cam=self.clone();
        if r.kind==Kind::Perspective1{cam.yaw=0.;}
        if r.kind!=Kind::Perspective3{cam.pitch=0.;}
        let axes=cam.axes();
        let focus=w*0.5/(cam.fov.to_radians()*0.5).tan();
        let project=|v:Ray|->Result<Point>{
            let p=origin+Point::new(v.0,v.1)*(focus/v.2);
            if !p.valid(){return Err("消失点位于无穷远，请调整偏航或俯仰角".into());}
            Ok(p)
        };
        let mut pts=r.points.clone();
        if r.kind==Kind::Perspective1{
            pts[0]=origin;pts[1]=origin+Point::from_angle(cam.roll.to_radians())*(w*0.35);
        }else{
            pts[0]=project(axes[0])?;pts[1]=project(axes[2])?;
            if r.kind==Kind::Perspective3{pts[2]=project(axes[1])?;}
        }
        if r.locked||r.fixed.iter().any(|&i|pts[i]!=r.points[i]){return Err("请先解锁需要移动的尺规控制点".into());}
        r.points=pts;r.camera=Some(cam);Ok(())
    }
}
#[derive(Clone,Copy,Debug)]
pub(super) struct Lens{
    center:Point,u:Point,v:Point,projection:Projection,edge:f64,start:Ray,tangent:Ray,
}
impl Lens{
    pub(super) fn tracks(r:&Ruler,p:Point)->Vec<Track>{
        let camera=r.camera.clone().unwrap_or_default();
        let [center,x,y,..]=r.points[..]else{return vec![];};
        let (u,v)=(x-center,y-center);
        let det=u.cross(v);
        if det.abs()<1e-8{return vec![];}
        let center=center+u*(camera.shift_x*0.01)+v*(camera.shift_y*0.01);
        let xy=Point::new((p-center).cross(v)/det,u.cross(p-center)/det);
        let distance=xy.norm();
        let projection=camera.projection;
        let edge=projection.forward(camera.fov.to_radians()*0.5);
        let theta=projection.inverse(distance*edge);
        if theta>PI-1e-4{return vec![];}
        let d=xy.unit()*theta.sin();let start=Ray(d.x,d.y,theta.cos());
        let mut out=Vec::with_capacity(3);
        for (i,axis) in camera.axes().into_iter().enumerate(){
            if !r.axes[i]{continue;}
            if let Some(tangent)=axis.add(start.scale(-axis.dot(start))).unit(){
                let lens=Self{center,u,v,projection,edge,start,tangent};
                out.push(Track::lens(lens));
            }
        }
        out
    }
    pub(super) fn at(self,t:f64)->Point{
        let (s,c)=(t*TAU).sin_cos();
        let d=self.start.scale(c).add(self.tangent.scale(s));
        let xy=Point::new(d.0,d.1).unit()*(self.projection.forward(d.2.clamp(-1.,1.).acos().min(PI-0.0001))/self.edge);
        self.center+self.u*xy.x+self.v*xy.y
    }
}
