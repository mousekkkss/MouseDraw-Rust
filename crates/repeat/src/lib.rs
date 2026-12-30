//! Repetition of an existing raster layer. No command reads back its own
//! output: every instance samples the original immutable tile set.
#![forbid(unsafe_code)]
use mousedraw_canvas::{
    Blend,Depth,Document,Color,Coord,Tile,Tiles,Selection,EDGE,SIDE,PIXELS,CLEAR,
    blend,rgba8,rgba16,tiles,
};
use mousedraw_workset::Context;
use serde::{Serialize,Deserialize};
use std::sync::Arc;

mod place;
mod draw;
mod grid;
#[cfg(test)]mod tests;
pub use place::{Stamp,placements,paths};
pub use grid::{Patch,period,unit};
pub use draw::{apply,preview};
pub type Result<T>=std::result::Result<T,String>;
pub type Point=[f64;2];
/// Exclusive right and bottom edges, measured in document pixels.
pub type Rect=[i32;4];
const INVALID:&str="重复参数超出范围，请检查数量、取样范围或间距";
const MEMORY:&str="重复图案超出本次内存预算，请缩小范围或减少副本数";
const COMPLEX:&str="副本重叠过多，请增大间距、缩小范围或减少数量";
const EMPTY:&str="当前图层没有可重复的可见像素";
const FULL:u16=65535;
const MAX_WORK:u64=512_000_000;

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize)]
pub enum Kind{Symmetry,Path,Stitch,Tile}
impl Kind{
    pub fn label(self)->&'static str{
        match self{
            Self::Symmetry=>"对称",Self::Path=>"沿路径重复",
            Self::Stitch=>"缝制",Self::Tile=>"拼贴",
        }
    }
}
#[derive(Clone,Debug,PartialEq,Serialize,Deserialize)]
pub struct Spec{
    pub kind:Kind,
    pub center:Point,
    pub direction:f64,
    pub planes:u16,
    pub sector:u16,
    pub reflect:bool,
    pub path:Vec<Point>,
    pub copies:u16,
    pub size:i16,
    pub angle:i16,
    pub rectangle:Option<Rect>,
    pub spacing:Coord,
    pub mirror:[bool;2],
    pub skew:[bool;2],
}
impl Spec{
    pub fn new(kind:Kind,source:&Source)->Self{
        let [w,h]=source.size;
        let [x,y,r,b]=source.bounds;
        let dx=(r-x)as u32;
        let dy=(b-y)as u32;
        Self{
            kind,center:[w as f64*0.5,h as f64*0.5],direction:0.,
            planes:5,sector:100,reflect:false,
            copies:10,size:0,angle:0,path:vec![],
            rectangle:(kind==Kind::Tile).then_some(source.bounds),
            spacing:[dx,dy],mirror:[false;2],skew:[false;2],
        }
    }
    pub fn ready(&self)->bool{
        match self.kind{
            Kind::Path=>self.path.windows(2).any(|v|v[0]!=v[1]),
            Kind::Stitch|Kind::Tile=>self.rectangle.is_some(),
            Kind::Symmetry=>self.planes>1||self.reflect,
        }
    }
    pub fn check(&self)->Result<()>{
        let good=|p:&Point|p.iter().all(|x|x.is_finite()&&x.abs()<=262144.);
        if !good(&self.center)||!self.direction.is_finite()||self.direction.abs()>1e4
            ||!(1..=128).contains(&self.planes)||!(1..=100).contains(&self.sector)
            ||!(1..=256).contains(&self.copies)||!(-100..=300).contains(&self.size)
            ||!(-360..=360).contains(&self.angle)||self.path.len()>8192||!self.path.iter().all(good)
            ||self.spacing.iter().any(|s|!(1..=131072).contains(s))
            ||self.rectangle.is_some_and(|r|r[0]>=r[2]||r[1]>=r[3]||r.iter().any(|x|x.unsigned_abs()>262144)){
            return Err(INVALID.into());
        }
        if !self.ready(){
            return Err(match self.kind{Kind::Path=>"请先在画布上绘制路径",
                Kind::Stitch|Kind::Tile=>"请先在画布上拖出矩形",_=>"请增加平面数量或开启反映"}.into());
        }
        Ok(())
    }
}
#[derive(Clone,Debug)]
pub struct Source{
    pub bounds:Rect,
    pub size:Coord,
    layer:u64,pixels:tiles::TilesToken,
}

pub fn editable(doc:&Document)->Result<()>{
    let layer=doc.active_layer();
    if doc.edit_mask||layer.group||layer.lock_pixels||mousedraw_canvas::effect::protected(layer){
        return Err("重复图案需要可编辑的栅格图层，请先切换图层或栅格化副本".into());
    }
    if !doc.editable(layer.id){return Err("当前图层或所在图层组已锁定或隐藏".into());}
    Ok(())
}
impl Source{
    pub fn read(doc:&Document,ctx:&Context)->Result<Self>{
        ctx.checkpoint()?;
        editable(doc)?;
        let layer=doc.active_layer();
        let mut x0=doc.width;let mut y0=doc.height;let mut x1=0;let mut y1=0;
        for (key,tile) in layer.pixels.iter(){
            ctx.checkpoint()?;
            if key[0]>=doc.width.div_ceil(EDGE)||key[1]>=doc.height.div_ceil(EDGE){return Err(INVALID.into());}
            let [w,h]=doc.tile_size(key);
            let [x,y]=key.map(|a|a*EDGE);
            if x>=x0&&x+w<=x1&&y>=y0&&y+h<=y1{continue;}
            for j in 0..h{
                let offset=j as usize*SIDE;
                let row=&tile.pixels()[offset..offset+w as usize];
                let Some(first)=row.iter().position(|v|v[3]!=0)else{continue;};
                let last=row.iter().rposition(|v|v[3]!=0).unwrap_or(first);
                x0=x0.min(x+first as u32);x1=x1.max(x+last as u32+1);
                y0=y0.min(y+j);y1=y1.max(y+j+1);
            }
        }
        if x0>=x1||y0>=y1{return Err(EMPTY.into());}
        let bounds=[x0,y0,x1,y1].map(|n|n as i32);
        Ok(Self{bounds,size:doc.dimensions(),layer:layer.id,pixels:layer.pixels.token()})
    }
    pub fn matches(&self,doc:&Document)->bool{
        doc.active==self.layer&&doc.dimensions()==self.size&&self.pixels.matches(&doc.active_layer().pixels)
    }
    fn validate(&self,doc:&Document,s:&Spec)->Result<()>{
        editable(doc)?;
        if !self.matches(doc){return Err("原始图层已更新，请重新打开重复图案".into());}
        let [x,y,r,b]=self.bounds;
        if x<0||y<0||r<=x||b<=y||r>doc.width as i32||b>doc.height as i32{return Err(INVALID.into());}
        s.check()
    }
    pub fn midpoint(&self)->Point{
        let [x,y,r,b]=self.bounds;
        [(x+r)as f64*0.5,(y+b)as f64*0.5]
    }
    fn page(&self)->Rect{[0,0,self.size[0]as i32,self.size[1]as i32]}
}
fn intersect(a:Rect,b:Rect)->Option<Rect>{
    let c=[a[0].max(b[0]),a[1].max(b[1]),a[2].min(b[2]),a[3].min(b[3])];
    (c[0]<c[2]&&c[1]<c[3]).then_some(c)
}
fn area([l,t,r,b]:Rect)->u64{(r-l)as u64*(b-t)as u64}
fn page([x,y]:Coord)->Rect{[x*EDGE,y*EDGE,(x+1)*EDGE,(y+1)*EDGE].map(|i|i as i32)}
fn keys([l,t,r,b]:Rect)->impl Iterator<Item=Coord>{
    let x0=l as u32/EDGE;let x1=(r as u32).div_ceil(EDGE);
    (t as u32/EDGE..(b as u32).div_ceil(EDGE)).flat_map(move|y|(x0..x1).map(move|x|[x,y]))
}
struct Budget{remaining:usize,work:u64}
impl Budget{
    fn take(&mut self,n:usize)->Result<()>{
        self.remaining=self.remaining.checked_sub(n).ok_or(MEMORY)?;Ok(())
    }
    fn spend(&mut self,n:u64)->Result<()>{
        self.work=self.work.checked_sub(n).ok_or(COMPLEX)?;Ok(())
    }
}
fn quantize(p:Color,depth:Depth)->Color{if depth==Depth::Eight{rgba16(rgba8(p))}else{p}}
