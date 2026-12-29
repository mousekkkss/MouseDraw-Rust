//! A16 selection geometry, mask processing and auxiliary channels.
//! Every materialized mask uses the same sparse grid as the painting engine.
use mousedraw_canvas::{Coord, EDGE, PIXELS, SIDE, Selection, mul, tiles};
use mousedraw_workset::Context;
mod shape;
pub use shape::{Shape, Transform, rasterize, transform};
mod morph;
pub use morph::{Corner, Modify, modify};
mod channel;
mod source;
mod math;
pub use channel::{Channel,Display,channels,channel_tiles,add_channel,patch_channel,set_pixels,move_channel,remove_channel,restrict,paint_value};
pub use source::{Source,Component,Input,Reader,luma,extract,Histogram,Statistics,histogram};
pub use math::{Arithmetic,Calculation,calculate,merge,split};
mod regions;
mod color;
pub use regions::{connected,Object,objects};
pub use color::{Match,wand,similar,color_range};
pub mod lab;
#[cfg(test)]
mod tests;

pub const PAGE_BYTES: usize = 2 * PIXELS;
const FULL: u16 = u16::MAX;
const LIMITED: &str = "选区超出本次内存预算，请缩小处理范围或降低半径";
const INVALID: &str = "选区参数无效";
pub type Result<T> = std::result::Result<T, String>;
pub type Point = [f32; 2];

#[derive(Clone, Copy)]
pub struct Work<'a> {
    pub ctx: &'a Context,
    pub budget: usize,
}
impl<'a> Work<'a> {
    pub fn new(ctx: &'a Context, budget: usize) -> Self { Self { ctx, budget } }
    pub fn reserve(self, bytes: usize) -> Result<Self> {
        Ok(Self { ctx: self.ctx, budget: self.budget.checked_sub(bytes).ok_or(LIMITED)? })
    }
    pub fn check(self) -> Result<()> { self.ctx.checkpoint() }
    fn write(self, mask: &mut Selection, key: Coord, page: Vec<u16>) -> Result<()> {
        if mask.page(key).is_none() && page.iter().any(|v|*v!=mask.base()){
            self.reserve(mask.bytes()+PAGE_BYTES)?;
        }
        mask.set_page(key,page)
    }
}

fn valid_size(size: Coord) -> Result<()> {
    if size.iter().any(|v| !(1..=mousedraw_canvas::MAX_SIDE).contains(v)) {
        Err(INVALID.into())
    } else { Ok(()) }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode { #[default] Replace, Add, Subtract, Intersect }
impl Mode {
    #[inline]
    pub fn apply(self, a:u16,b:u16)->u16 {
        match self {
            Self::Replace=>b,
            Self::Add=>a + mul(!a,b),
            Self::Subtract=>mul(a,!b),
            Self::Intersect=>mul(a,b),
        }
    }
}

pub fn combine(before: Option<&Selection>, next: &Selection, mode: Mode, work: Work<'_>) -> Result<Selection> {
    work.check()?;
    let Some(a) = before else {
        if matches!(mode,Mode::Subtract|Mode::Intersect) {return Err("请先建立选区".into());}
        return Ok(next.clone());
    };
    if a.size()!=next.size(){return Err("选区尺寸不匹配".into());}
    if mode==Mode::Replace{return Ok(next.clone());}
    use mousedraw_canvas::Coverage;
    let op=match mode{
        Mode::Add=>Coverage::Union,
        Mode::Subtract=>Coverage::Subtract,
        Mode::Intersect=>Coverage::Intersect,
        Mode::Replace=>unreachable!(),
    };
    let base=mode.apply(a.base(),next.base());
    let mut out=Selection::new(a.size(),base);
    for key in a.iter().map(|(k,_)|k).chain(next.iter().map(|(k,_)|k).filter(|k|a.page(*k).is_none())) {
        work.check()?;
        let (x,y)=(a.page(key),next.page(key));
        let page=match (x,y){
            (Some(x),Some(y))=>{
                let mut result=vec![0;PIXELS];
                mousedraw_canvas::combine_coverage(x,y,&mut result,op);
                result
            }
            (Some(x),None)=>{
                let fill=next.base();
                if matches!((mode,fill),(Mode::Add,FULL)|(Mode::Subtract,FULL)|(Mode::Intersect,0)){continue;}
                x.iter().map(|&p|mode.apply(p,fill)).collect()
            }
            (None,Some(y))=>{
                let fill=a.base();
                if matches!((mode,fill),(Mode::Add,FULL)|(Mode::Subtract|Mode::Intersect,0)){continue;}
                y.iter().map(|&p|mode.apply(fill,p)).collect()
            }
            (None,None)=>continue,
        };
        work.write(&mut out,key,page)?;
    }
    Ok(out)
}

pub fn remap(mask:&Selection, op:impl Fn(u16)->u16, work:Work<'_>)->Result<Selection>{
    let mut out=Selection::new(mask.size(),op(mask.base()));
    for (key,src) in mask.iter() {
        work.check()?;
        work.write(&mut out,key,src.iter().copied().map(&op).collect())?;
    }
    Ok(out)
}

// Writes horizontal runs without allocating uniform pages.
fn put(out:&mut Selection,mut x:u32,y:u32,x1:u32,value:u16,work:Work<'_>)->Result<()> {
    while x<x1 {
        let n=tiles::span(x,x1);
        let key=tiles::coord(x,y);
        if out.page(key).is_some() || value!=out.base() {
            if out.page(key).is_none(){work.reserve(out.bytes()+PAGE_BYTES)?;}
            out.row_mut(x,y)[..n].fill(value);
        }
        x+=n as u32;
    }
    Ok(())
}

fn put_row(out:&mut Selection,mut x:u32,y:u32,mut values:&[u16],work:Work<'_>)->Result<()> {
    while !values.is_empty() {
        let n=tiles::span(x,out.size()[0]).min(values.len());
        let key=tiles::coord(x,y);
        if out.page(key).is_some() || values[..n].iter().any(|&v|v!=out.base()) {
            if out.page(key).is_none(){work.reserve(out.bytes()+PAGE_BYTES)?;}
            out.row_mut(x,y)[..n].copy_from_slice(&values[..n]);
        }
        x+=n as u32;
        values=&values[n..];
    }
    Ok(())
}

fn word(value:f64)->u16 { value.round().clamp(0.,65535.) as u16 }
