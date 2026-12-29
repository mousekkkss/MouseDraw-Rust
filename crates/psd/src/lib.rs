//! Streaming PSD and PSB exchange. Layer pixels always use straight alpha.
//! No file names, external links or programs inside a document are resolved.
#![forbid(unsafe_code)]
mod binary;
mod channels;
mod spot;
mod layout;
pub use spot::upgrade_channels;
mod read;
mod write;
mod extra;
mod vector;
mod descriptor;
mod styles;
pub mod asl;
pub mod grd;
pub mod pat;
mod comps;
mod margins;
mod placed;
mod adjust;
mod engine;
mod type_layer;
pub mod object;
#[cfg(test)]
mod tests;

use binary::{Input, Output};
use mousedraw_canvas::{Blend, Color, Depth, Document, Layer, Tiles, tiles};
use mousedraw_workset::Context;
use std::io::{self, Read, Seek, Write};

pub const SIGNATURE: &[u8;4] = b"8BPS";
pub const ICC_KEY: &str = "color.icc";
/// JSON collection of {name, plane} objects. The alpha channel of each named
/// Document::planes entry carries 0..65535 coverage, independent of visibility.
pub const CHANNELS_KEY: &str = "interchange.channels";
pub const ORIGINAL_KEY: &str = "interchange.original.psd";

#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Format { Psd, Psb }
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub enum Mode { Layers, Merged }
#[derive(Clone,Copy,Debug)]
pub struct Header {
    pub format:Format,
    pub width:u32,
    pub height:u32,
    pub depth:Depth,
    pub grayscale:bool,
    pub channels:usize,
}
impl Header {
    fn long(self)->bool{self.format==Format::Psb}
    fn stride(self)->usize{if self.depth==Depth::Sixteen{2}else{1}}
    fn colors(self)->usize{if self.grayscale{1}else{3}}
    fn rectangle(self)->Bounds{Bounds{x:0,y:0,w:self.width,h:self.height}}
}
pub struct Imported {pub doc:Document,pub warnings:Vec<String>}
pub fn probe<R:Read+Seek>(source:R)->Result<Header,String>{
    read::header(&mut Input::new(source).map_err(|e|e.0)?).map_err(|e|e.0)
}
pub fn read<R:Read+Seek>(source:R,mode:Mode,budget:usize,ctx:&Context)->Result<Imported,String>{
    read::open(source,mode,budget,ctx,false).map_err(|e|e.0)
}
/// Workbench variant. Attach alpha and spot channels to the editable
/// channel catalog without duplicating the original pixel planes.
pub fn read_editable<R:Read+Seek>(source:R,mode:Mode,budget:usize,ctx:&Context)->Result<Imported,String>{
    read::open(source,mode,budget,ctx,true).map_err(|e|e.0)
}
/// Write at the beginning of an empty destination. The caller owns flushing
/// the backing device and committing or discarding the temporary file.
pub fn write<W:Write+Seek>(output:W,doc:&Document,format:Format,budget:usize,ctx:&Context)->Result<Vec<String>,String>{
    write::save(output,doc,format,budget,ctx).map_err(|e|e.0)
}

#[derive(Debug)]
struct Fault(String);
impl From<io::Error> for Fault{
    fn from(e:io::Error)->Self{Self(format!("PSD 文件读写失败，{e}"))}
}
impl From<String> for Fault{fn from(e:String)->Self{Self(e)}}
impl From<&str> for Fault{fn from(e:&str)->Self{Self(e.to_owned())}}
type Res<T>=Result<T,Fault>;
const BAD:&str="PSD 目录或通道不完整，请检查源文件";
const LIMIT:&str="PSD 展开后超出当前内存预算，请尝试仅打开兼容合成图或提高内存上限";
const HUGE:&str="该文档超过 PSD 的容量，请改用 PSB";
const ONE:u16=u16::MAX;
const KEYS:[[u8;4];27]=[
    *b"norm",*b"diss",*b"dark",*b"mul ",*b"idiv",*b"lbrn",*b"dkCl",*b"lite",*b"scrn",
    *b"div ",*b"lddg",*b"lgCl",*b"over",*b"sLit",*b"hLit",*b"vLit",*b"lLit",*b"pLit",
    *b"hMix",*b"diff",*b"smud",*b"fsub",*b"fdiv",*b"hue ",*b"sat ",*b"colr",*b"lum ",
];
fn blend(key:[u8;4])->Option<Blend>{
    KEYS.iter().position(|&k|k==key).and_then(|i|Blend::ALL.get(i).copied())
}
fn word(n:u8)->u16{u16::from(n)*257}
fn byte(n:u16)->u8{((u32::from(n)+128)/257) as u8}
fn long_tag(key:&[u8;4])->bool{
    matches!(key,b"LMsk"|b"Lr16"|b"Lr32"|b"Layr"|b"Mt16"|b"Mt32"|b"Mtrn"|b"Alph"|b"FMsk"|
        b"lnk2"|b"FEid"|b"FXid"|b"PxSD"|b"cinf"|b"lnk3"|b"lnkE"|b"pths"|b"extd"|b"extn"|b"FELS"|b"artd")
}

#[derive(Default,Clone,Copy,Debug,PartialEq,Eq)]
struct Bounds{x:i32,y:i32,w:u32,h:u32}
impl Bounds{
    fn from_edges([top,left,bottom,right]:[i32;4])->Res<Self>{
        let w=right.checked_sub(left).filter(|&v|(0..=262144).contains(&v)).ok_or(BAD)?;
        let h=bottom.checked_sub(top).filter(|&v|(0..=262144).contains(&v)).ok_or(BAD)?;
        Ok(Self{x:left,y:top,w:w as u32,h:h as u32})
    }
    fn right(self)->i32{self.x+self.w as i32}
    fn bottom(self)->i32{self.y+self.h as i32}
    fn edges(self)->[i32;4]{[self.y,self.x,self.bottom(),self.right()]}
    fn empty(self)->bool{self.w==0||self.h==0}
    fn intersect(self,other:Self)->Self{
        let x=self.x.max(other.x);
        let y=self.y.max(other.y);
        let w=self.right().min(other.right()).saturating_sub(x).max(0) as u32;
        let h=self.bottom().min(other.bottom()).saturating_sub(y).max(0) as u32;
        Self{x,y,w,h}
    }
    fn union(self,b:Self)->Res<Self>{
        if b.empty(){return Ok(self);}
        if self.empty(){return Ok(b);}
        Self::from_edges([self.y.min(b.y),self.x.min(b.x),self.bottom().max(b.bottom()),self.right().max(b.right())])
    }
}
struct Budget<'a>{
    free:usize,
    left:u64,
    ctx:&'a Context,
    warnings:Vec<String>,
    original:bool,
}
impl<'a> Budget<'a>{
    fn new(budget:usize,ctx:&'a Context)->Res<Self>{
        ctx.checkpoint()?;
        Ok(Self{
            free:budget.checked_sub(1<<20).ok_or(LIMIT)?,
            left:(budget as u64).saturating_mul(48).min(32u64<<30),
            ctx,warnings:Vec::new(),original:false,
        })
    }
    fn claim(&mut self,n:usize)->Res<()>{
        self.free=self.free.checked_sub(n).ok_or(LIMIT)?;
        Ok(())
    }
    fn charge(&mut self,n:u64)->Res<()>{
        self.ctx.checkpoint()?;
        self.left=self.left.checked_sub(n).ok_or(LIMIT)?;
        Ok(())
    }
    fn warn(&mut self,s:&str){
        if self.warnings.len()<12&&!self.warnings.iter().any(|m|m==s){self.warnings.push(s.into());}
    }
    fn preserve(&mut self,s:&str){
        self.original=true; self.warn(s);
    }
}
