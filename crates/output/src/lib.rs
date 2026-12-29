//! Non-destructive output from frozen canvas snapshots. The rendering path
//! is shared between quick actions, individual layers, previews and batches.
#![forbid(unsafe_code)]
mod render;
mod formats;
mod palette;
mod tiff;
mod batch;
#[cfg(test)]
mod tests;

pub use batch::{Axis,Batch,Composition,Destination,Fit,Item,Mode,Plan,Report,Size,deliver,deliver_with,write_file,safe_name};
pub use render::{Preview,dimensions,isolate,preview,place,trim};
use mousedraw_canvas::{Color,Coord,Depth,Document,LayerId,Tiles,Blend,rgba8};
use mousedraw_interchange as interchange;
use mousedraw_workset::Context;
use serde::{Deserialize,Serialize};
use std::{io::{Seek,Write},path::Path};

type Result<T>=std::result::Result<T,String>;
const LIMIT:&str="导出尺寸或编码工作区超出当前内存预算";
const MISSING:&str="输出图层不存在或没有独立像素";
fn err(e:impl std::fmt::Display)->String{format!("导出失败，{e}")}

#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub enum Format{#[default] Png,Jpeg,WebP,Gif,Tiff,Psd,Psb,Ora}
impl Format{
    pub const ALL:[Self;8]=[Self::Png,Self::Jpeg,Self::Gif,Self::WebP,Self::Tiff,Self::Psd,Self::Psb,Self::Ora];
    pub fn extension(self)->&'static str{
        match self{Self::Png=>"png",Self::Jpeg=>"jpg",Self::WebP=>"webp",Self::Gif=>"gif",
            Self::Tiff=>"tiff",Self::Psd=>"psd",Self::Psb=>"psb",Self::Ora=>"ora"}
    }
    pub fn label(self)->&'static str{
        match self{Self::Png=>"PNG",Self::Jpeg=>"JPG",Self::WebP=>"WebP",Self::Gif=>"GIF",
            Self::Tiff=>"TIFF · 16 位",Self::Psd=>"PSD · 保留图层",Self::Psb=>"PSB · 大型文档",Self::Ora=>"OpenRaster · 分层"}
    }
    pub fn layered(self)->bool{matches!(self,Self::Psd|Self::Psb|Self::Ora)}
}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub enum Sampler{#[default] Auto,Cubic,Sharp,Smooth,Linear,Nearest,Detail}
impl Sampler{
    pub const ALL:[Self;7]=[Self::Auto,Self::Cubic,Self::Sharp,Self::Smooth,Self::Linear,Self::Nearest,Self::Detail];
    pub fn label(self)->&'static str{
        match self{Self::Auto=>"两次立方（自动）",Self::Cubic=>"两次立方",Self::Sharp=>"两次立方（较锐利）",
            Self::Smooth=>"两次立方（较平滑）",Self::Linear=>"两次线性",Self::Nearest=>"邻近",Self::Detail=>"保留细节"}
    }
}
#[derive(Debug,Default,Clone,Copy,PartialEq,Eq,Serialize,Deserialize)]
pub enum Source{#[default] Composite,Layer(LayerId)}
#[derive(Debug,Clone,PartialEq,Serialize,Deserialize)]
#[serde(default)]
pub struct Settings{
    pub format:Format,
    pub source:Source,
    /// Document rectangle [left,top,width,height]. Out-of-canvas pixels stay clear.
    pub area:Option<[i32;4]>,
    pub trim:bool,
    pub paper:bool,
    pub alpha:bool,
    pub depth:Option<Depth>,
    pub indexed:bool,
    pub dither:bool,
    pub quality:u8,
    pub sampler:Sampler,
    pub image:Option<Coord>,
    pub canvas:Option<Coord>,
    pub convert_srgb:bool,
    pub embed:bool,
    pub rights:String,
    pub contact:String,
}
impl Default for Settings{
    fn default()->Self{
        Self{format:Format::Png,source:Source::Composite,area:None,trim:false,paper:true,alpha:true,depth:None,indexed:false,
            dither:true,quality:95,sampler:Sampler::Auto,image:None,canvas:None,convert_srgb:false,
            embed:false,rights:String::new(),contact:String::new()}
    }
}
impl Settings{
    pub fn web()->Self{
        Self{format:Format::Jpeg,quality:80,convert_srgb:true,..Self::default()}
    }
    pub fn layer(id:LayerId,trim:bool)->Self{
        Self{source:Source::Layer(id),paper:false,trim,..Self::default()}
    }
    pub fn bits(&self,doc:&Document)->u8{
        let deep=match self.format{
            Format::Tiff=>true,
            Format::Png=>!self.indexed&&self.depth.unwrap_or(doc.depth)==Depth::Sixteen,
            Format::Psd|Format::Psb|Format::Ora=>doc.depth==Depth::Sixteen,
            _=>false,
        };
        if deep{16}else{8}
    }
}

/// PNG at document dimensions and native precision. alpha=true removes the
/// virtual view paper, without making an ordinary background layer invisible.
pub fn png<W:Write>(sink:W,doc:&Document,alpha:bool,budget:usize,ctx:&Context)->Result<()>{
    let s=Settings{alpha,paper:!alpha,embed:doc.assets.contains_key(interchange::ICC_KEY),..Default::default()};
    formats::png(sink,doc,&s,budget,ctx)
}
pub fn write<W:Write+Seek>(sink:W,doc:&Document,s:&Settings,budget:usize,ctx:&Context)->Result<Vec<String>>{
    doc.validate()?;
    ctx.checkpoint()?;
    if s.format.layered(){
        if s.image.is_some()||s.canvas.is_some()||s.area.is_some()||s.trim||s.source!=Source::Composite{
            return Err("分层工程请使用完整画布和原始尺寸".into());
        }
        if s.format==Format::Ora{return interchange::write_ora(sink,doc,budget,ctx);}
        let f=if s.format==Format::Psb{mousedraw_psd::Format::Psb}else{mousedraw_psd::Format::Psd};
        return mousedraw_psd::write(sink,doc,f,budget,ctx);
    }
    if s.rights.len()+s.contact.len()>8192{return Err("版权或联系方式过长".into());}
    match s.format{
        Format::Png if !s.indexed=>formats::png(sink,doc,s,budget,ctx)?,
        Format::Png|Format::Gif=>palette::write(sink,doc,s,budget,ctx)?,
        Format::Tiff=>tiff::write(sink,doc,s,budget,ctx)?,
        Format::WebP|Format::Jpeg=>formats::compressed(sink,doc,s,budget,ctx)?,
        _=>return Err("不支持的导出格式".into()),
    }
    ctx.checkpoint()?;
    Ok(vec![])
}
