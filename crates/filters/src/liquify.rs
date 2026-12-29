//! A backward deformation field in normalized document coordinates. COW
//! blocks are shared by worker snapshots and dialog undo entries. A filter
//! stores only its compressed map, never the temporary image or undo log.
use crate::{Step,Mask};
use mousedraw_canvas::{Coord,Color,Depth,Tiles,Tile,CLEAR,EDGE,SIDE,PIXELS,rgba8,rgba16,mul,tiles};
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};
use std::sync::Arc;
mod codec;
mod stroke;
mod raster;
pub use stroke::{Brush,Tool,Point,Motion,MaskOp,Operation};
pub(crate) use raster::{SourcePixels,render};
#[cfg(test)] mod tests;

pub const FILE_LIMIT:usize=16<<20;
const MAX_NODES:usize=1_150_000;
const BLOCK:usize=32;
const INVALID:&str="液化网格损坏或超出可用精度";

#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize,Default)]
#[serde(rename_all="lowercase")]
pub enum Quality{Linear,#[default] Cubic}
#[derive(Clone,Copy,Debug,PartialEq,Eq,Serialize,Deserialize,Default)]
#[serde(rename_all="lowercase")]
pub enum Edge{#[default] Transparent,Clamp}

#[derive(Clone,Copy,PartialEq,Default,Debug)]
struct Node{uv:[f32;2],frozen:u8}
#[derive(Clone,Debug,PartialEq)]
struct Block{nodes:Vec<Node>,active:u16,frozen:u16}
#[derive(Clone,Debug,PartialEq)]
pub struct Grid{
    cols:usize,rows:usize,stride:usize,blocks:Arc<Vec<Arc<Block>>>,
}
impl Grid{
    fn new(cols:usize,rows:usize)->Result<Self,String>{
        if !(2..=1537).contains(&cols)||!(2..=1537).contains(&rows)||cols*rows>MAX_NODES{return Err(INVALID.into())}
        let stride=cols.div_ceil(BLOCK);
        let block=Arc::new(Block{nodes:vec![Node::default();BLOCK*BLOCK],active:0,frozen:0});
        Ok(Self{cols,rows,stride,blocks:Arc::new(vec![block;stride*rows.div_ceil(BLOCK)])})
    }
    pub fn blank([w,h]:Coord,mobile:bool)->Result<Self,String>{
        if w==0||h==0{return Err(INVALID.into())}
        let side=if mobile{768.}else{1088.};
        let count=if mobile{475000.}else{1040000.};
        let scale=(side/w.max(h)as f64).min((count/(w as f64*h as f64)).sqrt()).min(1.);
        let dim=|n:u32|((n as f64*scale).round()as usize+1).max(2);
        Self::new(dim(w),dim(h))
    }
    pub fn shape(&self)->[usize;2]{[self.cols,self.rows]}
    pub fn bytes(&self)->usize{self.blocks.len()*(BLOCK*BLOCK*size_of::<Node>()+48)}
    pub fn changed_bytes(&self,other:&Self)->usize{
        if self.shape()!=other.shape(){return self.bytes()}
        if Arc::ptr_eq(&self.blocks,&other.blocks){return 0}
        let count=self.blocks.iter().zip(other.blocks.iter()).filter(|(a,b)|!Arc::ptr_eq(a,b)).count();
        count*(BLOCK*BLOCK*size_of::<Node>()+48)+self.blocks.len()*size_of::<Arc<Block>>()
    }
    pub fn same(&self,other:&Self)->bool{Arc::ptr_eq(&self.blocks,&other.blocks)}
    pub fn protected(&self)->bool{self.blocks.iter().any(|p|p.frozen>0)}
    pub fn active(&self)->bool{self.blocks.iter().any(|p|p.active>0)}
    #[inline]
    fn node(&self,x:usize,y:usize)->Node{
        self.blocks[(y/BLOCK)*self.stride+x/BLOCK].nodes[(y%BLOCK)*BLOCK+x%BLOCK]
    }
    fn set(&mut self,x:usize,y:usize,p:Node){
        let address=(y/BLOCK)*self.stride+x/BLOCK;
        let index=(y%BLOCK)*BLOCK+x%BLOCK;
        let old=self.blocks[address].nodes[index];
        if old==p{return}
        let block=Arc::make_mut(&mut Arc::make_mut(&mut self.blocks)[address]);
        if old.uv!=[0.;2]{block.active-=1;}
        if p.uv!=[0.;2]{block.active+=1;}
        if old.frozen!=0{block.frozen-=1;}
        if p.frozen!=0{block.frozen+=1;}
        block.nodes[index]=p;
    }
    /// Bilinear interpolation of inverse displacement and freeze strength.
    pub fn sample(&self,at:[f64;2])->[f64;3]{
        let [u,v]=[at[0].clamp(0.,1.)*(self.cols-1)as f64,at[1].clamp(0.,1.)*(self.rows-1)as f64];
        let x=(u as usize).min(self.cols-2);let y=(v as usize).min(self.rows-2);
        let (tx,ty)=(u-x as f64,v-y as f64);
        let mut out=[0.;3];
        for (i,j,a)in [(x,y,(1.-tx)*(1.-ty)),(x+1,y,tx*(1.-ty)),(x,y+1,(1.-tx)*ty),(x+1,y+1,tx*ty)]{
            let p=self.node(i,j);
            out[0]+=a*p.uv[0]as f64;out[1]+=a*p.uv[1]as f64;out[2]+=a*p.frozen as f64/255.;
        }
        out
    }
    fn normalized(&self,col:usize,row:usize)->[f64;2]{[col as f64/(self.cols-1)as f64,row as f64/(self.rows-1)as f64]}
    pub fn fit(&self,other:&Grid,ctx:&Context)->Result<Self,String>{
        if self.shape()==other.shape(){return Ok(other.clone())}
        let mut next=Self::new(self.cols,self.rows)?;
        for y in 0..self.rows{
            ctx.checkpoint()?;
            for x in 0..self.cols{
                let [dx,dy,t]=other.sample(self.normalized(x,y));
                next.set(x,y,Node{uv:[dx as f32,dy as f32],frozen:(t*255.).round()as u8});
            }
        }
        Ok(next)
    }
}

#[derive(Serialize,Deserialize,Clone,Debug,PartialEq)]
struct Packed{
    v:u8,cols:usize,rows:usize,
    #[serde(default)]quality:Quality,
    #[serde(default)]edge:Edge,
    packed:Arc<str>,
}
#[derive(Clone,Debug,PartialEq)]
enum Source{Encoded(Packed),Live(Grid)}
#[derive(Clone,Debug,PartialEq)]
pub struct Liquify{source:Source,pub quality:Quality,pub edge:Edge}
impl Liquify{
    pub fn new(grid:Grid)->Self{Self{source:Source::Live(grid),quality:Quality::Cubic,edge:Edge::Transparent}}
    pub fn grid(&self)->Option<&Grid>{if let Source::Live(v)=&self.source{Some(v)}else{None}}
    pub fn set_grid(&mut self,grid:Grid){self.source=Source::Live(grid);}
    pub fn resolve(&self)->Result<Grid,String>{
        match &self.source{Source::Encoded(refs)=>refs.decode(),Source::Live(grid)=>Ok(grid.clone())}
    }
    pub fn validate(&self)->Result<(),String>{
        match &self.source{Source::Encoded(p)=>p.validate(),Source::Live(_)=>Ok(())}
    }
    pub fn import(bytes:&[u8])->Result<Self,String>{
        if bytes.len()>FILE_LIMIT{return Err("液化网格文件超过 16 MiB".into())}
        let mut parsed:Self=serde_json::from_slice(bytes).map_err(|_|INVALID)?;
        let grid=parsed.resolve()?;parsed.set_grid(grid);Ok(parsed)
    }
    pub fn export(&self)->Result<Vec<u8>,String>{
        let encoded=serde_json::to_vec(self).map_err(|_|INVALID)?;
        if encoded.len()>FILE_LIMIT{return Err("液化网格文件超过 16 MiB".into())}
        Ok(encoded)
    }
    pub(crate) fn resources(&self,size:Coord,pages:u64)->(u64,u64){
        match &self.source{
            Source::Encoded(p)=>{
                let count=p.cols.saturating_mul(p.rows)as u64;
                (pages,count*37+(4<<20))
            }
            Source::Live(grid)=>{
                let changed=grid.estimate(size);
                (changed.min(pages),grid.bytes()as u64*4+(3<<20))
            }
        }
    }
}
