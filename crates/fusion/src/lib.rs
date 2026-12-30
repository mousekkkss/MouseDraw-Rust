//! Candidate compositing works on immutable local images, without a UI or a
//! network client. Decode, prepare, stage and export on the work pool. Frame
//! parameters can be changed between draws without decoding any pixels.
//! Straight RGBA16 is authoritative. Only the final egui surface is premultiplied.
#![forbid(unsafe_code)]

use mousedraw_canvas::{Color,Depth,Tiles,EDGE,CLEAR,rgba8,rgba16};
use mousedraw_refine::{Area,Board,Bytes,Candidate,Frame,Link,Mask};
use mousedraw_workset::Context;
use std::sync::Arc;

mod blend;
mod edits;
mod gpu;
mod mixer;
mod plane;
mod scene;
mod stage;
mod tone;
#[cfg(test)]
mod tests;

pub use blend::Blend;
pub use edits::Edits;
pub use gpu::Gpu;
pub use mixer::{Mixer,Pen};
pub use plane::Plane;
pub use scene::{Scene,base_plane,candidate_planes};
pub use stage::Stage;

pub type Result<T>=std::result::Result<T,String>;
const BUDGET:&str="候选合成内存额度不足，请缩小预览或裁片范围";
const BOUNDS:&str="候选区域或裁片尺寸无效";
const MISSING:&str="找不到选中的精修区域或候选";
const STALE:&str="候选、蒙版或位置已经变化，需重新准备预览";
const IMAGE:&str="无法读取候选图像，请检查格式、尺寸和内容";
const MAX:u32=65535;
const PAGE:usize=mousedraw_canvas::tiles::BYTES+512;

fn checked_size([w,h]:[u32;2])->Result<usize>{
    let count=u64::from(w)*u64::from(h);
    if w==0 || h==0 || w>16384 || h>16384 || count>67_108_864 {return Err(BOUNDS.into());}
    Ok(count as usize)
}

fn size_of_area([x,y,w,h]:Area)->Result<[u32;2]>{
    let size=[w as u32,h as u32];
    checked_size(size)?;
    if x<0 || y<0 || x>65536-w || y>65536-h {return Err(BOUNDS.into());}
    Ok(size)
}
fn inside(r:Area,size:[u32;2])->Result<[u32;2]>{
    let s=size_of_area(r)?;
    if r[0] as u32+s[0]>size[0] || r[1] as u32+s[1]>size[1] {return Err(BOUNDS.into());}
    Ok(s)
}
fn full([w,h]:[u32;2])->Area {[0,0,w as i32,h as i32]}
fn cross(a:Area,b:Area)->Option<Area>{
    let x=a[0].max(b[0]);
    let y=a[1].max(b[1]);
    let w=(a[0]+a[2]).min(b[0]+b[2])-x;
    let h=(a[1]+a[3]).min(b[1]+b[3])-y;
    (w>0 && h>0).then_some([x,y,w,h])
}
fn cap([w,h]:[u32;2])->usize {
    (w.div_ceil(EDGE) as usize).saturating_mul(h.div_ceil(EDGE) as usize).saturating_mul(PAGE)
}
fn left(budget:usize,bytes:usize)->Result<usize>{
    budget.checked_sub(bytes).ok_or_else(||BUDGET.to_string())
}
fn buffer<T:Copy>(n:usize,init:T)->Result<Vec<T>>{
    let mut v=Vec::new();
    v.try_reserve_exact(n).map_err(|_|BUDGET)?;
    v.resize(n,init);
    Ok(v)
}
fn tick(ctx:&Context,row:u32)->Result<()>{
    if row%8==0 {ctx.checkpoint()?;}
    Ok(())
}

#[inline]
fn unit(t:f32)->u16 {(t.clamp(0.,1.)*65535.).round() as u16}
#[inline]
fn mul(a:u16,b:u16)->u16 {((a as u32*b as u32+32767)/MAX) as u16}
#[inline]
fn quantize(c:Color,depth:Depth)->Color {if depth==Depth::Eight{rgba16(rgba8(c))}else{c}}

/// A straight-colour interpolation, with alpha-weighted RGB. Both the
/// numerator and denominator fit u32 even for two white opaque pixels.
#[inline]
fn combine(a:Color,b:Color,keep:u16,add:u16)->Color {
    let total=keep as u32+add as u32;
    if total==0{return CLEAR;}
    let channel=|i:usize| ((a[i] as u32*keep as u32+b[i] as u32*add as u32+total/2)/total) as u16;
    [channel(0),channel(1),channel(2),total as u16]
}
#[inline]
fn mix(a:Color,b:Color,t:u16)->Color {
    if t==0 || a==b{return a;}
    if t==65535{return b;}
    combine(a,b,mul(a[3],65535-t),mul(b[3],t))
}
#[inline]
fn over(a:Color,b:Color,t:u16,replace:bool)->Color {
    if t==0{return a;}
    if replace{return mix(a,b,t);}
    let add=mul(b[3],t);
    if add==0{return a;}
    if add==65535{return b;}
    combine(a,b,mul(a[3],65535-add),add)
}
#[inline]
fn premul(c:Color)->[u8;4]{
    let [r,g,b,a]=rgba8(c);
    let f=|x:u8| ((x as u16*a as u16+127)/255) as u8;
    [f(r),f(g),f(b),a]
}

/// The source rectangle is in document pixels. Output samples are taken
/// at the centres of the requested grid. compare=Some(t) shows the base
/// alone to the left of the split, never a baked-in divider.
#[derive(Clone,Copy,Debug,PartialEq)]
pub struct View {
    pub area:Area,
    pub size:[u32;2],
    pub compare:Option<f32>,
}
impl View {
    pub fn full(size:[u32;2])->Self{Self{area:full(size),size,compare:None}}
    pub fn fit(size:[u32;2],max_side:u32)->Self{
        let span=size[0].max(size[1]).max(1);
        let edge=max_side.clamp(1,span) as u64;
        Self{area:full(size),size:size.map(|n|((n as u64*edge+span as u64/2)/span as u64).max(1)as u32),compare:None}
    }
    fn validate(self)->Result<usize>{
        size_of_area(self.area)?;
        if self.compare.is_some_and(|v|!v.is_finite()){return Err(BOUNDS.into());}
        checked_size(self.size)
    }
    fn split(self)->u32{
        (self.compare.unwrap_or(0.).clamp(0.,1.)*self.size[0]as f32).round() as u32
    }
    #[inline]
    fn coord(self,axis:usize,index:u32)->i32{
        self.area[axis]+(((index*2+1)*self.area[axis+2] as u32)/(2*self.size[axis])) as i32
    }
    fn projected(self,area:Area)->Option<[u32;4]>{
        let find=|axis:usize,n:i32|{
            let mut a=0;
            let mut b=self.size[axis];
            while a<b{
                let mid=(a+b)/2;
                if self.coord(axis,mid)<n{a=mid+1;}else{b=mid;}
            }
            a
        };
        let x=find(0,area[0]);
        let y=find(1,area[1]);
        let w=find(0,area[0]+area[2])-x;
        let h=find(1,area[1]+area[3])-y;
        (w!=0 && h!=0).then_some([x,y,w,h])
    }
}
