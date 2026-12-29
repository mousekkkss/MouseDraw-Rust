//! Editable text and local typefaces. A document stores a layout and its
//! rendered pixels. It cannot name a file to load, or request a network font.
#![forbid(unsafe_code)]
mod style;
mod fonts;
mod geometry;
mod layout;
mod raster;
mod layer;
#[cfg(test)]
mod tests;

pub use style::*;
pub use fonts::{Face,Family,LocalFont,inspect,decode_font,MAX_FONT};
pub use geometry::{Point,PathMode,TextPath,Node,Pose,Warp,Envelope,Axis,Route};
pub use layer::{TEXT,METRICS,is_text,read,rasterize,apply,transform};
pub use raster::{render,Metrics,Viewport,Rendering};
use mousedraw_canvas::{Document,Layer,LayerId,Coord,Depth,Tiles};
use mousedraw_workset::Context;
use serde::{Serialize,Deserialize};

pub type Result<T>=std::result::Result<T,String>;
const LIMIT:&str="文字排版超出当前工作内存或复杂度限制，请缩小字号或拆分为多个图层";
const INVALID:&str="文字格式无效，请保留原图层或先制作副本";
const MAX_DATA:usize=4<<20;
const MAX_GLYPHS:usize=65536;
fn error(e:impl std::fmt::Display)->String{format!("无法读取文字参数，{e}")}
struct Budget<'a>{
    free:usize,
    cost:u64,
    ctx:&'a Context,
}
impl<'a> Budget<'a>{
    fn new(bytes:usize,ctx:&'a Context)->Result<Self>{
        ctx.checkpoint()?;
        Ok(Self{ctx,free:bytes.checked_sub(2<<20).ok_or(LIMIT)?,cost:(bytes as u64).saturating_mul(24).min(6_000_000_000)})
    }
    fn allocate(&mut self,n:usize)->Result<()>{
        self.free=self.free.checked_sub(n).ok_or(LIMIT)?;
        Ok(())
    }
    fn checkpoint(&mut self,n:u64)->Result<()>{
        self.cost=self.cost.checked_sub(n).ok_or(LIMIT)?;
        self.ctx.checkpoint()
    }
}
