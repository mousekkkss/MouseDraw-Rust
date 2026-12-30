//! Local image enlargement and foreground extraction. All pixel planes
//! use straight RGBA. Inputs are immutable and cancellation discards the
//! private result. Schedule these functions on a background worker.
#![forbid(unsafe_code)]

pub mod hd;
pub mod matte;

use mousedraw_canvas::{Color,Depth,Tiles,EDGE,tiles};
pub use mousedraw_fusion::Plane;
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};

pub type Result<T>=std::result::Result<T,String>;
const BAD:&str="图像尺寸或图块范围无效，单边上限 16384 像素";
const MEMORY:&str="图像处理超出本次内存额度，请降低目标尺寸或分区处理";
const PAGE:usize=tiles::BYTES+512;
type Rgba=[f32;4];

fn check([w,h]:[u32;2])->Result<[u32;2]>{
    if w==0||h==0||w>16384||h>16384||u64::from(w)*u64::from(h)>67_108_864{return Err(BAD.into());}
    Ok([w,h])
}
fn input(p:&Plane)->Result<[u32;2]>{
    let [w,h]=check(p.size())?;
    if !p.pixels.within(w.div_ceil(EDGE),h.div_ceil(EDGE))||p.area[0]<0||p.area[1]<0||
        p.area[0]>65536-w as i32||p.area[1]>65536-h as i32{return Err(BAD.into());}
    Ok([w,h])
}
fn plane_bytes([w,h]:[u32;2])->usize{
    (w.div_ceil(EDGE)as usize).saturating_mul(h.div_ceil(EDGE)as usize).saturating_mul(PAGE)
}
fn left(budget:usize,n:usize)->Result<usize>{budget.checked_sub(n).ok_or_else(||MEMORY.to_string())}
fn buffer<T:Clone>(length:usize,value:T)->Result<Vec<T>>{
    let mut data=Vec::new();
    data.try_reserve_exact(length).map_err(|_|MEMORY)?;
    data.resize(length,value);
    Ok(data)
}
#[inline]
fn unit(v:f32)->f32{v.clamp(0.,1.)}
#[inline]
fn linear(p:Color)->Rgba{p.map(|v|v as f32*(1./65535.))}
#[inline]
fn encode(p:Rgba,depth:Depth)->Color{
    match depth{
        Depth::Sixteen=>p.map(|v|(unit(v)*65535.).round()as u16),
        Depth::Eight=>p.map(|v|(unit(v)*255.).round()as u16*257),
    }
}
#[inline]
fn luma([r,g,b,_]:Rgba)->f32{r*0.2126+g*0.7152+b*0.0722}
#[inline]
fn ease(low:f32,high:f32,v:f32)->f32{
    let t=unit((v-low)/(high-low));
    t*t*(3.-2.*t)
}

#[derive(Clone,Copy)]
struct Rect{x:u32,y:u32,w:u32,h:u32}
impl Rect{
    fn count(self)->usize{self.w as usize*self.h as usize}
    fn extend(self,r:u32,[w,h]:[u32;2])->Self{
        let x=self.x.saturating_sub(r);
        let y=self.y.saturating_sub(r);
        Self{x,y,w:(self.x+self.w+r).min(w)-x,h:(self.y+self.h+r).min(h)-y}
    }
    fn each([w,h]:[u32;2],tile:[u32;2])->impl Iterator<Item=Self>{
        (0..h).step_by(tile[1]as usize).flat_map(move|y|{
            (0..w).step_by(tile[0]as usize).map(move|x|{
                Rect{x,y,w:tile[0].min(w-x),h:tile[1].min(h-y)}
            })
        })
    }
}
fn pulse(ctx:&Context,step:usize)->Result<()>{if step%16==0{ctx.checkpoint()?;}Ok(())}
