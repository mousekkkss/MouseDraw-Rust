//! Editable colour ramps and pattern fills. All distances and stop positions
//! refer to the document. Preview, undo and final rendering share this model.
#![forbid(unsafe_code)]
use mousedraw_canvas::{Color,Document,Depth,Coord,Layer,Tiles,Tile,CLEAR,EDGE,SIDE,PIXELS,mul,rgba16,rgba8};
use mousedraw_workset::Context;
use std::sync::Arc;
pub type Result<T> = std::result::Result<T,String>;
pub const FULL:u16=u16::MAX;
pub struct Work<'a>{ctx:&'a Context,remaining:usize}
impl<'a> Work<'a>{
    pub fn new(ctx:&'a Context,bytes:usize)->Self{Self{ctx,remaining:bytes}}
    pub fn context(&self)->&'a Context{self.ctx}
    pub fn remaining(&self)->usize{self.remaining}
    pub fn checkpoint(&self)->Result<()>{self.ctx.checkpoint()}
    pub fn reserve(&mut self,bytes:usize)->Result<()>{
        self.checkpoint()?;
        self.remaining=self.remaining.checked_sub(bytes).ok_or("填充超出可用内存预算，请缩小范围或减少图案尺寸")?;
        Ok(())
    }
}
fn quantize(c:Color,depth:Depth)->Color{
    if depth==Depth::Eight{rgba16(rgba8(c))}else{c}
}
use serde::{Deserialize,Serialize};
use serde_json::Value;

mod table;
pub mod archive;
mod pattern;
mod layer;
mod render;
pub mod preset;
pub use mousedraw_ramp::*;
pub use pattern::{Direction,Repeat,Tint,Pattern,Swatch};
pub use render::{Source,draw,preview};
pub use layer::{open,detach,save,project,pattern_tile,embed};
#[cfg(test)]mod tests;

#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Kind{#[default] Linear,Radial,Angle,Reflected,Diamond}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
#[serde(rename_all="lowercase")]
pub enum Spread{#[default] Clamp,Repeat,Reflect,Transparent}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
#[serde(tag="kind",rename_all="lowercase")]
pub enum Material{
    Solid{color:String,#[serde(skip_serializing_if="Option::is_none")]rgb16:Option<[u16;3]>},
    Pattern(Pattern),
}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
pub struct Spec{
    pub kind:Kind,pub start:Point,pub end:Point,pub axis:Point,pub ramp:Ramp,
    #[serde(default)]pub reverse:bool,
    #[serde(default)]pub dither:bool,
    #[serde(default)]pub spread:Spread,
    #[serde(skip_serializing_if="Option::is_none")]pub fill:Option<Material>,
    #[serde(skip_serializing_if="Option::is_none")]pub perspective:Option<[f64;2]>,
}
impl Spec{
    pub fn new(size:Coord,ramp:Ramp)->Self{
        let [w,h]=size.map(|v|v as f64);
        let a=Point{x:0.,y:h/2.};
        Self{kind:Kind::Linear,start:a,end:a.translated(w,0.),axis:a.translated(0.,w),ramp,reverse:false,dither:true,spread:Spread::Clamp,fill:None,perspective:None}
    }
    pub fn solid(rgb:[u16;3])->Self{
        let color=hex(rgb);
        let mut model=Self::new([1,1],Ramp::pair(rgb,rgb));
        model.set_line(Point::default(),[1.,0.].into(),Some(1.));
        model.dither=false;
        model.fill=Some(Material::Solid{color,rgb16:Some(rgb)});model
    }
    pub fn swatch(tile:Swatch)->Self{
        let mut m=Self::new([tile.width,tile.height],Ramp::default());
        m.set_line(Point::default(),[tile.width as f64,0.].into(),Some(tile.height as f64/tile.width.max(1)as f64));
        m.dither=false;m.spread=Spread::Repeat;m.fill=Some(Material::Pattern(Pattern::new(tile)));m
    }
    pub fn title(&self)->&'static str{match self.fill{Some(Material::Solid{..})=>"纯色填充",Some(Material::Pattern(_))=>"图案填充",None=>"渐变填充"}}
    pub fn validate(&mut self)->Result<()>{
        self.basis()?;
        self.ramp.validate()?;
        match &mut self.fill{
            Some(Material::Solid{color,rgb16})=>{let rgb=words(color,*rgb16)?;*rgb16=Some(rgb);}
            Some(Material::Pattern(p))=>{p.validate()?;}
            None=>{}
        }
        Ok(())
    }
    pub fn from_value(mut v:Value)->Result<Self>{
        if v["axis"].is_null()&&v.is_object(){
            let a:Point=serde_json::from_value(v["start"].clone()).map_err(|_|"缺少渐变起点")?;
            let b:Point=serde_json::from_value(v["end"].clone()).map_err(|_|"缺少渐变终点")?;
            v["axis"]=serde_json::json!(a.translated(a.y-b.y,b.x-a.x));
        }
        let mut spec:Self=serde_json::from_value(v).map_err(|_|"填充图层参数无效")?;
        spec.validate()?;Ok(spec)
    }
    pub fn aspect(&self)->(f64,f64){
        let x=self.end.x-self.start.x;let y=self.end.y-self.start.y;
        let s=self.axis.x-self.start.x;let t=self.axis.y-self.start.y;
        let d=x*x+y*y;
        if d<1e-14{return(1.,0.)}
        ((x*t-y*s)/d,(x*s+y*t)/d)
    }
    pub fn set_line(&mut self,a:Point,b:Point,aspect:Option<f64>){
        let (ratio,shear)=self.aspect();
        let r=aspect.unwrap_or(ratio);
        let (x,y)=(b.x-a.x,b.y-a.y);
        self.start=a;self.end=b;self.axis=a.translated(x*shear-y*r,y*shear+x*r);
    }
    pub fn translate(&mut self,x:f64,y:f64){
        for p in [&mut self.start,&mut self.end,&mut self.axis]{*p=p.translated(x,y);}
    }
    pub fn angle(&self)->f64{(self.start.y-self.end.y).atan2(self.end.x-self.start.x).to_degrees()}
    pub fn scale_angle(&mut self,length:f64,degrees:f64){
        let (sin,cos)=degrees.to_radians().sin_cos();
        self.set_line(self.start,self.start.translated(length*cos,-length*sin),None)
    }
    /// Compose the two projective edge weights with a homogeneous map.
    /// A third anchor preserves shear, reflection and nonuniform scale.
    pub fn project(&mut self,m:[f64;9])->Result<()>{
        let [a,b,c,d,e,f,g,h,i]=m;
        let project=|p:Point|->Result<(Point,f64)>{
            let z=g*p.x+h*p.y+i;
            if z.abs()<1e-10{return Err("变换使填充控制点落在无穷远处".into());}
            Ok((Point{x:(a*p.x+b*p.y+c)/z,y:(d*p.x+e*p.y+f)/z},z))
        };
        let (start,z)=project(self.start)?;
        let (end,x)=project(self.end)?;
        let (axis,y)=project(self.axis)?;
        let [u,v]=self.perspective.unwrap_or([1.;2]);
        let weights=[u*x/z,v*y/z];
        let mut next=self.clone();
        next.perspective=(weights!=[1.;2]).then_some(weights);
        next.start=start;next.end=end;next.axis=axis;
        next.basis()?;
        *self=next;Ok(())
    }
    pub fn uv(&self,point:Point)->Result<[f64;2]>{Ok(self.basis()?.uv(point))}
    pub fn location(&self,u:f64,v:f64)->Point{
        let [a,b]=self.perspective.unwrap_or([1.;2]);
        let z=1.+u*(a-1.)+v*(b-1.);
        let k=if z.abs()<1e-10{0.}else{1./z};
        self.start.translated((self.end.x-self.start.x)*a*u*k+(self.axis.x-self.start.x)*b*v*k,
            (self.end.y-self.start.y)*a*u*k+(self.axis.y-self.start.y)*b*v*k)
    }
    fn basis(&self)->Result<Basis>{
        let a=self.start;let b=self.end;let c=self.axis;
        let (x,y)=(b.x-a.x,b.y-a.y);let (s,t)=(c.x-a.x,c.y-a.y);
        let det=x*t-y*s;
        if !a.check()||!b.check()||!c.check()||det.abs()<1e-12||a.distance(b)<1e-7||self.aspect().0.abs()<1e-12{
            return Err("填充范围太小或两个方向重合".into())
        }
        let weights=self.perspective.unwrap_or([1.;2]);
        if weights.iter().any(|v|!v.is_finite()||v.abs()<1e-10||v.abs()>1e10){return Err("填充透视轴已退化".into());}
        Ok(Basis{start:a,du:[t/det,-s/det],dv:[-y/det,x/det],weights})
    }
}
#[derive(Clone,Copy)]
struct Basis{start:Point,du:[f64;2],dv:[f64;2],weights:[f64;2]}
impl Basis{
    #[inline]
    fn local(self,p:Point)->([f64;2],Self){
        let (x,y)=(p.x-self.start.x,p.y-self.start.y);
        let u=x*self.du[0]+y*self.du[1];let v=x*self.dv[0]+y*self.dv[1];
        if self.weights==[1.;2]{return ([u,v],self);}
        let [a,b]=self.weights.map(f64::recip);
        let z=1.+(a-1.)*u+(b-1.)*v;
        let iz=if z.abs()<1e-10{1e10f64.copysign(z)}else{z.recip()};
        let (u,v)=(u*a*iz,v*b*iz);
        let grad=|i:usize|self.du[i]*(a-1.)+self.dv[i]*(b-1.);
        let du=std::array::from_fn(|i|(a*self.du[i]-u*grad(i))*iz);
        let dv=std::array::from_fn(|i|(b*self.dv[i]-v*grad(i))*iz);
        ([u,v],Self{du,dv,..self})
    }
    fn uv(self,p:Point)->[f64;2]{self.local(p).0}
}
