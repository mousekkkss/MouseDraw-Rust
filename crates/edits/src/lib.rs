//! Transactional, bounded image operations on sparse 16-bit surfaces.
//! The owner supplies a snapshot and commits only if its source still matches.
#![forbid(unsafe_code)]
use mousedraw_canvas::{Color,Coord,Depth,Document,Layer,LayerId,Blend,Selection,Tile,Tiles,EDGE,PIXELS,SIDE,MAX_LAYERS,
    blend_at, flatten_tile, mul, rgba16, rgba8, tiles::{BYTES,CLEAR}};
use mousedraw_workset::Context;
use std::{collections::BTreeSet,sync::Arc};
mod pixels;
pub mod clear;
mod merge;
pub mod geometry;
pub mod transform;
pub mod crop;
pub mod regions;
pub mod paper;
pub mod seams;
pub mod gradient;
pub mod bucket;
pub use pixels::{Clipboard,Paint,Pass,Paste,copy,paste,fill,extract};
pub use merge::{Merge,combine};
#[cfg(test)]mod tests;

pub type Result<T>=std::result::Result<T,String>;
pub const FULL:u16=u16::MAX;
pub struct Work<'a>{
    ctx:&'a Context,
    remaining:usize,
}
impl<'a> Work<'a>{
    pub fn new(ctx:&'a Context,bytes:usize)->Self{Self{ctx,remaining:bytes}}
    pub fn reserve(&mut self,bytes:usize)->Result<()>{
        self.checkpoint()?;
        self.remaining=self.remaining.checked_sub(bytes).ok_or("操作超出本次内存预算，原工程保持不变")?;
        Ok(())
    }
    pub fn checkpoint(&self)->Result<()>{self.ctx.checkpoint()}
    pub fn remaining(&self)->usize{self.remaining}
    fn page(&mut self)->Result<()>{self.reserve(BYTES+96)}
}

fn quantize(pixel:Color,depth:Depth)->Color{
    if depth==Depth::Eight{rgba16(rgba8(pixel))}else{pixel}
}
fn alpha(a:u16)->Color{[0,0,0,a]}
fn keys(size:Coord)->impl Iterator<Item=Coord>{
    let [w,h]=size.map(|v|v.div_ceil(EDGE));
    (0..h).flat_map(move|y|(0..w).map(move|x|[x,y]))
}
fn pages(doc:&Document,part:Option<&Selection>,invert:bool)->Box<dyn Iterator<Item=Coord>>{
    if let Some(s)=part && if invert{s.base()==FULL}else{s.base()==0}{
        Box::new(s.iter().map(|(key,_)|key).collect::<Vec<_>>().into_iter())
    }else{
        Box::new(keys(doc.dimensions()))
    }
}
fn store(tiles:&mut Tiles,key:Coord,page:Vec<Color>,base:Color){
    if page.iter().all(|&v|v==base){tiles.set(key,None);}
    else{tiles.set(key,Tile::from_pixels(page).map(Arc::new));}
}
pub fn insert_layer(doc:&mut Document,mut layer:Layer)->Result<LayerId>{
    if doc.layers.len()>=MAX_LAYERS{return Err("图层数量已达上限".into());}
    let i=doc.active_index().ok_or("活动图层已不存在")?;
    let id=doc.next_id();
    layer.parent=doc.layers[i].parent;
    layer.id=id;
    doc.layers.insert(i+1,layer);
    doc.active=id;doc.edit_mask=false;
    doc.canonicalize()?;
    Ok(id)
}
pub fn writeable(doc:&Document)->Result<()>{
    let l=doc.active_layer();
    if !doc.editable(l.id){return Err("图层被锁定、不可见或完全透明".into());}
    if doc.edit_mask{
        if l.mask.is_none(){return Err("图层没有蒙版".into())}
    }else if l.lock_pixels||l.group||mousedraw_canvas::effect::protected(l){
        return Err("请选择可编辑的像素层或蒙版".into());
    }
    Ok(())
}
